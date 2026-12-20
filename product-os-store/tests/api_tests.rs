//! Integration tests for product-os-store public APIs
//!
//! These tests ensure that the public API remains stable and functional.
//! They use Sink implementations (mock stores) to avoid requiring external services.

#![cfg(test)]
#![allow(deprecated)]

// Key-Value Store Tests
#[cfg(feature = "key_value_store")]
mod key_value_store_tests {

    use product_os_store::{KeyValueKind, KeyValueStore};
    use product_os_store::{ProductOSKeyValueStore, ProductOSStoreError};

    fn create_sink_config() -> KeyValueStore {
        KeyValueStore {
            enabled: true,
            kind: KeyValueKind::Sink,
            host: "localhost".to_string(),
            port: 6379,
            secure: false,
            db_number: 0,
            db_name: None,
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
        }
    }

    #[test]
    fn test_key_value_store_try_new_success() {
        let config = create_sink_config();
        let result = ProductOSKeyValueStore::try_new(&config);
        assert!(result.is_ok(), "try_new should succeed for Sink config");
    }

    #[test]
    fn test_key_value_store_creation() {
        let config = create_sink_config();
        let _store = ProductOSKeyValueStore::new(&config);
    }

    #[test]
    fn test_key_value_store_connect_disconnect() {
        let config = create_sink_config();
        let mut store = ProductOSKeyValueStore::try_new(&config).unwrap();

        assert!(store.connect().is_ok());
        assert!(store.disconnect().is_ok());
    }

    #[test]
    fn test_key_value_store_set_group() {
        let config = create_sink_config();
        let mut store = ProductOSKeyValueStore::try_new(&config).unwrap();
        store.connect().unwrap();

        store.set_group("test_group");
        store.set_group_type("test_type");
    }

    #[test]
    fn test_key_value_store_group_operations() {
        let config = create_sink_config();
        let mut store = ProductOSKeyValueStore::try_new(&config).unwrap();
        store.connect().unwrap();
        store.set_group("test_group");

        assert!(store.group_set("key1", "value1").is_ok());

        let value = store.group_get("key1").unwrap();
        assert_eq!(value, "", "Sink store group_get should return empty string");

        assert!(store.group_remove("key1").is_ok());

        let found = store.group_find(Some("*")).unwrap();
        assert!(
            found.is_empty(),
            "Sink store group_find should return empty map"
        );
    }

    #[test]
    fn test_key_value_store_specific_group_operations() {
        let config = create_sink_config();
        let mut store = ProductOSKeyValueStore::try_new(&config).unwrap();
        store.connect().unwrap();

        assert!(store
            .group_specific_set("key1", "value1", "specific_group")
            .is_ok());

        let value = store.group_specific_get("key1", "specific_group").unwrap();
        assert_eq!(
            value, "",
            "Sink store group_specific_get should return empty string"
        );

        assert!(store
            .group_specific_remove("key1", "specific_group")
            .is_ok());

        let found = store
            .group_specific_find(Some("*"), "specific_group")
            .unwrap();
        assert!(
            found.is_empty(),
            "Sink store group_specific_find should return empty map"
        );
    }

    #[test]
    fn test_store_error_display() {
        let err = ProductOSStoreError::ConnectionError("test error".to_string());
        let display = format!("{}", err);
        assert!(
            display.contains("test error"),
            "Display should contain the error message"
        );

        let err = ProductOSStoreError::UnsupportedFeature("not supported".to_string());
        let display = format!("{}", err);
        assert!(
            display.contains("not supported"),
            "Display should contain the feature message"
        );
    }
}

// Queue Store Tests
#[cfg(feature = "queue_store")]
mod queue_store_tests {

    use product_os_store::ProductOSQueueStore;
    use product_os_store::{QueueKind, QueueStore};

    fn create_sink_config() -> QueueStore {
        QueueStore {
            enabled: true,
            kind: QueueKind::Sink,
            host: "localhost".to_string(),
            port: 6379,
            secure: false,
            db_number: 0,
            db_name: None,
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
        }
    }

    #[test]
    fn test_queue_store_try_new_success() {
        let config = create_sink_config();
        let result = ProductOSQueueStore::try_new(&config);
        assert!(result.is_ok(), "try_new should succeed for Sink config");
    }

    #[test]
    fn test_queue_store_creation() {
        let config = create_sink_config();
        let _store = ProductOSQueueStore::new(&config);
    }

    #[test]
    fn test_queue_store_connect_disconnect() {
        let config = create_sink_config();
        let mut store = ProductOSQueueStore::try_new(&config).unwrap();

        assert!(store.connect().is_ok());
        assert!(store.disconnect().is_ok());
    }

    #[test]
    fn test_queue_store_set_queue() {
        let config = create_sink_config();
        let mut store = ProductOSQueueStore::try_new(&config).unwrap();
        store.connect().unwrap();

        store.set_queue("test_queue");
        store.set_queue_type("test_type");
    }

    #[test]
    fn test_queue_store_operations() {
        let config = create_sink_config();
        let mut store = ProductOSQueueStore::try_new(&config).unwrap();
        store.connect().unwrap();
        store.set_queue("test_queue");

        assert!(store.queue_push("value1").is_ok());
        assert!(store.queue_insert(0, "value2").is_ok());

        let value = store.queue_pop().unwrap();
        assert_eq!(value, "", "Sink store queue_pop should return empty string");

        let value = store.queue_remove().unwrap();
        assert_eq!(
            value, "",
            "Sink store queue_remove should return empty string"
        );
    }

    #[test]
    fn test_queue_store_specific_queue_operations() {
        let config = create_sink_config();
        let mut store = ProductOSQueueStore::try_new(&config).unwrap();
        store.connect().unwrap();

        assert!(store
            .queue_specific_push("value1", "specific_queue")
            .is_ok());
        assert!(store
            .queue_specific_insert(0, "value2", "specific_queue")
            .is_ok());

        let value = store.queue_specific_pop("specific_queue").unwrap();
        assert_eq!(
            value, "",
            "Sink store queue_specific_pop should return empty string"
        );

        let value = store.queue_specific_remove("specific_queue").unwrap();
        assert_eq!(
            value, "",
            "Sink store queue_specific_remove should return empty string"
        );
    }
}

// Relational Store Tests
#[cfg(feature = "relational_store")]
mod relational_store_tests {

    use product_os_store::ProductOSRelationalStore;
    use product_os_store::{
        Fields, Instruction, ProductOSRelationalStorageType, Query, Table, Value,
    };
    use product_os_store::{RelationalKind, RelationalStore};

    fn create_sink_config() -> RelationalStore {
        RelationalStore {
            enabled: true,
            kind: RelationalKind::Sink,
            host: "localhost".to_string(),
            port: 5432,
            secure: false,
            db_name: "test".to_string(),
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
            connection_url: None,
        }
    }

    #[test]
    fn test_relational_store_try_new_success() {
        let config = create_sink_config();
        let result = ProductOSRelationalStore::try_new(&config);
        assert!(result.is_ok(), "try_new should succeed for Sink config");
    }

    #[test]
    fn test_relational_store_creation() {
        let config = create_sink_config();
        let _store = ProductOSRelationalStore::new(&config);
    }

    #[tokio::test]
    async fn test_relational_store_connect_disconnect() {
        let config = create_sink_config();
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();

        assert!(store.connect().await.is_ok());
        assert!(store.disconnect().await.is_ok());
    }

    #[test]
    fn test_relational_store_connect_sync() {
        let config = create_sink_config();
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();

        assert!(store.connect_sync().is_ok());
    }

    #[tokio::test]
    async fn test_relational_store_raw_query() {
        let config = create_sink_config();
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        store.connect_sync().unwrap();

        let rows = store.get_raw("SELECT * FROM test").await.unwrap();
        assert!(
            rows.is_empty(),
            "Sink store get_raw should return empty vec"
        );

        let row = store.get_one_raw("SELECT * FROM test").await.unwrap();
        assert!(row.is_none(), "Sink store get_one_raw should return None");

        let rows = store.get_all_raw("SELECT * FROM test").await.unwrap();
        assert!(
            rows.is_empty(),
            "Sink store get_all_raw should return empty vec"
        );
    }

    #[tokio::test]
    async fn test_relational_store_raw_execute() {
        let config = create_sink_config();
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        store.connect_sync().unwrap();

        let result = store.execute_raw("INSERT INTO test VALUES (1)").await;
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_relational_store_transaction_raw() {
        let config = create_sink_config();
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        store.connect_sync().unwrap();

        let instructions = vec![
            "INSERT INTO test VALUES (1)".to_string(),
            "INSERT INTO test VALUES (2)".to_string(),
        ];

        let results = store.transaction_raw(&instructions).await.unwrap();
        assert!(
            results.is_empty(),
            "Sink store transaction_raw should return empty vec"
        );
    }

    #[test]
    fn test_query_builder_basic() {
        let query = Query::QueryBasic(Fields::All, Table::Table("users".to_string()));

        let sql = ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Sink);
        assert!(sql.is_ok(), "Basic query should generate valid SQL");
        let sql_str = sql.unwrap();
        assert!(
            sql_str.contains("SELECT"),
            "Generated SQL should contain SELECT"
        );
        assert!(
            sql_str.contains("users"),
            "Generated SQL should contain table name"
        );
    }

    #[test]
    fn test_query_to_string() {
        let query = Query::QueryBasic(Fields::All, Table::Table("users".to_string()));

        let result =
            ProductOSRelationalStore::get_query(&query, ProductOSRelationalStorageType::Sink);

        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(!sql.is_empty(), "Query string should not be empty");
    }

    #[test]
    fn test_instruction_builder_insert() {
        let instruction = Instruction::Insert(
            "users".to_string(),
            Fields::SpecificString(vec!["name".to_string(), "email".to_string()]),
            vec![
                Value::String("John".to_string()),
                Value::String("john@example.com".to_string()),
            ],
            None,
        );

        let sql = ProductOSRelationalStore::get_instruction(
            &instruction,
            ProductOSRelationalStorageType::Sink,
        );
        assert!(sql.is_ok(), "Insert instruction should generate valid SQL");
        let sql_str = sql.unwrap();
        assert!(
            sql_str.contains("INSERT"),
            "Generated SQL should contain INSERT"
        );
        assert!(
            sql_str.contains("users"),
            "Generated SQL should contain table name"
        );
    }

    #[test]
    fn test_instruction_to_string() {
        let instruction = Instruction::Insert(
            "users".to_string(),
            Fields::SpecificString(vec!["name".to_string()]),
            vec![Value::String("John".to_string())],
            None,
        );

        let result = ProductOSRelationalStore::get_instruction(
            &instruction,
            ProductOSRelationalStorageType::Sink,
        );

        assert!(result.is_ok());
        let sql = result.unwrap();
        assert!(!sql.is_empty(), "Instruction string should not be empty");
    }
}
