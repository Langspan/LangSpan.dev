//! A refused session counts as waiting, on every screen, until the session
//! that holds the file lets go of it.

use super::*;
use std::path::Path;

const HOLDER: &str = "claude-code.aaaaaaaa";
const CALLER: &str = "codex.bbbbbbbb";

fn occupied() -> (Fixture, PathBuf, PathBuf) {
    let mut f = Fixture::new();
    let root = fs::canonicalize(f.root.join("workspace")).unwrap();
    support::git(&root, &["init", "-q"]);
    fs::write(root.join("api.rs"), "pub struct Clock;\n").unwrap();
    support::git(&root, &["add", "."]);
    support::git(&root, &["commit", "-qm", "fixture"]);
    f.start();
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
        register(&f, id);
    }
    let home = f.root.join("home");
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(
        home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    (f, root, home)
}

fn register(f: &Fixture, id: &str) {
    assert!(matches!(
        f.call(
            &format!("new-{id}"),
            Command::SessionRegister {
                session_id: id.into(),
                workspace_id: "w".into(),
                parent: None,
                headless: false,
            }
        )
        .outcome,
        Outcome::Session { .. }
    ));
}

fn edit(f: &Fixture, id: &str, session: &str) -> Outcome {
    f.call(
        id,
        Command::Admit {
            session_id: session.into(),
            paths: vec!["api.rs".into()],
            ttl_ms: 60_000,
        },
    )
    .outcome
}

fn release(f: &Fixture, lease: &str) {
    assert!(matches!(
        f.call(
            &format!("release-{lease}"),
            Command::Complete {
                session_id: HOLDER.into(),
                lease_id: lease.into(),
            }
        )
        .outcome,
        Outcome::Completed { .. }
    ));
}

fn summary(f: &Fixture) -> langspan_core::StateSummary {
    match f
        .call(
            "summary",
            Command::StateSummary {
                root: None,
                from_ms: 0,
            },
        )
        .outcome
    {
        Outcome::StateSummary { summary, .. } => summary,
        other => panic!("expected the summary, got {other:?}"),
    }
}

fn langspan(f: &Fixture, root: &Path, home: &Path, args: &[&str]) -> String {
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    let output = support::in_home(&mut command, home)
        .env("LANGSPAN_AUTOSTART", "off")
        .arg("--state-dir")
        .arg(support::socket_fits(f.state_dir()))
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn the_status_line_counts_a_waiting_agent_as_not_working() {
    let (f, root, home) = occupied();
    let bar = || {
        let root = root.to_str().unwrap();
        let args = ["statusline", "--deadline-ms", "5000", "--root", root];
        langspan(&f, Path::new(root), &home, &args)
    };
    assert!(matches!(edit(&f, "held", HOLDER), Outcome::Admitted { .. }));
    assert_eq!((summary(&f).active, summary(&f).waiting), (2, 0));
    assert!(matches!(
        edit(&f, "refused", CALLER),
        Outcome::Conflict { .. }
    ));
    let held = summary(&f);
    assert_eq!((held.active, held.waiting), (1, 1), "{held:?}");
    assert_eq!(held.active + held.waiting + held.needs_human, held.total);
    assert!(bar().starts_with("◆ langspan  1 working"));
    let view = langspan(&f, &root, &home, &["swarm", "view"]);
    for fact in [CALLER, HOLDER, "api.rs"] {
        assert!(view.contains(fact), "{fact}\n{view}");
    }
    release(&f, "held");
    let released = summary(&f);
    assert_eq!((released.active, released.waiting), (2, 0), "{released:?}");
    assert!(bar().starts_with("◆ langspan  2 working"));
}

#[test]
fn repeated_refusals_count_once_for_each_time_the_file_is_held() {
    let (f, ..) = occupied();
    for (lease, avoided) in [("first", 1), ("second", 2)] {
        assert!(matches!(edit(&f, lease, HOLDER), Outcome::Admitted { .. }));
        for attempt in 0..3 {
            assert!(matches!(
                edit(&f, &format!("{lease}-{attempt}"), CALLER),
                Outcome::Conflict { .. }
            ));
            assert_eq!(summary(&f).collisions_avoided_today, avoided);
        }
        release(&f, lease);
        assert_eq!(summary(&f).collisions_avoided_today, avoided);
    }
}

#[test]
fn every_waiting_session_counts_past_the_page_of_refusals() {
    let (f, ..) = occupied();
    let blocked = langspan_core::DASHBOARD_ITEMS / 2 + 1;
    assert!(matches!(edit(&f, "held", HOLDER), Outcome::Admitted { .. }));
    for n in 0..blocked {
        let id = format!("waiter-{n}");
        register(&f, &id);
        assert!(matches!(
            edit(&f, &format!("refused-{id}"), &id),
            Outcome::Conflict { .. }
        ));
    }
    assert_eq!(summary(&f).waiting, u32::try_from(blocked).unwrap());
}
