//! The `git push` in a shell line
//! ([ADR 0007](../../docs/adr/0007-check-evidence-integration-and-landing.md#routing-an-agents-push)).
//!
//! LangSpan does not work out where a push goes: it asks Git, with a dry run
//! of the same push. So only a `git push` run on its own is read. A push
//! together with any other command, behind a prefix such as `env`, or with
//! words a dry run could not repeat exactly or safely, is an error: the
//! hook refuses it with what to run instead.

use super::git_commands::{
    Command, Lexer, MAX_GIT_COMMAND_BYTES, MAX_NESTING, Word, command_words,
};
use std::path::PathBuf;

/// The only options a hooked `git push` may have. None takes a value, so no
/// word of the push can consume one of the dry run's own; anything else is
/// refused, an abbreviation of these too. `-q` is dropped from the dry run,
/// where it would hide the ref list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SafePushFlag {
    SetUpstreamShort,
    SetUpstream,
    VerboseShort,
    Verbose,
    Tags,
    FollowTags,
    NoFollowTags,
    Atomic,
    Progress,
    NoProgress,
}

impl SafePushFlag {
    fn parse(arg: &str) -> Option<Self> {
        Some(match arg {
            "-u" => Self::SetUpstreamShort,
            "--set-upstream" => Self::SetUpstream,
            "-v" => Self::VerboseShort,
            "--verbose" => Self::Verbose,
            "--tags" => Self::Tags,
            "--follow-tags" => Self::FollowTags,
            "--no-follow-tags" => Self::NoFollowTags,
            "--atomic" => Self::Atomic,
            "--progress" => Self::Progress,
            "--no-progress" => Self::NoProgress,
            _ => return None,
        })
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::SetUpstreamShort => "-u",
            Self::SetUpstream => "--set-upstream",
            Self::VerboseShort => "-v",
            Self::Verbose => "--verbose",
            Self::Tags => "--tags",
            Self::FollowTags => "--follow-tags",
            Self::NoFollowTags => "--no-follow-tags",
            Self::Atomic => "--atomic",
            Self::Progress => "--progress",
            Self::NoProgress => "--no-progress",
        }
    }
}

/// One `git push`, as the dry run repeats it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GitPush {
    /// Each `git -C DIR`, joined in order; relative to the call's directory.
    pub(crate) cwd: Option<PathBuf>,
    /// Standalone flags accepted for the dry run (never `-q` or value-taking options).
    pub(crate) flags: Vec<SafePushFlag>,
    /// Remote name or URL, when the push names one.
    pub(crate) repository: Option<String>,
    pub(crate) refspecs: Vec<String>,
    #[cfg(test)]
    pub(crate) args: Vec<String>,
}

impl GitPush {
    pub(crate) fn dry_run_args(&self) -> Vec<&str> {
        let mut args: Vec<&str> = self.flags.iter().map(|flag| flag.as_str()).collect();
        if let Some(repository) = self.repository.as_deref() {
            args.push(repository);
        }
        args.extend(self.refspecs.iter().map(String::as_str));
        args
    }
}

/// Why LangSpan refuses a command with a `git push`, and what to run instead.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Refused(pub(crate) String);

const ALONE: &str = "run `git push` as a command of its own: no `&&`, `;`, `||`, pipe, subshell, `cd` or prefix such as `env`";

/// The `git push` that `command` runs; `None` when it runs none.
pub(crate) fn git_push(command: &str) -> Result<Option<GitPush>, Refused> {
    // Without its line continuations, as Bash reads it: `git pu\⏎sh` pushes.
    let joined = command.replace("\\\n", "");
    if !may_name_a_push(&joined) {
        return Ok(None);
    }
    read(command, &joined, 0)
}

fn may_name_a_push(text: &str) -> bool {
    let plain = unquoted(text);
    let either = |word: &str| text.contains(word) || plain.contains(word);
    either("git")
        && (either("push")
            || either("send-pack")
            || text.to_ascii_lowercase().contains("alias")
            || text.contains(['$', '`']))
}

fn unquoted(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' | '\'' | '\\' => {}
            '$' if matches!(chars.peek(), Some('\'' | '"')) => {}
            c => plain.push(c),
        }
    }
    plain
}

fn read(command: &str, joined: &str, nesting: usize) -> Result<Option<GitPush>, Refused> {
    let refuse = |why: &str| Refused(format!("{why}; {ALONE}"));
    if command.len() > MAX_GIT_COMMAND_BYTES {
        return Err(refuse(
            "this command is longer than LangSpan reads and may push",
        ));
    }
    let mut segments = Lexer::new(command)
        .commands()
        .map_err(|why| refuse(&format!("LangSpan could not read this command ({why})")))?;
    // Issue #610: the shell runs a substitution before the command it is in,
    // so a push there runs before any word below is read. Its text is read
    // as a command of its own, with `g""it` and the like, so the cheap check
    // in `git_push` is not repeated.
    for text in segments.iter().flat_map(|segment| &segment.substituted) {
        if nesting >= MAX_NESTING
            || !matches!(read(text, &text.replace("\\\n", ""), nesting + 1), Ok(None))
        {
            return Err(refuse(
                "this command runs `git` and `push` inside a substitution (`$(…)`, a backquote, `<(…)` or an unquoted heredoc), or in an `eval` or `sh -c` there, which the shell runs before LangSpan could check where it pushes",
            ));
        }
    }
    segments.retain(|segment| !segment.words.is_empty());
    let named = names_a_push_outside_stored_messages(joined, &segments);
    for segment in &segments {
        if let Some(why) = hidden_push(&segment.words, named, nesting) {
            return Err(refuse(why));
        }
    }
    if !segments
        .iter()
        .any(|segment| push_at(command_words(&segment.words)).is_some())
    {
        if segments
            .iter()
            .any(|segment| unread(&segment.words, named, segment.redirected_input))
        {
            return Err(refuse(
                "this command names `git` and `push` in a command that does not read as a Git command (a shell, `xargs` or a substitution, say), so it may push where LangSpan cannot check",
            ));
        }
        return Ok(None);
    }
    let [segment] = segments.as_slice() else {
        return Err(refuse(
            "this command runs `git push` together with another command, so LangSpan cannot check where it pushes",
        ));
    };
    let words = &segment.words;
    if command_words(words).len() != words.len() {
        return Err(refuse(
            "this `git push` runs behind a prefix, which a dry run would not repeat",
        ));
    }
    lone(words)
}

fn is_git(word: &Word) -> bool {
    word.text == "git" || word.text.ends_with("/git")
}

fn names_a_push_outside_stored_messages(joined: &str, segments: &[Command]) -> bool {
    let mut text = joined.to_owned();
    let fed_from_elsewhere =
        |segment: &Command| segment.unseen_input || segment.words.iter().any(|word| word.expanded);
    if !segments
        .iter()
        .any(|segment| fed_from_elsewhere(segment) && runs_its_input(&segment.words))
    {
        for message in segments.iter().flat_map(stored_messages) {
            if let Some(at) = text.find(message) {
                text.replace_range(at..at + message.len(), " ");
            }
        }
    }
    names_a_push(&text) || names_a_push(&unquoted(&text))
}

fn stored_messages(segment: &Command) -> Vec<&str> {
    let words = &segment.words;
    let Some(call) = git_call(words) else {
        return Vec::new();
    };
    let only_directories = call.options.chunks(2).all(|pair| match pair {
        [option, directory] => option.literal() == Some("-C") && !directory.expanded,
        _ => false,
    });
    if !only_directories || !matches!(call.subcommand.literal(), Some("commit" | "tag")) {
        return Vec::new();
    }
    let mut messages = Vec::new();
    let mut args = call.args.iter();
    while let Some(arg) = args.next() {
        let Some(text) = arg.literal() else {
            continue;
        };
        if text == "--" {
            break;
        }
        let value_follows = text == "--message"
            || (text.len() >= 2
                && text.starts_with('-')
                && !text.starts_with("--")
                && text.ends_with('m')
                && text
                    .get(1..)
                    .is_some_and(|flags| flags.bytes().all(|b| b.is_ascii_alphabetic())));
        if value_follows {
            if let Some(message) = args.next().and_then(Word::literal) {
                messages.push(message);
            }
        } else if let Some(message) = text
            .strip_prefix("--message=")
            .or_else(|| text.strip_prefix("-m"))
        {
            messages.push(message);
        } else if matches!(text, "-F" | "--file") {
            if args.next().and_then(Word::literal) == Some("-") {
                messages.extend(segment.quoted_heredocs.iter().map(String::as_str));
            }
        } else if matches!(text, "-F-" | "--file=-") {
            messages.extend(segment.quoted_heredocs.iter().map(String::as_str));
        }
    }
    messages.retain(|message| !message.is_empty());
    messages
}

fn runs_its_input(words: &[Word]) -> bool {
    let [program, args @ ..] = command_words(words) else {
        return false;
    };
    if program.expanded {
        return true;
    }
    let name = program.text.rsplit('/').next().unwrap_or_default();
    let interpreter = INTERPRETERS
        .contains(&name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.'))
        && !(name == "sed" && sed_only_prints_lines(args));
    interpreter || COMMAND_RUNNERS.contains(&name) || name.starts_with('-')
}

/// Whether the words `git` and `push` appear, in `text`.
fn names_a_push(text: &str) -> bool {
    let tokens = || text.split(|c: char| !c.is_ascii_alphanumeric());
    tokens().any(|token| token == "git") && tokens().any(|token| token == "push")
}

const INTERPRETERS: &[&str] = &[
    "sh",
    "ash",
    "bash",
    "dash",
    "zsh",
    "ksh",
    "fish",
    "csh",
    "tcsh",
    "python",
    "perl",
    "ruby",
    "node",
    "php",
    "lua",
    "awk",
    "gawk",
    "sed",
    "osascript",
    "pwsh",
    "powershell",
    "deno",
    "bun",
];

const COMMAND_RUNNERS: &[&str] = &[
    "eval", "source", ".", "builtin", "xargs", "trap", "alias", "ssh", "watch", "parallel", "env",
    "nice", "sudo", "timeout",
];

const INLINE_CODE: &[&str] = &[
    "awk",
    "gawk",
    "sed",
    "osascript",
    "pwsh",
    "powershell",
    "deno",
    "bun",
];

const DATA_ONLY: &[&str] = &[
    "ls", "cat", "wc", "diff", "cmp", "touch", "mkdir", "rmdir", "rm", "cp", "mv", "ln", "head",
    "tail", "less", "more", "file", "stat", "du", "tree", "chmod", "sort", "uniq", "cut", "tee",
    "readlink", "realpath", "basename", "dirname", "cd", "pushd", "which",
];

fn unread(words: &[Word], named: bool, has_input: bool) -> bool {
    let [program, args @ ..] = command_words(words) else {
        return false;
    };
    if program.expanded {
        return named;
    }
    let name = program.text.rsplit('/').next().unwrap_or_default();
    if matches!(name, "git" | "echo" | "printf") {
        return false;
    }
    let interpreter = INTERPRETERS
        .contains(&name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.'))
        && !(name == "sed" && sed_only_prints_lines(args));
    let runner = COMMAND_RUNNERS.contains(&name) || name.starts_with('-');
    if named && has_input && (interpreter || runner) {
        return true;
    }
    if DATA_ONLY.contains(&name) {
        return false;
    }
    let inline_code = interpreter
        && (INLINE_CODE.contains(&name) || args.iter().any(|arg| arg.text.starts_with(['-', '+'])));
    let text_options = matches!(name, "grep" | "rg" | "codex");
    let executable_arg = args.iter().any(|arg| match arg.text.split('=').next() {
        None => false,
        Some(option) => matches!(
            (option, text_options),
            ("-c" | "-e", false) | ("--eval" | "-exec" | "-execdir" | "--pre" | "--exec", _)
        ),
    });
    if !(inline_code || runner || executable_arg) {
        let first_interpreter = args.iter().position(|word| {
            let name = word.text.rsplit('/').next().unwrap_or_default();
            INTERPRETERS.contains(&name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.'))
        });
        let wrapped_interpreter = !text_options
            && first_interpreter
                .and_then(|at| args.get(at..))
                .is_some_and(|rest| unread(rest, named, has_input));
        let expands = named && words.iter().any(|word| word.expanded);
        return (interpreter && expands)
            || wrapped_interpreter
            || (0..args.len()).filter_map(|at| args.get(at..)).any(|rest| {
                push_at(rest).is_some()
                    || (named
                        && rest.first().is_some_and(is_git)
                        && rest.iter().any(|word| word.expanded))
            });
    }
    let texts: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
    names_a_push(&texts.join(" ")) || (named && words.iter().any(|word| word.expanded))
}

fn sed_only_prints_lines(args: &[Word]) -> bool {
    let prints_lines = |script: &str| {
        script.strip_suffix('p').is_some_and(|range| {
            range
                .chars()
                .all(|c| c.is_ascii_digit() || c == ',' || c == '$')
        })
    };
    let mut script = None;
    for word in args {
        match word.literal() {
            Some("-n") => {}
            Some(text) if text.starts_with('-') => return false,
            Some(text) if script.is_none() => script = Some(text),
            Some(_) => {}
            None => return false,
        }
    }
    script.is_some_and(prints_lines)
}

/// Where `push` is in a `git …` command's words, past Git's own options.
fn push_at(words: &[Word]) -> Option<usize> {
    subcommand_at(words).filter(|&at| words.get(at).is_some_and(|word| word.text == "push"))
}

fn subcommand_at(words: &[Word]) -> Option<usize> {
    if !words.first().is_some_and(is_git) {
        return None;
    }
    let mut at = 1;
    while let Some(word) = words.get(at) {
        match word.text.as_str() {
            text if takes_a_value(text) => at += 2,
            text if text.starts_with('-') => at += 1,
            _ => return Some(at),
        }
    }
    None
}

fn takes_a_value(option: &str) -> bool {
    matches!(
        option,
        "-C" | "-c"
            | "--git-dir"
            | "--work-tree"
            | "--namespace"
            | "--config-env"
            | "--super-prefix"
    )
}

struct GitCall<'a> {
    options: &'a [Word],
    subcommand: &'a Word,
    args: &'a [Word],
}

fn git_call(words: &[Word]) -> Option<GitCall<'_>> {
    let (head, rest) = words.split_at_checked(subcommand_at(words)?)?;
    let [subcommand, args @ ..] = rest else {
        return None;
    };
    let [_git, options @ ..] = head else {
        return None;
    };
    Some(GitCall {
        options,
        subcommand,
        args,
    })
}

fn has_word(text: &str, word: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|token| token == word)
}

const CONFIG_PUSH: &str = "this `git` command sets an alias or a command through `-c`, `--config-env` or `GIT_CONFIG_*`, which may push where LangSpan cannot check";
const RUNS_A_COMMAND: &str = "this `git` command runs another command (`submodule foreach`, `rebase --exec`, `bisect run`, `filter-branch` or `difftool --extcmd`) that may push, or whose text LangSpan does not know; quote that command in single quotes so it holds no expansion, and run any push on its own";
const EXPANDED_SUBCOMMAND: &str = "this `git` command's subcommand is an expansion (`$`, a backquote or a substitution) whose value LangSpan does not know, so it may push; write the subcommand out";
const ALIAS_PUSH: &str = "this command defines an alias that runs `git` or a Git alias that may push, which LangSpan cannot follow; run the Git command it stands for";
const PLUMBING_PUSH: &str = "this command pushes with `git send-pack` or `git http-push`, which LangSpan cannot check; use `git push`";
const FILTERS: [&str; 7] = [
    "--env-filter",
    "--tree-filter",
    "--index-filter",
    "--parent-filter",
    "--msg-filter",
    "--commit-filter",
    "--tag-name-filter",
];

fn hidden_push(words: &[Word], named: bool, nesting: usize) -> Option<&'static str> {
    let command = command_words(words);
    let prefix = words.get(..words.len() - command.len()).unwrap_or_default();
    let [program, args @ ..] = command else {
        return None;
    };
    if program.text == "alias" {
        return args
            .iter()
            .any(|arg| {
                arg.expanded
                    || arg
                        .text
                        .split_once('=')
                        .is_some_and(|(_, value)| has_word(&unquoted(value), "git"))
            })
            .then_some(ALIAS_PUSH);
    }
    if matches!(
        program.text.rsplit('/').next(),
        Some("git-send-pack" | "git-http-push")
    ) {
        return Some(PLUMBING_PUSH);
    }
    if !is_git(program) {
        let name = program.text.rsplit('/').next().unwrap_or_default();
        if ["echo", "printf", "grep", "rg"].contains(&name) || DATA_ONLY.contains(&name) {
            return None;
        }
        let mut rest = args;
        while let [word, after @ ..] = rest {
            if is_git(word)
                && let Some(why) = hidden_push(rest, named, nesting)
            {
                return Some(why);
            }
            rest = after;
        }
        return None;
    }
    let call = git_call(command)?;
    if call.subcommand.text == "push" {
        return None;
    }
    if prefix.iter().any(sets_git_config_from_env) {
        return Some(CONFIG_PUSH);
    }
    let mut options = call.options.iter();
    while let Some(option) = options.next() {
        let setting = match option.text.as_str() {
            "-c" => options.next().map(|value| (value, false)),
            "--config-env" => options.next().map(|value| (value, true)),
            text if text.starts_with("--config-env=") => Some((option, true)),
            text if takes_a_value(text) => {
                options.next();
                None
            }
            _ => None,
        };
        if let Some((setting, from_env)) = setting
            && config_may_push(setting, from_env, named)
        {
            return Some(CONFIG_PUSH);
        }
    }
    if call.subcommand.expanded {
        return Some(EXPANDED_SUBCOMMAND);
    }
    let runs = |words: &[Word]| runs_a_push(words, nesting).then_some(RUNS_A_COMMAND);
    let runs_any = |commands: Vec<Word>| {
        commands
            .iter()
            .find_map(|word| runs(std::slice::from_ref(word)))
    };
    let args = call.args;
    match call.subcommand.text.as_str() {
        "send-pack" | "http-push" => Some(PLUMBING_PUSH),
        "submodule" => {
            let foreach: Vec<Word> = args
                .iter()
                .skip_while(|word| word.text != "foreach")
                .skip(1)
                .skip_while(|word| matches!(word.text.as_str(), "--recursive" | "-q" | "--quiet"))
                .cloned()
                .collect();
            runs(&foreach)
        }
        "bisect" => match args {
            [run, command @ ..] if run.text == "run" => runs(command),
            _ => None,
        },
        "rebase" => runs_any(option_commands(args, &["-x", "--exec"], Some("-x"))),
        "difftool" => runs_any(option_commands(args, &["-x", "--extcmd"], Some("-x"))),
        "filter-branch" => runs_any(option_commands(args, &FILTERS, None)),
        "config" => {
            let mut after_key = args
                .iter()
                .skip_while(|word| !word.text.to_ascii_lowercase().starts_with("alias."));
            after_key.next()?;
            after_key
                .any(|word| {
                    let value = unquoted(&word.text);
                    word.expanded || value.starts_with('!') || has_word(&value, "push")
                })
                .then_some(ALIAS_PUSH)
        }
        _ => None,
    }
}

fn sets_git_config_from_env(word: &Word) -> bool {
    let Some((name, value)) = word.text.split_once('=') else {
        return false;
    };
    name.starts_with("GIT_CONFIG")
        && (word.expanded
            || value.to_ascii_lowercase().contains("alias.")
            || has_word(&unquoted(value), "push"))
}

fn config_may_push(setting: &Word, from_env: bool, named: bool) -> bool {
    let text = setting
        .text
        .strip_prefix("--config-env=")
        .unwrap_or(&setting.text);
    let (key, value) = text.split_once('=').unwrap_or((text, ""));
    let alias = key.to_ascii_lowercase().starts_with("alias.");
    let unknown = setting.expanded && (named || !key.contains('.'));
    alias || unknown || (from_env && named) || has_word(&unquoted(value), "push")
}

fn option_commands(args: &[Word], names: &[&str], glued: Option<&str>) -> Vec<Word> {
    let mut found = Vec::new();
    let mut words = args.iter();
    while let Some(word) = words.next() {
        let text = word.text.as_str();
        if names.contains(&text) {
            found.extend(words.next().cloned());
        } else if let Some(value) = names
            .iter()
            .find_map(|name| text.strip_prefix(name)?.strip_prefix('='))
            .or_else(|| {
                glued
                    .and_then(|short| text.strip_prefix(short))
                    .filter(|value| !value.is_empty())
            })
        {
            found.push(Word {
                text: value.to_owned(),
                expanded: word.expanded,
            });
        }
    }
    found
}

fn runs_a_push(words: &[Word], nesting: usize) -> bool {
    if words.is_empty() {
        return false;
    }
    if nesting >= MAX_NESTING || words.iter().any(|word| word.expanded) {
        return true;
    }
    let text = words
        .iter()
        .map(|word| word.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    may_name_a_push(&text) && !matches!(read(&text, &text, nesting + 1), Ok(None))
}

const NAMES: &str = "-u, -q, -v, --tags, --[no-]follow-tags, --atomic, --[no-]progress";

fn lone(words: &[Word]) -> Result<Option<GitPush>, Refused> {
    let Some(at) = push_at(words) else {
        return Ok(None);
    };
    let texts: Vec<&str> = words
        .iter()
        .map(|word| {
            word.literal().ok_or_else(|| {
                Refused("a word of this `git push` holds an expansion (`$`, a backquote or an unquoted glob) whose value LangSpan does not know; write it out".into())
            })
        })
        .collect::<Result<_, _>>()?;
    let mut push = GitPush::default();
    let mut global = texts.iter().take(at).skip(1);
    while let Some(option) = global.next() {
        match *option {
            "-C" => {
                let dir = global
                    .next()
                    .ok_or_else(|| Refused(format!("`git {option}` without its value")))?;
                push.cwd = Some(match push.cwd.take() {
                    Some(cwd) => cwd.join(dir),
                    None => PathBuf::from(dir),
                });
            }
            "--no-pager" | "-P" => {}
            _ => {
                return Err(Refused(format!(
                    "this push has `{option}` before `push`, and LangSpan accepts only `-C` there (a setting such as `-c` changes what its dry run of the push does); set it with `git config`, or leave it out"
                )));
            }
        }
    }
    for &arg in texts.iter().skip(at + 1) {
        if arg.starts_with('-') {
            if matches!(arg, "-q" | "--quiet") {
                continue;
            }
            let Some(flag) = SafePushFlag::parse(arg) else {
                return Err(Refused(format!(
                    "this push has `{arg}`, and LangSpan runs a dry run of every push before it runs, which accepts only remote names, refspecs and the options {NAMES}; run the push without it, name a ref that starts with `-` as `refs/heads/NAME`, and force or delete with a refspec (`+SRC:DST`, `:DST`)"
                )));
            };
            push.flags.push(flag);
        } else if push.repository.is_none() {
            push.repository = Some(arg.to_owned());
        } else {
            push.refspecs.push(arg.to_owned());
        }
    }
    #[cfg(test)]
    {
        push.args = push.dry_run_args().into_iter().map(str::to_owned).collect();
    }
    Ok(Some(push))
}

#[cfg(test)]
#[path = "../../tests/properties/shell.rs"]
mod properties;

#[cfg(test)]
mod tests {
    use super::*;

    fn args(command: &str) -> Vec<String> {
        git_push(command)
            .unwrap()
            .unwrap()
            .dry_run_args()
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn a_long_chain_of_interpreter_words_is_read_once_each() {
        let command = format!("{}x; bash -c 'git push'", "sh ".repeat(40));
        assert!(git_push(&command).is_err(), "{command}");
        let command = format!("{}x # git push", "sh ".repeat(40));
        assert_eq!(git_push(&command), Ok(None), "{command}");
    }

    #[test]
    fn only_a_git_invocation_whose_subcommand_is_push_triggers() {
        let mut wrong = Vec::new();
        for command in [
            "cat git/notes.md push/notes.md",
            "echo \"git push\"",
            "echo 'run git push after review'",
            "printf '%s\\n' 'git push origin trunk'",
            "grep -rn 'git push' docs",
            "git log --grep=push",
            "git log --grep push --oneline",
            "git commit -m 'git push later'",
            "git show HEAD:scripts/push.sh",
            "ls scripts/git-push-notes.md",
            "sh scripts/push-check.sh git",
            "bash scripts/check.sh docs/git-push.md",
            "cargo test --test git_push",
            "cargo nextest run -E 'test(/git_push/)'",
            "cd push && git status",
            "git status; echo push",
            "git fetch origin && echo pushed",
            "git -C push status",
            "git -C x log --grep=push | head",
            "ls git push",
            "cat git push",
            "wc -l git push.md",
            "diff git push",
            "touch git push",
            "mkdir -p git push",
        ] {
            if git_push(command) != Ok(None) {
                wrong.push(format!("triggered: {command}"));
            }
        }
        for command in [
            "git push",
            "git -C x push",
            "git -C x -C y push origin trunk",
            "/usr/bin/git push origin trunk",
        ] {
            if !matches!(git_push(command), Ok(Some(_))) {
                wrong.push(format!("not read as a lone push: {command}"));
            }
        }
        for command in [
            "cd a && git push origin trunk",
            "env X=1 git push",
            "git status; git push",
            "git push | tee log",
            "true && git -c k=v push",
            "git --git-dir=x push",
            "git status && git --git-dir=x push origin trunk",
            "nohup git push",
            "time git push origin trunk",
            "command git push",
            "exec git push",
            "sudo git push",
            "timeout 60 git push",
            "stdbuf -oL git push",
            "xargs git push origin",
            "nice -n 5 git -C x push",
        ] {
            if git_push(command).is_ok() {
                wrong.push(format!("not refused: {command}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn an_interpreter_given_any_option_or_a_code_subcommand_may_push() {
        let allowed: Vec<_> = [
            "node --eval=\"require('child_process').execSync('git push')\"",
            "node --print=\"require('child_process').execSync('git push')\"",
            "fish --command='git push'",
            "php -B 'system(\"git push\");' -R 1",
            "deno eval 'git push'",
            "ruby -e 'system(\"git push\")'",
            "python3 -I -B scripts/push-notes.py --repo git",
            "python3 scripts/trunk-hold.py --log docs/git-push.md",
            "find . --exec=git_push",
            "bun exec 'git push'",
            "nohup bash +c 'git push'",
            "time sh -c 'git push'",
            "stdbuf -oL python3 -c 'import os; os.system(\"git push\")'",
            "git --super-prefix x push",
            "git --super-prefix x/ push origin trunk",
            "true && git --super-prefix x push",
        ]
        .into_iter()
        .filter(|command| git_push(command).is_ok())
        .collect();
        assert!(allowed.is_empty(), "allowed {allowed:#?}");
    }

    #[test]
    fn every_command_trunk_refused_is_still_refused() {
        let allowed: Vec<_> = TRUNK_REFUSED
            .into_iter()
            .filter(|command| git_push(command).is_ok())
            .collect();
        assert!(allowed.is_empty(), "allowed {allowed:#?}");
    }

    const TRUNK_REFUSED: [&str; 114] = [
        "bash -c 'git push origin main'",
        "sh -c \"git push\"",
        "xargs git push origin",
        "echo x | xargs /usr/bin/git push",
        "git status; nice git push origin main",
        "eval 'git push origin main'",
        "sed -n 1,9p src/shell/git_push.rs | sh",
        "sed '1e git push' notes",
        "sed -n 's/x/git push/ep' src/shell/git_push.rs",
        "sed -n -f git_push.sed notes",
        "sed -n -e 1,9p -e 1e src/shell/git_push.rs",
        "sed -n \"$S\" src/shell/git_push.rs",
        "IFS=_; x=git_push; $x",
        "sh -c 'IFS=_; x=git_push; $x'",
        "x=_git; ${x#_} push",
        "echo git_push | tr _ ' ' | sh",
        "sh -c git_push",
        "xargs git_push",
        "find . -exec git_push {} ;",
        "bash -c \"$CMD\" # git push",
        "sh -c '/usr/libexec/git-core/git-push origin main'",
        "xargs /usr/bin/git push",
        "env git push origin main",
        "env GIT_TRACE=1 git push",
        "bash -c 'git.exe push origin main'",
        "sh -c 'git_push.sh; git push'",
        "node --eval=\"require('child_process').execSync('git push')\"",
        "node --print=\"require('child_process').execSync('git push')\"",
        "node -e \"require('child_process').execSync('git push')\"",
        "fish --command='git push'",
        "fish -c 'git push'",
        "php -B 'system(\"git push\");' -R 1",
        "php -r 'system(\"git push\");'",
        "bun -e 'Bun.spawnSync([\"git\", \"push\"])'",
        "ruby -e 'system(\"git push\")'",
        "perl -e 'system(\"git push\")'",
        "perl -E 'system qw(git push)'",
        "python3 -c 'import os; os.system(\"git push\")'",
        "python3 -I -c 'import subprocess; subprocess.run([\"git\", \"push\"])'",
        "python3 - <<EOF\nimport os; os.system('git push')\nEOF",
        "lua -e 'os.execute(\"git push\")'",
        "zsh -lc 'git push'",
        "bash -lc 'git push origin main'",
        "dash -c 'git push'",
        "ksh -c 'git push'",
        "awk 'BEGIN{system(\"git push\")}'",
        "osascript -e 'do shell script \"git push\"'",
        "pwsh -Command 'git push'",
        "nohup git push",
        "time git push origin trunk",
        "command git push",
        "exec git push",
        "sudo git push",
        "timeout 60 git push",
        "stdbuf -oL git push",
        "nice -n 5 git -C x push",
        "watch git push",
        "ssh host git push",
        "parallel git push ::: a",
        "cd a && git push origin trunk",
        "env X=1 git push",
        "git status; git push",
        "git push | tee log",
        "true && git -c k=v push",
        "git --git-dir=x push",
        "(echo 'git push --dry-run') | sh",
        "source <(echo 'git push --dry-run')",
        "builtin eval 'git push --dry-run'",
        "bash +c 'git push'",
        "sh +c 'git push'",
        "zsh +c 'git push'",
        "dash +c 'git push'",
        "ksh +c 'git push'",
        "bash +xc 'git push'",
        "bash +ec 'git push'",
        "bash ''+c 'git push'",
        "bash \\+c 'git push'",
        "env bash +c 'git push'",
        "sudo bash +c 'git push'",
        "python3 +c 'import os; os.system(\"git push\")'",
        "/bin/bash +c 'git push'",
        "bash '-c' 'git push'",
        "bash \"-c\" 'git push'",
        "bash \\-c 'git push'",
        "bash '+c' 'git push'",
        "bash \"+\"c 'git push'",
        "bash -- -c 'git push'",
        "bash -xc 'git push'",
        "sh -ec 'git push'",
        "bash -lxc 'git push'",
        "bash -o errexit -c 'git push'",
        "bash +o errexit -c 'git push'",
        "bash <<< 'git push'",
        "'bash' -c 'git push'",
        "b\\ash -c 'git push'",
        "python3.12 -c 'import os; os.system(\"git push\")'",
        "node -- -e \"require('child_process').execSync('git push')\"",
        "find . '-exec' git push ';'",
        "find . \\-exec git push ';'",
        "xargs -- git push",
        "env -- git push",
        "S=push; bash \"$S\" git",
        "timeout 5 bash +c 'git push'",
        "command bash +c 'git push'",
        "P=push; stdbuf -oL git \"$P\"",
        "P=push; strace git \"$P\"",
        "P=push; setsid git $P",
        "P=push; flock /tmp/l git $P",
        "P=push; caffeinate git $P",
        "P=push; ionice git \"$P\" origin trunk",
        "stdbuf -oL git $(echo push)",
        "strace git `echo push`",
        "stdbuf -oL git $OPT push",
        "P=push; stdbuf git --git-dir \"$G\" \"$P\"",
    ];

    #[test]
    fn parsed_git_push_separates_flags_repository_and_refspecs() {
        let push = git_push("git push -u origin +feat:main --tags :old")
            .unwrap()
            .unwrap();
        assert_eq!(
            push.flags,
            vec![SafePushFlag::SetUpstreamShort, SafePushFlag::Tags]
        );
        assert_eq!(push.repository.as_deref(), Some("origin"));
        assert_eq!(push.refspecs, vec!["+feat:main", ":old"]);
        assert_eq!(
            push.dry_run_args(),
            vec!["-u", "--tags", "origin", "+feat:main", ":old"]
        );
    }

    #[test]
    fn a_lone_push_keeps_its_allowed_words_for_the_dry_run() {
        assert_eq!(args("git push"), Vec::<String>::new());
        assert_eq!(
            args("git push origin 'refs/heads/*:refs/heads/*' +feat:main :old"),
            ["origin", "refs/heads/*:refs/heads/*", "+feat:main", ":old"]
        );
        assert_eq!(
            args("/usr/bin/git push -u --set-upstream origin HEAD 2>&1"),
            ["-u", "--set-upstream", "origin", "HEAD"]
        );
        let every =
            "-v --verbose --tags --follow-tags --no-follow-tags --atomic --progress --no-progress";
        let mut expected: Vec<&str> = every.split(' ').collect();
        expected.push("origin");
        assert_eq!(args(&format!("git push {every} origin")), expected);
        let push = git_push("git -C a -C b --no-pager push").unwrap().unwrap();
        assert_eq!(push.cwd, Some(PathBuf::from("a/b")));
    }

    /// A quiet dry run says nothing about the refs it would update.
    #[test]
    fn quiet_is_dropped() {
        assert_eq!(args("git push -q origin main"), ["origin", "main"]);
        assert_eq!(args("git push origin main --quiet"), ["origin", "main"]);
        for command in [
            "git status",
            "echo push",
            "git commit -m 'then push'",
            "git log --grep push && git status",
        ] {
            assert_eq!(git_push(command), Ok(None), "{command}");
        }
    }

    #[test]
    fn shell_input_and_builtins_that_execute_push_text_are_refused() {
        let allowed: Vec<_> = [
            "(echo 'git push --dry-run') | sh",
            "source <(echo 'git push --dry-run')",
            ". <(echo 'git push --dry-run')",
            "builtin eval 'git push --dry-run'",
        ]
        .into_iter()
        .filter(|command| git_push(command).is_ok())
        .collect();
        assert!(allowed.is_empty(), "allowed {allowed:?}");
    }

    /// Review of PR #576: a backslash-newline right after `git` made an empty
    /// word, so the push was not seen; one after `push` gave the dry run an
    /// empty argument. Bash removes the pair, and so does the lexer.
    #[test]
    fn a_line_continuation_is_removed_as_bash_removes_it() {
        for command in [
            "git \\\npush origin main",
            "git \\\n  push origin main",
            "git push \\\n origin \\\nmain",
            "git pu\\\nsh origin ma\\\nin",
            "git push origin main \\\n",
        ] {
            assert_eq!(args(command), ["origin", "main"], "{command:?}");
        }
    }

    /// Review of PR #576: `git` and `push` in a command the parser does not
    /// read as a Git command are refused, not allowed.
    #[test]
    fn git_and_push_in_a_command_that_is_not_read_as_git_are_refused() {
        for command in [
            "bash -c 'git push origin main'",
            "sh -c \"git push\"",
            "xargs git push origin",
            "echo x | xargs /usr/bin/git push",
            "git status; nice git push origin main",
            "eval 'git push origin main'",
        ] {
            let why = git_push(command).unwrap_err().0;
            assert!(
                why.contains("does not read as a Git command"),
                "{command}: {why}"
            );
        }
        for command in [
            "git commit -m \"$(cat <<'EOF'\nfix: push routing\nEOF\n)\"",
            "git log --grep push && git status",
            "echo pushed by git",
            "gitk --all; pushd x",
        ] {
            assert_eq!(git_push(command), Ok(None), "{command}");
        }
    }

    #[test]
    fn issue_1472_a_message_git_only_stores_does_not_hold_the_rest_of_the_command() {
        for command in [
            "python3 -I - <<'EOF'\nopen('notes.md', 'a').write('x')\nEOF\ngit add notes.md && git commit -q -F - <<'EOF'\nci: dispatch the soak runs\n\nNo git push runs here.\nEOF",
            "cd /x && python3 - <<'EOF'\nopen('a', 'w').write('x')\nEOF\ngit tag -a v1 -m 'git push notes'",
            "python3 - <<'EOF'\nprint(1)\nEOF\ngit -C /x commit --message='git push: why it is refused'",
            "python3 - <<'EOF'\nprint(1)\nEOF\ngit commit -m'git push in a glued message'",
        ] {
            assert_eq!(git_push(command), Ok(None), "{command}");
        }
    }

    #[test]
    fn issue_1472_a_stored_message_never_hides_a_push_elsewhere_in_the_command() {
        for command in [
            "git commit -m 'git push' && bash -c 'git push'",
            "git commit -qm 'notes' && python3 - <<'EOF'\nimport os; os.system('git push')\nEOF",
            "git commit -m 'git_push' && git log -1 --format=%s | tr _ ' ' | sh",
            "git tag -a v1 -m 'git_push' && git tag -l -n v1 | awk '{print $2}' | tr _ ' ' | bash",
            "git -c core.editor=x commit -m 'git push' && python3 - <<'EOF'\nprint(1)\nEOF",
            "git commit -F - <<EOF\ngit push\nEOF\npython3 - <<'P'\nprint(1)\nP",
            "env git commit -m 'git push' && python3 - <<'EOF'\nprint(1)\nEOF",
            "git commit -m \"$M git push\" && python3 - <<'EOF'\nprint(1)\nEOF",
            "git commit -F notes -m 'git push' && python3 - <<'EOF'\nprint(1)\nEOF\ngit push",
            "git commit -qm git_push && sh <(git log -1 --format=%s | tr _ ' ')",
            "git commit -qm '1e git push' && S=$(git log -1 --format=%s) && sed -n \"$S\" notes",
            "git commit -qm git_push; git log -1 --format=%s | tr _ ' ' > f; sh < f",
        ] {
            assert!(git_push(command).is_err(), "not refused: {command}");
        }
    }

    #[test]
    fn issue_1336_sed_printing_lines_of_a_file_named_for_push_runs_no_push() {
        for command in [
            "sed -n 1,400p src/shell/git_push.rs",
            "sed -n '40,$p' src/shell/git_push.rs src/hook/push_route.rs",
            "nl -ba src/shell/git_push.rs | head -400",
            "rg -n 'git_push' src/shell",
            "grep -rn names_a_push src/shell/git_push.rs src/hook/push_route.rs",
            "cat docs/git-push-notes.md",
        ] {
            assert_eq!(git_push(command), Ok(None), "{command}");
        }
        for command in [
            "sed -n 1,9p src/shell/git_push.rs | sh",
            "sed '1e git push' notes",
            "sed -n 's/x/git push/ep' src/shell/git_push.rs",
            "sed -n -f git_push.sed notes",
            "sed -n -e 1,9p -e 1e src/shell/git_push.rs",
            "sed -n \"$S\" src/shell/git_push.rs",
            "IFS=_; x=git_push; $x",
            "sh -c 'IFS=_; x=git_push; $x'",
            "x=_git; ${x#_} push",
            "echo git_push | tr _ ' ' | sh",
            "sh -c git_push",
            "xargs git_push",
            "find . -exec git_push {} ;",
            "bash -c \"$CMD\" # git push",
            "sh -c '/usr/libexec/git-core/git-push origin main'",
            "xargs /usr/bin/git push",
        ] {
            assert!(git_push(command).is_err(), "{command}");
        }
        for command in ["env git push origin main", "env GIT_TRACE=1 git push"] {
            let why = git_push(command).unwrap_err().0;
            assert!(why.contains("command of its own"), "{command}: {why}");
        }
        for command in [
            "bash -c 'git.exe push origin main'",
            "sh -c 'git_push.sh; git push'",
        ] {
            let why = git_push(command).unwrap_err().0;
            assert!(
                why.contains("does not read as a Git command"),
                "{command}: {why}"
            );
        }
    }

    /// Issue #610: a push in a substitution inside a `git …` command's own
    /// words runs before the hook sees it. Each substitution's text is read
    /// as a command of its own.
    #[test]
    fn a_push_hidden_in_a_substitution_is_refused() {
        for command in [
            "$(git push origin main)",
            "git status && echo `git push`",
            "git push origin feat <<EOF\n$(git push origin HEAD:main)\nEOF",
            "git log -1 --format=\"$(git push origin HEAD:main)\"",
            "git log -1 --format=`git push origin HEAD:main`",
            "git log -1 --format=\"`git push origin HEAD:main`\"",
            "git diff <(git push origin HEAD:main)",
            "git diff --output >(git push origin HEAD:main)",
            "git log --format=\"$(echo \"$(git push origin HEAD:main)\")\"",
            "git log --format=\"$(eval 'git push origin HEAD:main')\"",
            "git log --format=\"$(sh -c 'git push origin HEAD:main')\"",
            "git log --format=\"$(bash -c 'git push origin HEAD:main')\"",
            "git log --format=\"$(zsh -c 'git push origin HEAD:main')\"",
            "git log --format=\"$(g\"\"it push origin HEAD:main)\"",
            "git commit -F - <<EOF\n$(git push origin HEAD:main)\nEOF",
            "git commit -F - <<EOF\n`git push origin HEAD:main`\nEOF",
            "git commit -F - <<EOF\ngit log '$(git push origin HEAD:main)'\nEOF",
            "git commit -F - <<EOF\nnote: '`git push origin HEAD:main`'\nEOF",
            "git commit -F - <<EOF\n\"it's\" $'$(git push origin HEAD:main)'\nEOF",
            "git commit -F - <<EOF\n# $(git push origin HEAD:main)\nEOF",
            "git commit -F - <<EOF\n\\\\$(git push origin HEAD:main)\nEOF",
            "git commit -F - <<EOF\n${x:-$(git push origin HEAD:main)}\nEOF",
            "git log --format=\"${x:-$(git push origin HEAD:main)}\"",
            "git log --format=${x:-`git push origin HEAD:main`}",
            "git log --format=`git log --format=\"\\$(git push origin main)\"`",
            "git log --format=`echo \\`git push origin main\\``",
            "git log --format=\"`g\\\"\\\"it push origin main`\"",
            "git commit -F - <<EOF\n`git log --format=\"\\$(git push origin main)\"`\nEOF",
            "git log --format=\"${x:-'`git push origin main`'}\"",
            "git log --format=${x:-\"$(git push origin main)\"}",
        ] {
            let why = git_push(command).unwrap_err().0;
            assert!(why.contains("inside a substitution"), "{command:?}: {why}");
            assert!(why.contains("command of its own"), "{command:?}: {why}");
        }
        for command in [
            "git commit -m \"$(cat <<'EOF'\nfix: refuse a hidden git push\nEOF\n)\"",
            "git commit -F - <<'EOF'\nsee $(git push) in the docs\nEOF",
            "git commit -F - <<EOF\nan escaped \\$(git push) and \\`git push\\` in $USER's note\nEOF",
            "git commit -F - <<EOF\n'unbalanced \"quotes in $HOME: git push\nEOF",
            "git log --format=\"$(git config user.name)\" --grep push",
            "git log --format=${x:-'`git push origin main`'}",
            "git log --format=${x:-'$(git push origin main)'}",
        ] {
            assert_eq!(git_push(command), Ok(None), "{command:?}");
        }
        for command in [
            "git log --format=\"${x/a/'$(git push origin main)'}\"",
            "git log --format=\"${x/'a'/'`git push origin main`'}\"",
        ] {
            let why = git_push(command).unwrap_err().0;
            assert!(why.contains("inside a substitution"), "{command:?}: {why}");
        }
        for command in [
            "echo \"${y:-'}\"'}\"; g\\it push origin HEAD:main; echo '\"' legit #\"",
            "echo \"${x#'}\"'}\"; g\\it push origin HEAD:main; echo '\"' legit #\"",
            "echo \"${x#'}\" ; g\\it push origin HEAD:main ; echo legit \"'}\"",
            "echo \"${y:-\"}\"}\"; g\\it push origin HEAD:main; echo legit #\"",
        ] {
            let why = git_push(command).unwrap_err().0;
            assert!(why.contains("command of its own"), "{command:?}: {why}");
        }
        assert_eq!(
            git_push("git log --format=\"${x#'$(git push)'}\" --grep=y"),
            Ok(None),
            "a pattern's single-quoted text is literal"
        );
        let deep = format!(
            "git log {}git push{}",
            "$(echo ".repeat(MAX_NESTING + 1),
            ")".repeat(MAX_NESTING + 1)
        );
        assert!(git_push(&deep).is_err());
    }

    #[test]
    fn a_push_with_another_command_or_a_prefix_is_refused() {
        for command in [
            "git add -A && git push origin main",
            "git push origin feat && echo done",
            "git push origin main; true",
            "git push || true",
            "git push origin main | tee log",
            "cd sub && git push",
            "(cd sub; git push)",
            "{ git push; }",
            "env GIT_TRACE=1 git push origin main",
            "GIT_DIR=/x git push origin main",
            "if true; then git push origin main; fi",
        ] {
            let why = git_push(command).unwrap_err().0;
            assert!(why.contains("command of its own"), "{command}: {why}");
        }
    }

    /// Review of PR #576: options that took a value or undid the dry run
    /// were refused one by one; now only `ALLOWED` passes, and the refusal
    /// names the word.
    #[test]
    fn every_option_outside_the_allowlist_is_refused_by_name() {
        for (command, word) in [
            ("git push origin main --repo", "--repo"),
            ("git push --repo origin main", "--repo"),
            ("git push --repo=origin main", "--repo=origin"),
            ("git push --no-dry-run origin main", "--no-dry-run"),
            ("git push --no-dry origin main", "--no-dry"),
            ("git push -n origin main", "-n"),
            ("git push --dry-run origin main", "--dry-run"),
            ("git push --no-porcelain origin main", "--no-porcelain"),
            ("git push --qui origin main", "--qui"),
            ("git push -qu origin main", "-qu"),
            ("git push -f origin main", "-f"),
            (
                "git push --force-with-lease origin main",
                "--force-with-lease",
            ),
            ("git push --delete origin main", "--delete"),
            ("git push --prune origin main", "--prune"),
            ("git push --mirror origin", "--mirror"),
            ("git push --all origin", "--all"),
            ("git push origin main -o", "-o"),
            ("git push -o x origin main", "-o"),
            (
                "git push --receive-pack=evil origin main",
                "--receive-pack=evil",
            ),
            ("git push --exec evil origin main", "--exec"),
            ("git push origin -- main", "--"),
            ("git push origin main --", "--"),
            ("git push - main", "-"),
        ] {
            let why = git_push(command).unwrap_err().0;
            assert!(why.contains(&format!("has `{word}`,")), "{command}: {why}");
            assert!(why.contains("--[no-]follow-tags"), "{command}: {why}");
        }
        for (command, word) in [
            ("git -c core.sshCommand=evil push", "-c"),
            ("git -c remote.--dry-run.url=../o.git push", "-c"),
            ("git -c push.default=matching push", "-c"),
            ("git --config-env=a=B push", "--config-env=a=B"),
            (
                "git --git-dir=/x/.git push origin main",
                "--git-dir=/x/.git",
            ),
        ] {
            let why = git_push(command).unwrap_err().0;
            let named = format!("has `{word}` before `push`");
            assert!(why.contains(&named), "{command}: {why}");
        }
        for (command, says) in [
            ("git push origin $BRANCH", "expansion"),
            ("git push \"$(git remote)\" main", "expansion"),
            ("git push 'unterminated", "could not read"),
        ] {
            let why = git_push(command).unwrap_err().0;
            assert!(why.contains(says), "{command}: {why}");
        }
        let long = format!("git push origin {}", "a".repeat(MAX_GIT_COMMAND_BYTES));
        assert!(git_push(&long).unwrap_err().0.contains("longer"));
    }
}

#[cfg(test)]
mod issue_1412 {
    use super::*;

    fn missed(commands: &[&str]) -> Vec<String> {
        commands
            .iter()
            .filter(|command| git_push(command) == Ok(None))
            .map(|command| format!("missed: {command}"))
            .collect()
    }

    fn allowed(commands: &[&str]) -> Vec<String> {
        commands
            .iter()
            .filter(|command| git_push(command).is_ok())
            .map(|command| format!("not refused: {command}"))
            .collect()
    }

    #[test]
    fn a_push_split_by_quotes_or_ansi_c_quoting_is_read_as_the_push_it_runs() {
        let mut wrong = Vec::new();
        for (split, plain) in [
            ("g\"\"it push", "git push"),
            ("git p\"\"ush", "git push"),
            ("g''it push origin main", "git push origin main"),
            ("git pu''sh origin main", "git push origin main"),
            ("g\\it push origin main", "git push origin main"),
            ("git p\"u\"sh -u origin HEAD", "git push -u origin HEAD"),
            ("git $'push' origin main", "git push origin main"),
            ("g$'it' push", "git push"),
        ] {
            match git_push(split) {
                Ok(Some(push)) if push == git_push(plain).unwrap().unwrap() => {}
                other => wrong.push(format!("{split}: {other:?}")),
            }
        }
        wrong.extend(allowed(&[
            "nohup git $'push'",
            "true && g\"\"it push",
            "cd x && git p''ush origin main",
        ]));
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn git_subcommands_that_run_a_command_are_read_as_commands() {
        let wrong = allowed(&[
            "git submodule foreach git push",
            "git submodule foreach --recursive 'git push'",
            "git submodule --quiet foreach 'git push origin HEAD'",
            "git -C repo submodule foreach git push",
            "git rebase --exec 'git push' HEAD~1",
            "git rebase --exec='git push' HEAD~1",
            "git rebase -x 'git push' HEAD~1",
            "git rebase -x'git push' HEAD~1",
            "git rebase -i -x \"sh -c 'git push'\" main",
            "git -C repo rebase -x 'git push'",
            "git -C repo -c user.name=x rebase --exec 'git push' main",
            "git --no-pager -C repo rebase -x 'g\"\"it push'",
            "git bisect run git push",
            "git bisect run sh -c 'git push'",
            "git -C repo bisect run git push",
            "git filter-branch --tree-filter 'git push' HEAD",
            "git filter-branch --env-filter='git push' HEAD",
            "git difftool -x 'git push' HEAD",
            "git -C repo difftool --extcmd='git push' HEAD",
            "git rebase -x \"$CMD\" HEAD~1",
            "git submodule foreach \"$CMD\" # push",
        ]);
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn inline_git_config_that_defines_an_alias_or_a_pushing_command_is_refused() {
        let wrong = allowed(&[
            "git -c alias.x=push x",
            "git -c alias.x='!git push' x",
            "git -c Alias.P=push p origin main",
            "git -C repo -c alias.x=push x",
            "nohup git -c alias.p=push p",
            "git --config-env=alias.x=V x",
            "git --config-env alias.x=V x",
            "git -c core.pager='git push' log",
            "git -c core.sshCommand='git push' fetch",
            "git -c core.editor=\"sh -c 'git push'\" commit",
            "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=alias.p GIT_CONFIG_VALUE_0=push git p",
            "env GIT_CONFIG_PARAMETERS=\"'alias.p'='push'\" git p",
            "git config alias.p push && git p",
            "git config --global alias.p '!git push'",
            "git config set alias.p push",
            "git config --add Alias.p \"push --tags\"",
        ]);
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn a_git_subcommand_held_in_an_expansion_is_refused() {
        let wrong = allowed(&[
            "p=push; git $p",
            "git $p origin main",
            "git \"$P\" # push",
            "nohup git \"$P\" # push",
            "git \"$SUB\"",
            "git ${SUB}",
            "git -C repo \"$SUB\" origin main",
            "git `echo pu`sh",
            "git $(echo push)",
            "git $'pu\\x73h'",
        ]);
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn shell_aliases_and_plumbing_that_push_are_refused() {
        let wrong = allowed(&[
            "alias g=git; g push",
            "alias g='git push'; g",
            "alias p=\"git $X\"; p push",
            "f() { git \"$@\"; }; f push",
            "git send-pack origin main",
            "git -C repo send-pack origin refs/heads/main",
            "git http-push https://example.com/r.git main",
            "/usr/libexec/git-core/git-send-pack origin main",
        ]);
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn ordinary_commands_that_mention_push_or_hold_expansions_still_pass() {
        let mut wrong: Vec<String> = [
            "git commit -m 'g\"\"it push later'",
            "git commit -m \"don't git pu''sh yet\"",
            "git commit -m \"docs: explain git -c alias.x=push x\"",
            "git commit -m 'run git rebase -x \"git push\" by hand'",
            "git commit -m \"$MSG\"",
            "git commit -m \"$MSG\" --author \"$AUTHOR\"",
            "git commit -F \"$TMP/msg\"",
            "git log \"$RANGE\" --grep=push",
            "git diff \"$BASE\"...HEAD -- src/shell/git_push.rs",
            "git add \"$FILE\"",
            "git -C \"$DIR\" status",
            "git -c user.name=\"$NAME\" commit -m x",
            "git -c core.pager=cat log --grep=push",
            "git -c push.default=current status",
            "git config push.default current",
            "git config --get alias.co",
            "git config alias.co checkout",
            "git rebase --onto main HEAD~2",
            "git rebase -i main",
            "git submodule update --init --recursive",
            "git submodule foreach git status",
            "git rebase -x 'cargo test' main",
            "git bisect start",
            "git bisect run cargo test --test git_push",
            "gh pr comment 1 --body 'g\"\"it push failed'",
            "gh issue comment 1412 --body \"git rebase -x 'git push' now refused\"",
            "grep -rn \"git pu''sh\" docs",
            "echo \"git $'push'\"",
            "printf '%s\\n' \"alias g=git; g push\"",
            "rg -n 'send-pack' src",
            "alias ll='ls -l'",
            "cargo nextest run -E 'test(/issue_1412/)'",
        ]
        .into_iter()
        .filter(|command| git_push(command) != Ok(None))
        .map(|command| format!("{command}: {:?}", git_push(command)))
        .collect();
        wrong.extend(missed(&["git push"]));
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}
