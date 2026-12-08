use super::*;
use std::{io::BufRead, time::SystemTime};

const PEER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn setup(w: &World) -> PathBuf {
    git(
        &w.hub(),
        &["update-ref", &format!("refs/langspan/peers/{PEER}"), "main"],
    );
    let directory = w.alice.clone.join(".git/refs/langspan/remote/origin");
    fs::create_dir_all(&directory).unwrap();
    git(
        &w.alice.clone,
        &[
            "config",
            "remote.origin.uploadpack",
            &format!("test ! -f .git/refs/langspan/remote/origin/{PEER} && git-upload-pack"),
        ],
    );
    directory.join(format!("{PEER}.lock"))
}

fn age(path: &Path) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(7200))
        .unwrap();
}

fn enable(w: &World) {
    w.alice.enable(
        "Alice",
        &["--root", w.alice.clone.to_str().unwrap()],
        "enable",
    );
}

fn first_remote_event(log: &str) -> Option<Value> {
    log.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|event| {
            event["event"]
                .as_str()
                .is_some_and(|e| e.starts_with("remote_"))
        })
}

#[test]
fn ref_lock_log_waits_for_a_complete_remote_event() {
    assert!(first_remote_event(r#"{"event":"remote_ref_locked""#).is_none());
    let log = "{\"event\":\"remote_unavailable\"}\n{\"event\":\"remote_ref_locked\"}";
    assert_eq!(
        first_remote_event(log).unwrap()["event"],
        "remote_unavailable"
    );
}

fn locked(w: &World, path: &Path) -> Value {
    let log = w
        .alice
        .wait_for_log("a blocked fetch", |log| first_remote_event(log).is_some());
    let event = first_remote_event(&log).unwrap();
    assert_eq!(event["event"], "remote_ref_locked", "{log}");
    assert_eq!(event["lock_path"], path.to_str().unwrap(), "{log}");
    assert_eq!(event["retry_in_ms"], 0, "{log}");
    event
}

fn published(w: &World) {
    let name = format!("refs/langspan/peers/{}", w.alice.participant());
    support::wait_until(
        "the running coordinator publishes",
        Duration::from_secs(15),
        || w.hub().join(&name).is_file(),
    );
    assert_eq!(hub_refs(&w.hub(), &name).trim(), name);
}

#[test]
fn ref_lock_fresh_is_named_and_publication_resumes_after_manual_removal() {
    let w = World::new();
    let path = setup(&w);
    fs::write(&path, "").unwrap();
    enable(&w);
    assert!(locked(&w, &path)["age_seconds"].as_u64().unwrap() < 60);
    assert!(path.is_file());
    fs::remove_file(path).unwrap();
    published(&w);
}

#[test]
fn ref_lock_old_live_transaction_survives_until_its_abandoned_lock_is_cleared() {
    let w = World::new();
    let path = setup(&w);
    let foreign = w.alice.clone.join(".git/refs/heads/main.lock");
    fs::write(&foreign, "owner lock").unwrap();
    age(&foreign);
    let mut holder = Process::new("git")
        .arg("-C")
        .arg(&w.alice.clone)
        .args(["update-ref", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(
        holder.stdin.as_mut().unwrap(),
        "start\nverify refs/langspan/remote/origin/{PEER} {}\nprepare",
        "0".repeat(40)
    )
    .unwrap();
    let mut lines = std::io::BufReader::new(holder.stdout.take().unwrap()).lines();
    assert_eq!(lines.next().unwrap().unwrap(), "start: ok");
    assert_eq!(lines.next().unwrap().unwrap(), "prepare: ok");
    age(&path);
    enable(&w);
    assert!((7200..7260).contains(&locked(&w, &path)["age_seconds"].as_u64().unwrap()));
    assert!(path.is_file());
    let open = fs::File::open(&path).unwrap();
    holder.kill().unwrap();
    holder.wait().unwrap();
    assert!(path.is_file(), "killing Git left the prepared lock");
    fs::remove_file(&path).unwrap();
    drop(open);
    published(&w);
    assert!(!path.exists());
    assert_eq!(fs::read_to_string(foreign).unwrap(), "owner lock");
}
