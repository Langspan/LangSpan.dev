#[derive(Clone, Debug, Default, PartialEq)]
pub struct Word {
    pub text: String,
    pub unread: bool,
}

#[derive(Debug, Default)]
pub struct Command {
    pub words: Vec<Word>,
    pub stdin: Option<Word>,
    pipeline: usize,
}

struct Heredoc {
    command: usize,
    delimiter: String,
    strip_tabs: bool,
    expands: bool,
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
    commands: Vec<Command>,
    pipeline: usize,
}

pub fn commands(text: &str) -> Result<Vec<Command>, String> {
    let mut reader = Reader::new(text);
    reader.list(None)?;
    reader.commands.retain(|command| !command.words.is_empty());
    Ok(reader.commands)
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Reader<'a> {
        Reader {
            text,
            at: 0,
            commands: Vec::new(),
            pipeline: 0,
        }
    }

    fn pipeline_names(&self, command: usize, programs: &crate::py::Re) -> bool {
        let pipeline = self.commands[command].pipeline;
        self.commands
            .iter()
            .filter(|command| command.pipeline == pipeline)
            .flat_map(|command| &command.words)
            .any(|word| programs.is_match(&word.text))
    }

    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn next(&mut self) -> Option<char> {
        let c = self.rest().chars().next()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn take(&mut self, prefix: &str) -> bool {
        let found = self.rest().starts_with(prefix);
        if found {
            self.at += prefix.len();
        }
        found
    }

    fn open(&mut self) -> usize {
        self.commands.push(Command {
            pipeline: self.pipeline,
            ..Command::default()
        });
        self.commands.len() - 1
    }

    fn list(&mut self, end: Option<char>) -> Result<(), String> {
        let (nested, mut piped) = (end.is_some(), false);
        if !nested {
            self.pipeline = self.commands.len();
        }
        let mut current = self.open();
        let mut heredocs = Vec::new();
        loop {
            if self.take("\\\n") {
                continue;
            }
            if self.rest().starts_with("&>") {
                self.at += 1;
            }
            let Some(c) = self.rest().chars().next() else {
                return match end {
                    None => Ok(()),
                    Some(end) => Err(format!("no closing {end}")),
                };
            };
            match c {
                ' ' | '\t' | '\r' => self.at += 1,
                '#' => self.at += self.rest().find('\n').unwrap_or(self.rest().len()),
                _ if Some(c) == end => {
                    self.at += 1;
                    return Ok(());
                }
                '\n' => {
                    self.at += 1;
                    for heredoc in std::mem::take(&mut heredocs) {
                        self.heredoc(&heredoc)?;
                    }
                    piped = false;
                    if !nested {
                        self.pipeline = self.commands.len();
                    }
                    current = self.open();
                }
                '(' => {
                    self.at += 1;
                    self.list(Some(')'))?;
                    current = self.open();
                }
                ')' | ';' | '|' | '&' => {
                    self.at += 1;
                    piped |= c == '|' && !self.take("|");
                    if !nested && !piped {
                        self.pipeline = self.commands.len();
                    }
                    current = self.open();
                }
                '<' | '>' => self.redirect(current, end, &mut heredocs)?,
                _ => {
                    let word = self.word(end)?;
                    self.commands[current].words.push(word);
                }
            }
        }
    }

    fn redirect(
        &mut self,
        command: usize,
        end: Option<char>,
        heredocs: &mut Vec<Heredoc>,
    ) -> Result<(), String> {
        let here = self.take("<<<");
        let heredoc = !here && self.take("<<");
        let strip_tabs = heredoc && self.take("-");
        while !here && !heredoc && (self.take("<") || self.take(">") || self.take("&")) {}
        while self.take(" ") || self.take("\t") {}
        if self.rest().starts_with('(') {
            return Ok(());
        }
        let start = self.at;
        let word = self.word(end)?;
        if here {
            self.commands[command].stdin = Some(word);
        } else if heredoc {
            heredocs.push(Heredoc {
                command,
                delimiter: word.text,
                strip_tabs,
                expands: !self.text[start..self.at].contains(['\'', '"', '\\']),
            });
        }
        Ok(())
    }

    fn heredoc(&mut self, heredoc: &Heredoc) -> Result<(), String> {
        let mut lines = Vec::new();
        loop {
            if self.rest().is_empty() {
                return Err(format!("heredoc without its {}", heredoc.delimiter));
            }
            let line = self.rest().split('\n').next().unwrap_or_default();
            let kept = match heredoc.strip_tabs {
                true => line.trim_start_matches('\t'),
                false => line,
            };
            let last = kept == heredoc.delimiter;
            if !last {
                lines.push(kept.to_string());
            }
            self.at = (self.at + line.len() + 1).min(self.text.len());
            if last {
                break;
            }
        }
        let body = lines.join("\n");
        let shell =
            crate::re!(r"^(?:.*/)?(?:(?:ba|z|da|k|fi)?sh|ssh|eval|source|\.|xargs|\$\{?SHELL\}?)$");
        let script = crate::re!(r"^(?:.*/)?(?:python[\d.]*|perl|ruby|node)$");
        let strict = self.pipeline_names(heredoc.command, shell);
        if strict || self.pipeline_names(heredoc.command, script) {
            match commands(&body) {
                Ok(inner) => self.commands.extend(inner),
                Err(e) if strict || crate::re!(r"\bgh\b").is_match(&body) => return Err(e),
                Err(_) => {}
            }
        }
        let mut word = Word::default();
        if heredoc.expands {
            let mut inner = Reader::new(&body);
            inner.quoted(&mut word, None)?;
            self.commands.extend(inner.commands);
        } else {
            word.text = body;
        }
        self.commands[heredoc.command].stdin = Some(word);
        Ok(())
    }

    fn word(&mut self, end: Option<char>) -> Result<Word, String> {
        let mut word = Word::default();
        while let Some(c) = self.rest().chars().next() {
            if " \t\r\n();<>|&".contains(c) || Some(c) == end {
                break;
            }
            self.at += c.len_utf8();
            match c {
                '\'' => {
                    let inner = self.rest().split_once('\'');
                    let inner = inner.ok_or("no closing quotation")?.0.to_string();
                    self.at += inner.len() + 1;
                    word.text.push_str(&inner);
                }
                '"' => self.quoted(&mut word, Some('"'))?,
                '\\' => match self.next() {
                    None => return Err("no escaped character".into()),
                    Some('\n') => {}
                    Some(c) => word.text.push(c),
                },
                '$' if self.take("'") => loop {
                    match self.next().ok_or("no closing quotation")? {
                        '\'' => break,
                        '\\' => match self.next().ok_or("no escaped character")? {
                            'n' => word.text.push('\n'),
                            't' => word.text.push('\t'),
                            c if "\\'\"".contains(c) => word.text.push(c),
                            _ => word.unread = true,
                        },
                        c => word.text.push(c),
                    }
                },
                '$' | '`' => self.expansion(c, &mut word)?,
                c => word.text.push(c),
            }
        }
        Ok(word)
    }

    fn quoted(&mut self, word: &mut Word, end: Option<char>) -> Result<(), String> {
        while let Some(c) = self.next() {
            match c {
                _ if Some(c) == end => return Ok(()),
                '\\' => match self.next() {
                    Some('\n') => {}
                    Some(c) if "$`\\".contains(c) || Some(c) == end => word.text.push(c),
                    c => {
                        word.text.push('\\');
                        word.text.extend(c);
                    }
                },
                '$' | '`' => self.expansion(c, word)?,
                c => word.text.push(c),
            }
        }
        end.map_or(Ok(()), |_| Err("no closing quotation".into()))
    }

    fn expansion(&mut self, c: char, word: &mut Word) -> Result<(), String> {
        let first = self.commands.len();
        let end = match c {
            '`' => '`',
            _ if self.take("(") => ')',
            _ => {
                word.unread |= self
                    .rest()
                    .starts_with(|n: char| n.is_ascii_alphanumeric() || "_{*@#?$!-".contains(n));
                word.text.push('$');
                return Ok(());
            }
        };
        self.list(Some(end))?;
        let mut inside = self.commands[first..]
            .iter()
            .filter(|command| !command.words.is_empty());
        let shown = match (inside.next(), inside.next()) {
            (Some(only), None) if only.words.len() == 1 && only.words[0].text == "cat" => {
                only.stdin.clone()
            }
            _ => None,
        };
        let shown = shown.unwrap_or(Word {
            text: "$".into(),
            unread: true,
        });
        word.text.push_str(&shown.text);
        word.unread |= shown.unread;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(text: &str) -> Vec<Vec<String>> {
        commands(text)
            .unwrap_or_else(|e| panic!("{text}: {e}"))
            .into_iter()
            .map(|command| command.words.into_iter().map(|word| word.text).collect())
            .collect()
    }

    #[test]
    fn commands_split_at_operators_and_quoted_words_stay_whole() {
        assert_eq!(
            split("a 'b c'&&d \"e\\\"f\" ''|g\n#x\nh # y"),
            [
                vec!["a", "b c"],
                vec!["d", "e\"f", ""],
                vec!["g"],
                vec!["h"]
            ]
        );
        assert_eq!(split("x\\ y \"a\\b\" c#d"), [vec!["x y", "a\\b", "c#d"]]);
        assert_eq!(split("a > f b 2>&1 c &> g d"), [["a", "b", "2", "c", "d"]]);
        assert_eq!(split("( a; b )\nc"), [["a"], ["b"], ["c"]]);
        for text in ["echo 'x", "echo x\\", "x $(y", "x <<EOF\ny"] {
            assert!(commands(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_heredoc_is_the_input_of_its_command_and_runs_only_in_a_shell() {
        let found = commands("cat <<'EOF' > f\nit's `x`\nEOF\nnext").unwrap();
        let input = found[0].stdin.clone().unwrap();
        assert_eq!((input.text.as_str(), input.unread), ("it's `x`", false));
        assert_eq!(found[1].words[0].text, "next");
        assert!(split("cat <<'EOF' \\\n | bash\na b\nEOF").contains(&vec!["a".into(), "b".into()]));
        assert!(split("cat <<EOF\n$(a b)\nEOF").contains(&vec!["a".into(), "b".into()]));
        assert!(split("x=\"$(a \"b\")\"").contains(&vec!["a".into(), "b".into()]));
    }

    #[test]
    fn a_word_is_unread_when_the_shell_fills_it_in() {
        for (text, wanted, unread) in [
            ("x 'a `b` $C'", "a `b` $C", false),
            ("x \"cost $\"", "cost $", false),
            ("x \\$B", "$B", false),
            (
                "x \"$(cat <<'EOF'\na \"b\" $c\nEOF\n)\"",
                "a \"b\" $c",
                false,
            ),
            ("x \"$(cat <<EOF\na $c\nEOF\n)\"", "a $c", true),
            ("x -b\"$(cat f)\"", "-b$", true),
            ("x `cat f`", "$", true),
            ("x \"$1\"", "$1", true),
            ("x $'a\\'b\\tc'", "a'b\tc", false),
            ("x $'a\\x20b'", "a20b", true),
        ] {
            let found = commands(text).unwrap_or_else(|e| panic!("{text}: {e}"));
            let command = found.iter().find(|c| c.words[0].text == "x").unwrap();
            let word = &command.words[1];
            assert_eq!(
                (word.text.as_str(), word.unread),
                (wanted, unread),
                "{text}"
            );
        }
    }
}
