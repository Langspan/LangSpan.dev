use serde_json::Value;
use std::path::Path;

pub fn space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

pub fn strip(text: &str) -> &str {
    text.trim_matches(space)
}

pub fn words(text: &str) -> Vec<&str> {
    text.split(space).filter(|word| !word.is_empty()).collect()
}

pub fn splitlines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let breaks = matches!(
            c,
            '\n' | '\r'
                | '\x0b'
                | '\x0c'
                | '\x1c'
                | '\x1d'
                | '\x1e'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if !breaks {
            continue;
        }
        lines.push(&text[start..at]);
        start = at + c.len_utf8();
        if c == '\r'
            && let Some((_, '\n')) = chars.peek()
        {
            chars.next();
            start += 1;
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

pub fn repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c == '\x7f' => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

pub fn value_repr(value: &Value) -> String {
    match value {
        Value::String(text) => repr(text),
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(number) => number.to_string(),
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(value_repr).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(key, item)| format!("{}: {}", repr(key), value_repr(item)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

pub fn show(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => value_repr(other),
    }
}

pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(map)) => !map.is_empty(),
    }
}

pub fn get<'a>(value: &'a Value, key: &str) -> Result<&'a Value, Failure> {
    value
        .get(key)
        .ok_or_else(|| Failure::new("KeyError", repr(key)))
}

pub fn text(value: &Value, key: &str) -> Result<String, Failure> {
    get(value, key).map(show)
}

pub fn list<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>, Failure> {
    get(value, key)?
        .as_array()
        .ok_or_else(|| Failure::new("TypeError", format!("{} is not a list", repr(key))))
}

pub fn int(cell: &str) -> Result<i64, Failure> {
    strip(cell).parse::<i64>().map_err(|_| {
        Failure::new(
            "ValueError",
            format!("invalid literal for int() with base 10: {}", repr(cell)),
        )
    })
}

pub struct Failure {
    pub kind: &'static str,
    pub message: String,
}

impl Failure {
    pub fn new(kind: &'static str, message: impl Into<String>) -> Failure {
        Failure {
            kind,
            message: message.into(),
        }
    }

    pub fn unusable(message: impl Into<String>) -> Failure {
        Failure::new("Unusable", message)
    }

    pub fn os(error: &std::io::Error, path: &Path) -> Failure {
        let kind = match error.kind() {
            std::io::ErrorKind::NotFound => "FileNotFoundError",
            std::io::ErrorKind::PermissionDenied => "PermissionError",
            std::io::ErrorKind::IsADirectory => "IsADirectoryError",
            std::io::ErrorKind::NotADirectory => "NotADirectoryError",
            std::io::ErrorKind::AlreadyExists => "FileExistsError",
            _ => "OSError",
        };
        let description = error.to_string();
        let description = description
            .split(" (os error")
            .next()
            .unwrap_or_default()
            .to_owned();
        let message = match error.raw_os_error() {
            Some(code) => format!(
                "[Errno {code}] {description}: {}",
                repr(&path.to_string_lossy())
            ),
            None => format!("{description}: {}", repr(&path.to_string_lossy())),
        };
        Failure::new(kind, message)
    }

    pub fn json(error: &serde_json::Error) -> Failure {
        Failure::new("JSONDecodeError", error.to_string())
    }
}

pub fn read_path(path: &Path) -> Result<String, Failure> {
    let bytes = std::fs::read(path).map_err(|error| Failure::os(&error, path))?;
    let text = String::from_utf8(bytes).map_err(|error| {
        Failure::new(
            "UnicodeDecodeError",
            format!("'utf-8' codec can't decode {}: {error}", path.display()),
        )
    })?;
    Ok(newlines(&text))
}

pub fn newlines(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_owned()
    }
}

pub fn read(root: &Path, relative: &str) -> Result<String, Failure> {
    read_path(&root.join(relative))
}

pub fn json(text: &str) -> Result<Value, Failure> {
    serde_json::from_str(text).map_err(|error| Failure::json(&error))
}
