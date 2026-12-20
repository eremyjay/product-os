//! Reinforcement Learning: DQN and PPO.
//!
//! Provides:
//! - [`environment::Environment`] -- RL environment trait
//! - [`environment::CartPole`] -- Simple test environment
//! - [`model::DqnConfig`], [`model::PpoConfig`] -- Algorithm configs
//! - [`kind::RlKind`] -- Unified trait implementation
//! - [`education::rl_education`] -- Educational content

pub mod education;
pub mod environment;
pub mod kind;
pub mod model;

use crate::core::traits::{ModelKind, Trainable};

/// Register all RL model kinds (as ModelKind trait objects).
pub fn register_rl_kinds() -> Vec<Box<dyn ModelKind>> {
    vec![Box::new(kind::RlKind::dqn()), Box::new(kind::RlKind::ppo())]
}

/// Register all RL model kinds as Trainable trait objects.
pub fn register_rl_trainable_kinds() -> Vec<Box<dyn Trainable>> {
    vec![Box::new(kind::RlKind::dqn()), Box::new(kind::RlKind::ppo())]
}
