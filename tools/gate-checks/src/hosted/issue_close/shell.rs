use regex::Regex;
use std::sync::LazyLock;

static HEREDOC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^<<(-?)[ \t]*(?:'([^'\n]*)'|"([^"\n]*)"|\\?([A-Za-z0-9_.-]+))"#)
        .unwrap_or_else(|e| panic!("{e}"))
});

const PUNCTUATION: &str = "();<>|&\n";

struct Ctx {
    quote: Option<char>,
    depth: usize,
    closer: Option<char>,
}

struct Pending {
    strip_tabs: bool,
    delimiter: String,
    in_substitution: bool,
    outer: Option<char>,
    expands: bool,
}

fn char_at(text: &str, at: usize) -> char {
    text[at..].chars().next().unwrap_or('\0')
}

pub fn resolve_heredocs(command: &str) -> String {
    let mut out = String::with_capacity(command.len());
    let mut stack = vec![Ctx {
        quote: None,
        depth: 0,
        closer: None,
    }];
    let mut pending: Vec<Pending> = Vec::new();
    let (mut line_start, mut at) = (0, 0);
    while at < command.len() {
        let c = char_at(command, at);
        let depth = stack.len();
        let ctx = stack.last_mut().unwrap_or_else(|| unreachable!());
        if ctx.quote == Some('\'') {
            if c == '\'' {
                ctx.quote = None;
            }
        } else if c == '\\' && at + 1 < command.len() {
            let next = char_at(command, at + 1).len_utf8();
            out.push_str(&command[at..at + 1 + next]);
            at += 1 + next;
            continue;
        } else if c == '\n' {
            out.push('\n');
            at += 1;
            if !pending.is_empty() {
                at = heredoc_bodies(command, at, &pending, &command[line_start..at], &mut out);
                pending.clear();
            }
            line_start = at;
            continue;
        } else if command[at..].starts_with("$(") {
            stack.push(Ctx {
                quote: None,
                depth: 0,
                closer: Some(')'),
            });
            out.push_str("$(");
            at += 2;
            continue;
        } else if c == '`' {
            if ctx.closer == Some('`') {
                stack.pop();
            } else {
                stack.push(Ctx {
                    quote: None,
                    depth: 0,
                    closer: Some('`'),
                });
            }
        } else if ctx.quote == Some('"') {
            if c == '"' {
                ctx.quote = None;
            }
        } else if c == '\'' || c == '"' {
            ctx.quote = Some(c);
        } else if c == '(' && ctx.closer == Some(')') {
            ctx.depth += 1;
        } else if c == ')' && ctx.closer == Some(')') {
            if ctx.depth > 0 {
                ctx.depth -= 1;
            } else {
                stack.pop();
            }
        } else if command[at..].starts_with("<<")
            && !command[at..].starts_with("<<<")
            && let Some(found) = HEREDOC.captures(&command[at..])
        {
            let whole = found.get(0).map_or("", |m| m.as_str());
            let delimiter = (2..=4)
                .find_map(|g| found.get(g))
                .map_or("", |m| m.as_str());
            let outer = if depth > 1 {
                stack[depth - 2].quote
            } else {
                None
            };
            pending.push(Pending {
                strip_tabs: found.get(1).is_some_and(|m| m.as_str() == "-"),
                delimiter: delimiter.to_string(),
                in_substitution: depth > 1,
                outer,
                expands: found.get(4).is_some() && !whole.contains('\\'),
            });
            out.push_str(whole);
            at += whole.len();
            continue;
        }
        out.push(c);
        at += c.len_utf8();
    }
    out
}

fn heredoc_bodies(
    command: &str,
    mut at: usize,
    pending: &[Pending],
    line: &str,
    out: &mut String,
) -> usize {
    let fed = crate::re!(
        r"\b(?:ba|z|da|k|fi)?sh\b|\b(?:ssh|eval|source|xargs|python3?|perl|ruby|node)\b|\$\{?SHELL\b"
    );
    for heredoc in pending {
        let lines: Vec<&str> = command[at..].split('\n').collect();
        let end = lines.iter().position(|text| {
            let text = if heredoc.strip_tabs {
                text.trim_start_matches('\t')
            } else {
                text
            };
            text == heredoc.delimiter
        });
        let body = lines[..end.unwrap_or(0)].join("\n");
        let runs =
            fed.is_match(line) || heredoc.expands && (body.contains("$(") || body.contains('`'));
        let Some(end) = end else {
            return at;
        };
        if runs && !heredoc.in_substitution {
            return at;
        }
        let after = at + body.len() + usize::from(end > 0) + lines[end].len() + 1;
        if heredoc.in_substitution {
            let body = if heredoc.outer == Some('"') {
                body.replace('\\', "\\\\").replace('"', "\\\"")
            } else {
                let mut escaped = String::with_capacity(body.len());
                for c in body.chars() {
                    if matches!(c, '\\' | '\'' | '"') {
                        escaped.push('\\');
                    }
                    escaped.push(c);
                }
                escaped.replace('\n', " ")
            };
            out.push_str(&body);
            if end > 0 {
                out.push('\n');
            }
            out.push_str(lines[end]);
            out.push('\n');
        }
        at = after.min(command.len());
    }
    at
}

pub fn without_comments(command: &str) -> String {
    let mut out = String::with_capacity(command.len());
    let mut last_pair = false;
    let mut quote: Option<char> = None;
    let mut at = 0;
    while at < command.len() {
        let c = char_at(command, at);
        if c == '\\' && quote != Some('\'') && command[at + 1..].starts_with('\n') {
            at += 2;
            continue;
        }
        if c == '\\' && quote != Some('\'') && at + 1 < command.len() {
            let next = char_at(command, at + 1).len_utf8();
            out.push_str(&command[at..at + 1 + next]);
            last_pair = true;
            at += 1 + next;
            continue;
        }
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
        } else if c == '\'' || c == '"' {
            quote = Some(c);
        } else if c == '#'
            && (out.is_empty()
                || !last_pair
                    && out
                        .chars()
                        .next_back()
                        .is_some_and(|p| " \t\r".contains(p) || PUNCTUATION.contains(p)))
        {
            at = command[at..].find('\n').map_or(command.len(), |n| at + n);
            continue;
        }
        out.push(c);
        last_pair = false;
        at += c.len_utf8();
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Eof,
    Space,
    Word,
    Punct,
    Quote(char),
    Escape(char),
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r')
}

fn is_punct(c: char) -> bool {
    PUNCTUATION.contains(c)
}

#[derive(Clone, Debug, Default)]
pub struct Word {
    pub text: String,
    pub substitutes: bool,
}

impl std::ops::Deref for Word {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl PartialEq<str> for Word {
    fn eq(&self, other: &str) -> bool {
        self.text == other
    }
}

impl PartialEq<&str> for Word {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

impl Word {
    pub fn as_str(&self) -> &str {
        &self.text
    }
}

pub struct StdinBody {
    pub text: String,
    pub opaque: bool,
}

struct Lexer<'a> {
    chars: std::str::Chars<'a>,
    pushback: Vec<char>,
    state: State,
    substitutes: bool,
}

impl Lexer<'_> {
    fn peek(&self) -> Option<char> {
        self.pushback
            .last()
            .copied()
            .or_else(|| self.chars.clone().next())
    }

    fn note_expansion(&mut self, c: char, single: bool) {
        if !single && expansion_start(c, self.peek()) {
            self.substitutes = true;
        }
    }

    fn read_token(&mut self) -> Result<Option<Word>, String> {
        let mut quoted = false;
        let mut escaped = State::Word;
        let mut token = String::new();
        self.substitutes = false;
        loop {
            let next = self.pushback.pop().or_else(|| self.chars.next());
            match self.state {
                State::Eof => {
                    token.clear();
                    break;
                }
                State::Space => match next {
                    None => {
                        self.state = State::Eof;
                        break;
                    }
                    Some(c) if is_space(c) => {
                        if !token.is_empty() || quoted {
                            break;
                        }
                    }
                    Some('\\') => {
                        escaped = State::Word;
                        self.state = State::Escape('\\');
                    }
                    Some(c) if is_punct(c) => {
                        token.push(c);
                        self.state = State::Punct;
                    }
                    Some(c) if c == '\'' || c == '"' => self.state = State::Quote(c),
                    Some(c) => {
                        self.note_expansion(c, false);
                        token.push(c);
                        self.state = State::Word;
                    }
                },
                State::Quote(q) => {
                    quoted = true;
                    match next {
                        None => return Err("No closing quotation".into()),
                        Some(c) if c == q => self.state = State::Word,
                        Some('\\') if q == '"' => {
                            escaped = State::Quote(q);
                            self.state = State::Escape('\\');
                        }
                        Some(c) => {
                            self.note_expansion(c, q == '\'');
                            token.push(c);
                        }
                    }
                }
                State::Escape(e) => {
                    let Some(c) = next else {
                        return Err("No escaped character".into());
                    };
                    if let State::Quote(q) = escaped
                        && c != e
                        && c != q
                        && !matches!(c, '$' | '`')
                    {
                        token.push(e);
                    }
                    token.push(c);
                    self.state = escaped;
                }
                State::Word | State::Punct => match next {
                    None => {
                        self.state = State::Eof;
                        break;
                    }
                    Some(c) if is_space(c) => {
                        self.state = State::Space;
                        if !token.is_empty() || quoted {
                            break;
                        }
                    }
                    Some(c) if self.state == State::Punct => {
                        if is_punct(c) {
                            token.push(c);
                        } else {
                            self.pushback.push(c);
                            self.state = State::Space;
                            break;
                        }
                    }
                    Some(c) if c == '\'' || c == '"' => self.state = State::Quote(c),
                    Some('\\') => {
                        escaped = State::Word;
                        self.state = State::Escape('\\');
                    }
                    Some(c) if !is_punct(c) => {
                        self.note_expansion(c, false);
                        token.push(c);
                    }
                    Some(c) => {
                        self.pushback.push(c);
                        self.state = State::Space;
                        if !token.is_empty() || quoted {
                            break;
                        }
                    }
                },
            }
        }
        Ok((quoted || !token.is_empty()).then_some(Word {
            text: token,
            substitutes: self.substitutes,
        }))
    }
}

pub(super) fn expansion_start(c: char, next: Option<char>) -> bool {
    c == '`'
        || c == '$' && next.is_some_and(|n| n.is_ascii_alphanumeric() || "_{(*@#?$!-".contains(n))
}

pub fn body_file_stdin(command: &str) -> Vec<StdinBody> {
    static FEED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?i)(?:--body-file|-F)(?:=|[ \t]+)-[ \t]+<<(-?)[ \t]*(?:'([^'\n]*)'|"([^"\n]*)"|\\?([A-Za-z0-9_.-]+))"#,
        )
        .unwrap_or_else(|e| panic!("{e}"))
    });
    let mut out = Vec::new();
    let mut from = 0;
    while from < command.len() {
        let Some(found) = FEED.captures(&command[from..]) else {
            break;
        };
        let matched = found.get(0).map_or(0, |m| m.end());
        let whole = found.get(0).map_or("", |m| m.as_str());
        let expands = found.get(4).is_some() && !whole.contains('\\');
        let delimiter = (2..=4)
            .find_map(|group| found.get(group))
            .map_or("", |m| m.as_str());
        let strip = found.get(1).is_some_and(|m| m.as_str() == "-");
        let after = from + matched;
        let rest = &command[after..];
        let Some(nl) = rest.find('\n') else {
            break;
        };
        let mut body = Vec::new();
        let mut closed = false;
        let mut used = nl + 1;
        for line in rest[nl + 1..].split('\n') {
            let compare = if strip {
                line.trim_start_matches('\t')
            } else {
                line
            };
            let step = line.len() + 1;
            if compare == delimiter {
                closed = true;
                used += step;
                break;
            }
            body.push(line);
            used += step;
        }
        if !closed || delimiter.is_empty() {
            break;
        }
        let text = body.join("\n");
        let opaque = expands && super::bodies::has_substitution(&text);
        out.push(StdinBody { text, opaque });
        from = (after + used).min(command.len());
    }
    out
}

pub fn segments(command: &str) -> Result<Vec<Vec<Word>>, String> {
    let text = without_comments(command);
    let mut lexer = Lexer {
        chars: text.chars(),
        pushback: Vec::new(),
        state: State::Space,
        substitutes: false,
    };
    let mut tokens = Vec::new();
    while let Some(token) = lexer.read_token()? {
        tokens.push(token);
    }
    tokens.push(Word {
        text: "\n".into(),
        substitutes: false,
    });
    let mut found = Vec::new();
    let mut segment: Vec<Word> = Vec::new();
    for token in tokens {
        if !token.is_empty() && token.chars().all(is_punct) {
            if !segment.is_empty() {
                found.push(std::mem::take(&mut segment));
            }
        } else {
            segment.push(token);
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(command: &str) -> Vec<Vec<String>> {
        segments(command)
            .unwrap_or_else(|e| panic!("{e}"))
            .into_iter()
            .map(|segment| segment.into_iter().map(|word| word.text).collect())
            .collect()
    }

    #[test]
    fn segments_split_at_operators_and_keep_quoted_words_whole() {
        assert_eq!(
            split("a 'b c'&&d \"e\\\"f\" ''|g\n#x\nh # y"),
            [
                vec!["a", "b c"],
                vec!["d", "e\"f", ""],
                vec!["g"],
                vec!["h"]
            ]
        );
        assert_eq!(split("x\\ y \"a\\b\""), [vec!["x y", "a\\b"]]);
        assert_eq!(split("a#b c"), [vec!["a#b", "c"]]);
        assert_eq!(
            segments("echo 'x").err().as_deref(),
            Some("No closing quotation")
        );
        assert_eq!(
            segments("echo x\\").err().as_deref(),
            Some("No escaped character")
        );
    }

    #[test]
    fn heredoc_data_is_dropped_and_substituted_bodies_stay_escaped() {
        assert_eq!(
            resolve_heredocs("cat <<'EOF' > f\nit's\nEOF\nnext"),
            "cat <<'EOF' > f\nnext"
        );
        assert_eq!(
            resolve_heredocs("x \"$(cat <<'EOF'\na \"b\"\nEOF\n)\""),
            "x \"$(cat <<'EOF'\na \\\"b\\\"\nEOF\n)\""
        );
        assert_eq!(
            resolve_heredocs("bash <<'EOF'\ngh issue close 5\nEOF"),
            "bash <<'EOF'\ngh issue close 5\nEOF"
        );
    }

    #[test]
    fn substitution_is_marked_outside_single_quotes_only() {
        let flag = |command: &str, text: &str| {
            segments(command)
                .unwrap_or_else(|e| panic!("{e}"))
                .into_iter()
                .flatten()
                .find(|word| word.text == text)
                .map(|word| word.substitutes)
        };
        assert_eq!(
            flag("gh issue comment 1 --body 'Fixed `foo`'", "Fixed `foo`"),
            Some(false)
        );
        assert_eq!(
            flag(
                "gh issue comment 1 --body \"$(cat dirty.md)\"",
                "$(cat dirty.md)"
            ),
            Some(true)
        );
        assert_eq!(
            flag("gh issue comment 1 --body $(cat dirty.md)", "$"),
            Some(true)
        );
        assert_eq!(
            flag("gh issue comment 1 --body `cat dirty.md`", "`cat"),
            Some(true)
        );
    }

    #[test]
    fn an_expanding_body_file_heredoc_with_substitution_is_opaque() {
        let quoted = body_file_stdin("gh issue comment 9 --body-file - <<'EOF'\nCheck `x`.\nEOF\n");
        assert_eq!(quoted.len(), 1);
        assert!(!quoted[0].opaque);
        assert_eq!(quoted[0].text, "Check `x`.");
        let expanding =
            body_file_stdin("gh issue comment 9 --body-file - <<EOF\n$(cat dirty.md)\nEOF\n");
        assert!(expanding[0].opaque);
        let clean = body_file_stdin("gh issue comment 9 --body-file - <<EOF\nAll clean.\nEOF\n");
        assert!(!clean[0].opaque);
        assert_eq!(clean[0].text, "All clean.");
    }
}
