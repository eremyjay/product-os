//! Model checkpointing: save/load during training, best model tracking.
//!
//! [`CheckpointManager`] tracks the best epoch (by validation metric) and
//! provides save/load helpers for model artifacts. The actual model serialization
//! is delegated to callers since Burn models use the `Record` trait which is
//! generic over the backend.

use std::path::{Path, PathBuf};

use crate::core::types::ModelError;

/// Manages model checkpoints during training.
///
/// Tracks which epoch had the best validation metric and provides
/// directory management for checkpoint files.
///
/// # Example
///
/// ```rust,ignore
/// use product_os_models::dl::core::checkpoint::CheckpointManager;
///
/// let mut mgr = CheckpointManager::new("./checkpoints");
/// mgr.record_epoch(0, 0.5);
/// mgr.record_epoch(1, 0.3); // new best
/// mgr.record_epoch(2, 0.4);
/// assert_eq!(mgr.best_epoch(), Some(1));
/// ```
pub struct CheckpointManager {
    /// Directory where checkpoints are stored.
    dir: PathBuf,
    /// Best metric value seen so far (lower is better).
    best_metric: Option<f64>,
    /// Epoch that produced the best metric.
    best_epoch: Option<usize>,
}

impl CheckpointManager {
    /// Create a new checkpoint manager.
    ///
    /// Creates the checkpoint directory if it doesn't exist.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        Self {
            dir,
            best_metric: None,
            best_epoch: None,
        }
    }

    /// Ensure the checkpoint directory exists.
    pub fn ensure_dir(&self) -> Result<(), ModelError> {
        if !self.dir.exists() {
            std::fs::create_dir_all(&self.dir)?;
        }
        Ok(())
    }

    /// Record a checkpoint for the given epoch with its metric value.
    ///
    /// Updates the best epoch if this metric is better (lower) than the
    /// previous best.
    pub fn record_epoch(&mut self, epoch: usize, metric: f64) {
        let is_best = match self.best_metric {
            Some(best) => metric < best,
            None => true,
        };

        if is_best {
            self.best_metric = Some(metric);
            self.best_epoch = Some(epoch);
        }
    }

    /// Get the path for a checkpoint at a specific epoch.
    pub fn checkpoint_path(&self, epoch: usize) -> PathBuf {
        self.dir.join(format!("checkpoint_epoch_{}.json", epoch))
    }

    /// Get the path for the best model checkpoint.
    pub fn best_checkpoint_path(&self) -> PathBuf {
        self.dir.join("best_model.json")
    }

    /// Get the best epoch number.
    pub fn best_epoch(&self) -> Option<usize> {
        self.best_epoch
    }

    /// Get the best metric value.
    pub fn best_metric(&self) -> Option<f64> {
        self.best_metric
    }

    /// Whether a given metric is better than the current best.
    pub fn is_best(&self, metric: f64) -> bool {
        match self.best_metric {
            Some(best) => metric < best,
            None => true,
        }
    }

    /// Get the checkpoint directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Save arbitrary bytes to a checkpoint file for the given epoch.
    pub fn save_bytes(&self, epoch: usize, data: &[u8]) -> Result<PathBuf, ModelError> {
        self.ensure_dir()?;
        let path = self.checkpoint_path(epoch);
        std::fs::write(&path, data)?;
        Ok(path)
    }

    /// Save arbitrary bytes as the best model checkpoint.
    pub fn save_best_bytes(&self, data: &[u8]) -> Result<PathBuf, ModelError> {
        self.ensure_dir()?;
        let path = self.best_checkpoint_path();
        std::fs::write(&path, data)?;
        Ok(path)
    }

    /// Load bytes from a checkpoint file for the given epoch.
    pub fn load_bytes(&self, epoch: usize) -> Result<Vec<u8>, ModelError> {
        let path = self.checkpoint_path(epoch);
        Ok(std::fs::read(path)?)
    }

    /// Load bytes from the best model checkpoint.
    pub fn load_best_bytes(&self) -> Result<Vec<u8>, ModelError> {
        let path = self.best_checkpoint_path();
        Ok(std::fs::read(path)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_checkpoint_manager_new() {
        let mgr = CheckpointManager::new("/tmp/test_ckpt");
        assert_eq!(mgr.dir(), Path::new("/tmp/test_ckpt"));
        assert!(mgr.best_epoch().is_none());
        assert!(mgr.best_metric().is_none());
    }

    #[test]
    fn test_checkpoint_manager_record_epochs() {
        let mut mgr = CheckpointManager::new("/tmp/test_ckpt");

        mgr.record_epoch(0, 1.0);
        assert_eq!(mgr.best_epoch(), Some(0));
        assert_eq!(mgr.best_metric(), Some(1.0));

        mgr.record_epoch(1, 0.5);
        assert_eq!(mgr.best_epoch(), Some(1));
        assert_eq!(mgr.best_metric(), Some(0.5));

        mgr.record_epoch(2, 0.8);
        assert_eq!(mgr.best_epoch(), Some(1)); // Still epoch 1
        assert_eq!(mgr.best_metric(), Some(0.5));
    }

    #[test]
    fn test_checkpoint_manager_is_best() {
        let mut mgr = CheckpointManager::new("/tmp/test_ckpt");

        assert!(mgr.is_best(1.0)); // No previous best
        mgr.record_epoch(0, 1.0);

        assert!(mgr.is_best(0.5));
        assert!(!mgr.is_best(1.5));
    }

    #[test]
    fn test_checkpoint_path() {
        let mgr = CheckpointManager::new("/tmp/test_ckpt");
        assert_eq!(
            mgr.checkpoint_path(5),
            PathBuf::from("/tmp/test_ckpt/checkpoint_epoch_5.json")
        );
        assert_eq!(
            mgr.best_checkpoint_path(),
            PathBuf::from("/tmp/test_ckpt/best_model.json")
        );
    }
}
