use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq)]
pub enum J {
    Null,
    Bool(bool),
    Int(String),
    Float(f64),
    Str(String),
    List(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    pub fn get(&self, key: &str) -> Option<&J> {
        match self {
            J::Obj(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            J::Null => false,
            J::Bool(b) => *b,
            J::Int(s) => s.trim_start_matches('-').chars().any(|c| c != '0'),
            J::Float(f) => *f != 0.0,
            J::Str(s) => !s.is_empty(),
            J::List(v) => !v.is_empty(),
            J::Obj(v) => !v.is_empty(),
        }
    }

    pub fn str(s: impl Into<String>) -> J {
        J::Str(s.into())
    }

    pub fn int(n: usize) -> J {
        J::Int(n.to_string())
    }

    pub fn opt_str(s: Option<&str>) -> J {
        s.map_or(J::Null, J::str)
    }
}

pub fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf" } else { "-inf" }.into();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    let sci = format!("{f:e}");
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let negative = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let sign = if negative { "-" } else { "" };
    if !(-4..16).contains(&exp) {
        let (first, rest) = digits.split_at(1);
        let frac = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
        let esign = if exp < 0 { '-' } else { '+' };
        return format!("{sign}{first}{frac}e{esign}{:02}", exp.abs());
    }
    if exp < 0 {
        let zeros = "0".repeat((-exp - 1) as usize);
        return format!("{sign}0.{zeros}{digits}");
    }
    let point = exp as usize + 1;
    if digits.len() <= point {
        let pad = "0".repeat(point - digits.len());
        format!("{sign}{digits}{pad}.0")
    } else {
        format!("{sign}{}.{}", &digits[..point], &digits[point..])
    }
}

fn quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push('"');
}

fn scalar(v: &J, out: &mut String) -> bool {
    match v {
        J::Null => out.push_str("null"),
        J::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        J::Int(s) => out.push_str(s),
        J::Float(f) if f.is_nan() => out.push_str("NaN"),
        J::Float(f) if f.is_infinite() => {
            out.push_str(if *f > 0.0 { "Infinity" } else { "-Infinity" })
        }
        J::Float(f) => out.push_str(&float_repr(*f)),
        J::Str(s) => quote(s, out),
        _ => return false,
    }
    true
}

pub fn dumps(v: &J) -> String {
    let mut out = String::new();
    compact(v, &mut out);
    out
}

fn compact(v: &J, out: &mut String) {
    if scalar(v, out) {
        return;
    }
    match v {
        J::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                compact(item, out);
            }
            out.push(']');
        }
        J::Obj(items) => {
            out.push('{');
            for (i, (k, item)) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                quote(k, out);
                out.push_str(": ");
                compact(item, out);
            }
            out.push('}');
        }
        _ => {}
    }
}

pub fn dumps_indent(v: &J, indent: usize) -> String {
    let mut out = String::new();
    pretty(v, indent, 0, &mut out);
    out
}

fn pretty(v: &J, indent: usize, level: usize, out: &mut String) {
    if scalar(v, out) {
        return;
    }
    let pad = |out: &mut String, level: usize| {
        out.push('\n');
        out.push_str(&" ".repeat(indent * level));
    };
    match v {
        J::List(items) if items.is_empty() => out.push_str("[]"),
        J::Obj(items) if items.is_empty() => out.push_str("{}"),
        J::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pad(out, level + 1);
                pretty(item, indent, level + 1, out);
            }
            pad(out, level);
            out.push(']');
        }
        J::Obj(items) => {
            out.push('{');
            for (i, (k, item)) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pad(out, level + 1);
                quote(k, out);
                out.push_str(": ");
                pretty(item, indent, level + 1, out);
            }
            pad(out, level);
            out.push('}');
        }
        _ => {}
    }
}

struct Parser<'a> {
    s: &'a str,
    b: &'a [u8],
    pos: usize,
}

fn at(s: &str, byte: usize) -> String {
    let before = &s[..byte];
    let line = before.matches('\n').count() + 1;
    let col = match before.rfind('\n') {
        Some(nl) => before[nl + 1..].chars().count() + 1,
        None => before.chars().count() + 1,
    };
    format!("line {line} column {col} (char {})", before.chars().count())
}

pub fn loads(s: &str) -> Result<J, String> {
    let mut p = Parser {
        s,
        b: s.as_bytes(),
        pos: 0,
    };
    p.ws();
    let v = p.value()?;
    p.ws();
    if p.pos != p.b.len() {
        return Err(format!("Extra data: {}", at(s, p.pos)));
    }
    Ok(v)
}

impl Parser<'_> {
    fn err(&self, what: &str, pos: usize) -> String {
        format!("{what}: {}", at(self.s, pos))
    }

    fn ws(&mut self) {
        while self.pos < self.b.len() && matches!(self.b[self.pos], b' ' | b'\t' | b'\n' | b'\r') {
            self.pos += 1;
        }
    }

    fn rest(&self) -> &[u8] {
        &self.b[self.pos..]
    }

    fn value(&mut self) -> Result<J, String> {
        let Some(&c) = self.b.get(self.pos) else {
            return Err(self.err("Expecting value", self.pos));
        };
        match c {
            b'"' => {
                self.pos += 1;
                Ok(J::Str(self.string()?))
            }
            b'{' => self.object(),
            b'[' => self.array(),
            _ => {
                for (word, v) in [
                    ("null", J::Null),
                    ("true", J::Bool(true)),
                    ("false", J::Bool(false)),
                    ("NaN", J::Float(f64::NAN)),
                    ("Infinity", J::Float(f64::INFINITY)),
                    ("-Infinity", J::Float(f64::NEG_INFINITY)),
                ] {
                    if self.rest().starts_with(word.as_bytes()) {
                        self.pos += word.len();
                        return Ok(v);
                    }
                }
                self.number()
            }
        }
    }

    fn number(&mut self) -> Result<J, String> {
        let start = self.pos;
        let mut i = self.pos;
        let b = self.b;
        if b.get(i) == Some(&b'-') {
            i += 1;
        }
        if b.get(i) == Some(&b'0') {
            i += 1;
        } else if b.get(i).is_some_and(|c| (b'1'..=b'9').contains(c)) {
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        } else {
            return Err(self.err("Expecting value", start));
        }
        let int_end = i;
        if b.get(i) == Some(&b'.') && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
            i += 1;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        }
        if matches!(b.get(i), Some(b'e' | b'E')) {
            let mut j = i + 1;
            if matches!(b.get(j), Some(b'+' | b'-')) {
                j += 1;
            }
            if b.get(j).is_some_and(u8::is_ascii_digit) {
                while b.get(j).is_some_and(u8::is_ascii_digit) {
                    j += 1;
                }
                i = j;
            }
        }
        self.pos = i;
        let text = &self.s[start..i];
        if i == int_end {
            let digits = text.trim_start_matches('-');
            let sign = if text.starts_with('-') && digits != "0" {
                "-"
            } else {
                ""
            };
            return Ok(J::Int(format!("{sign}{digits}")));
        }
        Ok(J::Float(text.parse().unwrap_or(f64::NAN)))
    }

    fn string(&mut self) -> Result<String, String> {
        let begin = self.pos - 1;
        let mut out = String::new();
        loop {
            let Some(&c) = self.b.get(self.pos) else {
                return Err(self.err("Unterminated string starting at", begin));
            };
            match c {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    let Some(&e) = self.b.get(self.pos + 1) else {
                        return Err(self.err("Unterminated string starting at", begin));
                    };
                    let simple = match e {
                        b'"' => Some('"'),
                        b'\\' => Some('\\'),
                        b'/' => Some('/'),
                        b'b' => Some('\u{8}'),
                        b'f' => Some('\u{c}'),
                        b'n' => Some('\n'),
                        b'r' => Some('\r'),
                        b't' => Some('\t'),
                        _ => None,
                    };
                    if let Some(ch) = simple {
                        out.push(ch);
                        self.pos += 2;
                        continue;
                    }
                    if e != b'u' {
                        return Err(self.err("Invalid \\escape", self.pos));
                    }
                    let unit = self.hex4(self.pos + 2)?;
                    self.pos += 6;
                    let mut code = unit;
                    if (0xd800..0xdc00).contains(&unit)
                        && self.rest().starts_with(b"\\u")
                        && let Ok(low) = self.hex4(self.pos + 2)
                        && (0xdc00..0xe000).contains(&low)
                    {
                        code = 0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00);
                        self.pos += 6;
                    }
                    out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                }
                c if c < 0x20 => {
                    return Err(self.err("Invalid control character at", self.pos));
                }
                _ => {
                    let ch = self.s[self.pos..].chars().next().unwrap_or('\u{fffd}');
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
    }

    fn hex4(&self, from: usize) -> Result<u32, String> {
        let digits = self.b.get(from..from + 4).unwrap_or(&[]);
        if digits.len() == 4 && digits.iter().all(u8::is_ascii_hexdigit) {
            let text = std::str::from_utf8(digits).unwrap_or("0");
            return Ok(u32::from_str_radix(text, 16).unwrap_or(0));
        }
        Err(self.err("Invalid \\uXXXX escape", from - 1))
    }

    fn object(&mut self) -> Result<J, String> {
        self.pos += 1;
        let mut items: Vec<(String, J)> = Vec::new();
        self.ws();
        if self.b.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(J::Obj(items));
        }
        loop {
            if self.b.get(self.pos) != Some(&b'"') {
                return Err(self.err(
                    "Expecting property name enclosed in double quotes",
                    self.pos,
                ));
            }
            self.pos += 1;
            let key = self.string()?;
            self.ws();
            if self.b.get(self.pos) != Some(&b':') {
                return Err(self.err("Expecting ':' delimiter", self.pos));
            }
            self.pos += 1;
            self.ws();
            let v = self.value()?;
            match items.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = v,
                None => items.push((key, v)),
            }
            self.ws();
            match self.b.get(self.pos) {
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(J::Obj(items));
                }
                Some(b',') => {
                    self.pos += 1;
                    self.ws();
                }
                _ => return Err(self.err("Expecting ',' delimiter", self.pos)),
            }
        }
    }

    fn array(&mut self) -> Result<J, String> {
        self.pos += 1;
        let mut items = Vec::new();
        self.ws();
        if self.b.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(J::List(items));
        }
        loop {
            self.ws();
            items.push(self.value()?);
            self.ws();
            match self.b.get(self.pos) {
                Some(b']') => {
                    self.pos += 1;
                    return Ok(J::List(items));
                }
                Some(b',') => self.pos += 1,
                _ => return Err(self.err("Expecting ',' delimiter", self.pos)),
            }
        }
    }
}

pub fn repr(v: &J) -> String {
    match v {
        J::Null => "None".into(),
        J::Bool(true) => "True".into(),
        J::Bool(false) => "False".into(),
        J::Int(s) => s.clone(),
        J::Float(f) => float_repr(*f),
        J::Str(s) => crate::py::repr(s),
        J::List(items) => format!(
            "[{}]",
            items.iter().map(repr).collect::<Vec<_>>().join(", ")
        ),
        J::Obj(items) => format!(
            "{{{}}}",
            items
                .iter()
                .map(|(k, v)| format!("{}: {}", crate::py::repr(k), repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_print_like_python() {
        for (f, want) in [
            (3.0, "3.0"),
            (0.0476, "0.0476"),
            (0.3333, "0.3333"),
            (1.0, "1.0"),
            (1e-05, "1e-05"),
            (1e16, "1e+16"),
            (123.5, "123.5"),
            (0.0001, "0.0001"),
        ] {
            assert_eq!(float_repr(f), want);
        }
    }

    #[test]
    fn dumps_matches_python_separators_and_escapes() {
        let v = J::Obj(vec![
            ("a".into(), J::List(vec![J::int(1), J::str("é\"\n")])),
            ("b".into(), J::Null),
        ]);
        assert_eq!(dumps(&v), r#"{"a": [1, "\u00e9\"\n"], "b": null}"#);
        assert_eq!(
            dumps_indent(&v, 1),
            "{\n \"a\": [\n  1,\n  \"\\u00e9\\\"\\n\"\n ],\n \"b\": null\n}"
        );
    }

    #[test]
    fn loads_keeps_key_order_and_reports_like_python() {
        let v = loads(r#"{"b": 1, "a": [true, null], "b": 2}"#).unwrap_or(J::Null);
        assert_eq!(dumps(&v), r#"{"b": 2, "a": [true, null]}"#);
        assert_eq!(
            loads("").err().as_deref(),
            Some("Expecting value: line 1 column 1 (char 0)")
        );
        assert_eq!(
            loads("[1] x").err().as_deref(),
            Some("Extra data: line 1 column 5 (char 4)")
        );
    }
}
