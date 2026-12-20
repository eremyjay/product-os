use crate::actor::default_actor::DEFAULT_ACTOR_UUID;
use crate::actor::multi_step_actor::MULTI_STEP_ACTOR_UUID;
use crate::actor::one_time_actor::{OneStepActor, ONE_TIME_ACTOR_UUID};
use crate::actor::persist_actor::{PersistActor, PERSIST_ACTOR_UUID};
use crate::actor::Actor;
use crate::{ActorScript, DefaultActor, MultiStepActor};
use product_os_store::ProductOSKeyValueStore;
use product_os_utilities::ProductOSError;
use std::sync::Arc;
use uuid::Uuid;

#[derive(Clone)]
pub struct Actors {
    actors: Vec<Arc<dyn Actor>>,
}

impl Default for Actors {
    fn default() -> Self {
        Self::new()
    }
}

impl Actors {
    pub fn new() -> Self {
        Self { actors: vec![] }
    }

    pub fn new_from_actors(actors: Vec<Arc<dyn Actor>>) -> Self {
        Self { actors }
    }

    pub fn new_from_script(
        store: Arc<ProductOSKeyValueStore>,
        actors_script: Vec<ActorScript>,
    ) -> Self {
        let mut actors: Vec<Arc<dyn Actor>> = vec![];

        for actor_script in actors_script {
            match Actors::create_actor_from_script(store.clone(), actor_script) {
                Ok(actor) => {
                    actors.push(actor);
                }
                Err(_e) => (),
            }
        }

        Self { actors }
    }

    pub fn add_actor(&self, actor: Arc<dyn Actor>) -> Actors {
        let mut actors = self.clone();
        actors.actors.push(actor);
        actors
    }

    pub fn add_actor_by_script(
        &self,
        actor_script: ActorScript,
        store: Arc<ProductOSKeyValueStore>,
    ) -> Result<Actors, ProductOSError> {
        match Actors::create_actor_from_script(store.clone(), actor_script) {
            Ok(actor) => {
                let mut actors = self.clone();
                actors.actors.push(actor.clone());
                Ok(actors)
            }
            Err(e) => Err(e),
        }
    }

    pub fn create_actor_from_script(
        store: Arc<ProductOSKeyValueStore>,
        actor_script: ActorScript,
    ) -> Result<Arc<dyn Actor>, ProductOSError> {
        match actor_script.kind.as_str() {
            "multistep" => match MultiStepActor::new_from_script(actor_script) {
                Ok(actor) => Ok(Arc::new(actor)),
                Err(e) => Err(e),
            },
            "default" => Ok(Arc::new(DefaultActor::new())),
            "persist" => match actor_script.get_request_persists() {
                Ok(None) => Err(ProductOSError::GenericError(String::from(
                    "Unable to find any request persists",
                ))),
                Ok(Some(persist_requests)) => Ok(Arc::new(PersistActor::new(
                    actor_script.identifier,
                    store.clone(),
                    persist_requests,
                ))),
                Err(e) => Err(e),
            },
            "onetime" => match actor_script.actions.first() {
                None => Err(ProductOSError::GenericError(String::from(
                    "One-time actor requires at least one action",
                ))),
                Some(action_json) => {
                    match crate::action::JsonAction::json_array_to_action(action_json) {
                        Ok(action) => Ok(Arc::new(OneStepActor::new(action))),
                        Err(e) => Err(ProductOSError::GenericError(format!(
                            "Invalid action for one-time actor: {:?}",
                            e
                        ))),
                    }
                }
            },
            _ => match Uuid::parse_str(actor_script.kind.as_str()) {
                Ok(uuid) => {
                    if uuid == DEFAULT_ACTOR_UUID {
                        Ok(Arc::new(DefaultActor::new()))
                    } else if uuid == MULTI_STEP_ACTOR_UUID {
                        match MultiStepActor::new_from_script(actor_script) {
                            Ok(actor) => Ok(Arc::new(actor)),
                            Err(e) => Err(e),
                        }
                    } else if uuid == PERSIST_ACTOR_UUID {
                        match actor_script.get_request_persists() {
                            Ok(None) => Err(ProductOSError::GenericError(String::from(
                                "Unable to find any request persists",
                            ))),
                            Ok(Some(persist_requests)) => Ok(Arc::new(PersistActor::new(
                                actor_script.identifier,
                                store.clone(),
                                persist_requests,
                            ))),
                            Err(e) => Err(e),
                        }
                    } else if uuid == ONE_TIME_ACTOR_UUID {
                        match actor_script.actions.first() {
                            None => Err(ProductOSError::GenericError(String::from(
                                "One-time actor requires at least one action",
                            ))),
                            Some(action_json) => {
                                match crate::action::JsonAction::json_array_to_action(action_json) {
                                    Ok(action) => Ok(Arc::new(OneStepActor::new(action))),
                                    Err(e) => Err(ProductOSError::GenericError(format!(
                                        "Invalid action for one-time actor: {:?}",
                                        e
                                    ))),
                                }
                            }
                        }
                    } else {
                        Err(ProductOSError::GenericError(String::from(
                            "Unknown or unsupported from script actor uuid",
                        )))
                    }
                }
                Err(e) => Err(ProductOSError::GenericError(format!(
                    "Problem with actor uuid: {:?}",
                    e
                ))),
            },
        }
    }

    pub fn reset_actors(&self) -> Actors {
        let mut actors = self.clone();
        actors.actors.clear();
        actors
    }

    pub fn get_actors(&self) -> &Vec<Arc<dyn Actor>> {
        &self.actors
    }

    pub fn get_actor_by_identifier(
        &self,
        identifier: &str,
    ) -> Result<Arc<dyn Actor>, ProductOSError> {
        for actor in &self.actors {
            if actor.get_identifier().as_str() == identifier {
                return Ok(actor.to_owned());
            }
        }

        Err(ProductOSError::GenericError(
            "No such identifier for an actor".to_string(),
        ))
    }

    pub async fn get_actors_by_kind(&self, kind: Uuid) -> Vec<Arc<dyn Actor>> {
        let mut actors = vec![];
        for actor in &self.actors {
            if actor.get_kind().await == kind {
                actors.push(actor.clone());
            }
        }
        actors
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_store::KeyValueStore;

    fn create_test_store() -> Arc<ProductOSKeyValueStore> {
        Arc::new(ProductOSKeyValueStore::try_new(&KeyValueStore::default()).unwrap())
    }

    #[test]
    fn test_actors_new() {
        let actors = Actors::new();
        assert_eq!(actors.get_actors().len(), 0);
    }

    #[test]
    fn test_actors_add_actor() {
        let actors = Actors::new();
        let default_actor: Arc<dyn Actor> = Arc::new(DefaultActor::new());

        let actors = actors.add_actor(default_actor);
        assert_eq!(actors.get_actors().len(), 1);
    }

    #[test]
    fn test_actors_reset_actors() {
        let actors = Actors::new();
        let default_actor: Arc<dyn Actor> = Arc::new(DefaultActor::new());

        let actors = actors.add_actor(default_actor);
        assert_eq!(actors.get_actors().len(), 1);

        let actors = actors.reset_actors();
        assert_eq!(actors.get_actors().len(), 0);
    }

    #[test]
    fn test_actors_get_actor_by_identifier() {
        let actors = Actors::new();
        let default_actor: Arc<dyn Actor> = Arc::new(DefaultActor::new());
        let id = default_actor.get_identifier();

        let actors = actors.add_actor(default_actor);
        let result = actors.get_actor_by_identifier(&id);
        assert!(result.is_ok());
    }

    #[test]
    fn test_actors_get_actor_by_identifier_not_found() {
        let actors = Actors::new();
        let result = actors.get_actor_by_identifier("nonexistent");
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_actors_get_actors_by_kind() {
        let actors = Actors::new();
        let default_actor: Arc<dyn Actor> = Arc::new(DefaultActor::new());

        let actors = actors.add_actor(default_actor);
        let result = actors.get_actors_by_kind(DEFAULT_ACTOR_UUID).await;
        assert_eq!(result.len(), 1);
    }

    #[test]
    fn test_create_actor_from_script_default() {
        let store = create_test_store();
        let mut script = ActorScript::default();
        script.identifier = Some("test".to_string());
        script.kind = "default".to_string();

        let result = Actors::create_actor_from_script(store, script);
        assert!(result.is_ok());
    }

    #[test]
    fn test_create_actor_from_script_invalid_kind() {
        let store = create_test_store();
        let mut script = ActorScript::default();
        script.identifier = Some("test".to_string());
        script.kind = "invalid_kind".to_string();

        let result = Actors::create_actor_from_script(store, script);
        assert!(result.is_err());
    }

    #[test]
    fn test_actors_new_from_actors() {
        let default_actor: Arc<dyn Actor> = Arc::new(DefaultActor::new());
        let actors_vec = vec![default_actor];

        let actors = Actors::new_from_actors(actors_vec);
        assert_eq!(actors.get_actors().len(), 1);
    }
}
