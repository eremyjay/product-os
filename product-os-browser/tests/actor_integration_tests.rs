//! Integration tests for the actor system
//!
//! These tests verify actor lifecycle, registration, and execution.

mod common;

use product_os_browser::{
    Actor, ActorScript, Actors, Behaviour, BehaviourKind, DefaultActor, DEFAULT_ACTOR_UUID,
};
use product_os_store::{KeyValueStore, ProductOSKeyValueStore};
use serde_json::json;
use std::sync::Arc;

fn create_test_store() -> Arc<ProductOSKeyValueStore> {
    Arc::new(ProductOSKeyValueStore::try_new(&KeyValueStore::default()).unwrap())
}

#[test]
fn test_actors_lifecycle() {
    // Create empty actor registry
    let actors = Actors::new();
    assert_eq!(actors.get_actors().len(), 0);

    // Add an actor
    let default_actor: Arc<dyn Actor> = Arc::new(DefaultActor::new());
    let actors = actors.add_actor(default_actor);
    assert_eq!(actors.get_actors().len(), 1);

    // Reset actors
    let actors = actors.reset_actors();
    assert_eq!(actors.get_actors().len(), 0);
}

#[test]
fn test_actors_registration_multiple() {
    let actors = Actors::new();

    // Add multiple actors
    let actor1: Arc<dyn Actor> = Arc::new(DefaultActor::new());
    let actor2: Arc<dyn Actor> = Arc::new(DefaultActor::new());
    let actor3: Arc<dyn Actor> = Arc::new(DefaultActor::new());

    let actors = actors.add_actor(actor1);
    let actors = actors.add_actor(actor2);
    let actors = actors.add_actor(actor3);

    assert_eq!(actors.get_actors().len(), 3);
}

#[test]
fn test_actors_get_by_identifier() {
    let actors = Actors::new();
    let default_actor: Arc<dyn Actor> = Arc::new(DefaultActor::new());
    let id = default_actor.get_identifier();

    let actors = actors.add_actor(default_actor);

    let result = actors.get_actor_by_identifier(&id);
    assert!(result.is_ok());

    let result = actors.get_actor_by_identifier("nonexistent");
    assert!(result.is_err());
}

#[tokio::test]
async fn test_actors_get_by_kind() {
    let actors = Actors::new();
    let default_actor: Arc<dyn Actor> = Arc::new(DefaultActor::new());

    let actors = actors.add_actor(default_actor);

    let result = actors.get_actors_by_kind(DEFAULT_ACTOR_UUID).await;
    assert_eq!(result.len(), 1);
}

#[test]
fn test_actor_script_default() {
    let script = ActorScript::default();

    assert_eq!(script.kind, "default");
    assert_eq!(script.actions.len(), 0);
    assert_eq!(script.continue_on_error, false);
    assert!(script.wait_time.is_none());
}

#[test]
fn test_actor_script_serialization() {
    let script = ActorScript::default();

    let json = serde_json::to_string(&script).unwrap();
    let deserialized: ActorScript = serde_json::from_str(&json).unwrap();

    assert_eq!(script.kind, deserialized.kind);
    assert_eq!(script.continue_on_error, deserialized.continue_on_error);
}

#[test]
fn test_create_actor_from_script_default() {
    let store = create_test_store();
    let script = ActorScript::default();

    let result = Actors::create_actor_from_script(store, script);
    assert!(result.is_ok());
}

#[test]
fn test_create_actor_from_script_invalid() {
    let store = create_test_store();
    let mut script = ActorScript::default();
    script.kind = "invalid_actor_kind".to_string();

    let result = Actors::create_actor_from_script(store, script);
    assert!(result.is_err());
}

#[test]
fn test_add_actor_by_script() {
    let store = create_test_store();
    let actors = Actors::new();
    let script = ActorScript::default();

    let result = actors.add_actor_by_script(script, store);
    assert!(result.is_ok());

    let actors = result.unwrap();
    assert_eq!(actors.get_actors().len(), 1);
}

#[test]
fn test_actors_new_from_actors() {
    let actor1: Arc<dyn Actor> = Arc::new(DefaultActor::new());
    let actor2: Arc<dyn Actor> = Arc::new(DefaultActor::new());
    let actors_vec = vec![actor1, actor2];

    let actors = Actors::new_from_actors(actors_vec);
    assert_eq!(actors.get_actors().len(), 2);
}

#[test]
fn test_actors_new_from_script() {
    let store = create_test_store();
    let scripts = vec![ActorScript::default(), ActorScript::default()];

    let actors = Actors::new_from_script(store, scripts);
    // Both scripts should create default actors
    assert_eq!(actors.get_actors().len(), 2);
}

#[test]
fn test_behaviour_creation() {
    let behaviour = Behaviour {
        kind: BehaviourKind::Human,
        typing_range: 50..150,
        waiting_range: 500..1500,
    };

    // Test delay generation
    let delay = behaviour.generate_delay(false);
    assert!(delay.as_millis() >= 500);
    assert!(delay.as_millis() <= 1500);

    let typing_delay = behaviour.generate_typing_delay();
    assert!(typing_delay.as_millis() >= 50);
    assert!(typing_delay.as_millis() <= 150);
}

#[test]
fn test_behaviour_with_gaussian_noise() {
    let behaviour = Behaviour {
        kind: BehaviourKind::Human,
        typing_range: 50..150,
        waiting_range: 500..1500,
    };

    // Generate multiple delays with gaussian noise
    let mut delays = Vec::new();
    for _ in 0..50 {
        let delay = behaviour.generate_delay(true);
        delays.push(delay.as_millis());
    }

    // Should have variation
    let min = delays.iter().min().unwrap();
    let max = delays.iter().max().unwrap();
    assert!(max > min); // Should have some variation
}

#[tokio::test]
async fn test_default_actor_properties() {
    let actor = DefaultActor::new();

    assert!(!actor.get_identifier().is_empty());

    let kind = actor.get_kind().await;
    assert_eq!(kind, DEFAULT_ACTOR_UUID);
}

#[test]
fn test_actor_script_with_actions() {
    let mut script = ActorScript::default();
    script.actions = vec![
        vec![json!("click"), json!("button")],
        vec![json!("wait"), json!(1000)],
    ];

    assert_eq!(script.actions.len(), 2);
}

#[test]
fn test_multiple_actors_different_identifiers() {
    let actors = Actors::new();
    let actor1: Arc<dyn Actor> = Arc::new(DefaultActor::new());
    let id = actor1.get_identifier();

    let actors = actors.add_actor(actor1);

    let result = actors.get_actor_by_identifier(&id);
    assert!(result.is_ok());

    let result = actors.get_actor_by_identifier("wrong");
    assert!(result.is_err());
}
