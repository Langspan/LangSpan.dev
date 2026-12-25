use crate::{
    Error,
    process::{bounded::poll_until, group::GroupCommand},
};
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs,
    io::Write,
    os::unix::{fs::PermissionsExt, net::UnixDatagram},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

pub(crate) const ON: &str = "on";
pub(crate) const OFF: &str = "off";
pub(crate) const STARTING: &str = "starting";
pub(crate) const LINE_LOCK: &str = "lock";
pub(crate) const NOT_ON: &str = "not-on";
const NOT_ON_TOLD: &str = "not-on-told";
pub(crate) const YES: &str = "agreed";
const AGREED: &str = "landing-agreed";
const OFF_EVERYWHERE: &str = "landing-off";
const NEWS_TOLD: &str = "landing-news-told";
const STARTS_IN: Duration = Duration::from_secs(60);
const TRIES_AGAIN: Duration = Duration::from_secs(60 * 60);
const NEWS: &str = "Landing is off until the person agrees to it: agents work in folders of their own, and what they commit goes into one line, is checked together and is pushed to main. Tell the person once: `langspan setup`, in a terminal of their own, shows it and asks.";
pub(crate) const LANDS: &str = "lands";
pub(crate) const ENDED: &str = "langspan-ended";
const CACHE: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";
const LISTED: usize = 64 << 20;
pub(crate) const CALLED: &str = "waiting";
pub(crate) const HELD: &str = "held.json";
pub(crate) const GIVEN: &str = "langspan-given";
pub(crate) const SESSION: &str = "langspan-session";
pub(crate) const PLAN: &str = "langspan-move";
pub(crate) const NO_HOOK_IN_OLD_GIT: &str = "no-hook-in-old-git";
pub(crate) const HOOK: &str = "hook.langspan-line";
pub(crate) const HOOK_IS_SET_IN: &str = "hook-is-set-in";
pub(crate) const FOLLOWED: &str = "langspan-followed";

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

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Touch {
    Stash,
    Write,
    Maybe,
}

fn checkout_of(place: &Path) -> Option<(PathBuf, bool)> {
    let there = place.ancestors().find_map(|one| one.canonicalize().ok())?;
    let top = there.ancestors().find(|one| one.join(".git").exists())?;
    if top.join(".git").is_dir() {
        return Some((top.into(), true));
    }
    let git = git_dir(top)?;
    let all = git.parent().filter(|all| all.ends_with("worktrees"))?;
    Some((all.parent()?.parent()?.canonicalize().ok()?, false))
}

pub(crate) fn touched(state_dir: &Path, command: &str, cwd: &Path) -> Option<(PathBuf, Touch)> {
    let roots: Vec<_> = lines(state_dir).map(|(_, root)| root).collect();
    if roots.is_empty() && !has_agreed(state_dir) {
        return None;
    }
    let found = crate::shell::written::written(command, cwd);
    let starts = |root: &Path| place_of(state_dir, root).is_some_and(|own| is_starting(&own));
    let of = |places: &[PathBuf], touch: Touch| {
        let mut all = places.iter().filter_map(|place| checkout_of(place));
        let is_ours = |root: &PathBuf| roots.contains(root) || starts(root);
        all.find(|(root, own)| (*own || touch == Touch::Stash) && is_ours(root))
            .map(|(root, _)| (root, touch))
    };
    of(&found.stashes, Touch::Stash)
        .or_else(|| of(&found.known, Touch::Write))
        .or_else(|| of(&found.unknown, Touch::Maybe))
}

pub(crate) fn not_in_the_persons(state_dir: &Path, root: &Path, by: &str) -> Result<(), Error> {
    let vendor = crate::hosts::vendor::Vendor::from_name(by.split('.').next().unwrap_or_default());
    let stays = vendor.is_some_and(|vendor| vendor.writes_only_in_its_checkout());
    if stays || switched_on(state_dir, root).is_none() {
        return Ok(());
    }
    Err("This checkout is the person's and its line is on: commit in the folder of your own. The next write you try here is refused with its path.".into())
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

/// `None`, which deletes nothing, for a config that cannot be read.
pub(crate) fn retention_days(state_dir: &Path) -> Option<u32> {
    let least = langspan_core::MIN_RETENTION_DAYS;
    let config = crate::fs::local::read_private(&state_dir.join("config.json"), 8192);
    let Some(config) = config.ok()? else {
        return Some(least);
    };
    let config: serde_json::Value = serde_json::from_slice(&config).ok()?;
    let Some(days) = config.get("retention_days") else {
        return Some(least);
    };
    Some(u32::try_from(days.as_u64()?).ok()?.max(least))
}

fn is_cache(place: &Path) -> bool {
    let is_dir = place.symlink_metadata().is_ok_and(|place| place.is_dir());
    let tag = || fs::read(place.join("CACHEDIR.TAG")).unwrap_or_default();
    is_dir && (place.ends_with("node_modules") || tag().starts_with(CACHE))
}

fn is_the_persons(person: &Path, folder: &Path, file: &Path) -> bool {
    let same = || {
        let theirs = person.join(file.strip_prefix(folder).ok()?);
        let regular = |file: &Path| file.symlink_metadata().ok().filter(|file| file.is_file());
        let same = regular(&theirs)?.len() == regular(file)?.len();
        Some(same && fs::read(theirs).ok()? == fs::read(file).ok()?)
    };
    same().unwrap_or(false)
}

fn holds_files(place: &Path, is_known: &dyn Fn(&Path) -> bool) -> bool {
    if !place.symlink_metadata().is_ok_and(|place| place.is_dir()) {
        return !is_known(place);
    }
    fs::read_dir(place).map_or(true, |mut all| {
        all.any(|one| {
            one.is_ok_and(|one| !is_cache(&one.path()) && holds_files(&one.path(), is_known))
        })
    })
}

pub(crate) fn outside_git(folder: &Path) -> Result<(Vec<PathBuf>, bool), Error> {
    let ask = [
        "ls-files",
        "-z",
        "-o",
        "-i",
        "--exclude-standard",
        "--directory",
    ];
    let all = String::from_utf8(crate::git::output(folder, &ask, soon(), LISTED)?)?;
    let all = all.split_terminator('\0').map(|one| folder.join(one));
    let (caches, others): (Vec<_>, Vec<_>) = all.partition(|place| is_cache(place));
    let common = crate::git::identity(folder, soon())?.common_dir;
    let person = common.parent().ok_or("a repository without a checkout")?;
    let known = |file: &Path| is_the_persons(person, folder, file);
    let mut others = others.iter();
    Ok((caches, others.any(|place| holds_files(place, &known))))
}

/// The line makes a piece again under a new commit id when main moves. Its name
/// proves the content only for a commit that the line gave to this folder.
fn has_landed(
    git: &Path,
    known: &[&str],
    ask: impl Fn(&[&str]) -> Result<Vec<u8>, crate::git::GitError>,
) -> Result<bool, Error> {
    let named = |range: &[&str]| -> Result<Vec<(String, String)>, Error> {
        let format = "--format=%H %(trailers:key=LangSpan-Piece,valueonly,separator=%x20)";
        let how = [
            "-c",
            "log.showSignature=false",
            "log",
            "--ignore-missing",
            format,
        ];
        let said = String::from_utf8(ask(&[how.as_slice(), range].concat())?)?;
        let name = |line: &str| {
            let (commit, ids) = line.split_once(' ')?;
            let id = ids.split(' ').next_back().filter(|id| !id.is_empty());
            Some((commit.to_owned(), id.unwrap_or(commit).to_owned()))
        };
        Ok(said.lines().filter_map(name).collect())
    };
    let left = named(&[&["HEAD", "--not"], known].concat())?;
    if left.is_empty() {
        return Ok(true);
    }
    let there: BTreeSet<_> = named(&[known, &["--not", "HEAD"]].concat())?
        .into_iter()
        .flat_map(<[String; 2]>::from)
        .collect();
    let noted = |file| fs::read_to_string(git.join(file)).unwrap_or_default();
    let (given, sent) = (noted(GIVEN), noted(SENT));
    let given: BTreeSet<_> = given.lines().collect();
    let sent: Vec<_> = sent
        .lines()
        .filter_map(|line| line.split_once(' '))
        .collect();
    Ok(left.iter().all(|(commit, id)| {
        let mut copies = sent.iter().filter(|(_, own)| own == commit).peekable();
        match copies.peek() {
            Some(_) => copies.any(|(copy, _)| there.contains(*copy)),
            None => given.contains(&**commit) && there.contains(id),
        }
    }))
}

fn is_unfinished(folder: &Path) -> Result<bool, Error> {
    let git = git_dir(folder).ok_or("not a folder of an agent")?;
    let env = [("GIT_OPTIONAL_LOCKS", "0".as_ref())];
    let ask = |args: &[&str]| crate::git::output_with_env(folder, args, &env, soon(), LISTED);
    let tip = ask(&["for-each-ref", "--format=%(parent)", "refs/langspan/line"])?;
    let tip = String::from_utf8(tip)?;
    let tip = tip.split_whitespace().next();
    let known = ["--glob=refs/langspan/land", "--remotes", "--branches"];
    let known: Vec<_> = known.into_iter().chain(tip).collect();
    let status = [
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--ignore-submodules=none",
    ];
    let returned = ["for-each-ref", "refs/worktree/langspan/back"];
    Ok(git.join(PLAN).exists()
        || !ask(&status)?.is_empty()
        || !has_landed(&git, &known, ask)?
        || !ask(&returned)?.is_empty()
        || outside_git(folder)?.1)
}

pub(crate) fn unfinished(folders: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let left = |folder: &PathBuf| is_unfinished(folder).unwrap_or(true);
    folders.into_iter().filter(left).collect()
}

pub(crate) fn all_folders(state_dir: &Path) -> Vec<PathBuf> {
    let below = |folder: PathBuf| fs::read_dir(folder).into_iter().flatten().flatten();
    let all = below(state_dir.join("folders")).flat_map(|one| below(one.path()));
    all.map(|one| one.path()).collect()
}

fn is_ready(folder: &Path) -> bool {
    git_dir(folder).is_some_and(|git| git.join(GIVEN).exists())
}

fn bell(state_dir: &Path) -> PathBuf {
    state_dir.join("land.sock")
}

pub(crate) fn call(state_dir: &Path, own: &Path) -> std::io::Result<()> {
    fs::write(own.join(CALLED), "")?;
    if let Ok(rings) = UnixDatagram::unbound() {
        let _ = rings.set_nonblocking(true);
        let _ = rings.send_to(b"", bell(state_dir));
    }
    Ok(())
}

pub(crate) struct Bell(Option<UnixDatagram>);

impl Bell {
    pub(crate) fn hang(state_dir: &Path) -> Self {
        let bell = bell(state_dir);
        let _ = fs::remove_file(&bell);
        let bound = UnixDatagram::bind(&bell).and_then(|bound| {
            fs::set_permissions(bell, fs::Permissions::from_mode(0o600)).map(|()| bound)
        });
        if let Err(why) = &bound {
            warn("no_bell_for_landing", state_dir, &why.to_string().into());
        }
        Self(bound.ok())
    }

    pub(crate) fn wait(&self, at_most: Duration) {
        let until = Instant::now() + at_most;
        let rang = self.0.as_ref().is_some_and(|bell| {
            bell.set_read_timeout(Some(at_most)).is_ok() && bell.recv(&mut [0]).is_ok()
        });
        if !rang {
            crate::process::bounded::wait_for_deadline(until);
        }
    }
}

fn place_of(state_dir: &Path, root: &Path) -> Option<PathBuf> {
    let git = root.join(".git");
    let git = git.is_dir().then(|| git.canonicalize().ok())??;
    Some(own_place(&std::path::absolute(state_dir).ok()?, &git))
}

fn switched_on(state_dir: &Path, root: &Path) -> Option<PathBuf> {
    let own = place_of(state_dir, root)?;
    (own.join(ON).exists() && !is_off(state_dir, &own)).then_some(own)
}

pub(crate) fn is_off(state_dir: &Path, own: &Path) -> bool {
    own.join(OFF).exists() || is_off_everywhere(state_dir)
}

pub(crate) fn is_off_everywhere(state_dir: &Path) -> bool {
    state_dir.join(OFF_EVERYWHERE).exists()
}

pub(crate) fn switch_everywhere(state_dir: &Path, on: bool) -> Result<&'static str, Error> {
    let off = state_dir.join(OFF_EVERYWHERE);
    if on {
        if off.exists() {
            fs::remove_file(off)?;
        }
        return Ok(
            "On again on this machine, except in the repositories where you ran `langspan line off`.",
        );
    }
    crate::fs::local::private_directory(state_dir)?;
    crate::fs::local::private_file(&off, true)?;
    Ok(
        "Off on this whole machine until you run `langspan line on everywhere`. What agents commit from now on stays where they commit it.",
    )
}

fn is_newer_than(file: &Path, age: Duration) -> bool {
    let made = file.metadata().and_then(|file| file.modified()).ok();
    made.is_some_and(|made| made.elapsed().unwrap_or_default() < age)
}

pub(crate) fn says_it_starts(own: &Path) -> Result<Option<fs::File>, Error> {
    crate::fs::local::private_directory(own)?;
    let mut at_work = crate::fs::local::private_file(&own.join(STARTING), true)?;
    if at_work.try_lock().is_err() {
        return Ok(None);
    }
    at_work.write_all(b"\n")?;
    Ok(Some(at_work))
}

pub(crate) fn a_start_is_at_work(own: &Path) -> bool {
    fs::File::open(own.join(STARTING)).is_ok_and(|starting| {
        let free = starting.try_lock_shared();
        matches!(free, Err(fs::TryLockError::WouldBlock))
    })
}

fn is_starting(own: &Path) -> bool {
    is_newer_than(&own.join(STARTING), STARTS_IN) && a_start_is_at_work(own)
}

pub(crate) fn has_agreed(state_dir: &Path) -> bool {
    state_dir.join(AGREED).exists()
}

pub(crate) fn agree(state_dir: &Path) -> Result<(), Error> {
    crate::fs::local::private_file(&state_dir.join(AGREED), true)?;
    Ok(())
}

pub(crate) fn agrees_no_more(state_dir: &Path, apply: bool) -> Result<Option<PathBuf>, Error> {
    let agreed = state_dir.join(AGREED);
    if !agreed.exists() {
        return Ok(None);
    }
    if apply {
        fs::remove_file(&agreed)?;
    }
    Ok(Some(agreed))
}

/// What the person has yet to agree to, said once: only where the tool shows it.
pub(crate) fn news(state_dir: &Path, root: &Path) -> Option<&'static str> {
    let told = state_dir.join(NEWS_TOLD);
    if has_agreed(state_dir) || told.exists() || !crate::ipc::autostart::was_set_up(state_dir) {
        return None;
    }
    place_of(state_dir, root).filter(|own| !is_off(state_dir, own) && !own.join(ON).exists())?;
    fs::write(told, "").is_ok().then_some(NEWS)
}

pub(crate) fn wake(state_dir: &Path, root: &Path, is_new: bool) {
    let Some(own) = place_of(state_dir, root).filter(|own| !is_off(state_dir, own)) else {
        return;
    };
    if own.join(ON).exists() {
        if is_new {
            let _ = call(state_dir, &own);
        }
        return;
    }
    if !has_agreed(state_dir) {
        return;
    }
    let starting = own.join(STARTING);
    let not_on = own.join(NOT_ON);
    if is_newer_than(&not_on, TRIES_AGAIN) && !starting.exists() {
        return;
    }
    let started = says_it_starts(&own).and_then(|at_work| {
        let Some(at_work) = at_work else {
            return Ok(());
        };
        let _ = fs::remove_file(not_on);
        let form = ["start".as_ref()];
        drop(line_command(
            state_dir,
            root,
            &form,
            at_work.into(),
            Stdio::null,
        )?);
        Ok(())
    });
    if let Err(why) = started {
        warn("line_not_started", root, &why);
        let _ = fs::remove_file(starting);
    }
}

fn not_yet(own: &Path, folder: PathBuf) -> Option<Own> {
    let Ok(why) = fs::read_to_string(own.join(NOT_ON)) else {
        return is_starting(own).then_some(Own::Soon(folder));
    };
    let told = own.join(NOT_ON_TOLD);
    let is_told = fs::read_to_string(&told).is_ok_and(|told| told == why);
    if why.is_empty() || is_told {
        return None;
    }
    fs::write(told, &why).ok()?;
    Some(Own::Never(why))
}

pub(crate) fn folder_for(
    state_dir: &Path,
    root: &Path,
    (session, caller, call): (&str, &str, &str),
    known: bool,
    until: Instant,
) -> Option<Own> {
    let own = place_of(state_dir, root).filter(|own| !is_off(state_dir, own))?;
    let state_dir = std::path::absolute(state_dir).ok()?;
    let tool = session.split('.').next()?;
    let name = format!("{tool}-{}", short(session));
    let folder = folders_of(&state_dir, root, &own).join(&name);
    if !own.join(ON).exists() {
        return not_yet(&own, folder);
    }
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

pub(crate) fn head_log(git: &Path) -> Vec<u8> {
    fs::read(git.join("logs/HEAD")).unwrap_or_default()
}

fn has_new_commit(git: &Path) -> bool {
    let followed = fs::read_to_string(git.join(FOLLOWED)).unwrap_or_default();
    let log = head_log(git);
    let new = log.get(followed.parse().unwrap_or(0)..).unwrap_or(&log);
    String::from_utf8_lossy(new).lines().any(|line| {
        let what = line.split_once('\t').map_or("", |(_, what)| what);
        ["commit", "cherry-pick", "revert"]
            .iter()
            .any(|made| what.starts_with(made))
    })
}

pub(crate) fn follow_after_shell(
    state_dir: &Path,
    session: &str,
    until: Instant,
) -> Option<String> {
    let asks = lines(state_dir).filter(|(own, _)| own.join(NO_HOOK_IN_OLD_GIT).exists());
    let made = asks.flat_map(|(_, root)| made_for(&root).collect::<Vec<_>>());
    let mut mine = made.filter(|(git, _, of)| of == session && has_new_commit(git));
    let (_, folder, _) = mine.next()?;
    match line(state_dir, &folder, &["follow".as_ref()], until) {
        Ok(Some((_, said))) => Some(said).filter(|said| !said.is_empty()),
        Ok(None) => Some("langspan: your commit is still on its way to the line.".into()),
        Err(why) => Some(format!("langspan: your commit is not on the line: {why}")),
    }
}

fn make(
    state_dir: &Path,
    root: &Path,
    folder: &Path,
    session: &str,
    until: Instant,
) -> Result<bool, Error> {
    crate::fs::local::private_directory(folder.parent().ok_or("no parent")?)?;
    let form = ["folder".as_ref(), folder.as_os_str(), session.as_ref()];
    match line(state_dir, root, &form, until)? {
        None => Ok(false),
        Some((true, _)) => Ok(true),
        Some((false, why)) => Err(why.into()),
    }
}

fn line_command(
    state_dir: &Path,
    root: &Path,
    form: &[&OsStr],
    hears: Stdio,
    says: fn() -> Stdio,
) -> Result<std::process::Child, Error> {
    let program = std::env::current_exe()?;
    let command = GroupCommand::configured(&program, |command| {
        command
            .arg("--state-dir")
            .arg(state_dir)
            .arg("line")
            .args(form)
            .current_dir(root)
            .stdin(hears)
            .stdout(says())
            .stderr(says());
    });
    Ok(command.spawn_detached()?)
}

fn line(
    state_dir: &Path,
    root: &Path,
    form: &[&OsStr],
    until: Instant,
) -> Result<Option<(bool, String)>, Error> {
    let mut command = line_command(state_dir, root, form, Stdio::null(), Stdio::piped)?;
    let ended = poll_until(until, Duration::from_millis(10), || command.try_wait())?;
    if ended.is_none() {
        return Ok(None);
    }
    let ended = command.wait_with_output()?;
    let said = [ended.stdout, ended.stderr].concat();
    Ok(Some((
        ended.status.success(),
        crate::text::clean(&String::from_utf8_lossy(&said), 1500),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_ends_the_wait_at_once_and_is_not_needed() {
        let state = std::env::temp_dir().join(format!("ls-bell-{}", std::process::id()));
        fs::create_dir_all(&state).unwrap();
        call(&state, &state).unwrap();
        let bell = Bell::hang(&state);
        call(&state, &state).unwrap();
        let started = Instant::now();
        bell.wait(Duration::from_secs(60));
        assert!(started.elapsed() < Duration::from_secs(30));
        bell.wait(Duration::from_millis(1));
        fs::remove_dir_all(state).unwrap();
    }
}
