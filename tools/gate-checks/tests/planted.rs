#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output};

const BINARY: &str = env!("CARGO_BIN_EXE_gate-checks");
const NAMESPACES: &str = "namespace text utility\nnamespace store infrastructure\nnamespace app application\nnamespace land application\nnamespace cli interface\nnamespace mcp interface\nonly mcp main\nallow land app\n";
const TRAPS: &str = r##"fn traps<'a>(x: &'a [u8]) -> Option<&'a u8> {
    let quoted = "x[0] println!() Command::new(\"git\") // no TcpStream";
    let raw = r#"thread::sleep(Duration::from_secs(9)); "x[0..1]" #[allow(dead_code)]"#;
    let mark = '"';
    let bracket = vec!['[', ']'];
    x.first()
}

#[cfg(test)]
mod tests {
    pub fn indexes(x: &[u8]) -> Result<u8, String> {
        println!("{:?}", SystemTime::now());
        Command::new("git");
        Ok(x[0] + x[0..1][0])
    }
}
"##;

struct Tree(PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Tree {
    fn clean(name: &str) -> Tree {
        let name = format!("gate-planted-{name}-{}", std::process::id());
        let tree = Tree(std::env::temp_dir().join(name));
        let _ = std::fs::remove_dir_all(&tree.0);
        for (path, text) in [
            ("Cargo.toml", "[package]\nname = \"langspan\"\n"),
            ("AGENTS.md", "Read the docs.\n"),
            (
                ".config/nextest.toml",
                "[profile.default]\nslow-timeout = { period = \"60s\", terminate-after = 3 }\n",
            ),
            ("scripts/ratchets/namespaces.tsv", NAMESPACES),
            ("scripts/ratchets/comments.tsv", "rs\t0\nsh\t0\n"),
            (
                "scripts/ratchets/file-ceilings.tsv",
                "python_files\t0\nAGENTS.md:bytes\t15\nAGENTS.md:lines\t1\n",
            ),
            (
                "src/lib.rs",
                "mod app;\nmod cli;\nmod land;\nmod mcp;\nmod store;\nmod text;\n",
            ),
            ("src/text.rs", TRAPS),
            ("src/store.rs", "use crate::text;\nfn open() {}\n"),
            ("src/app.rs", "use crate::{store, text};\n"),
            ("src/land.rs", "use crate::app;\n"),
            ("src/cli.rs", "use crate::land;\nmod say;\n"),
            ("src/cli/say.rs", "fn say() { println!(); }\n"),
            ("src/mcp.rs", "fn serve() {}\n"),
            (
                "tests/a.rs",
                "fn a() {\n    wait(Duration::from_secs(5));\n}\n",
            ),
        ] {
            tree.write(path, text);
        }
        tree.git(&["init", "-q"]);
        tree.commit();
        tree
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.0.join(path)).unwrap()
    }

    fn git(&self, args: &[&str]) {
        let identity = [
            "user.name=a",
            "user.email=a@example.invalid",
            "commit.gpgsign=false",
        ];
        let identity = identity.iter().flat_map(|setting| ["-c", setting]);
        let made = Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args(identity)
            .args(args)
            .status();
        assert!(made.unwrap().success(), "git {args:?}");
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "clean"]);
    }

    fn run(&self, args: &[&str], base: &str) -> Output {
        Command::new(BINARY)
            .args(args)
            .current_dir(&self.0)
            .env("LANGSPAN_GATE_BASE", base)
            .output()
            .unwrap()
    }

    fn check(&self) -> (Option<i32>, String) {
        let out = self.run(&["ratchets", "--check"], "HEAD");
        let text = [out.stdout, out.stderr].concat();
        (out.status.code(), String::from_utf8(text).unwrap())
    }
}

#[test]
fn a_clean_tree_passes_every_ratchet() {
    let (code, out) = Tree::clean("clean").check();
    assert_eq!(
        (code, out.as_str()),
        (Some(0), "ratchets: 0 failed, 0 can be tightened\n")
    );
}

#[test]
fn each_ratchet_names_the_place_of_its_planted_break_and_what_to_do() {
    let long_fn = format!("fn f() {{\n{}}}\n", "    g();\n".repeat(149));
    let long_file = "use a::b;\n".repeat(1501);
    let agents = "Read the docs. All of them.\n";
    for (name, path, text, wanted) in [
        (
            "lines",
            "src/text.rs",
            long_file.as_str(),
            &["src/text.rs: 1501 production lines", "split it"][..],
        ),
        (
            "fn",
            "src/text.rs",
            &long_fn,
            &["src/text.rs: fn f is 151 lines", "split it"],
        ),
        (
            "pub",
            "src/text.rs",
            "pub fn f() {}\n",
            &["src/text.rs", "1 pub items", "pub(crate) or private"],
        ),
        (
            "index",
            "src/text.rs",
            "fn f() { x[0]; }\n",
            &["src/text.rs", "1 index expressions", ".get(i)"],
        ),
        (
            "slice",
            "src/text.rs",
            "fn f() { x[0..1]; }\n",
            &["src/text.rs", "1 slice expressions", ".get(a..b)"],
        ),
        (
            "errors",
            "src/text.rs",
            "fn f() -> Result<(), String> {}\n",
            &["src/text.rs", "1 `Result<_, String>`", "typed error"],
        ),
        (
            "git",
            "src/app.rs",
            "\nfn f() { Command::new(\"git\"); }\n",
            &["src/app.rs:2: direct git outside its owner", "crate::git"],
        ),
        (
            "process",
            "src/app.rs",
            "\nfn f() { Command::new(\"ls\"); }\n",
            &["src/app.rs:2: process count 1", "process adapter"],
        ),
        (
            "sql",
            "src/app.rs",
            "\nuse rusqlite::Connection;\n",
            &["src/app.rs:2: direct sql outside its owner", "crate::store"],
        ),
        (
            "sleep",
            "src/app.rs",
            "\nfn f() { std::thread::sleep(D); }\n",
            &["src/app.rs:2: sleep count 1", "observed event"],
        ),
        (
            "clock",
            "src/app.rs",
            "\nfn f() { SystemTime::now(); }\n",
            &["src/app.rs:2: SystemTime::now count 1", "time::clock"],
        ),
        (
            "stdout",
            "src/app.rs",
            "\nfn f() { println!(); }\n",
            &["src/app.rs:2: stdout output count 1", "stderr"],
        ),
        (
            "network",
            "src/app.rs",
            "\nuse std::net::TcpStream;\n",
            &[
                "src/app.rs:2: forbidden network socket API",
                "opens no network socket",
            ],
        ),
        (
            "allow",
            "src/app.rs",
            "\n#[allow(dead_code)]\nfn f() {}\n",
            &[
                "src/app.rs:2",
                "1 lint suppressions, cap 0",
                "Fix the warning",
            ],
        ),
        (
            "test-allow",
            "tests/a.rs",
            "\n#[expect(dead_code)]\nfn f() {}\n",
            &[
                "tests/a.rs:2",
                "1 lint suppressions, cap 0",
                "Use the helper",
            ],
        ),
        (
            "comment",
            "src/app.rs",
            "\n// why\nfn f() {}\n",
            &["src/app.rs:2", "1 comment lines, cap 0", "ADR 0064"],
        ),
        (
            "shell",
            "a.sh",
            "#!/bin/sh\necho '# no' \"# no\"\n# why\n",
            &["a.sh:3", "1 comment lines, cap 0", "ADR 0064"],
        ),
        (
            "python",
            "a.py",
            "",
            &["1 Python files, ceiling 0", "a.py", "Rust"],
        ),
        (
            "prose",
            "AGENTS.md",
            agents,
            &["AGENTS.md has 28 bytes, ceiling 15", "link it"],
        ),
        (
            "fixed",
            "tests/a.rs",
            "\nfn a() { sleep(Duration::from_secs(1)); }\n",
            &["tests/a.rs:2: a fixed sleep", "waits.rs"],
        ),
        (
            "short",
            "tests/a.rs",
            "\nfn a() { wait_for(\"x\", Duration::from_secs(4), f); }\n",
            &[
                "tests/a.rs:2: 1 raw sleeps or waits shorter than 5 s",
                "wait_for",
            ],
        ),
        (
            "killed",
            "tests/a.rs",
            "\nfn a() { wait_for(\"x\", Duration::from_secs(180), f); }\n",
            &["tests/a.rs:2: a limit no shorter", "lower it"],
        ),
        (
            "program",
            "tests/a.rs",
            "\nfn a() { fs::write(dir.join(\"bin/git\"), x); }\n",
            &[
                "tests/a.rs:2: writes a fixture executable",
                "support::write_executable",
            ],
        ),
        (
            "cycle",
            "src/store.rs",
            "use crate::app;\n",
            &[
                "src/store.rs",
                "store now depends on app, a new cycle edge",
                "lower module",
            ],
        ),
        (
            "outward",
            "src/text.rs",
            "use crate::mcp;\n",
            &[
                "src/text.rs",
                "text now depends on mcp, a new",
                "lower module",
            ],
        ),
        (
            "same-layer",
            "src/cli.rs",
            "use crate::mcp;\n",
            &[
                "src/cli.rs",
                "cli now depends on mcp, a new only-list",
                "lower module",
            ],
        ),
        (
            "namespace",
            "src/extra.rs",
            "",
            &[
                "src/extra.rs: extra is not a namespace",
                "move it into a namespace",
            ],
        ),
        (
            "depth",
            "src/app/a/b/c.rs",
            "",
            &["src/app/a/b/c.rs: deeper than", "move it up"],
        ),
    ] {
        let tree = Tree::clean(name);
        tree.write(path, text);
        tree.git(&["add", "-A"]);
        let (code, out) = tree.check();
        assert_eq!(code, Some(1), "{name}: {out}");
        let failed: Vec<&str> = out
            .lines()
            .filter(|line| line.starts_with("FAILED: "))
            .collect();
        let edges = if name == "cycle" { 2 } else { 1 };
        assert_eq!(failed.len(), edges, "{name}: {out}");
        let named = |line: &&str| wanted.iter().all(|want| line.contains(want));
        assert!(failed.iter().any(named), "{name}: {wanted:?}: {out}");
    }
}

#[test]
fn a_limit_only_goes_down() {
    let table = "scripts/ratchets/file-ceilings.tsv";
    let tree = Tree::clean("raised");
    tree.write(
        table,
        "python_files\t1\nAGENTS.md:bytes\t20\nAGENTS.md:lines\t1\n",
    );
    let (code, out) = tree.check();
    assert_eq!(code, Some(1), "{out}");
    assert_eq!(out.matches("ceilings only go down").count(), 2, "{out}");
    std::fs::remove_file(tree.0.join(table)).unwrap();
    assert_eq!(tree.check().0, Some(1));
}

#[test]
fn tighten_lowers_a_limit_to_what_is_left_and_never_raises_one() {
    let tree = Tree::clean("tighten");
    let waits = "scripts/ratchets/test-deadlines.tsv";
    tree.write("tests/a.rs", "fn a() { wait(Duration::from_secs(1)); }\n");
    tree.write(
        "tests/b.rs",
        "fn b() { timeout(Duration::from_secs(1)); }\n",
    );
    tree.write(waits, "tests/a.rs\t4\ntests/b.rs\t0\ntests/gone.rs\t2\n");
    let out = tree.run(&["ratchets", "--tighten", "--all"], "HEAD");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(tree.read(waits), "");
    let (code, out) = tree.check();
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("tests/b.rs:1"), "{out}");
}

#[test]
fn a_row_that_cannot_be_read_stops_the_check_and_is_named() {
    let tree = Tree::clean("unreadable");
    tree.write("scripts/ratchets/stdout.tsv", "# note\nsrc/a.rs 2\n");
    let (code, out) = tree.check();
    assert_eq!(code, Some(2), "{out}");
    assert!(
        out.contains("scripts/ratchets/stdout.tsv:2: expected"),
        "{out}"
    );
}

#[test]
fn a_limit_nextest_cannot_state_stops_the_check() {
    let tree = Tree::clean("nextest");
    tree.write(
        ".config/nextest.toml",
        "[profile.default]\nslow-timeout = \"60s\"\n",
    );
    let (code, out) = tree.check();
    assert_eq!(code, Some(2), "{out}");
    assert!(out.contains("nextest.toml:2:"), "{out}");
}
