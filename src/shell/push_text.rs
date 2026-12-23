//! What the text of a command is read for beside Git's own `pre-push` hook
//! (ADR 0007): the ways a push gets round that hook, and whether a line
//! pushes at all, so that a missing hook is noticed. Where a push goes is
//! never read here.

use super::git_commands::{
    Command, Lexer, MAX_GIT_COMMAND_BYTES, MAX_NESTING, Word, command_words, subcommand,
};

const SKIPS: &str = "`--no-verify` skips the checks of a push; leave it out";
const SETTINGS: &str = "it changes the settings or the environment that Git's check of a push runs from (`core.hooksPath`, `hook.…`, `GIT_CONFIG…`, `HOME`, `env -i`, `sudo`); leave that out";
const PLUMBING: &str =
    "`git send-pack` and `git http-push` send commits without the checks of a push; use `git push`";
const MANY: &str = "`--all`, `--branches` and `--mirror` push every branch, other sessions' too; name the branch to push, as in `git push origin BRANCH`";
const OPTIONS: &str = "a word of this `git push` holds an expansion (`$`, a backquote, an unquoted glob, or input from `xargs`) that may be an option such as `--no-verify`; write it out, put it after `--` as in `git push -- origin \"$BRANCH\"`, or use `git push origin HEAD` for the current branch";
const ALIAS: &str =
    "it defines a shell alias for `git` beside a push; run `git push` as a command of its own";
const BY_PATH: &str =
    "it names Git by a path, and another version may skip the check of a push; call it as `git`";
const UNREADABLE: &str =
    "LangSpan cannot read this line, and it names a way round Git's check of a push; simplify it";

const RUN_TEXT: &[&str] = &[
    "sh", "ash", "bash", "dash", "zsh", "ksh", "mksh", "fish", "eval", "env", "su", "trap", "watch",
];
const PUSH_PROGRAMS: &[&str] = &["git-push", "git-send-pack", "git-http-push"];
const RUN_BY_GIT: &[&str] = &[
    "config",
    "submodule",
    "rebase",
    "bisect",
    "difftool",
    "filter-branch",
];

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PushText {
    pub(crate) pushes: bool,
    /// Why the line gets round Git's hook, when it does.
    pub(crate) round: Option<&'static str>,
    /// The settings that run the hook are changed beside a push.
    settings: bool,
}

pub(crate) fn push_text(command: &str) -> PushText {
    let mut found = PushText::default();
    if may_push(command) {
        found.read(command, 0);
    }
    found.refuse(found.pushes && found.settings, SETTINGS);
    found
}

fn may_push(command: &str) -> bool {
    let plain = unquoted(command).to_ascii_lowercase();
    plain.contains("git")
        && ["push", "send-pack", "hook.langspan"]
            .iter()
            .any(|word| plain.contains(word))
}

fn unquoted(text: &str) -> String {
    text.replace("\\\n", "").replace(['"', '\'', '\\'], "")
}

fn skips(text: &str) -> bool {
    text.contains("--no-veri")
}

fn sets(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let anywhere = [
        "core.hookspath",
        "hook.langspan",
        "hook.pre-push",
        "include.path",
        "includeif.",
        "langspan.defaultbranchpush",
    ];
    anywhere.iter().any(|name| text.contains(name)) || sets_variable(&text)
}

fn sets_variable(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let variables = ["home=", "xdg_config_home=", "git_config", "langspan_test_"];
    variables.iter().any(|name| text.starts_with(name))
}

/// `env -i` and `sudo` run what follows without this person's settings.
fn clears(words: &[Word]) -> bool {
    let is = |names: &[&str]| words.iter().any(|word| names.contains(&name(word)));
    let options = ["-", "-i", "-u", "--ignore-env", "--unset"];
    let option = |word: &Word| {
        let text = word.text.as_str();
        options
            .iter()
            .any(|option| text == *option || option.len() > 1 && text.starts_with(option))
    };
    is(&["sudo", "doas", "su"]) || is(&["env"]) && words.iter().any(option)
}

/// Whether an expansion stands where Git takes options: anywhere before `--`
/// but for the directory of `-C`.
fn unreadable(rest: &[Word]) -> bool {
    let mut before = "";
    for word in rest {
        match word.text.as_str() {
            "--" => return false,
            _ if word.expanded && before != "-C" => return true,
            text => before = text,
        }
    }
    false
}

fn many(text: &str) -> bool {
    ["--al", "--br", "--m"]
        .iter()
        .any(|option| text.starts_with(option))
}

fn name(word: &Word) -> &str {
    word.text.rsplit('/').next().unwrap_or_default()
}

fn joined(words: &[Word]) -> String {
    let words: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
    words.join(" ")
}

impl PushText {
    fn read(&mut self, text: &str, nesting: usize) {
        let commands = match Lexer::new(text).commands() {
            Ok(commands) if nesting <= MAX_NESTING && text.len() <= MAX_GIT_COMMAND_BYTES => {
                commands
            }
            _ => {
                self.pushes = true;
                let plain = unquoted(text);
                let round = skips(&plain)
                    || plain.split_whitespace().any(sets)
                    || plain.contains("send-pack");
                return self.refuse(round, UNREADABLE);
            }
        };
        let into_a_shell = commands.iter().any(|command| runs_text(&command.words));
        for command in &commands {
            for text in &command.substituted {
                self.read(text, nesting + 1);
            }
            self.command(command, into_a_shell, nesting);
        }
    }

    fn command(&mut self, command: &Command, into_a_shell: bool, nesting: usize) {
        let words = command.words.as_slice();
        let printed = matches!(words.first().map(name), Some("echo" | "printf"));
        let named = |word: &Word| matches!(name(word), "git" | "git.exe");
        let pushes = words.iter().any(|word| word.text == "push");
        let program = words.len() - command_words(words).len();
        let direct = |at: &usize| {
            words
                .get(*at)
                .is_some_and(|word| PUSH_PROGRAMS.contains(&name(word)))
        };
        let git = words
            .iter()
            .position(named)
            .or(Some(program).filter(direct))
            .or_else(|| words.iter().position(|word| word.expanded && pushes));
        let alias = words.first().is_some_and(|word| word.text == "alias");
        if alias && words.iter().any(|word| word.text.contains("git")) {
            self.pushes = true;
            self.refuse(true, ALIAS);
        }
        match git {
            Some(at) if !printed => self.git(words, at, nesting),
            _ => self.settings |= !printed && words.iter().any(|word| sets_variable(&word.text)),
        }
        let unset = words.first().is_some_and(|word| word.text == "unset");
        self.settings |= unset && words.iter().any(|word| word.text == "HOME");
        if into_a_shell && (git.is_none() || printed) {
            let arguments = joined(words.get(1..).unwrap_or_default());
            let input = command.input.as_deref().unwrap_or_default();
            for text in [arguments.as_str(), input] {
                if may_push(text) {
                    self.read(text, nesting + 1);
                    self.refuse(self.pushes && clears(words), SETTINGS);
                    let expands = words.iter().any(|word| word.expanded);
                    self.refuse(self.pushes && expands && text == arguments, OPTIONS);
                }
            }
        }
    }

    fn git(&mut self, words: &[Word], at: usize, nesting: usize) {
        let (before, rest) = words.split_at(at);
        let rest = rest.get(1..).unwrap_or_default();
        let program = words.get(at).map_or("", |word| word.text.as_str());
        let sub = match words.get(at).map(name) {
            Some(name) if PUSH_PROGRAMS.contains(&name) => name.strip_prefix("git-"),
            _ => subcommand(rest),
        };
        let has = |test: fn(&str) -> bool| words.iter().any(|word| test(&word.text));
        let from_input = before
            .iter()
            .any(|word| matches!(name(word), "xargs" | "parallel"));
        let named = rest.iter().any(|word| word.text == "push");
        let pushes = match sub {
            Some("push" | "send-pack" | "http-push") => true,
            None => named || from_input,
            Some(sub) => {
                let word = rest.iter().find(|word| word.text == sub);
                named && word.is_some_and(|word| word.expanded)
            }
        };
        let sets_up = sub.is_some_and(|sub| RUN_BY_GIT.contains(&sub))
            || has(|text| text.to_ascii_lowercase().starts_with("alias."));
        if pushes {
            self.pushes = true;
            self.refuse(matches!(sub, Some("send-pack" | "http-push")), PLUMBING);
            self.refuse(has(skips), SKIPS);
            self.refuse(has(sets) || clears(before), SETTINGS);
            self.refuse(has(many), MANY);
            self.refuse(from_input || unreadable(rest), OPTIONS);
            self.refuse(program.contains('/'), BY_PATH);
        } else if sets_up {
            let text = joined(rest);
            self.pushes |= text.contains("push");
            self.refuse(skips(&text) && text.contains("push"), SKIPS);
            self.refuse(text.contains("send-pack"), PLUMBING);
            self.refuse(has(sets), SETTINGS);
            self.refuse(may_push(&text) && unreadable(rest), OPTIONS);
            if may_push(&text) {
                self.read(&text, nesting + 1);
            }
        }
    }

    fn refuse(&mut self, refused: bool, why: &'static str) {
        if refused {
            self.round.get_or_insert(why);
        }
    }
}

fn runs_text(words: &[Word]) -> bool {
    words.iter().any(|word| RUN_TEXT.contains(&name(word)))
}

#[cfg(test)]
mod tests;
