#[derive(Debug, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub source_line: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Value {
    Str(String),
    Bare(String),
    Array(Vec<Value>),
    InlineTable(Vec<(Vec<String>, Value)>),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub key: Vec<String>,
    pub value: Value,
    pub line: usize,
    pub source_line: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Section {
    pub header: Vec<String>,
    pub is_array: bool,
    pub entries: Vec<Entry>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Document {
    pub root: Vec<Entry>,
    pub sections: Vec<Section>,
}

impl Document {
    pub fn filter_strings(&self) -> Vec<String> {
        let mut out = Vec::new();
        for entry in &self.root {
            collect_filters(&entry.key, &entry.value, &mut out);
        }
        for section in &self.sections {
            for entry in &section.entries {
                collect_filters(&entry.key, &entry.value, &mut out);
            }
        }
        out
    }
}

fn collect_filters(key: &[String], value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Str(text) => {
            if matches!(
                key.last().map(String::as_str),
                Some("filter" | "default-filter")
            ) {
                out.push(text.clone());
            }
        }
        Value::Bare(_) => {}
        Value::Array(items) => {
            for item in items {
                collect_value_filters(item, out);
            }
        }
        Value::InlineTable(pairs) => {
            for (k, v) in pairs {
                collect_filters(k, v, out);
            }
        }
    }
}

fn collect_value_filters(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Array(items) => {
            for item in items {
                collect_value_filters(item, out);
            }
        }
        Value::InlineTable(pairs) => {
            for (k, v) in pairs {
                collect_filters(k, v, out);
            }
        }
        Value::Str(_) | Value::Bare(_) => {}
    }
}

pub fn parse(text: &str) -> Result<Document, ParseError> {
    let lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let mut parser = Parser {
        c: text.chars().collect(),
        pos: 0,
        line: 1,
        lines,
    };
    parser.document()
}

struct Parser<'a> {
    c: Vec<char>,
    pos: usize,
    line: usize,
    lines: Vec<&'a str>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.c.get(self.pos).copied()
    }

    fn at(&self, s: &str) -> bool {
        s.chars()
            .enumerate()
            .all(|(i, ch)| self.c.get(self.pos + i) == Some(&ch))
    }

    fn advance(&mut self, n: usize) {
        for _ in 0..n {
            if self.c.get(self.pos) == Some(&'\n') {
                self.line += 1;
            }
            self.pos += 1;
        }
    }

    fn source_line(&self, line: usize) -> String {
        self.lines
            .get(line.saturating_sub(1))
            .copied()
            .unwrap_or("")
            .to_string()
    }

    fn error_at(&self, line: usize) -> ParseError {
        ParseError {
            line,
            source_line: self.source_line(line),
        }
    }

    fn blank(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.advance(1);
        }
    }

    fn comment(&mut self) -> Option<()> {
        if self.peek() == Some('#') {
            while let Some(ch) = self.peek() {
                if ch == '\n' || (ch == '\r' && self.c.get(self.pos + 1) == Some(&'\n')) {
                    break;
                }
                if (ch < ' ' && ch != '\t') || ch == '\u{7f}' {
                    return None;
                }
                self.advance(1);
            }
        }
        Some(())
    }

    fn eol(&mut self) -> Option<()> {
        self.blank();
        self.comment()?;
        match self.peek() {
            None => Some(()),
            Some('\n') => {
                self.advance(1);
                Some(())
            }
            Some('\r') if self.c.get(self.pos + 1) == Some(&'\n') => {
                self.advance(2);
                Some(())
            }
            _ => None,
        }
    }

    fn document(&mut self) -> Result<Document, ParseError> {
        let mut root = Vec::new();
        let mut sections: Vec<Section> = Vec::new();
        loop {
            self.blank();
            let start_line = self.line;
            match self.peek() {
                None => return Ok(Document { root, sections }),
                Some('#' | '\n' | '\r') => self.eol().ok_or_else(|| self.error_at(start_line))?,
                Some('[') => {
                    let is_array = self.at("[[");
                    self.advance(if is_array { 2 } else { 1 });
                    self.blank();
                    let header = self.key().ok_or_else(|| self.error_at(start_line))?;
                    self.blank();
                    let close = if is_array { "]]" } else { "]" };
                    if !self.at(close) {
                        return Err(self.error_at(start_line));
                    }
                    self.advance(close.len());
                    self.eol().ok_or_else(|| self.error_at(start_line))?;
                    sections.push(Section {
                        header,
                        is_array,
                        entries: Vec::new(),
                    });
                }
                Some(_) => {
                    let (key, value) = self.pair().ok_or_else(|| self.error_at(start_line))?;
                    self.eol().ok_or_else(|| self.error_at(start_line))?;
                    let entry = Entry {
                        key,
                        value,
                        line: start_line,
                        source_line: self.source_line(start_line),
                    };
                    if let Some(section) = sections.last_mut() {
                        section.entries.push(entry);
                    } else {
                        root.push(entry);
                    }
                }
            }
        }
    }

    fn key(&mut self) -> Option<Vec<String>> {
        let mut parts = Vec::new();
        loop {
            self.blank();
            let part = match self.peek()? {
                '"' => {
                    self.advance(1);
                    self.basic(false)?
                }
                '\'' => {
                    self.advance(1);
                    self.literal(false)?
                }
                _ => {
                    let start = self.pos;
                    while self
                        .peek()
                        .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
                    {
                        self.advance(1);
                    }
                    if self.pos == start {
                        return None;
                    }
                    self.c[start..self.pos].iter().collect()
                }
            };
            parts.push(part);
            self.blank();
            if self.peek() == Some('.') {
                self.advance(1);
                continue;
            }
            return Some(parts);
        }
    }

    fn pair(&mut self) -> Option<(Vec<String>, Value)> {
        let key = self.key()?;
        self.blank();
        if self.peek() != Some('=') {
            return None;
        }
        self.advance(1);
        self.blank();
        let value = self.value()?;
        Some((key, value))
    }

    fn value(&mut self) -> Option<Value> {
        match self.peek()? {
            '"' if self.at("\"\"\"") => {
                self.advance(3);
                self.basic(true).map(Value::Str)
            }
            '"' => {
                self.advance(1);
                self.basic(false).map(Value::Str)
            }
            '\'' if self.at("'''") => {
                self.advance(3);
                self.literal(true).map(Value::Str)
            }
            '\'' => {
                self.advance(1);
                self.literal(false).map(Value::Str)
            }
            '[' => {
                self.advance(1);
                let mut items = Vec::new();
                loop {
                    self.skip_array_space()?;
                    if self.peek() == Some(']') {
                        self.advance(1);
                        return Some(Value::Array(items));
                    }
                    items.push(self.value()?);
                    self.skip_array_space()?;
                    match self.peek()? {
                        ',' => self.advance(1),
                        ']' => {
                            self.advance(1);
                            return Some(Value::Array(items));
                        }
                        _ => return None,
                    }
                }
            }
            '{' => {
                self.advance(1);
                self.blank();
                let mut pairs = Vec::new();
                if self.peek() == Some('}') {
                    self.advance(1);
                    return Some(Value::InlineTable(pairs));
                }
                loop {
                    pairs.push(self.pair()?);
                    self.blank();
                    match self.peek()? {
                        ',' => {
                            self.advance(1);
                            self.blank();
                        }
                        '}' => {
                            self.advance(1);
                            return Some(Value::InlineTable(pairs));
                        }
                        _ => return None,
                    }
                }
            }
            _ => {
                let start = self.pos;
                while self.peek().is_some_and(|ch| {
                    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '+' | '-' | '.' | ':')
                }) {
                    self.advance(1);
                }
                if self.peek() == Some(' ')
                    && self.c.get(self.pos + 1).is_some_and(char::is_ascii_digit)
                    && self.c[start..self.pos]
                        .iter()
                        .filter(|c| **c == '-')
                        .count()
                        == 2
                {
                    self.advance(1);
                    while self.peek().is_some_and(|ch| {
                        ch.is_ascii_alphanumeric() || matches!(ch, '_' | '+' | '-' | '.' | ':')
                    }) {
                        self.advance(1);
                    }
                }
                let word: String = self.c[start..self.pos].iter().collect();
                let ok = word == "true"
                    || word == "false"
                    || matches!(word.trim_start_matches(['+', '-']), "inf" | "nan")
                    || word
                        .trim_start_matches(['+', '-'])
                        .starts_with(|ch: char| ch.is_ascii_digit());
                ok.then_some(Value::Bare(word))
            }
        }
    }

    fn skip_array_space(&mut self) -> Option<()> {
        loop {
            self.blank();
            match self.peek() {
                Some('#') => self.comment()?,
                Some('\n') => self.advance(1),
                Some('\r') if self.c.get(self.pos + 1) == Some(&'\n') => self.advance(2),
                _ => return Some(()),
            }
        }
    }

    fn basic(&mut self, multi: bool) -> Option<String> {
        let mut out = String::new();
        if multi {
            self.trim_first_newline();
        }
        loop {
            let ch = self.peek()?;
            if multi && self.at("\"\"\"") {
                let mut quotes = 3;
                while self.c.get(self.pos + quotes) == Some(&'"') && quotes < 5 {
                    quotes += 1;
                }
                for _ in 3..quotes {
                    out.push('"');
                }
                self.advance(quotes);
                return Some(out);
            }
            if !multi && ch == '"' {
                self.advance(1);
                return Some(out);
            }
            if ch == '\\' {
                self.advance(1);
                let e = self.peek()?;
                if multi && matches!(e, ' ' | '\t' | '\n' | '\r') {
                    self.blank();
                    if !matches!(self.peek(), Some('\n' | '\r')) {
                        return None;
                    }
                    while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
                        self.advance(1);
                    }
                    continue;
                }
                self.advance(1);
                let simple = match e {
                    'b' => Some('\u{8}'),
                    't' => Some('\t'),
                    'n' => Some('\n'),
                    'f' => Some('\u{c}'),
                    'r' => Some('\r'),
                    '"' => Some('"'),
                    '\\' => Some('\\'),
                    _ => None,
                };
                if let Some(s) = simple {
                    out.push(s);
                    continue;
                }
                if e == 'u' || e == 'U' {
                    let n = if e == 'u' { 4 } else { 8 };
                    let hex: String = self.c.get(self.pos..self.pos + n)?.iter().collect();
                    let code = u32::from_str_radix(&hex, 16).ok()?;
                    out.push(char::from_u32(code)?);
                    self.advance(n);
                    continue;
                }
                return None;
            }
            if (ch < ' ' && ch != '\t' && !(multi && (ch == '\n' || ch == '\r'))) || ch == '\u{7f}'
            {
                return None;
            }
            out.push(ch);
            self.advance(1);
        }
    }

    fn literal(&mut self, multi: bool) -> Option<String> {
        let mut out = String::new();
        if multi {
            self.trim_first_newline();
        }
        loop {
            let ch = self.peek()?;
            if multi && self.at("'''") {
                let mut quotes = 3;
                while self.c.get(self.pos + quotes) == Some(&'\'') && quotes < 5 {
                    quotes += 1;
                }
                for _ in 3..quotes {
                    out.push('\'');
                }
                self.advance(quotes);
                return Some(out);
            }
            if !multi && ch == '\'' {
                self.advance(1);
                return Some(out);
            }
            if (ch < ' ' && ch != '\t' && !(multi && (ch == '\n' || ch == '\r'))) || ch == '\u{7f}'
            {
                return None;
            }
            out.push(ch);
            self.advance(1);
        }
    }

    fn trim_first_newline(&mut self) {
        if self.peek() == Some('\n') {
            self.advance(1);
        } else if self.at("\r\n") {
            self.advance(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::cmd::test_budgets;
    use crate::hosted::test_integrity::filters;

    #[test]
    fn both_callers_read_the_same_filters_with_comments_reordered_keys_and_binary_regex() {
        let config = "\
# leading comment
[profile.default] # default profile
slow-timeout = { terminate-after = 3, period = \"60s\" } # reordered

[[profile.default.overrides]] # first override
slow-timeout = { terminate-after = 1, period = \"5s\" } # before filter
filter = \"binary(/^(mcp|docs)$/) & test(=slow_case)\" # binary regex

[[profile.default.overrides]]
slow-timeout = { terminate-after = 2, period = \"10s\" }
filter = '''
binary(/^(solo)$/)
''' # multiline literal
";
        let from_integrity = filters::toml_filters(config).expect("test-integrity filters");
        let from_budgets =
            test_budgets::override_filter_strings(config).expect("test-budgets filters");
        assert_eq!(from_budgets, from_integrity);
        assert_eq!(
            from_budgets,
            vec![
                "binary(/^(mcp|docs)$/) & test(=slow_case)".to_string(),
                "binary(/^(solo)$/)\n".to_string(),
            ]
        );
    }

    #[test]
    fn both_callers_reject_malformed_toml_with_their_own_failure_contract() {
        let bad = "[profile.default]\nslow-timeout = \"60s\"\nfilter = \n";
        assert_eq!(filters::toml_filters(bad), None);
        let err = test_budgets::override_filter_strings(bad).unwrap_err();
        assert!(err.contains("line 3") && err.contains("filter ="), "{err}");
    }

    #[test]
    fn crlf_comments_parse_and_bare_cr_in_comment_is_rejected() {
        let crlf = "# CI\r\n[profile.default] # def\r\nslow-timeout = \"60s\" # lim\r\n[[profile.default.overrides]]\r\nfilter = \"binary(/^(a)$/) & test(=x)\" # ov\r\nslow-timeout = { period = \"5s\", terminate-after = 1 }\r\n";
        assert_eq!(
            filters::toml_filters(crlf),
            Some(vec!["binary(/^(a)$/) & test(=x)".to_string()])
        );
        assert_eq!(
            test_budgets::override_filter_strings(crlf),
            Ok(vec!["binary(/^(a)$/) & test(=x)".to_string()])
        );
        let bare_cr = "# bad\rcomment\n[profile.default]\nslow-timeout = \"60s\"\n";
        assert_eq!(filters::toml_filters(bare_cr), None);
        assert!(test_budgets::override_filter_strings(bare_cr).is_err());
    }
}
