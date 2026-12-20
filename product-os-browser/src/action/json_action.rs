use crate::action::array_function::ArrayFunction;
use crate::action::{
    ActionInstruction, ActionResultFormat, ActionSearch, ActionSearchKind, ActionValue,
    ActionVariables, ActionWhich,
};
use crate::response::SearchResultFormat;
use crate::{Action, ActionMemory, SearchKind};
use product_os_utilities::ProductOSError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub struct JsonAction {}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionParseDiagnostics {
    pub source_format: String,
    pub notices: Vec<ActionParseNotice>,
    pub normalized_action: Value,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionParseNotice {
    pub code: String,
    pub message: String,
}

/// Versioned, model-facing instruction form. The legacy array and flat object
/// formats remain accepted; this DTO gives new callers explicit target fields.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NamedActionInstruction {
    pub version: u8,
    pub instruction: ActionInstruction,
    #[serde(default)]
    pub target: Option<NamedActionTarget>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub step: Option<String>,
    #[serde(default)]
    pub condition: Option<NamedActionCondition>,
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub result_format: Option<SearchResultFormat>,
    #[serde(default)]
    pub variables: Vec<Value>,
    #[serde(default)]
    pub wait_time: Option<usize>,
    #[serde(default)]
    pub wait_after_ms: Option<usize>,
    #[serde(default)]
    pub behaviour: Option<crate::Behaviour>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NamedActionTarget {
    pub kind: SearchKind,
    pub value: Value,
    #[serde(default)]
    pub index1: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NamedActionCondition {
    pub kind: String,
    #[serde(default)]
    pub count: Option<Value>,
    #[serde(default)]
    pub regex: Option<Value>,
    #[serde(default)]
    pub index1: Option<Value>,
    #[serde(default)]
    pub text_or_value: Option<String>,
    #[serde(default)]
    pub next_group: Option<String>,
}

#[allow(dead_code)]
impl JsonAction {
    /// Parse an action and return migration diagnostics for compatibility formats.
    /// The action itself is unchanged; callers can surface or log the notices as appropriate.
    pub fn json_to_action_with_diagnostics(
        json_action: &Value,
    ) -> Result<(Action, ActionParseDiagnostics), ProductOSError> {
        let source_format = match json_action {
            Value::Array(_) => "legacy_positional_array",
            Value::Object(object) if object.contains_key("version") => "named_v1",
            Value::Object(_) => "legacy_flat_object",
            _ => {
                return Err(ProductOSError::GenericError(
                    "Action must be an object or array".into(),
                ))
            }
        };
        let action = match json_action {
            Value::Array(actions) => Self::json_array_to_action(actions)?,
            _ => Self::json_to_action(json_action)?,
        };
        let normalized_action = serde_json::to_value(&action).map_err(|error| {
            ProductOSError::GenericError(format!("Failed to serialize normalized action: {error}"))
        })?;
        let notices = match source_format {
            "legacy_positional_array" => vec![ActionParseNotice {
                code: "legacy_positional_action".into(),
                message: "Positional action syntax remains supported; use a version 1 named object for new callers.".into(),
            }],
            "legacy_flat_object" => vec![ActionParseNotice {
                code: "legacy_flat_action".into(),
                message: "Generic flat action fields remain supported; use a version 1 named object for new callers.".into(),
            }],
            _ => Vec::new(),
        };
        Ok((
            action,
            ActionParseDiagnostics {
                source_format: source_format.into(),
                notices,
                normalized_action,
            },
        ))
    }

    /// Parse the versioned named format and normalize it to the existing Action
    /// type. The compatibility parser remains the single source of execution
    /// semantics after this boundary.
    pub fn named_to_action(json_action: &Value) -> Result<Action, ProductOSError> {
        let named: NamedActionInstruction =
            serde_json::from_value(json_action.clone()).map_err(|error| {
                ProductOSError::GenericError(format!("Invalid named action: {error}"))
            })?;
        if named.version != 1 {
            return Err(ProductOSError::GenericError(format!(
                "Unsupported named action version {}; supported version is 1",
                named.version
            )));
        }

        let target_required = matches!(
            named.instruction,
            ActionInstruction::WaitForTestPositive
                | ActionInstruction::WaitForTestNegative
                | ActionInstruction::WaitFor
                | ActionInstruction::Click
                | ActionInstruction::Focus
                | ActionInstruction::TypeText
                | ActionInstruction::Select
                | ActionInstruction::ScrollTo
                | ActionInstruction::Search
                | ActionInstruction::SearchAll
                | ActionInstruction::Memorize
                | ActionInstruction::Save
                | ActionInstruction::Forget
                | ActionInstruction::Erase
                | ActionInstruction::Alert
                | ActionInstruction::Echo
        );
        if named.target.is_some() && !target_required {
            return Err(ProductOSError::GenericError(format!(
                "target is not valid for {:?}",
                named.instruction
            )));
        }
        if target_required && named.target.is_none() {
            return Err(ProductOSError::GenericError(format!(
                "target is required for {:?}",
                named.instruction
            )));
        }
        if matches!(
            named.instruction,
            ActionInstruction::Step | ActionInstruction::Jump | ActionInstruction::Next
        ) && (named.group.is_none() || named.step.is_none())
        {
            return Err(ProductOSError::GenericError(format!(
                "group and step are required for {:?}",
                named.instruction
            )));
        }
        if matches!(
            named.instruction,
            ActionInstruction::Open
                | ActionInstruction::Switch
                | ActionInstruction::WaitFor
                | ActionInstruction::WaitForTestPositive
                | ActionInstruction::WaitForTestNegative
                | ActionInstruction::TypeText
                | ActionInstruction::Select
                | ActionInstruction::Memorize
                | ActionInstruction::Save
        ) && named.value.is_none()
        {
            return Err(ProductOSError::GenericError(format!(
                "value is required for {:?}",
                named.instruction
            )));
        }
        if named.instruction == ActionInstruction::Wait && named.wait_time.is_none() {
            return Err(ProductOSError::GenericError(
                "waitTime is required for wait".into(),
            ));
        }
        if named.wait_time.is_some() && named.instruction != ActionInstruction::Wait {
            return Err(ProductOSError::GenericError(
                "waitTime is valid only for the wait instruction; use waitAfterMs for an action delay".into(),
            ));
        }
        let wait_after_allowed = matches!(
            named.instruction,
            ActionInstruction::Click
                | ActionInstruction::Focus
                | ActionInstruction::TypeText
                | ActionInstruction::Select
                | ActionInstruction::ScrollTo
        );
        if named.wait_after_ms.is_some() && !wait_after_allowed {
            return Err(ProductOSError::GenericError(format!(
                "waitAfterMs is not valid for {:?}",
                named.instruction
            )));
        }
        let value_allowed = matches!(
            named.instruction,
            ActionInstruction::Open
                | ActionInstruction::Switch
                | ActionInstruction::WaitFor
                | ActionInstruction::WaitForTestPositive
                | ActionInstruction::WaitForTestNegative
                | ActionInstruction::TypeText
                | ActionInstruction::Select
                | ActionInstruction::Memorize
                | ActionInstruction::Save
        );
        if named.value.is_some() && !value_allowed {
            return Err(ProductOSError::GenericError(format!(
                "value is not valid for {:?}",
                named.instruction
            )));
        }
        if named.result_format.is_some()
            && !matches!(
                named.instruction,
                ActionInstruction::Search | ActionInstruction::SearchAll
            )
        {
            return Err(ProductOSError::GenericError(format!(
                "resultFormat is not valid for {:?}",
                named.instruction
            )));
        }
        if (named.group.is_some() || named.step.is_some())
            && !matches!(
                named.instruction,
                ActionInstruction::Step | ActionInstruction::Jump | ActionInstruction::Next
            )
        {
            return Err(ProductOSError::GenericError(
                "group and step are only valid for step, jump, and next".into(),
            ));
        }
        let is_condition_wait = matches!(
            named.instruction,
            ActionInstruction::WaitFor
                | ActionInstruction::WaitForTestPositive
                | ActionInstruction::WaitForTestNegative
        );
        if is_condition_wait && named.condition.is_none() {
            return Err(ProductOSError::GenericError(
                "condition is required for wait_for instructions".into(),
            ));
        }
        if named.condition.is_some() && !is_condition_wait {
            return Err(ProductOSError::GenericError(
                "condition is only valid for wait_for instructions".into(),
            ));
        }
        if named.condition.is_some() && !named.variables.is_empty() {
            return Err(ProductOSError::GenericError(
                "provide condition or variables, not both".into(),
            ));
        }
        let condition_variables = if let Some(condition) = named.condition.as_ref() {
            let supported_kind = matches!(
                condition.kind.as_str(),
                "visible" | "invisible" | "less" | "more" | "on_screen" | "match" | "not_match"
            );
            if !supported_kind {
                return Err(ProductOSError::GenericError(format!(
                    "condition.kind must be visible, invisible, less, more, on_screen, match, or not_match; received '{}'",
                    condition.kind
                )));
            }
            let match_condition = matches!(condition.kind.as_str(), "match" | "not_match");
            if match_condition
                && (condition.regex.is_none()
                    || condition.index1.is_none()
                    || condition.text_or_value.is_none())
            {
                return Err(ProductOSError::GenericError(
                    "match conditions require regex, index1, and textOrValue".into(),
                ));
            }
            if let Some(text_or_value) = condition.text_or_value.as_deref() {
                if !matches!(text_or_value, "text" | "value") {
                    return Err(ProductOSError::GenericError(
                        "condition.textOrValue must be text or value".into(),
                    ));
                }
            }
            if let Some(index1) = condition.index1.as_ref() {
                if !index1
                    .as_u64()
                    .is_some_and(|index| (1..=127).contains(&index))
                {
                    return Err(ProductOSError::GenericError(
                        "condition.index1 must be an integer from 1 to 127".into(),
                    ));
                }
            }
            if !match_condition
                && (condition.regex.is_some()
                    || condition.index1.is_some()
                    || condition.text_or_value.is_some())
            {
                return Err(ProductOSError::GenericError(
                    "regex, index1, and textOrValue are valid only for match conditions".into(),
                ));
            }
            if condition.count.is_some() && !matches!(condition.kind.as_str(), "less" | "more") {
                return Err(ProductOSError::GenericError(
                    "condition.count is valid only for less and more conditions".into(),
                ));
            }
            if let Some(count) = condition.count.as_ref() {
                if !count
                    .as_u64()
                    .is_some_and(|count| (1..=127).contains(&count))
                {
                    return Err(ProductOSError::GenericError(
                        "condition.count must be an integer from 1 to 127".into(),
                    ));
                }
            }
            let mut variables = vec![Value::String(condition.kind.clone())];
            if match_condition {
                variables.push(condition.regex.clone().expect("validated regex"));
                variables.push(condition.index1.clone().expect("validated index1"));
                variables.push(Value::String(
                    condition
                        .text_or_value
                        .clone()
                        .expect("validated textOrValue"),
                ));
            } else {
                variables.push(condition.count.clone().unwrap_or(Value::Null));
            }
            variables.push(
                condition
                    .next_group
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Bool(false)),
            );
            Some(variables)
        } else {
            None
        };
        if matches!(
            named.instruction,
            ActionInstruction::Click
                | ActionInstruction::Focus
                | ActionInstruction::TypeText
                | ActionInstruction::Select
                | ActionInstruction::ScrollTo
                | ActionInstruction::WaitFor
        ) && named
            .target
            .as_ref()
            .and_then(|target| target.index1.as_ref())
            .is_none()
        {
            return Err(ProductOSError::GenericError(format!(
                "target.index1 is required for {:?}",
                named.instruction
            )));
        }

        let mut normalized = serde_json::Map::new();
        let has_variables = !named.variables.is_empty();
        normalized.insert(
            "instruction".into(),
            serde_json::to_value(&named.instruction).expect("ActionInstruction is serializable"),
        );
        if let Some(target) = named.target {
            normalized.insert("search".into(), target.value);
            if target.kind == SearchKind::None {
                return Err(ProductOSError::GenericError(
                    "target.kind must be css, xpath, id, name, variable, header, or location"
                        .into(),
                ));
            }
            normalized.insert(
                "search_kind".into(),
                serde_json::to_value(target.kind).expect("SearchKind is serializable"),
            );
            if let Some(index1) = target.index1 {
                normalized.insert("which".into(), index1);
            }
        }
        if matches!(named.instruction, ActionInstruction::Step) {
            let mut variables = vec![
                Value::String(named.group.expect("validated group")),
                Value::String(named.step.expect("validated step")),
            ];
            variables.extend(named.variables.clone());
            normalized.insert("variables".into(), Value::Array(variables));
        } else {
            if let Some(group) = named.group {
                normalized.insert("search".into(), Value::String(group));
            }
            if let Some(step) = named.step {
                normalized.insert("value".into(), Value::String(step));
            }
        }
        if let Some(value) = named.value {
            normalized.insert("value".into(), value);
        }
        if let Some(result_format) = named.result_format {
            normalized.insert(
                "result_format".into(),
                serde_json::to_value(result_format).expect("SearchResultFormat is serializable"),
            );
        }
        if let Some(variables) = condition_variables {
            normalized.insert("variables".into(), Value::Array(variables));
        } else if !normalized.contains_key("variables") && has_variables {
            normalized.insert("variables".into(), Value::Array(named.variables));
        }
        if let Some(wait_time) = named.wait_time {
            normalized.insert("value".into(), serde_json::json!(wait_time));
        }
        if let Some(wait_after_ms) = named.wait_after_ms {
            normalized.insert("wait_time".into(), serde_json::json!(wait_after_ms));
        }
        if let Some(behaviour) = named.behaviour {
            normalized.insert(
                "behaviour".into(),
                serde_json::to_value(behaviour).map_err(|error| {
                    ProductOSError::GenericError(format!("Invalid action behaviour: {error}"))
                })?,
            );
        }
        Self::json_to_action(&Value::Object(normalized))
    }

    pub fn json_to_action(json_action: &Value) -> Result<Action, ProductOSError> {
        if json_action
            .as_object()
            .is_some_and(|object| object.contains_key("version"))
        {
            return Self::named_to_action(json_action);
        }
        match json_action {
            Value::Object(map) => {
                let instruction = map.get("instruction").ok_or_else(|| {
                    ProductOSError::GenericError("Action instruction is required".to_string())
                })?;
                let instruction: ActionInstruction = serde_json::from_value(instruction.to_owned())
                    .map_err(|error| {
                        ProductOSError::GenericError(format!("Invalid action instruction: {error}"))
                    })?;
                let action = Action {
                    instruction: instruction.clone(),
                    search: match map.get("search") {
                        None => ActionSearch::Empty,
                        Some(v) => ActionSearch::Value(v.to_owned()),
                    },
                    search_kind: match map.get("search_kind") {
                        None => ActionSearchKind::None,
                        Some(v) => ActionSearchKind::Value(v.to_owned()),
                    },
                    which: match map.get("which") {
                        None if matches!(
                            instruction,
                            ActionInstruction::Alert
                                | ActionInstruction::Echo
                                | ActionInstruction::Search
                        ) =>
                        {
                            ActionWhich::Number(1)
                        }
                        None => ActionWhich::None,
                        Some(v) => ActionWhich::Value(v.to_owned()),
                    },
                    value: match map.get("value") {
                        None => ActionValue::NoValue,
                        Some(v) => ActionValue::Value(v.to_owned()),
                    },
                    result_format: match map.get("result_format") {
                        None => ActionResultFormat::Default,
                        Some(v) => ActionResultFormat::Value(v.to_owned()),
                    },
                    variables: match map.get("variables") {
                        None => ActionVariables::new(),
                        Some(v) => {
                            let mut variables = ActionVariables::new();
                            JsonAction::json_to_variable(v.to_owned(), &mut variables);
                            variables
                        }
                    },
                    wait_time: match map.get("wait_time") {
                        None => None,
                        Some(v) => serde_json::from_value(v.to_owned()).map_err(|error| {
                            ProductOSError::GenericError(format!(
                                "Invalid action wait_time: {error}"
                            ))
                        })?,
                    },
                    behaviour: match map.get("behaviour") {
                        None => None,
                        Some(v) => serde_json::from_value(v.to_owned()).map_err(|error| {
                            ProductOSError::GenericError(format!(
                                "Invalid action behaviour: {error}"
                            ))
                        })?,
                    },
                };

                Ok(action)
            }
            _ => Err(ProductOSError::GenericError(
                "Action is not an object".to_string(),
            )),
        }
    }

    fn json_to_variable(value: Value, variables: &mut ActionVariables) {
        match value {
            Value::Null => {}
            Value::Bool(b) => variables.push(Value::Bool(b.to_owned())),
            Value::Number(n) => variables.push(Value::Number(n.to_owned())),
            Value::String(s) => variables.push(Value::String(s.to_owned())),
            Value::Array(a) => {
                for v in a {
                    variables.push(v.to_owned());
                }
            }
            Value::Object(o) => {
                for (_k, v) in o {
                    variables.push(v.to_owned());
                }
            }
        }
    }

    pub fn get_search_value_array(
        action_config: &Vec<Value>,
        position: Option<usize>,
    ) -> Result<ActionSearch, ProductOSError> {
        match action_config.get(position.unwrap_or(1)) {
            None => Err(ProductOSError::GenericError(format!(
                "Search value missing for action config: {:?}",
                action_config
            ))),
            Some(v) => match v {
                Value::String(s) => Ok(ActionSearch::Value(Value::String(s.to_owned()))),
                Value::Array(a) => {
                    match ArrayFunction::convert_function_array_to_definition(None, a) {
                        Ok(f) => Ok(ActionSearch::Function(f)),
                        Err(_) => Err(ProductOSError::GenericError(format!(
                            "Invalid search function for action given: {:?}",
                            action_config
                        ))),
                    }
                }
                _ => Err(ProductOSError::GenericError(format!(
                    "Invalid search value for action given: {:?}",
                    action_config
                ))),
            },
        }
    }

    pub fn get_search_kind_array(
        action_config: &Vec<Value>,
        position: Option<usize>,
    ) -> Result<ActionSearchKind, ProductOSError> {
        match action_config.get(position.unwrap_or(2)) {
            None => Err(ProductOSError::GenericError(format!(
                "Search kind missing for action config: {:?}",
                action_config
            ))),
            Some(v) => match v {
                Value::String(s) => Ok(ActionSearchKind::Value(Value::String(s.to_owned()))),
                Value::Array(a) => {
                    match ArrayFunction::convert_function_array_to_definition(None, a) {
                        Ok(f) => Ok(ActionSearchKind::Function(f)),
                        Err(_) => Err(ProductOSError::GenericError(format!(
                            "Invalid search kind function for action given: {:?}",
                            action_config
                        ))),
                    }
                }
                _ => Err(ProductOSError::GenericError(format!(
                    "Invalid search kind value for action given: {:?}",
                    action_config
                ))),
            },
        }
    }

    pub fn get_which_position_array(
        action_config: &Vec<Value>,
        position: Option<usize>,
        optional: bool,
    ) -> Result<ActionWhich, ProductOSError> {
        match action_config.get(position.unwrap_or(3)) {
            None => {
                if optional {
                    Ok(ActionWhich::None)
                } else {
                    Err(ProductOSError::GenericError(format!(
                        "Which position missing for action config: {:?}",
                        action_config
                    )))
                }
            }
            Some(v) => match v {
                Value::Number(n) => Ok(ActionWhich::Value(Value::Number(n.to_owned()))),
                Value::Array(a) => {
                    match ArrayFunction::convert_function_array_to_definition(None, a) {
                        Ok(f) => Ok(ActionWhich::Function(f)),
                        Err(_) => Err(ProductOSError::GenericError(format!(
                            "Invalid which function for action given: {:?}",
                            action_config
                        ))),
                    }
                }
                _ => Err(ProductOSError::GenericError(format!(
                    "Invalid which value for action given: {:?}",
                    action_config
                ))),
            },
        }
    }

    fn get_which_position_array_default_first(
        action_config: &Vec<Value>,
    ) -> Result<ActionWhich, ProductOSError> {
        match JsonAction::get_which_position_array(action_config, None, true)? {
            ActionWhich::None => Ok(ActionWhich::Number(1)),
            which => Ok(which),
        }
    }

    pub fn get_variables_array(
        action_config: &Vec<Value>,
        starting_position: usize,
        optional: bool,
    ) -> Result<ActionVariables, ProductOSError> {
        let mut vars = ActionVariables::new();

        if starting_position < action_config.len() {
            for var in starting_position..action_config.len() {
                match action_config.get(var) {
                    Some(value) => vars.push(value.clone()),
                    None => {
                        if !optional {
                            return Err(ProductOSError::GenericError(format!(
                                "Invalid variable value for action given: {:?}",
                                action_config
                            )));
                        }
                    }
                }
            }
        }

        Ok(vars)
    }

    pub fn get_value_array(
        action_config: &Vec<Value>,
        position: usize,
    ) -> Result<ActionValue, ProductOSError> {
        match action_config.get(position) {
            None => Err(ProductOSError::GenericError(format!(
                "Invalid value for action given: {:?}",
                action_config
            ))),
            Some(v) => Ok(ActionValue::Value(v.to_owned())),
        }
    }

    pub fn get_result_format_array(
        action_config: &Vec<Value>,
        position: usize,
        optional: bool,
    ) -> Result<ActionResultFormat, ProductOSError> {
        match action_config.get(position) {
            None => {
                if optional {
                    Ok(ActionResultFormat::Default)
                } else {
                    Err(ProductOSError::GenericError(format!(
                        "Invalid value for action given: {:?}",
                        action_config
                    )))
                }
            }
            Some(v) => match v {
                Value::String(_) => Ok(ActionResultFormat::Value(v.to_owned())),
                Value::Array(a) => {
                    match ArrayFunction::convert_function_array_to_definition(None, a) {
                        Ok(f) => Ok(ActionResultFormat::Function(f)),
                        Err(_) => Err(ProductOSError::GenericError(format!(
                            "Invalid result format function for action given: {:?}",
                            action_config
                        ))),
                    }
                }
                _ => Err(ProductOSError::GenericError(format!(
                    "Invalid result format value for action given: {:?}",
                    action_config
                ))),
            },
        }
    }

    pub fn json_array_to_action(json_action: &Vec<Value>) -> Result<Action, ProductOSError> {
        let first = json_action
            .first()
            .ok_or_else(|| ProductOSError::GenericError("Empty action array".to_string()))?;
        match first {
            Value::String(name) => match name.as_str() {
                "get_content" => {
                    if !json_action.is_empty() {
                        Ok(Action {
                            instruction: ActionInstruction::GetContent,
                            search: ActionSearch::Empty,
                            search_kind: ActionSearchKind::None,
                            which: ActionWhich::None,
                            result_format: ActionResultFormat::Default,
                            value: ActionValue::NoValue,
                            variables: JsonAction::get_variables_array(json_action, 1, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "step" => {
                    if !json_action.is_empty() {
                        Ok(Action {
                            instruction: ActionInstruction::Step,
                            search: ActionSearch::Empty,
                            search_kind: ActionSearchKind::None,
                            which: ActionWhich::None,
                            result_format: ActionResultFormat::Default,
                            value: ActionValue::NoValue,
                            variables: JsonAction::get_variables_array(json_action, 1, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "jump" => {
                    if json_action.len() >= 3 {
                        Ok(Action {
                            instruction: ActionInstruction::Jump,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: ActionSearchKind::None,
                            which: ActionWhich::None,
                            result_format: ActionResultFormat::Default,
                            value: JsonAction::get_value_array(json_action, 2)?,
                            variables: JsonAction::get_variables_array(json_action, 3, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "next" => {
                    if json_action.len() >= 3 {
                        Ok(Action {
                            instruction: ActionInstruction::Next,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: ActionSearchKind::None,
                            result_format: ActionResultFormat::Default,
                            which: ActionWhich::None,
                            value: JsonAction::get_value_array(json_action, 2)?,
                            variables: JsonAction::get_variables_array(json_action, 3, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "wait_for_test_positive" | "wait_for_test_negative" => {
                    if json_action.len() >= 4 {
                        Ok(Action {
                            instruction: if name.as_str() == "wait_for_test_positive" {
                                ActionInstruction::WaitForTestPositive
                            } else {
                                ActionInstruction::WaitForTestNegative
                            },
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: JsonAction::get_search_kind_array(json_action, None)?,
                            which: ActionWhich::None,
                            result_format: ActionResultFormat::Default,
                            value: JsonAction::get_value_array(json_action, 3)?,
                            variables: JsonAction::get_variables_array(json_action, 4, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "open" => {
                    if json_action.len() >= 2 {
                        Ok(Action {
                            instruction: ActionInstruction::Open,
                            search: ActionSearch::Empty,
                            search_kind: ActionSearchKind::None,
                            which: ActionWhich::None,
                            result_format: ActionResultFormat::Default,
                            value: JsonAction::get_value_array(json_action, 1)?,
                            variables: JsonAction::get_variables_array(json_action, 2, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "close" => {
                    if !json_action.is_empty() {
                        Ok(Action {
                            instruction: ActionInstruction::Close,
                            search: ActionSearch::Empty,
                            search_kind: ActionSearchKind::None,
                            which: ActionWhich::None,
                            result_format: ActionResultFormat::Default,
                            value: ActionValue::NoValue,
                            variables: JsonAction::get_variables_array(json_action, 1, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "switch" => {
                    if json_action.len() >= 2 {
                        Ok(Action {
                            instruction: ActionInstruction::Switch,
                            search: ActionSearch::Empty,
                            search_kind: ActionSearchKind::None,
                            which: ActionWhich::None,
                            result_format: ActionResultFormat::Default,
                            value: JsonAction::get_value_array(json_action, 1)?,
                            variables: JsonAction::get_variables_array(json_action, 2, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "memorize" => {
                    if json_action.len() >= 3 {
                        Ok(Action {
                            instruction: ActionInstruction::Memorize,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: ActionSearchKind::None,
                            which: ActionWhich::None,
                            result_format: ActionResultFormat::Default,
                            value: JsonAction::get_value_array(json_action, 2)?,
                            variables: JsonAction::get_variables_array(json_action, 3, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "save" => {
                    if json_action.len() >= 3 {
                        Ok(Action {
                            instruction: ActionInstruction::Save,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: ActionSearchKind::None,
                            which: ActionWhich::None,
                            result_format: ActionResultFormat::Default,
                            value: JsonAction::get_value_array(json_action, 2)?,
                            variables: JsonAction::get_variables_array(json_action, 3, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "forget" => {
                    if json_action.len() >= 2 {
                        Ok(Action {
                            instruction: ActionInstruction::Forget,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: ActionSearchKind::None,
                            which: ActionWhich::None,
                            result_format: ActionResultFormat::Default,
                            value: ActionValue::NoValue,
                            variables: JsonAction::get_variables_array(json_action, 2, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "erase" => {
                    if json_action.len() >= 2 {
                        Ok(Action {
                            instruction: ActionInstruction::Erase,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: ActionSearchKind::None,
                            which: ActionWhich::None,
                            result_format: ActionResultFormat::Default,
                            value: ActionValue::NoValue,
                            variables: JsonAction::get_variables_array(json_action, 2, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "alert" => {
                    if json_action.len() >= 3 {
                        Ok(Action {
                            instruction: ActionInstruction::Alert,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: JsonAction::get_search_kind_array(json_action, None)?,
                            which: JsonAction::get_which_position_array_default_first(json_action)?,
                            result_format: ActionResultFormat::Default,
                            value: ActionValue::NoValue,
                            variables: JsonAction::get_variables_array(json_action, 4, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "echo" => {
                    if json_action.len() >= 3 {
                        Ok(Action {
                            instruction: ActionInstruction::Echo,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: JsonAction::get_search_kind_array(json_action, None)?,
                            which: JsonAction::get_which_position_array_default_first(json_action)?,
                            result_format: ActionResultFormat::Default,
                            value: ActionValue::NoValue,
                            variables: JsonAction::get_variables_array(json_action, 4, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "wait" => {
                    if json_action.len() >= 2 {
                        Ok(Action {
                            instruction: ActionInstruction::Wait,
                            search: ActionSearch::Empty,
                            search_kind: ActionSearchKind::None,
                            which: ActionWhich::None,
                            result_format: ActionResultFormat::Default,
                            value: JsonAction::get_value_array(json_action, 1)?,
                            variables: JsonAction::get_variables_array(json_action, 2, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "wait_for" => {
                    if json_action.len() >= 5 {
                        Ok(Action {
                            instruction: ActionInstruction::WaitFor,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: JsonAction::get_search_kind_array(json_action, None)?,
                            which: JsonAction::get_which_position_array(json_action, None, false)?,
                            result_format: ActionResultFormat::Default,
                            value: JsonAction::get_value_array(json_action, 4)?,
                            variables: JsonAction::get_variables_array(json_action, 5, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "type_text" => {
                    if json_action.len() >= 5 {
                        Ok(Action {
                            instruction: ActionInstruction::TypeText,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: JsonAction::get_search_kind_array(json_action, None)?,
                            which: JsonAction::get_which_position_array(json_action, None, false)?,
                            result_format: ActionResultFormat::Default,
                            value: JsonAction::get_value_array(json_action, 4)?,
                            variables: JsonAction::get_variables_array(json_action, 5, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "select" => {
                    if json_action.len() >= 5 {
                        Ok(Action {
                            instruction: ActionInstruction::Select,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: JsonAction::get_search_kind_array(json_action, None)?,
                            which: JsonAction::get_which_position_array(json_action, None, false)?,
                            result_format: ActionResultFormat::Default,
                            value: JsonAction::get_value_array(json_action, 4)?,
                            variables: JsonAction::get_variables_array(json_action, 5, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "click" => {
                    if json_action.len() >= 4 {
                        Ok(Action {
                            instruction: ActionInstruction::Click,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: JsonAction::get_search_kind_array(json_action, None)?,
                            which: JsonAction::get_which_position_array(json_action, None, false)?,
                            result_format: ActionResultFormat::Default,
                            value: ActionValue::NoValue,
                            variables: JsonAction::get_variables_array(json_action, 4, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "scroll_to" => {
                    if json_action.len() >= 4 {
                        Ok(Action {
                            instruction: ActionInstruction::ScrollTo,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: JsonAction::get_search_kind_array(json_action, None)?,
                            which: JsonAction::get_which_position_array(json_action, None, false)?,
                            result_format: ActionResultFormat::Default,
                            value: ActionValue::NoValue,
                            variables: JsonAction::get_variables_array(json_action, 4, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "focus" => {
                    if json_action.len() >= 4 {
                        Ok(Action {
                            instruction: ActionInstruction::Focus,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: JsonAction::get_search_kind_array(json_action, None)?,
                            which: JsonAction::get_which_position_array(json_action, None, false)?,
                            result_format: ActionResultFormat::Default,
                            value: ActionValue::NoValue,
                            variables: JsonAction::get_variables_array(json_action, 4, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "search" => {
                    if json_action.len() >= 3 {
                        // A result-format string in slot 4 is a friendly shorthand for the
                        // first result. Otherwise slot 4 retains its legacy index meaning.
                        let format_in_index_slot = matches!(
                            json_action.get(3),
                            Some(Value::String(format))
                                if JsonAction::translate_result_format(&Value::String(format.clone())).is_ok()
                        );
                        let (which, result_format, variables_start) = if format_in_index_slot {
                            (
                                ActionWhich::Number(1),
                                JsonAction::get_result_format_array(json_action, 3, false)?,
                                4,
                            )
                        } else {
                            (
                                JsonAction::get_which_position_array_default_first(json_action)?,
                                JsonAction::get_result_format_array(json_action, 4, true)?,
                                5,
                            )
                        };
                        Ok(Action {
                            instruction: ActionInstruction::Search,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: JsonAction::get_search_kind_array(json_action, None)?,
                            which,
                            result_format,
                            value: ActionValue::NoValue,
                            variables: JsonAction::get_variables_array(
                                json_action,
                                variables_start,
                                true,
                            )?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                "search_all" => {
                    if json_action.len() >= 3 {
                        Ok(Action {
                            instruction: ActionInstruction::SearchAll,
                            search: JsonAction::get_search_value_array(json_action, None)?,
                            search_kind: JsonAction::get_search_kind_array(json_action, None)?,
                            which: ActionWhich::None,
                            result_format: JsonAction::get_result_format_array(
                                json_action,
                                3,
                                true,
                            )?,
                            value: ActionValue::NoValue,
                            variables: JsonAction::get_variables_array(json_action, 4, true)?,
                            wait_time: None,
                            behaviour: None,
                        })
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Parameters missing for action: {:?}",
                            json_action
                        )))
                    }
                }
                _ => Err(ProductOSError::GenericError(format!(
                    "Invalid action name given: {:?}",
                    name
                ))),
            },
            _ => Err(ProductOSError::GenericError(format!(
                "Invalid action format given: {:?}",
                first
            ))),
        }
    }

    pub fn translate_search_kind_array(
        action_config: &Vec<Value>,
    ) -> Result<SearchKind, ProductOSError> {
        let value = action_config.get(1).ok_or_else(|| {
            ProductOSError::GenericError("Search kind missing for action array".to_string())
        })?;
        JsonAction::translate_search_kind(value)
    }

    pub fn translate_search_kind(action_config: &Value) -> Result<SearchKind, ProductOSError> {
        match action_config {
            Value::String(search_kind) => match search_kind.as_str() {
                "css" => Ok(SearchKind::CSS),
                "xpath" => Ok(SearchKind::XPath),
                "name" => Ok(SearchKind::Name),
                "id" => Ok(SearchKind::ID),
                "variable" => Ok(SearchKind::Variable),
                "header" => Ok(SearchKind::Header),
                "location" => Ok(SearchKind::Location),
                _ => Err(ProductOSError::GenericError(format!(
                    "Invalid search kind for action given: {:?}",
                    search_kind
                ))),
            },
            _ => Err(ProductOSError::GenericError(format!(
                "Invalid search kind format for action given: {:?}",
                action_config
            ))),
        }
    }

    pub fn translate_result_format_array(
        action_config: &Vec<Value>,
    ) -> Result<SearchResultFormat, ProductOSError> {
        let value = action_config.get(1).ok_or_else(|| {
            ProductOSError::GenericError("Result format missing for action array".to_string())
        })?;
        JsonAction::translate_result_format(value)
    }

    pub fn translate_result_format(
        action_config: &Value,
    ) -> Result<SearchResultFormat, ProductOSError> {
        match action_config {
            Value::String(result_format) => match result_format.as_str() {
                "element" => Ok(SearchResultFormat::Element),
                "location" | "position" => Ok(SearchResultFormat::Location),
                "object" => Ok(SearchResultFormat::Object),
                "raw" => Ok(SearchResultFormat::Raw),
                "text" => Ok(SearchResultFormat::Text),
                "value" => Ok(SearchResultFormat::Value),
                _ => Err(ProductOSError::GenericError(format!(
                    "Invalid search kind for action given: {:?}",
                    result_format
                ))),
            },
            _ => Err(ProductOSError::GenericError(format!(
                "Invalid search kind format for action given: {:?}",
                action_config
            ))),
        }
    }

    pub fn translate_search_string_array(
        action_config: &Vec<Value>,
    ) -> Result<String, ProductOSError> {
        let value = action_config.get(2).ok_or_else(|| {
            ProductOSError::GenericError("Search string missing for action array".to_string())
        })?;
        JsonAction::translate_search_string(value)
    }

    pub fn translate_search_string(action_config: &Value) -> Result<String, ProductOSError> {
        match action_config {
            Value::String(search_kind) => Ok(search_kind.to_string()),
            _ => Err(ProductOSError::GenericError(format!(
                "Invalid search format for action given: {:?}",
                action_config
            ))),
        }
    }

    pub fn translate_which_position_array(
        action_config: &Vec<Value>,
    ) -> Result<i8, ProductOSError> {
        let value = action_config.get(3).ok_or_else(|| {
            ProductOSError::GenericError("Which position missing for action array".to_string())
        })?;
        JsonAction::translate_which_position(value)
    }

    pub fn translate_which_position(action_config: &Value) -> Result<i8, ProductOSError> {
        match action_config {
            Value::Number(which) => match which.as_i64() {
                None => Err(ProductOSError::GenericError(format!(
                    "Invalid which position format for action given: {:?}",
                    which
                ))),
                Some(number) => {
                    if number > 0 {
                        match i8::try_from(number) {
                            Ok(value) => Ok(value),
                            Err(_) => Err(ProductOSError::GenericError(format!(
                                "Invalid which position format for action given: {:?}",
                                number
                            ))),
                        }
                    } else {
                        Err(ProductOSError::GenericError(format!(
                            "Invalid which position less than zero for action given: {:?}",
                            number
                        )))
                    }
                }
            },
            Value::String(which) => match which.to_lowercase().as_str() {
                "first" => Ok(1),
                "last" => Ok(-1),
                other => Err(ProductOSError::GenericError(format!(
                    "Invalid which position format for action given: {other}"
                ))),
            },
            Value::Array(a) => {
                let result = String::new();

                match ArrayFunction::perform_function_array(
                    Some(result),
                    a,
                    &mut ActionMemory::new(),
                ) {
                    Ok(v) => {
                        match v {
                            Value::Null => Ok(-1),
                            Value::Number(n) => match n.as_i64() {
                                None => Err(ProductOSError::GenericError(format!(
                                    "Invalid n position format for action given: {:?}",
                                    n
                                ))),
                                Some(number) => {
                                    if number > 0 {
                                        match i8::try_from(number) {
                                            Ok(value) => Ok(value),
                                            Err(_) => Err(ProductOSError::GenericError(format!(
                                                "Invalid n position format for action given: {:?}",
                                                number
                                            ))),
                                        }
                                    } else {
                                        Err(ProductOSError::GenericError(format!("Invalid n position less than zero for action given: {:?}", number)))
                                    }
                                }
                            },
                            _ => Ok(-1),
                        }
                    }
                    Err(v) => {
                        match v {
                            Value::Null => Ok(-1),
                            Value::Number(n) => match n.as_i64() {
                                None => Err(ProductOSError::GenericError(format!(
                                    "Invalid n position format for action given: {:?}",
                                    n
                                ))),
                                Some(number) => {
                                    if number > 0 {
                                        match i8::try_from(number) {
                                            Ok(value) => Ok(value),
                                            Err(_) => Err(ProductOSError::GenericError(format!(
                                                "Invalid n position format for action given: {:?}",
                                                number
                                            ))),
                                        }
                                    } else {
                                        Err(ProductOSError::GenericError(format!("Invalid n position less than zero for action given: {:?}", number)))
                                    }
                                }
                            },
                            _ => Err(ProductOSError::GenericError(
                                "Invalid value provided for n position".to_string(),
                            )),
                        }
                    }
                }
            }
            _ => Err(ProductOSError::GenericError(format!(
                "Invalid which position format for action given: {:?}",
                action_config
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_json_to_action_click() {
        let json = json!({
            "instruction": "click",
            "search": "button",
            "search_kind": "id",
            "which": 1
        });

        let action = JsonAction::json_to_action(&json).unwrap();
        assert_eq!(action.instruction, ActionInstruction::Click);
    }

    #[test]
    fn searches_and_alerts_default_to_the_first_match_when_index_is_omitted() {
        let search = JsonAction::json_array_to_action(&vec![
            json!("search"),
            json!("#submit"),
            json!("css"),
        ])
        .unwrap();
        assert!(matches!(search.which, ActionWhich::Number(1)));

        let alert =
            JsonAction::json_array_to_action(&vec![json!("alert"), json!("#submit"), json!("css")])
                .unwrap();
        assert!(matches!(alert.which, ActionWhich::Number(1)));

        let shorthand = JsonAction::json_array_to_action(&vec![
            json!("search"),
            json!("#submit"),
            json!("css"),
            json!("text"),
        ])
        .unwrap();
        assert!(matches!(shorthand.which, ActionWhich::Number(1)));
        assert!(matches!(
            shorthand.result_format,
            ActionResultFormat::Value(Value::String(ref format)) if format == "text"
        ));

        let named = JsonAction::json_to_action(&json!({
            "instruction":"search", "search":"#submit", "search_kind":"css"
        }))
        .unwrap();
        assert!(matches!(named.which, ActionWhich::Number(1)));
    }

    #[test]
    fn test_json_to_action_type_text() {
        let json = json!({
            "instruction": "type_text",
            "search": "input",
            "search_kind": "id",
            "value": "test text"
        });

        let action = JsonAction::json_to_action(&json).unwrap();
        assert_eq!(action.instruction, ActionInstruction::TypeText);
    }

    #[test]
    fn test_json_to_action_wait() {
        let json = json!({
            "instruction": "wait",
            "wait_time": 1000
        });

        let action = JsonAction::json_to_action(&json).unwrap();
        assert_eq!(action.instruction, ActionInstruction::Wait);
        assert_eq!(action.wait_time, Some(1000));
    }

    #[test]
    fn test_json_to_action_invalid() {
        let json = json!("not an object");
        let result = JsonAction::json_to_action(&json);
        assert!(result.is_err());
    }

    #[test]
    fn malformed_object_actions_return_errors_instead_of_panicking() {
        assert!(JsonAction::json_to_action(&json!({})).is_err());
        assert!(JsonAction::json_to_action(&json!({ "instruction": "not-an-action" })).is_err());
        assert!(
            JsonAction::json_to_action(&json!({ "instruction": "wait", "wait_time": "soon" }))
                .is_err()
        );
        assert!(JsonAction::translate_search_kind_array(&vec![json!("search")]).is_err());
        assert!(JsonAction::translate_result_format_array(&vec![json!("result")]).is_err());
        assert!(JsonAction::translate_search_string_array(&vec![json!("search")]).is_err());
        assert!(JsonAction::translate_which_position_array(&vec![json!("search")]).is_err());
    }

    #[test]
    fn versioned_named_instruction_normalizes_to_the_legacy_action() {
        let named = JsonAction::json_to_action(&json!({
            "version": 1,
            "instruction": "click",
            "target": {"kind": "css", "value": "button.submit", "index1": 2}
        }))
        .unwrap();
        let legacy = JsonAction::json_to_action(&json!({
            "instruction": "click",
            "search": "button.submit",
            "search_kind": "css",
            "which": 2
        }))
        .unwrap();

        assert_eq!(named.instruction, legacy.instruction);
        assert!(
            matches!(named.search, ActionSearch::Value(Value::String(ref s)) if s == "button.submit")
        );
        assert!(
            matches!(named.search_kind, ActionSearchKind::Value(Value::String(ref s)) if s == "css")
        );
        assert!(
            matches!(named.which, ActionWhich::Value(Value::Number(ref n)) if n.as_i64() == Some(2))
        );
    }

    #[test]
    fn versioned_named_format_covers_each_instruction_family() {
        let target = json!({"kind":"css", "value":"#x", "index1":1});
        let cases = vec![
            (
                json!({"version":1,"instruction":"get_content"}),
                ActionInstruction::GetContent,
            ),
            (
                json!({"version":1,"instruction":"step","group":"g","step":"s"}),
                ActionInstruction::Step,
            ),
            (
                json!({"version":1,"instruction":"jump","group":"g","step":"s"}),
                ActionInstruction::Jump,
            ),
            (
                json!({"version":1,"instruction":"next","group":"g","step":"s"}),
                ActionInstruction::Next,
            ),
            (
                json!({"version":1,"instruction":"wait","waitTime":5}),
                ActionInstruction::Wait,
            ),
            (
                json!({"version":1,"instruction":"open","value":"https://example.test"}),
                ActionInstruction::Open,
            ),
            (
                json!({"version":1,"instruction":"close"}),
                ActionInstruction::Close,
            ),
            (
                json!({"version":1,"instruction":"switch","value":1}),
                ActionInstruction::Switch,
            ),
            (
                json!({"version":1,"instruction":"wait_for","target":target,"value":100,"condition":{"kind":"visible"}}),
                ActionInstruction::WaitFor,
            ),
            (
                json!({"version":1,"instruction":"wait_for_test_positive","target":target,"value":100,"condition":{"kind":"visible"}}),
                ActionInstruction::WaitForTestPositive,
            ),
            (
                json!({"version":1,"instruction":"wait_for_test_negative","target":target,"value":100,"condition":{"kind":"invisible"}}),
                ActionInstruction::WaitForTestNegative,
            ),
            (
                json!({"version":1,"instruction":"click","target":target}),
                ActionInstruction::Click,
            ),
            (
                json!({"version":1,"instruction":"focus","target":target}),
                ActionInstruction::Focus,
            ),
            (
                json!({"version":1,"instruction":"type_text","target":target,"value":"hello"}),
                ActionInstruction::TypeText,
            ),
            (
                json!({"version":1,"instruction":"select","target":target,"value":"yes"}),
                ActionInstruction::Select,
            ),
            (
                json!({"version":1,"instruction":"scroll_to","target":target}),
                ActionInstruction::ScrollTo,
            ),
            (
                json!({"version":1,"instruction":"memorize","target":target,"value":"v"}),
                ActionInstruction::Memorize,
            ),
            (
                json!({"version":1,"instruction":"save","target":target,"value":"v"}),
                ActionInstruction::Save,
            ),
            (
                json!({"version":1,"instruction":"forget","target":target}),
                ActionInstruction::Forget,
            ),
            (
                json!({"version":1,"instruction":"erase","target":target}),
                ActionInstruction::Erase,
            ),
            (
                json!({"version":1,"instruction":"alert","target":target}),
                ActionInstruction::Alert,
            ),
            (
                json!({"version":1,"instruction":"echo","target":target}),
                ActionInstruction::Echo,
            ),
            (
                json!({"version":1,"instruction":"search","target":target,"resultFormat":"text"}),
                ActionInstruction::Search,
            ),
            (
                json!({"version":1,"instruction":"search_all","target":target,"resultFormat":"object"}),
                ActionInstruction::SearchAll,
            ),
            (
                json!({"version":1,"instruction":"result"}),
                ActionInstruction::Result,
            ),
        ];

        for (input, expected) in cases {
            let action = JsonAction::json_to_action(&input)
                .unwrap_or_else(|error| panic!("failed to parse {input}: {error}"));
            assert_eq!(action.instruction, expected, "input: {input}");
        }
    }

    #[test]
    fn versioned_named_instruction_rejects_unknown_fields_versions_and_missing_targets() {
        let unsupported_version = JsonAction::json_to_action(&json!({
            "version": 2, "instruction": "click", "target": {"kind":"css", "value":"#x"}
        }))
        .err()
        .unwrap();
        assert!(format!("{unsupported_version}").contains("Unsupported named action version"));
        assert!(JsonAction::json_to_action(&json!({
            "version": 1, "instruction": "click", "surprise": true
        }))
        .is_err());
        let missing_target = JsonAction::json_to_action(&json!({
            "version": 1, "instruction": "click"
        }))
        .err()
        .unwrap();
        assert!(format!("{missing_target}").contains("target is required"));
        let invalid_wait_time = JsonAction::json_to_action(&json!({
            "version": 1,
            "instruction": "click",
            "target": {"kind":"css","value":"#x","index1":1},
            "waitTime": 250
        }))
        .err()
        .unwrap();
        assert!(format!("{invalid_wait_time}")
            .contains("waitTime is valid only for the wait instruction"));
        let missing_fixed_wait = JsonAction::json_to_action(&json!({
            "version": 1,
            "instruction": "wait",
            "waitAfterMs": 250
        }))
        .err()
        .unwrap();
        assert!(format!("{missing_fixed_wait}").contains("waitTime is required for wait"));
    }

    #[test]
    fn parser_reports_compatibility_format_diagnostics() {
        let (_, legacy) =
            JsonAction::json_to_action_with_diagnostics(&json!(["wait", 25])).unwrap();
        assert_eq!(legacy.source_format, "legacy_positional_array");
        assert_eq!(legacy.notices[0].code, "legacy_positional_action");
        assert_eq!(legacy.normalized_action["instruction"], "wait");
        assert_eq!(legacy.normalized_action["value"]["value"], 25);

        let (_, named) = JsonAction::json_to_action_with_diagnostics(&json!({
            "version": 1,
            "instruction": "wait",
            "waitTime": 25
        }))
        .unwrap();
        assert_eq!(named.source_format, "named_v1");
        assert!(named.notices.is_empty());
    }

    #[test]
    fn versioned_named_wait_and_flow_fields_keep_their_legacy_meanings() {
        let wait = JsonAction::json_to_action(&json!({
            "version": 1, "instruction": "wait", "waitTime": 250
        }))
        .unwrap();
        assert!(matches!(
            wait.value,
            ActionValue::Value(Value::Number(ref value)) if value.as_u64() == Some(250)
        ));
        assert_eq!(wait.wait_time, None);

        let click_with_delay = JsonAction::json_to_action(&json!({
            "version": 1,
            "instruction": "click",
            "target": {"kind":"css","value":"#submit","index1":1},
            "waitAfterMs": 150
        }))
        .unwrap();
        assert_eq!(click_with_delay.wait_time, Some(150));

        let jump = JsonAction::json_to_action(&json!({
            "version": 1, "instruction": "jump", "group": "checkout", "step": "payment"
        }))
        .unwrap();
        assert!(
            matches!(jump.search, ActionSearch::Value(Value::String(ref group)) if group == "checkout")
        );
        assert!(
            matches!(jump.value, ActionValue::Value(Value::String(ref step)) if step == "payment")
        );

        let wait_for = JsonAction::json_to_action(&json!({
            "version": 1,
            "instruction": "wait_for",
            "target": {"kind":"id", "value":"status", "index1":1},
            "value": 5000,
            "condition": {"kind":"less", "count":2}
        }))
        .unwrap();
        assert!(matches!(
            wait_for.variables.get(0, &mut ActionMemory::new()),
            Some(Value::String(ref kind)) if kind == "less"
        ));
        assert!(matches!(
            wait_for.variables.get(1, &mut ActionMemory::new()),
            Some(Value::Number(ref count)) if count.as_u64() == Some(2)
        ));
        assert!(matches!(
            wait_for.variables.get(2, &mut ActionMemory::new()),
            Some(Value::Bool(false))
        ));
    }

    #[test]
    fn test_translate_which_position_number() {
        let which = json!(5);
        let result = JsonAction::translate_which_position(&which).unwrap();
        assert_eq!(result, 5);
    }

    #[test]
    fn test_translate_which_position_string() {
        let which = json!("first");
        let result = JsonAction::translate_which_position(&which).unwrap();
        assert_eq!(result, 1);

        let which2 = json!("last");
        let result2 = JsonAction::translate_which_position(&which2).unwrap();
        assert_eq!(result2, -1);
    }

    #[test]
    fn test_translate_which_position_invalid() {
        let which = json!(0);
        let result = JsonAction::translate_which_position(&which);
        assert!(result.is_err());

        let which2 = json!(-5);
        let result2 = JsonAction::translate_which_position(&which2);
        assert!(result2.is_err());
    }

    #[test]
    fn test_get_search_value_array() {
        let config = vec![json!("search"), json!("test-query")];
        let result = JsonAction::get_search_value_array(&config, None).unwrap();

        match result {
            ActionSearch::Value(v) => assert_eq!(v, json!("test-query")),
            _ => panic!("Expected Value variant"),
        }
    }

    #[test]
    fn test_get_search_value_array_missing() {
        let config = vec![json!("search")];
        let result = JsonAction::get_search_value_array(&config, None);
        assert!(result.is_err());
    }

    #[test]
    fn test_translate_search_kind() {
        let kind = json!("id");
        let result = JsonAction::translate_search_kind(&kind).unwrap();
        assert_eq!(result, SearchKind::ID);

        let kind2 = json!("css");
        let result2 = JsonAction::translate_search_kind(&kind2).unwrap();
        assert_eq!(result2, SearchKind::CSS);

        let kind3 = json!("xpath");
        let result3 = JsonAction::translate_search_kind(&kind3).unwrap();
        assert_eq!(result3, SearchKind::XPath);
    }

    #[test]
    fn test_translate_search_kind_invalid() {
        let kind = json!("invalid");
        let result = JsonAction::translate_search_kind(&kind);
        assert!(result.is_err());
    }

    #[test]
    fn test_translate_result_format() {
        let format = json!("element");
        let result = JsonAction::translate_result_format(&format).unwrap();
        assert_eq!(result, SearchResultFormat::Element);

        let format2 = json!("text");
        let result2 = JsonAction::translate_result_format(&format2).unwrap();
        assert_eq!(result2, SearchResultFormat::Text);
    }

    #[test]
    fn test_json_to_action_with_variables() {
        let json = json!({
            "instruction": "step",
            "variables": ["group1", "step1"]
        });

        let action = JsonAction::json_to_action(&json).unwrap();
        assert_eq!(action.instruction, ActionInstruction::Step);
    }
}
