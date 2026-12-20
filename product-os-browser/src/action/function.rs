use crate::action::array_function::ArrayFunction;
use crate::action::json_action::JsonAction;
use crate::client::ResultFormat;
use crate::response::SearchResultFormat;
use crate::{ActionMemory, ResponseContent};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use std::path::PathBuf;

fn sanitize_restore_save_path(key: &str) -> Option<PathBuf> {
    // Save/erase and restore must use the same validated key and storage root.
    super::action_storage_path(key).ok()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FunctionKind {
    Search,
    Recall,
    Restore,
    RegexMatch,
    RandomName,
    RandomFirstName,
    RandomLastName,
    RandomUsername,
    RandomEmail,
    RandomPassword,
    RandomNumber,
    RandomSelection,
    Join,
    List,
}

impl fmt::Display for FunctionKind {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let value = format!("{:?}", self).to_lowercase();
        write!(f, "{}", value)
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Function {
    kind: FunctionKind,
    variable_1: Option<Value>,
    variable_2: Option<Value>,
    variable_3: Option<Value>,
    variable_4: Option<Value>,
    variable_5: Option<Value>,
}

impl Function {
    pub fn new(
        kind: FunctionKind,
        variable_1: Option<Value>,
        variable_2: Option<Value>,
        variable_3: Option<Value>,
        variable_4: Option<Value>,
        variable_5: Option<Value>,
    ) -> Self {
        Function {
            kind,
            variable_1,
            variable_2,
            variable_3,
            variable_4,
            variable_5,
        }
    }

    pub fn join_variables(&self) -> Vec<Value> {
        let mut variables = vec![];

        match &self.variable_1 {
            None => {}
            Some(v) => variables.push(v.to_owned()),
        }

        match &self.variable_2 {
            None => {}
            Some(v) => variables.push(v.to_owned()),
        }

        match &self.variable_3 {
            None => {}
            Some(v) => variables.push(v.to_owned()),
        }

        match &self.variable_4 {
            None => {}
            Some(v) => variables.push(v.to_owned()),
        }

        match &self.variable_5 {
            None => {}
            Some(v) => variables.push(v.to_owned()),
        }

        variables
    }

    pub async fn perform_function_in_page_context(
        original_string: Option<String>,
        definition: &Function,
        memory: &mut ActionMemory,
        page: Option<&mut ResponseContent>,
    ) -> Result<Value, Value> {
        let function = &definition.kind;
        match function.to_string().as_str() {
            "search" => {
                let search_kind = match &definition.variable_1 {
                    None => {
                        return match original_string {
                            None => Err(Value::String(String::new())),
                            Some(s) => Err(Value::String(s)),
                        };
                    }
                    Some(value) => match JsonAction::translate_search_kind(value) {
                        Ok(v) => v,
                        Err(_) => {
                            return match original_string {
                                None => Err(Value::String(String::new())),
                                Some(s) => Err(Value::String(s)),
                            }
                        }
                    },
                };

                let search = match &definition.variable_2 {
                    None => {
                        return match original_string {
                            None => Err(Value::String(String::new())),
                            Some(s) => Err(Value::String(s)),
                        };
                    }
                    Some(value) => match JsonAction::translate_search_string(value) {
                        Ok(v) => v,
                        Err(_) => {
                            return match original_string {
                                None => Err(Value::String(String::new())),
                                Some(s) => Err(Value::String(s)),
                            }
                        }
                    },
                };

                let which = match &definition.variable_3 {
                    None => 0,
                    Some(value) => match JsonAction::translate_which_position(value) {
                        Ok(v) => v,
                        Err(_) => {
                            return match original_string {
                                None => Err(Value::String(String::new())),
                                Some(s) => Err(Value::String(s)),
                            }
                        }
                    },
                };

                let result_format = match &definition.variable_4 {
                    None => SearchResultFormat::Element,
                    Some(value) => match JsonAction::translate_result_format(value) {
                        Ok(v) => v,
                        Err(_) => {
                            return match original_string {
                                None => Err(Value::String(String::new())),
                                Some(s) => Err(Value::String(s)),
                            }
                        }
                    },
                };

                match page {
                    Some(page) => {
                        match page.search(search, search_kind, which, result_format).await {
                            Ok(result) => match result {
                                ResultFormat::Element(element) => match element.text() {
                                    Some(text) => Ok(Value::String(text)),
                                    None => match original_string {
                                        None => Err(Value::String(String::new())),
                                        Some(s) => Err(Value::String(s)),
                                    },
                                },
                                _ => match original_string {
                                    None => Err(Value::String(String::new())),
                                    Some(s) => Err(Value::String(s)),
                                },
                            },
                            Err(_) => match original_string {
                                None => Err(Value::String(String::new())),
                                Some(s) => Err(Value::String(s)),
                            },
                        }
                    }
                    None => match original_string {
                        None => Err(Value::String(String::new())),
                        Some(s) => Err(Value::String(s)),
                    },
                }
            }
            _ => Function::perform_function(original_string, definition, memory),
        }
    }

    pub fn perform_function(
        original_string: Option<String>,
        definition: &Function,
        memory: &mut ActionMemory,
    ) -> Result<Value, Value> {
        match definition.kind {
            FunctionKind::Search => match original_string {
                None => Err(Value::String(String::new())),
                Some(s) => Err(Value::String(s)),
            },
            FunctionKind::Recall => match &definition.variable_1 {
                None => match original_string {
                    None => Err(Value::String(String::new())),
                    Some(s) => Err(Value::String(s)),
                },
                Some(value) => match value {
                    Value::String(key) => match memory.get(key.as_str()) {
                        None => match original_string {
                            None => Err(Value::String(String::new())),
                            Some(s) => Err(Value::String(s)),
                        },
                        Some(v) => Ok(v.clone()),
                    },
                    _ => match original_string {
                        None => Err(Value::String(String::new())),
                        Some(s) => Err(Value::String(s)),
                    },
                },
            },
            FunctionKind::Restore => match &definition.variable_1 {
                None => match original_string {
                    None => Err(Value::String(String::new())),
                    Some(s) => Err(Value::String(s)),
                },
                Some(value) => match value {
                    Value::String(key) => {
                        let path = match sanitize_restore_save_path(key.as_str()) {
                            Some(path) => path,
                            None => {
                                return match original_string {
                                    None => Err(Value::String(String::new())),
                                    Some(s) => Err(Value::String(s)),
                                };
                            }
                        };
                        match std::fs::read_to_string(path) {
                            Ok(data) => match serde_json::from_str(data.as_str()) {
                                Ok(v) => Ok(v),
                                Err(_e) => match original_string {
                                    None => Err(Value::String(String::new())),
                                    Some(s) => Err(Value::String(s)),
                                },
                            },
                            Err(_e) => match original_string {
                                None => Err(Value::String(String::new())),
                                Some(s) => Err(Value::String(s)),
                            },
                        }
                    }
                    _ => match original_string {
                        None => Err(Value::String(String::new())),
                        Some(s) => Err(Value::String(s)),
                    },
                },
            },
            FunctionKind::RegexMatch => match &definition.variable_1 {
                None => match original_string {
                    None => Err(Value::String(String::new())),
                    Some(s) => Err(Value::String(s)),
                },
                Some(value) => match value {
                    Value::String(regex) => match Regex::new(regex.as_str()) {
                        Ok(regex_compiled) => match &definition.variable_2 {
                            None => match original_string {
                                None => Err(Value::String(String::new())),
                                Some(s) => Err(Value::String(s)),
                            },
                            Some(value) => {
                                let match_string = match value {
                                    Value::String(s) => s.to_string(),
                                    Value::Array(a) => {
                                        match ArrayFunction::perform_function_array(None, a, memory)
                                        {
                                            Ok(v) => match v {
                                                Value::String(s) => s,
                                                _ => {
                                                    return match original_string {
                                                        None => Err(Value::String(String::new())),
                                                        Some(s) => Err(Value::String(s)),
                                                    };
                                                }
                                            },
                                            Err(_) => {
                                                return match original_string {
                                                    None => Err(Value::String(String::new())),
                                                    Some(s) => Err(Value::String(s)),
                                                };
                                            }
                                        }
                                    }
                                    _ => {
                                        return match original_string {
                                            None => Err(Value::String(String::new())),
                                            Some(s) => Err(Value::String(s)),
                                        };
                                    }
                                };

                                let captures = regex_compiled.captures(match_string.as_str());
                                match captures {
                                    None => match original_string {
                                        None => Err(Value::String(String::new())),
                                        Some(s) => Err(Value::String(s)),
                                    },
                                    Some(c) => match &definition.variable_3 {
                                        None => match c.get(0) {
                                            None => match original_string {
                                                None => Err(Value::String(String::new())),
                                                Some(s) => Err(Value::String(s)),
                                            },
                                            Some(v) => Ok(Value::String(v.as_str().to_string())),
                                        },
                                        Some(pos) => match pos {
                                            Value::Number(p) => {
                                                let position = match p.as_f64() {
                                                    None => 0,
                                                    Some(p) => {
                                                        if p <= 0.0 {
                                                            0usize
                                                        } else {
                                                            (p - 1.0) as usize
                                                        }
                                                    }
                                                };

                                                match c.get(position) {
                                                    None => match original_string {
                                                        None => Err(Value::String(String::new())),
                                                        Some(s) => Err(Value::String(s)),
                                                    },
                                                    Some(v) => {
                                                        Ok(Value::String(v.as_str().to_string()))
                                                    }
                                                }
                                            }
                                            _ => match original_string {
                                                None => Err(Value::String(String::new())),
                                                Some(s) => Err(Value::String(s)),
                                            },
                                        },
                                    },
                                }
                            }
                        },
                        Err(_e) => match original_string {
                            None => Err(Value::String(String::new())),
                            Some(s) => Err(Value::String(s)),
                        },
                    },
                    _ => match original_string {
                        None => Err(Value::String(String::new())),
                        Some(s) => Err(Value::String(s)),
                    },
                },
            },
            FunctionKind::RandomName => Ok(Value::String(
                product_os_random::RandomGenerator::get_random_name_one_time(
                    &mut None::<product_os_random::RNG>,
                ),
            )),
            FunctionKind::RandomFirstName => Ok(Value::String(
                product_os_random::RandomGenerator::get_random_first_name_one_time(
                    &mut None::<product_os_random::RNG>,
                ),
            )),
            FunctionKind::RandomLastName => Ok(Value::String(
                product_os_random::RandomGenerator::get_random_last_name_one_time(
                    &mut None::<product_os_random::RNG>,
                ),
            )),
            FunctionKind::RandomUsername => Ok(Value::String(
                product_os_random::RandomGenerator::get_random_username_one_time(
                    None,
                    None,
                    None,
                    &mut None::<product_os_random::RNG>,
                ),
            )),
            FunctionKind::RandomEmail => {
                let domain = match &definition.variable_1 {
                    None => {
                        return match original_string {
                            None => Err(Value::String(String::new())),
                            Some(s) => Err(Value::String(s)),
                        };
                    }
                    Some(value) => match value {
                        Value::String(s) => s.to_owned(),
                        Value::Array(a) => {
                            match ArrayFunction::perform_function_array(None, a, memory) {
                                Ok(v) => match v {
                                    Value::String(s) => s,
                                    _ => {
                                        return match original_string {
                                            None => Err(Value::String(String::new())),
                                            Some(s) => Err(Value::String(s)),
                                        };
                                    }
                                },
                                Err(_) => {
                                    return match original_string {
                                        None => Err(Value::String(String::new())),
                                        Some(s) => Err(Value::String(s)),
                                    };
                                }
                            }
                        }
                        _ => {
                            return match original_string {
                                None => Err(Value::String(String::new())),
                                Some(s) => Err(Value::String(s)),
                            };
                        }
                    },
                };

                Ok(Value::String(
                    product_os_random::RandomGenerator::get_random_email_one_time(
                        None,
                        None,
                        None,
                        vec![domain],
                        &mut None::<product_os_random::RNG>,
                    ),
                ))
            }
            FunctionKind::RandomPassword => Ok(Value::String(
                product_os_random::RandomGenerator::get_random_password_one_time(
                    product_os_random::RandomGenerator::get_random_usize_one_time(
                        8,
                        16,
                        &mut None::<product_os_random::RNG>,
                    ),
                    &mut None::<product_os_random::RNG>,
                ),
            )),
            FunctionKind::RandomNumber => {
                let min = match &definition.variable_1 {
                    None => 0,
                    Some(v) => match v {
                        Value::Number(v) => v
                            .as_u64()
                            .and_then(|value| usize::try_from(value).ok())
                            .unwrap_or_else(|| 0),
                        Value::String(v) => match memory.get(v.as_str()) {
                            None => 0,
                            Some(memory_value) => match memory_value {
                                Value::Number(v) => v
                                    .as_u64()
                                    .and_then(|value| usize::try_from(value).ok())
                                    .unwrap_or_else(|| 0),
                                _ => {
                                    return match original_string {
                                        None => Err(Value::String(String::new())),
                                        Some(s) => Err(Value::String(s)),
                                    };
                                }
                            },
                        },
                        _ => 0,
                    },
                };

                let max = match &definition.variable_2 {
                    None => 0,
                    Some(v) => match v {
                        Value::Number(v) => v
                            .as_u64()
                            .and_then(|value| usize::try_from(value).ok())
                            .unwrap_or_else(|| 0),
                        Value::String(v) => match memory.get(v.as_str()) {
                            None => 0,
                            Some(memory_value) => match memory_value {
                                Value::Number(v) => v
                                    .as_u64()
                                    .and_then(|value| usize::try_from(value).ok())
                                    .unwrap_or_else(|| 0),
                                _ => {
                                    return match original_string {
                                        None => Err(Value::String(String::new())),
                                        Some(s) => Err(Value::String(s)),
                                    };
                                }
                            },
                        },
                        _ => 0,
                    },
                };

                let (min_val, max_val) = if min > max { (max, min) } else { (min, max) };

                Ok(Value::Number(serde_json::Number::from(
                    product_os_random::RandomGenerator::get_random_usize_one_time(
                        min_val,
                        max_val,
                        &mut None::<product_os_random::RNG>,
                    ),
                )))
            }
            FunctionKind::RandomSelection => {
                let list = match &definition.variable_1 {
                    None => {
                        return match original_string {
                            None => Err(Value::String(String::new())),
                            Some(s) => Err(Value::String(s)),
                        };
                    }
                    Some(v) => {
                        let mut list = vec![];

                        match v {
                            Value::String(v) => match memory.get(v.as_str()) {
                                None => {
                                    return match original_string {
                                        None => Err(Value::String(String::new())),
                                        Some(s) => Err(Value::String(s)),
                                    };
                                }
                                Some(memory_value) => match memory_value {
                                    Value::Array(v) => {
                                        for element in v {
                                            match element {
                                                Value::String(s) => list.push(s.to_string()),
                                                _ => {
                                                    return match original_string {
                                                        None => Err(Value::String(String::new())),
                                                        Some(s) => Err(Value::String(s)),
                                                    };
                                                }
                                            }
                                        }
                                    }
                                    _ => {
                                        return match original_string {
                                            None => Err(Value::String(String::new())),
                                            Some(s) => Err(Value::String(s)),
                                        };
                                    }
                                },
                            },
                            Value::Array(v) => {
                                for element in v {
                                    match element {
                                        Value::String(s) => list.push(s.to_string()),
                                        _ => {
                                            return match original_string {
                                                None => Err(Value::String(String::new())),
                                                Some(s) => Err(Value::String(s)),
                                            };
                                        }
                                    }
                                }
                            }
                            _ => {
                                return match original_string {
                                    None => Err(Value::String(String::new())),
                                    Some(s) => Err(Value::String(s)),
                                };
                            }
                        }

                        list
                    }
                };

                let max_index = list.len().saturating_sub(1);
                let random_get = product_os_random::RandomGenerator::get_random_usize_one_time(
                    0,
                    max_index,
                    &mut None::<product_os_random::RNG>,
                );
                match list.get(random_get) {
                    None => match original_string {
                        None => Err(Value::String(String::new())),
                        Some(s) => Err(Value::String(s)),
                    },
                    Some(value) => Ok(Value::String(value.to_string())),
                }
            }
            FunctionKind::Join => {
                let mut joined_value = String::new();

                for value in definition.join_variables().into_iter() {
                    match value {
                        Value::String(v) => match memory.get(v.as_str()) {
                            None => {
                                joined_value.push_str(v.as_str());
                            }
                            Some(memory_value) => match memory_value {
                                Value::String(v) => {
                                    joined_value.push_str(v.as_str());
                                }
                                Value::Number(v) => match v.as_i64() {
                                    Some(i) => {
                                        joined_value.push_str(i.to_string().as_str());
                                    }
                                    None => match v.as_u64() {
                                        Some(u) => {
                                            joined_value.push_str(u.to_string().as_str());
                                        }
                                        None => match v.as_f64() {
                                            Some(f) => {
                                                joined_value.push_str(f.to_string().as_str());
                                            }
                                            None => {
                                                return match original_string {
                                                    None => Err(Value::String(String::new())),
                                                    Some(s) => Err(Value::String(s)),
                                                };
                                            }
                                        },
                                    },
                                },
                                _ => {
                                    return match original_string {
                                        None => Err(Value::String(String::new())),
                                        Some(s) => Err(Value::String(s)),
                                    };
                                }
                            },
                        },
                        Value::Array(a) => {
                            match ArrayFunction::perform_function_array(
                                original_string.to_owned(),
                                &a,
                                memory,
                            ) {
                                Ok(v) => match v {
                                    Value::String(v) => {
                                        joined_value.push_str(v.as_str());
                                    }
                                    Value::Number(v) => match v.as_i64() {
                                        Some(i) => {
                                            joined_value.push_str(i.to_string().as_str());
                                        }
                                        None => match v.as_u64() {
                                            Some(u) => {
                                                joined_value.push_str(u.to_string().as_str());
                                            }
                                            None => match v.as_f64() {
                                                Some(f) => {
                                                    joined_value.push_str(f.to_string().as_str());
                                                }
                                                None => {
                                                    return match original_string {
                                                        None => Err(Value::String(String::new())),
                                                        Some(s) => Err(Value::String(s)),
                                                    };
                                                }
                                            },
                                        },
                                    },
                                    _ => {
                                        return match original_string {
                                            None => Err(Value::String(String::new())),
                                            Some(s) => Err(Value::String(s)),
                                        };
                                    }
                                },
                                Err(_v) => {
                                    return {
                                        match original_string {
                                            None => Err(Value::String(String::new())),
                                            Some(s) => Err(Value::String(s)),
                                        }
                                    }
                                }
                            }
                        }
                        _ => {
                            return match original_string {
                                None => Err(Value::String(String::new())),
                                Some(s) => Err(Value::String(s)),
                            };
                        }
                    }
                }

                Ok(Value::String(joined_value))
            }
            FunctionKind::List => match &definition.variable_1 {
                None => match original_string {
                    None => Err(Value::String(String::new())),
                    Some(s) => Err(Value::String(s)),
                },
                Some(value) => match value {
                    Value::Array(a) => Ok(Value::Array(a.to_owned())),
                    _ => match original_string {
                        None => Err(Value::String(String::new())),
                        Some(s) => Err(Value::String(s)),
                    },
                },
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_function_join_includes_first_operand() {
        let func = Function::new(
            FunctionKind::Join,
            Some(json!("hello")),
            Some(json!(" ")),
            Some(json!("world")),
            None,
            None,
        );

        let result = Function::perform_function(None, &func, &mut ActionMemory::new());
        assert_eq!(result, Ok(json!("hello world")));
    }

    #[test]
    fn sanitize_restore_save_path_uses_the_shared_save_namespace() {
        assert!(sanitize_restore_save_path("safe-key").is_some());
        assert!(sanitize_restore_save_path("../etc/passwd").is_none());
        assert!(sanitize_restore_save_path("foo.bar").is_none());
        assert!(sanitize_restore_save_path("").is_none());
    }

    #[test]
    fn restore_reads_from_the_same_namespace_used_by_save() {
        let key = format!(
            "restore-roundtrip-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = super::super::action_storage_path(&key).unwrap();
        std::fs::write(&path, r#"{"value":42}"#).unwrap();
        let function = Function::new(
            FunctionKind::Restore,
            Some(json!(key)),
            None,
            None,
            None,
            None,
        );
        let result = Function::perform_function(None, &function, &mut ActionMemory::new());
        let _ = std::fs::remove_file(path);
        assert_eq!(result.unwrap(), json!({"value":42}));
    }

    #[test]
    fn test_function_kind_display() {
        assert_eq!(FunctionKind::Search.to_string(), "search");
        assert_eq!(FunctionKind::Recall.to_string(), "recall");
        assert_eq!(FunctionKind::Restore.to_string(), "restore");
        assert_eq!(FunctionKind::RegexMatch.to_string(), "regexmatch");
        assert_eq!(FunctionKind::RandomName.to_string(), "randomname");
    }

    #[test]
    fn test_function_new() {
        let func = Function::new(
            FunctionKind::Recall,
            Some(json!("var1")),
            Some(json!("var2")),
            None,
            None,
            None,
        );

        let vars = func.join_variables();
        assert_eq!(vars.len(), 2);
        assert_eq!(vars[0], json!("var1"));
        assert_eq!(vars[1], json!("var2"));
    }

    #[test]
    fn test_function_join_variables() {
        let func = Function::new(
            FunctionKind::Join,
            Some(json!("first")),
            Some(json!("second")),
            Some(json!("third")),
            None,
            None,
        );

        let vars = func.join_variables();
        assert_eq!(vars.len(), 3);
        assert_eq!(vars[0], json!("first"));
        assert_eq!(vars[1], json!("second"));
        assert_eq!(vars[2], json!("third"));
    }

    #[test]
    fn test_function_join_variables_empty() {
        let func = Function::new(FunctionKind::Recall, None, None, None, None, None);

        let vars = func.join_variables();
        assert_eq!(vars.len(), 0);
    }

    #[test]
    fn test_function_recall() {
        let mut memory = ActionMemory::new();
        memory.set("test_key".to_string(), json!("stored_value"));

        let func = Function::new(
            FunctionKind::Recall,
            Some(json!("test_key")),
            None,
            None,
            None,
            None,
        );

        let result = Function::perform_function(None, &func, &mut memory);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), json!("stored_value"));
    }

    #[test]
    fn test_function_recall_missing_key() {
        let mut memory = ActionMemory::new();

        let func = Function::new(
            FunctionKind::Recall,
            Some(json!("nonexistent")),
            None,
            None,
            None,
            None,
        );

        let result = Function::perform_function(None, &func, &mut memory);
        // Should return error with empty string
        assert!(result.is_err());
    }

    #[test]
    fn test_function_list() {
        let mut memory = ActionMemory::new();

        let func = Function::new(
            FunctionKind::List,
            Some(json!([1, 2, 3])),
            None,
            None,
            None,
            None,
        );

        let result = Function::perform_function(None, &func, &mut memory);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), json!([1, 2, 3]));
    }

    #[test]
    fn test_function_list_invalid() {
        let mut memory = ActionMemory::new();

        let func = Function::new(
            FunctionKind::List,
            Some(json!("not_an_array")),
            None,
            None,
            None,
            None,
        );

        let result = Function::perform_function(None, &func, &mut memory);
        assert!(result.is_err());
    }

    #[test]
    fn test_function_list_missing() {
        let mut memory = ActionMemory::new();

        let func = Function::new(FunctionKind::List, None, None, None, None, None);

        let result = Function::perform_function(None, &func, &mut memory);
        assert!(result.is_err());
    }

    #[test]
    fn test_function_kind_serialization() {
        let kinds = vec![
            FunctionKind::Search,
            FunctionKind::Recall,
            FunctionKind::Restore,
            FunctionKind::RegexMatch,
            FunctionKind::RandomName,
            FunctionKind::RandomFirstName,
            FunctionKind::RandomLastName,
            FunctionKind::RandomUsername,
            FunctionKind::RandomEmail,
            FunctionKind::RandomPassword,
            FunctionKind::RandomNumber,
            FunctionKind::RandomSelection,
            FunctionKind::Join,
            FunctionKind::List,
        ];

        for kind in kinds {
            let json = serde_json::to_string(&kind).unwrap();
            let deserialized: FunctionKind = serde_json::from_str(&json).unwrap();
            assert_eq!(format!("{:?}", kind), format!("{:?}", deserialized));
        }
    }
}
