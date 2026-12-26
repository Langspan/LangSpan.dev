use crate::{
    Error,
    git::agents::{self, Agents},
    process::{bounded::poll_until, group::GroupCommand},
};
use std::{
    ffi::OsStr,
    fs,
    io::{Read, Seek, Write},
    os::unix::{fs::PermissionsExt, net::UnixDatagram},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant, SystemTime},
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
pub(crate) const CALLED: &str = "waiting";
pub(crate) const RETURNED: &str = "langspan-returned";
pub(crate) const SETTLED: &str = "langspan-settled";
pub(crate) const HELD: &str = "held.json";
pub(crate) const GIVEN: &str = "langspan-given";
pub(crate) const SESSION: &str = "langspan-session";
pub(crate) const PLAN: &str = "langspan-move";
pub(crate) const LINE_SEEN: &str = "langspan-line-seen";
pub(crate) const FOLLOWED: &str = "langspan-followed";
const STAYED: &str = "langspan-stayed";
pub(crate) const STAYS: &str = "langspan: the line is off for automatic landing. Tell the person finished commits wait locally. Bring them in: langspan line land.";
pub(crate) const MOVES: &str =
    "Your folder is moving to the newest main. Do this again in a moment.";
const WRITER: &str = "whose-turn";

pub(crate) mod unfinished;

fn short(text: &str) -> String {
    let mut digest = crate::ids::sha256::hex(&crate::ids::sha256::digest(text.as_bytes()));
    digest.truncate(8);
    digest
}

pub(crate) fn folders_of(state_dir: &Path, root: &Path, own: &Path) -> PathBuf {
    let name = root.file_name().unwrap_or_default().to_string_lossy();
    let name = format!("{name}.{}", short(&own.to_string_lossy()));
    state_dir.join(agents::FOLDERS).join(name)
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
    Ready(PathBuf, String),
    Soon(PathBuf, u64),
    Never(String),
    Taken(String, String),
}

fn belongs_to(folder: &Path, own: &Path) -> bool {
    let Some(state) = own.parent().and_then(Path::parent) else {
        return false;
    };
    agents::known_as(folder)
        .and_then(|agent| agent.identity())
        .is_ok_and(|id| own_place(state, &id.common_dir) == own)
}

pub(crate) fn made_for(
    root: &Path,
    own: &Path,
) -> impl Iterator<Item = (PathBuf, PathBuf, String)> + use<> {
    let state_dir = own.parent().and_then(Path::parent);
    let all = state_dir.map(|state_dir| {
        let below_ours = agents::ours_of(&folders_of(state_dir, root, own).join("one"));
        noted(below_ours.as_deref().and_then(Path::parent).unwrap_or(own))
    });
    let own = own.to_owned();
    all.into_iter().flatten().filter_map(move |(ours, folder)| {
        let session = fs::read_to_string(ours.join(SESSION)).ok()?;
        if !belongs_to(&folder, &own) {
            return None;
        }
        Some((ours, folder, session.trim_end().to_owned()))
    })
}

pub(crate) const BEGINS: &str = "langspan-begins";
pub(crate) const FAILED: &str = "failed";
pub(crate) const MADE_IN: &str = "folder-made-in";

fn seconds_left(own: &Path, folder: &Path) -> u64 {
    let begun = agents::hidden(folder).and_then(|making| fs::metadata(making).ok()?.created().ok());
    let so_far = begun.and_then(|begun| begun.elapsed().ok());
    let so_far = so_far.unwrap_or(Duration::from_secs(1));
    let last = fs::read_to_string(own.join(MADE_IN)).ok();
    let last = last.and_then(|last| last.trim().parse().ok());
    let left = last.and_then(|last| Duration::from_millis(last).checked_sub(so_far));
    let left = left.unwrap_or(so_far);
    left.as_secs().saturating_add(1).min(60)
}

pub(super) fn below(folder: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    let all = fs::read_dir(folder).into_iter().flatten().flatten();
    all.map(|one| one.path()).filter(|one| one.is_dir())
}

fn noted(notes: &Path) -> impl Iterator<Item = (PathBuf, PathBuf)> + use<> {
    below(notes).filter_map(|ours| Some((agents::folder_of(&ours)?, ours)).map(|(a, b)| (b, a)))
}

pub(crate) fn parent_of(session: &str) -> Option<&str> {
    let (parent, _) = session.rsplit_once('.')?;
    parent.contains('.').then_some(parent)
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
    let pointer = fs::read_to_string(top.join(".git")).ok()?;
    let git = Path::new(pointer.strip_prefix("gitdir: ")?.trim_end());
    let all = git.parent().filter(|all| all.ends_with("worktrees"))?;
    Some((all.parent()?.parent()?.canonicalize().ok()?, false))
}

pub(crate) fn anothers(root: &Path, session: &str) -> Option<PathBuf> {
    let own = agents::of(root).ok()??;
    let of = fs::read_to_string(own.ours.join(SESSION)).ok()?;
    let of = of.trim_end();
    let is_mine = of == session || parent_of(of) == Some(session) || parent_of(session) == Some(of);
    let is_free = is_mine || own.ours.join(ENDED).exists();
    let person = own.identity().ok()?.common_dir.parent()?.to_owned();
    (!is_free).then_some(person)
}

pub(crate) fn touched(
    state_dir: &Path,
    command: &str,
    cwd: &Path,
    session: &str,
) -> Option<(PathBuf, Touch)> {
    let roots: Vec<_> = lines(state_dir).map(|(_, root)| root).collect();
    if roots.is_empty() && !has_agreed(state_dir) {
        return None;
    }
    let found = crate::shell::written::written(command, cwd);
    let starts = |root: &Path| place_of(state_dir, root).is_some_and(|own| is_starting(&own));
    let stash = |(place, is_known): &(PathBuf, bool)| {
        let (root, _) = checkout_of(place)?;
        let own = agents::of(&root).ok().flatten().filter(|_| !is_known);
        let root = match own {
            Some(own) => own.identity().ok()?.common_dir.parent()?.to_owned(),
            None => root,
        };
        (roots.contains(&root) || starts(&root)).then_some((root, Touch::Stash))
    };
    let of = |places: &[PathBuf], touch: Touch| {
        let mut all = places.iter().filter_map(|place| checkout_of(place));
        let takes_turns = |own: &Path| touch == Touch::Write && refused_start(state_dir, own);
        let is_ours = |root: &PathBuf| {
            roots.contains(root)
                || anothers(root, session).is_some()
                || place_of(state_dir, root)
                    .is_some_and(|own| is_starting(&own) || takes_turns(&own))
        };
        all.find(|(root, own)| *own && is_ours(root))
            .map(|(root, _)| (root, touch))
    };
    let stash = found.stashes.iter().find_map(stash);
    stash
        .or_else(|| of(&found.known, Touch::Write))
        .or_else(|| of(&found.unknown, Touch::Maybe))
}

pub(crate) fn own_folder_in(command: &str, cwd: &Path) -> Option<PathBuf> {
    let found = crate::shell::written::written(command, cwd);
    found.known.iter().chain(&found.unknown).find_map(|place| {
        let (root, _) = checkout_of(place)?;
        agents::of(&root).ok()?.map(|_| root)
    })
}

fn all_share_one() -> bool {
    crate::text::test_setting::var_os("LANGSPAN_TEST_SHARED_FOLDER").is_some()
}

fn asks(root: &Path, args: &[&str]) -> Option<String> {
    let by = Instant::now() + Duration::from_secs(1);
    let said = crate::git::output(root, args, by, 4096).ok()?;
    Some(String::from_utf8(said).ok()?.trim_end().to_owned())
}

const OVER: &str = "over:";

enum Turn {
    Mine,
    Taken(String),
    Starting,
}

fn takes_turn(own: &Path, root: &Path, session: &str, retry: Option<&Path>) -> Result<Turn, Error> {
    let mut file = crate::fs::local::private_file(&own.join(WRITER), true)?;
    file.lock()?;
    let mut noted = String::new();
    file.read_to_string(&mut noted)?;
    let now = match fs::metadata(root.join(".git/logs/HEAD")) {
        Ok(log) => log.len().to_string(),
        Err(_) => asks(root, &["rev-parse", "--verify", "--quiet", "HEAD"]).unwrap_or_default(),
    };
    let previous = noted.split_once(' ');
    if let Some(state) = retry {
        if own.join(ON).exists() || !own.join(NOT_ON).exists() {
            return Ok(Turn::Starting);
        }
        if matches!(previous, Some((_, "" | OVER))) && !now.is_empty() {
            start_folders(state, root, own);
            file.set_len(0)?;
            return Ok(Turn::Starting);
        }
    }
    if let Some((writer, then)) = previous
        && writer != session
        && parent_of(session) != Some(writer)
        && then == now
    {
        return Ok(Turn::Taken(writer.to_owned()));
    }
    file.set_len(0)?;
    file.rewind()?;
    write!(file, "{session} {now}")?;
    Ok(Turn::Mine)
}

pub(crate) fn last_writer(own: &Path) -> Option<String> {
    let noted = fs::read_to_string(own.join(WRITER)).ok()?;
    Some(noted.split_once(' ')?.0.to_owned())
}

pub(crate) fn running_turn(own: &Path) -> Option<(String, SystemTime)> {
    let note = own.join(WRITER);
    let written = note.metadata().ok()?.modified().ok()?;
    let noted = fs::read_to_string(note).ok()?;
    let (writer, then) = noted.split_once(' ')?;
    (!then.starts_with(OVER)).then(|| (writer.to_owned(), written))
}

pub(crate) fn end_turns(state_dir: &Path, session: &str) {
    let session = crate::ids::derived_from(session).unwrap_or(session);
    for own in places(state_dir) {
        turn_is_over(&own, session, None);
    }
}

pub(crate) fn turn_is_over(own: &Path, session: &str, written: Option<SystemTime>) {
    let mut noted = String::new();
    if last_writer(own).as_deref() == Some(session)
        && let Ok(mut file) = crate::fs::local::private_file(&own.join(WRITER), true)
        && file.lock().is_ok()
        && file.read_to_string(&mut noted).is_ok()
        && let Some((writer, then)) = noted.split_once(' ')
        && writer == session
        && !then.starts_with(OVER)
        && written.is_none_or(|at| is_dated(&file, at))
        && file.rewind().is_ok()
    {
        let _ = write!(file, "{writer} {OVER}{then}");
    }
}

fn is_dated(file: &fs::File, at: SystemTime) -> bool {
    let now = file.metadata().and_then(|note| note.modified());
    now.is_ok_and(|now| now == at)
}

fn refused_start(state_dir: &Path, own: &Path) -> bool {
    own.join(NOT_ON).metadata().is_ok_and(|note| note.len() > 0) && has_agreed(state_dir)
}

pub(crate) fn not_in_the_persons(state_dir: &Path, root: &Path, by: &str) -> Result<(), Error> {
    let is_the_persons = !all_share_one() && matches!(agents::of(root), Ok(None));
    let Some(own) = switched_on(state_dir, root).filter(|_| is_the_persons) else {
        return Ok(());
    };
    if last_writer(&own).as_deref() == Some(crate::ids::derived_from(by).unwrap_or(by)) {
        return Ok(());
    }
    Err("This checkout is the person's: commit in the folder of your own. The next write you try here is refused with its path.".into())
}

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

pub(crate) fn all_folders(state_dir: &Path) -> Vec<PathBuf> {
    let all = below(&state_dir.join(agents::OURS)).flat_map(|one| noted(&one));
    all.map(|(_, folder)| folder).collect()
}

fn is_ready(folder: &Path) -> bool {
    let ours = agents::ours_of(folder);
    folder.join(".git").exists() && ours.is_some_and(|ours| ours.join(GIVEN).exists())
}

fn bell(state_dir: &Path) -> PathBuf {
    state_dir.join("land.sock")
}

pub(crate) fn call(state_dir: &Path, own: &Path) -> std::io::Result<()> {
    fs::write(own.join(CALLED), "")?;
    ring(state_dir);
    Ok(())
}

fn ring(state_dir: &Path) {
    if let Ok(rings) = UnixDatagram::unbound() {
        let _ = rings.set_nonblocking(true);
        let _ = rings.send_to(b"", bell(state_dir));
    }
}

pub(crate) fn after_a_commit(state_dir: &Path, root: &Path) -> Option<&'static str> {
    let own = agents::of(root).ok()??;
    let head = own.head().ok()?;
    if fs::read_to_string(own.ours.join(FOLLOWED)).is_ok_and(|noted| noted == head) {
        return None;
    }
    ring(state_dir);
    if !local_only(state_dir, &place_of(state_dir, root)?) {
        return None;
    }
    first_notice(&own)
}

pub(crate) fn first_notice(own: &Agents) -> Option<&'static str> {
    let mut note = crate::fs::local::private_file(&own.ours.join(STAYED), true).ok()?;
    note.lock().ok()?;
    let mut last = String::new();
    note.read_to_string(&mut last).ok()?;
    let head = own.head().ok()?;
    if last == head {
        return None;
    }
    note.rewind().ok()?;
    note.set_len(0).ok()?;
    note.write_all(head.as_bytes()).ok()?;
    Some(STAYS)
}

pub(crate) fn takes_over(
    state_dir: &Path,
    root: &Path,
    session: &str,
    until: Instant,
) -> Result<(), Error> {
    let Ok(Some(own)) = agents::of(root) else {
        return Ok(());
    };
    let (of, ended) = (own.ours.join(SESSION), own.ours.join(ENDED));
    let is_mine = fs::read_to_string(&of).is_ok_and(|of| of.trim_end() == session);
    if is_mine || !ended.exists() {
        return Ok(());
    }
    let place = place_of(state_dir, root).ok_or("its repository is not there")?;
    let lock = crate::fs::local::private_file(&place.join(LINE_LOCK), true)?;
    let ours = || Ok(lock.try_lock().is_ok().then_some(()));
    poll_until(until, Duration::from_millis(20), ours)?.ok_or("others are using the line")?;
    if !of.exists() {
        return Err(format!("{} was just cleared away", root.display()).into());
    }
    if ended.exists() {
        fs::write(of, format!("{session}\n"))?;
        fs::remove_file(ended)?;
        unfinished::forget_folder(&place, root);
    }
    Ok(())
}

pub(crate) fn line_back(
    state_dir: &Path,
    root: &Path,
    (session, id): (&str, &str),
    until: Instant,
) -> Option<(&'static str, String)> {
    let is_an_agents = matches!(agents::of(root), Ok(Some(_)));
    let mut above = root.ancestors();
    let has_a_sandbox = above.any(|folder| folder.ends_with(agents::CODEX_FOLDERS));
    (has_a_sandbox && is_an_agents && anothers(root, session).is_none()).then_some(())?;
    let form = ["back".as_ref(), id.as_ref()];
    let failed = "LangSpan tried this for you, outside the sandbox, and it did not work:";
    Some(match line(state_dir, root, &form, until) {
        Ok(Some((true, said))) => (
            "LangSpan did this for you, outside the sandbox. Do not run it again.",
            said,
        ),
        Ok(None) => (
            "LangSpan began this for you, outside the sandbox.",
            "If `git status` shows no change in a few seconds, run it again.".into(),
        ),
        Ok(Some((false, why))) => (failed, why),
        Err(why) => (failed, why.to_string()),
    })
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

pub(super) fn place_of(state_dir: &Path, root: &Path) -> Option<PathBuf> {
    let git = match agents::of(root).ok()? {
        Some(own) => own.identity().ok()?.common_dir,
        None => root.join(".git"),
    };
    let git = git.is_dir().then(|| git.canonicalize().ok())??;
    Some(own_place(&std::path::absolute(state_dir).ok()?, &git))
}

fn switched_on(state_dir: &Path, root: &Path) -> Option<PathBuf> {
    let own = place_of(state_dir, root)?;
    (own.join(ON).exists() || refused_start(state_dir, &own)).then_some(own)
}

pub(crate) fn local_only(state_dir: &Path, own: &Path) -> bool {
    is_off(state_dir, own)
        || own.join(NOT_ON).exists()
        || own.join(LANDS).exists() && !own.join(YES).exists()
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
        for (own, _) in lines(state_dir) {
            if !local_only(state_dir, &own) {
                call(state_dir, &own)?;
            }
        }
        return Ok(
            "On again on this machine, except in the repositories where you ran `langspan line off`.",
        );
    }
    crate::fs::local::private_directory(state_dir)?;
    crate::fs::local::private_file(&off, true)?;
    Ok(
        "Off on this whole machine until you run `langspan line on everywhere`. Finished commits wait locally for `langspan line land`.",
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

pub(crate) fn make_folders_before_a_tool_starts(state_dir: &Path) -> Result<(), Error> {
    for folders in [agents::FOLDERS, agents::CODEX_FOLDERS] {
        crate::fs::local::private_directory(&state_dir.join(folders))?;
    }
    Ok(())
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

pub(crate) fn news(state_dir: &Path, root: &Path) -> Option<&'static str> {
    let told = state_dir.join(NEWS_TOLD);
    if has_agreed(state_dir) || told.exists() || !crate::ipc::autostart::was_set_up(state_dir) {
        return None;
    }
    place_of(state_dir, root).filter(|own| !is_off(state_dir, own) && !own.join(ON).exists())?;
    fs::write(told, "").is_ok().then_some(NEWS)
}

pub(crate) fn wake(state_dir: &Path, root: &Path, is_new: bool) {
    let Some(own) = place_of(state_dir, root) else {
        return;
    };
    if own.join(ON).exists() && !own.join(NOT_ON).exists() {
        if is_new && !local_only(state_dir, &own) {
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
    start_folders(state_dir, root, &own);
}

fn start_folders(state_dir: &Path, root: &Path, own: &Path) {
    let starting = own.join(STARTING);
    let not_on = own.join(NOT_ON);
    let started = says_it_starts(own).and_then(|at_work| {
        let Some(at_work) = at_work else {
            return Ok(());
        };
        if !own.join(ON).exists() {
            let _ = fs::remove_file(not_on);
        }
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

fn not_yet(own: &Path, folder: &Path, turn: impl FnOnce(&str) -> Option<Own>) -> Option<Own> {
    let Ok(why) = fs::read_to_string(own.join(NOT_ON)) else {
        return is_starting(own).then(|| {
            let left = seconds_left(own, folder);
            Own::Soon(folder.to_owned(), left)
        });
    };
    if !why.is_empty()
        && let Some(wait) = turn(&why)
    {
        return Some(wait);
    }
    let told = own.join(NOT_ON_TOLD);
    let is_told = fs::read_to_string(&told).is_ok_and(|told| told == why);
    if why.is_empty() || is_told {
        return None;
    }
    fs::write(told, &why).ok()?;
    Some(Own::Never(why))
}

const NOT_ALLOWED: &str = "Codex may not write there. `langspan setup` allows it.";

fn on_another_branch(own: &Path, root: &Path) -> Option<String> {
    let lands = fs::read_to_string(own.join(LANDS)).ok()?;
    let (_, onto) = lands.split_once('\n')?;
    let head = fs::read_to_string(root.join(".git/HEAD")).ok()?;
    let branch = head.trim_end().strip_prefix("ref: refs/heads/");
    let branch = match branch {
        Some(".invalid") => asks(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]),
        branch => branch.map(str::to_owned),
    };
    let branch = branch.unwrap_or("no branch".into());
    (branch != onto).then(|| {
        format!("this checkout is on {branch:.60}, not on {onto}: what you commit stays here.")
    })
}

fn can_write_there(state_dir: &Path, tool: &str) -> bool {
    let codex = crate::hosts::vendor::Vendor::Codex;
    tool != codex.name() || crate::install::user_install::own_folders::codex_may_write(state_dir)
}

fn selected(
    state_dir: &Path,
    root: &Path,
    session: &str,
    prompt: bool,
) -> Option<(PathBuf, String, PathBuf)> {
    if !matches!(agents::of(root), Ok(None)) {
        return None;
    }
    let own = place_of(state_dir, root).filter(|_| !all_share_one())?;
    let state_dir = std::path::absolute(state_dir).ok()?;
    let tool = session.split('.').next()?;
    let all = folders_of(&state_dir, root, &own);
    let names = std::iter::successors(Some(session.to_owned()), |one| Some(format!("{one}+")));
    let places = names.map(|one| {
        let name = format!("{tool}-{}", short(&one));
        if prompt
            && let Some(told) =
                crate::fs::file_state::read_within(&own, &format!("{name}.told"), 4096)?
            && told
                .split(|b| *b == b'\n')
                .any(|line| !line.is_empty() && !line.starts_with(b"!"))
        {
            return None;
        }
        let notes = agents::ours_of(&all.join(&name))?;
        let folder = agents::folder_of(&notes)?;
        Some((name, folder, notes))
    });
    let (name, folder, _) = places.map_while(|one| one).find(|(_, folder, notes)| {
        (!notes.join(GIVEN).exists() || belongs_to(folder, &own))
            && anothers(folder, session).is_none()
    })?;
    Some((own, name, folder))
}

pub(crate) fn announced(state: &Path, root: &Path, session: &str, start: bool) -> Option<PathBuf> {
    let (own, name, folder) = selected(state, root, session, !start)?;
    if is_newer_than(&own.join(format!("{name}.{FAILED}")), STARTS_IN)
        || folder.exists() && (!start || !is_ready(&folder))
    {
        return None;
    }
    eligible(state, root, &own, &folder)?;
    let note = own.join(format!("{name}.told"));
    folder.to_str().filter(|p| !p.contains(char::is_control))?;
    if let Ok(mut file) = fs::File::options().create(true).append(true).open(note) {
        let _ = file.write_all(b"folder\n");
    }
    Some(folder)
}

fn eligible(state: &Path, root: &Path, own: &Path, folder: &Path) -> Option<()> {
    if !own.join(ON).exists()
        || is_off(state, own)
        || own.join(NOT_ON).exists()
        || crate::fs::local::check_private_directory(folder.parent()?).is_err()
    {
        return None;
    }
    let read =
        |dir, key| String::from_utf8(crate::fs::file_state::read_within(dir, key, 4096)??).ok();
    let lands = read(own, LANDS)?;
    let (_, onto) = lands.split_once('\n')?;
    let head = read(root, ".git/HEAD")?;
    let branch = head.trim_end().strip_prefix("ref: refs/heads/")?;
    (branch == onto && branch != ".invalid").then_some(())
}

pub(crate) fn prepare(
    state: &Path,
    cwd: &Path,
    session: &str,
    mut targets: impl Iterator<Item = PathBuf>,
    until: Instant,
) -> Option<Own> {
    let (root, true) = checkout_of(cwd)? else {
        return None;
    };
    let (own, name, folder) = selected(state, &root, session, false)?;
    if is_ready(&folder) || !targets.any(|p| p.starts_with(&folder)) {
        return None;
    }
    let failed = own.join(format!("{name}.{FAILED}"));
    if is_newer_than(&failed, STARTS_IN) {
        return Some(Own::Never(
            fs::read_to_string(failed).unwrap_or_else(|e| e.to_string()),
        ));
    }
    eligible(state, &root, &own, &folder)?;
    let state = std::path::absolute(state).ok()?;
    match make(&state, &root, &folder, session, until) {
        Ok(true) => None,
        Ok(false) => {
            let left = seconds_left(&own, &folder);
            Some(Own::Soon(folder, left))
        }
        Err(why) => Some(Own::Never(why.to_string())),
    }
}

pub(crate) fn folder_for(
    state_dir: &Path,
    root: &Path,
    (session, caller, call): (&str, &str, &str),
    known: bool,
    until: Instant,
) -> Option<Own> {
    let (own, name, folder) = selected(state_dir, root, session, false)?;
    let state_dir = std::path::absolute(state_dir).ok()?;
    let tool = session.split('.').next()?;
    let on = own.join(ON).exists();
    let turn = |why: &str| {
        let retry = (!on).then_some(state_dir.as_path());
        match known.then(|| takes_turn(&own, root, session, retry)) {
            Some(Ok(Turn::Taken(writer))) => return Some(Own::Taken(writer, why.to_owned())),
            Some(Ok(Turn::Starting)) => return Some(Own::Soon(folder.clone(), 1)),
            Some(Err(error)) => warn("turn_not_noted", root, &error),
            Some(Ok(Turn::Mine)) | None => {}
        }
        None
    };
    if !on {
        return not_yet(&own, &folder, |why| {
            has_agreed(&state_dir).then(|| turn(why)).flatten()
        });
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
        let failed = own.join(format!("{name}.{FAILED}"));
        let failed = is_newer_than(&failed, STARTS_IN).then(|| fs::read_to_string(failed));
        let cannot = on_another_branch(&own, root)
            .or_else(|| (!can_write_there(&state_dir, tool)).then(|| NOT_ALLOWED.into()))
            .or(failed.and_then(Result::ok));
        let made = match cannot {
            Some(why) => Err(why.into()),
            None => make(&state_dir, root, &folder, session, until)
                .inspect_err(|why| warn("folder_not_made", root, why)),
        };
        match made {
            Ok(true) => drop(fs::remove_file(&told_in)),
            Ok(false) => {
                let left = seconds_left(&own, &folder);
                return Some(Own::Soon(folder, left));
            }
            Err(why) => {
                if let Some(wait) = turn(&why.to_string()) {
                    return Some(wait);
                }
                if told("!") {
                    return None;
                }
                tell("!")?;
                return Some(Own::Never(why.to_string()));
            }
        }
    }
    tell("")?;
    let begins = agents::ours_of(&folder)?.join(BEGINS);
    let said_once = fs::read_to_string(&begins).unwrap_or_default();
    let _ = fs::remove_file(begins);
    Some(Own::Ready(folder, said_once))
}

pub(crate) fn head_log(folder: &Agents) -> Vec<u8> {
    folder.read("logs/HEAD").ok().flatten().unwrap_or_default()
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

pub(crate) fn line_now(git: &Path) -> String {
    let all = ["refs/langspan/line", "reftable/tables.list"];
    let mut all = all.iter().map(|one| fs::read_to_string(git.join(one)));
    all.find_map(Result::ok).unwrap_or_default()
}

pub(crate) fn settle(state_dir: &Path, root: &Path, until: Instant) -> Option<String> {
    let own = agents::of(root).ok()??;
    let now = line_now(&own.identity().ok()?.common_dir);
    let is_seen = fs::read_to_string(own.ours.join(LINE_SEEN)).is_ok_and(|seen| seen == now);
    (!is_seen || own.ours.join(PLAN).exists()).then_some(())?;
    match line(state_dir, root, &["settle".as_ref()], until) {
        Ok(Some((true, _))) => None,
        Ok(Some((false, why))) => own.ours.join(PLAN).exists().then_some(why),
        Ok(None) => Some(MOVES.into()),
        Err(why) => own.ours.join(PLAN).exists().then(|| why.to_string()),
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
    fn a_late_follow_neither_repeats_nor_swallows_the_next_commits_notice() {
        let state = std::env::temp_dir().join(format!("ls-notice-{}", std::process::id()));
        let folder = state.join("folders/project/one");
        fs::create_dir_all(folder.join(".git")).unwrap();
        let state = state.canonicalize().unwrap();
        let common = state.join("project/.git");
        let base = "0".repeat(40);
        let own = Agents::make(&folder, &common, &base, Instant::now()).unwrap();
        let place = own_place(&state, &common);
        fs::create_dir_all(&place).unwrap();
        fs::write(place.join(OFF), "").unwrap();
        fs::write(own.ours.join(FOLLOWED), base).unwrap();
        let after = || after_a_commit(&state, &folder);
        let head = folder.join(".git/HEAD");
        fs::write(&head, "a".repeat(40)).unwrap();
        assert_eq!(after(), Some(STAYS));
        assert_eq!(after(), None);
        fs::write(&head, "b".repeat(40)).unwrap();
        assert_eq!(after(), Some(STAYS));
        assert_eq!((first_notice(&own), after()), (None, None));
        fs::write(&head, "c".repeat(40)).unwrap();
        assert_eq!((first_notice(&own), after()), (Some(STAYS), None));
        fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn checkout_turn_controls_commits_without_a_line() {
        let root = std::env::temp_dir().join(format!("ls-turn-{}", std::process::id()));
        fs::create_dir_all(root.join(".git/logs")).unwrap();
        fs::write(root.join(".git/logs/HEAD"), "base").unwrap();
        agree(&root).unwrap();
        let own = place_of(&root, &root).unwrap();
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join(NOT_ON), "submodules").unwrap();
        let call = |who, known| folder_for(&root, &root, (who, who, "call"), known, Instant::now());
        assert!(matches!(call("host.one", false), Some(Own::Never(_))));
        assert!(last_writer(&own).is_none());
        assert!(call("host.one", true).is_none());
        assert!(not_in_the_persons(&root, &root, "host.one").is_ok());
        assert!(not_in_the_persons(&root, &root, "host.two").is_err());
        assert!(call("host.one.child", true).is_none());
        assert!(matches!(call("host.one.other", true), Some(Own::Taken(..))));
        assert!(not_in_the_persons(&root, &root, "host.one").is_err());
        end_turns(&root, "host.one");
        assert_eq!(last_writer(&own).as_deref(), Some("host.one.child"));
        end_turns(&root, "host.one.child.w12345678");
        assert!(not_in_the_persons(&root, &root, "host.one.child").is_ok());
        assert!(call("host.two", true).is_none());
        assert!(not_in_the_persons(&root, &root, "host.one.child").is_err());
        assert!(matches!(
            touched(&root, "touch other", &root, "host.one"),
            Some((_, Touch::Write))
        ));
        fs::remove_dir_all(root).unwrap();
    }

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
