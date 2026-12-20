//! Experiment tracking: runs, metrics, and comparison.
//!
//! This module provides a complete experiment tracking system for machine
//! learning workflows. It allows you to:
//!
//! - **Create experiments** that group related training runs
//! - **Track runs** with hyperparameters, metrics, and status
//! - **Log metrics** during training via a [`MetricLogger`](crate::MetricLogger) implementation
//! - **Compare runs** to identify the best configurations
//!
//! # Module Structure
//!
//! | Module | Description |
//! |--------|-------------|
//! | `types` | `Experiment`, `Run`, `MetricEntry`, `RunStatus` data structures |
//! | `store` | `ExperimentStoreExt` trait with full CRUD operations |
//! | `memory_store` | In-memory store for testing and lightweight usage |
//! | `store_backend` | `product-os-store` backed implementation (behind `store` feature) |
//! | `logger` | `ExperimentMetricLogger` that bridges `MetricLogger` to `ExperimentStoreExt` |
//! | `comparison` | Run comparison utilities |
//!
//! # Quick Start
//!
//! ```rust,ignore
//! use product_os_models::experiments::memory_store::InMemoryExperimentStore;
//! use product_os_models::experiments::types::{Experiment, Run, RunStatus, MetricEntry};
//! use product_os_models::experiments::store::ExperimentStoreExt;
//!
//! let store = InMemoryExperimentStore::new();
//!
//! let experiment = Experiment {
//!     id: "exp-001".to_string(),
//!     name: "My Experiment".to_string(),
//!     description: None,
//!     model_kind_id: "linear-regression".to_string(),
//!     created_at: 0,
//!     updated_at: 0,
//!     tags: vec![],
//! };
//!
//! let id = store.create_experiment_full(&experiment).await.unwrap();
//! assert_eq!(id, "exp-001");
//! ```

pub mod comparison;
pub mod events;
pub mod logger;
pub mod memory_store;
pub mod store;
pub mod store_backend;
pub mod types;
