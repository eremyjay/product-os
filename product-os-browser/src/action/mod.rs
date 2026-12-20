mod array_function;
mod function;
mod json_action;

use crate::action::function::Function;
use crate::action::ActionState::{Continue, Done};
use crate::client::ResultFormat;
use crate::response::SearchResultFormat;
use crate::{Behaviour, ResponseContent, SearchKind, WindowSelect};
use product_os_utilities::ProductOSError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::str::FromStr;

pub use crate::action::array_function::ArrayFunction;
pub use json_action::{ActionParseDiagnostics, ActionParseNotice, JsonAction};

/// Resolve the persisted-action namespace without relying on the process working directory.
/// Operators can scope it with `PRODUCT_OS_BROWSER_ACTION_STORAGE_ROOT`; otherwise it lives in
/// the platform temporary directory. Names are deliberately a small filename subset.
fn action_storage_path(name: &str) -> Result<PathBuf, ProductOSError> {
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Err(ProductOSError::GenericError(
            "action save name must contain only letters, numbers, '_' or '-'".into(),
        ));
    }
    let root = std::env::var_os("PRODUCT_OS_BROWSER_ACTION_STORAGE_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("product-os-browser-actions"));
    std::fs::create_dir_all(&root).map_err(|e| {
        ProductOSError::GenericError(format!("failed to create action storage: {e}"))
    })?;
    Ok(root.join(format!("{name}.save")))
}

#[derive(PartialEq, Clone, Debug)]
pub enum ActionState {
    Done,
    Continue,
}

#[derive(PartialEq, Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionInstruction {
    GetContent,
    Step,
    Jump,
    Next,
    WaitForTestPositive,
    WaitForTestNegative,
    Open,
    Close,
    Switch,
    Wait,
    WaitFor,
    Click,
    Focus,
    TypeText,
    Select,
    ScrollTo,
    Memorize,
    Save,
    Forget,
    Erase,
    Alert,
    Echo,
    Search,
    SearchAll,
    Result,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionSearchKind {
    None,
    Value(Value),
    Kind(SearchKind),
    Function(Function),
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionResultFormat {
    Default,
    Value(Value),
    Format(SearchResultFormat),
    Function(Function),
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionSearch {
    Empty,
    String(String),
    Value(Value),
    Function(Function),
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionWhich {
    None,
    Number(i8),
    Value(Value),
    Function(Function),
}

impl ActionWhich {
    pub fn as_number(&self, memory: &mut ActionMemory) -> Result<i8, ProductOSError> {
        match &self {
            ActionWhich::None => Ok(-1),
            ActionWhich::Number(w) => Ok(w.to_owned() - 1),
            ActionWhich::Value(v) => match JsonAction::translate_which_position(v) {
                Ok(v) => Ok(v - 1),
                Err(e) => Err(e),
            },
            ActionWhich::Function(f) => {
                match Function::perform_function(None, f, memory) {
                    Ok(v) => match v {
                        Value::Number(which) => match which.as_i64() {
                            None => Err(ProductOSError::GenericError(format!(
                                "Invalid which position format for action given: {:?}",
                                which
                            ))),
                            Some(number) => {
                                if number > 0 {
                                    match i8::try_from(number) {
                                        Ok(value) => Ok(value - 1),
                                        Err(_) => Err(ProductOSError::GenericError(format!(
                                            "Invalid which position format for action given: {:?}",
                                            number
                                        ))),
                                    }
                                } else {
                                    Err(ProductOSError::GenericError(format!("Invalid which position less than zero for action given: {:?}", number)))
                                }
                            }
                        },
                        v => Err(ProductOSError::GenericError(format!(
                        "Error executing instruction - invalid which defined - wrong type: {:?}",
                        v
                    ))),
                    },
                    Err(_) => Ok(-1),
                }
            }
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionValue {
    NoValue,
    Value(Value),
    Function(Function),
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionVariable {
    Value(Value),
    #[allow(dead_code)]
    Function(Function),
}

#[derive(Clone, Debug, Serialize)]
pub struct ActionVariables {
    variables: Vec<ActionVariable>,
}

impl ActionVariables {
    pub fn new() -> Self {
        Self { variables: vec![] }
    }

    pub fn get(&self, pos: usize, memory: &mut ActionMemory) -> Option<Value> {
        match self.variables.get(pos) {
            None => None,
            Some(v) => match v {
                ActionVariable::Value(v) => match v {
                    Value::Null => None,
                    Value::Bool(b) => Some(Value::Bool(b.to_owned())),
                    Value::Number(n) => Some(Value::Number(n.to_owned())),
                    Value::String(s) => Some(Value::String(s.to_owned())),
                    Value::Array(a) => {
                        match ArrayFunction::perform_function_array(None, a, memory) {
                            Ok(v) => Some(v),
                            Err(v) => Some(v),
                        }
                    }
                    Value::Object(_o) => None,
                },
                ActionVariable::Function(f) => match Function::perform_function(None, f, memory) {
                    Ok(v) => Some(v),
                    Err(v) => Some(v),
                },
            },
        }
    }

    pub fn push(&mut self, value: Value) {
        self.variables.push(ActionVariable::Value(value));
    }
}

#[derive(Debug)]
pub struct ActionMemory {
    memory: HashMap<String, Value>,
}

impl Default for ActionMemory {
    fn default() -> Self {
        Self::new()
    }
}

impl ActionMemory {
    pub fn new() -> Self {
        Self {
            memory: HashMap::new(),
        }
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.memory.get(name)
    }

    pub fn insert(&mut self, name: String, value: Value) {
        self.memory.insert(name, value);
    }

    pub fn remove(&mut self, name: impl AsRef<str>) {
        self.memory.remove(name.as_ref());
    }

    pub fn clear(&mut self) {
        self.memory.clear();
    }

    #[cfg(test)]
    pub fn set(&mut self, name: String, value: Value) {
        self.insert(name, value);
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    pub instruction: ActionInstruction,
    pub search: ActionSearch,
    pub search_kind: ActionSearchKind,
    pub which: ActionWhich,
    pub result_format: ActionResultFormat,
    pub value: ActionValue,
    pub variables: ActionVariables,
    pub wait_time: Option<usize>,
    pub behaviour: Option<Behaviour>,
}

impl Default for Action {
    fn default() -> Self {
        Self {
            instruction: ActionInstruction::Next,
            search: ActionSearch::Empty,
            search_kind: ActionSearchKind::Kind(SearchKind::None),
            which: ActionWhich::None,
            result_format: ActionResultFormat::Default,
            value: ActionValue::NoValue,
            variables: ActionVariables::new(),
            wait_time: None,
            behaviour: None,
        }
    }
}

impl Action {
    pub async fn act_on_response_content(
        &self,
        response_content: &mut ResponseContent,
        memory: &mut ActionMemory,
        current_action_count: usize,
    ) -> Result<Option<Action>, ProductOSError> {
        let _next_action_count = current_action_count + 1;

        let instruction = &self.instruction;

        let search = match &self.search {
            ActionSearch::Empty => String::new(),
            ActionSearch::String(s) => s.to_owned(),
            ActionSearch::Value(v) => match JsonAction::translate_search_string(v) {
                Ok(k) => k,
                Err(e) => return Err(e),
            },
            ActionSearch::Function(f) => match Function::perform_function(None, f, memory) {
                Ok(v) => match v {
                    Value::String(s) => s,
                    v => {
                        return Err(ProductOSError::GenericError(format!("Error executing instruction - invalid search defined - wrong type: {:?}", v)));
                    }
                },
                Err(_) => String::new(),
            },
        };

        let search_kind = match &self.search_kind {
            ActionSearchKind::None => SearchKind::None,
            ActionSearchKind::Kind(k) => k.to_owned(),
            ActionSearchKind::Value(v) => match JsonAction::translate_search_kind(v) {
                Ok(k) => k,
                Err(e) => return Err(e),
            },
            ActionSearchKind::Function(_f) => {
                return Err(ProductOSError::GenericError(
                    "Function handling for search kind not yet implemented".into(),
                ));
            }
        };

        let which = match &self.which {
            ActionWhich::None => -1,
            ActionWhich::Number(w) => w.to_owned() - 1,
            ActionWhich::Value(v) => match JsonAction::translate_which_position(v) {
                Ok(v) => v - 1,
                Err(e) => return Err(e),
            },
            ActionWhich::Function(f) => {
                match Function::perform_function(None, f, memory) {
                    Ok(v) => match v {
                        Value::Number(which) => match which.as_i64() {
                            None => {
                                return Err(ProductOSError::GenericError(format!(
                                    "Invalid which position format for action given: {:?}",
                                    which
                                )));
                            }
                            Some(number) => {
                                if number > 0 {
                                    match i8::try_from(number) {
                                        Ok(value) => value - 1,
                                        Err(_) => {
                                            return Err(ProductOSError::GenericError(format!("Invalid which position format for action given: {:?}", number)));
                                        }
                                    }
                                } else {
                                    return Err(ProductOSError::GenericError(format!("Invalid which position less than zero for action given: {:?}", number)));
                                }
                            }
                        },
                        v => {
                            return Err(ProductOSError::GenericError(format!("Error executing instruction - invalid which defined - wrong type: {:?}", v)));
                        }
                    },
                    Err(_) => 0,
                }
            }
        };

        let result_format = match &self.result_format {
            ActionResultFormat::Default => SearchResultFormat::Element,
            ActionResultFormat::Value(v) => match JsonAction::translate_result_format(v) {
                Ok(v) => v,
                Err(e) => return Err(e),
            },
            ActionResultFormat::Format(f) => f.to_owned(),
            ActionResultFormat::Function(_) => {
                return Err(ProductOSError::GenericError(
                    "Function handling for result format not yet implemented".into(),
                ));
            }
        };

        let value = match &self.value {
            ActionValue::NoValue => None,
            ActionValue::Value(v) => {
                match serde_json::from_value(v.to_owned()).map_err(|error| {
                    ProductOSError::GenericError(format!("Invalid action value: {error}"))
                })? {
                    Value::Null => None,
                    Value::Bool(b) => Some(Value::Bool(b)),
                    Value::Number(n) => Some(Value::Number(n)),
                    Value::String(s) => Some(Value::String(s)),
                    Value::Array(a) => Some(
                        match ArrayFunction::perform_function_array(None, &a, memory) {
                            Ok(v) => v,
                            Err(v) => v,
                        },
                    ),
                    Value::Object(_o) => {
                        /*
                        Some(match Function::perform_function(None, &o, &mut memory) {
                            Ok(v) => v,
                            Err(v) => v
                        })
                        */
                        return Err(ProductOSError::GenericError(
                            "JSON Object function not yet supported".to_string(),
                        ));
                    }
                }
            }
            ActionValue::Function(f) => Function::perform_function(None, f, memory).ok(),
        };

        let variables = &self.variables;

        match instruction {
            ActionInstruction::GetContent => {
                match response_content.get_constructed_content().await {
                    Ok(constructed_content) => Ok(Some(Action {
                        instruction: ActionInstruction::GetContent,
                        search: ActionSearch::Empty,
                        search_kind: ActionSearchKind::None,
                        which: ActionWhich::None,
                        result_format: ActionResultFormat::Default,
                        value: ActionValue::Value(Value::String(constructed_content)),
                        variables: ActionVariables::new(),
                        wait_time: None,
                        behaviour: None,
                    })),
                    Err(e) => Err(ProductOSError::GenericError(format!(
                        "Failed to get content - error: {:?}",
                        e
                    ))),
                }
            }
            ActionInstruction::Step => {
                let _group = match variables.get(0, memory) {
                    None => {
                        return Err(ProductOSError::GenericError(
                            "Step group missing".to_string(),
                        ));
                    }
                    Some(v) => match v {
                        Value::String(g) => g,
                        _ => {
                            return Err(ProductOSError::GenericError(format!(
                                "Step group invalid: {:?}",
                                v
                            )));
                        }
                    },
                };

                let _name = match variables.get(1, memory) {
                    None => {
                        return Err(ProductOSError::GenericError(
                            "Step name missing".to_string(),
                        ));
                    }
                    Some(v) => match v {
                        Value::String(n) => n,
                        _ => {
                            return Err(ProductOSError::GenericError(format!(
                                "Step name invalid: {:?}",
                                v
                            )));
                        }
                    },
                };
                Ok(None)
            }
            ActionInstruction::Jump => {
                let mut input_action_raw = Action {
                    instruction: ActionInstruction::Jump,
                    search: ActionSearch::Empty,
                    search_kind: ActionSearchKind::None,
                    which: ActionWhich::None,
                    result_format: ActionResultFormat::Default,
                    value: ActionValue::NoValue,
                    variables: ActionVariables::new(),
                    wait_time: None,
                    behaviour: None,
                };

                let _group = match variables.get(0, memory) {
                    None => {
                        return Err(ProductOSError::GenericError(
                            "Step group missing".to_string(),
                        ));
                    }
                    Some(v) => match v {
                        Value::String(g) => {
                            input_action_raw
                                .variables
                                .push(Value::String(g.to_string()));
                            g
                        }
                        _ => {
                            return Err(ProductOSError::GenericError(format!(
                                "Step group invalid: {:?}",
                                v
                            )));
                        }
                    },
                };

                let _name = match variables.get(1, memory) {
                    None => {
                        return Err(ProductOSError::GenericError(
                            "Step name missing".to_string(),
                        ));
                    }
                    Some(v) => match v {
                        Value::String(n) => {
                            input_action_raw
                                .variables
                                .push(Value::String(n.to_string()));
                            n
                        }
                        _ => {
                            return Err(ProductOSError::GenericError(format!(
                                "Step name invalid: {:?}",
                                v
                            )));
                        }
                    },
                };
                Ok(Some(input_action_raw))
            }
            ActionInstruction::Next => {
                let mut input_action_raw = Action {
                    instruction: ActionInstruction::Next,
                    search: ActionSearch::Empty,
                    search_kind: ActionSearchKind::None,
                    which: ActionWhich::None,
                    result_format: ActionResultFormat::Default,
                    value: ActionValue::NoValue,
                    variables: ActionVariables::new(),
                    wait_time: None,
                    behaviour: None,
                };

                let _group = match variables.get(0, memory) {
                    None => {
                        return Err(ProductOSError::GenericError(
                            "Step group missing".to_string(),
                        ));
                    }
                    Some(v) => match v {
                        Value::String(g) => {
                            input_action_raw
                                .variables
                                .push(Value::String(g.to_string()));
                            g
                        }
                        _ => {
                            return Err(ProductOSError::GenericError(format!(
                                "Step group invalid: {:?}",
                                v
                            )));
                        }
                    },
                };
                Ok(Some(input_action_raw))
            }
            ActionInstruction::Open => match value {
                None => Err(ProductOSError::GenericError("No url defined".to_string())),
                Some(value) => match value {
                    Value::String(url) => {
                        match response_content.open_window(url.to_string()).await {
                            Ok(_) => Ok(None),
                            Err(e) => Err(e),
                        }
                    }
                    _ => Err(ProductOSError::GenericError(format!(
                        "Failed to open url - value invalid: {:?}",
                        value
                    ))),
                },
            },
            ActionInstruction::Close => match response_content.close_window().await {
                Ok(_) => Ok(None),
                Err(e) => Err(e),
            },
            ActionInstruction::Switch => match value {
                None => Err(ProductOSError::GenericError("No url defined".to_string())),
                Some(value) => match value {
                    Value::String(window_identifier) => {
                        match response_content
                            .switch_window(&WindowSelect::Id(window_identifier))
                            .await
                        {
                            Ok(_) => Ok(None),
                            Err(e) => Err(e),
                        }
                    }
                    Value::Number(window_position_number) => {
                        match window_position_number.as_u64() {
                            None => Err(ProductOSError::GenericError(format!(
                                "Failed to switch window - number provided invalid: {:?}",
                                window_position_number
                            ))),
                            Some(position) => {
                                match response_content
                                    .switch_window(&WindowSelect::Count(position as u8))
                                    .await
                                {
                                    Ok(_) => Ok(None),
                                    Err(e) => Err(e),
                                }
                            }
                        }
                    }
                    _ => Err(ProductOSError::GenericError(format!(
                        "Failed to switch window - value invalid: {:?}",
                        value
                    ))),
                },
            },
            ActionInstruction::Memorize => match value {
                None => Err(ProductOSError::GenericError(
                    "No value to memorize".to_string(),
                )),
                Some(value) => {
                    match value {
                        Value::Array(a) => {
                            match ArrayFunction::perform_function_in_page_context_array(
                                None,
                                &a,
                                memory,
                                Some(response_content),
                            )
                            .await
                            {
                                Ok(v) => {
                                    memory.insert(search, v);
                                }
                                Err(v) => {
                                    memory.insert(search, v);
                                }
                            }
                        }
                        _ => {
                            memory.insert(search, value);
                        }
                    }

                    Ok(None)
                }
            },
            ActionInstruction::Save => match value {
                None => Err(ProductOSError::GenericError("No value to save".to_string())),
                Some(value) => match value {
                    Value::Array(a) => {
                        let v = ArrayFunction::perform_function_in_page_context_array(
                            None,
                            &a,
                            memory,
                            Some(response_content),
                        )
                        .await
                        .unwrap_or_else(|v| v);
                        let path = action_storage_path(search.as_str())?;
                        match serde_json::to_string(&v) {
                            Ok(vs) => match std::fs::write(path, vs) {
                                Ok(_) => Ok(None),
                                Err(e) => Err(ProductOSError::GenericError(format!(
                                    "Failed to save {:?}: {:?}",
                                    search, e
                                ))),
                            },
                            Err(e) => Err(ProductOSError::GenericError(format!(
                                "Failed to save {:?}: {:?}",
                                search, e
                            ))),
                        }
                    }
                    _ => {
                        let path = action_storage_path(search.as_str())?;
                        match serde_json::to_string(&value) {
                            Ok(vs) => match std::fs::write(path, vs) {
                                Ok(_) => Ok(None),
                                Err(e) => Err(ProductOSError::GenericError(format!(
                                    "Failed to save {:?}: {:?}",
                                    search, e
                                ))),
                            },
                            Err(e) => Err(ProductOSError::GenericError(format!(
                                "Failed to save {:?}: {:?}",
                                search, e
                            ))),
                        }
                    }
                },
            },
            ActionInstruction::Forget => {
                memory.remove(search);
                Ok(None)
            }
            ActionInstruction::Erase => {
                let path = action_storage_path(search.as_str())?;
                match std::fs::remove_file(path) {
                    Ok(_) => Ok(None),
                    Err(e) => Err(ProductOSError::GenericError(format!(
                        "Failed to erase {:?}: {:?}",
                        search, e
                    ))),
                }
            }
            ActionInstruction::Alert => {
                match response_content.alert(search, search_kind, which).await {
                    Ok(_) => Ok(None),
                    Err(e) => Err(ProductOSError::GenericError(format!(
                        "Error executing instruction - stopping further actions: {:?}",
                        e
                    ))),
                }
            }
            ActionInstruction::Echo => {
                match response_content
                    .find(
                        search.to_owned(),
                        search_kind,
                        which,
                        SearchResultFormat::Element,
                    )
                    .await
                {
                    Ok(result) => match result {
                        ResultFormat::Element(_result) => Ok(None),
                        _ => Err(ProductOSError::GenericError(
                            "Echo for non-element result format not yet implemented".into(),
                        )),
                    },
                    Err(e) => Err(ProductOSError::GenericError(format!(
                        "Error executing instruction - stopping further actions: {:?}",
                        e
                    ))),
                }
            }
            ActionInstruction::Wait => match &value {
                None => Err(ProductOSError::GenericError(format!(
                    "Failed to wait - value not provided: {:?}",
                    value
                ))),
                Some(v) => match v {
                    Value::Number(time) => match time.as_u64() {
                        None => Err(ProductOSError::GenericError(format!(
                            "Failed to wait - value invalid: {:?}",
                            time
                        ))),
                        Some(millis) => match usize::try_from(millis) {
                            Ok(time_usize) => {
                                response_content
                                    .wait_for_actions_for_time(Some(time_usize))
                                    .await;
                                Ok(None)
                            }
                            Err(_) => Err(ProductOSError::GenericError(format!(
                                "Failed to wait - value invalid: {:?}",
                                millis
                            ))),
                        },
                    },
                    _ => Err(ProductOSError::GenericError(format!(
                        "Failed to wait - value invalid: {:?}",
                        v
                    ))),
                },
            },
            ActionInstruction::WaitFor
            | ActionInstruction::WaitForTestPositive
            | ActionInstruction::WaitForTestNegative => {
                match value {
                    None => Err(ProductOSError::GenericError(format!(
                        "Failed to wait - value not provided: {:?}",
                        value
                    ))),
                    Some(v) => match v {
                        Value::Number(time) => match time.as_u64() {
                            None => Err(ProductOSError::GenericError(format!(
                                "Failed to wait - value invalid: {:?}",
                                time
                            ))),
                            Some(millis) => {
                                let kind = match variables.get(0, memory) {
                                    None => "more".to_string(),
                                    Some(v) => match v {
                                        Value::String(k) => k,
                                        _ => "more".to_string(),
                                    },
                                };

                                match usize::try_from(millis) {
                                    Ok(time_usize) => match kind.as_str() {
                                        "match" | "not_match" => {
                                            let mut next_action = Action {
                                                instruction: ActionInstruction::Next,
                                                search: ActionSearch::Empty,
                                                search_kind: ActionSearchKind::None,
                                                which: ActionWhich::None,
                                                result_format: ActionResultFormat::Default,
                                                value: ActionValue::NoValue,
                                                variables: ActionVariables::new(),
                                                wait_time: None,
                                                behaviour: None,
                                            };

                                            let regex = match variables.get(1, memory) {
                                                            None => None,
                                                            Some(v) => {
                                                                match v {
                                                                    Value::String(s) => { Some(s.clone()) }
                                                                    Value::Array(a) => {
                                                                        match ArrayFunction::perform_function_in_page_context_array(None, &a, memory, Some(response_content)).await {
                                                                            Ok(res) => {
                                                                                match res {
                                                                                    Value::String(s) => { Some(s) }
                                                                                    _ => None
                                                                                }
                                                                            }
                                                                            Err(res) => {
                                                                                match res {
                                                                                    Value::String(s) => { Some(s) }
                                                                                    _ => None
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                    _ => None
                                                                }
                                                            }
                                                        };

                                            let which = match variables.get(2, memory) {
                                                None => 0,
                                                Some(v) => match v {
                                                    Value::Number(n) => {
                                                        let num = n
                                                            .as_u64()
                                                            .and_then(|value| {
                                                                i8::try_from(value).ok()
                                                            })
                                                            .unwrap_or(0);
                                                        if num > 0 {
                                                            num - 1
                                                        } else {
                                                            0
                                                        }
                                                    }
                                                    _ => 0,
                                                },
                                            };

                                            let look_in = match variables.get(3, memory) {
                                                None => "value".to_string(),
                                                Some(v) => match v {
                                                    Value::String(k) => k,
                                                    _ => "value".to_string(),
                                                },
                                            };

                                            match variables.get(4, memory) {
                                                None => {
                                                    return Err(ProductOSError::GenericError(
                                                        "WaitForTest next group missing"
                                                            .to_string(),
                                                    ));
                                                }
                                                Some(v) => match v {
                                                    Value::String(g) => {
                                                        next_action
                                                            .variables
                                                            .push(Value::String(g.to_owned()));
                                                    }
                                                    _ => {}
                                                },
                                            };

                                            match kind.as_str() {
                                                "match" => {
                                                    match response_content.wait_until_match(search, search_kind, Some(1000), Some(time_usize), regex, which, look_in).await {
                                                                    Ok(_) => {
                                                                        if *instruction == ActionInstruction::WaitForTestPositive || *instruction == ActionInstruction::WaitFor {
                                                                            Ok(Some(next_action))
                                                                        }
                                                                        else {
                                                                            Ok(None)
                                                                        }
                                                                    }
                                                                    Err(_) => {
                                                                        if *instruction == ActionInstruction::WaitForTestNegative {
                                                                            Ok(Some(next_action))
                                                                        }
                                                                        else {
                                                                            Ok(None)
                                                                        }
                                                                    }
                                                                }
                                                }
                                                "not_match" => {
                                                    match response_content.wait_until_not_match(search, search_kind, Some(1000), Some(time_usize), regex, which, look_in).await {
                                                                    Ok(_) => {
                                                                        if *instruction == ActionInstruction::WaitForTestPositive || *instruction == ActionInstruction::WaitFor {
                                                                            Ok(Some(next_action))
                                                                        }
                                                                        else {
                                                                            Ok(None)
                                                                        }
                                                                    }
                                                                    Err(_) => {
                                                                        if *instruction == ActionInstruction::WaitForTestNegative {
                                                                            Ok(Some(next_action))
                                                                        }
                                                                        else {
                                                                            Ok(None)
                                                                        }
                                                                    }
                                                                }
                                                }
                                                _ => Err(ProductOSError::GenericError(
                                                    "Unknown instruction kind".to_string(),
                                                )),
                                            }
                                        }
                                        "visible" | "invisible" | "less" | "more" | "on_screen"
                                        | _ => {
                                            let mut next_action = Action {
                                                instruction: ActionInstruction::Next,
                                                search: ActionSearch::Empty,
                                                search_kind: ActionSearchKind::None,
                                                which: ActionWhich::None,
                                                result_format: ActionResultFormat::Default,
                                                value: ActionValue::NoValue,
                                                variables: ActionVariables::new(),
                                                wait_time: None,
                                                behaviour: None,
                                            };

                                            let mut count_which = match variables.get(1, memory) {
                                                None => None,
                                                Some(v) => match v {
                                                    Value::Number(c) => c
                                                        .as_u64()
                                                        .and_then(|value| i8::try_from(value).ok()),
                                                    _ => None,
                                                },
                                            };

                                            match variables.get(2, memory) {
                                                None => {
                                                    return Err(ProductOSError::GenericError(
                                                        "WaitForTest next group missing"
                                                            .to_string(),
                                                    ));
                                                }
                                                Some(v) => match v {
                                                    Value::String(g) => {
                                                        next_action
                                                            .variables
                                                            .push(Value::String(g.to_owned()));
                                                    }
                                                    _ => {}
                                                },
                                            };

                                            if kind == "visible" {
                                                count_which = Some(1);
                                            }
                                            if kind == "invisible" {
                                                count_which = Some(0);
                                            }

                                            match kind.as_str() {
                                                "visible" => {
                                                    match response_content.wait_until_visible(search, search_kind, Some(1000), Some(time_usize), count_which).await {
                                                                    Ok(_) => {
                                                                        if *instruction == ActionInstruction::WaitForTestPositive || *instruction == ActionInstruction::WaitFor {
                                                                            Ok(Some(next_action))
                                                                        }
                                                                        else {
                                                                            Ok(None)
                                                                        }
                                                                    }
                                                                    Err(_) => {
                                                                        if *instruction == ActionInstruction::WaitForTestNegative {
                                                                            Ok(Some(next_action))
                                                                        }
                                                                        else {
                                                                            Ok(None)
                                                                        }
                                                                    }
                                                                }
                                                }
                                                "invisible" => {
                                                    match response_content.wait_until_invisible(search, search_kind, Some(1000), Some(time_usize), count_which).await {
                                                                    Ok(_) => {
                                                                        if *instruction == ActionInstruction::WaitForTestPositive || *instruction == ActionInstruction::WaitFor {
                                                                            Ok(Some(next_action))
                                                                        }
                                                                        else {
                                                                            Ok(None)
                                                                        }
                                                                    }
                                                                    Err(_) => {
                                                                        if *instruction == ActionInstruction::WaitForTestNegative {
                                                                            Ok(Some(next_action))
                                                                        }
                                                                        else {
                                                                            Ok(None)
                                                                        }
                                                                    }
                                                                }
                                                }
                                                "more" => {
                                                    match response_content.wait_until_more_visible(search, search_kind, Some(1000), Some(time_usize), count_which).await {
                                                                    Ok(_) => {
                                                                        if *instruction == ActionInstruction::WaitForTestPositive || *instruction == ActionInstruction::WaitFor {
                                                                            Ok(Some(next_action))
                                                                        }
                                                                        else {
                                                                            Ok(None)
                                                                        }
                                                                    }
                                                                    Err(_) => {
                                                                        if *instruction == ActionInstruction::WaitForTestNegative {
                                                                            Ok(Some(next_action))
                                                                        }
                                                                        else {
                                                                            Ok(None)
                                                                        }
                                                                    }
                                                                }
                                                }
                                                "less" => {
                                                    match response_content.wait_until_less_visible(search, search_kind, Some(1000), Some(time_usize), count_which).await {
                                                                    Ok(_) => {
                                                                        if *instruction == ActionInstruction::WaitForTestPositive || *instruction == ActionInstruction::WaitFor {
                                                                            Ok(Some(next_action))
                                                                        }
                                                                        else {
                                                                            Ok(None)
                                                                        }
                                                                    }
                                                                    Err(_) => {
                                                                        if *instruction == ActionInstruction::WaitForTestNegative {
                                                                            Ok(Some(next_action))
                                                                        }
                                                                        else {
                                                                            Ok(None)
                                                                        }
                                                                    }
                                                                }
                                                }
                                                "on_screen" => {
                                                    match response_content.wait_until_on_screen(search, search_kind, Some(1000), Some(time_usize), count_which).await {
                                                                    Ok(_) => {
                                                                        if *instruction == ActionInstruction::WaitForTestPositive || *instruction == ActionInstruction::WaitFor {
                                                                            Ok(Some(next_action))
                                                                        }
                                                                        else {
                                                                            Ok(None)
                                                                        }
                                                                    }
                                                                    Err(_) => {
                                                                        if *instruction == ActionInstruction::WaitForTestNegative {
                                                                            Ok(Some(next_action))
                                                                        }
                                                                        else {
                                                                            Ok(None)
                                                                        }
                                                                    }
                                                                }
                                                }
                                                _ => Err(ProductOSError::GenericError(
                                                    "Unknown instruction kind".to_string(),
                                                )),
                                            }
                                        }
                                    },
                                    Err(_) => Err(ProductOSError::GenericError(format!(
                                        "Failed to wait - value invalid: {:?}",
                                        millis
                                    ))),
                                }
                            }
                        },
                        _ => Err(ProductOSError::GenericError(format!(
                            "Failed to wait - value invalid: {:?}",
                            v
                        ))),
                    },
                }
            }
            ActionInstruction::Focus => {
                match response_content
                    .focus(
                        search,
                        search_kind,
                        which,
                        self.behaviour
                            .to_owned()
                            .unwrap_or_else(|| Behaviour::default()),
                    )
                    .await
                {
                    Ok(_) => {
                        response_content
                            .wait_for_actions_for_time(self.wait_time)
                            .await;
                        Ok(None)
                    }
                    Err(e) => Err(ProductOSError::GenericError(format!(
                        "Error executing instruction - stopping further actions: {:?}",
                        e
                    ))),
                }
            }
            ActionInstruction::Click => {
                match variables.get(0, memory) {
                    None => {
                        match response_content
                            .click(
                                search,
                                search_kind,
                                which,
                                self.behaviour
                                    .to_owned()
                                    .unwrap_or_else(|| Behaviour::default()),
                                crate::ClickStrategy::Auto,
                            )
                            .await
                        {
                            Ok(_) => {
                                response_content
                                    .wait_for_actions_for_time(self.wait_time)
                                    .await;
                                Ok(None)
                            }
                            Err(e) => Err(ProductOSError::GenericError(format!(
                                "Error executing instruction - stopping further actions: {:?}",
                                e
                            ))),
                        }
                    }
                    Some(button) => match button {
                        Value::String(s) => match s.as_str() {
                            "right" => {
                                match response_content
                                        .right_click(
                                            search,
                                            search_kind,
                                            which,
                                            self.behaviour
                                                .to_owned()
                                                .unwrap_or_else(|| Behaviour::default()),
                                        )
                                        .await
                                    {
                                        Ok(_) => {
                                            response_content
                                                .wait_for_actions_for_time(self.wait_time)
                                                .await;
                                            Ok(None)
                                        }
                                        Err(e) => {
                                            Err(ProductOSError::GenericError(format!("Error executing instruction - stopping further actions: {:?}", e)))
                                        }
                                    }
                            }
                            "double" | "dbl" => {
                                match response_content
                                        .double_click(
                                            search,
                                            search_kind,
                                            which,
                                            self.behaviour
                                                .to_owned()
                                                .unwrap_or_else(|| Behaviour::default()),
                                        )
                                        .await
                                    {
                                        Ok(_) => {
                                            response_content
                                                .wait_for_actions_for_time(self.wait_time)
                                                .await;
                                            Ok(None)
                                        }
                                        Err(e) => {
                                            Err(ProductOSError::GenericError(format!("Error executing instruction - stopping further actions: {:?}", e)))
                                        }
                                    }
                            }
                            "hold" => {
                                match response_content
                                        .click_and_hold(
                                            search,
                                            search_kind,
                                            which,
                                            self.behaviour
                                                .to_owned()
                                                .unwrap_or_else(|| Behaviour::default()),
                                        )
                                        .await
                                    {
                                        Ok(_) => {
                                            response_content
                                                .wait_for_actions_for_time(self.wait_time)
                                                .await;
                                            Ok(None)
                                        }
                                        Err(e) => {
                                            Err(ProductOSError::GenericError(format!("Error executing instruction - stopping further actions: {:?}", e)))
                                        }
                                    }
                            }
                            "release" => {
                                match response_content
                                        .release(
                                            search,
                                            search_kind,
                                            which,
                                            self.behaviour
                                                .to_owned()
                                                .unwrap_or_else(|| Behaviour::default()),
                                        )
                                        .await
                                    {
                                        Ok(_) => {
                                            response_content
                                                .wait_for_actions_for_time(self.wait_time)
                                                .await;
                                            Ok(None)
                                        }
                                        Err(e) => {
                                            Err(ProductOSError::GenericError(format!("Error executing instruction - stopping further actions: {:?}", e)))
                                        }
                                    }
                            }
                            "click" | "left_click" => {
                                match response_content
                                        .click(
                                            search,
                                            search_kind,
                                            which,
                                            self.behaviour
                                                .to_owned()
                                                .unwrap_or_else(|| Behaviour::default()),
                                            crate::ClickStrategy::Auto,
                                        )
                                        .await
                                    {
                                        Ok(_) => {
                                            response_content
                                                .wait_for_actions_for_time(self.wait_time)
                                                .await;
                                            Ok(None)
                                        }
                                        Err(e) => {
                                            Err(ProductOSError::GenericError(format!("Error executing instruction - stopping further actions: {:?}", e)))
                                        }
                                    }
                            }
                            _ => Err(ProductOSError::GenericError(format!(
                                "Error executing instruction - invalid button provided: {:?}",
                                s
                            ))),
                        },
                        _ => Err(ProductOSError::GenericError(format!(
                            "Error executing instruction - invalid button value provided: {:?}",
                            button
                        ))),
                    },
                }
            }
            ActionInstruction::ScrollTo => {
                match response_content
                    .scroll_to(
                        search,
                        search_kind,
                        which,
                        self.behaviour
                            .to_owned()
                            .unwrap_or_else(|| Behaviour::default()),
                    )
                    .await
                {
                    Ok(_) => {
                        response_content
                            .wait_for_actions_for_time(self.wait_time)
                            .await;
                        Ok(None)
                    }
                    Err(e) => Err(ProductOSError::GenericError(format!(
                        "Error executing instruction - stopping further actions: {:?}",
                        e
                    ))),
                }
            }
            ActionInstruction::TypeText => {
                match response_content
                    .type_text(
                        search,
                        search_kind,
                        which,
                        Action::translate_value_as_string(&value, memory)?,
                        self.behaviour
                            .to_owned()
                            .unwrap_or_else(|| Behaviour::default()),
                    )
                    .await
                {
                    Ok(_) => {
                        response_content
                            .wait_for_actions_for_time(self.wait_time)
                            .await;
                        Ok(None)
                    }
                    Err(e) => Err(ProductOSError::GenericError(format!(
                        "Error executing instruction - stopping further actions: {:?}",
                        e
                    ))),
                }
            }
            ActionInstruction::Search => {
                match response_content
                    .search(search, search_kind, which, result_format)
                    .await
                {
                    Ok(result) => {
                        match result {
                            ResultFormat::Element(element) => {
                                match variables.get(0, memory) {
                                    None => {
                                        Ok(Some(Action {
                                            instruction: ActionInstruction::Result,
                                            search: ActionSearch::Empty,
                                            search_kind: ActionSearchKind::None,
                                            which: ActionWhich::None,
                                            result_format: ActionResultFormat::Default,
                                            value: ActionValue::Value(Value::String(element.outer_html())),
                                            variables: ActionVariables::new(),
                                            wait_time: None,
                                            behaviour: None,
                                        }))
                                    }
                                    Some(value) => {
                                        match value {
                                            Value::String(ref variable) => {
                                                match variable.as_str() {
                                                    "attribute" => {
                                                        match variables.get(1, memory) {
                                                            None => {
                                                                Err(ProductOSError::GenericError(format!("Error executing instruction search - variable missing for attribute search: {:?}", variables.variables)))
                                                            }
                                                            Some(value) => {
                                                                match value {
                                                                    Value::String(variable) => {
                                                                        match element.get_attribute(variable.to_owned()) {
                                                                            None => {
                                                                                Err(ProductOSError::GenericError(format!("Error executing instruction search - no attribute {:?} found for element: {:?}", variable, element.raw_html())))
                                                                            }
                                                                            Some(value) => {
                                                                                Ok(Some(Action {
                                                                                    instruction: ActionInstruction::Result,
                                                                                    search: ActionSearch::Empty,
                                                                                    search_kind: ActionSearchKind::None,
                                                                                    which: ActionWhich::None,
                                                                                    result_format: ActionResultFormat::Default,
                                                                                    value: ActionValue::Value(Value::String(value)),
                                                                                    variables: ActionVariables::new(),
                                                                                    wait_time: None,
                                                                                    behaviour: None,
                                                                                }))
                                                                            }
                                                                        }
                                                                    }
                                                                    _ => {
                                                                        Err(ProductOSError::GenericError(format!("Error executing instruction search - variable is not a string: {:?}", value)))
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    },
                                                    "text" => {
                                                        match element.text() {
                                                            None => {
                                                                Err(ProductOSError::GenericError(format!("Error executing instruction search - no text found for element: {:?}", element.raw_html())))
                                                            }
                                                            Some(text) => {
                                                                Ok(Some(Action {
                                                                    instruction: ActionInstruction::Result,
                                                                    search: ActionSearch::Empty,
                                                                    search_kind: ActionSearchKind::None,
                                                                    which: ActionWhich::None,
                                                                    result_format: ActionResultFormat::Value(Value::String("text".to_string())),
                                                                    value: ActionValue::Value(Value::String(text)),
                                                                    variables: ActionVariables::new(),
                                                                    wait_time: None,
                                                                    behaviour: None,
                                                                }))
                                                            }
                                                        }
                                                    }
                                                    _ => {
                                                        Err(ProductOSError::GenericError(format!("Error executing instruction search - variable unknown for search: {:?}", value)))
                                                    }
                                                }
                                            }
                                            _ => {
                                                Err(ProductOSError::GenericError(format!("Error executing instruction search - variable is not a string: {:?}", value)))
                                            }
                                        }
                                    }
                                }
                            }
                            ResultFormat::Location(x, y) => {
                                let mut location = serde_json::Map::new();
                                let x = serde_json::Number::from_f64(x).ok_or_else(|| {
                                    ProductOSError::GenericError(
                                        "browser returned a non-finite x coordinate".into(),
                                    )
                                })?;
                                let y = serde_json::Number::from_f64(y).ok_or_else(|| {
                                    ProductOSError::GenericError(
                                        "browser returned a non-finite y coordinate".into(),
                                    )
                                })?;
                                location.insert("x".to_string(), Value::Number(x));
                                location.insert("y".to_string(), Value::Number(y));

                                Ok(Some(Action {
                                    instruction: ActionInstruction::Result,
                                    search: ActionSearch::Empty,
                                    search_kind: ActionSearchKind::None,
                                    which: ActionWhich::None,
                                    result_format: ActionResultFormat::Value(Value::String("location".to_string())),
                                    value: ActionValue::Value(Value::Object(location)),
                                    variables: ActionVariables::new(),
                                    wait_time: None,
                                    behaviour: None,
                                }))
                            }
                            ResultFormat::Object(object) => {
                                Ok(Some(Action {
                                    instruction: ActionInstruction::Result,
                                    search: ActionSearch::Empty,
                                    search_kind: ActionSearchKind::None,
                                    which: ActionWhich::None,
                                    result_format: ActionResultFormat::Value(Value::String("object".to_string())),
                                    value: ActionValue::Value(object),
                                    variables: ActionVariables::new(),
                                    wait_time: None,
                                    behaviour: None,
                                }))
                            }
                            ResultFormat::Raw(raw) => {
                                Ok(Some(Action {
                                    instruction: ActionInstruction::Result,
                                    search: ActionSearch::Empty,
                                    search_kind: ActionSearchKind::None,
                                    which: ActionWhich::None,
                                    result_format: ActionResultFormat::Value(Value::String("raw".to_string())),
                                    value: ActionValue::Value(raw),
                                    variables: ActionVariables::new(),
                                    wait_time: None,
                                    behaviour: None,
                                }))
                            }
                            ResultFormat::Text(text) => {
                                Ok(Some(Action {
                                    instruction: ActionInstruction::Result,
                                    search: ActionSearch::Empty,
                                    search_kind: ActionSearchKind::None,
                                    which: ActionWhich::None,
                                    result_format: ActionResultFormat::Value(Value::String("text".to_string())),
                                    value: ActionValue::Value(Value::String(text)),
                                    variables: ActionVariables::new(),
                                    wait_time: None,
                                    behaviour: None,
                                }))
                            }
                            ResultFormat::Value(value) => {
                                Ok(Some(Action {
                                    instruction: ActionInstruction::Result,
                                    search: ActionSearch::Empty,
                                    search_kind: ActionSearchKind::None,
                                    which: ActionWhich::None,
                                    result_format: ActionResultFormat::Value(Value::String("value".to_string())),
                                    value: ActionValue::Value(Value::String(value)),
                                    variables: ActionVariables::new(),
                                    wait_time: None,
                                    behaviour: None,
                                }))
                            }
                        }
                    }
                    Err(e) => {
                        Err(ProductOSError::GenericError(format!(
                            "Error executing instruction - stopping further actions: {:?}",
                            e
                        )))
                    }
                }
            }
            ActionInstruction::SearchAll => {
                match response_content
                    .search_all(search, search_kind, result_format)
                    .await
                {
                    Ok(result) => {
                        let mut format_string = "element";
                        let mut values = vec![];

                        for element in result {
                            match element {
                                ResultFormat::Element(element) => {
                                    match variables.get(0, memory) {
                                        None => {
                                            values.push(Value::String(element.outer_html()));
                                        }
                                        Some(value) => {
                                            match value {
                                                Value::String(ref variable) => {
                                                    match variable.as_str() {
                                                        "attribute" => {
                                                            match variables.get(1, memory) {
                                                                None => {
                                                                    return Err(ProductOSError::GenericError(format!("Error executing instruction search - variable missing for attribute search: {:?}", variables.variables)))
                                                                }
                                                                Some(value) => {
                                                                    match value {
                                                                        Value::String(variable) => {
                                                                            match element.get_attribute(variable.to_owned()) {
                                                                                None => {
                                                                                    return Err(ProductOSError::GenericError(format!("Error executing instruction search - no attribute {:?} found for element: {:?}", variable, element.raw_html())))
                                                                                }
                                                                                Some(value) => {
                                                                                    values.push(Value::String(value));
                                                                                }
                                                                            }
                                                                        }
                                                                        _ => {
                                                                            return Err(ProductOSError::GenericError(format!("Error executing instruction search - variable is not a string: {:?}", value)))
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        },
                                                        "text" => {
                                                            match element.text() {
                                                                None => {
                                                                    return Err(ProductOSError::GenericError(format!("Error executing instruction search - no text found for element: {:?}", element.raw_html())))
                                                                }
                                                                Some(text) => {
                                                                    values.push(Value::String(text));
                                                                }
                                                            }
                                                        }
                                                        _ => {
                                                            return Err(ProductOSError::GenericError(format!("Error executing instruction search - variable unknown for search: {:?}", value)))
                                                        }
                                                    }
                                                }
                                                _ => {
                                                    return Err(ProductOSError::GenericError(format!("Error executing instruction search - variable is not a string: {:?}", value)))
                                                }
                                            }
                                        }
                                    }
                                }
                                ResultFormat::Location(x, y) => {
                                    let mut location = serde_json::Map::new();
                                    let x = serde_json::Number::from_f64(x).ok_or_else(|| {
                                        ProductOSError::GenericError(
                                            "browser returned a non-finite x coordinate".into(),
                                        )
                                    })?;
                                    let y = serde_json::Number::from_f64(y).ok_or_else(|| {
                                        ProductOSError::GenericError(
                                            "browser returned a non-finite y coordinate".into(),
                                        )
                                    })?;
                                    location.insert("x".to_string(), Value::Number(x));
                                    location.insert("y".to_string(), Value::Number(y));

                                    format_string = "location";
                                    values.push(Value::Object(location));
                                }
                                ResultFormat::Object(object) => {
                                    format_string = "object";
                                    values.push(object);
                                }
                                ResultFormat::Raw(raw) => {
                                    format_string = "raw";
                                    values.push(raw);
                                }
                                ResultFormat::Text(text) => {
                                    format_string = "text";
                                    values.push(Value::String(text));
                                }
                                ResultFormat::Value(value) => {
                                    format_string = "value";
                                    values.push(Value::String(value));
                                }
                            }
                        }

                        Ok(Some(Action {
                            instruction: ActionInstruction::Result,
                            search: ActionSearch::Empty,
                            search_kind: ActionSearchKind::None,
                            which: ActionWhich::None,
                            result_format: ActionResultFormat::Value(Value::String(
                                format_string.to_string(),
                            )),
                            value: ActionValue::Value(Value::Array(values)),
                            variables: ActionVariables::new(),
                            wait_time: None,
                            behaviour: None,
                        }))
                    }
                    Err(e) => Err(ProductOSError::GenericError(format!(
                        "Error executing instruction - stopping further actions: {:?}",
                        e
                    ))),
                }
            }
            ActionInstruction::Result => Ok(Some(Action {
                instruction: ActionInstruction::Result,
                search: ActionSearch::Empty,
                search_kind: ActionSearchKind::None,
                which: ActionWhich::None,
                result_format: ActionResultFormat::Default,
                value: ActionValue::NoValue,
                variables: ActionVariables::new(),
                wait_time: None,
                behaviour: None,
            })),
            ActionInstruction::Select => {
                let kind = match variables.get(0, memory) {
                    None => None,
                    Some(a) => match a {
                        Value::String(s) => Some(s.to_string()),
                        _ => None,
                    },
                };

                match kind {
                    None => Err(ProductOSError::GenericError(
                        "No action kind defined".to_string(),
                    )),
                    Some(kind) => {
                        match kind.as_str() {
                            "text" => {
                                match response_content
                                .select_by_visible_text(
                                    search,
                                    search_kind,
                                    which,
                                    Action::translate_value_as_string(&value, memory)?,
                                    self.behaviour
                                        .clone()
                                        .unwrap_or_else(|| Behaviour::default()),
                                )
                                .await
                            {
                                Ok(_) => {
                                    response_content
                                        .wait_for_actions_for_time(self.wait_time)
                                        .await;
                                    Ok(None)
                                }
                                Err(e) => {
                                    Err(ProductOSError::GenericError(format!("Error executing instruction - stopping further actions: {:?}", e)))
                                }
                            }
                            }
                            "value" => {
                                match response_content
                                .select_by_value(
                                    search,
                                    search_kind,
                                    which,
                                    Action::translate_value_as_string(&value, memory)?,
                                    self.behaviour
                                        .clone()
                                        .unwrap_or_else(|| Behaviour::default()),
                                )
                                .await
                            {
                                Ok(_) => {
                                    response_content
                                        .wait_for_actions_for_time(self.wait_time)
                                        .await;
                                    Ok(None)
                                }
                                Err(e) => {
                                    Err(ProductOSError::GenericError(format!("Error executing instruction - stopping further actions: {:?}", e)))
                                }
                            }
                            }
                            "position" => {
                                match response_content
                                .select_by_position(
                                    search,
                                    search_kind,
                                    which,
                                    Action::translate_value_as_integer(&value, memory)?,
                                    self.behaviour
                                        .clone()
                                        .unwrap_or_else(|| Behaviour::default()),
                                )
                                .await
                            {
                                Ok(_) => {
                                    response_content
                                        .wait_for_actions_for_time(self.wait_time)
                                        .await;
                                    Ok(None)
                                }
                                Err(e) => {
                                    Err(ProductOSError::GenericError(format!("Error executing instruction - stopping further actions: {:?}", e)))
                                }
                            }
                            }
                            _ => Err(ProductOSError::GenericError(format!(
                                "Error executing instruction - kind does not exist {:?}",
                                kind
                            ))),
                        }
                    }
                }
            }
        }
    }

    pub async fn handle_input_action(
        &self,
        input_action: &Option<Action>,
        memory: &mut ActionMemory,
        current_action_count: usize,
    ) -> Result<ActionState, ProductOSError> {
        let instruction = &self.instruction;
        let variables = &self.variables;

        match input_action.to_owned() {
            None => Ok(Done),
            Some(i_action) => match &i_action.instruction {
                ActionInstruction::Jump => {
                    let jump_group = match i_action.variables.get(0, memory) {
                        None => {
                            return Err(ProductOSError::GenericError(
                                "Jump group missing".to_string(),
                            ));
                        }
                        Some(v) => match v {
                            Value::String(g) => g,
                            _ => {
                                return Err(ProductOSError::GenericError(format!(
                                    "Jump group invalid: {:?}",
                                    v
                                )));
                            }
                        },
                    };

                    let jump_name = match i_action.variables.get(1, memory) {
                        None => {
                            return Err(ProductOSError::GenericError(
                                "Jump name missing".to_string(),
                            ));
                        }
                        Some(v) => match v {
                            Value::String(n) => n,
                            _ => {
                                return Err(ProductOSError::GenericError(format!(
                                    "Jump name invalid: {:?}",
                                    v
                                )));
                            }
                        },
                    };

                    match instruction {
                        ActionInstruction::Step => {
                            let step_group = match variables.get(0, memory) {
                                None => {
                                    return Err(ProductOSError::GenericError(
                                        "Step group missing".to_string(),
                                    ));
                                }
                                Some(v) => match v {
                                    Value::String(g) => g,
                                    _ => {
                                        return Err(ProductOSError::GenericError(format!(
                                            "Step group invalid: {:?}",
                                            v
                                        )));
                                    }
                                },
                            };

                            let step_name = match variables.get(1, memory) {
                                None => {
                                    return Err(ProductOSError::GenericError(
                                        "Step name missing".to_string(),
                                    ));
                                }
                                Some(v) => match v {
                                    Value::String(n) => n,
                                    _ => {
                                        return Err(ProductOSError::GenericError(format!(
                                            "Step name invalid: {:?}",
                                            v
                                        )));
                                    }
                                },
                            };
                            match jump_name.as_str() {
                                "" => {
                                    if jump_group == step_group {
                                        Ok(Done)
                                    } else {
                                        Ok(Continue)
                                    }
                                }
                                _ => {
                                    if jump_group == step_group && jump_name == step_name {
                                        Ok(Done)
                                    } else {
                                        Ok(Continue)
                                    }
                                }
                            }
                        }
                        _ => Ok(Continue),
                    }
                }
                ActionInstruction::Next => {
                    let i_action_which = match i_action.which.as_number(memory) {
                        Ok(n) => n,
                        Err(e) => return Err(e),
                    };

                    if current_action_count < i_action_which as usize {
                        return Ok(Continue);
                    }

                    let next_group = match i_action.variables.get(0, memory) {
                        None => {
                            return Err(ProductOSError::GenericError(
                                "Jump group missing".to_string(),
                            ));
                        }
                        Some(v) => match v {
                            Value::String(g) => g,
                            _ => {
                                return Err(ProductOSError::GenericError(format!(
                                    "Jump name invalid: {:?}",
                                    v
                                )));
                            }
                        },
                    };

                    match instruction {
                        ActionInstruction::Step => {
                            let step_group = match variables.get(0, memory) {
                                None => {
                                    return Err(ProductOSError::GenericError(
                                        "Step group missing".to_string(),
                                    ));
                                }
                                Some(v) => match v {
                                    Value::String(g) => g,
                                    _ => {
                                        return Err(ProductOSError::GenericError(format!(
                                            "Step group invalid: {:?}",
                                            v
                                        )));
                                    }
                                },
                            };

                            let _step_name = match variables.get(1, memory) {
                                None => {
                                    return Err(ProductOSError::GenericError(
                                        "Step name missing".to_string(),
                                    ));
                                }
                                Some(v) => match v {
                                    Value::String(g) => g,
                                    _ => {
                                        return Err(ProductOSError::GenericError(format!(
                                            "Step name invalid: {:?}",
                                            v
                                        )));
                                    }
                                },
                            };
                            if next_group == step_group {
                                Ok(Done)
                            } else {
                                Ok(Continue)
                            }
                        }
                        _ => Ok(Continue),
                    }
                }
                _ => Ok(Done),
            },
        }
    }

    pub fn translate_value_as_string(
        action_value: &Option<Value>,
        memory: &mut ActionMemory,
    ) -> Result<String, ProductOSError> {
        match action_value {
            Some(value) => match value {
                Value::Null => Ok(String::from("")),
                Value::Bool(b) => Ok(b.to_string()),
                Value::Number(n) => Ok(n.to_string()),
                Value::String(t) => Ok(t.to_string()),
                Value::Array(a) => {
                    let mut result = String::new();

                    match ArrayFunction::perform_function_array(Some(result), a, memory) {
                        Ok(v) => {
                            result = match v {
                                Value::Null => String::new(),
                                Value::Bool(b) => b.to_string(),
                                Value::Number(n) => n.to_string(),
                                Value::String(s) => s,
                                _ => {
                                    return Err(ProductOSError::GenericError(
                                        "Invalid value provided for text - object".to_string(),
                                    ));
                                }
                            };
                        }
                        Err(v) => {
                            result = match v {
                                Value::Null => String::new(),
                                Value::Bool(b) => b.to_string(),
                                Value::Number(n) => n.to_string(),
                                Value::String(s) => s,
                                _ => {
                                    return Err(ProductOSError::GenericError(
                                        "Invalid value provided for text - object".to_string(),
                                    ));
                                }
                            };
                        }
                    }

                    Ok(result)
                }
                Value::Object(_) => Err(ProductOSError::GenericError(
                    "Invalid value provided for text - object".to_string(),
                )),
            },
            None => Err(ProductOSError::GenericError(
                "No value set for text".to_string(),
            )),
        }
    }

    pub fn translate_value_as_integer(
        action_value: &Option<Value>,
        memory: &mut ActionMemory,
    ) -> Result<i64, ProductOSError> {
        match action_value {
            Some(value) => match value {
                Value::Number(n) => match n.as_i64() {
                    Some(i) => Ok(i),
                    None => Ok(0),
                },
                Value::String(t) => match i64::from_str(t.as_str()) {
                    Ok(n) => Ok(n),
                    Err(_) => Err(ProductOSError::GenericError(
                        "Invalid value provided for integer - string invalid".to_string(),
                    )),
                },
                Value::Array(a) => {
                    match ArrayFunction::perform_function_array(Some(String::new()), a, memory) {
                        Ok(v) => match v {
                            Value::Number(n) => match n.as_i64() {
                                Some(i) => Ok(i),
                                None => Ok(0),
                            },
                            Value::String(t) => match i64::from_str(t.as_str()) {
                                Ok(n) => Ok(n),
                                Err(_) => Err(ProductOSError::GenericError(
                                    "Invalid value provided for integer - string invalid"
                                        .to_string(),
                                )),
                            },
                            _ => Err(ProductOSError::GenericError(
                                "Invalid value provided for integer".to_string(),
                            )),
                        },
                        Err(v) => match v {
                            Value::Number(n) => match n.as_i64() {
                                Some(i) => Ok(i),
                                None => Ok(0),
                            },
                            Value::String(t) => match i64::from_str(t.as_str()) {
                                Ok(n) => Ok(n),
                                Err(_) => Err(ProductOSError::GenericError(
                                    "Invalid value provided for integer - string invalid"
                                        .to_string(),
                                )),
                            },
                            _ => Err(ProductOSError::GenericError(
                                "Invalid value provided for integer".to_string(),
                            )),
                        },
                    }
                }
                _ => Err(ProductOSError::GenericError(
                    "Invalid value provided for integer".to_string(),
                )),
            },
            None => Err(ProductOSError::GenericError(
                "No value set for integer".to_string(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_action_instruction_serialization() {
        // Test all ActionInstruction variants can be serialized/deserialized
        let instructions = vec![
            ActionInstruction::GetContent,
            ActionInstruction::Step,
            ActionInstruction::Jump,
            ActionInstruction::Next,
            ActionInstruction::WaitForTestPositive,
            ActionInstruction::WaitForTestNegative,
            ActionInstruction::Open,
            ActionInstruction::Close,
            ActionInstruction::Switch,
            ActionInstruction::Wait,
            ActionInstruction::WaitFor,
            ActionInstruction::Click,
            ActionInstruction::Focus,
            ActionInstruction::TypeText,
            ActionInstruction::Select,
            ActionInstruction::ScrollTo,
            ActionInstruction::Memorize,
            ActionInstruction::Save,
            ActionInstruction::Forget,
            ActionInstruction::Erase,
            ActionInstruction::Alert,
            ActionInstruction::Echo,
            ActionInstruction::Search,
            ActionInstruction::SearchAll,
            ActionInstruction::Result,
        ];

        for instruction in instructions {
            let json = serde_json::to_string(&instruction).unwrap();
            let deserialized: ActionInstruction = serde_json::from_str(&json).unwrap();
            assert_eq!(instruction, deserialized);
        }
    }

    #[test]
    fn action_storage_path_rejects_traversal_like_names() {
        assert!(action_storage_path("../outside").is_err());
        assert!(action_storage_path("valid_name-1").is_ok());
    }

    #[test]
    fn test_action_state_transitions() {
        let done = ActionState::Done;
        let continue_state = ActionState::Continue;

        assert_eq!(done, ActionState::Done);
        assert_eq!(continue_state, ActionState::Continue);
        assert_ne!(done, continue_state);
    }

    #[test]
    fn test_action_memory_store_retrieve() {
        let mut memory = ActionMemory::new();

        // Test storing and retrieving values
        memory.set("test_key".to_string(), json!("test_value"));
        assert_eq!(memory.get("test_key"), Some(&json!("test_value")));

        memory.set("number".to_string(), json!(42));
        assert_eq!(memory.get("number"), Some(&json!(42)));

        memory.set("boolean".to_string(), json!(true));
        assert_eq!(memory.get("boolean"), Some(&json!(true)));

        // Test non-existent key
        assert_eq!(memory.get("non_existent"), None);
    }

    #[test]
    fn test_action_memory_update() {
        let mut memory = ActionMemory::new();

        memory.set("counter".to_string(), json!(1));
        assert_eq!(memory.get("counter"), Some(&json!(1)));

        // Update the value
        memory.set("counter".to_string(), json!(2));
        assert_eq!(memory.get("counter"), Some(&json!(2)));
    }

    #[test]
    fn test_action_memory_clear() {
        let mut memory = ActionMemory::new();

        memory.set("key1".to_string(), json!("value1"));
        memory.set("key2".to_string(), json!("value2"));
        assert_eq!(memory.get("key1"), Some(&json!("value1")));

        memory.clear();
        assert_eq!(memory.get("key1"), None);
        assert_eq!(memory.get("key2"), None);
    }

    #[test]
    fn test_action_which_as_number() {
        let mut memory = ActionMemory::new();

        // Test None variant
        let which_none = ActionWhich::None;
        assert_eq!(which_none.as_number(&mut memory).unwrap(), -1);

        // Test Number variant (1-indexed, converts to 0-indexed)
        let which_num = ActionWhich::Number(1);
        assert_eq!(which_num.as_number(&mut memory).unwrap(), 0);

        let which_num2 = ActionWhich::Number(5);
        assert_eq!(which_num2.as_number(&mut memory).unwrap(), 4);

        // Test Value variant
        let which_value = ActionWhich::Value(json!(3));
        assert_eq!(which_value.as_number(&mut memory).unwrap(), 2);
    }

    #[test]
    fn test_action_variables_new() {
        let vars = ActionVariables::new();
        let mut memory = ActionMemory::new();

        // Empty variables should return None
        assert_eq!(vars.get(0, &mut memory), None);
    }

    #[test]
    fn test_translate_value_as_string() {
        let mut memory = ActionMemory::new();

        // Test null value
        let null_val = Some(json!(null));
        assert_eq!(
            Action::translate_value_as_string(&null_val, &mut memory).unwrap(),
            ""
        );

        // Test boolean
        let bool_val = Some(json!(true));
        assert_eq!(
            Action::translate_value_as_string(&bool_val, &mut memory).unwrap(),
            "true"
        );

        // Test number
        let num_val = Some(json!(42));
        assert_eq!(
            Action::translate_value_as_string(&num_val, &mut memory).unwrap(),
            "42"
        );

        // Test string
        let str_val = Some(json!("hello"));
        assert_eq!(
            Action::translate_value_as_string(&str_val, &mut memory).unwrap(),
            "hello"
        );

        // Test None
        assert!(Action::translate_value_as_string(&None, &mut memory).is_err());

        // Test object (should error)
        let obj_val = Some(json!({"key": "value"}));
        assert!(Action::translate_value_as_string(&obj_val, &mut memory).is_err());
    }

    #[test]
    fn test_translate_value_as_integer() {
        let mut memory = ActionMemory::new();

        // Test number
        let num_val = Some(json!(42));
        assert_eq!(
            Action::translate_value_as_integer(&num_val, &mut memory).unwrap(),
            42
        );

        // Test string number
        let str_val = Some(json!("123"));
        assert_eq!(
            Action::translate_value_as_integer(&str_val, &mut memory).unwrap(),
            123
        );

        // Test None
        assert!(Action::translate_value_as_integer(&None, &mut memory).is_err());

        // Test invalid string
        let invalid_str = Some(json!("not a number"));
        assert!(Action::translate_value_as_integer(&invalid_str, &mut memory).is_err());

        // Test boolean (should error)
        let bool_val = Some(json!(true));
        assert!(Action::translate_value_as_integer(&bool_val, &mut memory).is_err());
    }

    #[test]
    fn test_action_memory_multiple_types() {
        let mut memory = ActionMemory::new();

        memory.set("string".to_string(), json!("text"));
        memory.set("number".to_string(), json!(100));
        memory.set("bool".to_string(), json!(false));
        memory.set("array".to_string(), json!([1, 2, 3]));
        memory.set("object".to_string(), json!({"nested": "value"}));

        assert_eq!(memory.get("string"), Some(&json!("text")));
        assert_eq!(memory.get("number"), Some(&json!(100)));
        assert_eq!(memory.get("bool"), Some(&json!(false)));
        assert_eq!(memory.get("array"), Some(&json!([1, 2, 3])));
        assert_eq!(memory.get("object"), Some(&json!({"nested": "value"})));
    }

    #[test]
    fn test_action_search_kind_variants() {
        let none = ActionSearchKind::None;
        let value = ActionSearchKind::Value(json!("test"));
        let kind = ActionSearchKind::Kind(SearchKind::ID);

        // Just test that variants can be created
        match none {
            ActionSearchKind::None => (),
            _ => panic!("Expected None variant"),
        }

        match value {
            ActionSearchKind::Value(_) => (),
            _ => panic!("Expected Value variant"),
        }

        match kind {
            ActionSearchKind::Kind(_) => (),
            _ => panic!("Expected Kind variant"),
        }
    }

    #[test]
    fn test_action_result_format_variants() {
        let default = ActionResultFormat::Default;
        let value = ActionResultFormat::Value(json!("format"));
        let format = ActionResultFormat::Format(SearchResultFormat::Element);

        match default {
            ActionResultFormat::Default => (),
            _ => panic!("Expected Default variant"),
        }

        match value {
            ActionResultFormat::Value(_) => (),
            _ => panic!("Expected Value variant"),
        }

        match format {
            ActionResultFormat::Format(_) => (),
            _ => panic!("Expected Format variant"),
        }
    }

    #[test]
    fn test_action_search_variants() {
        let empty = ActionSearch::Empty;
        let string = ActionSearch::String("query".to_string());
        let value = ActionSearch::Value(json!("search"));

        match empty {
            ActionSearch::Empty => (),
            _ => panic!("Expected Empty variant"),
        }

        match string {
            ActionSearch::String(s) => assert_eq!(s, "query"),
            _ => panic!("Expected String variant"),
        }

        match value {
            ActionSearch::Value(_) => (),
            _ => panic!("Expected Value variant"),
        }
    }

    #[test]
    fn test_action_value_variants() {
        let no_value = ActionValue::NoValue;
        let value = ActionValue::Value(json!(123));

        match no_value {
            ActionValue::NoValue => (),
            _ => panic!("Expected NoValue variant"),
        }

        match value {
            ActionValue::Value(v) => assert_eq!(v, json!(123)),
            _ => panic!("Expected Value variant"),
        }
    }
}
