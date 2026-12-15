use std::{fs, io, path::Path};

use ratatui::{Terminal, backend::TestBackend};

use langspan::tui::{App, Proof, Relation, State, Wait, fixtures, shell::render};

const STORY: [(&str, u16, &str); 10] = [
    ("01-welcome", 1400, "Set up your workspace"),
    (
        "02-found-tools",
        1400,
        "Found your AI tools · Claude Code, Codex, Grok Build, Antigravity, Cursor",
    ),
    ("03-connected", 1000, "✓ Connected  ✓ Ready"),
    (
        "04-progress-swarm",
        1600,
        "Four tools are working on faster build checks",
    ),
    (
        "05-map-same-file",
        1700,
        "Two tools reached core/clock.rs · Grok Build waits its turn",
    ),
    (
        "06-map-breaking-change",
        2000,
        "Claude Code is changing UnixMs · Codex uses it, so Codex pauses",
    ),
    (
        "07-drawer",
        1700,
        "Codex uses UnixMs in cli/status.rs. It will resume when the edit is ready.",
    ),
    (
        "08-progress-resumed",
        1300,
        "Claude Code finished the edit. Both waiting tools resumed.",
    ),
    (
        "09-checks-green",
        1400,
        "✓ Checks passed · formatting and tests",
    ),
    ("10-shipped", 1500, "✓ Shipped · Faster build checks"),
];

fn scene(beat: usize) -> App {
    let workers = if beat < 3 {
        Vec::new()
    } else {
        let [mut claude, mut codex, mut grok, antigravity] = [
            (0, "Claude Code"),
            (1, "Codex"),
            (2, "Grok Build"),
            (3, "Antigravity"),
        ]
        .map(|(id, name)| {
            let mut worker = fixtures::worker(id, id % 3, State::Moving, 0, 1200 + id * 250);
            worker.name = name;
            worker.proofs.clear();
            worker
        });
        if (4..=6).contains(&beat) {
            grok.file = claude.file;
            grok.wait = Some(Wait {
                owner: 0,
                relation: Relation::SameFile,
            });
            grok.state = State::Waiting;
            grok.tokens_per_min = 0;
        }
        if (5..=6).contains(&beat) {
            codex.wait = Some(Wait {
                owner: 0,
                relation: Relation::Uses("UnixMs"),
            });
            codex.state = State::Waiting;
            codex.tokens_per_min = 0;
        }
        if beat >= 7 {
            claude.stage = 2;
            claude.file = "core/review.rs";
            claude.symbol = None;
            grok.file = "core/clock.rs";
        }
        if beat >= 8 {
            claude.stage = 4;
            for command in ["cargo fmt --check", "cargo test --lib"] {
                claude.proofs.push(Proof {
                    command,
                    passed: true,
                });
            }
        }
        if beat == 9 {
            claude.state = State::Settled;
            claude.tokens_per_min = 0;
        }
        vec![claude, codex, grok, antigravity]
    };
    let usage = if workers.is_empty() { 0 } else { 18 };
    let mut fixture = fixtures::fixture("swarm-start", usage, usize::from(beat == 9), 0, workers);
    if beat >= 7 {
        fixture.past_collisions = 2;
        fixture.summary.collisions_avoided_today = 2;
    }
    fixture.notice = match beat {
        4 => Some("Conflict prevented: Grok Build waited for Claude Code to finish editing core/clock.rs".into()),
        5 => Some("Breaking change prevented: Codex paused on cli/status.rs while Claude Code updates UnixMs in core".into()),
        _ => None,
    };
    let mut app = App {
        fixtures: vec![fixture],
        fixture: 0,
        layout: usize::from((4..=6).contains(&beat)),
        expanded: beat == 6,
        ..App::default()
    };
    if app.expanded {
        app.selection = app.visible().iter().position(|&id| id == 1).unwrap_or(0);
    }
    app
}

pub(super) fn snapshot(terminal: &mut Terminal<TestBackend>, app: &App) -> io::Result<String> {
    terminal
        .draw(|frame| render(frame, app))
        .map_err(io::Error::other)?;
    let buf = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..buf.area.height {
        let row: String = (0..buf.area.width)
            .filter_map(|x| buf.cell((x, y)))
            .map(|cell| cell.symbol())
            .collect();
        text.push_str(row.trim_end());
        text.push('\n');
    }
    Ok(text)
}

pub(super) fn dump(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut playback =
        String::from("set -eu\nprintf '\\033[?25l'\ntrap \"printf '\\033[?25h'\" EXIT\n");
    for (beat, (name, millis, caption)) in STORY.iter().enumerate() {
        let app = scene(beat);
        for (w, h) in [(80, 24), (120, 36)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).map_err(io::Error::other)?;
            let screen = snapshot(&mut terminal, &app)?;
            let mut lines: Vec<_> = screen.lines().collect();
            if let Some(last) = lines.last_mut() {
                *last = caption;
            }
            fs::write(dir.join(format!("{name}-{w}x{h}.txt")), lines.join("\n"))?;
        }
        playback.push_str(&format!(
            "printf '\\033[H\\033[2J'\ncat {name}-80x24.txt\nsleep {}.{:03}\n",
            millis / 1000,
            millis % 1000
        ));
    }
    fs::write(dir.join("playback.sh"), playback)?;
    fs::write(
        dir.join("demo.tape"),
        "Output demo.gif\nSet Shell bash\nSet Columns 80\nSet Rows 24\nSet FontSize 17\nHide\nType \"exec bash playback.sh\"\nEnter\nShow\nSleep 15s\n",
    )
}
