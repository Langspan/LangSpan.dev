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
    "stash",
    "switch",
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
    pub(crate) known: Vec<PathBuf>,
    pub(crate) unknown: Vec<PathBuf>,
}

pub(crate) fn written(command: &str, cwd: &Path) -> Written {
    let mut found = Written::default();
    found.read(command, cwd, 0);
    found
}

impl Written {
    fn read(&mut self, command: &str, cwd: &Path, nesting: usize) {
        let short = nesting <= MAX_NESTING && command.len() <= MAX_GIT_COMMAND_BYTES;
        let commands = short.then(|| Lexer::new(command).commands().ok()).flatten();
        let Some(commands) = commands else {
            return self.unknown.push(cwd.into());
        };
        let mut dir = cwd.to_owned();
        for command in &commands {
            for text in &command.substituted {
                self.read(text, &dir, nesting + 1);
            }
            self.at(&command.writes, &dir);
            match command_words(&command.words) {
                [] => {}
                [cd, to @ ..] if ["cd", "pushd"].contains(&cd.text.as_str()) => {
                    match to.last().map(|to| place(to, &dir)) {
                        Some(Some(to)) => dir = to,
                        _ => dir = cwd.into(),
                    }
                }
                [shell, how, text, ..]
                    if ["bash", "sh", "zsh"].contains(&shell.text.as_str())
                        && how.text.starts_with('-')
                        && how.text.ends_with('c')
                        && !text.expanded =>
                {
                    self.read(&text.text, &dir, nesting + 1);
                }
                [git, words @ ..] if git.text == "git" => self.git(words, &dir),
                [program, words @ ..] => self.program(&program.text, words, &dir),
            }
        }
    }

    fn at<'a>(&mut self, words: impl IntoIterator<Item = &'a Word>, dir: &Path) {
        for word in words {
            match place(word, dir) {
                Some(place) => self.known.push(place),
                None => self.unknown.push(dir.into()),
            }
        }
    }

    fn git(&mut self, words: &[Word], dir: &Path) {
        let mut dir = dir.to_owned();
        let mut before = words.iter().take_while(|word| word.text != "commit");
        while before.any(|word| word.text == "-C") {
            let Some(to) = before.next().and_then(|to| place(to, &dir)) else {
                return self.unknown.push(dir);
            };
            dir = to;
        }
        let Some(name) = subcommand(words) else {
            if words.iter().any(|word| {
                word.text.starts_with("--git-dir") || word.text.starts_with("--work-tree")
            }) {
                self.unknown.push(dir);
            }
            return;
        };
        let mut after = words.iter().skip_while(|word| word.text != name).skip(1);
        let lists = after
            .clone()
            .any(|word| GIT_LISTS.contains(&word.text.as_str()));
        let bare = after.next().is_none();
        match name {
            "stash" if lists => {}
            "branch" | "tag" | "remote" | "config" | "worktree" if lists || bare => {}
            "branch" => self.known.push(dir),
            name if GIT_WRITING.contains(&name) => self.known.push(dir),
            name if GIT_LOOKING.contains(&name) => {}
            _ => self.unknown.push(dir),
        }
    }

    fn program(&mut self, name: &str, words: &[Word], dir: &Path) {
        let has = |starts: &[&str]| {
            let mut words = words.iter();
            words.any(|word| starts.iter().any(|start| word.text.starts_with(start)))
        };
        let files = || words.iter().filter(|word| !word.text.starts_with('-'));
        match name {
            "mkdir" | "mv" | "rm" | "rmdir" | "tee" | "touch" => self.at(files(), dir),
            "chmod" | "cp" | "install" | "ln" | "truncate" => self.at(files().next_back(), dir),
            "patch" => self.known.push(dir.into()),
            "sed" if has(&["-i", "--in-place", "-Ei", "-ni"]) => self.at(files().next_back(), dir),
            "find" if has(&["-delete"]) => self.at(files().next(), dir),
            "find" if has(&["-exec", "-ok", "-fprint"]) => self.unknown.push(dir.into()),
            "curl" if has(&["-o", "-O", "--output", "--remote"]) => self.unknown.push(dir.into()),
            "find" | "sed" => {}
            name if LOOKING.contains(&name) => {}
            _ => self.unknown.push(dir.into()),
        }
    }
}

fn place(word: &Word, dir: &Path) -> Option<PathBuf> {
    if !word.expanded {
        return (!word.text.is_empty()).then(|| dir.join(&word.text));
    }
    if let Some(below) = word.text.strip_prefix("~/") {
        return Some(Path::new(&std::env::var_os("HOME")?).join(below));
    }
    let pattern = word.text.contains(['*', '?', '[', '{']) && !word.text.starts_with(['/', '~']);
    pattern.then(|| dir.join(&word.text))
}
