use super::git_commands::{
    Lexer, MAX_GIT_COMMAND_BYTES, MAX_NESTING, Word, command_words, subcommand,
};
use std::path::{Path, PathBuf};

const LOOKING: &[&str] = &[
    "[", "[[", "break", "case", "cat", "column", "comm", "continue", "curl", "cut", "date", "diff",
    "done", "du", "echo", "egrep", "esac", "exit", "export", "false", "fgrep", "fi", "file", "for",
    "gh", "grep", "head", "jq", "langspan", "less", "ls", "nl", "printf", "ps", "pwd", "read",
    "realpath", "rg", "set", "sleep", "sort", "stat", "tail", "test", "tr", "tree", "true", "type",
    "uname", "uniq", "unset", "wait", "wc", "which", "}",
];
const GIT_LOOKING: &[&str] = &[
    "blame",
    "cat-file",
    "check-ignore",
    "describe",
    "diff",
    "fetch",
    "for-each-ref",
    "grep",
    "help",
    "log",
    "ls-files",
    "ls-remote",
    "ls-tree",
    "merge-base",
    "reflog",
    "rev-list",
    "rev-parse",
    "shortlog",
    "show",
    "show-ref",
    "status",
    "version",
];
const GIT_WRITING: &[&str] = &[
    "add",
    "am",
    "apply",
    "cherry-pick",
    "clean",
    "checkout",
    "commit",
    "merge",
    "mv",
    "pull",
    "rebase",
    "reset",
    "restore",
    "revert",
    "rm",
    "switch",
    "update-ref",
];
const GIT_LISTS: &[&str] = &[
    "-l",
    "--list",
    "list",
    "-v",
    "-vv",
    "-a",
    "-r",
    "--all",
    "--show-current",
    "--contains",
    "--merged",
    "--no-merged",
    "--get",
    "--get-all",
    "--get-regexp",
    "get",
    "get-url",
    "show",
];

#[derive(Default)]
pub(crate) struct Written {
    pub(crate) first_cd: Option<PathBuf>,
    pub(crate) known: Vec<PathBuf>,
    pub(crate) unknown: Vec<PathBuf>,
    pub(crate) stashes: Vec<(PathBuf, bool)>,
}

#[derive(Clone)]
struct Here {
    dir: PathBuf,
    is_known: bool,
}

pub(crate) fn written(command: &str, cwd: &Path) -> Written {
    let mut found = Written::default();
    let here = Here {
        dir: cwd.into(),
        is_known: true,
    };
    found.read(command, &here, 0);
    found
}

impl Here {
    fn place(&self, word: &Word) -> Self {
        let place = place(word, &self.dir);
        let is_known = self.is_known || place.is_some() && is_absolute(word);
        Self {
            is_known: is_known && place.is_some(),
            dir: place
                .filter(|_| is_known)
                .unwrap_or_else(|| self.dir.clone()),
        }
    }
}

impl Written {
    fn put(&mut self, here: Here) {
        match here.is_known {
            true => self.known.push(here.dir),
            false => self.unknown.push(here.dir),
        }
    }

    fn read(&mut self, command: &str, cwd: &Here, nesting: usize) {
        let short = nesting <= MAX_NESTING && command.len() <= MAX_GIT_COMMAND_BYTES;
        let commands = short.then(|| Lexer::new(command).commands().ok()).flatten();
        let Some(commands) = commands else {
            return self.unknown.push(cwd.dir.clone());
        };
        let (mut here, mut moved) = (cwd.clone(), false);
        for (index, command) in commands.iter().enumerate() {
            for text in &command.substituted {
                self.read(text, &here, nesting + 1);
            }
            self.at(&command.writes, &here);
            match command_words(&command.words) {
                [] => {}
                [cd, to @ ..] if ["cd", "pushd"].contains(&cd.text.as_str()) => {
                    moved = true;
                    here = match to.last().filter(|to| to.text != "-") {
                        Some(to) => here.place(to),
                        None => Here {
                            is_known: false,
                            ..here
                        },
                    };
                    if nesting == 0 && index == 0 && cd.text == "cd" && here.is_known {
                        self.first_cd = Some(here.dir.clone());
                    }
                }
                [shell, how, text, ..]
                    if ["bash", "sh", "zsh"].contains(&shell.text.as_str())
                        && how.text.starts_with('-')
                        && how.text.ends_with('c')
                        && !text.expanded =>
                {
                    self.read(&text.text, &here, nesting + 1);
                }
                [git, words @ ..] if git.text == "git" => self.git(words, here.clone()),
                [program, words @ ..] => self.program(&program.text, words, &here),
            }
            if moved && command.ends_a_subshell {
                here = Here {
                    is_known: false,
                    ..cwd.clone()
                };
            }
        }
    }

    fn at<'a>(&mut self, words: impl IntoIterator<Item = &'a Word>, here: &Here) {
        for word in words {
            self.put(here.place(word));
        }
    }

    fn git(&mut self, words: &[Word], mut here: Here) {
        let mut before = words.iter().take_while(|word| word.text != "commit");
        while before.any(|word| word.text == "-C") {
            let Some(to) = before.next() else {
                return self.unknown.push(here.dir);
            };
            here = here.place(to);
        }
        let Some(name) = subcommand(words) else {
            if words.iter().any(|word| {
                word.text.starts_with("--git-dir") || word.text.starts_with("--work-tree")
            }) {
                self.unknown.push(here.dir);
            }
            return;
        };
        let after = words.iter().skip_while(|word| word.text != name).skip(1);
        let mut rest = after.clone();
        let lists = rest.any(|word| GIT_LISTS.contains(&word.text.as_str()));
        let first = after.clone().next().map(|word| word.text.as_str());
        match name {
            "stash" if matches!(first, Some("list" | "show")) => {}
            "stash" => self.stashes.push((here.dir, here.is_known)),
            "branch" | "tag" | "remote" | "config" | "worktree" if lists || first.is_none() => {}
            "branch" => self.put(here),
            "symbolic-ref" => {
                let mut args =
                    after.skip_while(|w| matches!(w.literal(), Some("--short" | "--quiet" | "-q")));
                let reads = args
                    .next()
                    .and_then(Word::literal)
                    .is_some_and(|s| !s.starts_with('-'))
                    && args.next().is_none();
                if !reads {
                    self.unknown.push(here.dir);
                }
            }
            "checkout-index" => {
                let to = after
                    .take_while(|w| w.text != "--")
                    .filter_map(|word| {
                        let text = word.text.strip_prefix("--prefix=")?.to_owned();
                        Some(Word { text, ..*word })
                    })
                    .last()
                    .filter(|word| word.literal() != Some(""));
                self.put(to.map_or_else(|| here.clone(), |to| here.place(&to)));
            }
            name if GIT_WRITING.contains(&name) => self.put(here),
            name if GIT_LOOKING.contains(&name) => {}
            _ => self.unknown.push(here.dir),
        }
    }

    fn program(&mut self, name: &str, words: &[Word], here: &Here) {
        let has = |starts: &[&str]| {
            let mut words = words.iter();
            words.any(|word| starts.iter().any(|start| word.text.starts_with(start)))
        };
        let with_a_value: &[&str] = match name {
            "mkdir" => &["-m"],
            "touch" => &["-t", "-d", "-r"],
            _ => &[],
        };
        let mut is_value = false;
        let mut files = words.iter().filter(|word| {
            let is_file = !std::mem::take(&mut is_value) && !word.text.starts_with('-');
            is_value = with_a_value.contains(&word.text.as_str());
            is_file
        });
        match name {
            "mkdir" | "mv" | "rm" | "rmdir" | "tee" | "touch" => self.at(files, here),
            "chmod" | "cp" | "install" | "ln" | "truncate" => self.at(files.last(), here),
            "patch" => self.put(here.clone()),
            "gh" if matches!(words, [pr, how, ..] if pr.text == "pr" && ["checkout", "co"].contains(&how.text.as_str())) =>
            {
                self.put(here.clone());
            }
            "sed" if has(&["-i", "--in-place", "-Ei", "-ni"]) => self.at(files.last(), here),
            "find" if has(&["-delete"]) => self.at(files.next(), here),
            "find" if has(&["-exec", "-ok", "-fprint"]) => self.unknown.push(here.dir.clone()),
            "curl" if has(&["-o", "-O", "--output", "--remote"]) => {
                self.unknown.push(here.dir.clone());
            }
            "find" | "sed" => {}
            name if LOOKING.contains(&name) => {}
            _ => self.unknown.push(here.dir.clone()),
        }
    }
}

fn is_absolute(word: &Word) -> bool {
    word.text.starts_with(if word.expanded { '~' } else { '/' })
}

fn place(word: &Word, dir: &Path) -> Option<PathBuf> {
    if !word.expanded {
        return (!word.text.is_empty()).then(|| dir.join(&word.text));
    }
    if word.text == "~" || word.text.starts_with("~/") {
        let below = word.text.trim_start_matches(['~', '/']);
        return Some(Path::new(&std::env::var_os("HOME")?).join(below));
    }
    let pattern = word.text.contains(['*', '?', '[', '{']) && !word.text.starts_with(['/', '~']);
    pattern.then(|| dir.join(&word.text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(command: &str) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let found = written(command, Path::new("/repo"));
        (found.known, found.unknown)
    }

    #[test]
    fn checkout_index_uses_the_last_prefix() {
        for prefix in ["", "/repo/"] {
            let command =
                format!("git checkout-index -f -a --prefix=/tmp/elsewhere/ --prefix={prefix}");
            assert_eq!(
                places(&command),
                (vec!["/repo".into()], vec![]),
                "{command}"
            );
        }
    }

    #[test]
    fn git_plumbing_that_writes_is_a_write_and_reading_is_not() {
        for (command, place) in [
            ("git update-ref refs/heads/main HEAD~1", "/repo"),
            ("git update-ref -d refs/heads/old", "/repo"),
            ("git -C /other update-ref --stdin", "/other"),
            ("git checkout-index -f -a", "/repo"),
            ("git checkout-index -a --prefix=/away/", "/away/"),
        ] {
            assert_eq!(places(command), (vec![place.into()], vec![]), "{command}");
        }
        let unsure = places("git checkout-index -a --prefix=\"$T/\"");
        assert_eq!(unsure, (vec![], vec!["/repo".into()]));
        for command in [
            "git symbolic-ref --short HEAD",
            "git rev-parse HEAD",
            "git show-ref --heads",
            "git log --grep update-ref",
        ] {
            assert_eq!(places(command), (vec![], vec![]), "{command}");
        }
    }
}
