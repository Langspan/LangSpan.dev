use super::line::{CHECK, LAND_AS_LONG_AS, saved};
use super::own_folder::{DAY, clear};
use crate::git::agents::{self, BUSY};
use crate::ownership::left_by_0_71::hooks_go;
use crate::ownership::own_folder::{
    CALLED, ENDED, FOLLOWED, HELD, lines, local_only, made_for, parent_of, places, running_turn,
    turn_is_over, unfinished, warn,
};
use crate::process::group::{GroupCommand, noted};
use langspan_core::{LivenessStatus, SessionActivity, State, live_lease};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

const LOG_LIMIT: u64 = 1 << 20;
const IDLE_TURN_MS: u64 = 5 * 60 * 1000;
const CLEAR_EVERY: Duration = Duration::from_secs(30);
const AFTER_AN_ERROR: Duration = Duration::from_secs(5);
const CLEAR_AFTER_AN_ERROR: Duration = Duration::from_secs(60 * 60);
const LOOK_FOR_MAIN: Duration = Duration::from_secs(60);
const LOOK_AT_MOST: Duration = Duration::from_secs(15 * 60);
const FOLLOW_AGAIN: Duration = Duration::from_secs(1);

pub(crate) struct Keeper {
    state_dir: PathBuf,
    landers: BTreeMap<PathBuf, Lander>,
    looks: BTreeMap<PathBuf, (Instant, Duration)>,
    unseen: BTreeMap<PathBuf, Unseen>,
}

struct Unseen {
    head: String,
    at: Instant,
    wait: Duration,
    follow: Option<Child>,
}

fn unseen_head(ours: &Path, folder: &Path) -> Option<String> {
    let agents = agents::of(folder).ok()??;
    let head = agents.head().ok()?;
    let is_seen = fs::read_to_string(ours.join(FOLLOWED)).is_ok_and(|seen| seen == head);
    let is_busy = || BUSY.into_iter().any(|name| agents.has(name));
    (!is_seen && !is_busy()).then_some(head)
}

pub(crate) struct Clearer {
    state_dir: PathBuf,
    clear_at: Instant,
    kept: BTreeMap<PathBuf, ((Stamp, bool), Instant)>,
    said: BTreeMap<PathBuf, String>,
}

type Stamp = [Option<SystemTime>; 6];

fn stamp(notes: &Path, folder: &Path, main: &Path) -> Stamp {
    let git = folder.join(".git");
    let all = [
        main,
        folder,
        &git,
        &git.join("index"),
        &git.join("logs/HEAD"),
        &notes.join(ENDED),
    ];
    all.map(|one| one.metadata().ok()?.modified().ok())
}

enum Lander {
    Runs(Child),
    NotBefore(Instant),
}

fn is_time_to_look(looks: &mut BTreeMap<PathBuf, (Instant, Duration)>, own: &Path) -> bool {
    if !own.join(HELD).exists() {
        looks.remove(own);
        return false;
    }
    let first = crate::text::test_setting::at_most("LANGSPAN_TEST_LOOK_FOR_MAIN_MS", LOOK_FOR_MAIN);
    let next = (Instant::now() + first, first);
    let (at, distance) = looks.entry(own.into()).or_insert(next);
    let is_time = Instant::now() >= *at;
    if is_time {
        *distance = LOOK_AT_MOST.min(*distance * 2);
        *at = Instant::now() + *distance;
    }
    is_time
}

fn is_checking(own: &Path) -> bool {
    let check = noted(&own.join(CHECK));
    check.is_some_and(|check| crate::process::probe(&check) == LivenessStatus::Alive)
}

fn clear_every() -> Duration {
    crate::text::test_setting::at_most("LANGSPAN_TEST_CLEAR_FOLDERS_MS", CLEAR_EVERY)
}

type Made = (PathBuf, PathBuf, String);

fn folders((own, root): (PathBuf, PathBuf)) -> Vec<(Made, (PathBuf, PathBuf))> {
    let (remote, onto) = saved(&own).unwrap_or_default();
    let main = root.join(".git/refs/langspan/land").join(remote).join(onto);
    made_for(&root, &own)
        .map(|made| (made, (own.clone(), main.clone())))
        .collect()
}

impl Keeper {
    pub(crate) fn new(state_dir: PathBuf) -> Self {
        let keeper = Self::for_lines(state_dir.clone());
        let script_in = state_dir;
        std::thread::spawn(move || {
            if let Err(why) = hooks_go(&script_in, true) {
                warn("old_hook_not_removed", &script_in, &why);
            }
            crate::git::line_writer::signing::write_usual_scripts(&crate::fs::local::programs_of(
                &script_in,
            )?)
        });
        keeper
    }

    fn for_lines(state_dir: PathBuf) -> Self {
        for (own, _) in lines(&state_dir) {
            let _ = fs::write(own.join(CALLED), "");
        }
        Self {
            state_dir,
            landers: BTreeMap::new(),
            looks: BTreeMap::new(),
            unseen: BTreeMap::new(),
        }
    }

    pub(crate) fn look(&mut self) -> bool {
        let mut is_landing = false;
        let lines: Vec<_> = lines(&self.state_dir).collect();
        for (own, root) in lines {
            is_landing |= self.follows(&own, &root);
            let waits = own.join(CALLED).exists();
            let again = match self.landers.get_mut(&own) {
                Some(Lander::Runs(child)) => match child.try_wait() {
                    Ok(None) => {
                        is_landing |= waits || is_checking(&own);
                        continue;
                    }
                    Ok(Some(ended)) if ended.success() => Instant::now(),
                    _ => Instant::now() + AFTER_AN_ERROR,
                },
                Some(Lander::NotBefore(again)) => *again,
                None => Instant::now(),
            };
            if local_only(&self.state_dir, &own) {
                let git = root.join(".git");
                if (waits
                    || git.join(super::commits::ASIDE).exists()
                    || git.join("reftable").is_dir())
                    && let Ok(place) = super::line::Place::at(&self.state_dir, &root)
                {
                    let _ = place.has_its_line();
                }
                if waits {
                    let _ = fs::remove_file(own.join(CALLED));
                }
                continue;
            }
            is_landing |= waits;
            let is_free = Instant::now() >= again;
            let lander = match is_free && (waits || is_time_to_look(&mut self.looks, &own)) {
                true => self.start(&own, &root, &LAND_AS_LONG_AS).map(Lander::Runs),
                false => Ok(Lander::NotBefore(again)),
            };
            let lander = lander.unwrap_or_else(|why| {
                warn("lander_not_started", &root, &why);
                Lander::NotBefore(Instant::now() + AFTER_AN_ERROR)
            });
            self.landers.insert(own, lander);
        }
        is_landing
    }

    fn follows(&mut self, own: &Path, root: &Path) -> bool {
        let mut is_new = false;
        for (ours, folder, session) in made_for(root, own) {
            let is_gone = folder.join(".git").symlink_metadata().is_err();
            let head = match is_gone {
                true => (!ours.join(ENDED).exists()).then(|| "gone".to_owned()),
                false => unseen_head(&ours, &folder),
            };
            let mut unseen = match (self.unseen.remove(&folder), &head) {
                (Some(unseen), Some(head)) if unseen.head == *head => unseen,
                (Some(unseen), None) if unseen.follow.is_none() => continue,
                (None, None) => continue,
                (earlier, head) => Unseen {
                    head: head.clone().unwrap_or_default(),
                    at: Instant::now(),
                    wait: FOLLOW_AGAIN,
                    follow: earlier.and_then(|earlier| earlier.follow),
                },
            };
            let ended = |follow: &mut Child| !matches!(follow.try_wait(), Ok(None));
            unseen.follow = unseen.follow.take_if(|follow| !ended(follow));
            is_new |= unseen.follow.is_some() || unseen.wait == FOLLOW_AGAIN;
            if head.is_some() && unseen.follow.is_none() && Instant::now() >= unseen.at {
                unseen.wait = LOOK_AT_MOST.min(unseen.wait * 4);
                unseen.at = Instant::now() + unseen.wait;
                let place = folder.to_string_lossy();
                let started = match is_gone {
                    true => self.start(own, root, &["line", "folder", &place, &session]),
                    false => self.start(own, &folder, &["line", "follow", "unseen"]),
                };
                match started {
                    Ok(follow) => unseen.follow = Some(follow),
                    Err(why) => warn("commit_not_followed", &folder, &why),
                }
            }
            self.unseen.insert(folder, unseen);
        }
        is_new
    }

    fn start(&self, own: &Path, at: &Path, form: &[&str]) -> Result<Child, crate::Error> {
        let program = crate::install::installed_executable(&std::env::current_exe()?)?;
        let log = own.join("lander.log");
        let full = fs::metadata(&log).is_ok_and(|log| log.len() > LOG_LIMIT);
        let log = fs::File::options()
            .create(true)
            .append(!full)
            .write(true)
            .truncate(full)
            .open(log)?;
        let errors = log.try_clone()?;
        let lander = GroupCommand::configured(&program, |command| {
            command
                .arg("--state-dir")
                .arg(&self.state_dir)
                .args(form)
                .current_dir(at)
                .stdin(Stdio::null())
                .stdout(log)
                .stderr(errors);
        });
        Ok(lander.spawn_detached()?)
    }
}

fn is_recent(activity: &SessionActivity, now: u64) -> bool {
    now.abs_diff(activity.last_ms.max(activity.last_hook_ms)) < IDLE_TURN_MS
}

fn is_idle(state: &State, state_dir: &Path, writer: &str, now: u64) -> bool {
    let family = state.sessions().values().filter(|one| {
        let id = crate::ids::derived_from(&one.session_id).unwrap_or(&one.session_id);
        id == writer
            || one.parent.as_deref().or_else(|| parent_of(id)) == Some(writer)
            || parent_of(id) == Some(writer)
    });
    let family: BTreeSet<_> = family.map(|one| &*one.session_id).collect();
    let activity = state.activity();
    let mut seen = family.iter().filter_map(|id| activity.get(*id));
    let mut leases = state.leases().values();
    !seen.any(|one| !one.ended && is_recent(one, now))
        && !leases.any(|one| family.contains(&*one.session_id) && live_lease(one, now))
        && crate::shell::open_tools(state_dir)
            .iter()
            .all(|id| !family.contains(&**id))
}

impl Clearer {
    pub(crate) fn new(state_dir: PathBuf) -> Self {
        Self {
            state_dir,
            clear_at: Instant::now() + clear_every(),
            kept: BTreeMap::new(),
            said: BTreeMap::new(),
        }
    }

    pub(crate) fn clear(
        &mut self,
        now: u64,
        state: impl FnOnce(&BTreeSet<&str>) -> Option<State>,
        whole: impl Fn() -> Option<Arc<State>>,
    ) {
        if Instant::now() < self.clear_at {
            return;
        }
        self.clear_at = Instant::now() + clear_every();
        let mut folders: Vec<_> = lines(&self.state_dir).flat_map(folders).collect();
        let writers = places(&self.state_dir)
            .into_iter()
            .filter_map(|own| Some((running_turn(&own)?, own)));
        let writers: Vec<_> = writers.collect();
        let known = folders.iter().map(|((_, _, session), _)| &**session);
        let known = known.chain(writers.iter().map(|((session, _), _)| &**session));
        let sessions = known.flat_map(|one| [Some(one), parent_of(one)]);
        let sessions: BTreeSet<_> = sessions.flatten().collect();
        let Some(state) = (!sessions.is_empty()).then(|| state(&sessions)).flatten() else {
            return;
        };
        let known = |of: &str| state.activity().get(of).map(|one| one.ended);
        let exited = |of: &str| {
            let seen = state.session_liveness().get(of);
            seen.is_some_and(|one| one.status == LivenessStatus::Exited)
        };
        let is_over = |of: &str| known(of) != Some(false) || exited(of);
        let gone = |id: &str| exited(id) || known(id) == Some(true);
        for ((writer, written), own) in writers {
            let rests = || {
                !state
                    .activity()
                    .get(&writer)
                    .is_some_and(|a| is_recent(a, now))
                    && whole().is_some_and(|state| is_idle(&state, &self.state_dir, &writer, now))
            };
            if is_over(&writer) || parent_of(&writer).is_some_and(gone) || rests() {
                turn_is_over(&own, &writer, Some(written));
            }
        }
        folders.sort_by_key(|((_, _, id), _)| {
            state
                .activity()
                .get(id)
                .map(|a| (a.generation, a.last_ms.max(a.last_hook_ms)))
        });
        for ((git, folder, session), (own, main)) in folders {
            let parent = parent_of(&session);
            let goes = parent.is_none_or(is_over);
            let gone = parent.is_some_and(gone);
            let known = known(&session).map(|ended| ended || gone);
            let exited = exited(&session) || gone;
            let note = git.join(ENDED);
            if known == Some(false) && !exited {
                self.kept.remove(&folder);
                let _ = fs::remove_file(note);
                unfinished::forget_folder(&own, &folder);
                continue;
            }
            if !note.exists() && (known.is_none() && !exited || fs::write(&note, "").is_err()) {
                continue;
            }
            let now = (stamp(&git, &folder, &main), goes);
            let seen = self.kept.get(&folder);
            let is_same = seen.is_some_and(|(seen, until)| *seen == now && Instant::now() < *until);
            if is_same || own.join(CALLED).exists() {
                continue;
            }
            let task = state
                .activity()
                .get(&session)
                .and_then(|a| a.summary.as_deref());
            let cleared = clear(
                &self.state_dir,
                (&folder, &session),
                goes,
                task.unwrap_or_default(),
            );
            let again = if cleared.is_ok() {
                DAY
            } else {
                CLEAR_AFTER_AN_ERROR
            };
            let kept = ((stamp(&git, &folder, &main), goes), Instant::now() + again);
            self.kept.insert(folder.clone(), kept);
            match cleared {
                Ok(true) => {
                    self.kept.remove(&folder);
                    let name = folder.file_name().unwrap_or_default().to_string_lossy();
                    let _ = fs::remove_file(own.join(format!("{name}.told")));
                }
                Ok(false) => {}
                Err(why) => {
                    let said = self.said.insert(folder.clone(), why.to_string());
                    if said != Some(why.to_string()) {
                        warn("folder_not_cleared", &folder, &why);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::own_folder::ON;
    use langspan_core::{Session, StatusRecord};

    fn activity(
        state: &mut State,
        id: &str,
        parent: Option<&str>,
        last: u64,
        hook: u64,
        ended: bool,
    ) {
        state.set_generation(1);
        let session = Session {
            session_id: id.into(),
            workspace_id: "here".into(),
            generation: 1,
            parent: parent.map(String::from),
            headless: false,
            last_contact_wall_ms: 0,
            contact_origin_ms: None,
        };
        let activity = SessionActivity {
            session_id: id.into(),
            generation: 1,
            last_ms: last,
            last_hook_ms: hook,
            ended,
            ..Default::default()
        };
        StatusRecord::Session {
            key: id.into(),
            session,
        }
        .apply(state)
        .unwrap();
        StatusRecord::Activity {
            key: id.into(),
            activity: activity.into(),
        }
        .apply(state)
        .unwrap();
    }

    fn sweep(base: &Path, writer: &str, state: State, now: u64) -> bool {
        let own = base.join("line/one");
        fs::create_dir_all(&own).unwrap();
        let note = own.join("whose-turn");
        crate::fs::local::private_file(&note, true).unwrap();
        fs::write(&note, format!("{writer} 42")).unwrap();
        let mut clearer = Clearer::new(base.into());
        clearer.clear_at = Instant::now();
        let mut whole = state.clone();
        whole.set_generation(whole.generation() + 1);
        clearer.clear(
            now,
            |_| Some(state.clone()),
            || {
                let seen = state.activity().get(writer);
                assert!(!seen.is_some_and(|a| a.last_ms == now), "asked");
                Some(Arc::new(whole.clone()))
            },
        );
        let turn = fs::read_to_string(note).unwrap();
        if turn == format!("{writer} over:42") {
            return true;
        }
        assert_eq!(turn, format!("{writer} 42"));
        false
    }

    #[test]
    fn unfinished_note_tracks_unsaved_files_until_commit() {
        use crate::checks::landing::{line::run, own_folder::make};
        use crate::ownership::own_folder::{LANDS, PLAN, folders_of, own_place};
        let base = std::env::temp_dir().join(format!("ls-keeper-note-{}", std::process::id()));
        let root = base.join("repo");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let state = root.parent().unwrap().join("state");
        run(&root, &["init", "-q", "-b", "main"]).unwrap();
        let commit = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qm",
            "draft",
            "--allow-empty",
        ];
        run(&root, &commit).unwrap();
        let own = own_place(&state, &root.join(".git"));
        crate::fs::local::private_directory(&own).unwrap();
        fs::write(own.join(ON), root.to_str().unwrap()).unwrap();
        fs::write(own.join(LANDS), "origin\nmain").unwrap();
        let folder = folders_of(&state, &root, &own).join("worker");
        make(&state, &root, &folder, Some("host.one")).unwrap();
        let notes = agents::ours_of(&folder).unwrap();
        fs::write(notes.join(ENDED), "").unwrap();
        fs::write(notes.join(PLAN), "").unwrap();
        let check = || {
            assert!(!clear(&state, (&folder, "host.one"), true, "Draft").unwrap());
            unfinished::read(&state, &root, "host.two")
        };
        assert!(check().is_none());
        fs::remove_file(notes.join(PLAN)).unwrap();
        fs::write(folder.join("draft"), "v1").unwrap();
        let (text, receipts) = check().unwrap();
        assert!(text.contains("Draft") && text.contains("left unfinished work"));
        crate::git::test_support::git(&folder, &["add", "draft"]);
        crate::git::test_support::git(&folder, &commit);
        assert!(check().is_none());
        fs::write(folder.join("draft"), "v2").unwrap();
        assert!(check().is_some());
        for receipt in receipts {
            receipt.set_len(0).unwrap();
        }
        assert!(check().is_some());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn an_unknown_parent_keeps_the_turn_but_an_ended_parent_releases_it() {
        let base = std::env::temp_dir().join(format!("ls-parent-{}", std::process::id()));
        let now = crate::time::clock::now_ms() + 1_200_000;
        let mut state = State::default();
        let writer = "antigravity.conversation.w123456abcdef";
        activity(&mut state, writer, None, now, 0, false);
        activity(&mut state, "claude-code.one", None, now, 0, true);
        activity(
            &mut state,
            "claude-code.one.child",
            Some("claude-code.one"),
            now,
            0,
            false,
        );
        assert!(sweep(&base, "claude-code.one.child", state.clone(), now));
        assert!(!sweep(&base, writer, state, now));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_turn_waits_for_five_idle_minutes_and_open_tools() {
        let base = std::env::temp_dir().join(format!("ls-idle-turn-{}", std::process::id()));
        let now = crate::time::clock::now_ms() + 1_200_000;
        let writer = "codex.one";
        let child = "codex.two";
        let mut state = State::default();
        activity(&mut state, writer, None, now - 299_999, 0, false);
        assert!(!sweep(&base, writer, state.clone(), now));
        activity(
            &mut state,
            writer,
            None,
            now - 1_200_000,
            now - 299_999,
            false,
        );
        assert!(!sweep(&base, writer, state.clone(), now));
        activity(&mut state, writer, None, now - 1_200_000, 0, false);
        activity(&mut state, child, Some(writer), 0, now, false);
        assert!(!sweep(&base, writer, state.clone(), now));
        activity(&mut state, child, Some(writer), 0, now - 1_200_000, false);
        let run = serde_json::from_value(serde_json::json!({
            "session_id": child, "workspace": &base, "started_ms": crate::shell::now_ms() - 1_200_000,
            "started_clock_ms": now - 1_200_000, "admitted": false, "before": {"Err":"test"}
        })).unwrap();
        crate::shell::start(&base, "test", &run).unwrap();
        assert!(!sweep(&base, writer, state.clone(), now));
        assert_eq!(crate::shell::close_session(&base, child, "done"), 1);
        crate::shell::edit_started(&base, "edit", writer, &base, BTreeMap::new()).unwrap();
        assert!(!sweep(&base, writer, state.clone(), now));
        assert_eq!(crate::shell::close_edits(&base, writer), 1);
        activity(&mut state, writer, None, now - 300_000, 0, false);
        activity(&mut state, "codex.other", None, now, now, false);
        let elsewhere = "codex.one.child.w12345678";
        activity(
            &mut state,
            elsewhere,
            Some("codex.one.child"),
            now,
            0,
            false,
        );
        assert!(!sweep(&base, writer, state.clone(), now));
        activity(&mut state, elsewhere, None, now, 0, true);
        activity(&mut state, writer, None, now + 864_000_000, 0, false);
        assert!(
            sweep(&base, writer, state.clone(), now),
            "from before a reboot"
        );
        activity(&mut state, writer, None, now - 300_000, 0, false);
        let note = base.join("line/one/whose-turn");
        fs::write(&note, format!("{writer} 42")).unwrap();
        let long_ago = SystemTime::now() - Duration::from_secs(300);
        let file = fs::File::options().write(true).open(&note).unwrap();
        file.set_modified(long_ago).unwrap();
        let mut clearer = Clearer::new(base.clone());
        clearer.clear_at = Instant::now();
        clearer.clear(
            now,
            |_| Some(state.clone()),
            || {
                fs::write(&note, format!("{writer} 42")).unwrap();
                Some(Arc::new(state.clone()))
            },
        );
        assert_eq!(fs::read_to_string(&note).unwrap(), format!("{writer} 42"));
        assert!(sweep(&base, writer, state, now));
        let mut clearer = Clearer::new(base.clone());
        clearer.clear_at = Instant::now();
        clearer.clear(now, |_| panic!("asked"), || panic!("asked"));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_waiting_piece_and_a_working_lander_each_count_as_landing() {
        let base = std::env::temp_dir().join(format!("ls-keeper-{}", std::process::id()));
        let own = base.join("line/one");
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join(ON), base.to_str().unwrap()).unwrap();
        let mut keeper = Keeper::for_lines(base.clone());
        let not_before = Lander::NotBefore(Instant::now() + Duration::from_secs(600));
        keeper.landers.insert(own.clone(), not_before);
        assert!(keeper.look(), "a piece waits");
        fs::remove_file(own.join(CALLED)).unwrap();
        assert!(!keeper.look(), "nothing is left to land");

        let lander = GroupCommand::configured(Path::new("cat"), |command| {
            command.stdin(Stdio::piped()).stdout(Stdio::null());
        });
        let mut lander = lander.spawn_detached().unwrap();
        let ends = lander.stdin.take();
        keeper.landers.insert(own.clone(), Lander::Runs(lander));
        assert!(!keeper.look(), "nobody called the lander that looks");
        fs::write(own.join(CALLED), "").unwrap();
        assert!(keeper.look(), "a lander works");
        fs::remove_file(own.join(CALLED)).unwrap();
        drop(ends);
        let Some(Lander::Runs(lander)) = keeper.landers.get_mut(&own) else {
            panic!("the lander was dropped");
        };
        lander.wait().unwrap();
        assert!(!keeper.look(), "the lander has ended");
        assert!(
            !base.join(crate::fs::local::PROGRAMS).exists(),
            "signing scripts started in the landing fixture"
        );
        fs::remove_dir_all(&base).unwrap();
    }
}
