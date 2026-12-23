//! The `git push`es a shell line runs
//! ([ADR 0007](../../docs/adr/0007-check-evidence-integration-and-landing.md#routing-an-agents-push)).
//!
//! Only a command that runs is read, never words in data: a message, a note,
//! a pattern, a file name or a script's text is no push. Where a push goes is
//! Git's answer, from a dry run, so each push is read into the directory and
//! arguments of that dry run. One that certainly runs, but whose directory or
//! arguments the text does not give, or that goes around the check, is
//! refused. What cannot be read at all passes.

use super::git_commands::{
    Command, Lexer, MAX_GIT_COMMAND_BYTES, MAX_NESTING, SHELLS_DIFFER, Word, command_words,
};
use std::path::PathBuf;

/// One `git push`, as the dry run repeats it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GitPush {
    /// Only words from `FLAGS`.
    pub(crate) flags: Vec<String>,
    /// Remote name or URL, when the push names one.
    pub(crate) repository: Option<String>,
    pub(crate) refspecs: Vec<String>,
    /// Another command of the line runs first, and what it does to the
    /// branches the dry run, made before the line, does not see.
    pub(crate) follows: bool,
    /// One of them may change the current branch or its upstream.
    pub(crate) switched: bool,
}

impl GitPush {
    pub(crate) fn dry_run_args(&self) -> Vec<&str> {
        let words = self.flags.iter().chain(&self.repository);
        words.chain(&self.refspecs).map(String::as_str).collect()
    }
}

/// A push the line runs.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Found {
    /// Its directory, relative to the call's; as far as it is known when the
    /// push is refused.
    pub(crate) cwd: Option<PathBuf>,
    /// A `cd` before it may fail, so it is listed once for each directory it
    /// may run in.
    pub(crate) unsure: bool,
    /// The push, or why it is refused.
    pub(crate) push: Result<GitPush, String>,
}

/// The options a hooked push may have. None takes a separate value or undoes
/// `--dry-run`, so none can turn the dry run into a push. `-q`, which would
/// hide the ref list, and `-n`, which pushes nothing, are read apart.
const FLAGS: &str = "-u --set-upstream -v --verbose --tags --follow-tags --no-follow-tags --atomic --progress --no-progress";
const ALLOWED: &str = "-u, -q, -v, -n, --tags, --[no-]follow-tags, --atomic, --[no-]progress";

const SHELLS: &str = "sh ash bash dash zsh ksh mksh fish";
/// Programs that run the command in their arguments. Its first word is
/// looked for, since their own options come before it.
const WRAPPERS: &str = "env genv sudo doas timeout gtimeout nice gnice gnohup ionice stdbuf gstdbuf setsid caffeinate chronic unbuffer flock strace watch builtin command exec";
/// Git subcommands that run a command they are given.
const RUNNERS: &str = "submodule rebase bisect difftool filter-branch";

const TOO_DEEP: &str = "it is nested deeper in substitutions than LangSpan reads; run `git push` as a command of its own";
const DIRECTORY: &str = "it runs in a directory the command does not spell out; write the directory out, as in `git -C DIR push`";
const EXPANSION: &str = "a word of this `git push` holds an expansion (`$`, a backquote or an unquoted glob) whose value LangSpan does not know; write it out";
const SHELL_TEXT: &str = "the text a shell runs it from holds an expansion whose value LangSpan does not know; run `git push` as a command of its own";
const INPUT: &str = "`xargs` or `parallel` adds words to it that LangSpan cannot see; run `git push` as a command of its own";
const BRANCH: &str = "it does not say which branch it updates, and a command before it may change the branch or the settings that decide; write both sides out, as in `git push origin BRANCH:BRANCH`";
const ENVIRONMENT: &str = "a `GIT_…` variable set for it changes the repository or the settings, which the dry run would not repeat; leave it out, or use `git -C DIR`";
/// The options refused wherever the push goes, and why.
const REFUSED: [(&str, &str); 7] = [
    (
        "--no-verify",
        "skips the repository's own check of a push; leave it out",
    ),
    (
        "-f --force",
        "overwrites the remote's branch, with any commits others put there; push without it, and ask the owner when the remote refuses",
    ),
    (
        "--force-with-lease",
        "still overwrites the remote's branch, and a fetch made since makes its check pass for commits nobody looked at; push without it, and ask the owner when the remote refuses",
    ),
    (
        "-d --delete",
        "deletes the branches it names from the remote, for everyone; ask the owner to delete them",
    ),
    (
        "--all --branches",
        "pushes every local branch, other sessions' unfinished ones too; name the branch to push",
    ),
    (
        "--mirror",
        "makes the remote a copy of this repository, overwriting and deleting its other branches and tags; name the branch to push",
    ),
    (
        "--prune",
        "deletes remote branches that have no local branch here; name the branch to push",
    ),
];
const CONFIG_PUSH: &str = "this `git` command sets an alias or a command that pushes, through `-c`, `--config-env` or `GIT_CONFIG_*`; run `git push` as a command of its own";
const RUNS_A_COMMAND: &str = "`git` runs it for each step (`submodule foreach`, `rebase --exec`, `bisect run`, `filter-branch` or `difftool --extcmd`), where LangSpan cannot check it; run `git push` as a command of its own";
const ALIAS_PUSH: &str =
    "this command runs an alias it defines, which pushes; run `git push` as a command of its own";
const PLUMBING_PUSH: &str = "this command pushes with `git send-pack` or `git http-push`, which LangSpan cannot check; use `git push`";

/// The pushes `command` runs, in order.
pub(crate) fn git_pushes(command: &str) -> Vec<Found> {
    let mut reader = Reader::default();
    if may_push(command) {
        reader.line(command, &mut Place::default(), 0);
    }
    reader.found
}

/// Whether `text` can hold a push that is written out: the cheap check every
/// shell call gets.
fn may_push(text: &str) -> bool {
    let plain = unquoted(&text.replace("\\\n", ""));
    plain.contains("git")
        && (["push", "send-pack"]
            .iter()
            .any(|word| plain.contains(word))
            || plain.to_ascii_lowercase().contains("alias."))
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

/// The words of a command, after those that only lead to it, `function f {`
/// among them.
fn own_words(all: &[Word]) -> &[Word] {
    match command_words(all) {
        [function, _, brace, rest @ ..] if function.text == "function" && brace.text == "{" => {
            own_words(rest)
        }
        words => words,
    }
}

fn listed(list: &str, word: &str) -> bool {
    list.split(' ').any(|listed| listed == word)
}

fn has_word(text: &str, word: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|token| token == word)
}

fn name(word: &Word) -> &str {
    word.text.rsplit('/').next().unwrap_or_default()
}

fn is_git(word: &Word) -> bool {
    matches!(name(word), "git" | "git.exe" | "git-push")
}

/// Directories a command may run in before LangSpan gives up on them.
const MAX_DIRS: usize = 8;

/// Where a command runs.
#[derive(Debug, Clone)]
struct Place {
    /// Each directory it may run in; empty for the call's own.
    dirs: Vec<PathBuf>,
    /// `dirs` is not the whole answer: a `cd` went somewhere not spelled out.
    lost: bool,
    /// The same two, for a command that runs even when a `cd` before failed.
    failed: (Vec<PathBuf>, bool),
    /// The branch `git switch` made current, while that is certain.
    branch: Option<Switched>,
}

#[derive(Debug, Clone)]
struct Switched {
    to: String,
    /// The directories it ran in.
    dirs: Vec<PathBuf>,
    /// `Reader::switches` just after it.
    count: usize,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            dirs: vec![PathBuf::new()],
            lost: false,
            failed: Default::default(),
            branch: None,
        }
    }
}

impl Place {
    /// For a subshell: it only starts when what is before it worked.
    fn inside(&self) -> Self {
        Self {
            failed: Default::default(),
            ..self.clone()
        }
    }

    /// The commands so far may have failed, or not have run.
    fn settle(&mut self) {
        let (dirs, lost) = std::mem::take(&mut self.failed);
        self.lost |= lost;
        self.branch = None;
        for dir in dirs {
            if !self.dirs.contains(&dir) {
                self.dirs.push(dir);
            }
        }
        if self.dirs.len() > MAX_DIRS {
            self.dirs.truncate(1);
            self.lost = true;
        }
    }

    fn enter(&mut self, dir: Option<&str>) {
        let dir = dir.filter(|dir| !dir.is_empty() && *dir != "-");
        let dir = dir.and_then(|dir| match dir.strip_prefix('~') {
            None => Some(PathBuf::from(dir)),
            Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                let home = PathBuf::from(std::env::var_os("HOME")?);
                Some(home.join(rest.trim_start_matches('/')))
            }
            Some(_) => None,
        });
        self.failed.0.extend(self.dirs.iter().cloned());
        self.failed.1 |= self.lost || self.failed.0.len() > MAX_DIRS;
        self.failed.0.truncate(MAX_DIRS);
        match dir {
            Some(dir) => {
                self.lost &= !dir.is_absolute();
                self.dirs = self.dirs.iter().map(|from| from.join(&dir)).collect();
                self.dirs.dedup();
            }
            None => self.lost = true,
        }
    }
}

/// What a shell does with its arguments.
enum Runs {
    Text(Word),
    Input,
    File(Word),
}

fn shell_runs(args: &[Word]) -> Runs {
    let (mut code, mut input, mut options) = (false, false, true);
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.text.as_str() {
            "--" if options => options = false,
            text if !options || !text.starts_with(['-', '+']) => {
                return match (code, input) {
                    (true, _) => Runs::Text(word.clone()),
                    (_, true) => Runs::Input,
                    _ => Runs::File(word.clone()),
                };
            }
            "-" => input = true,
            "--command" => code = true,
            "--rcfile" | "--init-file" => drop(words.next()),
            text if text.starts_with("--") => {
                if let Some(code) = text.strip_prefix("--command=") {
                    return Runs::Text(Word {
                        text: code.to_owned(),
                        expanded: word.expanded,
                    });
                }
            }
            text => {
                code |= text.contains('c');
                input |= text.contains('s');
                if text.ends_with('o') {
                    words.next();
                }
            }
        }
    }
    Runs::Input
}

#[derive(Default)]
struct Reader {
    found: Vec<Found>,
    /// A command other than `cd` runs before this one.
    follows: bool,
    /// How many before this one may have changed the current branch or what
    /// a push that names none depends on.
    switches: usize,
    /// One set a `git config` key that decides where a push goes.
    configures: bool,
    /// A variable that takes Git elsewhere is set for this command.
    elsewhere: bool,
    /// `GIT_CONFIG_*` sets an alias or a push for this command.
    configured: bool,
    /// Aliases the line defined, for the shell and for Git, and whether each
    /// pushes by itself rather than when given `push`.
    aliases: Vec<(String, bool)>,
}

impl Reader {
    /// Whether `called` is an alias of this line that pushes.
    fn is_a_push(&self, called: &str, args: &[Word]) -> bool {
        let push = args.iter().any(|word| word.text == "push");
        let mut aliases = self.aliases.iter();
        aliases.any(|(alias, pushes)| alias == called && (*pushes || push))
    }

    fn refuse(&mut self, place: &Place, why: &str) {
        self.find(place, &Err(why.to_owned()));
    }

    fn find(&mut self, place: &Place, push: &Result<GitPush, String>) {
        self.found.extend(place.dirs.iter().map(|dir| Found {
            cwd: (!dir.as_os_str().is_empty()).then(|| dir.clone()),
            unsure: place.dirs.len() > 1,
            push: push.clone(),
        }));
    }

    fn line(&mut self, text: &str, place: &mut Place, nesting: usize) {
        if text.len() > MAX_GIT_COMMAND_BYTES || !text.contains("git") && !may_push(text) {
            return;
        }
        if nesting > MAX_NESTING {
            self.switches += 1;
            if may_push(text) {
                self.refuse(place, TOO_DEEP);
            }
            return;
        }
        let commands = match Lexer::new(text).commands() {
            Ok(commands) => commands,
            Err(why)
                if why == SHELLS_DIFFER
                    && unquoted(text)
                        .split([';', '&', '|', '\n', '(', ')', '`'])
                        .any(|part| runs_a_push(part, nesting)) =>
            {
                let why = format!("LangSpan could not read the command it is in ({why})");
                return self.refuse(place, &why);
            }
            Err(_) => {
                self.switches += 1;
                return;
            }
        };
        let mut outside = Vec::new();
        for command in commands {
            for _ in 0..command.closed {
                if let Some(left) = outside.pop() {
                    *place = left;
                }
            }
            if command.loose {
                place.settle();
            }
            for _ in 0..command.opened {
                let inside = place.inside();
                outside.push(std::mem::replace(place, inside));
            }
            for text in &command.substituted {
                self.line(text, &mut place.inside(), nesting + 1);
            }
            let Command { words, input, .. } = &command;
            self.command(words, input.as_deref(), place, nesting);
            let before = words.len() - own_words(words).len();
            if command.skipped || words.iter().take(before).any(|word| word.text == "!") {
                place.settle();
            }
        }
    }

    /// One simple command, given `input`.
    fn command(&mut self, all: &[Word], input: Option<&str>, place: &mut Place, nesting: usize) {
        let words = own_words(all);
        let before = all.get(..all.len() - words.len()).unwrap_or_default();
        let outer = (self.elsewhere, self.configured);
        self.elsewhere |= before.iter().any(moves_git);
        self.configured |= before.iter().any(configures_a_push);
        if let [program, args @ ..] = words
            && !program.expanded
        {
            self.program(program, args, input, place, nesting);
            self.follows |= !matches!(name(program), "cd" | "pushd" | "popd");
            if name(program) == "export" {
                self.elsewhere |= args.iter().any(moves_git);
                self.configured |= args.iter().any(configures_a_push);
                return;
            }
        } else {
            self.follows |= !words.is_empty();
        }
        (self.elsewhere, self.configured) = outer;
    }

    fn program(
        &mut self,
        program: &Word,
        args: &[Word],
        input: Option<&str>,
        place: &mut Place,
        nesting: usize,
    ) {
        match name(program) {
            "cd" | "pushd" => match args {
                [] => place.enter(Some("~")),
                [dir] => place.enter(dir.literal()),
                _ => place.enter(None),
            },
            "popd" => place.enter(None),
            "gh" | "hub" | "glab" => {
                let checks_out = |word: &Word| matches!(word.text.as_str(), "checkout" | "co");
                self.switches += usize::from(args.iter().any(checks_out));
            }
            "alias" => self.aliases.extend(args.iter().filter_map(shell_alias)),
            called if self.is_a_push(called, args) => {
                self.refuse(place, ALIAS_PUSH);
            }
            "git-send-pack" | "git-http-push" => self.refuse(place, PLUMBING_PUSH),
            "git-push" => self.push(place, args, None),
            "git" | "git.exe" => self.git(args, place, nesting),
            "eval" => self.text(&joined(args), place, nesting),
            "find" => {
                let run = args
                    .split(|word| matches!(word.text.as_str(), "-exec" | "-execdir" | "-ok"))
                    .skip(1);
                for words in run {
                    let end = words
                        .iter()
                        .position(|word| word.text == ";" || word.text == "+");
                    let words = words.get(..end.unwrap_or(words.len())).unwrap_or_default();
                    self.command(words, None, &mut place.clone(), nesting);
                }
            }
            "xargs" | "parallel" => {
                let mut inner = Self::default();
                inner.wrapped(args, None, place, nesting);
                self.switches += inner.switches;
                if !inner.found.is_empty() {
                    self.refuse(place, INPUT);
                }
            }
            shell if listed(SHELLS, shell) => match shell_runs(args) {
                Runs::Text(text) => self.text(&text, &mut place.inside(), nesting),
                Runs::Input => {
                    if let Some(input) = input {
                        self.line(input, &mut place.inside(), nesting + 1);
                    }
                }
                Runs::File(_) => {}
            },
            wrapper if listed(WRAPPERS, wrapper) => self.wrapped(args, input, place, nesting),
            option if option.starts_with(|c: char| c == '-' || c.is_ascii_digit()) => {
                let mut place = place.clone();
                place.lost |= changes_directory(program);
                self.wrapped(args, input, &place, nesting);
            }
            _ => {}
        }
    }

    /// The command among a wrapper's `args`: from the first word that is
    /// Git, a shell, another wrapper or an assignment.
    fn wrapped(&mut self, args: &[Word], input: Option<&str>, place: &Place, nesting: usize) {
        let start = args.iter().position(|word| {
            let name = name(word);
            is_git(word)
                || listed(SHELLS, name)
                || listed(WRAPPERS, name)
                || matches!(
                    name,
                    "eval" | "nohup" | "time" | "git-send-pack" | "git-http-push"
                )
                || word.text.contains('=') && !word.text.starts_with('-')
        });
        if let Some((options, rest)) = start.and_then(|start| args.split_at_checked(start)) {
            let mut place = place.clone();
            place.lost |= options.iter().any(changes_directory);
            self.command(rest, input, &mut place, nesting);
        }
    }

    /// Text a shell runs, given as an argument.
    fn text(&mut self, text: &Word, place: &mut Place, nesting: usize) {
        if !text.expanded {
            self.line(&text.text, place, nesting + 1);
        } else if runs_a_push(&text.text, nesting) {
            self.refuse(place, SHELL_TEXT);
        }
    }

    /// One `git …` command, after the word `git`.
    fn git(&mut self, args: &[Word], from: &mut Place, nesting: usize) {
        let mut place = from.clone();
        let mut settings = Vec::new();
        let mut unrepeated = None;
        let mut words = args.iter();
        let subcommand = loop {
            let Some(word) = words.next() else { return };
            let text = word.text.as_str();
            match text {
                "-C" => place.enter(words.next().and_then(Word::literal)),
                "--no-pager" | "-P" | "-p" | "--paginate" | "--no-optional-locks" => {}
                "-c" | "--config-env" => {
                    settings.extend(
                        words
                            .next()
                            .map(|value| (text == "-c", value.text.as_str())),
                    );
                    unrepeated.get_or_insert(text);
                }
                "--git-dir" | "--work-tree" | "--namespace" | "--super-prefix" => {
                    words.next();
                    unrepeated.get_or_insert(text);
                }
                _ if text.starts_with('-') => {
                    let value = text.strip_prefix("--config-env=");
                    settings.extend(value.map(|value| (false, value)));
                    unrepeated.get_or_insert(text);
                }
                _ => break word,
            }
        };
        if subcommand.expanded {
            return;
        }
        let (called, args) = (subcommand.text.as_str(), words.as_slice());
        if called == "push" {
            return self.push(&place, args, unrepeated);
        }
        let sets_a_push = |&(literal, setting): &(bool, &str)| {
            let (key, value) = setting.split_once('=').unwrap_or((setting, ""));
            match key.split_once('.') {
                Some((section, alias)) if section.eq_ignore_ascii_case("alias") => {
                    alias.eq_ignore_ascii_case(called) && (!literal || has_word(value, "push"))
                }
                _ => literal && runs_a_push(value, nesting),
            }
        };
        if self.configured || settings.iter().any(sets_a_push) {
            self.refuse(&place, CONFIG_PUSH);
        } else if matches!(called, "send-pack" | "http-push") {
            self.refuse(&place, PLUMBING_PUSH);
        } else if self.is_a_push(called, args) {
            self.refuse(&place, ALIAS_PUSH);
        } else if listed(RUNNERS, called) && runs_a_step(args, nesting) {
            self.refuse(&place, RUNS_A_COMMAND);
        } else if called == "config" {
            self.aliases.extend(git_alias(args));
        }
        if let Some(branch) = switched_to(called, args) {
            self.switches += 1;
            self.configures |= called == "config";
            let certain = unrepeated.is_none() && !self.elsewhere && place.dirs.len() == 1;
            from.branch = branch
                .filter(|_| certain && !place.lost)
                .map(|to| Switched {
                    to,
                    dirs: place.dirs,
                    count: self.switches,
                });
        }
    }

    /// One push, after the word `push`; `unrepeated` is an option before it
    /// that its dry run would not repeat.
    fn push(&mut self, place: &Place, args: &[Word], unrepeated: Option<&str>) {
        let push = if self.elsewhere || self.configured {
            Err(ENVIRONMENT.into())
        } else if let Some(option) = unrepeated {
            Err(format!(
                "this push has `{option}` before `push`, and LangSpan accepts only `-C` there (a setting such as `-c` changes what its dry run of the push does); set it with `git config`, or leave it out"
            ))
        } else if place.lost {
            Err(DIRECTORY.into())
        } else {
            self.arguments(args, place)
        };
        if let Some(push) = push.transpose() {
            self.find(place, &push);
        }
    }

    /// The push of `args`; `None` when it is a dry run itself.
    fn arguments(&self, args: &[Word], place: &Place) -> Result<Option<GitPush>, String> {
        let mut push = GitPush {
            follows: self.follows,
            switched: self.switches > 0,
            ..GitPush::default()
        };
        let mut pushes = true;
        let mut refused = None;
        let mut refuse = |option: &str| {
            let named = option.split('=').next().unwrap_or_default();
            let why = REFUSED.iter().find(|(options, _)| listed(options, named));
            refused = refused
                .take()
                .or(why.map(|(_, why)| format!("`{named}` {why}")));
            why.is_some()
        };
        for word in args {
            let arg = word.literal().ok_or(EXPANSION)?;
            let short = arg
                .strip_prefix('-')
                .filter(|rest| !rest.is_empty() && rest.chars().all(|c| "uqvfdn".contains(c)));
            if let Some(letters) = short {
                pushes &= !letters.contains('n');
                for option in letters.chars().map(|c| format!("-{c}")) {
                    if !refuse(&option) && matches!(option.as_str(), "-u" | "-v") {
                        push.flags.push(option);
                    }
                }
            } else if matches!(arg, "--quiet" | "--dry-run" | "-h" | "--help") {
                pushes &= arg == "--quiet";
            } else if listed(FLAGS, arg) {
                push.flags.push(arg.to_owned());
            } else if arg.starts_with('-') && !refuse(arg) {
                return Err(format!(
                    "this push has `{arg}`, and LangSpan runs a dry run of every push before it runs, which accepts only remote names, refspecs and the options {ALLOWED}; run the push without it, and name a ref that starts with `-` as `refs/heads/NAME`"
                ));
            } else if arg.starts_with('-') {
                continue;
            } else if push.repository.is_none() {
                push.repository = Some(arg.to_owned());
            } else {
                push.refspecs.push(arg.to_owned());
            }
        }
        if let Some(why) = refused.filter(|_| pushes) {
            return Err(why);
        }
        if push.switched && pushes {
            self.name_the_branch(&mut push, place)?;
        }
        Ok(pushes.then_some(push))
    }

    /// Put the branch a `git switch` made current in place of `HEAD`, which
    /// the dry run would read as the one before; an error when a refspec, or
    /// the lack of one, leaves the branch to a command LangSpan is not sure of.
    fn name_the_branch(&self, push: &mut GitPush, place: &Place) -> Result<(), String> {
        let current = place.branch.as_ref();
        let current = current.filter(|at| at.count == self.switches && at.dirs == place.dirs);
        for spec in &mut push.refspecs {
            let plain = spec.trim_start_matches('+');
            let force = if plain == spec { "" } else { "+" };
            let named = plain.contains(':');
            let at = plain.find(':').unwrap_or(plain.len());
            let (source, target) = plain.split_at(at);
            if !matches!(source, "HEAD" | "@") {
                if !named && source.contains("@{") {
                    return Err(BRANCH.into());
                }
            } else if let Some(Switched { to, .. }) = current {
                *spec = format!("{force}refs/heads/{to}{target}");
            } else if !named {
                return Err(BRANCH.into());
            }
            if self.configures && !named {
                return Err(BRANCH.into());
            }
        }
        let tags = push.flags.iter().any(|flag| flag == "--tags");
        if push.refspecs.is_empty() && !tags {
            return Err(BRANCH.into());
        }
        Ok(())
    }
}

/// Whether a wrapper's option runs its command in another directory.
fn changes_directory(option: &Word) -> bool {
    option.text.starts_with("-C") || option.text.starts_with("--chdir")
}

/// Whether `text`, run by a shell, certainly pushes.
fn runs_a_push(text: &str, nesting: usize) -> bool {
    let mut reader = Reader::default();
    if may_push(text) {
        reader.line(text, &mut Place::default(), nesting + 1);
    }
    !reader.found.is_empty()
}

fn joined(words: &[Word]) -> Word {
    let texts: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
    Word {
        text: texts.join(" "),
        expanded: words.iter().any(|word| word.expanded),
    }
}

/// Whether an assignment takes Git to another repository or other settings.
fn moves_git(word: &Word) -> bool {
    word.text.split_once('=').is_some_and(|(name, _)| {
        matches!(
            name,
            "GIT_DIR" | "GIT_WORK_TREE" | "GIT_COMMON_DIR" | "GIT_NAMESPACE"
        ) || name.starts_with("GIT_CONFIG")
    })
}

fn configures_a_push(word: &Word) -> bool {
    word.text.split_once('=').is_some_and(|(name, value)| {
        name.starts_with("GIT_CONFIG")
            && (value.to_ascii_lowercase().contains("alias.") || has_word(value, "push"))
    })
}

/// The name of a shell alias that runs Git, and whether it pushes.
fn shell_alias(word: &Word) -> Option<(String, bool)> {
    let (name, value) = word.text.split_once('=')?;
    let value = unquoted(value);
    has_word(&value, "git").then(|| (name.to_owned(), has_word(&value, "push")))
}

/// The Git alias that pushes, which `git config ARGS` defines.
fn git_alias(args: &[Word]) -> Option<(String, bool)> {
    let at = args
        .iter()
        .position(|word| word.text.to_ascii_lowercase().starts_with("alias."))?;
    let (key, values) = args.get(at..)?.split_first()?;
    values
        .iter()
        .any(|value| has_word(&unquoted(&value.text), "push"))
        .then(|| Some((key.text.get("alias.".len()..)?.to_owned(), true)))?
}

/// Whether `git SUBCOMMAND ARGS` may change the current branch or what a push
/// that names none depends on, and the branch it makes current when the text
/// certainly names it.
fn switched_to(subcommand: &str, args: &[Word]) -> Option<Option<String>> {
    let has = |words: &[&str]| args.iter().any(|word| words.contains(&word.text.as_str()));
    let operands = || args.iter().filter(|word| !word.text.starts_with('-'));
    let changes = match subcommand {
        "switch" => return Some(named_branch(args, true)),
        "checkout" => {
            let paths = args.iter().position(|word| word.text == "--");
            if paths.is_some_and(|at| at + 1 < args.len()) {
                return None;
            }
            return Some(named_branch(args, false));
        }
        "config" => args.iter().any(|word| {
            ["push", "remote", "branch"]
                .iter()
                .any(|name| has_word(&word.text, name))
        }),
        "branch" => {
            has(&["-m", "-M", "--move", "-u", "--unset-upstream"])
                || args
                    .iter()
                    .any(|word| word.text.starts_with("--set-upstream"))
        }
        "stash" => has(&["branch"]),
        "bisect" => true,
        "symbolic-ref" | "rebase" => operands().count() > 1,
        _ => false,
    };
    changes.then_some(None)
}

/// The branch `git switch ARGS` or `git checkout ARGS` makes current, when it
/// is a plain name and every option is known to leave it alone. `-`, `@{-1}`
/// and an expansion are none; nor is `git checkout NAME`, which may be a file
/// or a commit.
fn named_branch(args: &[Word], switch: bool) -> Option<String> {
    let (mut new, mut tracks, mut operands) = (None, false, Vec::new());
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match (word.literal()?, switch) {
            ("-c" | "-C", true) | ("-b" | "-B", false) if new.is_none() => {
                new = Some(words.next()?.literal()?);
            }
            ("-q" | "--quiet", _) => {}
            ("-t" | "--track" | "--no-track", _) => tracks = true,
            (option, _) if option.starts_with('-') => return None,
            (operand, _) => operands.push(operand),
        }
    }
    let name = match (new, operands.as_slice()) {
        (Some(new), _) => new,
        (None, [name]) if switch && !tracks => name,
        _ => return None,
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./".contains(c);
    let known = name.chars().all(plain)
        && !name.is_empty()
        && !name.starts_with(['-', '.', '/'])
        && !name.contains("..")
        && name != "HEAD";
    known.then(|| name.to_owned())
}

/// Whether a command given to one of `RUNNERS` pushes: as words of its own,
/// or as the text of one word, after an option such as `--exec=` or `-x`.
fn runs_a_step(args: &[Word], nesting: usize) -> bool {
    (0..args.len()).any(|at| {
        let words = args.get(at..).unwrap_or_default();
        let mut inner = Reader::default();
        inner.command(words, None, &mut Place::default(), nesting);
        let text = words.first().and_then(Word::literal).unwrap_or_default();
        let value = text.split_once('=').map(|(_, value)| value);
        let value = value.or_else(|| text.strip_prefix("-x"));
        !inner.found.is_empty() || runs_a_push(value.unwrap_or(text), nesting)
    })
}

mod unseen;
pub(crate) use unseen::may_hide_a_push;

#[cfg(test)]
#[path = "../../tests/properties/shell.rs"]
mod properties;

#[cfg(test)]
mod tests;
