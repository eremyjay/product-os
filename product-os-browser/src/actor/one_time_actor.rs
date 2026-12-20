use crate::action::{Action, ActionMemory, JsonAction};
use crate::{Actor, Request, ResponseContent};
use async_trait::async_trait;
use product_os_request::Method;
use product_os_routing::{BeforeResult, RequestData};
use product_os_server::{HeaderMap, StatusCode};
use product_os_utilities::ProductOSError;
use uuid::{uuid, Uuid};

pub const ONE_TIME_ACTOR_UUID: Uuid = uuid!("99cb1277-23f3-4bf7-9b49-1979e1d5a139");

#[derive(Clone)]
pub struct OneStepActor {
    identifier: String,
    action: Action,
}

impl OneStepActor {
    pub fn new(action: Action) -> Self {
        Self {
            identifier: Uuid::new_v4().to_string(),
            action,
        }
    }

    #[allow(dead_code)]
    pub fn new_from_json(action_json: Vec<serde_json::Value>) -> Self {
        let action =
            JsonAction::json_array_to_action(&action_json).unwrap_or_else(|_e| Action::default());

        Self {
            identifier: Uuid::new_v4().to_string(),
            action,
        }
    }
}

#[async_trait]
impl Actor for OneStepActor {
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
        _input_action: &Option<Action>,
    ) -> Result<Option<Action>, ProductOSError> {
        self.action
            .act_on_response_content(response_content, memory, 1)
            .await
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
        ONE_TIME_ACTOR_UUID
    }

    fn get_identifier(&self) -> String {
        self.identifier.to_string()
    }
}
