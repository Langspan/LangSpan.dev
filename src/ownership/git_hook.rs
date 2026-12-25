//! The Git `pre-commit` hook: holds a commit made outside an agent shell once
//! when it takes a live session's lines (roadmap B8). Never modifies Git state;
//! any failure lets the commit through with one stderr line.
//!
//! The `pre-push` hook, which judges an agent's push (ADR 0007), is an entry
//! in the person's Git settings, beside any hook a repository has. Git before
//! 2.54 ignores such an entry; for it there is a file in the repository.

use super::commit::{Held, diff, live_at, live_lines};
use super::commit_mine::{checkout_paths, git_in};
use crate::ownership::journal;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

/// The hook file's second line; a `pre-commit` without it is the owner's.
const MARKER: &str = "# langspan-git-hook v1";
/// Exit code of `git-hook run` that means "hold the commit"; any other code passes.
pub const HOLD_EXIT: u8 = 10;
/// Maximum check time before the commit passes unchecked.
const DEADLINE: Duration = Duration::from_secs(2);
/// Maximum bytes printed by the hook.
const MESSAGE_BYTES: usize = 1200;
/// Synthetic session ID for a terminal committer (owns no session lines).
pub(super) const COMMITTER: &str = "\u{0}terminal";
/// Session bucket for held-once fingerprints.
const TOLD_AS: &str = "git-hook";
/// Prefix of private index files used by `commit --mine`.
const MINE_INDEX: &str = "langspan-mine-";

/// What `git-hook run pre-commit` decided.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The commit goes through; an optional note says the check did not run.
    Pass(Option<String>),
    /// The commit is held, with the message for the committer.
    Hold(String),
}

/// What `git-hook install` or `remove` did or would do.
#[derive(Debug, PartialEq, Eq)]
pub struct HookChange {
    pub path: PathBuf,
    /// Written or removed; false for a dry run.
    pub applied: bool,
    /// The hook's text for an install, `None` for a remove.
    pub content: Option<String>,
    /// What the person has to do before the hook runs, if anything.
    pub advice: Option<String>,
}

impl HookChange {
    pub fn text(&self, install: bool) -> String {
        let verb = match (install, self.applied) {
            (true, true) => "Installed",
            (true, false) => "Would install",
            (false, true) => "Removed",
            (false, false) => "Would remove",
        };
        let mut out = format!("{verb} the Git hook {}.", self.path.display());
        if let Some(advice) = &self.advice {
            return format!("{out}\n{advice}");
        }
        if !self.applied {
            match &self.content {
                Some(content) => out.push_str(&format!("\n{content}\nAdd --apply to write it.")),
                None => out.push_str("\nAdd --apply to remove it."),
            }
        }
        out
    }
}

/// Path to the hook `name` in Git's hooks directory for `root` (respecting `core.hooksPath`).
fn hook_path(root: &Path, name: &str) -> Result<PathBuf, crate::Error> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let (top, _) = checkout_paths(root, deadline)?;
    let out = git_in(&top, &["rev-parse", "--git-path", "hooks"], None, deadline)?;
    let out = String::from_utf8(out).map_err(|_| "Git printed a path that is not UTF-8")?;
    Ok(top.join(out.trim()).join(name))
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The hook `name` as shell text that takes the hook's arguments after it.
fn hook_command(name: &str, binary: &Path, state_dir: &Path) -> String {
    let (binary, state_dir) = (binary.to_string_lossy(), state_dir.to_string_lossy());
    quoted_command(name, &quote(&binary), &quote(&state_dir))
}

fn quoted_command(name: &str, binary: &str, state_dir: &str) -> String {
    format!(
        "langspan_hook() {{ [ -x {binary} ] || {{ echo 'langspan: the {name} check did not run (langspan is not installed there)' >&2; return 0; }}; \
         {binary} --state-dir {state_dir} git-hook run {name} \"$@\"; \
         case $? in 0) ;; {HOLD_EXIT}) return 1 ;; *) echo 'langspan: the {name} check did not run' >&2 ;; esac; }}; langspan_hook"
    )
}

fn hook_text(name: &str, command: &str) -> String {
    let run = if name == PRE_PUSH {
        format!("{KEEP_REFS} {{ {command} \"$@\"; }} || exit 1\n{RUN_LFS}")
    } else {
        format!("{command} \"$@\"\n")
    };
    format!(
        "#!/bin/sh\n{MARKER}\n\
         # Written by `langspan git-hook install {name}`; remove it with `langspan git-hook remove {name} --apply`.\n\
         {run}"
    )
}

/// Read Git's list of refs once, for the check and for what comes after it.
/// With nothing to push the check still gets a line, an empty one.
const KEEP_REFS: &str = "refs=$(cat)\nprintf '%s\\n' \"$refs\" |";
/// Git LFS adds its own hook only where there is none.
const RUN_LFS: &str = "[ -n \"$refs\" ] && [ -d \"${0%/*}/../lfs\" ] && command -v git-lfs >/dev/null || exit 0\n\
     printf '%s\\n' \"$refs\" | git lfs pre-push \"$@\"\n";

/// The check as an entry in Git's settings and, with the last word changed, in
/// a file: which of the two asks.
fn push_command(binary: &Path, state_dir: &Path) -> String {
    format!("{} {}", hook_command(PRE_PUSH, binary, state_dir), ENTRY)
}

/// The words `git-hook run pre-push` is called with by LangSpan's own hooks.
pub(crate) const ENTRY: &str = "settings";
pub(crate) const FILE: &str = "file";

/// What a hook of the person's own has to begin with, to have pushes checked
/// and still get Git's list itself.
pub(crate) fn lines_to_add(binary: &Path, state_dir: &Path) -> String {
    let run = format!(
        "{KEEP_REFS} {} --state-dir {} {CALL} \"$@\" || [ $? -ne {HOLD_EXIT} ] || exit 1",
        quote(&binary.to_string_lossy()),
        quote(&state_dir.to_string_lossy())
    );
    let lines: Vec<String> = run.lines().map(|line| format!("    {line}\n")).collect();
    format!(
        "{}A command after them gets the list with `printf '%s\\n' \"$refs\" | COMMAND`.",
        lines.concat()
    )
}

const CALL: &str = "git-hook run pre-push";

fn calls_the_check(text: &str) -> bool {
    text.lines()
        .any(|line| line.contains(CALL) && !line.trim_start().starts_with('#'))
}

/// Who would judge a push at a directory by file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PushFile {
    /// The hook file runs the check.
    Ours,
    /// The hook file is somebody's own, or its place is not LangSpan's to use.
    Theirs,
    Missing,
    NoRepository,
}

pub(crate) fn push_file(dir: &Path, until: Instant) -> PushFile {
    match crate::git::hook_place(dir, PRE_PUSH, until) {
        Ok(None) => PushFile::NoRepository,
        Ok(Some((path, inside))) => match fs::read_to_string(&path) {
            Ok(text) if calls_the_check(&text) && runs(&path) => PushFile::Ours,
            Err(_) if inside && !path.exists() && !path.is_symlink() => PushFile::Missing,
            _ => PushFile::Theirs,
        },
        Err(_) => PushFile::Missing,
    }
}

/// Whether the hook file is, to the last byte, what LangSpan writes, with no work for Git LFS.
/// macOS examines each new program file once, all in one queue: starting it took up to 12 s.
pub(crate) fn is_only_ours(dir: &Path, until: Instant) -> bool {
    let Ok(Some((path, true))) = crate::git::hook_place(dir, PRE_PUSH, until) else {
        return false;
    };
    let has_lfs = path.parent().is_none_or(|dir| dir.join("../lfs").exists());
    !has_lfs && fs::read_to_string(&path).is_ok_and(|text| is_written_by_langspan(&text))
}

fn is_written_by_langspan(text: &str) -> bool {
    let between = |before: &str, after: &str| {
        let path = text.split_once(before)?.1.split_once(after)?.0;
        (!path.contains(['\'', '\n'])).then(|| quote(path))
    };
    let binary = between("[ -x '", "' ]");
    let paths = binary.zip(between("--state-dir '", "' git-hook run"));
    paths.is_some_and(|(binary, state_dir)| {
        let command = quoted_command(PRE_PUSH, &binary, &state_dir);
        text == hook_text(PRE_PUSH, &format!("{command} {FILE}"))
    })
}

fn runs(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|file| crate::fs::local::is_executable(&file))
}

/// Whether the first Git on `PATH` runs the entry in the settings, and no
/// setting at `dir` puts another command in its place.
pub(crate) fn runs_the_entry(dir: &Path, until: Instant) -> bool {
    let answer = |args: &[&str]| {
        let (status, text) = crate::git::run_with_env(dir, args, &[], until, 65536).ok()?;
        let text = String::from_utf8_lossy(&text).into_owned();
        status.success().then_some(text)
    };
    answer(&["hook", "list", PRE_PUSH])
        .is_some_and(|names| names.lines().any(|name| name == "langspan"))
        && answer(&["config", "--get", "hook.langspan.command"])
            .is_some_and(|command| command.contains(CALL))
}

/// Write the hook file at `dir` where setup added the entry, a Git on this
/// machine may not run it, and nothing is in the file's place. The file can go
/// once Apple ships Git 2.54.
pub(crate) fn complete(dir: &Path, state_dir: &Path, until: Instant) -> bool {
    let may_name_the_check = |file: PathBuf| match fs::read(file) {
        Ok(text) => {
            let text = String::from_utf8_lossy(&text);
            text.contains(CALL) || text.to_ascii_lowercase().contains("[include")
        }
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    };
    if !personal_settings().into_iter().any(may_name_the_check) {
        return false;
    }
    let Ok(Some((path, true))) = crate::git::hook_place(dir, PRE_PUSH, until) else {
        return false;
    };
    let needed = !path.exists() && !path.is_symlink();
    let Some(command) = needed
        .then(|| config(None, &["--includes", "--get", "hook.langspan.command"]))
        .and_then(Result::ok)
        .flatten()
        .filter(|command| command.contains(CALL))
    else {
        return false;
    };
    if crate::git::only_one() && runs_the_entry(dir, until) {
        return false;
    }
    write_push_file(&path, &command, state_dir).is_ok()
}

pub(crate) fn follow_file(
    dir: &Path,
    state_dir: &Path,
    command: &str,
    until: Instant,
) -> Result<Option<PathBuf>, crate::Error> {
    let place = crate::git::hook_place(dir, "post-commit", until)?;
    let (path, inside) = place.ok_or("this is not a Git repository")?;
    let content = format!(
        "#!/bin/sh\n{MARKER}\n# Written by `langspan line on`; `langspan uninstall` removes it.\n{command}\n"
    );
    match fs::read_to_string(&path) {
        Ok(text) if text.contains(command) => Ok(None),
        Ok(text) if !text.contains(MARKER) => Ok(Some(path)),
        Err(_) if !inside || path.exists() || path.is_symlink() => Ok(Some(path)),
        _ => {
            remember(state_dir, &path)?;
            write_hook(&path, &content)?;
            is_examined_before_the_first_commit(&path);
            Ok(None)
        }
    }
}

fn is_examined_before_the_first_commit(hook: &Path) {
    let once = crate::process::group::GroupCommand::configured(hook, |hook| {
        hook.current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
    });
    drop(once.spawn_detached());
}

fn write_push_file(path: &Path, command: &str, state_dir: &Path) -> Result<(), crate::Error> {
    remember(state_dir, path)?;
    let file = command.strip_suffix(ENTRY).unwrap_or(command);
    write_hook(path, &hook_text(PRE_PUSH, &format!("{file}{FILE}")))
}

/// Written beside its place and moved there, so that Git never runs a part.
fn write_hook(path: &Path, content: &str) -> Result<(), crate::Error> {
    let dir = path.parent().ok_or("the hook has no directory")?;
    fs::create_dir_all(dir)?;
    let part = path.with_extension(format!("langspan-{}", std::process::id()));
    fs::write(&part, content)?;
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&part, fs::Permissions::from_mode(0o755))?;
    }
    fs::rename(&part, path)?;
    Ok(())
}

const PRE_PUSH: &str = "pre-push";
const SECTION: &str = "hook.langspan";
const CONFIG_TIME: Duration = Duration::from_secs(10);

pub(crate) fn git_is_installed() -> bool {
    let until = Instant::now() + CONFIG_TIME;
    crate::git::run_with_env(Path::new("/"), &["version"], &[], until, 4096).is_ok()
}

/// Whether this Git runs hooks named in its settings (2.54 and later).
pub(crate) fn runs_configured_hooks() -> bool {
    let until = Instant::now() + CONFIG_TIME;
    let args = ["hook", "list", PRE_PUSH];
    let listed = crate::git::run_with_env(Path::new("."), &args, &[], until, 65536);
    listed.is_ok_and(|(status, _)| matches!(status.code(), Some(0 | 1)))
}

/// The paths of the `pre-push` files written, one a line, for `uninstall`.
const WRITTEN: &str = "push-hook-files";

fn written(state_dir: &Path) -> Vec<PathBuf> {
    let listed = fs::read_to_string(state_dir.join(WRITTEN)).unwrap_or_default();
    listed.lines().map(PathBuf::from).collect()
}

fn remember(state_dir: &Path, path: &Path) -> Result<(), crate::Error> {
    let mut paths = written(state_dir);
    if !paths.iter().any(|known| known == path) {
        paths.push(path.into());
        let lines: Vec<String> = paths
            .iter()
            .map(|path| format!("{}\n", path.display()))
            .collect();
        crate::fs::local::private_directory(state_dir)?;
        fs::write(state_dir.join(WRITTEN), lines.concat())?;
    }
    Ok(())
}

/// Remove every `pre-push` file LangSpan wrote and still owns.
pub(crate) fn remove_push_files(
    state_dir: &Path,
    apply: bool,
) -> Result<Vec<HookChange>, crate::Error> {
    let mut changes = Vec::new();
    for path in written(state_dir).into_iter().filter(|path| ours(path)) {
        if apply {
            fs::remove_file(&path)?;
        }
        changes.push(HookChange {
            path,
            applied: apply,
            content: None,
            advice: None,
        });
    }
    if apply && state_dir.join(WRITTEN).exists() {
        fs::remove_file(state_dir.join(WRITTEN))?;
    }
    Ok(changes)
}

fn ours(path: &Path) -> bool {
    fs::read_to_string(path).is_ok_and(|text| text.contains(MARKER))
}

/// Git's answer to `git config` for the person's settings, or for `file`.
fn config(file: Option<&Path>, args: &[&str]) -> Result<Option<String>, crate::Error> {
    let file = file.map(|path| path.to_string_lossy());
    let scope = file
        .as_deref()
        .map_or_else(|| vec!["--global"], |file| vec!["--file", file]);
    let args: Vec<&str> = [&["config"], scope.as_slice(), args].concat();
    let until = Instant::now() + CONFIG_TIME;
    let (status, value) = crate::git::run_with_env(Path::new("/"), &args, &[], until, 65536)?;
    let value = String::from_utf8_lossy(&value).trim_end().to_owned();
    Ok(status.success().then_some(value))
}

/// Set the `pre-push` hook in the person's Git settings, or in `file` for
/// another home. `None` when it is there already.
pub(crate) fn set_push_entry(
    file: Option<&Path>,
    (binary, state_dir): (&Path, &Path),
    apply: bool,
) -> Result<Option<HookChange>, crate::Error> {
    let command = push_command(binary, state_dir);
    let wanted = [
        ("hook.langspan.event", PRE_PUSH),
        ("hook.langspan.command", &command),
    ];
    let mut change = None;
    for (key, value) in wanted {
        if config(file, &["--get", key])?.as_deref() == Some(value) {
            continue;
        }
        if apply && config(file, &["--replace-all", key, value])?.is_none() {
            return Err(format!("Git could not set {key} in your Git settings").into());
        }
        let shown = file.map_or_else(global_settings, Path::to_path_buf);
        change = Some(HookChange {
            path: entry_in(&shown),
            applied: apply,
            content: Some(command.clone()),
            advice: None,
        });
    }
    Ok(change)
}

fn entry_in(file: &Path) -> PathBuf {
    PathBuf::from(format!("{SECTION} (pre-push) in {}", file.display()))
}

/// Remove that hook from `files`: Git reads two for a person, and names only
/// one of them as `--global`. A file that held nothing else goes too.
pub(crate) fn remove_push_entry(
    files: &[PathBuf],
    apply: bool,
) -> Result<Vec<HookChange>, crate::Error> {
    let mut changes = Vec::new();
    for file in files.iter().filter(|file| file.exists()) {
        if config(Some(file), &["--get-regexp", "^hook\\.langspan\\."])?.is_none() {
            continue;
        }
        let whole = only_our_section(file);
        if apply && whole {
            fs::remove_file(file)?;
        } else if apply && config(Some(file), &["--remove-section", SECTION])?.is_none() {
            return Err(format!("Git could not remove {SECTION} from {}", file.display()).into());
        }
        changes.push(HookChange {
            path: if whole { file.clone() } else { entry_in(file) },
            applied: apply,
            content: None,
            advice: None,
        });
    }
    Ok(changes)
}

/// The files Git reads this person's settings from.
fn personal_settings() -> Vec<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if let Some(file) = set("GIT_CONFIG_GLOBAL") {
        return vec![file.into()];
    }
    let home = set("HOME").map(PathBuf::from).unwrap_or_default();
    let beside = set("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
    vec![home.join(".gitconfig"), beside.join("git/config")]
}

/// The one of them that `git config --global` writes.
fn global_settings() -> PathBuf {
    let mut files = personal_settings();
    let written = files.iter().position(|file| file.exists()).unwrap_or(0);
    files.swap_remove(written)
}

/// The settings files of `home`, or of this person with none.
pub(crate) fn settings_files(home: Option<&Path>) -> Vec<PathBuf> {
    home.map_or_else(personal_settings, |home| {
        vec![home.join(".gitconfig"), home.join(".config/git/config")]
    })
}

/// Whether `file` holds nothing but LangSpan's section. A link is somebody's
/// own arrangement.
fn only_our_section(file: &Path) -> bool {
    let ours = ["[hook \"langspan\"]", "\tevent = ", "\tcommand = "];
    let own =
        |line: &str| line.trim().is_empty() || ours.iter().any(|start| line.starts_with(start));
    !file.is_symlink() && fs::read_to_string(file).is_ok_and(|text| text.lines().all(own))
}

/// Write (with `apply`) or preview the hook `name` for `root`; refuses foreign hooks.
pub fn install(
    root: &Path,
    name: &str,
    binary: &Path,
    state_dir: &Path,
    apply: bool,
) -> Result<HookChange, crate::Error> {
    if name == PRE_PUSH {
        return install_push(root, (binary, state_dir), apply);
    }
    let path = hook_path(root, name)?;
    if path.exists() && !ours(&path) {
        return Err(format!(
            "{} is a {name} hook LangSpan did not write, so it is left as it is. Call `langspan --state-dir {} git-hook run {name} \"$@\"` from it, and treat exit code {HOLD_EXIT} as \"stop\".",
            path.display(),
            quote(&state_dir.to_string_lossy())
        )
        .into());
    }
    let content = hook_text(name, &hook_command(name, binary, state_dir));
    if apply {
        write_hook(&path, &content)?;
    }
    Ok(HookChange {
        path,
        applied: apply,
        content: Some(content),
        advice: None,
    })
}

/// The entry in the settings and the file at `root`. Where the file's place is
/// not LangSpan's to use and a Git here may not run the entry, the change says
/// what to add there instead.
fn install_push(
    root: &Path,
    program: (&Path, &Path),
    apply: bool,
) -> Result<HookChange, crate::Error> {
    let until = Instant::now() + CONFIG_TIME;
    let (path, inside) =
        crate::git::hook_place(root, PRE_PUSH, until)?.ok_or("this is not a Git repository")?;
    let command = push_command(program.0, program.1);
    let entry = set_push_entry(None, program, apply)?.unwrap_or_else(|| HookChange {
        path: entry_in(Path::new("your Git settings")),
        applied: apply,
        content: Some(command.clone()),
        advice: None,
    });
    let free = inside && !path.is_symlink() && !path.exists();
    if free || inside && ours(&path) {
        if apply {
            write_push_file(&path, &command, program.1)?;
        }
        return Ok(HookChange { path, ..entry });
    }
    let covered = push_file(root, until) == PushFile::Ours
        || crate::git::only_one() && runs_configured_hooks();
    let advice = (!covered).then(|| {
        format!(
            "An older Git on this machine runs only {}, which LangSpan leaves as it is: it is a hook of your own, or outside this repository's Git directory. Put these lines right after the `#!` line; a new file starts with `#!/bin/sh` and needs `chmod +x`:\n{}",
            path.display(),
            lines_to_add(program.0, program.1)
        )
    });
    Ok(HookChange { advice, ..entry })
}

/// Remove the hook `name` LangSpan wrote; leaves any other alone.
pub fn remove(root: &Path, name: &str, apply: bool) -> Result<HookChange, crate::Error> {
    let path = hook_path(root, name)?;
    let mut entries = match name {
        PRE_PUSH => remove_push_entry(&personal_settings(), apply)?,
        _ => Vec::new(),
    };
    if !ours(&path)
        && let Some(entry) = entries.pop()
    {
        return Ok(entry);
    }
    match fs::read_to_string(&path) {
        Ok(existing) if existing.contains(MARKER) => {
            if apply {
                fs::remove_file(&path)?;
            }
            Ok(HookChange {
                path,
                applied: apply,
                content: None,
                advice: None,
            })
        }
        Ok(_) => Err(format!(
            "{} is a {name} hook LangSpan did not write, so it is left as it is.",
            path.display()
        )
        .into()),
        Err(_) => Err(format!("there is no {name} hook at {}.", path.display()).into()),
    }
}

/// Run the pre-commit check in the checkout at `root`.
pub fn pre_commit(state_dir: &Path, root: &Path) -> Verdict {
    let not_run = |why: crate::Error| {
        Verdict::Pass(Some(format!(
            "langspan: the commit check did not run ({why})"
        )))
    };
    let deadline = Instant::now() + DEADLINE;
    let private = std::env::var_os("GIT_INDEX_FILE").is_some_and(|index| {
        Path::new(&index)
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(MINE_INDEX))
    });
    if private {
        return Verdict::Pass(None);
    }
    let top = match checkout_paths(root, deadline) {
        Ok((top, _)) => top,
        Err(error) => return not_run(error),
    };
    if crate::shell::commit_command_running(state_dir, &crate::shell::workspace_identity(&top)) {
        return Verdict::Pass(None);
    }
    decide(state_dir, &top, deadline).unwrap_or_else(not_run)
}

fn decide(state_dir: &Path, top: &Path, deadline: Instant) -> Result<Verdict, crate::Error> {
    let mut files = diff(top, &["--cached"], &[], deadline)?;
    let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
    let entries = journal::entries_for(state_dir, top, &paths);
    if entries.is_empty() {
        return Ok(Verdict::Pass(None));
    }
    let writers = entries.iter().map(|entry| entry.session_id.as_str());
    let Some(live) = live_at(state_dir, top, writers, deadline)? else {
        return Ok(Verdict::Pass(None));
    };
    let (found, evidence) = live_lines(COMMITTER, top, &mut files, &entries, &live, deadline);
    let fields: Vec<&str> = evidence.iter().map(String::as_str).collect();
    if found.is_empty()
        || journal::told(
            state_dir,
            TOLD_AS,
            &crate::ids::wire_id("git-hook-held", &fields),
        )
    {
        return Ok(Verdict::Pass(None));
    }
    Ok(Verdict::Hold(message(&found)))
}

/// What the committer sees, at most `MESSAGE_BYTES`.
fn message(found: &Held) -> String {
    let first_path = found
        .values()
        .flat_map(|paths| paths.keys())
        .next()
        .map_or("", String::as_str);
    let named: Vec<String> = found
        .iter()
        .flat_map(|(session, paths)| {
            paths.iter().map(move |(path, where_)| {
                let spans: Vec<&str> = where_.iter().map(String::as_str).take(3).collect();
                format!("{path:?} {} (session {session})", spans.join(", "))
            })
        })
        .collect();
    let head = "langspan: this commit takes changes a live session made: ";
    let tail = format!(
        ". Run it again to commit anyway, or unstage with: git restore --staged {}, or commit only a session's lines with: langspan commit --mine --session ID",
        quote(first_path)
    );
    let mut list = named.join("; ");
    let room = MESSAGE_BYTES.saturating_sub(head.len() + tail.len() + 3);
    if list.len() > room {
        list.truncate(list.floor_char_boundary(room));
        list.push_str("...");
    }
    format!("{head}{list}{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_push_file_that_is_ours_to_the_last_byte_is_left_out() {
        let (binary, state) = (Path::new("/a b/langspan"), Path::new("/state"));
        let command = hook_command(PRE_PUSH, binary, state);
        let ours = hook_text(PRE_PUSH, &format!("{command} {FILE}"));
        assert!(is_written_by_langspan(&ours));
        for theirs in [
            String::new(),
            format!("{ours}make test\n"),
            ours.replace("#!/bin/sh\n", "#!/bin/sh\nmake test\n"),
            ours.replace("return 1", "make test; return 1"),
            ours.replace("/state", "/state' $(make test) '"),
            format!("#!/bin/sh\n{MARKER}\n{}", lines_to_add(binary, state)),
        ] {
            assert!(!is_written_by_langspan(&theirs), "{theirs}");
        }
    }
}
