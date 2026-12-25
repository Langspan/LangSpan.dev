//! Read-only Git operations with bounded output and a caller-owned deadline.
pub(crate) mod agents;
#[cfg(test)]
mod identity_tests;
pub(crate) mod index_times;
pub(crate) mod landing_policy;
pub mod line_writer;
pub mod observer;
pub(crate) mod oid;
pub(crate) mod own_checkout;
pub(crate) mod program;
pub mod remote;
pub(crate) mod sha1;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    time::Instant,
};

/// A branch or commit name supplied by the owner. It is passed to Git as a
/// revision, so it must not be readable as an option.
pub(crate) fn revision(name: &str) -> Result<&str, String> {
    if name.is_empty()
        || name.len() > 255
        || name.starts_with('-')
        || name.chars().any(|c| c.is_control() || c == ' ')
        || name.contains("..")
        || name.contains(['^', '~', ':', '?', '*', '[', '\\'])
    {
        return Err(format!(
            "{name:?} is not a plain branch or commit name; nothing was done"
        ));
    }
    Ok(name)
}

/// Why a Git operation failed, in the classes a caller acts on. Its text is
/// the message the operation gives people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitError {
    /// Git could not be started, or does not run on this platform.
    Unavailable(String),
    /// The caller's deadline passed before Git finished.
    TimedOut,
    /// Git ran and failed, or warned.
    Failed(String),
    /// Git's answer was not of the form asked for, or over its bound.
    Corrupt(String),
    /// A worktree file or Git's output could not be read.
    Io(String),
    /// The caller asked for something Git would read as something else.
    Invalid(String),
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TimedOut => f.write_str("Git operation deadline elapsed"),
            Self::Unavailable(message)
            | Self::Failed(message)
            | Self::Corrupt(message)
            | Self::Io(message)
            | Self::Invalid(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for GitError {}

impl From<String> for GitError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl From<&str> for GitError {
    fn from(message: &str) -> Self {
        Self::Failed(message.to_owned())
    }
}

impl From<GitError> for String {
    fn from(error: GitError) -> Self {
        error.to_string()
    }
}

fn corrupt(message: &str) -> GitError {
    GitError::Corrupt(message.to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub root: PathBuf,
    pub common_dir: PathBuf,
}

/// One Git process for both paths: `--path-format` leaves `--show-toplevel`,
/// which is absolute already, as it is.
const IDENTITY: [&str; 4] = [
    "rev-parse",
    "--show-toplevel",
    "--path-format=absolute",
    "--git-common-dir",
];

pub fn identity(cwd: &Path, deadline: Instant) -> Result<Identity, GitError> {
    identity_if_repository(cwd, deadline)?
        .ok_or_else(|| GitError::Failed("this folder is not in a Git repository".into()))
}

pub fn identity_if_repository(cwd: &Path, deadline: Instant) -> Result<Option<Identity>, GitError> {
    if let Some(identity) = own_checkout::identity(cwd, deadline) {
        return Ok(Some(identity));
    }
    let untranslated_git_messages: &[(&str, &std::ffi::OsStr)] =
        &[("LC_ALL", std::ffi::OsStr::new("C"))];
    let (status, paths, errors) = run(
        cwd,
        &IDENTITY,
        untranslated_git_messages,
        deadline,
        16 * 1024,
    )?;
    if status.code() == Some(128) && errors.starts_with(b"fatal: not a git repository") {
        return Ok(None);
    }
    if !status.success() {
        return Err(GitError::Failed(said(&errors)));
    }
    identity_from(cwd, &paths, deadline).map(Some)
}

/// The two lines `IDENTITY` prints. A path that holds a newline makes more
/// than two; each is then asked for alone.
fn identity_from(cwd: &Path, paths: &[u8], deadline: Instant) -> Result<Identity, GitError> {
    let path = |bytes: &[u8]| -> Result<PathBuf, GitError> {
        let text = std::str::from_utf8(bytes).map_err(|_| corrupt("Git path is not UTF-8"))?;
        let text = text.strip_suffix('\n').unwrap_or(text);
        fs::canonicalize(text)
            .map_err(|e| GitError::Io(format!("cannot resolve Git identity: {e}")))
    };
    let lines: Vec<&[u8]> = paths.split_inclusive(|byte| *byte == b'\n').collect();
    if let [root, common] = lines.as_slice() {
        return Ok(Identity {
            root: path(root)?,
            common_dir: path(common)?,
        });
    }
    let [verb, root, format, common] = IDENTITY;
    Ok(Identity {
        root: path(&output(cwd, &[verb, root], deadline, 8192)?)?,
        common_dir: path(&output(cwd, &[verb, format, common], deadline, 8192)?)?,
    })
}

/// `-c` arguments that switch off every filter driver configured for the
/// repository, so a Git command that may hash working files (`status`,
/// `add`) does not run a repository-specified clean or process program, and
/// a required filter that is not installed (Git LFS absent) is not an error.
/// Content is then hashed as the raw bytes on disk, as the observer reads it.
/// Only the driver names are read from the configuration, never the values.
pub fn filter_overrides(cwd: &Path, deadline: Instant) -> Result<Vec<String>, GitError> {
    settings(cwd, deadline).map(|settings| settings.no_filters)
}

pub(crate) struct Settings {
    pub(crate) no_filters: Vec<String>,
    /// Git may then take a file it left out as there once it is, and says
    /// nothing of it in the index.
    pub(crate) sparse: bool,
}

pub(crate) fn settings(cwd: &Path, deadline: Instant) -> Result<Settings, GitError> {
    let (status, bytes) = run_with_env(
        cwd,
        &[
            "config",
            "--null",
            "--name-only",
            "--get-regexp",
            r"^(filter\.|core\.sparsecheckout$)",
        ],
        &[],
        deadline,
        64 * 1024,
    )?;
    match status.code() {
        Some(0) => {}
        Some(1) => {}
        _ => {
            return Err(GitError::Failed(
                "Git could not list the configured filters".into(),
            ));
        }
    }
    let mut names = std::collections::BTreeSet::new();
    let mut sparse = false;
    for record in bytes.split(|byte| *byte == 0).filter(|r| !r.is_empty()) {
        if record == b"core.sparsecheckout" {
            sparse = true;
            continue;
        }
        let key =
            std::str::from_utf8(record).map_err(|_| corrupt("Git filter name is not UTF-8"))?;
        let name = key
            .strip_prefix("filter.")
            .and_then(|rest| rest.rsplit_once('.'))
            .map(|(name, _)| name)
            .filter(|name| !name.is_empty() && !name.contains(['\n', '=']))
            .ok_or_else(|| corrupt("Git filter configuration is malformed"))?;
        names.insert(name.to_owned());
        if names.len() > 64 {
            return Err(corrupt("more than 64 Git filter drivers are configured"));
        }
    }
    let mut no_filters = Vec::new();
    for name in names {
        for setting in ["clean=", "smudge=", "process=", "required=false"] {
            no_filters.push("-c".to_owned());
            no_filters.push(format!("filter.{name}.{setting}"));
        }
    }
    Ok(Settings { no_filters, sparse })
}

pub fn output(
    cwd: &Path,
    args: &[&str],
    deadline: Instant,
    limit: usize,
) -> Result<Vec<u8>, GitError> {
    output_with_env(cwd, args, &[], deadline, limit)
}

/// As `output`, with extra environment for the Git process. Used only by the
/// paths that write LangSpan's own objects and refs.
pub(crate) fn output_with_env(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    deadline: Instant,
    limit: usize,
) -> Result<Vec<u8>, GitError> {
    let (status, bytes) = run_with_env(cwd, args, env, deadline, limit)?;
    if status.success() {
        return Ok(bytes);
    }
    Err(unanswered(args, status))
}

/// Repository-controlled stderr can contain private values; it is not relayed.
pub(crate) fn unanswered(args: &[&str], status: std::process::ExitStatus) -> GitError {
    GitError::Failed(format!(
        "read-only Git operation `git {}` failed ({status}); check repository state",
        args.first().copied().unwrap_or_default()
    ))
}

fn warned() -> GitError {
    GitError::Failed(
        "read-only Git operation emitted a warning; observation is incomplete, check repository state"
            .into(),
    )
}

/// Run Git and return its exit status with its bounded standard output, for
/// the commands whose non-zero exit is an answer rather than a failure
/// (`merge-tree` reporting conflicts, `merge-base --is-ancestor`).
pub fn run_with_env(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    deadline: Instant,
    limit: usize,
) -> Result<(std::process::ExitStatus, Vec<u8>), GitError> {
    let (status, bytes, errors) = run_with_errors(cwd, args, env, deadline, limit)?;
    if status.success() && !errors.is_empty() {
        return Err(warned());
    }
    Ok((status, bytes))
}

/// As `run_with_env`, also returning the end of Git's standard error, for a
/// caller that relays it on failure through `said`. A warning on success is
/// returned, not an error.
pub fn run_with_errors(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    deadline: Instant,
    limit: usize,
) -> Result<Ran, GitError> {
    run(cwd, args, env, deadline, limit)
}

/// As `run_with_env`, with `input` on Git's standard input.
pub(crate) fn run_with_input(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    input: String,
    deadline: Instant,
    limit: usize,
) -> Result<(std::process::ExitStatus, Vec<u8>), GitError> {
    run_holding(cwd, args, env, fed(input)?, (deadline, limit))
        .map(|(status, output, _)| (status, output))
}

/// Git holds `input` open for as long as it lives, also when this process is killed.
pub(crate) fn run_holding(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    input: std::process::Stdio,
    limits: (Instant, usize),
) -> Result<Ran, GitError> {
    agents::run(cwd, args, env, input, limits, Locks::None)
}

fn fed(input: String) -> Result<std::process::Stdio, GitError> {
    use std::io::Write;
    let io = |error: io::Error| GitError::Io(error.to_string());
    let (reader, mut writer) = io::pipe().map_err(io)?;
    std::thread::Builder::new()
        .spawn(move || writer.write_all(input.as_bytes()))
        .map_err(io)?;
    Ok(reader.into())
}

/// What `each` makes of every one of `blobs`, one at a time in memory, and
/// `None` for one that Git does not have.
pub(crate) fn each_blob<T: Send + 'static>(
    root: &Path,
    options: &[&str],
    blobs: Vec<String>,
    deadline: Instant,
    each: impl Fn(Vec<u8>) -> T + Send + 'static,
) -> Result<Vec<Option<T>>, GitError> {
    use std::io::{BufRead, Write};
    if blobs.is_empty() {
        return Ok(Vec::new());
    }
    if Instant::now() >= deadline {
        return Err(GitError::TimedOut);
    }
    let read = crate::process::bounded::exchange_with_status(
        Path::new("git"),
        |command| {
            command.args(["--no-optional-locks", "-C"]).arg(root);
            command
                .args(options)
                .args(["cat-file", "--batch", "--buffer"]);
            command.env("GIT_TERMINAL_PROMPT", "0");
            command.env("GIT_NO_LAZY_FETCH", "1");
        },
        deadline,
        move |mut ask, answers| {
            let (count, asked) = (blobs.len(), blobs.join("\n") + "\n");
            std::thread::Builder::new().spawn(move || ask.write_all(asked.as_bytes()))?;
            let mut answers = io::BufReader::new(answers);
            let mut made = Vec::with_capacity(count);
            for _ in 0..count {
                let mut header = String::new();
                if answers.read_line(&mut header)? == 0 {
                    return Ok(None);
                }
                let Some((_, size)) = header.trim_end().split_once(" blob ") else {
                    if !header.ends_with(" missing\n") {
                        return Err("Git answered something else than a blob".into());
                    }
                    made.push(None);
                    continue;
                };
                let size: usize = size.parse()?;
                let mut content = Vec::with_capacity(size + 1);
                let mut answer = answers.by_ref().take(size as u64 + 1);
                answer.read_to_end(&mut content)?;
                if content.pop() != Some(b'\n') || content.len() != size {
                    return Ok(None);
                }
                made.push(Some(each(content)));
            }
            Ok(Some(made))
        },
    );
    let (made, status) = read.map_err(|error| GitError::Io(error.to_string()))?;
    let status = status.ok_or(GitError::TimedOut)?;
    if status.code().is_none() {
        return Err(unanswered(&["cat-file"], status));
    }
    made.filter(|_| status.success())
        .ok_or_else(|| corrupt("Git could not read a complete blob"))
}

/// The file Git runs as the hook `name` at `dir`, and whether it is inside the
/// repository's Git directory; `None` outside a repository. `core.hooksPath`
/// or a link may lead to a tracked folder or one that repositories share.
pub(crate) fn hook_place(
    dir: &Path,
    name: &str,
    deadline: Instant,
) -> Result<Option<(PathBuf, bool)>, GitError> {
    let args = [
        "rev-parse",
        "--path-format=absolute",
        "--git-common-dir",
        "--git-path",
        "hooks",
    ];
    let (status, places) = run_with_env(dir, &args, &[], deadline, 64 * 1024)?;
    let places = String::from_utf8_lossy(&places);
    let Some((git, path)) = places
        .trim_end()
        .split_once('\n')
        .filter(|_| status.success())
    else {
        return Ok(None);
    };
    let path = Path::new(path).join(name);
    let real = path
        .ancestors()
        .skip(1)
        .find_map(|there| there.canonicalize().ok());
    let git = Path::new(git).canonicalize().ok();
    let inside = real
        .zip(git)
        .is_some_and(|(real, git)| real.starts_with(git));
    Ok(Some((path, inside)))
}

/// Whether this machine has one Git, so that a shell with another `PATH` than
/// this process finds the same.
pub(crate) fn only_one() -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let usual = ["/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"];
    let found: std::collections::BTreeSet<PathBuf> = std::env::split_paths(&path)
        .chain(usual.map(PathBuf::from))
        .filter_map(|dir| {
            dir.join(format!("git{}", std::env::consts::EXE_SUFFIX))
                .canonicalize()
                .ok()
        })
        .collect();
    found.len() <= 1
}

pub(crate) fn run_hook(
    root: &Path,
    name: &str,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    timeout: std::time::Duration,
) -> io::Result<Option<std::process::ExitStatus>> {
    crate::process::bounded::run_to_stderr(
        Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["hook", "run", "--ignore-missing", name, "--"])
            .args(args)
            .envs(env.iter().copied()),
        timeout,
    )
}

/// The setting a landing pushes with: its commits passed their check, so
/// LangSpan's own `pre-push` hook lets them through. The owner's still run.
pub(crate) const PUSH_CHECKED: &str = "hook.langspan.enabled=false";

/// The SSH command used for network Git when the owner has not chosen one:
/// fail instead of asking for a passphrase or a host-key confirmation.
/// Keys from an agent still work.
pub(crate) const BATCH_SSH: &str = "ssh -o BatchMode=yes";
/// What Git runs when it would ask a person for a username or password: a
/// command that fails, so Git gives up at once. Credential helpers are asked
/// before it and still answer.
pub(crate) const NO_ASKPASS: &str = "/usr/bin/false";

pub fn run_as_the_agent() {
    agents::run_as_the_agent();
}

pub(crate) fn is_on(value: Option<&str>) -> bool {
    let off = ["false", "no", "off", "0", ""];
    value.is_none_or(|value| !off.contains(&&*value.to_lowercase()))
}

/// As `run_with_env`, for commands that talk to a remote. A server may print
/// progress or notices on standard error when nothing is wrong, so only the
/// exit status decides.
///
/// Nothing may wait for a person: there is no terminal prompt, no askpass
/// program, and SSH runs in batch mode unless the owner set their own
/// `GIT_SSH_COMMAND`, `GIT_SSH` or `core.sshCommand`, which is then left in
/// charge (and is responsible for not prompting).
pub fn run_network(
    cwd: &Path,
    args: &[&str],
    deadline: Instant,
) -> Result<std::process::ExitStatus, GitError> {
    network(cwd, args, deadline).map(|(status, _)| status)
}

/// The most of Git's own words kept from a failed network command.
pub const SAID_LIMIT: usize = 1024;

/// As `run_network`, also returning the end of what Git and the server wrote
/// on standard error (see `said`). It is the server's text, so a caller
/// relays it labeled as Git's and decides nothing from it but whether a
/// refusal is permanent.
pub fn network(
    cwd: &Path,
    args: &[&str],
    deadline: Instant,
) -> Result<(std::process::ExitStatus, String), GitError> {
    network_run(cwd, args, deadline, 64 * 1024).map(|(status, _, errors)| (status, said(&errors)))
}

/// As `network` at `root`, run in `cwd` with settings of the caller's own in the environment.
pub(crate) fn network_in(
    (root, cwd): (&Path, &Path),
    args: &[&str],
    env: &[(&'static str, &std::ffi::OsStr)],
    deadline: Instant,
) -> Result<(std::process::ExitStatus, String), GitError> {
    let env = [&network_env(root, deadline)?, env].concat();
    run(cwd, args, &env, deadline, 64 * 1024).map(|(status, _, errors)| (status, said(&errors)))
}

/// As `network_output` in the C locale, which also reaches the hooks, credential helpers and ssh it runs.
pub(crate) fn network_output_in_c(
    cwd: &Path,
    args: &[&str],
    deadline: Instant,
    limit: usize,
) -> Result<(std::process::ExitStatus, Vec<u8>, String), GitError> {
    let mut env = network_env(cwd, deadline)?;
    env.extend([
        ("LC_ALL", "C".as_ref()),
        ("LANG", "C".as_ref()),
        ("LANGUAGE", "".as_ref()),
    ]);
    run(cwd, args, &env, deadline, limit)
        .map(|(status, output, errors)| (status, output, said(&errors)))
}

/// One network Git command: no credential prompt, SSH in batch mode unless
/// the owner chose their own command.
fn network_run(
    cwd: &Path,
    args: &[&str],
    deadline: Instant,
    limit: usize,
) -> Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>), GitError> {
    run(cwd, args, &network_env(cwd, deadline)?, deadline, limit)
}

fn network_env(
    cwd: &Path,
    deadline: Instant,
) -> Result<Vec<(&'static str, &'static std::ffi::OsStr)>, GitError> {
    let mut env = vec![("GIT_ASKPASS", NO_ASKPASS.as_ref())];
    if !owner_ssh(cwd, deadline)? {
        env.push(("GIT_SSH_COMMAND", BATCH_SSH.as_ref()));
    }
    Ok(env)
}

/// Git's refusal text in a form fit for a log line and an error message: its
/// last six non-empty lines joined with ` | `, control characters removed,
/// likely secrets (a URL's `user:pass`, token shapes) replaced by the same
/// redaction every recorded text gets, and at most `SAID_LIMIT` bytes from
/// the end.
pub fn said(errors: &[u8]) -> String {
    const LINES: usize = 6;
    let text = String::from_utf8_lossy(errors);
    let lines: Vec<String> = text
        .split(['\n', '\r'])
        .map(|line| {
            line.chars()
                .filter(|c| !c.is_control() || *c == '\t')
                .collect::<String>()
                .trim()
                .to_owned()
        })
        .filter(|line| !line.is_empty())
        .collect();
    let mut kept =
        crate::text::redact::redact(&lines[lines.len().saturating_sub(LINES)..].join(" | "));
    if kept.len() > SAID_LIMIT {
        let mut start = kept.len() - SAID_LIMIT;
        while !kept.is_char_boundary(start) {
            start += 1;
        }
        kept = format!("...{}", &kept[start..]);
    }
    kept
}

static OWNER_SSH: Mutex<Option<BTreeMap<PathBuf, bool>>> = Mutex::new(None);

pub(crate) fn forget_owner_ssh() {
    if let Ok(mut asked) = OWNER_SSH.lock() {
        *asked = Some(BTreeMap::new());
    }
}

/// Whether the owner chose the SSH command Git uses in this repository.
fn owner_ssh(cwd: &Path, deadline: Instant) -> Result<bool, GitError> {
    let place = own_checkout::identity(cwd, deadline).map(|found| found.common_dir);
    let place = place.unwrap_or_else(|| cwd.to_owned());
    let known = OWNER_SSH.lock().ok();
    if let Some(owners) = known.and_then(|asked| asked.as_ref()?.get(&place).copied()) {
        return Ok(owners);
    }
    let owners = ask_owner_ssh(cwd, deadline)?;
    if let Ok(mut asked) = OWNER_SSH.lock()
        && let Some(asked) = asked.as_mut()
    {
        asked.insert(place, owners);
    }
    Ok(owners)
}

fn ask_owner_ssh(cwd: &Path, deadline: Instant) -> Result<bool, GitError> {
    if std::env::var_os("GIT_SSH_COMMAND").is_some() || std::env::var_os("GIT_SSH").is_some() {
        return Ok(true);
    }
    let (status, value) = run_with_env(
        cwd,
        &["config", "--get", "core.sshCommand"],
        &[],
        deadline,
        8192,
    )?;
    Ok(status.success() && !value.trim_ascii().is_empty())
}

/// Where each of `paths` in the worktree at `changed` stands against the
/// checkout at `base` (issue #217): `Uncommitted` while the file differs from
/// its `HEAD`, else `Unmerged` while `base`'s `HEAD` has another version and
/// lacks a commit that touches the path. `--no-filters`: no program that the
/// repository configures runs. At most five processes, one for each file whose
/// CRLF line endings are compared (`crlf_committed`), and one for each file when
/// Git cannot hash them together. A file that fails costs only its own answer.
pub fn standings(
    changed: &Path,
    paths: &[&str],
    base: &Path,
    deadline: Instant,
) -> Result<Vec<Result<langspan_core::Standing, GitError>>, GitError> {
    use langspan_core::Standing;
    let present: Vec<Result<bool, GitError>> =
        paths.iter().map(|path| hashable(changed, path)).collect();
    let chosen = |wanted: fn(&bool) -> bool| -> Vec<&str> {
        let judged = paths.iter().zip(&present);
        judged
            .filter(|(_, present)| present.as_ref().is_ok_and(wanted))
            .map(|(path, _)| *path)
            .collect()
    };
    let (asked, files) = (chosen(|_| true), chosen(|present| *present));
    if asked.is_empty() {
        return Ok((present.into_iter())
            .map(|present| present.map(|_| Standing::Uncommitted))
            .collect());
    }
    let head = output(changed, &["rev-parse", "--verify", "HEAD"], deadline, 256)?;
    let head = object_id(&head)?;
    let committed = blobs(changed, &head, &asked, deadline)?;
    let hash = |files: &[&str]| -> Result<Vec<String>, GitError> {
        let asked = ["hash-object", "--no-filters", "--"];
        let hashed = with_paths(changed, &asked, files, deadline)?;
        let hashed = hashed.split(|byte| *byte == b'\n').take(files.len());
        hashed.map(object_id).collect()
    };
    let hashed: Vec<Result<String, GitError>> = match hash(&files) {
        Ok(together) => together.into_iter().map(Ok).collect(),
        Err(_) => (files.iter())
            .map(|path| hash(&[path]).map(|mut one| one.remove(0)))
            .collect(),
    };
    let working: BTreeMap<&str, Result<String, GitError>> = files.into_iter().zip(hashed).collect();
    let leaving_time_for_base =
        Instant::now() + deadline.saturating_duration_since(Instant::now()) / 2;
    let (mut settled, mut failed) = (Vec::new(), BTreeMap::new());
    for path in asked {
        let same = match (committed.get(path), working.get(path)) {
            (_, Some(Err(error))) => Err(error.clone()),
            (Some(blob), Some(Ok(file))) if blob != file => {
                crlf_committed(changed, path, blob, leaving_time_for_base)
            }
            (blob, file) => Ok(blob == file.and_then(|file| file.as_ref().ok())),
        };
        match same {
            Ok(true) => settled.push(path),
            Ok(false) => {}
            Err(error) => {
                failed.insert(path, error);
            }
        }
    }
    let in_base = blobs(base, "HEAD", &settled, deadline)?;
    let ahead: Vec<&str> = (settled.iter().copied())
        .filter(|path| in_base.get(*path) != committed.get(*path))
        .collect();
    let log = [
        "--literal-pathspecs",
        "log",
        "--no-show-signature",
        "--no-follow",
        "--no-renames",
        "-c",
        "--format=",
        "--name-only",
        "--relative",
        "-z",
        head.as_str(),
        "--not",
        "HEAD",
        "--",
    ];
    let unmerged = with_paths(base, &log, &ahead, deadline)?;
    let unmerged: BTreeSet<&[u8]> = unmerged.split(|byte| *byte == 0).collect();
    Ok((paths.iter().zip(present))
        .map(|(path, present)| {
            present?;
            if let Some(error) = failed.get(path) {
                return Err(error.clone());
            }
            Ok(if !settled.contains(path) {
                Standing::Uncommitted
            } else if unmerged.contains(path.as_bytes()) {
                Standing::Unmerged
            } else {
                Standing::Merged
            })
        })
        .collect())
}

/// `hash-object` would follow a symbolic link, and a device or FIFO has no
/// content to compare.
fn hashable(root: &Path, path: &str) -> Result<bool, GitError> {
    if path.is_empty() || path.starts_with(['-', '/']) || path.contains(['\n', '\0']) {
        return Err(GitError::Invalid("not a worktree-relative path".into()));
    }
    match fs::symlink_metadata(root.join(path)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(GitError::Io(format!(
            "cannot read the worktree's file: {error}"
        ))),
        Ok(metadata) if metadata.is_file() => Ok(true),
        Ok(_) => Err(GitError::Invalid(
            "the worktree's file is not a regular file".into(),
        )),
    }
}

fn object_id(bytes: &[u8]) -> Result<String, GitError> {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| oid::Oid::parse(text.trim_end_matches('\n')).ok())
        .map(String::from)
        .ok_or_else(|| corrupt("Git did not answer with an object ID"))
}

fn with_paths(
    cwd: &Path,
    args: &[&str],
    paths: &[&str],
    deadline: Instant,
) -> Result<Vec<u8>, GitError> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    output(cwd, &[args, paths].concat(), deadline, 1 << 20)
}

fn blobs(
    cwd: &Path,
    commit: &str,
    paths: &[&str],
    deadline: Instant,
) -> Result<BTreeMap<String, String>, GitError> {
    let listed = with_paths(cwd, &["ls-tree", "-z", commit, "--"], paths, deadline)?;
    let entries = listed
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty());
    entries
        .map(|entry| {
            let entry = std::str::from_utf8(entry).ok();
            let (about, path) = (entry.and_then(|entry| entry.split_once('\t')))
                .ok_or_else(|| corrupt("Git listed a tree entry without a path"))?;
            let id = about.rsplit(' ').next().unwrap_or_default();
            Ok((path.to_owned(), object_id(id.as_bytes())?))
        })
        .collect()
}

/// The most bytes `crlf_committed` reads from the working file and the blob.
const CRLF_COMPARE_LIMIT: usize = 1 << 20;

/// Whether the working file at `path` equals the `HEAD` blob `blob` once its
/// CRLF line endings become LF: Git's built-in normalization under
/// `core.autocrlf` or a `text`/`eol=crlf` attribute stores LF while the clean
/// file on disk keeps CRLF. Done here rather than by Git, so no
/// repository-configured filter program runs. A file without CRLF, or either
/// side over `CRLF_COMPARE_LIMIT`, is not equal. At most one Git process
/// (`cat-file blob`), within `deadline`.
fn crlf_committed(
    changed: &Path,
    path: &str,
    blob: &str,
    deadline: Instant,
) -> Result<bool, GitError> {
    let mut working = Vec::new();
    let mut options = fs::OpenOptions::new();
    options.read(true);
    // `standings` saw a regular file; do not follow a link swapped in since.
    std::os::unix::fs::OpenOptionsExt::custom_flags(
        &mut options,
        rustix::fs::OFlags::NOFOLLOW.bits() as i32,
    );
    options
        .open(changed.join(path))
        .and_then(|file| {
            file.take(CRLF_COMPARE_LIMIT as u64 + 1)
                .read_to_end(&mut working)
        })
        .map_err(|error| GitError::Io(format!("cannot read the worktree's file: {error}")))?;
    if working.len() > CRLF_COMPARE_LIMIT || !working.windows(2).any(|w| w == b"\r\n") {
        return Ok(false);
    }
    let mut normalized = Vec::with_capacity(working.len());
    let mut bytes = working.iter().peekable();
    while let Some(&byte) = bytes.next() {
        if byte == b'\r' && bytes.peek() == Some(&&b'\n') {
            continue;
        }
        normalized.push(byte);
    }
    match output(
        changed,
        &["cat-file", "blob", blob],
        deadline,
        normalized.len() + 1,
    ) {
        Ok(committed) => Ok(committed == normalized),
        Err(_) if Instant::now() < deadline => Ok(false),
        Err(error) => Err(error),
    }
}

/// Exit status, standard output and standard error of one Git process.
pub type Ran = (std::process::ExitStatus, Vec<u8>, Vec<u8>);

/// Git settings every combination uses, whatever the owner's configuration:
/// the result, and so the evidence for it, does not depend on them. Renames
/// are followed, bounded: inexact renames are looked for among at most 1000
/// files on each side (exact renames are always found). Conflicts are
/// marked in the plain two-sided style that
/// `checks::integrate::hunks` reads.
pub(crate) const MERGE_SETTINGS: [&str; 8] = [
    "-c",
    "merge.renames=true",
    "-c",
    "merge.conflictStyle=merge",
    "-c",
    "merge.renameLimit=1000",
    "-c",
    "diff.renameLimit=1000",
];

/// One Git process. Standard error keeps only its last 8 KiB, so a chatty
/// command cannot fill the pipe or memory; the end is where Git says why it
/// failed. The caller decides what a non-empty one means.
fn run(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    deadline: Instant,
    limit: usize,
) -> Result<Ran, GitError> {
    run_locking(cwd, args, env, deadline, limit, Locks::None)
}

/// Whether Git may write back what it learned, to the index it was given.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Locks {
    None,
    Optional,
}

pub(crate) fn run_locking(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    deadline: Instant,
    limit: usize,
    locks: Locks,
) -> Result<Ran, GitError> {
    let input = std::process::Stdio::null();
    agents::run(cwd, args, env, input, (deadline, limit), locks)
}

fn start(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    input: std::process::Stdio,
    (deadline, limit): (Instant, usize),
    locks: Locks,
) -> Result<Ran, GitError> {
    use crate::process::bounded::{self, BoundedOutput, Capture, RunError};
    if Instant::now() >= deadline {
        return Err(GitError::TimedOut);
    }
    let mut command = crate::process::git::command();
    command
        .args((locks == Locks::None).then_some("--no-optional-locks"))
        .arg("-C")
        .arg(cwd)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .envs((locks != Locks::None).then_some(("GIT_OPTIONAL_LOCKS", "1")))
        .envs(env.iter().copied());
    match bounded::run_with_input(
        &mut command,
        input,
        deadline,
        Capture::Complete(limit),
        Capture::Tail(8192),
    ) {
        Ok(BoundedOutput::Exited {
            status,
            stdout,
            stderr,
        }) => Ok((status, stdout, stderr)),
        Ok(BoundedOutput::TimedOut) => Err(GitError::TimedOut),
        Err(RunError::Spawn(e)) => Err(GitError::Unavailable(format!(
            "cannot start read-only Git operation: {e}"
        ))),
        Err(RunError::Overflow) => Err(corrupt(
            "Git output exceeded its size bound; observation is incomplete",
        )),
        Err(RunError::Read(e)) => Err(GitError::Io(format!("cannot read Git output: {e}"))),
        Err(RunError::Wait(e)) => Err(GitError::Io(e.to_string())),
    }
}

/// Hand each NUL-ended record of Git's answer, however long that is, to `each`.
pub(crate) fn records(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    deadline: Instant,
    mut each: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), GitError> {
    let (status, bytes, errors) = run_with_errors(cwd, args, env, deadline, usize::MAX)?;
    if !status.success() {
        return Err(unanswered(args, status));
    }
    if !errors.is_empty() {
        return Err(warned());
    }
    for record in bytes.split_inclusive(|byte| *byte == 0) {
        let whole = record.strip_suffix(b"\0");
        each(whole.ok_or_else(|| corrupt("Git NUL enumeration is incomplete"))?)
            .map_err(GitError::Corrupt)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/support/git.rs"]
pub mod test_support;

/// Process tests: what they check is how a real Git child's
/// pipes and deadline are handled, which only the operating system shows.
#[cfg(test)]
mod run_tests {
    use super::{GitError, run};
    use std::{
        path::Path,
        time::{Duration, Instant},
    };

    #[test]
    fn output_over_its_bound_fails_without_waiting_for_the_deadline() {
        let started = Instant::now();
        let deadline = started + Duration::from_secs(60);
        let error = run(Path::new("."), &["version"], &[], deadline, 4).unwrap_err();
        assert!(matches!(error, GitError::Corrupt(_)), "{error:?}");
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    /// Both pipes fill at once: neither blocks the other, and standard
    /// error keeps only its last 8 KiB.
    #[test]
    fn a_full_error_pipe_does_not_hold_up_the_output() {
        let alias = "alias.noisy=!yes error | head -c 200000 >&2; echo done";
        let deadline = Instant::now() + Duration::from_secs(60);
        let (status, bytes, errors) =
            run(Path::new("."), &["-c", alias, "noisy"], &[], deadline, 64).unwrap();
        assert!(status.success(), "{status:?}");
        assert_eq!(bytes, b"done\n");
        assert_eq!(errors.len(), 8192);
    }

    /// The wrong outcome waits 30 seconds for the child; the limit stays far
    /// from it.
    #[test]
    fn a_child_that_outlives_its_deadline_is_stopped() {
        let started = Instant::now();
        let deadline = started + Duration::from_millis(500);
        let alias = "alias.hang=!sleep 30";
        let error = run(Path::new("."), &["-c", alias, "hang"], &[], deadline, 64).unwrap_err();
        assert_eq!(error, GitError::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(20));
    }
}

#[cfg(test)]
mod tests {
    use super::{GitError, standings};
    use langspan_core::Standing;
    use std::{
        fs,
        path::{Path, PathBuf},
        process::Command,
        time::{Duration, Instant},
    };

    fn standing(
        changed: &Path,
        path: &str,
        base: &Path,
        deadline: Instant,
    ) -> Result<Standing, GitError> {
        standings(changed, &[path], base, deadline)?.remove(0)
    }

    fn git(root: &Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// A repository on `main` with `a.rs` and `b.rs` committed, and a linked
    /// worktree of it on `feature`. Removed when dropped.
    struct Repo {
        base: PathBuf,
    }

    impl Repo {
        fn new(name: &str) -> Self {
            let base = fs::canonicalize(std::env::temp_dir())
                .unwrap()
                .join(format!("ls-standing-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&base);
            let main = base.join("main");
            fs::create_dir_all(&main).unwrap();
            fs::write(main.join("a.rs"), "pub fn a() {}\n").unwrap();
            fs::write(main.join("b.rs"), "pub fn b() {}\n").unwrap();
            git(&main, &["init", "--quiet", "--initial-branch=main"]);
            git(&main, &["add", "."]);
            git(&main, &["commit", "--quiet", "-m", "init"]);
            let tree = base.join("tree");
            git(
                &main,
                &[
                    "worktree",
                    "add",
                    "--quiet",
                    "-b",
                    "feature",
                    tree.to_str().unwrap(),
                ],
            );
            Self { base }
        }
        fn main(&self) -> PathBuf {
            self.base.join("main")
        }
        fn tree(&self) -> PathBuf {
            self.base.join("tree")
        }
        fn of(&self, path: &str) -> Result<Standing, super::GitError> {
            standing(
                &self.tree(),
                path,
                &self.main(),
                Instant::now() + Duration::from_secs(10),
            )
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    #[test]
    fn a_change_is_uncommitted_then_unmerged_then_merged() {
        let repo = Repo::new("cycle");
        let tree = repo.tree();
        assert_eq!(repo.of("a.rs"), Ok(Standing::Merged));
        fs::write(tree.join("a.rs"), "pub fn renamed() {}\n").unwrap();
        assert_eq!(repo.of("a.rs"), Ok(Standing::Uncommitted));
        git(&tree, &["add", "a.rs"]);
        assert_eq!(repo.of("a.rs"), Ok(Standing::Uncommitted));
        git(&tree, &["commit", "--quiet", "-m", "rename"]);
        assert_eq!(repo.of("a.rs"), Ok(Standing::Unmerged));
        fs::write(tree.join("b.rs"), "pub fn b(x: u8) {}\n").unwrap();
        git(&tree, &["commit", "--quiet", "-am", "b"]);
        assert_eq!(repo.of("a.rs"), Ok(Standing::Unmerged));
        git(&repo.main(), &["merge", "--quiet", "--no-edit", "feature"]);
        assert_eq!(repo.of("a.rs"), Ok(Standing::Merged));
    }

    #[test]
    fn a_new_or_deleted_file_is_judged_by_its_commit() {
        let repo = Repo::new("files");
        let tree = repo.tree();
        fs::write(tree.join("new.rs"), "pub fn new() {}\n").unwrap();
        assert_eq!(repo.of("new.rs"), Ok(Standing::Uncommitted));
        fs::remove_file(tree.join("b.rs")).unwrap();
        assert_eq!(repo.of("b.rs"), Ok(Standing::Uncommitted));
        git(&tree, &["commit", "--quiet", "-am", "remove b"]);
        assert_eq!(repo.of("b.rs"), Ok(Standing::Unmerged));
        assert_eq!(repo.of("never.rs"), Ok(Standing::Merged), "nothing to tell");
    }

    #[test]
    fn every_file_of_a_folder_is_judged_in_one_go() {
        let repo = Repo::new("many");
        let (main, tree) = (repo.main(), repo.tree());
        for file in ["merged.rs", "squashed.rs", "ahead.rs", "own.rs", "open.rs"] {
            fs::write(tree.join(file), "pub fn first() {}\n").unwrap();
        }
        git(&tree, &["add", "merged.rs"]);
        git(&tree, &["commit", "--quiet", "-m", "merged"]);
        git(&main, &["merge", "--quiet", "--no-edit", "feature"]);
        fs::write(main.join("merged.rs"), "pub fn later() {}\n").unwrap();
        fs::write(main.join("squashed.rs"), "pub fn first() {}\n").unwrap();
        fs::write(main.join("ahead.rs"), "pub fn theirs() {}\n").unwrap();
        git(&main, &["add", "."]);
        git(&main, &["commit", "--quiet", "-m", "main goes on"]);
        git(&tree, &["add", "squashed.rs", "ahead.rs", "own.rs"]);
        git(&tree, &["commit", "--quiet", "-m", "more"]);
        let files = [
            "open.rs",
            "own.rs",
            "ahead.rs",
            "squashed.rs",
            "merged.rs",
            "-x",
        ];
        let until = Instant::now() + Duration::from_secs(10);
        let judged = standings(&tree, &files, &main, until).unwrap();
        let judged: Vec<Option<Standing>> = judged.into_iter().map(Result::ok).collect();
        let expected = [
            Standing::Uncommitted,
            Standing::Unmerged,
            Standing::Unmerged,
            Standing::Merged,
            Standing::Merged,
        ]
        .map(Some);
        assert_eq!(judged[..5], expected);
        assert_eq!(judged[5], None);
    }

    #[test]
    fn a_file_git_cannot_hash_costs_only_its_own_answer() {
        use std::os::unix::fs::PermissionsExt;
        let repo = Repo::new("unreadable");
        let tree = repo.tree();
        fs::write(tree.join("a.rs"), "pub fn renamed() {}\n").unwrap();
        git(&tree, &["commit", "--quiet", "-am", "rename"]);
        fs::write(tree.join("b.rs"), "pub fn mine() {}\n").unwrap();
        fs::set_permissions(tree.join("b.rs"), fs::Permissions::from_mode(0o000)).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        let judged = standings(&tree, &["b.rs", "a.rs"], &repo.main(), until).unwrap();
        assert!(judged[0].is_err(), "{judged:?}");
        assert_eq!(judged[1], Ok(Standing::Unmerged));
    }

    #[test]
    fn a_workspace_below_the_top_of_its_repository_is_judged_the_same() {
        let repo = Repo::new("below");
        let (main, tree) = (repo.main().join("sub"), repo.tree().join("sub"));
        fs::create_dir(&main).unwrap();
        fs::create_dir(&tree).unwrap();
        fs::write(tree.join("own.rs"), "pub fn own() {}\n").unwrap();
        git(&tree, &["add", "own.rs"]);
        git(&tree, &["commit", "--quiet", "-m", "own"]);
        let until = Instant::now() + Duration::from_secs(10);
        assert_eq!(
            standing(&tree, "own.rs", &main, until),
            Ok(Standing::Unmerged)
        );
    }

    #[test]
    fn a_committed_file_with_crlf_on_disk_and_lf_in_head_is_committed() {
        let repo = Repo::new("crlf");
        let tree = repo.tree();
        git(&tree, &["config", "core.autocrlf", "true"]);
        fs::write(tree.join("a.rs"), "pub fn renamed() {}\r\nfn x() {}\r\n").unwrap();
        git(&tree, &["commit", "--quiet", "-am", "rename"]);
        assert_eq!(repo.of("a.rs"), Ok(Standing::Unmerged));
        fs::write(tree.join("a.rs"), "pub fn again() {}\r\nfn x() {}\r\n").unwrap();
        assert_eq!(repo.of("a.rs"), Ok(Standing::Uncommitted));
        fs::write(tree.join("a.rs"), "pub fn renamed() {}\r\n").unwrap();
        assert_eq!(repo.of("a.rs"), Ok(Standing::Uncommitted));
    }

    #[test]
    fn a_path_with_glob_characters_is_matched_literally() {
        let repo = Repo::new("glob");
        let tree = repo.tree();
        fs::create_dir_all(tree.join("src/[id]")).unwrap();
        fs::create_dir_all(tree.join("src/i")).unwrap();
        fs::write(tree.join("src/[id]/a.ts"), "export function renamed() {}\n").unwrap();
        git(&tree, &["add", "."]);
        git(&tree, &["commit", "--quiet", "-m", "rename"]);
        git(&repo.main(), &["merge", "--quiet", "--no-edit", "feature"]);
        fs::write(tree.join("src/i/a.ts"), "export const other = 1;\n").unwrap();
        git(&tree, &["add", "."]);
        git(&tree, &["commit", "--quiet", "-m", "other"]);
        assert_eq!(repo.of("src/[id]/a.ts"), Ok(Standing::Merged));
    }

    #[test]
    fn a_path_git_would_read_as_something_else_is_refused() {
        let repo = Repo::new("paths");
        for path in ["", "-a.rs", "/a.rs", "a\n.rs"] {
            assert!(repo.of(path).is_err(), "{path:?}");
        }
        std::os::unix::fs::symlink("/etc/hosts", repo.tree().join("link.rs")).unwrap();
        assert!(repo.of("link.rs").is_err());
        assert!(standing(&repo.tree(), "a.rs", &repo.main(), Instant::now()).is_err());
    }

    /// A process test: what it checks is the deadline of the Git child.
    #[test]
    fn a_past_deadline_is_timed_out_with_the_same_words() {
        let error = super::output(Path::new("."), &["version"], Instant::now(), 64).unwrap_err();
        assert_eq!(error, super::GitError::TimedOut);
        assert_eq!(error.to_string(), "Git operation deadline elapsed");
        let invalid = standing(Path::new("."), "-a", Path::new("."), Instant::now()).unwrap_err();
        assert!(
            matches!(&invalid, super::GitError::Invalid(_)),
            "{invalid:?}"
        );
        assert_eq!(invalid.to_string(), "not a worktree-relative path");
    }
}
