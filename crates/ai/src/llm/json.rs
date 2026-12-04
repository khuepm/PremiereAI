//! Robust JSON extraction from model output.

use serde_json::Value;

/// Extracts the first JSON object (or array) from `text`: tries the whole
/// text, then fenced code blocks, then scans for a balanced `{...}` / `[...]`
/// that parses (skipping leading/trailing prose).
pub fn extract_json(text: &str) -> Result<Value, String> {
    let trimmed = text.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        if v.is_object() || v.is_array() {
            return Ok(v);
        }
    }
    // Fenced blocks.
    let mut rest = trimmed;
    while let Some(start) = rest.find("```") {
        let after = &rest[start + 3..];
        let body_start = after.find('\n').map(|i| i + 1).unwrap_or(0);
        let Some(end) = after[body_start..].find("```") else { break };
        let body = &after[body_start..body_start + end];
        if let Ok(v) = serde_json::from_str::<Value>(body.trim()) {
            return Ok(v);
        }
        if let Some(v) = scan_balanced(body) {
            return Ok(v);
        }
        rest = &after[body_start + end + 3..];
    }
    scan_balanced(trimmed).ok_or_else(|| "no valid JSON object found in the reply".to_string())
}

fn scan_balanced(text: &str) -> Option<Value> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' || bytes[i] == b'[' {
            if let Some(end) = balanced_end(bytes, i) {
                if let Ok(v) = serde_json::from_str::<Value>(&text[i..=end]) {
                    return Some(v);
                }
            }
        }
        i += 1;
    }
    None
}

/// Index of the byte closing the bracket opened at `start`, honoring strings.
fn balanced_end(b: &[u8], start: usize) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for (i, &c) in b.iter().enumerate().skip(start) {
        if in_str {
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                in_str = false;
            }
            continue;
        }
        match c {
            b'"' => in_str = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Minimal structural validation: top-level `type` and `required` keys.
/// (Full JSON-Schema validation is deliberately out of scope; callers
/// deserialize into typed structs afterwards.)
pub fn validate_against_schema(schema: &Value, value: &Value) -> Result<(), String> {
    match schema.get("type").and_then(Value::as_str) {
        Some("object") if !value.is_object() => return Err("expected a JSON object".into()),
        Some("array") if !value.is_array() => return Err("expected a JSON array".into()),
        _ => {}
    }
    if let (Some(req), Some(obj)) = (schema.get("required").and_then(Value::as_array), value.as_object()) {
        for key in req.iter().filter_map(Value::as_str) {
            if !obj.contains_key(key) {
                return Err(format!("missing required property `{key}`"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_from_noise() {
        assert_eq!(extract_json(r#"{"a":1}"#).unwrap()["a"], 1);
        assert_eq!(extract_json("Sure!\n```json\n{\"a\": 2}\n```\nDone").unwrap()["a"], 2);
        assert_eq!(extract_json("Here you go: {\"a\": \"}{\", \"b\": {\"c\": 3}} hope it helps {").unwrap()["b"]["c"], 3);
        assert!(extract_json("no json here").is_err());
        assert!(extract_json("{\"a\": ").is_err());
    }

    #[test]
    fn schema_required() {
        let s = serde_json::json!({"type":"object","required":["x"]});
        assert!(validate_against_schema(&s, &serde_json::json!({"x":1})).is_ok());
        assert!(validate_against_schema(&s, &serde_json::json!({"y":1})).is_err());
        assert!(validate_against_schema(&s, &serde_json::json!([1])).is_err());
    }
}
