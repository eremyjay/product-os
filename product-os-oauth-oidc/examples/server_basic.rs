//! Basic OAuth Server Example
//!
//! This example demonstrates how to set up a basic OAuth 2.0 server
//! with client registration and token issuance.

use chrono::Duration;
use oxide_auth::endpoint::Scope;
use std::str::FromStr;
use std::sync::Arc;
use url::Url;

use product_os_oauth_oidc::{
    setup_oidc_store, ProductOSOIDC2Client, ProductOSOIDCClientAuthenticationMethod,
    ProductOSOIDCServer,
};
use product_os_store::{ProductOSRelationalStore, RelationalKind, RelationalStore};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Use a connected SQLite store with the current Product OS configuration API.
    let store_config = RelationalStore {
        enabled: true,
        kind: RelationalKind::Sqlite,
        db_name: ":memory:".into(),
        pool_size: 1,
        ..Default::default()
    };
    let mut store = ProductOSRelationalStore::try_new(&store_config)?;
    store.connect().await?;
    let store = Arc::new(store);

    // Setup database tables
    println!("Setting up OAuth/OIDC database tables...");
    setup_oidc_store(store.clone()).await?;

    // Create server configuration
    let config = serde_json::json!({
        "issuer": "https://auth.example.com",
        "authorization_endpoint": "https://auth.example.com/authorize",
        "token_endpoint": "https://auth.example.com/token",
        "jwks_uri": "https://auth.example.com/jwks",
        "allowed_audiences": ["example-resource"],
        "token_signing_key_id": "example-oauth-v1",
        "token_signing_private_key": std::env::var("PRODUCT_OS_OAUTH_SIGNING_KEY_B64")?,
    });

    // Create the OAuth/OIDC server
    println!("Creating OAuth/OIDC server...");
    let server = ProductOSOIDCServer::new("example_auth_server".to_string(), config, store);
    let _jwks = server.jwks().await?;

    // Example: Create a confidential client
    let client = ProductOSOIDC2Client::new_secret(
        "web_app_client".to_string(),
        "example_app".to_string(),
        b"super_secret_client_secret".to_vec(),
        ProductOSOIDCClientAuthenticationMethod::SecretPost,
        Url::from_str("https://myapp.example.com/callback")?,
        Scope::from_str("openid profile email")?,
        Duration::minutes(15), // Transaction lifetime
        Duration::hours(1),    // Access token lifetime
        Duration::days(30),    // Refresh token lifetime
    );

    println!("Created confidential client: {}", client.get_client_id());
    println!("Set PRODUCT_OS_OAUTH_SIGNING_KEY_B64 to a stable ML-DSA-65 PKCS#8 key in base64.");

    // Example: Create a public client (for SPAs/mobile apps)
    let public_client = ProductOSOIDC2Client::new_public(
        "spa_client".to_string(),
        "example_app".to_string(),
        Url::from_str("https://spa.example.com/callback")?,
        Scope::from_str("openid profile")?,
        Duration::minutes(10),
        Duration::minutes(30),
        Duration::days(14),
    );

    println!("Created public client: {}", public_client.get_client_id());

    // In a real application, you would:
    // 1. Register these clients in the database
    // 2. Start an HTTP server with OAuth endpoints
    // 3. Handle authorization requests
    // 4. Issue and validate tokens

    println!("\nOAuth server setup complete!");
    println!("In a production environment, you would integrate this with:");
    println!("  - An HTTP server (e.g., axum, actix-web)");
    println!("  - User authentication system");
    println!("  - Persistent database (PostgreSQL, MySQL, etc.)");

    Ok(())
}
