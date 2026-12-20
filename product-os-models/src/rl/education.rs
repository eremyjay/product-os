//! Educational content for Reinforcement Learning (DQN, PPO).

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

/// Generate educational content for RL model kinds.
pub fn rl_education() -> EducationContent {
    EducationContent {
        title: "Reinforcement Learning (DQN & PPO)".into(),
        summary: "Learn optimal policies through trial and error. \
                  DQN for discrete actions, PPO for stable policy gradient updates."
            .into(),
        theory: r#"## Reinforcement Learning

RL agents learn by interacting with an environment: take action, observe reward, update policy.

### DQN (Deep Q-Network)

- Learns Q(s,a) = expected return from state s taking action a.
- Uses experience replay and target network for stability.
- Epsilon-greedy exploration.

### PPO (Proximal Policy Optimization)

- Policy gradient method with clipped objective.
- Stable updates by limiting policy change.
- Actor-critic architecture.
"#
        .into(),
        how_it_works: vec![
            EducationStep {
                title: "Environment".into(),
                description: "Agent observes state, takes action, receives reward.".into(),
                visualization_hint: Some("env_loop".into()),
            },
            EducationStep {
                title: "Q-Learning (DQN)".into(),
                description: "Maximize expected return via Bellman equation.".into(),
                visualization_hint: Some("q_learning".into()),
            },
            EducationStep {
                title: "Policy Gradient (PPO)".into(),
                description: "Directly optimize policy with clipped objective.".into(),
                visualization_hint: Some("ppo".into()),
            },
        ],
        use_cases: vec![
            "Game playing (Atari, Go)".into(),
            "Robotics control".into(),
            "Recommendation systems".into(),
            "Autonomous driving".into(),
        ],
        limitations: vec![
            "Sample inefficient".into(),
            "Sensitive to hyperparameters".into(),
            "Exploration-exploitation tradeoff".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "Bellman Equation".into(),
                latex: r"Q(s,a) = r + \gamma \max_{a'} Q(s',a')".into(),
                description: "Recursive definition of Q-value.".into(),
            },
            Formula {
                name: "PPO Clip".into(),
                latex: r"L^{CLIP} = \min(r_t \hat{A}, \text{clip}(r_t, 1-\epsilon, 1+\epsilon) \hat{A})".into(),
                description: "Clipped surrogate objective.".into(),
            },
        ],
        references: vec![
            Reference {
                title: "Playing Atari with Deep Reinforcement Learning".into(),
                url: Some("https://arxiv.org/abs/1312.5602".into()),
                authors: Some("Mnih et al.".to_string()),
            },
            Reference {
                title: "Proximal Policy Optimization Algorithms".into(),
                url: Some("https://arxiv.org/abs/1707.06347".into()),
                authors: Some("Schulman et al.".to_string()),
            },
        ],
        training_tips: vec![
            "Start with simple environments (CartPole).".into(),
            "Tune learning rate and exploration.".into(),
        ],
    }
}
