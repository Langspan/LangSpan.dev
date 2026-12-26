use crate::process::markers;

use super::git_commands::{
    Command, Lexer, MAX_GIT_COMMAND_BYTES, MAX_NESTING, Word, command_words, subcommand,
};

const SKIPS: &str = "Leave out `--no-verify`. It skips the checks of a push.";
const SETTINGS: &str = "Leave out what changes the settings or the environment that Git's check of a push runs from. Those are `core.hooksPath`, `hook.…`, `GIT_CONFIG…`, `HOME`, `env -i` and `sudo`.";
const JJ: &str =
    "Use `git push`, as in `git push origin BRANCH`. `jj git push` skips the checks of a push.";
const PLUMBING: &str = "Use `git push`. `git send-pack` and `git http-push` send commits without the checks of a push.";
const MANY: &str = "Name the branch to push, as in `git push origin BRANCH`. `--all`, `--branches` and `--mirror` push every branch, other sessions' too.";
const OPTIONS: &str = "Write each word of this `git push` out, put an expansion after `--` as in `git push -- origin \"$BRANCH\"`, or use `git push origin HEAD` for the current branch. An expansion (`$`, a backquote, an unquoted glob, or input from `xargs`) may be an option such as `--no-verify`.";
const ALIAS: &str =
    "Run `git push` as a command of its own. This line defines a shell alias for `git` beside it.";
const UNREADABLE: &str =
    "Simplify this line. LangSpan cannot read it, and it names a way round Git's check of a push.";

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
    pub(crate) round: Option<&'static str>,
    pub(crate) other_git: bool,
    pub(crate) dirs: Vec<Option<String>>,
    settings: bool,
}

pub(crate) fn push_text(command: &str) -> PushText {
    let mut found = PushText::default();
    if may_push(command) {
        found.read(command, 0, false);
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
        || markers().any(|name| is_marker(&text, name))
}

fn is_marker(text: &str, name: &str) -> bool {
    text.split('=').next().unwrap_or_default() == name.to_ascii_lowercase()
}

fn clears(words: &[Word]) -> bool {
    let is = |names: &[&str]| words.iter().any(|word| names.contains(&name(word)));
    let options = ["-", "-i", "-u", "--ignore-env", "--unset"];
    let option = |word: &Word| {
        let text = word.text.as_str();
        options
            .iter()
            .any(|option| text == *option || option.len() > 1 && text.starts_with(option))
    };
    let clearing = |word: &Word| word.text.starts_with("-c") || word.text.starts_with("-lc");
    is(&["sudo", "doas", "su"])
        || is(&["env"]) && words.iter().any(option)
        || is(&["exec"]) && words.iter().any(clearing)
}

fn finds_another_git(words: &[Word]) -> bool {
    let text = |word: &Word| word.text.to_ascii_lowercase();
    let by_path = |word: &Word| {
        word.text.contains('/') && (is_git(word) || PUSH_PROGRAMS.contains(&name(word)))
    };
    words.iter().any(|word| {
        by_path(word) || name(word) == "xcrun" || {
            let text = text(word);
            text == "path" || text.starts_with("path=") || text.starts_with("path+=")
        }
    }) || words.windows(2).any(|pair| {
        matches!(pair, [command, option] if command.text == "command" && option.text.starts_with("-p"))
    })
}

fn forgets_the_default(words: &[Word]) -> bool {
    let has = |names: &[&str]| words.iter().any(|word| names.contains(&word.text.as_str()));
    let head = |word: &Word| word.text.contains("refs/remotes/") && word.text.ends_with("/HEAD");
    let drops = has(&["-d", "--delete", "update-ref", "rm", "mv"]);
    drops && (has(&["set-head"]) || words.iter().any(head))
}

fn inline_code(words: &[Word]) -> bool {
    let languages = [
        "python",
        "perl",
        "node",
        "ruby",
        "osascript",
        "php",
        "deno",
        "bun",
    ];
    let runs = words.iter().any(|word| {
        languages
            .iter()
            .any(|language| name(word).starts_with(language))
    });
    let code = |word: &Word| {
        let option = word.text.as_str();
        option == "eval" || option == "--eval" || {
            option.starts_with('-') && !option.starts_with("--") && option.contains(['c', 'e', 'r'])
        }
    };
    runs && words.iter().any(code)
}

fn is_git(word: &Word) -> bool {
    matches!(name(word), "git" | "git.exe")
}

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
    fn read(&mut self, text: &str, nesting: usize, shell_input: bool) {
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
        let reads_input = shell_input
            || into_a_shell
            || commands
                .iter()
                .flat_map(|c| &c.substituted)
                .any(|(op, sub)| {
                    *op == '>'
                        && Lexer::new(sub)
                            .segments()
                            .is_ok_and(|parts| parts.iter().any(|words| runs_text(words)))
                });
        for command in &commands {
            for (op, sub) in &command.substituted {
                self.read(sub, nesting + 1, *op == '<' && runs_text(&command.words));
            }
            let script = reads_input
                && command.input.is_some()
                && (shell_input || !note(command, &commands));
            self.command(command, into_a_shell, script, nesting);
        }
    }

    fn command(&mut self, command: &Command, into_a_shell: bool, script: bool, nesting: usize) {
        let words = command.words.as_slice();
        let printed = matches!(words.first().map(name), Some("echo" | "printf"));
        let pushes = words.iter().any(|word| word.text == "push");
        let program = words.len() - command_words(words).len();
        let direct = |at: &usize| {
            words
                .get(*at)
                .is_some_and(|word| PUSH_PROGRAMS.contains(&name(word)))
        };
        let git = words
            .iter()
            .position(is_git)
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
        let kept = |word: &Word| word.text == "HOME" || sets_variable(&word.text);
        self.settings |= unset && words.iter().any(kept) || forgets_the_default(words);
        self.other_git |= !printed && finds_another_git(words);
        let run = words.iter().find(|word| !word.text.starts_with('-'));
        if matches!(run.map(name), Some("cd" | "pushd" | "chdir")) {
            let to = words
                .iter()
                .filter(|word| !word.text.starts_with("--"))
                .skip_while(|word| run != Some(word))
                .nth(1);
            self.dirs.push(to.and_then(directory));
        }
        let text = joined(words);
        if inline_code(words) && may_push(&text) && skips(&text) {
            self.pushes = true;
            self.refuse(true, SKIPS);
        }
        if (into_a_shell || script) && (git.is_none() || printed) {
            let arguments = if into_a_shell {
                joined(words.get(1..).unwrap_or_default())
            } else {
                String::new()
            };
            let input = command
                .input
                .as_deref()
                .filter(|_| script)
                .unwrap_or_default();
            for text in [arguments.as_str(), input] {
                if may_push(text) {
                    self.read(text, nesting + 1, false);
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
            self.refuse(before.iter().any(|word| name(word) == "jj"), JJ);
            self.refuse(matches!(sub, Some("send-pack" | "http-push")), PLUMBING);
            self.refuse(has(skips), SKIPS);
            self.refuse(has(sets) || clears(before), SETTINGS);
            self.refuse(has(many), MANY);
            self.refuse(from_input || unreadable(rest), OPTIONS);
            self.goes_to(rest, words);
        } else if sets_up {
            let text = joined(rest);
            self.pushes |= text.contains("push");
            self.refuse(skips(&text) && text.contains("push"), SKIPS);
            self.refuse(text.contains("send-pack"), PLUMBING);
            self.refuse(has(sets), SETTINGS);
            self.refuse(may_push(&text) && unreadable(rest), OPTIONS);
            if may_push(&text) {
                self.read(&text, nesting + 1, false);
            }
        }
    }

    fn goes_to(&mut self, rest: &[Word], words: &[Word]) {
        let after = |pair: &[Word]| match pair {
            [option, dir] if option.text == "-C" => Some(directory(dir)),
            _ => None,
        };
        self.dirs.extend(rest.windows(2).filter_map(after));
        let elsewhere = |word: &Word| {
            [
                "--git-dir",
                "--work-tree",
                "GIT_DIR=",
                "GIT_WORK_TREE=",
                "GIT_COMMON_DIR=",
            ]
            .iter()
            .any(|start| word.text.starts_with(start))
        };
        if words.iter().any(elsewhere) {
            self.dirs.push(None);
        }
    }

    fn refuse(&mut self, refused: bool, why: &'static str) {
        if refused {
            self.round.get_or_insert(why);
        }
    }
}

fn directory(word: &Word) -> Option<String> {
    word.literal().map(str::to_owned)
}

fn runs_text(words: &[Word]) -> bool {
    words.iter().any(|word| RUN_TEXT.contains(&name(word)))
}

fn note(command: &Command, commands: &[Command]) -> bool {
    let ([cat], [target]) = (command.words.as_slice(), command.writes.as_slice()) else {
        return false;
    };
    if cat.literal() != Some("cat")
        || command.other_io
        || target.expanded
        || !(target.text.ends_with(".md") || target.text.ends_with(".txt"))
    {
        return false;
    }
    let file = name(target);
    let names = |text: &str| text.contains(file) || text.contains(['*', '?', '[', '{', '$', '`']);
    let mentions = |word: &Word| word.expanded || names(&word.text);
    !commands.iter().any(|other| {
        let mut words = other.words.iter().chain(&other.reads);
        other.substituted.iter().any(|(_, sub)| sub.contains(file))
            || !std::ptr::eq(other, command)
                && (words.any(mentions)
                    || other.writes.iter().any(mentions)
                    || other.input.as_deref().is_some_and(names))
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "../../tests/properties/shell.rs"]
mod properties;
