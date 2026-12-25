use super::*;
use std::fs;

/// Issue #952: an in-flight name defined or mentioned in more than 3 files of
/// the asking workspace is too common and gives no briefing notice, while a
/// specific name (at most 3 files) still does.
#[test]
fn a_common_name_in_more_than_three_files_gives_no_inflight_notice() {
    use std::process::Command as Proc;

    let directory =
        std::env::temp_dir().join(format!("langspan-inflight-common-{}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    let (main, tree) = (directory.join("main"), directory.join("tree"));
    fs::create_dir_all(main.join("src")).unwrap();

    let base_files: [(&str, &str); 4] = [
        (
            "src/a.rs",
            "pub fn caller_a() { output(); at_bound(); parse_receipt(); }\n",
        ),
        ("src/b.rs", "pub fn caller_b() { output(); at_bound(); }\n"),
        ("src/c.rs", "pub fn caller_c() { output(); at_bound(); }\n"),
        ("src/d.rs", "pub fn caller_d() { output(); }\n"),
    ];
    for (rel, body) in &base_files {
        fs::write(main.join(rel), body).unwrap();
    }
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "Dev"][..],
        &["config", "user.email", "dev@example.invalid"][..],
        &["add", "-A"][..],
        &["commit", "-q", "-m", "base"][..],
    ] {
        assert!(
            Proc::new("git")
                .current_dir(&main)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    assert!(
        Proc::new("git")
            .current_dir(&main)
            .args(["worktree", "add", "-q", "-b", "feat"])
            .arg(&tree)
            .status()
            .unwrap()
            .success()
    );

    let new_defs = "pub fn output() -> u8 { 1 }\npub fn at_bound() -> u8 { 2 }\npub fn parse_receipt() -> u8 { 3 }\n";
    fs::write(tree.join("src/defs.rs"), new_defs).unwrap();

    let scan_tree = |index: &mut crate::graph::Index,
                     id: &str,
                     root: &std::path::Path,
                     extra: Option<(&str, &str)>| {
        let mut files = std::collections::BTreeMap::new();
        for (rel, body) in &base_files {
            files.insert(
                (*rel).to_owned(),
                crate::ids::sha256::hex(&crate::ids::sha256::digest(body.as_bytes())),
            );
        }
        let mut dirty = std::collections::BTreeMap::new();
        if let Some((rel, body)) = extra {
            files.insert(
                rel.to_owned(),
                crate::ids::sha256::hex(&crate::ids::sha256::digest(body.as_bytes())),
            );
            dirty.insert(rel.to_owned(), None);
        }
        let scan = crate::graph::ScanView {
            files,
            dirty,
            ..Default::default()
        };
        index
            .update(id, root, 0, &scan, Instant::now() + Duration::from_secs(10))
            .unwrap();
    };

    let mut index = crate::graph::Index::open(&directory.join("graph.sqlite3")).unwrap();
    scan_tree(&mut index, "main", &main, None);
    scan_tree(&mut index, "tree", &tree, Some(("src/defs.rs", new_defs)));

    let mut state = State::default();
    for (id, root) in [("main", &main), ("tree", &tree)] {
        langspan_core::StatusRecord::Workspace {
            key: id.into(),
            workspace: langspan_core::Workspace {
                workspace_id: id.into(),
                root: root.to_str().unwrap().into(),
                verified_overlaps: Vec::new(),
            },
        }
        .apply(&mut state)
        .unwrap();
        langspan_core::StatusRecord::WorkspaceGit {
            key: id.into(),
            git: langspan_core::WorkspaceGit {
                workspace_id: id.into(),
                repository_id: "repository".into(),
                branch_ref: None,
            },
        }
        .apply(&mut state)
        .unwrap();
    }
    langspan_core::StatusRecord::Session {
        key: "alice".into(),
        session: langspan_core::Session {
            session_id: "alice".into(),
            last_contact_wall_ms: 0,
            contact_origin_ms: None,
            workspace_id: "main".into(),
            generation: 0,
            parent: None,
            headless: false,
        },
    }
    .apply(&mut state)
    .unwrap();

    let concerned = BTreeSet::from(["src/a.rs".to_owned()]).into();
    let found = brief_inflight(&index, &state, "alice", "main", &concerned).unwrap();
    let names: Vec<&str> = found.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["at_bound", "parse_receipt"],
        "output (4 files) must be skipped; at_bound (3 files) and parse_receipt (1 file) kept"
    );

    drop(index);
    fs::remove_dir_all(directory).unwrap();
}
