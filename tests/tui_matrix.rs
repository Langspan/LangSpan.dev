use std::fs;

#[path = "../src/tui/demo.rs"]
mod demo;
#[path = "support/scratch.rs"]
mod scratch;

use langspan::tui::{App, fixtures};
use ratatui::{Terminal, backend::TestBackend};

#[test]
fn fixture_headers_and_daily_totals_match_at_three_sizes() {
    let expected = [
        (
            "empty",
            "✓ All clear · 0 working · 0 waiting",
            "0 shipped · 0 conflicts prevented · 0 broken builds",
        ),
        (
            "single",
            "✓ All clear · 1 working · 0 waiting",
            "1 shipped · 0 conflicts prevented · 0 broken builds",
        ),
        (
            "steady-swarm",
            "✓ All clear · 5 working · 0 waiting",
            "14 shipped · 3 conflicts prevented · 0 broken builds",
        ),
        (
            "bad-day",
            "! 3 need you · 5 working · 4 waiting",
            "5 shipped · 4 conflicts prevented · 1 broken build",
        ),
        (
            "overflow-stress",
            "! 3 need you · 2 working · 1 waiting",
            "2 shipped · 1 conflict prevented · 1 broken build",
        ),
        (
            "first-run",
            "✓ All clear · 0 working · 0 waiting",
            "0 shipped · 0 conflicts prevented · 0 broken builds",
        ),
    ];
    let fixtures = fixtures::all();
    assert_eq!(fixtures.len(), expected.len());
    for (name, header, value) in expected {
        let fixture = fixtures.iter().position(|f| f.name == name).unwrap();
        for layout in 0..2 {
            let app = App {
                fixture,
                layout,
                ..App::default()
            };
            for (w, h) in [(80, 24), (120, 36), (160, 48)] {
                let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
                let text = demo::snapshot(&mut term, &app).unwrap();
                if w <= 120
                    && let Some(dir) = std::env::var_os("LANGSPAN_DEMO_DIR")
                {
                    let dir = std::path::PathBuf::from(dir).join("fixtures");
                    fs::create_dir_all(&dir).unwrap();
                    let tab = ["progress", "map"][layout];
                    fs::write(dir.join(format!("{name}-{tab}-{w}x{h}.txt")), &text).unwrap();
                }
                assert!(
                    text.lines().any(|l| l.trim_start().starts_with(header)),
                    "{name} {w}x{h}: {text}"
                );
                assert!(
                    text.lines().any(|l| l.trim() == format!("Today: {value}")),
                    "{name} {w}x{h}: {text}"
                );
            }
        }
    }
}

#[test]
fn record_demo() {
    let temp = scratch::scratch_dir("story");
    let dir = std::env::var_os("LANGSPAN_DEMO_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| temp.clone());
    let expected = [
        ("01-welcome", "Set up"),
        ("02-found-tools", "Found your AI tools"),
        ("03-connected", "Connected"),
        ("04-progress-swarm", "4 working · 0 waiting"),
        ("05-map-same-file", "3 working · 1 waiting"),
        ("06-map-breaking-change", "2 working · 2 waiting"),
        ("07-drawer", "UnixMs"),
        ("08-progress-resumed", "4 working · 0 waiting"),
        ("09-checks-green", "Checks passed"),
        ("10-shipped", "1 shipped · 2 conflicts prevented"),
    ];
    demo::dump(&dir).unwrap();
    let second = temp.join("second");
    demo::dump(&second).unwrap();
    for (name, marker) in expected {
        for (w, h) in [(80, 24), (120, 36)] {
            let path = dir.join(format!("{name}-{w}x{h}.txt"));
            let text = fs::read_to_string(&path).unwrap();
            assert_eq!(
                text,
                fs::read_to_string(second.join(path.file_name().unwrap())).unwrap()
            );
            assert!(text.contains(marker), "{path:?}: {text}");
            assert_eq!(text.lines().count(), h);
            assert!(text.lines().all(|line| line.chars().count() <= w));
        }
    }
    let replay = fs::read_to_string(dir.join("playback.sh")).unwrap();
    let millis: u64 = replay
        .lines()
        .filter_map(|l| l.strip_prefix("sleep "))
        .map(|s| s.parse::<f64>().unwrap())
        .map(|s| (s * 1000.0).round() as u64)
        .sum();
    assert_eq!(millis, 15_000);
    assert!(
        fs::read_to_string(dir.join("demo.tape"))
            .unwrap()
            .contains("exec bash playback.sh")
    );
    fs::remove_dir_all(temp).unwrap();
}
