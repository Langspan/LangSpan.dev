use super::{super::*, *};

const KEPT: u64 = 120_000;
const HOUR: u64 = 3_600_000;
const WEEK: u64 = 7 * DAY_MS;
const START: u64 = 30 * DAY_MS;

struct Marks {
    state: PathBuf,
    now: u64,
}

impl Marks {
    fn new(name: &str) -> Self {
        let state = std::env::temp_dir().join(format!("ls-tidy-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&state);
        crate::fs::local::private_directory(&records(&state)).unwrap();
        let now = now_ms();
        Self { state, now }
    }

    fn after(&self, ms: u64) -> Clocks {
        Clocks {
            day_ms: self.now + ms,
            boot_ms: START + ms,
        }
    }

    fn write(&self, path: PathBuf, finished_ms: Option<u64>) -> PathBuf {
        let mark = EditMark {
            session_id: "peer".into(),
            workspace: PathBuf::from("/w"),
            started_ms: self.now,
            finished_ms,
            files: BTreeMap::new(),
        };
        write_mark(&path, &mark).unwrap();
        path
    }

    fn open(&self, name: &str, finished_ms: Option<u64>) -> PathBuf {
        self.write(open_mark(&self.state, name), finished_ms)
    }

    fn finished(&self, name: &str, finished_ms: u64) {
        let path = self.open(name, Some(finished_ms));
        into_its_folder(&self.state, &path, finished_ms).unwrap();
    }

    fn run(&self, started_ms: u64, started_clock_ms: u64, ended: &serde_json::Value) {
        let mut run = serde_json::json!({
            "session_id": "shell", "workspace": "/w", "admitted": false,
            "started_ms": started_ms, "started_clock_ms": started_clock_ms,
            "before": {"Err": "test"}, "finished_ms": null, "changed": null,
        });
        let fields = run.as_object_mut().unwrap();
        fields.extend(ended.as_object().unwrap().clone());
        let run = serde_json::from_value(run).unwrap();
        write_record(&record_path(&self.state, "run", false), &run).unwrap();
    }

    fn tidier(&self) -> EditTidier {
        EditTidier::new(self.state.clone())
    }

    fn left(&self) -> Vec<String> {
        let stem = |path: PathBuf| path.file_stem().unwrap().to_string_lossy().into_owned();
        let finished = finished_folders(&self.state).flat_map(|(folder, _)| marks_in(&folder));
        let mut left: Vec<_> = loose_marks(&self.state).chain(finished).map(stem).collect();
        left.sort();
        left
    }
}

impl Drop for Marks {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.state);
    }
}

#[test]
fn finished_marks_go_after_two_minutes_and_an_open_edits_after_a_day() {
    let marks = Marks::new("ages");
    marks.finished("finished", marks.now);
    marks.open("open", None);
    let mut tidier = marks.tidier();
    tidier.tidy(marks.after(0));
    tidier.tidy(marks.after(KEPT - 1));
    assert_eq!(marks.left(), ["finished", "open"]);
    tidier.tidy(marks.after(2 * KEPT));
    assert_eq!(marks.left(), ["open"]);
    assert_eq!(
        finished_folders(&marks.state).count(),
        0,
        "the folder went too"
    );
    tidier.tidy(marks.after(DAY_MS - KEPT));
    assert_eq!(marks.left(), ["open"]);
    tidier.tidy(marks.after(DAY_MS + KEPT));
    assert!(marks.left().is_empty());
}

#[test]
fn a_result_sent_again_beside_a_coordinator_that_tidies_is_not_a_second_edit() {
    let marks = Marks::new("again");
    let finished = marks.now - 110_000;
    marks.finished("edit", finished);
    let mut tidier = marks.tidier();
    tidier.tidy(marks.after(0));
    tidier.tidy(marks.after(110_000));
    edit_finished(
        &marks.state,
        "edit",
        "peer",
        Path::new("/w"),
        BTreeMap::new(),
    )
    .unwrap();
    let first = finished_folder(&marks.state, finished).join("edit.json");
    assert!(first.exists(), "the first mark is gone");
    assert_eq!(marks.left(), ["edit"]);
}

#[test]
fn a_mark_a_crash_cut_short_is_kept_as_an_open_edits() {
    let marks = Marks::new("torn");
    let torn = marks.open("torn", None);
    replace_unsynced(&torn, b"{\"ses").unwrap();
    let mut tidier = marks.tidier();
    tidier.tidy(marks.after(0));
    tidier.tidy(marks.after(HOUR));
    assert_eq!(marks.left(), ["torn"]);
}

#[test]
fn a_mark_whose_hook_was_killed_before_moving_it_goes_as_a_finished_one() {
    let marks = Marks::new("unmoved");
    marks.open("edit", None);
    let mut tidier = marks.tidier();
    tidier.tidy(marks.after(0));
    let path = marks.open("edit", Some(marks.now + HOUR));
    let minutes_ago = std::time::SystemTime::now() - std::time::Duration::from_millis(KEPT);
    let written = fs::File::options().write(true).open(path).unwrap();
    written.set_modified(minutes_ago).unwrap();
    tidier.tidy(marks.after(HOUR));
    tidier.tidy(marks.after(HOUR + KEPT - 1));
    assert_eq!(marks.left(), ["edit"]);
    tidier.tidy(marks.after(HOUR + 2 * KEPT));
    assert!(marks.left().is_empty());
}

#[test]
fn marks_an_earlier_version_left_are_removed_as_well() {
    let marks = Marks::new("beside");
    let beside = |name: &str| crate::shell::marks(&marks.state).join(name);
    marks.write(beside("finished.json"), Some(marks.now));
    marks.write(beside("open.json"), None);
    let mut tidier = marks.tidier();
    tidier.tidy(marks.after(0));
    assert_eq!(marks.left(), ["finished", "open"]);
    tidier.tidy(marks.after(KEPT));
    assert_eq!(marks.left(), ["open"]);
    tidier.tidy(marks.after(DAY_MS + KEPT));
    assert!(marks.left().is_empty());
}

#[test]
fn the_next_coordinator_counts_anew_and_removes_what_the_last_one_left() {
    let marks = Marks::new("next");
    marks.finished("finished", marks.now);
    marks.open("open", None);
    marks.tidier().tidy(marks.after(0));
    let mut next = marks.tidier();
    next.tidy(marks.after(2 * DAY_MS));
    assert_eq!(marks.left(), ["finished", "open"]);
    next.tidy(marks.after(2 * DAY_MS + KEPT));
    assert!(marks.left().is_empty());
}

#[test]
fn a_time_of_day_set_forward_or_back_removes_no_mark_early() {
    let marks = Marks::new("clock");
    for day_ms in [marks.now + WEEK, marks.now - WEEK] {
        marks.finished("finished", marks.now);
        marks.open("open", None);
        let set = |ms: u64| Clocks {
            day_ms: day_ms + ms,
            ..marks.after(ms)
        };
        let mut tidier = marks.tidier();
        tidier.tidy(marks.after(0));
        tidier.tidy(set(KEPT - 1));
        assert_eq!(marks.left(), ["finished", "open"]);
        tidier.tidy(set(DAY_MS - KEPT));
        assert_eq!(marks.left(), ["open"]);
    }
}
#[test]
fn a_mark_that_comes_into_an_old_folder_keeps_its_folder() {
    let marks = Marks::new("refilled");
    marks.finished("old", marks.now);
    let folder = finished_folder(&marks.state, marks.now);
    let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_millis(HOUR);
    let opened = fs::File::open(&folder).unwrap();
    opened.set_modified(hour_ago).unwrap();
    let before = written_ms(&folder);
    let mut tidier = marks.tidier();
    tidier.tidy(marks.after(0));
    marks.finished("new", marks.now);
    assert!(!remove(&folder, before), "it came in after the last look");
    tidier.tidy(marks.after(HOUR));
    assert_eq!(marks.left(), ["new", "old"]);
    tidier.tidy(marks.after(HOUR + KEPT));
    assert!(marks.left().is_empty());
}

#[test]
fn a_mark_stays_while_a_shell_run_that_overlapped_the_edit_is_going() {
    let marks = Marks::new("run");
    let going = &serde_json::json!({});
    let ended = &serde_json::json!({"finished_ms": marks.now + 1});
    let background = &serde_json::json!({"finished_ms": marks.now + 1, "background": true});
    let is_left_after = |ms: u64| {
        marks.finished("edit", marks.now);
        let mut tidier = marks.tidier();
        tidier.tidy(marks.after(ms - KEPT));
        tidier.tidy(marks.after(ms));
        !marks.left().is_empty()
    };
    let next_folder = (marks.now / FOLDER_MS + 1) * FOLDER_MS;
    for (what, started_ms, ended, is_kept) in [
        ("going", marks.now, going, true),
        ("in the background", marks.now, background, true),
        ("over", marks.now, ended, false),
        ("begun after that folder", next_folder + 1, going, false),
        ("the clock set forward since", marks.now - WEEK, going, true),
        ("the clock set back since", marks.now + WEEK, going, true),
    ] {
        let begun = started_ms.saturating_sub(marks.now) % WEEK;
        marks.run(started_ms, START + begun, ended);
        assert_eq!(is_left_after(HOUR), is_kept, "{what}");
        assert!(!is_left_after(2 * HOUR), "{what}: longer than a call runs");
    }
    marks.run(marks.now, START + DAY_MS, going);
    assert!(!is_left_after(HOUR), "a run from before a restart");
}
