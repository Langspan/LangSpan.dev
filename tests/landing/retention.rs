use super::*;
use std::time::SystemTime;

fn gated_world() -> World {
    let w = World::new();
    let root = w.work();
    fs::create_dir(root.join(".langspan")).unwrap();
    fs::write(
        root.join(".langspan/land.json"),
        r#"{"version":1,"onto":"main","gate":["sh","-c","pwd"]}"#,
    )
    .unwrap();
    git(&root, &["add", ".langspan"]);
    git(&root, &["commit", "-qm", "configure gate"]);
    git(&root, &["push", "-q", "origin", "main"]);
    w
}

fn gate(w: &World, root: &Path, commit: &str, floor: u64) -> std::process::Output {
    support::gate_command()
        .current_dir(root)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_STATE_FLOOR_BYTES", floor.to_string())
        .arg("--state-dir")
        .arg(w.base.join("state"))
        .args(["land", commit, "--session", "worker"])
        .output()
        .unwrap()
}

#[test]
fn ten_worktree_gates_keep_the_newest_eight_checkouts() {
    let w = gated_world();
    let mut checkouts = Vec::new();
    for i in 0..10 {
        let name = format!("worker-{i}");
        let root = w.base.join(&name);
        git(
            &w.work(),
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                root.to_str().unwrap(),
                "origin/main",
            ],
        );
        let (code, reason) = w.cli(&[
            "workspace",
            "add",
            &name,
            root.to_str().unwrap(),
            "--request-id",
            &name,
        ]);
        assert_eq!(code, 0, "{reason}");
        fs::write(root.join(&name), &name).unwrap();
        git(&root, &["add", &name]);
        git(&root, &["commit", "-qm", &name]);
        let out = gate(&w, &root, &git(&root, &["rev-parse", "HEAD"]), 0);
        assert!(out.status.success(), "{out:?}");
        let log = w.base.join(format!("state/land-gate-{name}.log"));
        assert!(log.is_file());
        let checkout = PathBuf::from(fs::read_to_string(log).unwrap().trim());
        assert!(checkout.is_dir());
        checkouts.push(checkout);
    }
    assert_eq!(
        fs::read_dir(w.base.join("state/gate-checkouts"))
            .unwrap()
            .count(),
        8
    );
    for (index, path) in checkouts.iter().enumerate() {
        assert_eq!(path.exists(), index >= 2, "{}", path.display());
    }
}

fn stale_cache(w: &World, id: u32) -> PathBuf {
    let path = w
        .base
        .join(format!("state/gate-checkouts/lsh1-gate-{id:032x}"));
    support::private_dir(&path);
    let lock = fs::File::create(path.join("lock")).unwrap();
    lock.set_permissions(fs::Permissions::from_mode(0o600))
        .unwrap();
    let old = SystemTime::now() - Duration::from_secs(49 * 3600);
    lock.set_modified(old).unwrap();
    fs::File::open(&path).unwrap().set_modified(old).unwrap();
    path
}

#[cfg(debug_assertions)]
fn land_on_volume(w: &World, volume: &str) -> std::process::Output {
    support::gate_command()
        .current_dir(w.work())
        .env("LANGSPAN_AUTOSTART", "off")
        .env_remove("LANGSPAN_STATE_FLOOR_BYTES")
        .env("LANGSPAN_TEST_STATE_VOLUME", volume)
        .arg("--state-dir")
        .arg(w.base.join("state"))
        .args(["land", "feature-a", "--session", "worker"])
        .output()
        .unwrap()
}

#[cfg(debug_assertions)]
#[test]
fn default_floor_lands_with_47_gb_free_on_a_228_gb_disk() {
    let w = gated_world();
    let out = land_on_volume(&w, "47000000000/228000000000");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(git(&w.hub(), &["show", "main:a.txt"]), "A");
}

#[cfg(debug_assertions)]
#[test]
fn default_floor_refuses_in_words_below_ten_percent() {
    let w = gated_world();
    let before = git(&w.hub(), &["rev-parse", "main"]);
    let out = land_on_volume(&w, "3000000000/40000000000");
    let words = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(2), "{words}");
    assert!(
        words.starts_with(
            "Not landed: LangSpan needs 4 GB free for gate builds and 3 GB is free on "
        ),
        "{words}"
    );
    assert!(words.contains("Retrying will not help"), "{words}");
    assert_eq!(git(&w.hub(), &["rev-parse", "main"]), before);
}

#[cfg(debug_assertions)]
#[test]
fn default_floor_lands_at_the_ten_gb_cap() {
    let w = gated_world();
    let out = land_on_volume(&w, "10000000000/228000000000");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(git(&w.hub(), &["show", "main:a.txt"]), "A");
}

#[test]
fn a_locked_stale_checkout_survives_rotation() {
    let w = gated_world();
    support::private_dir(&w.base.join("state/gate-checkouts"));
    let held = stale_cache(&w, 1);
    let idle = stale_cache(&w, 2);
    let lock = fs::File::open(held.join("lock")).unwrap();
    lock.lock().unwrap();
    let out = gate(&w, &w.work(), "feature-a", 0);
    assert!(out.status.success(), "{out:?}");
    assert!(held.join("lock").exists());
    assert!(!idle.exists(), "unused 49-hour-old checkout survived");
}

#[test]
fn disk_floor_prunes_idle_state_and_refuses_before_building() {
    let w = gated_world();
    support::private_dir(&w.base.join("state/gate-checkouts"));
    let held = stale_cache(&w, 1);
    let idle = stale_cache(&w, 2);
    let lock = fs::File::open(held.join("lock")).unwrap();
    lock.lock().unwrap();
    let proof = w.base.join("state/promotion-proof");
    support::private_dir(&proof);
    let target = proof.join("cargo-target.noindex");
    support::private_dir(&target);
    fs::write(target.join("active"), b"building").unwrap();
    let verifier = fs::File::create(proof.join("lock")).unwrap();
    verifier
        .set_permissions(fs::Permissions::from_mode(0o600))
        .unwrap();
    verifier.lock().unwrap();
    let out = gate(&w, &w.work(), "feature-a", u64::MAX);
    assert!(!out.status.success(), "gate built below its disk floor");
    let reason = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    for area in ["disk floor", "gate-checkouts", "promotion-proof", "journal"] {
        assert!(reason.contains(area), "{reason}");
    }
    assert!(!idle.exists());
    assert!(held.join("lock").exists());
    assert_eq!(fs::read(target.join("active")).unwrap(), b"building");
    assert!(!w.base.join("state/land-gate-app.log").exists());
}
