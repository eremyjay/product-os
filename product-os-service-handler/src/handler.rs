use std::sync::Arc;
use parking_lot::Mutex;
use product_os_command_control::ProductOSController;
use product_os_store::ProductOSRelationalStore;

/// Product OS Service Handler
///
/// REST service handler for database tables using the FeathersJS protocol.
///
/// # Overview
///
/// The handler exposes the following FeathersJS service operations.
/// - **find**: Query multiple records with pagination
/// - **get**: Retrieve a single record by ID
/// - **create**: Insert new records
/// - **patch**: Partially update existing records
/// - **remove**: Delete records
///
/// # Example
///
/// ```rust,no_run
/// use std::sync::Arc;
/// use parking_lot::Mutex;
/// use product_os_service_handler::ProductOSServiceHandler;
/// # use product_os_command_control::ProductOSController;
///
/// # async fn example(controller: Arc<Mutex<ProductOSController>>) {
/// let service = ProductOSServiceHandler::new(
///     "users".to_string(),
///     "/api/users".to_string(),
///     "users".to_string(),
///     "id".to_string(),
///     controller
/// );
/// # }
/// ```
pub struct ProductOSServiceHandler {
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) table_name: String,
    pub(crate) identifier_name: String,
    pub(crate) controller: Option<Arc<Mutex<ProductOSController>>>,
    pub(crate) store: Arc<ProductOSRelationalStore>,
    pub(crate) default_limit: Option<u32>,
    pub(crate) default_offset: Option<u32>,
}

impl ProductOSServiceHandler {
    /// Create a new service handler
    ///
    /// # Arguments
    ///
    /// * `name` - The service name (e.g., "users")
    /// * `path` - The URL path for the service (e.g., "/api/users")
    /// * `table_name` - The database table name
    /// * `identifier_name` - The primary key column name (e.g., "id")
    /// * `controller` - Reference to the ProductOS controller
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// # use std::sync::Arc;
    /// # use parking_lot::Mutex;
    /// # use product_os_service_handler::ProductOSServiceHandler;
    /// # use product_os_command_control::ProductOSController;
    /// # async fn example(controller: Arc<Mutex<ProductOSController>>) {
    /// let service = ProductOSServiceHandler::new(
    ///     "products".to_string(),
    ///     "/api/products".to_string(),
    ///     "products".to_string(),
    ///     "product_id".to_string(),
    ///     controller
    /// );
    /// # }
    /// ```
    pub fn new(
        name: String,
        path: String,
        table_name: String,
        identifier_name: String,
        controller: Arc<Mutex<ProductOSController>>,
    ) -> Self {
        let controller_unlocked = Arc::clone(&controller);
        let mut controller_locked = controller_unlocked.lock();

        let store = controller_locked.get_relational_store();
        // Match product-os-store RelationalStore config defaults (see store README).
        let default_limit = Some(100);
        let default_offset = Some(0);

        Self {
            name,
            path,
            table_name,
            identifier_name,
            controller: Some(controller),
            store,
            default_limit,
            default_offset,
        }
    }

    /// Load the service into a router
    ///
    /// Registers the service with the ProductOS controller and
    /// adds the necessary routes to the router.
    ///
    /// # Arguments
    ///
    /// * `router` - Mutable reference to the ProductOS router
    pub async fn load_service(self, router: &mut product_os_routing::backend::ProductOSRouter) {
        if let Some(ctr) = self.controller.clone() {
            let controller_unlocked = Arc::clone(&ctr);
            let mut controller = controller_unlocked.lock();

            let path = self.get_path();
            let name = self.get_identifier_name();

            let service_arc = Arc::new(self);

            controller.add_feature(service_arc.clone(), path, router).await;


        }
    }

    /// Get a reference to the relational store
    pub fn get_store(&self) -> Arc<ProductOSRelationalStore> {
        Arc::clone(&self.store)
    }

    /// Get the database table name
    pub fn get_table_name(&self) -> &str {
        &self.table_name
    }

    /// Get the identifier column name
    pub fn get_identifier_name(&self) -> &str {
        &self.identifier_name
    }

    /// Get the service path
    pub fn get_path(&self) -> &str {
        &self.path
    }

    /// Get the default query limit
    pub fn get_default_limit(&self) -> Option<u32> {
        self.default_limit
    }

    /// Get the default query offset
    pub fn get_default_offset(&self) -> Option<u32> {
        self.default_offset
    }
}




