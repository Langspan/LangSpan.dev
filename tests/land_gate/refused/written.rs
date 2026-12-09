use super::*;

// This host's Git has no translations, so the wrapper rewrites a write's
// messages as a German Git would whenever the message locale is German.
const GIT_IN_GERMAN: &str = r#"#!/bin/sh
locale=${LC_ALL:-${LC_MESSAGES:-$LANG}}
case " $* " in
*" push "*)
    echo "$locale" >> "$WORK/.git/push-locales"
    case "$locale" in
    de*)
        said=$(mktemp)
        "$REAL_GIT" "$@" 2> "$said"
        status=$?
        sed -e 's/^hint: Updates were rejected because.*/Hinweis: Aktualisierungen wurden abgelehnt/' \
            -e 's/^hint:/Hinweis:/' -e 's/^error:/Fehler:/' "$said" >&2
        rm -f "$said"
        exit $status
        ;;
    esac
    ;;
esac
exec "$REAL_GIT" "$@"
"#;

fn git_in_german(w: &World) -> PathBuf {
    let real = Process::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    let bin = w.base.join("bin");
    fs::create_dir_all(&bin).unwrap();
    support::write_executable(
        bin.join("git"),
        GIT_IN_GERMAN
            .replace("$WORK", &w.work().display().to_string())
            .replace("$REAL_GIT", String::from_utf8(real.stdout).unwrap().trim()),
    );
    PathBuf::from(format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    ))
}

fn lands_after_a_refused_write_and_a_lost_turn(env: &[(&str, &Path)]) -> World {
    let w = World::new();
    let oid = w.commit("Alice", "one", "1");
    move_the_remote_on_write(&w, 1);
    let path = git_in_german(&w);
    let mut all = vec![(TURN_TTL, Path::new("1000")), ("PATH", path.as_path())];
    all.extend_from_slice(env);
    let receipt = submit(&w, &oid, &all);
    lose_the_turn_during_the_write(&w, std::slice::from_ref(&receipt));
    let r = terminal(&receipt);
    let log = owner_log(&receipt);
    assert_eq!(r["result"], "landed", "{r}\n{log}");
    assert!(
        log.lines().any(|line| line.starts_with("turn_lost")),
        "{log}"
    );
    assert!(log.contains("refused the write as stale"), "{log}");
    assert!(log.contains("[rejected] (fetch first)"), "{log}");
    assert_eq!(w.hub_file("one").as_deref(), Some("1"));
    let landed = git(&w.hub(), &["rev-list", "--count", "trunk"]);
    assert_eq!(
        landed.trim(),
        "3",
        "the base, the outside commit and one landing"
    );
    w
}

#[test]
fn a_stale_refusal_in_a_translated_git_clears_the_pending_write() {
    let (none, german) = (Path::new(""), Path::new("de_DE.UTF-8"));
    let w = lands_after_a_refused_write_and_a_lost_turn(&[
        ("LC_ALL", none),
        ("LANG", german),
        ("LC_MESSAGES", german),
    ]);
    let locales = fs::read_to_string(w.work().join(".git/push-locales")).unwrap();
    assert!(locales.lines().all(|locale| locale == "C"), "{locales}");
}

#[test]
fn a_stale_refusal_with_gits_advice_turned_off_clears_the_pending_write() {
    lands_after_a_refused_write_and_a_lost_turn(&[
        ("GIT_CONFIG_COUNT", Path::new("2")),
        ("GIT_CONFIG_KEY_0", Path::new("advice.pushUpdateRejected")),
        ("GIT_CONFIG_VALUE_0", Path::new("false")),
        ("GIT_CONFIG_KEY_1", Path::new("advice.pushFetchFirst")),
        ("GIT_CONFIG_VALUE_1", Path::new("false")),
    ]);
}

// The hook moves the remote and declines once, with a spoofed stale line.
const DECLINE_ONCE: &str = r#"#!/bin/sh
if mkdir declined 2>/dev/null; then
    env -u GIT_QUARANTINE_PATH git update-ref refs/heads/trunk refs/heads/outside
    echo " ! [rejected] HEAD -> trunk (fetch first)" >&2
    exit 1
fi
"#;

fn a_write_declined_by(hook: &str) {
    let w = World::new();
    let outside = outside_commit(&w);
    let oid = w.commit("Alice", "one", "1");
    support::write_executable(w.hub().join("hooks").join(hook), DECLINE_ONCE);
    let receipt = submit_in_c(&w, &oid, &[]);
    let r = terminal(&receipt);
    let log = owner_log(&receipt);
    assert!(w.hub().join("declined").is_dir(), "{log}");
    assert_eq!(r["result"], "landed", "{r}\n{log}");
    assert!(!log.contains("refused the write as stale"), "{log}");
    let landed = git(&w.hub(), &["rev-list", "--count", "trunk"]);
    assert_eq!(
        landed.trim(),
        "3",
        "the base, the outside commit and one landing"
    );
    assert_eq!(git(&w.hub(), &["rev-parse", "trunk~1"]).trim(), outside);
}

#[test]
fn a_write_a_pre_receive_hook_declines_keeps_its_pending_write() {
    a_write_declined_by("pre-receive");
}

#[test]
fn a_write_an_update_hook_declines_keeps_its_pending_write() {
    a_write_declined_by("update");
}
