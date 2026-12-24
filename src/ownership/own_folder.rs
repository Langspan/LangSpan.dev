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

fn short(text: &str) -> String {
    let mut digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(text.as_bytes()));
    digest.truncate(8);
    digest
}

pub(crate) fn folders_of(state_dir: &Path, root: &Path, own: &Path) -> PathBuf {
    let name = root.file_name().unwrap_or_default().to_string_lossy();
    let name = format!("{name}-{}", short(&own.to_string_lossy()));
    state_dir.join("folders").join(name)
}

pub(crate) fn places(state_dir: &Path) -> Vec<PathBuf> {
    let places = fs::read_dir(state_dir.join("line")).into_iter().flatten();
    places.flatten().map(|place| place.path()).collect()
}

pub(crate) fn own_place(state_dir: &Path, common_dir: &Path) -> PathBuf {
    let id = crate::ids::wire_id("line", &[&common_dir.to_string_lossy()]);
    state_dir.join("line").join(id)
}

pub(crate) fn lines(state_dir: &Path) -> impl Iterator<Item = (PathBuf, PathBuf)> {
    places(state_dir).into_iter().filter_map(|own| {
        let root = PathBuf::from(fs::read_to_string(own.join(ON)).ok()?);
        root.is_dir().then_some((own, root))
    })
}

pub(crate) enum Own {
    Ready(PathBuf),
    Soon(PathBuf),
    Never(String),
}

fn git_dir(folder: &Path) -> Option<PathBuf> {
    let pointer = fs::read_to_string(folder.join(".git")).ok()?;
    Some(pointer.strip_prefix("gitdir: ")?.trim_end().into())
}

pub(crate) const SENT: &str = "langspan-sent";

pub(crate) fn made_for(root: &Path) -> impl Iterator<Item = (PathBuf, PathBuf, String)> {
    let all = fs::read_dir(root.join(".git/worktrees"))
        .into_iter()
        .flatten();
    all.flatten().filter_map(|one| {
        let git = one.path();
        let session = fs::read_to_string(git.join(SESSION)).ok()?;
        let pointer = fs::read_to_string(git.join("gitdir")).ok()?;
        let folder = Path::new(pointer.trim_end()).parent()?.to_owned();
        Some((git, folder, session.trim_end().to_owned()))
    })
}

pub(crate) fn sender_of(root: &Path, piece: &str) -> Option<(PathBuf, String)> {
    let (_, folder, session) = made_for(root).find(|(git, _, _)| {
        let sent = fs::read_to_string(git.join(SENT)).unwrap_or_default();
        sent.lines()
            .any(|line| line.split(' ').any(|one| one == piece))
    })?;
    Some((folder.canonicalize().ok()?, session))
}

pub(crate) fn touched(state_dir: &Path, command: &str, cwd: &Path) -> Option<(PathBuf, bool)> {
    let found = crate::shell::written::written(command, cwd);
    let inside = |root: &Path, place: &PathBuf| {
        let there = place.ancestors().find_map(|one| one.canonicalize().ok());
        there.is_some_and(|there| there.starts_with(root))
    };
    lines(state_dir).find_map(|(_, root)| {
        let known = found.known.iter().any(|place| inside(&root, place));
        let any = known || found.unknown.iter().any(|place| inside(&root, place));
        any.then_some((root, known))
    })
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
    known: bool,
    until: Instant,
) -> Option<Own> {
    let own = switched_on(state_dir, root)?;
    let state_dir = std::path::absolute(state_dir).ok()?;
    let tool = session.split('.').next()?;
    let name = format!("{tool}-{}", short(session));
    let folder = folders_of(&state_dir, root, &own).join(&name);
    let told_in = own.join(format!("{name}.told"));
    let earlier = fs::read_to_string(&told_in).unwrap_or_default();
    let told = |mark: &str| {
        let mut told = earlier.lines().filter_map(|line| line.split_once(' '));
        told.any(|(one, earlier)| one.strip_prefix(mark) == Some(caller) && earlier != call)
    };
    let tell = |mark: &str| {
        let told = fs::File::options().create(true).append(true).open(&told_in);
        writeln!(told.ok()?, "{mark}{caller} {call}").ok()
    };
    if is_ready(&folder) {
        if !known && told("") {
            return None;
        }
    } else {
        match make(&state_dir, root, &folder, session, until) {
            Ok(true) => drop(fs::remove_file(&told_in)),
            Ok(false) => return Some(Own::Soon(folder)),
            Err(why) => {
                warn("folder_not_made", root, &why);
                if told("!") {
                    return None;
                }
                tell("!")?;
                return Some(Own::Never(why.to_string()));
            }
        }
    }
    tell("")?;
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
