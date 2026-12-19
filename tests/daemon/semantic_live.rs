use super::*;
use std::path::Path;

const HOLDER: &str = "claude-code.aaaaaaaa";
const CALLER: &str = "codex.bbbbbbbb";
const QUIT: &str = "\x03\x03";
const SIZES: [(u16, u16); 4] = [(24, 60), (24, 80), (36, 120), (48, 160)];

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

fn workspace(
    f: &Fixture,
    root: &Path,
    home: &Path,
    size: (u16, u16),
    steps: &[(&str, &str)],
) -> String {
    let mut command = Process::new(env!("CARGO_BIN_EXE_langspan"));
    support::in_home(&mut command, home)
        .current_dir(root)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("LANGSPAN_NO_ANIMATION", "1")
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .arg("live")
        .arg("--state-dir")
        .arg(support::socket_fits(f.state_dir()));
    let (mut master, slave) = support::terminal::pair(size.0, size.1);
    let mut child = command
        .stdin(Stdio::from(slave.try_clone().unwrap()))
        .stdout(Stdio::from(slave.try_clone().unwrap()))
        .stderr(Stdio::from(slave.try_clone().unwrap()))
        .spawn()
        .unwrap();
    drop(slave);
    let mut raw = Vec::new();
    let mut shown = String::new();
    let mut answered = 0;
    for (needle, keys) in steps {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !squeezed(&shown).contains(&squeezed(needle)) {
            while let Some(at) = raw[answered..].windows(4).position(|w| w == b"\x1b[6n") {
                answered += at + 4;
                support::terminal::send(&mut master, b"\x1b[1;1R");
            }
            if Instant::now() > deadline || child.try_wait().unwrap().is_some() {
                let _ = child.kill();
                panic!("{size:?} did not see {needle:?}\n{shown}");
            }
            if support::terminal::readable(&master, Duration::from_millis(200))
                && let Some(chunk) = support::terminal::read_chunk(&mut master)
            {
                raw.extend_from_slice(&chunk);
                shown = support::terminal::plain(&raw);
            }
        }
        support::terminal::send(&mut master, keys.as_bytes());
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("{size:?} did not quit\n{shown}");
        }
        if support::terminal::readable(&master, Duration::from_millis(100)) {
            let _ = support::terminal::read_chunk(&mut master);
        }
    }
    squeezed(&shown)
}

#[test]
fn waiting_count_matches_live_map_rows_at_three_sizes() {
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
    for size in SIZES {
        let shown = workspace(
            &f,
            &root,
            &home,
            size,
            &[("◐ Codex waiting", ""), ("· 2 agents ·", QUIT)],
        );
        let rows = waiters_per_agents_row(&shown);
        assert!(!rows.is_empty(), "{size:?} no agents row\n{shown}");
        assert!(
            rows.iter().all(|n| *n == summary.waiting as usize),
            "{size:?} {rows:?} != {}\n{shown}",
            summary.waiting
        );
        for (text, seen) in [
            ("· 2 agents ·", true),
            ("● Claude Code api.rs", true),
            ("◐ Claude Code", false),
            ("● Codex", false),
        ] {
            assert_eq!(
                shown.contains(&squeezed(text)),
                seen,
                "{size:?} {text}\n{shown}"
            );
        }
    }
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

fn squeezed(text: &str) -> String {
    text.split_whitespace().collect()
}

fn waiters_per_agents_row(shown: &str) -> Vec<usize> {
    shown
        .split(&squeezed("● Claude Code api.rs"))
        .skip(1)
        .map(|row| {
            let end = row.find(['╭', '◆', '⏺', '│']).unwrap_or(row.len());
            row[..end].matches('◐').count()
        })
        .collect()
}

/// Each drawn agents row, from the Claude Code entry to the prompt box.
fn agents_rows(shown: &str) -> Vec<&str> {
    let start = squeezed("● Claude Code");
    shown
        .match_indices(&start)
        .map(|(at, _)| {
            let row = &shown[at..];
            &row[..row.find(['╭', '│']).unwrap_or(row.len())]
        })
        .collect()
}

#[test]
fn a_duplicated_waiter_in_one_agents_row_is_counted_twice() {
    let row = |text: &str| squeezed(&format!("{text}\n╭──╮\n◆ langspan 1 working"));
    assert_eq!(
        waiters_per_agents_row(&row("● Claude Code api.rs  ◐ Codex waiting")),
        [1]
    );
    assert_eq!(
        waiters_per_agents_row(&row(
            "● Claude Code api.rs  ◐ Codex waiting  ◐ Codex waiting"
        )),
        [2]
    );
}

#[test]
fn live_binary_maps_a_daemon_semantic_refusal_and_clears_it_after_release() {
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
    for size in SIZES {
        let shown = workspace(
            &f,
            &root,
            &home,
            size,
            &[("◆ Breaking change prevented", ""), ("· 2 agents ·", QUIT)],
        );
        for text in [
            "· 2 agents ·",
            "● Claude Code api.rs",
            "◐ Codex waiting",
            "Codex paused on caller.rs while Claude Code updates Clock in api.rs",
        ] {
            assert!(shown.contains(&squeezed(text)), "{size:?} {text}\n{shown}");
        }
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
    for size in SIZES {
        let shown = workspace(&f, &root, &home, size, &[("· 2 agents ·", QUIT)]);
        let rows = agents_rows(&shown);
        assert!(
            !rows.is_empty()
                && rows.iter().all(|row| {
                    row.starts_with(&squeezed("● Claude Code api.rs"))
                        && row.contains(&squeezed("● Codex"))
                        && !row.contains('◐')
                }),
            "{size:?} both agents must be working after release: {rows:?}\n{shown}"
        );
        for gone in [
            "waiting",
            "Breaking change prevented",
            "paused on",
            "updates Clock",
        ] {
            assert!(!shown.contains(&squeezed(gone)), "{size:?} {gone}\n{shown}");
        }
    }
}
