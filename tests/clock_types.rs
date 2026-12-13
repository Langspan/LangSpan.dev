use langspan::time::clock::{BootMs, UnixMs, anchored_wall};
use langspan_core::ClockAnchor;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[test]
fn unix_arithmetic() {
    let earlier = UnixMs::from_millis(2_000);
    let later = UnixMs::from_millis(5_000);
    let duration = Duration::from_millis(3_000);
    assert_eq!(later - earlier, duration);
    assert_eq!(earlier - later, Duration::ZERO);
    assert_eq!(earlier + duration, later);
    assert_eq!(later - duration, earlier);
    assert_eq!(later.as_millis(), 5_000);
}

#[test]
fn clock_readings() {
    let first = BootMs::now();
    assert!(BootMs::now() >= first);
    assert!(UnixMs::now().as_millis() > 1_577_836_800_000);
}

#[test]
fn anchored_wall_uses_anchor_when_present() {
    let anchor = ClockAnchor {
        generation: 1,
        clock_ms: 2_000,
        wall_ms: 1_600_000_000_000,
    };
    for millis in [1_000, 3_000] {
        let boot = BootMs::from_millis(millis);
        assert_eq!(boot.as_millis(), millis);
        assert_eq!(
            anchored_wall(Some(anchor), boot).as_millis(),
            anchor.wall(millis)
        );
    }
}

#[test]
fn missing_anchor_reads_wall_time() {
    let before = UnixMs::now();
    let wall = anchored_wall(None, BootMs::from_millis(42));
    let after = UnixMs::now();
    assert!((before.min(after)..=before.max(after)).contains(&wall));
}

fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            rust_files(&path, files);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
}

fn relative(path: &Path) -> String {
    path.strip_prefix(env!("CARGO_MANIFEST_DIR"))
        .unwrap()
        .to_str()
        .unwrap()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

fn now_ms_definitions(file: &Path) -> Vec<String> {
    fs::read_to_string(file)
        .unwrap()
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let defines_now_ms = line.split_once("fn ").is_some_and(|(_, name)| {
                name.trim_start()
                    .strip_prefix("now_ms")
                    .is_some_and(|rest| rest.trim_start().starts_with('('))
            });
            defines_now_ms.then(|| format!("{}:{}", relative(file), index + 1))
        })
        .collect()
}

#[test]
fn shell_has_no_now_ms() {
    let hits = now_ms_definitions(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shell.rs"));
    assert!(hits.is_empty(), "fn now_ms in {}", hits.join(", "));
}

#[test]
fn no_private_now_ms_copies() {
    let mut files = Vec::new();
    rust_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let mut hits: Vec<_> = files
        .iter()
        .filter(|file| {
            !matches!(
                relative(file).as_str(),
                "src/time/clock.rs" | "src/daemon.rs"
            )
        })
        .flat_map(|file| now_ms_definitions(file))
        .collect();
    hits.sort();
    assert!(hits.is_empty(), "fn now_ms in {}", hits.join(", "));
}
