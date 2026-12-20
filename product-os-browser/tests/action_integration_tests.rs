//! Integration tests for the action system
//!
//! These tests verify action execution, memory management, and complete workflows.

use product_os_browser::{Action, ActionInstruction, ActionMemory};
use serde_json::json;

#[tokio::test]
async fn test_action_memory_persistence() {
    let mut memory = ActionMemory::new();

    // Store values
    memory.insert("user_name".to_string(), json!("testuser"));
    memory.insert("user_id".to_string(), json!(12345));
    memory.insert("is_logged_in".to_string(), json!(true));

    // Verify persistence
    assert_eq!(memory.get("user_name"), Some(&json!("testuser")));
    assert_eq!(memory.get("user_id"), Some(&json!(12345)));
    assert_eq!(memory.get("is_logged_in"), Some(&json!(true)));

    // Update a value
    memory.insert("user_name".to_string(), json!("updated_user"));
    assert_eq!(memory.get("user_name"), Some(&json!("updated_user")));
}

#[test]
fn test_action_memory_clear() {
    let mut memory = ActionMemory::new();

    memory.insert("key1".to_string(), json!("value1"));
    memory.insert("key2".to_string(), json!("value2"));
    memory.insert("key3".to_string(), json!("value3"));

    assert_eq!(memory.get("key1"), Some(&json!("value1")));

    memory.clear();

    assert_eq!(memory.get("key1"), None);
    assert_eq!(memory.get("key2"), None);
    assert_eq!(memory.get("key3"), None);
}

#[test]
fn test_action_instruction_all_variants() {
    // Test that all action instructions can be created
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

    // Verify all can be serialized and deserialized
    for instruction in instructions {
        let json = serde_json::to_string(&instruction).unwrap();
        let deserialized: ActionInstruction = serde_json::from_str(&json).unwrap();
        assert_eq!(instruction, deserialized);
    }
}

#[test]
fn test_action_translate_values() {
    let mut memory = ActionMemory::new();

    // Test string translation
    let str_val = Some(json!("hello world"));
    assert_eq!(
        Action::translate_value_as_string(&str_val, &mut memory).unwrap(),
        "hello world"
    );

    // Test number to string
    let num_val = Some(json!(42));
    assert_eq!(
        Action::translate_value_as_string(&num_val, &mut memory).unwrap(),
        "42"
    );

    // Test boolean to string
    let bool_val = Some(json!(false));
    assert_eq!(
        Action::translate_value_as_string(&bool_val, &mut memory).unwrap(),
        "false"
    );

    // Test integer translation
    let int_val = Some(json!(100));
    assert_eq!(
        Action::translate_value_as_integer(&int_val, &mut memory).unwrap(),
        100
    );

    // Test string number to integer
    let str_num = Some(json!("999"));
    assert_eq!(
        Action::translate_value_as_integer(&str_num, &mut memory).unwrap(),
        999
    );
}

#[test]
fn test_action_memory_complex_types() {
    let mut memory = ActionMemory::new();

    // Store complex types
    memory.insert("array".to_string(), json!([1, 2, 3, 4, 5]));
    memory.insert("object".to_string(), json!({"name": "test", "age": 30}));
    memory.insert(
        "nested".to_string(),
        json!({
            "user": {
                "name": "John",
                "addresses": [
                    {"city": "NYC"},
                    {"city": "LA"}
                ]
            }
        }),
    );

    // Verify retrieval
    assert_eq!(memory.get("array"), Some(&json!([1, 2, 3, 4, 5])));

    let obj = memory.get("object").unwrap();
    assert_eq!(obj["name"], "test");
    assert_eq!(obj["age"], 30);

    let nested = memory.get("nested").unwrap();
    assert_eq!(nested["user"]["name"], "John");
    assert_eq!(nested["user"]["addresses"][0]["city"], "NYC");
}

#[test]
fn test_action_error_handling() {
    let mut memory = ActionMemory::new();

    // Test None value
    let result = Action::translate_value_as_string(&None, &mut memory);
    assert!(result.is_err());

    // Test invalid type for integer
    let invalid = Some(json!(true));
    let result = Action::translate_value_as_integer(&invalid, &mut memory);
    assert!(result.is_err());

    // Test invalid string for integer
    let invalid_str = Some(json!("not_a_number"));
    let result = Action::translate_value_as_integer(&invalid_str, &mut memory);
    assert!(result.is_err());

    // Test object for string (should error)
    let obj = Some(json!({"key": "value"}));
    let result = Action::translate_value_as_string(&obj, &mut memory);
    assert!(result.is_err());
}

#[test]
fn test_action_memory_overwrite() {
    let mut memory = ActionMemory::new();

    // Initial value
    memory.insert("counter".to_string(), json!(0));
    assert_eq!(memory.get("counter"), Some(&json!(0)));

    // Overwrite multiple times
    for i in 1..=10 {
        memory.insert("counter".to_string(), json!(i));
        assert_eq!(memory.get("counter"), Some(&json!(i)));
    }

    // Final check
    assert_eq!(memory.get("counter"), Some(&json!(10)));
}

#[test]
fn test_action_memory_type_changes() {
    let mut memory = ActionMemory::new();

    // Start with a string
    memory.insert("dynamic".to_string(), json!("string_value"));
    assert_eq!(memory.get("dynamic"), Some(&json!("string_value")));

    // Change to number
    memory.insert("dynamic".to_string(), json!(42));
    assert_eq!(memory.get("dynamic"), Some(&json!(42)));

    // Change to boolean
    memory.insert("dynamic".to_string(), json!(true));
    assert_eq!(memory.get("dynamic"), Some(&json!(true)));

    // Change to array
    memory.insert("dynamic".to_string(), json!([1, 2, 3]));
    assert_eq!(memory.get("dynamic"), Some(&json!([1, 2, 3])));

    // Change to object
    memory.insert("dynamic".to_string(), json!({"key": "value"}));
    assert_eq!(memory.get("dynamic"), Some(&json!({"key": "value"})));
}
