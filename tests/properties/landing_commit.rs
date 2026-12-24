use super::*;
use crate::ownership::attribution::properties::generators;
use proptest::prelude::*;

use crate::fs::landing_repo::Repo;

fn entry(session: &str, old: &str, new: &str) -> Entry {
    Entry {
        session_id: session.into(),
        path: "f".into(),
        at_ms: crate::shell::now_ms(),
        after: crate::fs::file_state::version_of(Some(new.as_bytes())),
        lines: crate::regions::line_keys::diff_lines(old.as_bytes(), new.as_bytes()),
        partial: false,
        adopted_from: None,
    }
}

fn reading(named: Option<&BTreeSet<String>>) -> Reading<'_> {
    Reading {
        head: None,
        deadline: Instant::now() + Duration::from_secs(30),
        made: None,
        named,
        versions: None,
    }
}

fn selected(plan: &Planned) -> &[usize] {
    let [(_, Choice::Hunks(indices))] = plan.staged.as_slice() else {
        panic!("expected exactly one partially staged file")
    };
    indices
}

proptest! {
    #![proptest_config(generators::config(
        concat!(env!("CARGO_MANIFEST_DIR"), "/proptest-regressions/properties/landing_commit.txt"),
        8,
    ))]

    #[test]
    fn named_and_unnamed_plans_select_only_my_hunks(
        owners in prop::collection::vec(any::<bool>(), 1..12),
        peer in generators::session(),
    ) {
        let owners: Vec<_> = [true, false].into_iter().chain(owners).collect();
        let mut patch = "diff --git a/f b/f\n--- a/f\n+++ b/f\n".to_owned();
        let mut entries = Vec::new();
        let mut expected = Vec::new();
        for (i, mine) in owners.into_iter().enumerate() {
            let row = 1 + i * 3;
            patch.push_str(&format!("@@ -{row} +{row} @@\n-old{i}\n+new{i}\n"));
            entries.push(entry(
                if mine { "me" } else { peer },
                &format!("old{i}\n"),
                &format!("new{i}\n"),
            ));
            if mine {
                expected.push(i);
            }
        }
        let files = super::super::commit_diff::parse_diff(patch.as_bytes()).unwrap();
        let named = BTreeSet::from(["f".to_owned()]);
        let root = std::env::temp_dir().join(private_name());
        for paths in [None, Some(&named)] {
            let p = plan("me", &root, files.clone(), &entries, reading(paths));
            prop_assert!(p.refused.is_empty());
            prop_assert_eq!(selected(&p), &expected);
        }
        let p = plan("me", &root, files, &entries[1..2], reading(Some(&named)));
        prop_assert!(p.staged.is_empty());
        prop_assert!(!p.refused.is_empty());
    }

    #[test]
    fn ambiguous_hunks_leave_other_hunks_available(
        n in 2usize..80,
        peer in generators::session(),
    ) {
        let patch = format!(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-one\n+first\n@@ -{n} +{n} @@\n-two\n+second\n"
        );
        let files = super::super::commit_diff::parse_diff(patch.as_bytes()).unwrap();
        let entries = [
            entry("me", "one\n", "first\n"),
            entry("me", "two\n", "second\n"),
            entry(peer, "two\n", "second\n"),
        ];
        let p = plan(
            "me",
            &std::env::temp_dir().join(private_name()),
            files,
            &entries,
            reading(None),
        );
        prop_assert_eq!(selected(&p), &[0]);
        prop_assert_eq!(p.refused.len(), 1);
    }

    #[test]
    fn git_failures_include_the_diagnostic(
        path in "[a-z]{3,14}",
    ) {
        let repo = Repo::new();
        let err = git_in(
            &repo.0,
            &["show", &format!(":{path}")],
            None,
            reading(None).deadline,
        )
        .unwrap_err();
        let (_, diagnostic) = err
            .split_once("Git said: ")
            .expect("Git diagnostic missing");
        prop_assert!(diagnostic.contains(&path));
    }

    #[test]
    fn unknown_peer_edits_do_not_hide_accounted_lines(
        n in 1usize..25,
        peer in generators::session(),
    ) {
        let repo = Repo::new();
        let before = format!("one\n{}two\n", "gap\n".repeat(n));
        fs::write(repo.0.join("f"), &before).unwrap();
        repo.run(&["add", "f"]);
        let head = repo.commit(None, "base");
        repo.run(&["update-ref", "HEAD", &head]);
        let after = before.replace("one", "first").replace("two", "second");
        fs::write(repo.0.join("f"), after).unwrap();
        let mut other = entry(peer, "two\n", "second\n");
        other.lines = None;
        let entries = [entry("me", "one\n", "first\n"), other];
        let r = Reading {
            head: Some(&head),
            ..reading(None)
        };
        let files = diff(&repo.0, &["HEAD"], &[], r.deadline).unwrap();
        let p = plan("me", &repo.0, files, &entries, r);
        prop_assert_eq!(selected(&p), &[0]);
    }

    #[test]
    fn index_reconciliation_keeps_unrelated_staging(
        text in "[a-z]{2,20}",
        other in "[A-Z]{2,16}",
    ) {
        let repo = Repo::new();
        fs::write(repo.0.join("peer"), &other).unwrap();
        repo.run(&["add", "peer"]);
        fs::write(repo.0.join("f"), &text).unwrap();
        let entries = [entry("me", "", &text)];
        let committed = Committed::from([("f".to_owned(), BTreeSet::new())]);
        update_shared_index(
            &repo.0,
            &repo.0.join(".git"),
            "me",
            &committed,
            &entries,
            reading(None),
        )
        .unwrap();
        prop_assert_eq!(repo.run(&["show", ":f"]), text);
        prop_assert_eq!(repo.run(&["show", ":peer"]), other);
    }

    #[test]
    fn head_versions_no_longer_compete_with_later_whole_file_writes(
        old in "[a-z]{2,12}",
        new in "[A-Z]{2,12}",
        peer in generators::session(),
    ) {
        let repo = Repo::new();
        fs::write(repo.0.join("f"), &old).unwrap();
        repo.run(&["add", "f"]);
        let head = repo.commit(None, "base");
        repo.run(&["update-ref", "HEAD", &head]);
        fs::write(repo.0.join("f"), &new).unwrap();
        let mut own = entry("me", &old, &new);
        own.lines = None;
        let mut other = entry(peer, "", &old);
        other.at_ms = own.at_ms - 1;
        let r = Reading {
            head: Some(&head),
            ..reading(None)
        };
        let files = diff(&repo.0, &["HEAD"], &[], r.deadline).unwrap();
        let p = plan("me", &repo.0, files, &[other, own], r);
        prop_assert!(matches!(p.staged.as_slice(), [(_, Choice::Whole)]));
        prop_assert!(p.refused.is_empty());
    }

    #[test]
    fn only_executed_adoptions_identify_the_adopter(
        peer in generators::session(),
        message in "[a-z ]{1,30}",
    ) {
        let command = format!("langspan commit --mine --adopt {peer} -m '{message}'");
        prop_assert!(!crate::shell::sender::sender_calls(&command).is_empty());
        let quoted = format!("printf '%s' \"{command}\"");
        prop_assert!(crate::shell::sender::sender_calls(&quoted).is_empty());
    }
}
