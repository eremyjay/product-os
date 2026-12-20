//! JSON body inspection for OpenAI-style chat/completions requests and responses.

use regex::Regex;
use serde_json::Value;

use crate::config::{GatewayConfig, GatewayOutputViolation};

#[derive(Clone)]
enum Pattern {
    Substring(String),
    Regex(Regex),
}

#[derive(Clone)]
pub struct CompiledPatterns {
    patterns: Vec<Pattern>,
}

impl CompiledPatterns {
    pub fn compile(raw: &[String]) -> Result<Self, String> {
        let mut patterns = Vec::new();
        for p in raw {
            if p.len() >= 2 && p.starts_with('/') && p.ends_with('/') {
                let inner = &p[1..p.len() - 1];
                let re = Regex::new(inner).map_err(|e| format!("invalid regex {p}: {e}"))?;
                patterns.push(Pattern::Regex(re));
            } else {
                patterns.push(Pattern::Substring(p.clone()));
            }
        }
        Ok(Self { patterns })
    }

    pub fn empty() -> Self {
        Self {
            patterns: Vec::new(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    pub fn matches(&self, text: &str) -> bool {
        for p in &self.patterns {
            match p {
                Pattern::Substring(s) => {
                    if text.contains(s.as_str()) {
                        return true;
                    }
                }
                Pattern::Regex(re) => {
                    if re.is_match(text) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Redact all pattern matches; returns true if any replacement happened.
    pub fn redact(&self, text: &mut String) -> bool {
        let mut changed = false;
        for p in &self.patterns {
            match p {
                Pattern::Substring(s) => {
                    while let Some(pos) = text.find(s.as_str()) {
                        text.replace_range(pos..pos + s.len(), "[REDACTED]");
                        changed = true;
                    }
                }
                Pattern::Regex(re) => {
                    let new = re.replace_all(text, "[REDACTED]").to_string();
                    if new != *text {
                        *text = new;
                        changed = true;
                    }
                }
            }
        }
        changed
    }
}

pub fn compiled_from_config(g: &GatewayConfig) -> Result<CompiledPatterns, String> {
    match &g.deny_message_patterns {
        Some(p) if !p.is_empty() => CompiledPatterns::compile(p),
        _ => Ok(CompiledPatterns::empty()),
    }
}

/// Concatenate text from `messages` (chat) for policy checks.
pub fn flatten_chat_messages(body: &Value) -> String {
    let Some(msgs) = body.get("messages").and_then(|m| m.as_array()) else {
        return String::new();
    };
    let mut out = String::new();
    for m in msgs {
        if let Some(role) = m.get("role").and_then(|r| r.as_str()) {
            out.push_str(role);
            out.push_str(": ");
        }
        append_message_content(m.get("content"), &mut out);
        if let Some(tool_calls) = m.get("tool_calls").and_then(|t| t.as_array()) {
            for tc in tool_calls {
                if let Some(args) = tc.get("function").and_then(|f| f.get("arguments")) {
                    out.push(' ');
                    out.push_str(&args.to_string());
                }
            }
        }
        out.push('\n');
    }
    out
}

fn append_message_content(v: Option<&Value>, out: &mut String) {
    match v {
        Some(Value::String(s)) => out.push_str(s),
        Some(Value::Array(parts)) => {
            for p in parts {
                if let Some(t) = p.get("type").and_then(|x| x.as_str()) {
                    out.push_str(t);
                    out.push_str(": ");
                }
                if let Some(text) = p.get("text").and_then(|x| x.as_str()) {
                    out.push_str(text);
                }
            }
        }
        Some(other) => out.push_str(&other.to_string()),
        None => {}
    }
}

/// Flatten `prompt` for completions-style bodies.
pub fn flatten_prompt_field(body: &Value) -> String {
    match body.get("prompt") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Apply gateway input rules; may mutate `body` (max_tokens cap, strip tools).
pub fn apply_input_filters(
    body: &mut Value,
    g: &GatewayConfig,
    pats: &CompiledPatterns,
) -> Result<(), String> {
    if let Some(m) = body.get("model").and_then(|v| v.as_str()) {
        if let Some(ref allow) = g.allowed_models
            && !allow.is_empty()
            && !allow.iter().any(|a| a == m)
        {
            return Err(format!("model '{m}' is not in allowed_models"));
        }
        if let Some(ref deny) = g.denied_models
            && deny.iter().any(|d| d == m)
        {
            return Err(format!("model '{m}' is denied"));
        }
    }

    if let Some(cap) = g.max_tokens_cap
        && let Some(mt) = body.get("max_tokens").and_then(|v| v.as_u64())
        && mt > cap
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert("max_tokens".into(), Value::from(cap));
    }

    if g.strip_tools == Some(true)
        && let Some(obj) = body.as_object_mut()
    {
        obj.remove("tools");
        obj.remove("tool_choice");
    }

    if let Some(ref names) = g.deny_tool_names
        && !names.is_empty()
        && let Some(tools) = body.get("tools").and_then(|t| t.as_array())
    {
        for t in tools {
            let fn_name = t
                .get("function")
                .and_then(|f| f.get("name"))
                .and_then(|n| n.as_str())
                .or_else(|| t.get("name").and_then(|n| n.as_str()));
            if let Some(n) = fn_name
                && names.iter().any(|x| x == n)
            {
                return Err(format!("tool '{n}' is denied"));
            }
        }
    }

    let flat = if body.get("messages").is_some() {
        flatten_chat_messages(body)
    } else {
        flatten_prompt_field(body)
    };

    if pats.matches(&flat) {
        return Err("request body matched a deny_message_patterns rule".into());
    }

    Ok(())
}

/// Collect assistant-visible strings from a chat completion response JSON.
pub fn collect_output_texts(body: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(choices) = body.get("choices").and_then(|c| c.as_array()) else {
        return out;
    };
    for ch in choices {
        if let Some(msg) = ch.get("message").and_then(|m| m.as_object()) {
            collect_message_content_strings(msg.get("content"), &mut out);
            if let Some(tool_calls) = msg.get("tool_calls").and_then(|t| t.as_array()) {
                for tc in tool_calls {
                    if let Some(args) = tc
                        .get("function")
                        .and_then(|f| f.get("arguments"))
                        .and_then(|a| a.as_str())
                    {
                        out.push(args.to_string());
                    }
                }
            }
        }
        if let Some(txt) = ch.get("text").and_then(|t| t.as_str()) {
            out.push(txt.to_string());
        }
        if let Some(delta) = ch.get("delta").and_then(|d| d.as_object()) {
            collect_message_content_strings(delta.get("content"), &mut out);
        }
    }
    out
}

fn collect_message_content_strings(v: Option<&Value>, out: &mut Vec<String>) {
    match v {
        Some(Value::String(s)) => out.push(s.clone()),
        Some(Value::Array(parts)) => {
            for p in parts {
                if let Some(t) = p.get("text").and_then(|x| x.as_str()) {
                    out.push(t.to_string());
                }
            }
        }
        _ => {}
    }
}

/// Apply output rules to a parsed JSON value (non-streaming).
pub fn apply_output_filters(
    body: &mut Value,
    g: &GatewayConfig,
    pats: &CompiledPatterns,
) -> Result<(), String> {
    if pats.patterns.is_empty() {
        return Ok(());
    }

    let mode = g.output_on_violation.unwrap_or_default();

    match body {
        Value::Object(map) if map.contains_key("choices") => {
            let violation = collect_output_texts(body)
                .into_iter()
                .any(|t| pats.matches(&t));

            if !violation {
                return Ok(());
            }

            match mode {
                GatewayOutputViolation::Block => {
                    Err("response matched a deny_message_patterns rule".into())
                }
                GatewayOutputViolation::Redact => {
                    redact_in_response_json(body, pats);
                    Ok(())
                }
            }
        }
        _ => Ok(()),
    }
}

fn redact_in_response_json(body: &mut Value, pats: &CompiledPatterns) {
    let Some(choices) = body.get_mut("choices").and_then(|c| c.as_array_mut()) else {
        return;
    };
    for ch in choices.iter_mut() {
        if let Some(msg) = ch.get_mut("message").and_then(|m| m.as_object_mut()) {
            redact_message_content(msg.get_mut("content"), pats);
            if let Some(tool_calls) = msg.get_mut("tool_calls").and_then(|t| t.as_array_mut()) {
                for tc in tool_calls.iter_mut() {
                    if let Some(args) = tc.get_mut("function").and_then(|f| f.get_mut("arguments"))
                        && let Some(s) = args.as_str()
                    {
                        let mut t = s.to_string();
                        pats.redact(&mut t);
                        *args = Value::String(t);
                    }
                }
            }
        }
        if let Some(delta) = ch.get_mut("delta").and_then(|d| d.as_object_mut()) {
            redact_message_content(delta.get_mut("content"), pats);
        }
        if let Some(txt) = ch.get_mut("text").and_then(|t| t.as_str()) {
            let mut t = txt.to_string();
            if pats.redact(&mut t) {
                *ch.get_mut("text").unwrap() = Value::String(t);
            }
        }
    }
}

fn redact_message_content(v: Option<&mut Value>, pats: &CompiledPatterns) {
    let Some(v) = v else { return };
    match v {
        Value::String(s) => {
            pats.redact(s);
        }
        Value::Array(parts) => {
            for p in parts.iter_mut() {
                if let Some(t) = p.get_mut("text").and_then(|x| x.as_str()) {
                    let mut buf = t.to_string();
                    if pats.redact(&mut buf) {
                        p["text"] = Value::String(buf);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Best-effort: if `line` is `data: {...}` JSON, inspect delta/content for patterns.
pub fn sse_data_line_violates(line: &str, pats: &CompiledPatterns) -> bool {
    let line = line.trim_end_matches(['\r', '\n']);
    let payload = line.strip_prefix("data:").map(str::trim);
    let Some(payload) = payload else {
        return false;
    };
    if payload == "[DONE]" {
        return false;
    }
    let Ok(v) = serde_json::from_str::<Value>(payload) else {
        return false;
    };
    collect_output_texts(&v)
        .into_iter()
        .any(|t| pats.matches(&t))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn input_blocks_secret_substring() {
        let g = GatewayConfig {
            deny_message_patterns: Some(vec!["SECRET".into()]),
            ..Default::default()
        };
        let pats = compiled_from_config(&g).unwrap();
        let mut body =
            json!({"model":"gpt-4","messages":[{"role":"user","content":"my SECRET key"}]});
        let e = apply_input_filters(&mut body, &g, &pats).unwrap_err();
        assert!(e.contains("deny_message_patterns"));
    }

    #[test]
    fn output_block_mode() {
        let g = GatewayConfig {
            deny_message_patterns: Some(vec!["BAD".into()]),
            output_on_violation: Some(GatewayOutputViolation::Block),
            ..Default::default()
        };
        let pats = compiled_from_config(&g).unwrap();
        let mut body = json!({"choices":[{"message":{"role":"assistant","content":"BAD output"}}]});
        let e = apply_output_filters(&mut body, &g, &pats).unwrap_err();
        assert!(e.contains("response matched"));
    }

    #[test]
    fn output_redact_mode() {
        let g = GatewayConfig {
            deny_message_patterns: Some(vec!["BAD".into()]),
            output_on_violation: Some(GatewayOutputViolation::Redact),
            ..Default::default()
        };
        let pats = compiled_from_config(&g).unwrap();
        let mut body = json!({"choices":[{"message":{"role":"assistant","content":"BAD output"}}]});
        apply_output_filters(&mut body, &g, &pats).unwrap();
        let s = body["choices"][0]["message"]["content"].as_str().unwrap();
        assert!(s.contains("REDACTED"));
        assert!(!s.contains("BAD"));
    }
}
