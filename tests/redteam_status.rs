#![cfg(unix)]

mod support;

#[allow(dead_code)]
#[path = "support/tui_grid.rs"]
mod tui_grid;

use std::{fs, process::Command, time::Duration};

#[test]
#[ignore]
fn stand_in() {
    support::stand_in::serve(|role, _| panic!("unexpected stand-in {role}"));
}

#[test]
fn status_tracks_the_scratch_coordinator_across_a_restart() {
    let root = support::scratch_dir("rts");
    let home = root.join("home");
    let repo = home.join("shop");
    let state = root.join("st");
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(
        home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"langspan@langspan":true}}"#,
    )
    .unwrap();
    fs::create_dir(&repo).unwrap();
    support::git(&repo, &["init", "--quiet", "-b", "main"]);
    support::private_dir(&state);
    let mut daemon = support::coordinator(&state);
    let mut command = Command::new(support::langspan_executable());
    let bin = home.join("bin");
    support::fake_services(&bin);
    support::in_home(&mut command, &home)
        .current_dir(&repo)
        .env("PATH", support::launch_path(&bin))
        .env("GROK_HOME", home.join(".grok"))
        .env("LANGSPAN_STATE_DIR", &state)
        .env("LANGSPAN_AUTOSTART", "off")
        .env("TERM", "xterm-256color");
    let mut grid = tui_grid::Grid::open(&command, 24, 80);
    grid.until("healthy status before killing the coordinator", |s| {
        s.lines().any(|row| {
            row.contains("? for shortcuts")
                && (row.contains("all clear") || row.contains("no agents yet"))
        })
    });
    daemon.stop();
    let killed = std::time::Instant::now();
    let stopped = "~/shop (main) · background service stopped · /doctor";
    grid.until("stopped service in status bar", |s| {
        s.lines()
            .any(|row| row.contains(stopped) && row.contains("? for shortcuts"))
    });
    assert!(killed.elapsed() < Duration::from_millis(800));
    let footer = grid.parser.screen().rows(0, 80).last().unwrap();
    assert!(footer.contains(stopped), "{footer}");
    for stale in ["agent", "all clear", "conflict"] {
        assert!(!footer.contains(stale), "{footer}");
    }
    let mut restarted = support::coordinator(&state);
    grid.until("healthy status after restart", |s| {
        s.lines().last().is_some_and(|row| {
            row.contains("~/shop (main) · no agents yet") && row.contains("? for shortcuts")
        })
    });
    grid.session.send(b"\x04");
    assert!(!grid.session.pump(Duration::from_secs(5)));
    assert!(grid.session.child.child().wait().unwrap().success());
    restarted.stop();
    fs::remove_dir_all(root).unwrap();
}
