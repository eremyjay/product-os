//! Serialize [`ChatMessage`](crate::llm::model::ChatMessage) into JSON objects for HTTP chat request bodies.
//!
//! Used by vLLM, SGLang, MAX, and Ollama `/api/chat` when sending conversation history.

use serde_json::{Map, Value};

use super::model::{ChatMessage, ToolCall};

/// Build the `messages` array for HTTP chat completion requests.
pub fn chat_messages_to_http_json_values(messages: &[ChatMessage]) -> Vec<Value> {
    chat_messages_to_json_values(messages, false)
}

/// Build Ollama `/api/chat` messages, where tool-call arguments are JSON objects.
pub fn chat_messages_to_ollama_json_values(messages: &[ChatMessage]) -> Vec<Value> {
    chat_messages_to_json_values(messages, true)
}

fn chat_messages_to_json_values(messages: &[ChatMessage], ollama_arguments: bool) -> Vec<Value> {
    messages
        .iter()
        .map(|message| chat_message_to_http_json_value(message, ollama_arguments))
        .collect()
}

fn tool_call_to_http_json_object(tc: &ToolCall, ollama_arguments: bool) -> Value {
    let arguments = if ollama_arguments {
        serde_json::from_str::<Value>(&tc.arguments)
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| Value::Object(Map::new()))
    } else {
        Value::String(tc.arguments.clone())
    };
    serde_json::json!({
        "id": tc.id,
        "type": "function",
        "function": {
            "name": tc.name,
            "arguments": arguments,
        }
    })
}

fn chat_message_to_http_json_value(m: &ChatMessage, ollama_arguments: bool) -> Value {
    let mut obj = Map::new();
    obj.insert("role".to_string(), Value::String(m.role.clone()));

    let assistant_has_calls = m.role == "assistant"
        && m.tool_calls
            .as_ref()
            .map(|t| !t.is_empty())
            .unwrap_or(false);
    if assistant_has_calls && m.content.is_empty() {
        obj.insert("content".to_string(), Value::Null);
    } else {
        obj.insert("content".to_string(), Value::String(m.content.clone()));
    }

    if let Some(ref name) = m.name {
        obj.insert("name".to_string(), Value::String(name.clone()));
    }
    if let Some(ref tool_name) = m.tool_name {
        obj.insert("tool_name".to_string(), Value::String(tool_name.clone()));
    }
    if let Some(ref imgs) = m.images {
        obj.insert(
            "images".to_string(),
            Value::Array(imgs.iter().map(|s| Value::String(s.clone())).collect()),
        );
    }
    if let Some(ref id) = m.tool_call_id {
        obj.insert("tool_call_id".to_string(), Value::String(id.clone()));
    }
    if let Some(ref tcs) = m.tool_calls {
        let arr: Vec<Value> = tcs
            .iter()
            .map(|tool_call| tool_call_to_http_json_object(tool_call, ollama_arguments))
            .collect();
        obj.insert("tool_calls".to_string(), Value::Array(arr));
    }

    Value::Object(obj)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::model::ChatMessage;

    #[test]
    fn tool_message_includes_tool_call_id() {
        let m = ChatMessage::tool_with_call_id(r#"{"ok":true}"#, "call_abc", "my_fn");
        let v = chat_message_to_http_json_value(&m, false);
        assert_eq!(v["role"], "tool");
        assert_eq!(v["tool_call_id"], "call_abc");
        assert_eq!(v["content"], r#"{"ok":true}"#);
    }

    #[test]
    fn assistant_with_tool_calls_null_content_when_empty() {
        let tc = ToolCall {
            id: "c1".into(),
            name: "f".into(),
            arguments: "{}".into(),
        };
        let m = ChatMessage::assistant_with_tool_calls("", vec![tc]);
        let v = chat_message_to_http_json_value(&m, false);
        assert!(v["content"].is_null());
        assert!(v["tool_calls"].is_array());
    }
}
