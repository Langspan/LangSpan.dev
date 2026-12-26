#![cfg(unix)]

#[path = "../support/golden.rs"]
mod golden;
use crate::support;
use support::git;

use langspan::graph::Index;

use serde_json::Value;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(60);

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let path = support::scratch_dir("ls-graph-golden");
        Self(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn schema_of(path: &Path) -> String {
    let connection =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let version: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    let mut out = format!("user_version = {version}\n");
    let mut rows = connection
        .prepare(
            "SELECT type, name, tbl_name, sql FROM sqlite_master
             WHERE name NOT LIKE 'sqlite_%' ORDER BY type, name",
        )
        .unwrap();
    let rows = rows
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .unwrap();
    for row in rows {
        let (kind, name, table, sql) = row.unwrap();
        out.push_str(&format!(
            "\n-- {kind} {name} on {table}\n{};\n",
            sql.unwrap_or_default()
        ));
    }
    out
}

#[test]
fn a_new_index_file_has_the_golden_schema_and_opening_it_again_keeps_it() {
    let dir = Dir::new();
    let path = dir.0.join("graph.sqlite3");
    drop(Index::open(&path).unwrap());
    let schema = schema_of(&path);
    golden::check("graph/schema.sql", &schema);
    drop(Index::open(&path).unwrap());
    drop(Index::open_reader(&path).unwrap());
    assert_eq!(schema_of(&path), schema);
}

const FILES: &[(&str, &str)] = &[
    (
        "src/upload.rs",
        "pub fn upload(path: &str) -> bool {\n    !path.is_empty()\n}\n\npub fn gate(user: &str) -> bool {\n    user == \"admin\"\n}\n",
    ),
    (
        "src/main.rs",
        "mod upload;\nuse upload::gate;\n\nfn main() {\n    if gate(\"admin\") {\n        upload::upload(\"a.txt\");\n    }\n}\n",
    ),
    ("src/broken.rs", "pub fn half( {{{\n"),
    (
        "tools/report.py",
        "import os\n\ndef report(path):\n    return os.path.exists(path)\n",
    ),
    (
        "web/api.ts",
        "import { report } from './report';\n\nexport function send(body: string): number {\n  return report(body);\n}\n",
    ),
    ("README.md", "upload gate\n"),
];

struct Daemon {
    state: PathBuf,
    child: Child,
}

impl Daemon {
    fn start(state: PathBuf, root: &Path) -> Self {
        fs::create_dir(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        support::owner_grants(&state, true);
        let mut command = Command::new(env!("CARGO_BIN_EXE_langspan"));
        command
            .env("LANGSPAN_AUTOSTART", "off")
            .args(["daemon", "--state-dir"])
            .arg(support::socket_fits(&state))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let daemon = Self {
            state,
            child: command.spawn().unwrap(),
        };
        let deadline = Instant::now() + support::DAEMON_START_HANG;
        while daemon.cli(&["status"]).0 != 0 {
            assert!(Instant::now() < deadline, "daemon did not become ready");
            std::thread::sleep(Duration::from_millis(10));
        }
        let root = root.to_str().unwrap();
        let (code, text) = daemon.cli(&["workspace", "add", "app", root, "--request-id", "ws"]);
        assert_eq!(code, 0, "{text}");
        daemon
    }

    fn cli(&self, args: &[&str]) -> (i32, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(&self.state)
            .args(args)
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap() + &String::from_utf8_lossy(&output.stderr),
        )
    }

    fn outcome(&self, args: &[&str]) -> Value {
        let mut args = args.to_vec();
        args.push("--json");
        let (_, text) = self.cli(&args);
        let json = text.lines().next().unwrap_or_default();
        serde_json::from_str::<Value>(json).unwrap_or_else(|_| panic!("{text}"))["outcome"].clone()
    }

    fn answers(&self) -> Vec<Value> {
        ["upload", "gate", "main", "half", "report", "send"]
            .iter()
            .map(|name| self.outcome(&["graph", "references", "app", name]))
            .collect()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_fixed_repository_gives_the_golden_answers() {
    let base = Dir::new();
    let work = base.0.join("work");
    for (path, content) in FILES {
        let path = work.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    git(&work, &["init", "--quiet", "--initial-branch=main"]);
    git(&work, &["add", "."]);
    git(&work, &["commit", "--quiet", "-m", "init"]);

    let first = Daemon::start(base.0.join("state"), &work);
    let deadline = Instant::now() + WAIT;
    loop {
        let coverage = first.outcome(&["graph", "references", "app", "upload"])["coverage"].clone();
        if coverage["current_files"] == coverage["indexable_files"]
            && coverage["indexable_files"] == 5
        {
            break;
        }
        assert!(Instant::now() < deadline, "never indexed: {coverage:#}");
        std::thread::sleep(Duration::from_millis(100));
    }
    let answers: String = first
        .answers()
        .iter()
        .map(|answer| format!("{answer}\n"))
        .collect();
    golden::check("graph/answers.jsonl", &answers);
}
