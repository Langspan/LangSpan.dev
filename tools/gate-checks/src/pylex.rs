use crate::re_at;

pub struct Tokenizer<'a> {
    lines: Vec<&'a str>,
    spans: Vec<(usize, usize)>,
    parenlev: i64,
    continued: bool,
    indents: Vec<usize>,
    pub statements: Vec<(usize, usize, usize)>,
    pub code: Vec<usize>,
}

#[derive(Clone, Copy)]
enum Open {
    None,
    Triple {
        quote: &'static str,
        start: (usize, usize),
    },
    Single {
        quote: char,
        start: (usize, usize),
    },
}

fn quote_start(line: &str, pos: usize) -> Option<(usize, &'static str)> {
    let prefix = re_at!(r"(?i)(?:br|rb|fr|rf|b|r|u|f)?")
        .find(&line[pos..])
        .map_or(0, |m| m.end());
    let rest = &line[pos + prefix..];
    for quote in ["'''", "\"\"\"", "'", "\""] {
        if rest.starts_with(quote) {
            return Some((pos + prefix + quote.len(), quote));
        }
    }
    None
}

fn close_triple(line: &str, from: usize, quote: &str) -> Option<usize> {
    let b = line.as_bytes();
    let mut j = from;
    while j < b.len() {
        if b[j] == b'\\' {
            j += 2;
        } else if b[j..].starts_with(quote.as_bytes()) {
            return Some(j + 3);
        } else {
            j += 1;
        }
    }
    None
}

enum Single {
    Closed(usize),
    Continues,
    Unterminated,
}

fn close_single(line: &str, from: usize, quote: char) -> Single {
    let b = line.as_bytes();
    let mut j = from;
    while j < b.len() {
        match b[j] {
            b'\\' if b.get(j + 1) == Some(&b'\n') => return Single::Continues,
            b'\\' if j + 1 < b.len() => j += 2,
            b'\n' => return Single::Unterminated,
            c if c as char == quote => return Single::Closed(j + 1),
            _ => j += 1,
        }
    }
    Single::Unterminated
}

fn column_of(line: &str) -> (usize, usize) {
    let (mut column, mut pos) = (0, 0);
    for c in line.bytes() {
        match c {
            b' ' => column += 1,
            b'\t' => column = (column / 8 + 1) * 8,
            b'\x0c' => column = 0,
            _ => break,
        }
        pos += 1;
    }
    (column, pos)
}

impl<'a> Tokenizer<'a> {
    pub fn comments(src: &'a str) -> Result<Vec<(usize, usize)>, String> {
        Ok(Tokenizer::tokenize(src)?.spans)
    }

    pub fn tokenize(src: &'a str) -> Result<Tokenizer<'a>, String> {
        let lines: Vec<&str> = src.split_inclusive('\n').collect();
        let mut t = Tokenizer {
            lines,
            spans: Vec::new(),
            parenlev: 0,
            continued: false,
            indents: vec![0],
            statements: Vec::new(),
            code: Vec::new(),
        };
        t.run()?;
        Ok(t)
    }

    pub fn line(&self, lnum: usize) -> &str {
        self.lines.get(lnum.wrapping_sub(1)).copied().unwrap_or("")
    }

    fn run(&mut self) -> Result<(), String> {
        let mut open = Open::None;
        let mut offset = 0;
        let mut lnum = 0;
        loop {
            let line = self.lines.get(lnum).copied().unwrap_or("");
            lnum += 1;
            let mut pos = 0;
            if !matches!(open, Open::None) {
                self.code.push(lnum);
            }
            match open {
                Open::Triple { quote, start } => {
                    if line.is_empty() {
                        return Err(format!(
                            "('EOF in multi-line string', ({}, {}))",
                            start.0, start.1
                        ));
                    }
                    match close_triple(line, 0, quote) {
                        Some(end) => pos = end,
                        None => {
                            offset += line.len();
                            continue;
                        }
                    }
                }
                Open::Single { start, .. } if line.is_empty() => {
                    return Err(format!(
                        "('EOF in multi-line string', ({}, {}))",
                        start.0, start.1
                    ));
                }
                Open::Single { quote, .. } => match close_single(line, 0, quote) {
                    Single::Closed(end) => pos = end,
                    Single::Continues => {
                        offset += line.len();
                        continue;
                    }
                    Single::Unterminated => {
                        open = Open::None;
                        offset += line.len();
                        continue;
                    }
                },
                Open::None if self.parenlev == 0 && !self.continued => {
                    if line.is_empty() {
                        return Ok(());
                    }
                    let (column, start) = column_of(line);
                    pos = start;
                    if pos == line.len() {
                        return Ok(());
                    }
                    let first = line.as_bytes()[pos];
                    if first == b'#' {
                        let text = line[pos..].trim_end_matches(['\r', '\n']);
                        self.spans.push((offset + pos, offset + pos + text.len()));
                    }
                    if matches!(first, b'#' | b'\r' | b'\n') {
                        offset += line.len();
                        continue;
                    }
                    self.indent(column, lnum)?;
                    self.statements.push((lnum, column, pos));
                }
                Open::None => {
                    if line.is_empty() {
                        return Err(format!("('EOF in multi-line statement', ({lnum}, 0))"));
                    }
                    self.continued = false;
                }
            }
            open = self.scan(line, pos, offset, lnum);
            offset += line.len();
        }
    }

    fn indent(&mut self, column: usize, lnum: usize) -> Result<(), String> {
        if column > *self.indents.last().unwrap_or(&0) {
            self.indents.push(column);
        }
        while column < *self.indents.last().unwrap_or(&0) {
            if !self.indents.contains(&column) {
                return Err(format!(
                    "unindent does not match any outer indentation level (<tokenize>, line {lnum})"
                ));
            }
            self.indents.pop();
        }
        Ok(())
    }

    fn scan(&mut self, line: &str, mut pos: usize, offset: usize, lnum: usize) -> Open {
        let b = line.as_bytes();
        while pos < b.len() {
            pos += re_at!(r"[ \x0c\t]*")
                .find(&line[pos..])
                .map_or(0, |m| m.end());
            if pos >= b.len() {
                break;
            }
            let c = b[pos];
            if c == b'#' {
                let end = line[pos..].find(['\r', '\n']).map_or(b.len(), |e| pos + e);
                self.spans.push((offset + pos, offset + end));
                pos = end;
                continue;
            }
            if c == b'\r' || c == b'\n' {
                pos += 1;
                continue;
            }
            if self.code.last() != Some(&lnum) {
                self.code.push(lnum);
            }
            if c == b'\\' && re_at!(r"\\\r?\n").is_match(&line[pos..]) {
                self.continued = true;
                break;
            }
            if let Some(word) = re_at!(r"[0-9.]?\w*")
                .find(&line[pos..])
                .filter(|m| !m.is_empty())
                && quote_start(line, pos).is_none()
            {
                pos += word.end();
                continue;
            }
            if let Some((body, quote)) = quote_start(line, pos) {
                if quote.len() == 3 {
                    match close_triple(line, body, quote) {
                        Some(end) => pos = end,
                        None => {
                            return Open::Triple {
                                quote,
                                start: (lnum, line[..pos].chars().count()),
                            };
                        }
                    }
                    continue;
                }
                let q = quote.chars().next().unwrap_or('"');
                match close_single(line, body, q) {
                    Single::Closed(end) => pos = end,
                    Single::Continues => {
                        return Open::Single {
                            quote: q,
                            start: (lnum, line[..pos].chars().count()),
                        };
                    }
                    Single::Unterminated => pos = body,
                }
                continue;
            }
            match c {
                b'(' | b'[' | b'{' => self.parenlev += 1,
                b')' | b']' | b'}' => self.parenlev -= 1,
                _ => {}
            }
            pos = crate::py::next_char(line, pos);
        }
        Open::None
    }
}
