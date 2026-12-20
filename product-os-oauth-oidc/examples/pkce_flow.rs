//! PKCE Flow Example
//!
//! This example demonstrates the Proof Key for Code Exchange (PKCE) flow,
//! which is recommended for public clients like mobile apps and SPAs.

use chrono::Duration;
use oxide_auth::endpoint::Scope;
use std::str::FromStr;
use url::Url;

use product_os_oauth_oidc::{ProductOSOIDC2Client, ProductOSOIDCClientAuthenticationMethod};

fn main() {
    println!("PKCE (Proof Key for Code Exchange) Flow Example");
    println!("================================================\n");

    // Step 1: Create a public client (no client secret)
    println!("Step 1: Create Public Client");
    println!("-----------------------------");
    let client = ProductOSOIDC2Client::new_public(
        "mobile_app".to_string(),
        "my_mobile_app".to_string(),
        Url::from_str("myapp://oauth/callback").unwrap(),
        Scope::from_str("openid profile email").unwrap(),
        Duration::minutes(10),
        Duration::minutes(30),
        Duration::days(14),
    );
    println!("✓ Created public client: {}", client.get_client_id());
    println!();

    // Step 2: Client generates code verifier and challenge
    println!("Step 2: Generate PKCE Code Verifier and Challenge");
    println!("--------------------------------------------------");
    // In a real implementation, use a cryptographically secure random generator
    let code_verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    println!("Code Verifier: {}", code_verifier);

    // Hash the verifier with SHA256 and base64url encode it
    // code_challenge = BASE64URL(SHA256(code_verifier))
    let code_challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    let code_challenge_method = "S256"; // or "plain" for less secure option
    println!("Code Challenge: {}", code_challenge);
    println!("Challenge Method: {}", code_challenge_method);
    println!();

    // Step 3: Authorization Request
    println!("Step 3: Authorization Request");
    println!("------------------------------");
    println!("Client redirects user to authorization endpoint with:");
    println!("  response_type=code");
    println!("  client_id={}", client.get_client_id());
    println!("  redirect_uri=myapp://oauth/callback");
    println!("  scope=openid profile email");
    println!("  code_challenge={}", code_challenge);
    println!("  code_challenge_method={}", code_challenge_method);
    println!("  state=<random_state_value>");
    println!();

    // Step 4: User Authentication & Consent
    println!("Step 4: User Authenticates and Grants Consent");
    println!("----------------------------------------------");
    println!("User logs in and approves requested scopes");
    println!("Server generates authorization code");
    println!();

    // Step 5: Authorization Response
    println!("Step 5: Authorization Response");
    println!("-------------------------------");
    let auth_code = "SplxlOBeZQQYbYS6WxSbIA";
    println!("Server redirects back with:");
    println!("  code={}", auth_code);
    println!("  state=<same_state_value>");
    println!();

    // Step 6: Token Request
    println!("Step 6: Token Request");
    println!("----------------------");
    println!("Client exchanges authorization code for tokens:");
    println!("  grant_type=authorization_code");
    println!("  code={}", auth_code);
    println!("  client_id={}", client.get_client_id());
    println!("  redirect_uri=myapp://oauth/callback");
    println!("  code_verifier={}", code_verifier);
    println!();

    // Step 7: Server Validates PKCE
    println!("Step 7: Server Validates PKCE");
    println!("------------------------------");
    println!("Server:");
    println!("  1. Retrieves stored code_challenge and method");
    println!("  2. Hashes provided code_verifier");
    println!("  3. Compares hash with stored code_challenge");
    println!("  4. If match, issues tokens");
    println!();

    // Step 8: Token Response
    println!("Step 8: Token Response");
    println!("----------------------");
    println!("Server responds with:");
    println!("{{");
    println!("  \"access_token\": \"eyJhbGciOiJSUzI1NiIs...\",");
    println!("  \"token_type\": \"Bearer\",");
    println!("  \"expires_in\": 1800,");
    println!("  \"refresh_token\": \"8xLOxBtZp8...\",");
    println!("  \"id_token\": \"eyJhbGciOiJSUzI1NiIs...\"");
    println!("}}");
    println!();

    println!("✅ PKCE Flow Complete!");
    println!();
    println!("Benefits of PKCE:");
    println!("  ✓ Protects against authorization code interception");
    println!("  ✓ No client secret needed (safe for public clients)");
    println!("  ✓ Recommended for mobile apps and SPAs");
    println!("  ✓ Can be used with confidential clients too");
}
