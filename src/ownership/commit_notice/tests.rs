use super::super::commit_mine::{Left, Refusal};
use super::*;

const LIMIT: usize = langspan_core::MESSAGE_BYTES;

fn left(files: &[(&str, &[&str])]) -> MineReport {
    let left = files.iter().map(|(path, sessions)| Left {
        path: (*path).to_owned(),
        sessions: sessions.iter().map(|s| (*s).to_owned()).collect(),
    });
    MineReport {
        result: "nothing_to_commit",
        session_id: "me".into(),
        commit: None,
        paths: Vec::new(),
        claimed: Vec::new(),
        left: left.collect(),
        running: BTreeMap::new(),
        refused: Vec::new(),
        reverts: Vec::new(),
        reverts_unchecked: None,
        index: None,
        moved: false,
        unread: Vec::new(),
    }
}

#[test]
fn the_reason_is_the_largest_groups_and_the_command_its_main_writers() {
    let report = left(&[
        ("gen.json", &[]),
        ("a", &["bob"]),
        ("b", &["bob", "carol"]),
        ("c", &["carol"]),
        ("d", &["carol"]),
    ]);
    assert_eq!(
        handoff_text(&report, "lead", " Rest.").unwrap(),
        "Done; this commit took nothing: 4 file(s) hold other sessions' changes. Once that session ends, `langspan adopt -- carol` takes over its lines in 3 of them. Rest."
    );
}

#[test]
fn a_file_left_for_two_reasons_counts_once() {
    let report = left(&[("a", &[]), ("a", &["bob"]), ("b", &[])]);
    let (why, paths) = largest_group(&report).unwrap();
    assert!(why == Why::Others && paths == BTreeSet::from(["a"]));
}

#[test]
fn a_reason_gives_way_in_steps_so_that_the_message_always_fits() {
    let report = left(&[("one.json", &[]), ("two.json", &[])]);
    let whys = why_nothing(&report, "lead");
    assert_eq!(whys.len(), 3);
    assert!(whys[0].contains("-m MESSAGE one.json two.json`"));
    assert!(whys[1].contains("-m MESSAGE PATH...`"));
    assert!(!whys[2].contains('`'));
    let bare = "Done; this commit took nothing.".len();
    for why in whys.iter().map(String::as_str).chain([""]) {
        let rest = "r".repeat(LIMIT - bare - why.len());
        let text = handoff_text(&report, "lead", &rest).unwrap();
        assert_eq!(text, format!("Done; this commit took nothing{why}.{rest}"));
        assert_eq!(text.len(), LIMIT);
    }
    let over = handoff_text(&report, "lead", &"r".repeat(LIMIT)).unwrap_err();
    assert!(over.to_string().contains("shorter --report"), "{over}");
}

#[test]
fn a_path_a_shell_would_read_otherwise_is_never_put_in_the_command() {
    for path in ["two words", "a;b", "-rf", "line\nbreak", "$(x)", "é"] {
        let whys = why_nothing(&left(&[(path, &[])]), "lead");
        assert!(whys[0].contains("MESSAGE PATH...`"), "{whys:?}");
        assert!(whys.iter().all(|why| !why.contains(path)), "{whys:?}");
    }
}

#[test]
fn the_senders_files_are_not_another_sessions() {
    let report = left(&[("a.txt", &["me"])]);
    let text = handoff_text(&report, "bob", "").unwrap();
    assert_eq!(
        text,
        "Done; this commit took nothing: 1 file(s) hold this session's changes."
    );
    let mixed = left(&[("a.txt", &["me", "carol"])]);
    assert!(why_nothing(&mixed, "bob")[0].contains("adopt -- carol"));
}

#[test]
fn a_shared_commit_waits_for_every_writer() {
    for sessions in [&["carol"][..], &[]] {
        let mut report = left(&[]);
        report.session_id = "alice".into();
        report.refused.push(Refusal::example("a.txt", sessions));
        let text = handoff_text(&report, "bob", "").unwrap();
        assert!(text.contains("Once no other session is working on these files, `langspan commit --shared -m MESSAGE a.txt` takes them whole"), "{text}");
        for size in 0..=LIMIT - "Done; this commit took nothing.".len() {
            let text = handoff_text(&report, "bob", &"r".repeat(size)).unwrap();
            assert!(text.len() <= LIMIT);
            if text.contains('`') {
                assert!(text.contains("Once no other session is working on these files, `langspan commit --shared -m MESSAGE a.txt` takes them whole"), "{text}");
            }
        }
    }
}

#[test]
fn another_writers_separate_hunk_takes_priority_over_unclear_lines() {
    let mut report = left(&[("shared.txt", &["carol"])]);
    report.session_id = "alice".into();
    report.refused.push(Refusal::example("shared.txt", &[]));
    let text = handoff_text(&report, "bob", "").unwrap();
    assert!(
        text.contains("other sessions' changes") && text.contains("adopt -- carol"),
        "{text}"
    );
    report
        .running
        .insert("shared.txt".into(), BTreeSet::from(["alice.worker".into()]));
    assert_eq!(largest_group(&report).unwrap().0, Why::Running);
    report
        .refused
        .push(Refusal::example("shared.txt", &["carol"]));
    assert_eq!(largest_group(&report).unwrap().0, Why::NotApart);
}
