//! API Compatibility Tests
//!
//! These tests ensure that the public API remains stable and backwards compatible.
//! Any changes that break these tests indicate a breaking change to the public API.

#![allow(clippy::redundant_pattern_matching)]
#![cfg(feature = "platform")]

use product_os_content::*;
use serde_json::{json, Map};
use chrono::Utc;
use uuid::Uuid;

/// Test that all public enums can be constructed and used
#[test]
fn test_enum_construction() {
    // ProductOSContentError variants
    let _ = ProductOSContentError::StoreError("test".to_string());
    let _ = ProductOSContentError::DoesNotExist("test".to_string());
    let _ = ProductOSContentError::ProcessingError("test".to_string());
    let _ = ProductOSContentError::AuthenticationError("test".to_string());
    
    // ProductOSContentMarkup variants
    let _markup = ProductOSContentMarkup::MarkDown;
    
    // ProductOSContentOverrideType variants
    let _override = ProductOSContentOverrideType::Asset;
    let _override = ProductOSContentOverrideType::Template;
    let _override = ProductOSContentOverrideType::Append;
    let _override = ProductOSContentOverrideType::Prepend;
    
    // ProductOSContentWorkflowState variants
    let _state = ProductOSContentWorkflowState::Draft;
    let _state = ProductOSContentWorkflowState::Sandbox;
    let _state = ProductOSContentWorkflowState::Live;
    let _state = ProductOSContentWorkflowState::Archived;
    let _state = ProductOSContentWorkflowState::Custom("custom".to_string());
    
    // ProductOSContentAssetType variants
    let _asset_type = ProductOSContentAssetType::Content;
    let _asset_type = ProductOSContentAssetType::Source;
    let _asset_type = ProductOSContentAssetType::Media(ProductOSContentMediaType::Image);
    let _asset_type = ProductOSContentAssetType::Applet;
    let _asset_type = ProductOSContentAssetType::View;
    let _asset_type = ProductOSContentAssetType::Error(404);
    
    // ProductOSContentMediaType variants
    let _media = ProductOSContentMediaType::Image;
    let _media = ProductOSContentMediaType::Video;
    let _media = ProductOSContentMediaType::Audio;
    let _media = ProductOSContentMediaType::Font;
    let _media = ProductOSContentMediaType::Binary;
    let _media = ProductOSContentMediaType::Text;
    let _media = ProductOSContentMediaType::Unknown;
    
    // ProductOSContentFormat variants
    let _format = ProductOSContentFormat::Binary;
    let _format = ProductOSContentFormat::Text;
    let _format = ProductOSContentFormat::Block;
}

/// Test that struct default implementations work
#[test]
fn test_struct_defaults() {
    let site = ProductOSContentSite::default();
    assert_eq!(site.domain, "");
    assert_eq!(site.base_path, "");
    
    let template = ProductOSContentTemplate::default();
    assert_eq!(template.content_type, "");
    
    let asset = ProductOSContentAsset::default();
    assert_eq!(asset.reference, "");
    assert_eq!(asset.path, "");
    assert!(matches!(asset.state, ProductOSContentWorkflowState::Draft));
    
    let analytics = ProductOSContentAnalytics::default();
    assert_eq!(analytics.requests, 0);
    assert_eq!(analytics.impressions, 0);
    assert_eq!(analytics.likes, 0);
}

/// Test that all public struct fields are accessible
#[test]
fn test_struct_field_access() {
    // ProductOSContentSite
    let mut site = ProductOSContentSite {
        identifier: Uuid::new_v4(),
        domain: "example.com".to_string(),
        base_path: "/content".to_string(),
    };
    assert_eq!(site.domain, "example.com");
    site.domain = "newdomain.com".to_string();
    assert_eq!(site.domain, "newdomain.com");
    
    // ProductOSContentTemplate
    let mut template = ProductOSContentTemplate {
        identifier: Uuid::new_v4(),
        content_type: "text/html".to_string(),
        layout: json!({"header": "value"}),
        default_content_elements: Map::new(),
        format: ProductOSContentFormat::Text,
    };
    assert_eq!(template.content_type, "text/html");
    template.content_type = "application/json".to_string();
    assert_eq!(template.content_type, "application/json");
    
    // ProductOSContentAsset
    let mut asset = ProductOSContentAsset {
        identifier: Uuid::new_v4(),
        site: Uuid::new_v4(),
        state: ProductOSContentWorkflowState::Live,
        reference: "ref".to_string(),
        template: None,
        data: None,
        content_elements: Map::new(),
        content_element_template_overrides: Default::default(),
        format: ProductOSContentFormat::Text,
        path: "/test".to_string(),
        content_kind: Some(ProductOSContentAssetType::Content),
        content_type: Some("text/html".to_string()),
        markup: Some(ProductOSContentMarkup::MarkDown),
        auth_app_id: None,
        scopes: None,
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };
    assert_eq!(asset.path, "/test");
    asset.path = "/new_path".to_string();
    assert_eq!(asset.path, "/new_path");
    
    // ProductOSContentAnalytics
    let mut analytics = ProductOSContentAnalytics {
        asset: Uuid::new_v4(),
        requests: 100,
        impressions: 200,
        likes: 50,
    };
    assert_eq!(analytics.requests, 100);
    analytics.requests = 150;
    assert_eq!(analytics.requests, 150);
}

/// Test that enums can be serialized and deserialized
#[test]
fn test_enum_serialization() {
    // ProductOSContentMarkup
    let markup = ProductOSContentMarkup::MarkDown;
    let json = serde_json::to_string(&markup).unwrap();
    let deserialized: ProductOSContentMarkup = serde_json::from_str(&json).unwrap();
    assert!(matches!(deserialized, ProductOSContentMarkup::MarkDown));
    
    // ProductOSContentOverrideType
    let override_type = ProductOSContentOverrideType::Append;
    let json = serde_json::to_string(&override_type).unwrap();
    let deserialized: ProductOSContentOverrideType = serde_json::from_str(&json).unwrap();
    assert!(matches!(deserialized, ProductOSContentOverrideType::Append));
    
    // ProductOSContentWorkflowState
    let state = ProductOSContentWorkflowState::Live;
    let json = serde_json::to_string(&state).unwrap();
    let deserialized: ProductOSContentWorkflowState = serde_json::from_str(&json).unwrap();
    assert!(matches!(deserialized, ProductOSContentWorkflowState::Live));
    
    // ProductOSContentAssetType
    let asset_type = ProductOSContentAssetType::Error(404);
    let json = serde_json::to_string(&asset_type).unwrap();
    let deserialized: ProductOSContentAssetType = serde_json::from_str(&json).unwrap();
    match deserialized {
        ProductOSContentAssetType::Error(code) => assert_eq!(code, 404),
        _ => panic!("Wrong variant"),
    }
    
    // ProductOSContentFormat
    let format = ProductOSContentFormat::Text;
    let json = serde_json::to_string(&format).unwrap();
    let deserialized: ProductOSContentFormat = serde_json::from_str(&json).unwrap();
    assert!(matches!(deserialized, ProductOSContentFormat::Text));
}

/// Test that ProductOSContentFormat::from_str works as expected
#[test]
fn test_content_format_from_str() {
    assert!(matches!(
        ProductOSContentFormat::from_str("Binary"),
        ProductOSContentFormat::Binary
    ));
    assert!(matches!(
        ProductOSContentFormat::from_str("Text"),
        ProductOSContentFormat::Text
    ));
    assert!(matches!(
        ProductOSContentFormat::from_str("Block"),
        ProductOSContentFormat::Block
    ));
}

/// Test that ProductOSContentFormat::try_from_str provides non-panicking alternative
#[test]
fn test_content_format_try_from_str() {
    assert!(matches!(
        ProductOSContentFormat::try_from_str("Binary"),
        Some(ProductOSContentFormat::Binary)
    ));
    assert!(matches!(
        ProductOSContentFormat::try_from_str("Text"),
        Some(ProductOSContentFormat::Text)
    ));
    assert!(matches!(
        ProductOSContentFormat::try_from_str("Block"),
        Some(ProductOSContentFormat::Block)
    ));
    assert!(matches!(
        ProductOSContentFormat::try_from_str("Invalid"),
        None
    ));
}

/// Test that panic on invalid format string is expected behavior
#[test]
#[should_panic(expected = "Unknown content format")]
fn test_content_format_from_str_panic() {
    ProductOSContentFormat::from_str("Invalid");
}

/// Test that Display trait works for enums
#[test]
fn test_enum_display() {
    let state = ProductOSContentWorkflowState::Live;
    let display = format!("{}", state);
    assert!(display.contains("Live"));
    
    let asset_type = ProductOSContentAssetType::Content;
    let display = format!("{}", asset_type);
    assert!(display.contains("Content"));
    
    let media_type = ProductOSContentMediaType::Image;
    let display = format!("{}", media_type);
    assert!(display.contains("Image"));
    
    let format = ProductOSContentFormat::Text;
    let display = format!("{}", format);
    assert!(display.contains("Text"));
}

/// Test that Debug trait works for all public types
#[test]
fn test_debug_implementations() {
    let error = ProductOSContentError::StoreError("test".to_string());
    let debug = format!("{:?}", error);
    assert!(debug.contains("StoreError"));
    
    let markup = ProductOSContentMarkup::MarkDown;
    let debug = format!("{:?}", markup);
    assert!(debug.contains("MarkDown"));
    
    let site = ProductOSContentSite::default();
    let debug = format!("{:?}", site);
    assert!(debug.contains("ProductOSContentSite"));
    
    let template = ProductOSContentTemplate::default();
    let debug = format!("{:?}", template);
    assert!(debug.contains("ProductOSContentTemplate"));
    
    let asset = ProductOSContentAsset::default();
    let debug = format!("{:?}", asset);
    assert!(debug.contains("ProductOSContentAsset"));
    
    let analytics = ProductOSContentAnalytics::default();
    let debug = format!("{:?}", analytics);
    assert!(debug.contains("ProductOSContentAnalytics"));
}

/// Test that Clone trait works for enums that derive it
#[test]
fn test_clone_implementations() {
    let markup = ProductOSContentMarkup::MarkDown;
    let cloned = markup.clone();
    assert!(matches!(cloned, ProductOSContentMarkup::MarkDown));
    
    let override_type = ProductOSContentOverrideType::Prepend;
    let cloned = override_type.clone();
    assert!(matches!(cloned, ProductOSContentOverrideType::Prepend));
    
    let state = ProductOSContentWorkflowState::Sandbox;
    let cloned = state.clone();
    assert!(matches!(cloned, ProductOSContentWorkflowState::Sandbox));
    
    let asset_type = ProductOSContentAssetType::View;
    let cloned = asset_type.clone();
    assert!(matches!(cloned, ProductOSContentAssetType::View));
    
    let media_type = ProductOSContentMediaType::Video;
    let cloned = media_type.clone();
    assert!(matches!(cloned, ProductOSContentMediaType::Video));
    
    let format = ProductOSContentFormat::Block;
    let cloned = format.clone();
    assert!(matches!(cloned, ProductOSContentFormat::Block));
}

