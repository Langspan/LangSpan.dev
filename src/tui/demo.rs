use std::{fs, io, path::Path};

use ratatui::{Terminal, backend::TestBackend};

use super::{App, Proof, Relation, State, Wait, fixtures, render};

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
        "Conflict prevented: Grok Build waits for Claude Code to finish core/clock.rs",
    ),
    (
        "06-map-breaking-change",
        2000,
        "Breaking change prevented: Codex paused while Claude Code updates UnixMs",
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
    let mut workers = Vec::new();
    if beat >= 3 {
        for (id, name) in ["Claude Code", "Codex", "Grok Build", "Antigravity"]
            .into_iter()
            .enumerate()
        {
            let mut worker = fixtures::worker(id, id % 3, State::Moving, 0, 1200 + id * 250);
            worker.name = name;
            worker.proofs.clear();
            workers.push(worker);
        }
        if (4..=6).contains(&beat) {
            workers[2].file = workers[0].file;
            workers[2].wait = Some(Wait {
                owner: 0,
                relation: Relation::SameFile,
            });
            workers[2].state = State::Waiting;
            workers[2].tokens_per_min = 0;
        }
        if (5..=6).contains(&beat) {
            workers[1].wait = Some(Wait {
                owner: 0,
                relation: Relation::Uses("UnixMs"),
            });
            workers[1].state = State::Waiting;
            workers[1].tokens_per_min = 0;
        }
        if beat >= 7 {
            workers[0].stage = 2;
            workers[0].file = "core/review.rs";
            workers[0].symbol = None;
            workers[2].file = "core/clock.rs";
        }
        if beat >= 8 {
            workers[0].stage = 4;
            for command in ["cargo fmt --check", "cargo test --lib"] {
                workers[0].proofs.push(Proof {
                    command,
                    passed: true,
                });
            }
        }
        if beat == 9 {
            workers[0].state = State::Settled;
            workers[0].tokens_per_min = 0;
        }
    }
    let mut fixture = fixtures::fixture("swarm-start", 18, usize::from(beat == 9), 0, workers);
    if beat >= 7 {
        fixture.past_collisions = 2;
        fixture.summary.collisions_avoided_today = 2;
    }
    let mut app = App {
        fixtures: vec![fixture],
        fixture: 0,
        layout: usize::from((4..=6).contains(&beat)),
        expanded: beat == 6,
        ..App::default()
    };
    if app.expanded {
        app.selection = app
            .visible()
            .iter()
            .position(|&id| id == 1)
            .expect("Codex on Map");
    }
    app
}

pub fn snapshot(terminal: &mut Terminal<TestBackend>, app: &App) -> String {
    terminal.draw(|frame| render(frame, app)).unwrap();
    let buf = terminal.backend().buffer();
    let mut text = String::new();
    for y in 0..buf.area.height {
        let row: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
        text.push_str(row.trim_end());
        text.push('\n');
    }
    text
}

pub fn dump(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut playback =
        String::from("set -eu\nprintf '\\033[?25l'\ntrap \"printf '\\033[?25h'\" EXIT\n");
    for (beat, (name, millis, caption)) in STORY.iter().enumerate() {
        let app = scene(beat);
        for (w, h) in [(80, 24), (120, 36)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            let screen = snapshot(&mut terminal, &app);
            let mut lines: Vec<_> = screen.lines().collect();
            lines[h as usize - 1] = caption;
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
