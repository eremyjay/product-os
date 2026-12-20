//! Integration tests for ProductOSContentPlatform
//!
//! These tests verify the main functionality without requiring a database connection.

#![cfg(feature = "platform")]
#![allow(clippy::field_reassign_with_default)]

use product_os_content::*;
use serde_json::{json, Map};
use std::collections::HashMap;
use chrono::Utc;
use uuid::Uuid;

/// Test creating a ProductOSContentSite
#[test]
fn test_create_site() {
    let site = ProductOSContentSite {
        identifier: Uuid::new_v4(),
        domain: "example.com".to_string(),
        base_path: "/content".to_string(),
    };
    
    assert_eq!(site.domain, "example.com");
    assert_eq!(site.base_path, "/content");
}

/// Test creating a ProductOSContentTemplate  
#[test]
fn test_create_template() {
    let mut default_elements = Map::new();
    default_elements.insert("title".to_string(), json!("Default Title"));
    default_elements.insert("body".to_string(), json!("Default Body"));
    
    let template = ProductOSContentTemplate {
        identifier: Uuid::new_v4(),
        content_type: "text/html".to_string(),
        layout: json!({"header": "Header Content", "footer": "Footer Content"}),
        default_content_elements: default_elements.clone(),
        format: ProductOSContentFormat::Text,
    };
    
    assert_eq!(template.content_type, "text/html");
    assert_eq!(template.default_content_elements.len(), 2);
    assert_eq!(template.default_content_elements.get("title").unwrap(), &json!("Default Title"));
}

/// Test creating a ProductOSContentAsset
#[test]
fn test_create_asset() {
    let site_id = Uuid::new_v4();
    let template_id = Uuid::new_v4();
    
    let mut content_elements = Map::new();
    content_elements.insert("title".to_string(), json!("Page Title"));
    content_elements.insert("content".to_string(), json!("Page Content"));
    
    let mut overrides = HashMap::new();
    overrides.insert("title".to_string(), ProductOSContentOverrideType::Asset);
    
    let asset = ProductOSContentAsset {
        identifier: Uuid::new_v4(),
        site: site_id,
        state: ProductOSContentWorkflowState::Live,
        reference: "home-page".to_string(),
        template: Some(template_id),
        data: None,
        content_elements: content_elements.clone(),
        content_element_template_overrides: overrides,
        format: ProductOSContentFormat::Text,
        path: "/home".to_string(),
        content_kind: Some(ProductOSContentAssetType::Content),
        content_type: Some("text/html".to_string()),
        markup: Some(ProductOSContentMarkup::MarkDown),
        auth_app_id: None,
        scopes: None,
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };
    
    assert_eq!(asset.site, site_id);
    assert_eq!(asset.template, Some(template_id));
    assert_eq!(asset.path, "/home");
    assert_eq!(asset.reference, "home-page");
    assert!(matches!(asset.state, ProductOSContentWorkflowState::Live));
    assert_eq!(asset.content_elements.len(), 2);
}

/// Test creating a ProductOSContentAnalytics
#[test]
fn test_create_analytics() {
    let asset_id = Uuid::new_v4();
    
    let analytics = ProductOSContentAnalytics {
        asset: asset_id,
        requests: 1000,
        impressions: 5000,
        likes: 250,
    };
    
    assert_eq!(analytics.asset, asset_id);
    assert_eq!(analytics.requests, 1000);
    assert_eq!(analytics.impressions, 5000);
    assert_eq!(analytics.likes, 250);
}

/// Test updating analytics metrics
#[test]
fn test_update_analytics() {
    let mut analytics = ProductOSContentAnalytics {
        asset: Uuid::new_v4(),
        requests: 100,
        impressions: 200,
        likes: 10,
    };
    
    // Simulate incrementing metrics
    analytics.requests += 1;
    analytics.impressions += 1;
    analytics.likes += 1;
    
    assert_eq!(analytics.requests, 101);
    assert_eq!(analytics.impressions, 201);
    assert_eq!(analytics.likes, 11);
}

/// Test workflow state transitions
#[test]
fn test_workflow_state_transitions() {
    let mut asset = ProductOSContentAsset::default();
    
    // Start in Draft
    assert!(matches!(asset.state, ProductOSContentWorkflowState::Draft));
    
    // Move to Sandbox
    asset.state = ProductOSContentWorkflowState::Sandbox;
    assert!(matches!(asset.state, ProductOSContentWorkflowState::Sandbox));
    
    // Move to Live
    asset.state = ProductOSContentWorkflowState::Live;
    assert!(matches!(asset.state, ProductOSContentWorkflowState::Live));
    
    // Move to Archived
    asset.state = ProductOSContentWorkflowState::Archived;
    assert!(matches!(asset.state, ProductOSContentWorkflowState::Archived));
    
    // Custom state
    asset.state = ProductOSContentWorkflowState::Custom("review".to_string());
    match asset.state {
        ProductOSContentWorkflowState::Custom(ref name) => assert_eq!(name, "review"),
        _ => panic!("Expected Custom state"),
    }
}

/// Test asset type variations
#[test]
fn test_asset_types() {
    let mut asset = ProductOSContentAsset::default();
    
    // Content type
    asset.content_kind = Some(ProductOSContentAssetType::Content);
    assert!(matches!(asset.content_kind, Some(ProductOSContentAssetType::Content)));
    
    // Source type
    asset.content_kind = Some(ProductOSContentAssetType::Source);
    assert!(matches!(asset.content_kind, Some(ProductOSContentAssetType::Source)));
    
    // Media types
    asset.content_kind = Some(ProductOSContentAssetType::Media(ProductOSContentMediaType::Image));
    match asset.content_kind {
        Some(ProductOSContentAssetType::Media(ProductOSContentMediaType::Image)) => {},
        _ => panic!("Expected Media(Image) type"),
    }
    
    asset.content_kind = Some(ProductOSContentAssetType::Media(ProductOSContentMediaType::Video));
    match asset.content_kind {
        Some(ProductOSContentAssetType::Media(ProductOSContentMediaType::Video)) => {},
        _ => panic!("Expected Media(Video) type"),
    }
    
    // View type
    asset.content_kind = Some(ProductOSContentAssetType::View);
    assert!(matches!(asset.content_kind, Some(ProductOSContentAssetType::View)));
    
    // Error type with status code
    asset.content_kind = Some(ProductOSContentAssetType::Error(404));
    match asset.content_kind {
        Some(ProductOSContentAssetType::Error(code)) => assert_eq!(code, 404),
        _ => panic!("Expected Error type"),
    }
    
    asset.content_kind = Some(ProductOSContentAssetType::Error(500));
    match asset.content_kind {
        Some(ProductOSContentAssetType::Error(code)) => assert_eq!(code, 500),
        _ => panic!("Expected Error type"),
    }
}

/// Test override types
#[test]
fn test_override_types() {
    let mut overrides = HashMap::new();
    
    overrides.insert("title".to_string(), ProductOSContentOverrideType::Asset);
    overrides.insert("subtitle".to_string(), ProductOSContentOverrideType::Template);
    overrides.insert("header".to_string(), ProductOSContentOverrideType::Append);
    overrides.insert("footer".to_string(), ProductOSContentOverrideType::Prepend);
    
    assert_eq!(overrides.len(), 4);
    assert!(matches!(overrides.get("title"), Some(ProductOSContentOverrideType::Asset)));
    assert!(matches!(overrides.get("subtitle"), Some(ProductOSContentOverrideType::Template)));
    assert!(matches!(overrides.get("header"), Some(ProductOSContentOverrideType::Append)));
    assert!(matches!(overrides.get("footer"), Some(ProductOSContentOverrideType::Prepend)));
}

/// Test format types
#[test]
fn test_format_types() {
    let text_format = ProductOSContentFormat::Text;
    assert!(matches!(text_format, ProductOSContentFormat::Text));
    
    let block_format = ProductOSContentFormat::Block;
    assert!(matches!(block_format, ProductOSContentFormat::Block));
    
    let binary_format = ProductOSContentFormat::Binary;
    assert!(matches!(binary_format, ProductOSContentFormat::Binary));
    
    // Test from_str
    let parsed = ProductOSContentFormat::from_str("Text");
    assert!(matches!(parsed, ProductOSContentFormat::Text));
    
    let parsed = ProductOSContentFormat::from_str("Block");
    assert!(matches!(parsed, ProductOSContentFormat::Block));
    
    let parsed = ProductOSContentFormat::from_str("Binary");
    assert!(matches!(parsed, ProductOSContentFormat::Binary));
}

/// Test binary data handling
#[test]
fn test_binary_data() {
    let binary_data = vec![0u8, 1, 2, 3, 4, 255];
    
    let mut asset = ProductOSContentAsset::default();
    asset.format = ProductOSContentFormat::Binary;
    asset.data = Some(binary_data.clone());
    
    assert!(matches!(asset.format, ProductOSContentFormat::Binary));
    assert_eq!(asset.data.as_ref().unwrap(), &binary_data);
    assert_eq!(asset.data.as_ref().unwrap().len(), 6);
}

/// Test authentication fields
#[test]
fn test_authentication_fields() {
    let mut asset = ProductOSContentAsset::default();
    
    // No authentication
    assert!(asset.auth_app_id.is_none());
    assert!(asset.scopes.is_none());
    
    // With authentication
    asset.auth_app_id = Some("app123".to_string());
    asset.scopes = Some("read,write".to_string());
    
    assert_eq!(asset.auth_app_id.as_ref().unwrap(), "app123");
    assert_eq!(asset.scopes.as_ref().unwrap(), "read,write");
}

/// Test timestamp fields
#[test]
fn test_timestamps() {
    let now = Utc::now();
    let asset = ProductOSContentAsset {
        identifier: Uuid::new_v4(),
        site: Uuid::new_v4(),
        state: ProductOSContentWorkflowState::Draft,
        reference: "test".to_string(),
        template: None,
        data: None,
        content_elements: Map::new(),
        content_element_template_overrides: HashMap::new(),
        format: ProductOSContentFormat::Text,
        path: "/test".to_string(),
        content_kind: None,
        content_type: None,
        markup: None,
        auth_app_id: None,
        scopes: None,
        created_at: now,
        updated_at: now,
    };
    
    assert_eq!(asset.created_at, now);
    assert_eq!(asset.updated_at, now);
    
    // Timestamps should be comparable
    assert!(asset.created_at <= asset.updated_at);
}




