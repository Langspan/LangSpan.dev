use super::*;
use std::path::Path;

const HOLDER: &str = "claude-code.aaaaaaaa";
const CALLER: &str = "codex.bbbbbbbb";

fn occupied() -> (Fixture, PathBuf, PathBuf) {
    let mut f = Fixture::new();
    let root = fs::canonicalize(f.root.join("workspace")).unwrap();
    support::git(&root, &["init", "-q"]);
    for (file, body) in [
        ("api.rs", SOURCE),
        ("lib.rs", "mod api; mod caller; mod notes;"),
        ("notes.rs", "fn note() {}"),
        ("caller.rs", "use crate::api::Clock;\nfn run(_: Clock) {}"),
    ] {
        fs::write(root.join(file), body).unwrap();
    }
    support::git(&root, &["add", "."]);
    support::git(&root, &["commit", "-qm", "fixture"]);
    f.start_with(OPTIONS);
    assert!(matches!(
        f.call(
            "workspace",
            Command::WorkspaceRegister {
                workspace_id: "w".into(),
                root: root.to_string_lossy().into_owned(),
            }
        )
        .outcome,
        Outcome::Workspace { .. }
    ));
    for id in [HOLDER, CALLER] {
        assert!(matches!(
            f.call(
                &format!("new-{id}"),
                Command::SessionRegister {
                    session_id: id.into(),
                    workspace_id: "w".into(),
                    parent: None,
                    headless: false
                }
            )
            .outcome,
            Outcome::Session { .. }
        ));
    }
    warm(&f);
    let home = f.root.join("home");
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(
        home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    (f, root, home)
}

#[test]
fn the_status_line_counts_a_waiting_agent_as_not_working() {
    let (f, root, home) = occupied();
    let edit = |sid: &str| Command::Admit {
        session_id: sid.into(),
        paths: vec!["api.rs".into()],
        ttl_ms: 60_000,
    };
    assert!(matches!(
        f.call("held", edit(HOLDER)).outcome,
        Outcome::Admitted { .. }
    ));
    assert!(matches!(
        f.call("refused", edit(CALLER)).outcome,
        Outcome::Conflict { .. }
    ));
    let summary = f
        .call(
            "summary",
            Command::StateSummary {
                root: None,
                from_ms: 0,
            },
        )
        .outcome;
    let Outcome::StateSummary { summary, .. } = &summary else {
        panic!("{summary:?}")
    };
    assert_eq!((summary.active, summary.waiting), (1, 1), "{summary:?}");
    assert!(status_bar(&f, &root, &home).starts_with("◆ langspan  1 working"));
    release(&f, HOLDER, "held");
    assert!(status_bar(&f, &root, &home).starts_with("◆ langspan  2 working"));
}

fn status_bar(f: &Fixture, root: &Path, home: &Path) -> String {
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    let output = support::in_home(&mut command, home)
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(support::socket_fits(f.state_dir()))
        .args(["statusline", "--deadline-ms", "5000", "--root"])
        .arg(root)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_semantic_refusal_shows_as_waiting_and_clears_after_release() {
    let (f, root, home) = occupied();
    let mut grant = holder("Clock", ChangeKind::SignatureChange);
    if let Command::AdmitTool { session_id, .. } = &mut grant {
        *session_id = HOLDER.into();
    }
    assert!(matches!(
        f.call("grant", grant).outcome,
        Outcome::Admitted { .. }
    ));
    let refused = f
        .call(
            "refused",
            Command::Admit {
                session_id: CALLER.into(),
                paths: vec!["notes.rs".into(), "caller.rs".into()],
                ttl_ms: 60_000,
            },
        )
        .outcome;
    assert!(
        matches!(&refused, Outcome::SemanticConflict { requested_scope, .. } if requested_scope == "caller.rs"),
        "{refused:?}"
    );
    let summary = f
        .call(
            "summary",
            Command::StateSummary {
                root: None,
                from_ms: 0,
            },
        )
        .outcome;
    assert!(
        matches!(&summary, Outcome::StateSummary { summary, .. } if (summary.active, summary.waiting) == (1, 1)),
        "{summary:?}"
    );
    let bar = status_bar(&f, &root, &home);
    assert!(
        bar.starts_with("◆ langspan  1 working · all clear"),
        "{bar}"
    );
    let open = swarm_view(&f, &root, &home);
    for fact in [CALLER, HOLDER, "caller.rs", "Clock"] {
        assert!(open.contains(fact), "{fact}\n{open}");
    }
    release(&f, HOLDER, "grant");
    assert!(matches!(
        f.call(
            "unrelated",
            Command::Admit {
                session_id: HOLDER.into(),
                paths: vec!["api.rs".into()],
                ttl_ms: 60_000,
            }
        )
        .outcome,
        Outcome::Admitted { .. }
    ));
    let bar = status_bar(&f, &root, &home);
    assert!(
        bar.starts_with("◆ langspan  2 working · all clear"),
        "{bar}"
    );
}

fn swarm_view(f: &Fixture, root: &Path, home: &Path) -> String {
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    let output = support::in_home(&mut command, home)
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(support::socket_fits(f.state_dir()))
        .args(["swarm", "view"])
        .current_dir(root)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}
