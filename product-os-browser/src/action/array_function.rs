use crate::action::function::{Function, FunctionKind};
use crate::{ActionMemory, ResponseContent};
use serde_json::Value;

pub struct ArrayFunction {}

impl ArrayFunction {
    pub async fn perform_function_in_page_context_array(
        original_string: Option<String>,
        definition: &Vec<Value>,
        memory: &mut ActionMemory,
        page: Option<&mut ResponseContent>,
    ) -> Result<Value, Value> {
        match ArrayFunction::convert_function_array_to_definition(
            original_string.to_owned(),
            definition,
        ) {
            Ok(definition) => {
                Function::perform_function_in_page_context(
                    original_string,
                    &definition,
                    memory,
                    page,
                )
                .await
            }
            Err(e) => Err(e),
        }
    }

    pub fn convert_function_array_to_definition(
        original_string: Option<String>,
        definition: &Vec<Value>,
    ) -> Result<Function, Value> {
        let kind = match definition.first() {
            None => {
                return match original_string {
                    None => Err(Value::Array(definition.clone())),
                    Some(s) => Err(Value::String(s)),
                };
            }
            Some(v) => match v {
                Value::String(v) => Value::String(v.to_owned()),
                _ => {
                    return match original_string {
                        None => Err(Value::Array(definition.clone())),
                        Some(s) => Err(Value::String(s)),
                    };
                }
            },
        };

        let kind: FunctionKind = match serde_json::from_value(kind.to_owned()) {
            Ok(kind) => kind,
            Err(_) => {
                return match original_string {
                    None => Err(Value::Array(definition.clone())),
                    Some(s) => Err(Value::String(s)),
                }
            }
        };

        let definition = Function::new(
            kind,
            definition.get(1).map(|v| v.to_owned()),
            definition.get(2).map(|v| v.to_owned()),
            definition.get(3).map(|v| v.to_owned()),
            definition.get(4).map(|v| v.to_owned()),
            definition.get(5).map(|v| v.to_owned()),
        );

        Ok(definition)
    }

    pub fn perform_function_array(
        original_string: Option<String>,
        definition: &Vec<Value>,
        memory: &mut ActionMemory,
    ) -> Result<Value, Value> {
        match ArrayFunction::convert_function_array_to_definition(
            original_string.to_owned(),
            definition,
        ) {
            Ok(definition) => Function::perform_function(original_string, &definition, memory),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_convert_function_array_to_definition_recall() {
        let array = vec![json!("recall"), json!("key_name")];
        let result = ArrayFunction::convert_function_array_to_definition(None, &array);
        assert!(result.is_ok());
    }

    #[test]
    fn test_convert_function_array_to_definition_list() {
        let array = vec![json!("list"), json!([1, 2, 3])];
        let result = ArrayFunction::convert_function_array_to_definition(None, &array);
        assert!(result.is_ok());
    }

    #[test]
    fn test_convert_function_array_to_definition_empty() {
        let array: Vec<Value> = vec![];
        let result = ArrayFunction::convert_function_array_to_definition(None, &array);
        assert!(result.is_err());
    }

    #[test]
    fn test_convert_function_array_to_definition_invalid_kind() {
        let array = vec![json!(123)]; // Number instead of string
        let result = ArrayFunction::convert_function_array_to_definition(None, &array);
        assert!(result.is_err());
    }

    #[test]
    fn test_convert_function_array_to_definition_unknown_function() {
        let array = vec![json!("unknown_function")];
        let result = ArrayFunction::convert_function_array_to_definition(None, &array);
        assert!(result.is_err());
    }

    #[test]
    fn test_perform_function_array_recall() {
        let mut memory = ActionMemory::new();
        memory.set("test_key".to_string(), json!("test_value"));

        let array = vec![json!("recall"), json!("test_key")];
        let result = ArrayFunction::perform_function_array(None, &array, &mut memory);

        assert!(result.is_ok());
        assert_eq!(result.unwrap(), json!("test_value"));
    }

    #[test]
    fn test_perform_function_array_list() {
        let mut memory = ActionMemory::new();

        let array = vec![json!("list"), json!([10, 20, 30])];
        let result = ArrayFunction::perform_function_array(None, &array, &mut memory);

        assert!(result.is_ok());
        assert_eq!(result.unwrap(), json!([10, 20, 30]));
    }

    #[test]
    fn test_perform_function_array_with_original_string() {
        let mut memory = ActionMemory::new();

        let array = vec![json!("invalid")];
        let result = ArrayFunction::perform_function_array(
            Some("original".to_string()),
            &array,
            &mut memory,
        );

        assert!(result.is_err());
        // Should return the original string on error
        match result {
            Err(Value::String(s)) => assert_eq!(s, "original"),
            _ => panic!("Expected string error"),
        }
    }

    #[test]
    fn test_convert_function_array_with_multiple_variables() {
        let array = vec![
            json!("join"),
            json!("first"),
            json!("second"),
            json!("third"),
        ];
        let result = ArrayFunction::convert_function_array_to_definition(None, &array);
        assert!(result.is_ok());

        let func = result.unwrap();
        let vars = func.join_variables();
        assert_eq!(vars.len(), 3);
        assert_eq!(vars[0], json!("first"));
        assert_eq!(vars[1], json!("second"));
        assert_eq!(vars[2], json!("third"));
    }
}
