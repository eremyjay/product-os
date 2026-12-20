use crate::actor::persist_actor::{
    MatcherKind, PersistDirection, PersistForm, PersistKind, PersistRequest,
};
use crate::actor::BehaviourKind;
use product_os_request::Method;
use product_os_utilities::ProductOSError;
use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserBehaviour {
    pub kind: BehaviourKind,
    pub type_min: usize,
    pub type_max: usize,
    pub wait_min: usize,
    pub wait_max: usize,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ActorScriptKindPreDefined {
    Linear,
    Persist,
    Default,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActorScript {
    pub identifier: Option<String>,
    pub kind: String,
    pub behaviour: BrowserBehaviour,
    pub matcher: String,
    pub persist: Option<Vec<Persist>>,
    pub actions: Vec<Vec<serde_json::Value>>,
    pub continue_on_error: bool,
    pub wait_time: Option<usize>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Persist {
    pub name: String,
    pub kind: PersistKind,
    pub uri_matcher: Option<String>,
    pub domain: Option<String>,
    pub parent_domain_depth: Option<u8>,
    pub save: Option<bool>,
    pub save_key: Option<String>,
    pub restore: Option<bool>,
    pub restore_key: Option<String>,
    pub key_matcher: String,
    pub key_matcher_kind: MatcherKind,
    pub value_matcher: String,
    pub value_matcher_kind: MatcherKind,
    pub separator: Option<String>,
    pub form: Option<PersistForm>,
    pub direction: Option<PersistDirection>,
    pub method: Option<Method>,
}

impl ActorScript {
    pub fn get_request_persists(&self) -> Result<Option<Vec<PersistRequest>>, ProductOSError> {
        match &self.persist {
            None => Ok(None),
            Some(persists) => {
                let mut persist_requests = vec![];

                for persist in persists {
                    let uri_matcher = match &persist.uri_matcher {
                        None => Regex::new(".*")
                            .map_err(|e| ProductOSError::GenericError(e.to_string()))?,
                        Some(m) => Regex::new(m.as_str())
                            .map_err(|e| ProductOSError::GenericError(e.to_string()))?,
                    };
                    let key_matcher = Regex::new(persist.key_matcher.as_str())
                        .map_err(|e| ProductOSError::GenericError(e.to_string()))?;
                    let value_matcher = Regex::new(persist.value_matcher.as_str())
                        .map_err(|e| ProductOSError::GenericError(e.to_string()))?;

                    persist_requests.push(PersistRequest {
                        name: persist.name.to_owned(),
                        kind: persist.kind.to_owned(),
                        uri_matcher,
                        domain: persist.domain.to_owned().unwrap_or(String::from("...")),
                        parent_domain_depth: persist.parent_domain_depth.unwrap_or(0),
                        save_key: match &persist.save_key {
                            None => persist.key_matcher.to_owned(),
                            Some(k) => k.to_owned(),
                        },
                        save: persist.save.unwrap_or(true),
                        restore_key: match &persist.restore_key {
                            None => match &persist.save_key {
                                None => persist.key_matcher.to_owned(),
                                Some(k) => k.to_owned(),
                            },
                            Some(k) => k.to_owned(),
                        },
                        key_matcher,
                        key_matcher_kind: persist.key_matcher_kind.to_owned(),
                        restore: persist.restore.unwrap_or(true),
                        value_matcher,
                        value_matcher_kind: persist.value_matcher_kind.to_owned(),
                        separator: persist.separator.to_owned(),
                        form: persist.form.to_owned(),
                        direction: persist.direction.to_owned(),
                        method: persist.method.to_owned(),
                    });
                }

                Ok(Some(persist_requests))
            }
        }
    }
}

impl Default for ActorScript {
    fn default() -> Self {
        Self {
            identifier: None,
            kind: String::from("default"),
            behaviour: BrowserBehaviour {
                kind: BehaviourKind::Human,
                type_min: 0,
                type_max: 0,
                wait_min: 0,
                wait_max: 0,
            },
            matcher: "".to_string(),
            persist: None,
            actions: vec![],
            continue_on_error: false,
            wait_time: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_actor_script_default() {
        let script = ActorScript::default();
        assert_eq!(script.kind, "default");
        assert_eq!(script.actions.len(), 0);
        assert_eq!(script.continue_on_error, false);
    }

    #[test]
    fn test_actor_script_serialization() {
        let script = ActorScript::default();
        let json = serde_json::to_string(&script).unwrap();
        let deserialized: ActorScript = serde_json::from_str(&json).unwrap();
        assert_eq!(script.kind, deserialized.kind);
    }

    #[test]
    fn test_browser_behaviour_serialization() {
        let behaviour = BrowserBehaviour {
            kind: BehaviourKind::Human,
            type_min: 50,
            type_max: 150,
            wait_min: 500,
            wait_max: 1500,
        };

        let json = serde_json::to_string(&behaviour).unwrap();
        let deserialized: BrowserBehaviour = serde_json::from_str(&json).unwrap();
        assert_eq!(behaviour.type_min, deserialized.type_min);
        assert_eq!(behaviour.type_max, deserialized.type_max);
    }

    #[test]
    fn test_get_request_persists_none() {
        let script = ActorScript::default();
        let result = script.get_request_persists().unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_get_request_persists_valid() {
        let mut script = ActorScript::default();
        script.persist = Some(vec![Persist {
            name: "test_persist".to_string(),
            kind: PersistKind::Cookie,
            uri_matcher: Some(".*".to_string()),
            domain: Some("example.com".to_string()),
            parent_domain_depth: Some(0),
            save: Some(true),
            save_key: Some("test_key".to_string()),
            restore: Some(true),
            restore_key: Some("test_key".to_string()),
            key_matcher: ".*".to_string(),
            key_matcher_kind: MatcherKind::Contains,
            value_matcher: ".*".to_string(),
            value_matcher_kind: MatcherKind::Contains,
            separator: Some(";".to_string()),
            form: Some(PersistForm::Request),
            direction: Some(PersistDirection::Inbound),
            method: Some(Method::GET),
        }]);

        let result = script.get_request_persists().unwrap();
        assert!(result.is_some());
        let persists = result.unwrap();
        assert_eq!(persists.len(), 1);
        assert_eq!(persists[0].name, "test_persist");
    }

    #[test]
    fn test_get_request_persists_invalid_regex() {
        let mut script = ActorScript::default();
        script.persist = Some(vec![Persist {
            name: "test_persist".to_string(),
            kind: PersistKind::Cookie,
            uri_matcher: Some("[invalid regex".to_string()), // Invalid regex
            domain: Some("example.com".to_string()),
            parent_domain_depth: Some(0),
            save: Some(true),
            save_key: Some("test_key".to_string()),
            restore: Some(true),
            restore_key: Some("test_key".to_string()),
            key_matcher: ".*".to_string(),
            key_matcher_kind: MatcherKind::Contains,
            value_matcher: ".*".to_string(),
            value_matcher_kind: MatcherKind::Contains,
            separator: Some(";".to_string()),
            form: Some(PersistForm::Request),
            direction: Some(PersistDirection::Inbound),
            method: Some(Method::GET),
        }]);

        let result = script.get_request_persists();
        assert!(result.is_err());
    }

    #[test]
    fn test_persist_defaults() {
        let mut script = ActorScript::default();
        script.persist = Some(vec![Persist {
            name: "test".to_string(),
            kind: PersistKind::Cookie,
            uri_matcher: None,         // Should default to ".*"
            domain: None,              // Should default to "..."
            parent_domain_depth: None, // Should default to 0
            save: None,                // Should default to true
            save_key: None,
            restore: None, // Should default to true
            restore_key: None,
            key_matcher: "key".to_string(),
            key_matcher_kind: MatcherKind::Contains,
            value_matcher: "value".to_string(),
            value_matcher_kind: MatcherKind::Contains,
            separator: None,
            form: None,
            direction: None,
            method: None,
        }]);

        let result = script.get_request_persists().unwrap().unwrap();
        assert_eq!(result[0].domain, "...");
        assert_eq!(result[0].parent_domain_depth, 0);
        assert_eq!(result[0].save, true);
        assert_eq!(result[0].restore, true);
    }
}
