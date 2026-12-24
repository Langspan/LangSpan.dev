use serde_json::Value;
use std::fmt::Write as _;

pub fn dumps(value: &Value) -> String {
    let mut out = String::new();
    for c in spaced(value).chars() {
        if c.is_ascii() && c != '\x7f' {
            out.push(c);
            continue;
        }
        for unit in c.encode_utf16(&mut [0; 2]) {
            let _ = write!(out, "\\u{unit:04x}");
        }
    }
    out
}

fn spaced(value: &Value) -> String {
    match value {
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(spaced).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(map) => {
            let items: Vec<String> = map
                .iter()
                .map(|(key, item)| format!("{}: {}", Value::from(key.as_str()), spaced(item)))
                .collect();
            format!("{{{}}}", items.join(", "))
        }
        scalar => scalar.to_string(),
    }
}

pub fn show(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => dumps(other),
    }
}

pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_print_on_one_ascii_line_and_text_prints_bare() {
        assert_eq!(
            dumps(&json!({"b": [1, 2.5, null, true, {}, []], "é": "\u{1F600}\"\\\n\u{7f}"})),
            r#"{"b": [1, 2.5, null, true, {}, []], "\u00e9": "\ud83d\ude00\"\\\n\u007f"}"#
        );
        assert_eq!(show(&json!("é")), "é");
        assert_eq!(show(&json!(["é"])), r#"["\u00e9"]"#);
    }
}
