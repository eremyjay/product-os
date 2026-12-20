use crate::action::{Action, ActionMemory, ActionState, JsonAction};
use crate::actor::actor_script::{ActorScript, BrowserBehaviour};
use crate::actor::{Actor, Behaviour};
use regex::Regex;
use std::ops::Range;

use crate::request::Request;
use crate::response::ResponseContent;
use async_trait::async_trait;
use product_os_request::Method;
use product_os_routing::{BeforeResult, RequestData};
use product_os_server::{HeaderMap, StatusCode};
use product_os_utilities::ProductOSError;
use uuid::{uuid, Uuid};

pub const MULTI_STEP_ACTOR_UUID: Uuid = uuid!("d71c90ba-1179-401a-a0a3-045b8c977df8");

#[derive(Clone)]
pub struct MultiStepActor {
    identifier: String,
    behaviour: Behaviour,
    condition: Regex,
    actions: Vec<Action>,
    continue_on_error: bool,
    wait_time: Option<usize>,
    #[allow(dead_code)]
    specification: ActorScript,
}

impl Default for MultiStepActor {
    fn default() -> Self {
        Self {
            identifier: Uuid::new_v4().to_string(),
            behaviour: Behaviour::default(),
            condition: Regex::new(".*").unwrap(),
            actions: vec![],
            continue_on_error: false,
            wait_time: None,
            specification: ActorScript::default(),
        }
    }
}

impl MultiStepActor {
    pub fn new(
        identifier: String,
        behaviour: Behaviour,
        condition: Regex,
        actions: Vec<Action>,
        continue_on_error: bool,
        wait_time: Option<usize>,
    ) -> Self {
        Self {
            identifier: identifier.to_string(),
            specification: ActorScript {
                identifier: Some(identifier),
                kind: "multistep".to_string(),
                behaviour: BrowserBehaviour {
                    kind: behaviour.kind.to_owned(),
                    type_min: behaviour.typing_range.start,
                    type_max: behaviour.typing_range.end,
                    wait_min: behaviour.waiting_range.start,
                    wait_max: behaviour.waiting_range.end,
                },
                matcher: condition.to_string(),
                persist: None,
                actions: vec![],
                continue_on_error,
                wait_time,
            },
            behaviour,
            condition,
            actions,
            continue_on_error,
            wait_time,
        }
    }

    pub fn new_from_script(actor_script: ActorScript) -> Result<Self, ProductOSError> {
        let identifier = match actor_script.identifier {
            None => Uuid::new_v4().to_string(),
            Some(ref i) => i.to_owned(),
        };

        let rule = match Regex::new(actor_script.matcher.as_str()) {
            Ok(r) => r,
            Err(e) => {
                return Err(ProductOSError::GenericError(format!(
                    "Problem with script - regex {} invalid format: {}",
                    actor_script.matcher, e
                )))
            }
        };

        let behaviour = Behaviour {
            kind: actor_script.behaviour.kind.to_owned(),
            typing_range: Range {
                start: actor_script.behaviour.type_min.to_owned(),
                end: actor_script.behaviour.type_max.to_owned(),
            },
            waiting_range: Range {
                start: actor_script.behaviour.wait_min.to_owned(),
                end: actor_script.behaviour.wait_max.to_owned(),
            },
        };

        let mut actions = vec![];

        let mut action_counter = 0;
        for action_script in &actor_script.actions {
            action_counter += 1;
            if action_script.is_empty() {
                return Err(ProductOSError::GenericError(format!(
                    "Empty action given - position {}",
                    action_counter
                )));
            }

            let action = match JsonAction::json_array_to_action(action_script) {
                Ok(action) => action,
                Err(e) => {
                    return Err(ProductOSError::GenericError(format!(
                        "{} - position {}",
                        e, action_counter
                    )))
                }
            };

            actions.push(action);
        }

        let continue_on_error = actor_script.continue_on_error;

        Ok(Self {
            identifier,
            behaviour,
            condition: rule,
            actions,
            continue_on_error,
            wait_time: actor_script.wait_time,
            specification: actor_script.to_owned(),
        })
    }

    pub fn update_from_script(&mut self, actor_script: ActorScript) -> Result<(), ProductOSError> {
        let actor = MultiStepActor::new_from_script(actor_script)?;

        self.condition = actor.condition;
        self.behaviour = actor.behaviour;
        self.actions = actor.actions;
        self.continue_on_error = actor.continue_on_error;
        self.wait_time = actor.wait_time;
        Ok(())
    }
}

#[async_trait]
impl Actor for MultiStepActor {
    async fn init(&mut self) {
        // Do nothing
    }

    async fn check_response_content_valid(
        &self,
        _request: &Request,
        _response_content: &mut ResponseContent,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn act_on_response_content(
        &self,
        response_content: &mut ResponseContent,
        memory: &mut ActionMemory,
        input_action: &Option<Action>,
    ) -> Result<Option<Action>, ProductOSError> {
        let input_action = input_action.to_owned();

        if self
            .condition
            .is_match(response_content.get_request().url.as_str())
        {
            let mut action_counter = 0;

            loop {
                if action_counter >= self.actions.len() {
                    break;
                }

                // ();
                let action = match self.actions.get(action_counter) {
                    None => break,
                    Some(a) => a,
                };

                action_counter += 1;

                match action
                    .handle_input_action(&input_action, memory, action_counter)
                    .await
                {
                    Ok(state) => match state {
                        ActionState::Done => {}
                        ActionState::Continue => continue,
                    },
                    Err(e) => return Err(e),
                }

                match action
                    .act_on_response_content(response_content, memory, action_counter)
                    .await
                {
                    Ok(_) => {}
                    Err(_) => {
                        if self.continue_on_error {
                            continue;
                        } else {
                            break;
                        }
                    }
                }
            }
        }

        Ok(None)
    }

    async fn act_on_http_request(
        &self,
        _uri: &mut String,
        _method: &mut Method,
        _headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn act_on_http_response(
        &self,
        _status: &mut StatusCode,
        _headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
        _request_data: &RequestData,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn act_on_http_and_bypass(
        &self,
        _uri: &mut String,
        _method: &mut Method,
        _headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
    ) -> Result<Option<BeforeResult>, ProductOSError> {
        Ok(None)
    }

    async fn get_kind(&self) -> Uuid {
        MULTI_STEP_ACTOR_UUID
    }

    fn get_identifier(&self) -> String {
        self.identifier.to_owned()
    }
}
