//! Unit tests for Service trait and Services registry

use parking_lot::Mutex;
use product_os_capabilities::{async_trait, now_millis, Service, Services, What};
use std::sync::Arc;

/// Mock service for testing
struct MockService {
    id: String,
    key: String,
    enabled: bool,
    active: bool,
}

#[async_trait]
impl Service for MockService {
    async fn register(
        &self,
        service: Arc<dyn Service>,
    ) -> product_os_capabilities::RegistryService {
        product_os_capabilities::RegistryService {
            identifier: self.id.clone(),
            key: self.key.clone(),
            kind: "mock".to_string(),
            active: self.active,
            enabled: self.enabled,
            created_at: now_millis(),
            updated_at: now_millis(),
            service: Some(service),
            service_mut: None,
        }
    }

    async fn register_mut(
        &self,
        service: Arc<Mutex<dyn Service>>,
    ) -> product_os_capabilities::RegistryService {
        product_os_capabilities::RegistryService {
            identifier: self.id.clone(),
            key: self.key.clone(),
            kind: "mock".to_string(),
            active: self.active,
            enabled: self.enabled,
            created_at: now_millis(),
            updated_at: now_millis(),
            service: None,
            service_mut: Some(service),
        }
    }

    fn identifier(&self) -> String {
        self.id.clone()
    }

    fn key(&self) -> String {
        self.key.clone()
    }

    fn is_enabled(&self) -> bool {
        self.enabled
    }

    fn is_active(&self) -> bool {
        self.active
    }

    async fn status(&self) -> Result<(), ()> {
        Ok(())
    }

    async fn start(&self) -> Result<(), ()> {
        Ok(())
    }

    async fn stop(&self) -> Result<(), ()> {
        Ok(())
    }

    async fn restart(&self) -> Result<(), ()> {
        Ok(())
    }

    async fn start_mut(&mut self) -> Result<(), ()> {
        self.active = true;
        Ok(())
    }

    async fn stop_mut(&mut self) -> Result<(), ()> {
        self.active = false;
        Ok(())
    }

    async fn restart_mut(&mut self) -> Result<(), ()> {
        self.active = false;
        self.active = true;
        Ok(())
    }
}

#[tokio::test]
async fn test_service_registration() {
    let mut services = Services::new();

    let mock_service = Arc::new(MockService {
        id: "test-service".to_string(),
        key: "test-key".to_string(),
        enabled: true,
        active: false,
    });

    services.add(mock_service).await;

    assert!(services.get("test-service").is_some());
}

#[tokio::test]
async fn test_service_get() {
    let mut services = Services::new();

    let mock_service = Arc::new(MockService {
        id: "get-test".to_string(),
        key: "get-key".to_string(),
        enabled: true,
        active: true,
    });

    services.add(mock_service).await;

    let retrieved = services.get("get-test");
    assert!(retrieved.is_some());

    let reg_service = retrieved.unwrap();
    assert_eq!(reg_service.identifier, "get-test");
    assert_eq!(reg_service.key, "get-key");
    assert!(reg_service.enabled);
    assert!(reg_service.active);
}

#[tokio::test]
async fn test_service_get_mut() {
    let mut services = Services::new();

    let mock_service = Arc::new(MockService {
        id: "mut-test".to_string(),
        key: "mut-key".to_string(),
        enabled: true,
        active: false,
    });

    services.add(mock_service).await;

    let retrieved = services.get_mut("mut-test");
    assert!(retrieved.is_some());
}

#[tokio::test]
async fn test_service_find_by_key() {
    let mut services = Services::new();

    let mock_service = Arc::new(MockService {
        id: "find-test".to_string(),
        key: "find-key".to_string(),
        enabled: true,
        active: true,
    });

    services.add(mock_service).await;

    let found = services.find("find-key");
    assert!(found.is_some());

    let reg_service = found.unwrap();
    assert_eq!(reg_service.identifier, "find-test");
    assert_eq!(reg_service.key, "find-key");
}

#[tokio::test]
async fn test_service_remove() {
    let mut services = Services::new();

    let mock_service = Arc::new(MockService {
        id: "remove-test".to_string(),
        key: "remove-key".to_string(),
        enabled: true,
        active: false,
    });

    services.add(mock_service).await;
    assert!(services.get("remove-test").is_some());
    assert!(services.find("remove-key").is_some());

    services.remove("remove-test");

    assert!(services.get("remove-test").is_none());
    assert!(services.find("remove-key").is_none());
}

#[tokio::test]
async fn test_service_list() {
    let mut services = Services::new();

    let service1 = Arc::new(MockService {
        id: "service1".to_string(),
        key: "key1".to_string(),
        enabled: true,
        active: true,
    });

    let service2 = Arc::new(MockService {
        id: "service2".to_string(),
        key: "key2".to_string(),
        enabled: false,
        active: false,
    });

    services.add(service1).await;
    services.add(service2).await;

    let list: Vec<_> = services.list().collect();
    assert_eq!(list.len(), 2);

    let identifiers: Vec<String> = list.iter().map(|(id, _)| (*id).clone()).collect();
    assert!(identifiers.contains(&"service1".to_string()));
    assert!(identifiers.contains(&"service2".to_string()));
}

#[tokio::test]
async fn test_service_list_mut() {
    let mut services = Services::new();

    let service1 = Arc::new(MockService {
        id: "service1".to_string(),
        key: "key1".to_string(),
        enabled: true,
        active: false,
    });

    services.add(service1).await;

    let mut_list: Vec<_> = services.list_mut().collect();
    assert_eq!(mut_list.len(), 1);
}

#[tokio::test]
async fn test_multiple_services() {
    let mut services = Services::new();

    for i in 0..5 {
        let service = Arc::new(MockService {
            id: format!("service-{}", i),
            key: format!("key-{}", i),
            enabled: i % 2 == 0,
            active: i % 3 == 0,
        });
        services.add(service).await;
    }

    assert_eq!(services.list().count(), 5);

    for i in 0..5 {
        assert!(services.get(&format!("service-{}", i)).is_some());
        assert!(services.find(&format!("key-{}", i)).is_some());
    }
}

#[tokio::test]
async fn test_service_mut_registration() {
    let mut services = Services::new();

    let mock_service = Arc::new(Mutex::new(MockService {
        id: "mut-service".to_string(),
        key: "mut-key".to_string(),
        enabled: true,
        active: false,
    }));

    services
        .add_mut(mock_service)
        .await
        .expect("Failed to add mutable service");

    let retrieved = services.get("mut-service");
    assert!(retrieved.is_some());
    assert_eq!(retrieved.unwrap().key, "mut-key");
}

#[tokio::test]
async fn test_registry_service_status() {
    let mut services = Services::new();

    let mock_service = Arc::new(MockService {
        id: "status-test".to_string(),
        key: "status-key".to_string(),
        enabled: true,
        active: true,
    });

    services.add(mock_service).await;

    let registry_service = services.get("status-test").unwrap();
    let status_result = registry_service.status().await;
    assert!(status_result.is_ok());
}

#[tokio::test]
async fn test_registry_service_lifecycle() {
    let mut services = Services::new();

    let mock_service = Arc::new(Mutex::new(MockService {
        id: "lifecycle-test".to_string(),
        key: "lifecycle-key".to_string(),
        enabled: true,
        active: false,
    }));

    services
        .add_mut(mock_service)
        .await
        .expect("Failed to add mutable service");

    let registry_service = services.get_mut("lifecycle-test").unwrap();

    let init_result = registry_service.init().await;
    assert!(init_result.is_ok());

    let start_result = registry_service.start().await;
    assert!(start_result.is_ok());

    let stop_result = registry_service.stop().await;
    assert!(stop_result.is_ok());

    let restart_result = registry_service.restart().await;
    assert!(restart_result.is_ok());
}

#[tokio::test]
async fn test_service_call() {
    let mut services = Services::new();

    let mock_service = Arc::new(MockService {
        id: "call-test".to_string(),
        key: "call-key".to_string(),
        enabled: true,
        active: true,
    });

    services.add(mock_service).await;

    let registry_service = services.get_mut("call-test").unwrap();
    let action = What::Characteristic("test-action".to_string());
    let result = registry_service.call(&action, &None).await;

    match result {
        Ok(val) => assert!(val.is_none()),
        Err(_) => panic!("Expected Ok result"),
    }
}
