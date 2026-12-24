use crate::process::{bounded::poll_until, group::GroupCommand};
use std::{
    ffi::OsStr,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

pub(crate) const ON: &str = "on";
pub(crate) const CALLED: &str = "waiting";
pub(crate) const GIVEN: &str = "langspan-given";
pub(crate) const SESSION: &str = "langspan-session";
pub(crate) const PLAN: &str = "langspan-move";

pub(crate) fn folders(state_dir: &Path) -> PathBuf {
    state_dir.join("folders")
}

pub(crate) fn own_place(state_dir: &Path, common_dir: &Path) -> PathBuf {
    let id = crate::ids::wire_id("line", &[&common_dir.to_string_lossy()]);
    state_dir.join("line").join(id)
}

pub(crate) fn lines(state_dir: &Path) -> impl Iterator<Item = (PathBuf, PathBuf)> {
    let lines = fs::read_dir(state_dir.join("line")).into_iter().flatten();
    lines.flatten().filter_map(|line| {
        let root = fs::read_to_string(line.path().join(ON)).ok()?;
        let root = PathBuf::from(root);
        root.is_dir().then(|| (line.path(), root))
    })
}

pub(crate) enum Own {
    Ready(PathBuf),
    Soon(PathBuf),
}

fn git_dir(folder: &Path) -> Option<PathBuf> {
    let pointer = fs::read_to_string(folder.join(".git")).ok()?;
    Some(pointer.strip_prefix("gitdir: ")?.trim_end().into())
}

fn is_ready(folder: &Path) -> bool {
    git_dir(folder).is_some_and(|git| git.join(GIVEN).exists())
}

fn switched_on(state_dir: &Path, root: &Path) -> Option<PathBuf> {
    let git = root.join(".git");
    let own = git.is_dir().then(|| git.canonicalize().ok())??;
    let own = own_place(&std::path::absolute(state_dir).ok()?, &own);
    own.join(ON).exists().then_some(own)
}

pub(crate) fn freshen(state_dir: &Path, root: &Path) {
    if let Some(own) = switched_on(state_dir, root) {
        let _ = fs::write(own.join(CALLED), "");
    }
}

pub(crate) fn folder_for(
    state_dir: &Path,
    root: &Path,
    (session, caller, call): (&str, &str, &str),
    until: Instant,
) -> Option<Own> {
    let own = switched_on(state_dir, root)?;
    let state_dir = std::path::absolute(state_dir).ok()?;
    let short = |text: &str| {
        let mut digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(text.as_bytes()));
        digest.truncate(8);
        digest
    };
    let tool = session.split('.').next()?;
    let name = format!("{tool}-{}", short(session));
    let repository = root.file_name()?.to_string_lossy();
    let repository = format!("{repository}-{}", short(&own.to_string_lossy()));
    let folder = folders(&state_dir).join(repository).join(&name);
    let told_in = own.join(format!("{name}.told"));
    let ready = is_ready(&folder);
    let told = fs::read_to_string(&told_in).unwrap_or_default();
    let mut told = told.lines().filter_map(|line| line.split_once(' '));
    if ready && told.any(|(one, earlier)| one == caller && earlier != call) {
        return None;
    }
    if !ready {
        let _ = fs::remove_file(&told_in);
        let made = make(&state_dir, root, &folder, session, until);
        match made {
            Ok(true) => {}
            Ok(false) => return Some(Own::Soon(folder)),
            Err(why) => {
                warn("folder_not_made", root, &why);
                return None;
            }
        }
    }
    let told = fs::File::options().create(true).append(true).open(told_in);
    writeln!(told.ok()?, "{caller} {call}").ok()?;
    Some(Own::Ready(folder))
}

fn make(
    state_dir: &Path,
    root: &Path,
    folder: &Path,
    session: &str,
    until: Instant,
) -> Result<bool, crate::Error> {
    crate::fs::local::private_directory(folder.parent().ok_or("no parent")?)?;
    let form = ["folder".as_ref(), folder.as_os_str(), session.as_ref()];
    match line(state_dir, root, &form, until)? {
        None => Ok(false),
        Some((true, _)) => Ok(true),
        Some((false, why)) => Err(why.into()),
    }
}

fn line(
    state_dir: &Path,
    root: &Path,
    form: &[&OsStr],
    until: Instant,
) -> Result<Option<(bool, String)>, crate::Error> {
    let program = std::env::current_exe()?;
    let command = GroupCommand::configured(&program, |command| {
        command
            .arg("--state-dir")
            .arg(state_dir)
            .arg("line")
            .args(form)
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    });
    let mut command = command.spawn_detached()?;
    let ended = poll_until(until, Duration::from_millis(10), || command.try_wait())?;
    if ended.is_none() {
        return Ok(None);
    }
    let ended = command.wait_with_output()?;
    let said = [ended.stdout, ended.stderr].concat();
    Ok(Some((
        ended.status.success(),
        crate::text::clean(&String::from_utf8_lossy(&said), 400),
    )))
}

pub(crate) fn settle(state_dir: &Path, root: &Path, until: Instant) -> Option<String> {
    git_dir(root).filter(|git| git.join(PLAN).exists())?;
    match line(state_dir, root, &["settle".as_ref()], until) {
        Ok(Some((true, _))) => None,
        Ok(Some((false, why))) => Some(why),
        Ok(None) => Some("LangSpan is still at it.".into()),
        Err(why) => Some(why.to_string()),
    }
}

pub(crate) fn warn(event: &str, root: &Path, why: &crate::Error) {
    crate::text::log_line::log_json(&serde_json::json!({
        "level": "warn", "event": event, "root": root, "detail": why.to_string(),
    }));
}
