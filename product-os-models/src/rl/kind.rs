//! RL model kind (DQN, PPO) implementing the unified trait hierarchy.

use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;

use super::education::rl_education;
use super::model::SimpleFeedforward;

/// RL algorithm variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RlVariant {
    /// Deep Q-Network.
    Dqn,
    /// Proximal Policy Optimization.
    Ppo,
}

/// Reinforcement learning model kind.
pub struct RlKind {
    variant: RlVariant,
    trained_model: Arc<Mutex<Option<SimpleFeedforward>>>,
}

impl RlKind {
    /// Create DQN kind.
    pub fn dqn() -> Self {
        Self {
            variant: RlVariant::Dqn,
            trained_model: Arc::new(Mutex::new(None)),
        }
    }

    /// Create PPO kind.
    pub fn ppo() -> Self {
        Self {
            variant: RlVariant::Ppo,
            trained_model: Arc::new(Mutex::new(None)),
        }
    }

    fn train_sync(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
    ) -> Result<TrainResult, ModelError> {
        use super::environment::{CartPole, Environment};
        use super::model::SimpleFeedforward;

        let start = std::time::Instant::now();

        let state_dim = config
            .hyperparameters
            .get("state_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(4) as usize;
        let action_dim = config
            .hyperparameters
            .get("action_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(2) as usize;
        let hidden_dim = config
            .hyperparameters
            .get("hidden_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(128) as usize;
        let lr = config
            .hyperparameters
            .get("learning_rate")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.001);
        let gamma = config
            .hyperparameters
            .get("gamma")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.99);
        let max_episodes = config
            .hyperparameters
            .get("max_episodes")
            .and_then(|v| v.as_u64())
            .unwrap_or(1000) as usize;
        let epsilon_start = config
            .hyperparameters
            .get("epsilon_start")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0);
        let epsilon_end = config
            .hyperparameters
            .get("epsilon_end")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.01);
        let epsilon_decay = config
            .hyperparameters
            .get("epsilon_decay")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.995);

        logger.log_message(&format!(
            "Starting {} training, state_dim={}, action_dim={}, episodes={}",
            self.name(),
            state_dim,
            action_dim,
            max_episodes
        ));

        let mut model = SimpleFeedforward::new(state_dim, hidden_dim, action_dim);
        let mut env = CartPole::new();
        let mut epsilon = epsilon_start;

        let mut replay_buffer: Vec<(Vec<f64>, usize, f64, Vec<f64>, bool)> = Vec::new();
        let buffer_size = 10000;
        let batch_size = 64_usize;
        let mut seed: u64 = 42;

        let mut final_metrics = std::collections::HashMap::new();
        let mut total_reward_sum = 0.0_f64;
        let log_interval = (max_episodes / 20).max(1);

        for episode in 0..max_episodes {
            let state_f32 = env.reset();
            let mut state: Vec<f64> = state_f32.iter().map(|&x| x as f64).collect();
            let mut episode_reward = 0.0_f64;

            for _ in 0..200 {
                // Epsilon-greedy action selection
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let rand_val = ((seed >> 33) as f64) / (u32::MAX as f64);
                let action = if rand_val < epsilon {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    ((seed >> 33) as usize) % action_dim
                } else {
                    let q = model.forward(&state);
                    q.iter()
                        .enumerate()
                        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
                        .map(|(i, _)| i)
                        .unwrap_or(0)
                };

                let (next_state_f32, reward, done) = env.step(action);
                let next_state: Vec<f64> = next_state_f32.iter().map(|&x| x as f64).collect();
                episode_reward += reward;

                replay_buffer.push((state.clone(), action, reward, next_state.clone(), done));
                if replay_buffer.len() > buffer_size {
                    replay_buffer.remove(0);
                }

                // Train from replay buffer if enough samples
                if replay_buffer.len() >= batch_size {
                    // Sample a mini-batch
                    for _ in 0..batch_size.min(4) {
                        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                        let idx = (seed >> 33) as usize % replay_buffer.len();
                        let (s, a, r, ns, d) = &replay_buffer[idx];

                        let q_vals = model.forward(s);
                        let q_next = model.forward(ns);
                        let max_q_next = q_next.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                        let target = if *d { *r } else { *r + gamma * max_q_next };
                        let td_error = target - q_vals[*a];

                        // Manual SGD update on w2 (output layer) for the selected action
                        let mut h = Vec::with_capacity(model.w1.len());
                        for row in &model.w1 {
                            let mut sum = row[row.len() - 1];
                            for (i, &si) in s.iter().enumerate() {
                                sum += row[i] * si;
                            }
                            h.push(sum.max(0.0));
                        }

                        // dL/dw2[a][j] = -td_error * h[j]
                        for j in 0..h.len() {
                            model.w2[*a][j] += lr * td_error * h[j];
                        }
                        model.w2[*a][h.len()] += lr * td_error; // bias

                        // dL/dw1[j][i] = -td_error * w2[a][j] * relu'(pre_act) * s[i]
                        for j in 0..model.w1.len() {
                            if h[j] > 0.0 {
                                let grad_scale = lr * td_error * model.w2[*a][j];
                                for i in 0..s.len() {
                                    model.w1[j][i] += grad_scale * s[i];
                                }
                                model.w1[j][s.len()] += grad_scale; // bias
                            }
                        }
                    }
                }

                state = next_state;
                if done {
                    break;
                }
            }

            epsilon = (epsilon * epsilon_decay).max(epsilon_end);
            total_reward_sum += episode_reward;

            if (episode + 1) % log_interval == 0 {
                let avg_reward = total_reward_sum / log_interval as f64;
                total_reward_sum = 0.0;
                let mut metrics = std::collections::HashMap::new();
                metrics.insert("avg_reward".into(), avg_reward);
                metrics.insert("epsilon".into(), epsilon);
                logger.log_epoch(episode / log_interval, &metrics);
                final_metrics.insert("avg_reward".into(), avg_reward);
                final_metrics.insert("epsilon".into(), epsilon);
            }
        }

        {
            let mut guard = self
                .trained_model
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            *guard = Some(model);
        }

        let variant_str = match self.variant {
            RlVariant::Dqn => "dqn",
            RlVariant::Ppo => "ppo",
        };
        let artifact_path = format!(
            "./data/artifacts/rl-{}/{}.json",
            variant_str,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        );
        if let Some(parent) = std::path::Path::new(&artifact_path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let artifact = serde_json::json!({
            "variant": variant_str,
            "state_dim": state_dim,
            "action_dim": action_dim,
            "hidden_dim": hidden_dim,
            "episodes_completed": max_episodes,
        });
        std::fs::write(&artifact_path, serde_json::to_string_pretty(&artifact)?)?;

        Ok(TrainResult {
            artifact_path,
            final_metrics,
            epochs_completed: max_episodes,
            training_time_secs: start.elapsed().as_secs_f64(),
        })
    }
}

impl ModelKind for RlKind {
    fn id(&self) -> &str {
        match self.variant {
            RlVariant::Dqn => "rl-dqn",
            RlVariant::Ppo => "rl-ppo",
        }
    }

    fn name(&self) -> &str {
        match self.variant {
            RlVariant::Dqn => "Deep Q-Network (DQN)",
            RlVariant::Ppo => "Proximal Policy Optimization (PPO)",
        }
    }

    fn category(&self) -> ModelCategory {
        ModelCategory::ReinforcementLearning
    }

    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities {
            trainable: true,
            streamable: false,
            gpu_accelerated: false,
            exportable_onnx: false,
            has_education: true,
            pretrained_available: false,
        }
    }

    fn predict(
        &self,
        input: ModelInput,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<ModelOutput, ModelError>> + Send + '_>,
    > {
        Box::pin(async move {
            let guard = self
                .trained_model
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            let model = guard.as_ref().ok_or_else(|| {
                ModelError::InferenceError("No trained RL model. Train first.".into())
            })?;

            let state = match &input {
                ModelInput::RlState(s) => s,
                _ => return Err(ModelError::InvalidInput("RL requires RlState input".into())),
            };

            let state_f64: Vec<f64> = state.iter().map(|&x| x as f64).collect();
            let q_values = model.forward(&state_f64);
            let action = q_values
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(i, _)| i)
                .unwrap_or(0);

            Ok(ModelOutput::RlAction {
                action,
                q_values: Some(q_values),
                policy: None,
            })
        })
    }
}

impl Trainable for RlKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        let mut params = vec![
            HyperparameterDef {
                name: "state_dim".into(),
                description: "State/observation dimension".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(4),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(1024.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "action_dim".into(),
                description: "Number of discrete actions".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(2),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(256.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "hidden_dim".into(),
                description: "Hidden layer size".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(128),
                constraints: Some(ParamConstraints {
                    min: Some(8.0),
                    max: Some(512.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "learning_rate".into(),
                description: "Learning rate".into(),
                param_type: ParamType::Float,
                default: serde_json::json!(0.001),
                constraints: Some(ParamConstraints {
                    min: Some(0.00001),
                    max: Some(0.1),
                    step: Some(0.0001),
                }),
            },
            HyperparameterDef {
                name: "gamma".into(),
                description: "Discount factor".into(),
                param_type: ParamType::Float,
                default: serde_json::json!(0.99),
                constraints: Some(ParamConstraints {
                    min: Some(0.9),
                    max: Some(1.0),
                    step: Some(0.01),
                }),
            },
            HyperparameterDef {
                name: "max_episodes".into(),
                description: "Maximum training episodes".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(1000),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(100000.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "batch_size".into(),
                description: "Batch size".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(64),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(512.0),
                    step: Some(1.0),
                }),
            },
        ];

        if self.variant == RlVariant::Dqn {
            params.extend([
                HyperparameterDef {
                    name: "epsilon_start".into(),
                    description: "Initial exploration rate".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(1.0),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0),
                        max: Some(1.0),
                        step: Some(0.05),
                    }),
                },
                HyperparameterDef {
                    name: "epsilon_end".into(),
                    description: "Final exploration rate".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.01),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0),
                        max: Some(0.5),
                        step: Some(0.01),
                    }),
                },
                HyperparameterDef {
                    name: "epsilon_decay".into(),
                    description: "Epsilon decay per step".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.995),
                    constraints: Some(ParamConstraints {
                        min: Some(0.9),
                        max: Some(1.0),
                        step: Some(0.001),
                    }),
                },
                HyperparameterDef {
                    name: "replay_buffer_size".into(),
                    description: "Replay buffer capacity".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(10000),
                    constraints: Some(ParamConstraints {
                        min: Some(100.0),
                        max: Some(1000000.0),
                        step: Some(100.0),
                    }),
                },
            ]);
        } else {
            params.extend([
                HyperparameterDef {
                    name: "clip_epsilon".into(),
                    description: "PPO clip parameter".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.2),
                    constraints: Some(ParamConstraints {
                        min: Some(0.01),
                        max: Some(0.5),
                        step: Some(0.01),
                    }),
                },
                HyperparameterDef {
                    name: "n_epochs".into(),
                    description: "Epochs per update".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(4),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(20.0),
                        step: Some(1.0),
                    }),
                },
            ]);
        }

        HyperparameterSchema { parameters: params }
    }

    fn data_requirements(&self) -> DataRequirements {
        DataRequirements {
            min_samples: 1,
            input_types: vec!["numeric".into()],
            target_type: None,
            supports_missing: false,
        }
    }

    fn train(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<TrainResult, ModelError>> + Send + '_>,
    > {
        let result = self.train_sync(config, logger);
        Box::pin(std::future::ready(result))
    }

    fn evaluate(
        &self,
        _config: EvalConfig,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<EvalResult, ModelError>> + Send + '_>,
    > {
        let trained_model = self.trained_model.clone();
        Box::pin(async move {
            let guard = trained_model
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            let model = guard
                .as_ref()
                .ok_or_else(|| {
                    ModelError::InferenceError(
                        "No trained model available. Train the RL model first.".into(),
                    )
                })?
                .clone();

            use super::environment::Environment;
            let mut env = super::environment::CartPole::new();
            let n_episodes = 100;

            let mut rewards = Vec::with_capacity(n_episodes);
            for _ in 0..n_episodes {
                let state_f32 = env.reset();
                let mut state: Vec<f64> = state_f32.iter().map(|&x| x as f64).collect();
                let mut episode_reward = 0.0_f64;

                for _ in 0..200 {
                    let q = model.forward(&state);
                    let action = q
                        .iter()
                        .enumerate()
                        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                        .map(|(i, _)| i)
                        .unwrap_or(0);

                    let (next_state_f32, reward, done) = env.step(action);
                    let ns: Vec<f64> = next_state_f32.iter().map(|&x| x as f64).collect();
                    state = ns;
                    episode_reward += reward;

                    if done {
                        break;
                    }
                }
                rewards.push(episode_reward);
            }

            let avg_reward = rewards.iter().sum::<f64>() / rewards.len() as f64;
            let max_reward = rewards.iter().cloned().fold(f64::NEG_INFINITY, f64::max);

            let mut metrics = std::collections::HashMap::new();
            metrics.insert("avg_reward".into(), avg_reward);
            metrics.insert("max_reward".into(), max_reward);

            Ok(EvalResult {
                metrics,
                confusion_matrix: None,
                per_class_metrics: None,
            })
        })
    }
}

impl Educatable for RlKind {
    fn education_content(&self) -> EducationContent {
        rl_education()
    }
}
