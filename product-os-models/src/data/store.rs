//! Dataset metadata storage trait.
//!
//! [`DatasetStore`] defines the interface for persisting and retrieving
//! dataset metadata. A concrete `product-os-store`-backed implementation
//! is available behind the `store` feature flag.

use crate::core::types::ModelError;
use crate::data::dataset::DatasetHandle;

/// Trait for storing and retrieving dataset metadata.
///
/// Implementations handle persistence of [`DatasetHandle`] records
/// (the metadata envelope, not the actual data rows).
pub trait DatasetStore: Send + Sync {
    /// Save metadata for a dataset. Overwrites if the ID already exists.
    fn save_metadata(
        &self,
        dataset: &DatasetHandle,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>>;

    /// Retrieve metadata by dataset ID.
    fn get_metadata(
        &self,
        id: &str,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<Option<DatasetHandle>, ModelError>> + Send + '_,
        >,
    >;

    /// List all dataset metadata records.
    fn list(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Vec<DatasetHandle>, ModelError>> + Send + '_>,
    >;

    /// Delete dataset metadata by ID.
    fn delete(
        &self,
        id: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>>;
}

/// In-memory dataset store for testing and development.
///
/// Not persisted across process restarts.
pub struct InMemoryDatasetStore {
    datasets: std::sync::RwLock<std::collections::HashMap<String, DatasetHandle>>,
}

impl InMemoryDatasetStore {
    /// Create a new empty in-memory store.
    pub fn new() -> Self {
        Self {
            datasets: std::sync::RwLock::new(std::collections::HashMap::new()),
        }
    }
}

impl Default for InMemoryDatasetStore {
    fn default() -> Self {
        Self::new()
    }
}

impl DatasetStore for InMemoryDatasetStore {
    fn save_metadata(
        &self,
        dataset: &DatasetHandle,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>>
    {
        let dataset = dataset.clone();
        Box::pin(async move {
            let mut store = self
                .datasets
                .write()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {e}")))?;
            store.insert(dataset.id.clone(), dataset);
            Ok(())
        })
    }

    fn get_metadata(
        &self,
        id: &str,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<Option<DatasetHandle>, ModelError>> + Send + '_,
        >,
    > {
        let id = id.to_string();
        Box::pin(async move {
            let store = self
                .datasets
                .read()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {e}")))?;
            Ok(store.get(&id).cloned())
        })
    }

    fn list(
        &self,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Vec<DatasetHandle>, ModelError>> + Send + '_>,
    > {
        Box::pin(async move {
            let store = self
                .datasets
                .read()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {e}")))?;
            Ok(store.values().cloned().collect())
        })
    }

    fn delete(
        &self,
        id: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>>
    {
        let id = id.to_string();
        Box::pin(async move {
            let mut store = self
                .datasets
                .write()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {e}")))?;
            store.remove(&id);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::dataset::*;

    fn make_handle(id: &str, name: &str) -> DatasetHandle {
        DatasetHandle {
            id: id.into(),
            name: name.into(),
            schema: DatasetSchema { columns: vec![] },
            row_count: 10,
            source: DataSource::InMemory,
            created_at: 0,
            data: None,
        }
    }

    #[tokio::test]
    async fn test_in_memory_store_save_and_get() {
        let store = InMemoryDatasetStore::new();
        let handle = make_handle("ds-1", "Test");
        store.save_metadata(&handle).await.unwrap();

        let retrieved = store.get_metadata("ds-1").await.unwrap();
        assert!(retrieved.is_some());
        assert_eq!(retrieved.unwrap().name, "Test");
    }

    #[tokio::test]
    async fn test_in_memory_store_list() {
        let store = InMemoryDatasetStore::new();
        store
            .save_metadata(&make_handle("ds-1", "First"))
            .await
            .unwrap();
        store
            .save_metadata(&make_handle("ds-2", "Second"))
            .await
            .unwrap();

        let list = store.list().await.unwrap();
        assert_eq!(list.len(), 2);
    }

    #[tokio::test]
    async fn test_in_memory_store_delete() {
        let store = InMemoryDatasetStore::new();
        store
            .save_metadata(&make_handle("ds-1", "First"))
            .await
            .unwrap();
        store.delete("ds-1").await.unwrap();

        let retrieved = store.get_metadata("ds-1").await.unwrap();
        assert!(retrieved.is_none());
    }

    #[tokio::test]
    async fn test_in_memory_store_get_nonexistent() {
        let store = InMemoryDatasetStore::new();
        let retrieved = store.get_metadata("nonexistent").await.unwrap();
        assert!(retrieved.is_none());
    }
}
