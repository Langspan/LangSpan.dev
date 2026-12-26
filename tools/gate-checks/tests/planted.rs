#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output};

const BINARY: &str = env!("CARGO_BIN_EXE_gate-checks");
const NAMESPACES: &str = "\
namespace text utility
namespace disk infrastructure
namespace store infrastructure
namespace app application
namespace land application
namespace cli interface
namespace hook interface
namespace mcp interface
role hook::codex adapter
only mcp main
allow land app
";
const PLANTED: &str = r##"
src/text.rs | pub fn f() {} | src/text.rs:2: langspan: 1 pub items, 0 allowed. Make the new items pub(crate) or private
src/text.rs | fn f() { x[0]; } | src/text.rs:2: langspan: 1 index expressions, 0 allowed. Use `.get(i)`
src/text.rs | fn f() { x[0..1]; } | src/text.rs:2: langspan: 1 slice expressions, 0 allowed. Use `.get(a..b)`
src/text.rs | fn f() -> Result<(), String> {} | src/text.rs:2: langspan: 1 `Result<_, String>` signatures, 0 allowed. Return a typed error
src/app.rs | fn f() { Command::new("ls"); } | src/app.rs:2: langspan: 1 direct process starts, 0 allowed. Use the process adapter
src/app.rs | use std::process::Command as C; fn f() { C::new("ls"); } | src/app.rs:2: langspan: 1 direct process starts
src/app.rs | fn f() { std::thread::sleep(D); } | src/app.rs:2: langspan: 1 sleeps, 0 allowed. Wait on an observed event
src/app.rs | use std::thread::sleep as nap; fn f() { nap(D); } | src/app.rs:2: langspan: 1 sleeps
src/app.rs | fn f() { SystemTime::now(); } | src/app.rs:2: langspan: 1 reads of SystemTime::now, 0 allowed. Use Instant
src/app.rs | #[allow(dead_code)] fn f() {} | src/app.rs:2: langspan: 1 lint suppressions, 0 allowed. Fix the warning
src/app.rs | #[cfg_attr(unix, expect(dead_code))] fn f() {} | src/app.rs:2: langspan: 1 lint suppressions
tests/a.rs | #[expect(dead_code)] fn f() {} | tests/a.rs:2: tests: 1 lint suppressions
src/app.rs | // why | src/app.rs:2: rs: 1 comment lines, 0 allowed. LangSpan blocks comments (ADR 0064)
src/app.rs | /// why | src/app.rs:2: rs-doc: 1 comment lines
a.sh | echo '# no' "# no"  # why | a.sh:2: sh: 1 comment lines
a.yaml | key: value # why | a.yaml:2: yaml: 1 comment lines
a.yml | # why | a.yml:2: yaml: 1 comment lines
a.toml | key = "# data" # why | a.toml:2: toml: 1 comment lines
tests/a.rs | fn a() { wait_for("x", Duration::from_secs(4), f); } | tests/a.rs:2: tests: 1 raw sleeps or waits shorter than 5 s, 0 allowed. Wait on the real signal
tests/a.rs | fn a() { sleep(Duration::from_secs(1)); } | tests/a.rs:2: a fixed sleep of 200 ms or more; wait on the condition
tests/a.rs | fn a() { wait_for("x", Duration::from_secs(180), f); } | tests/a.rs:2: a limit no shorter than the time after which nextest kills the test; lower it
tests/a.rs | fn a() { fs::write(dir.join("bin/git"), x); } | tests/a.rs:2: writes a fixture executable with fs::write
src/app.rs | fn f() { Command::new("git"); } | src/app.rs:2: direct git outside its owner: start git through crate::git
src/app.rs | fn f() { exchange(Path::new("git"), go); } | src/app.rs:2: direct git outside its owner: start git through crate::git
src/app.rs | fn f() { crate::process::git::command(); } | src/app.rs:2: direct git outside its owner
src/app.rs | fn f() { bounded::run_program("git", &args); } | src/app.rs:2: direct git outside its owner
src/app.rs | fn f() { crate::git::run_hook(root, "pre-commit"); } | src/app.rs:2: direct commit as the agent outside its owner
src/app.rs | fn f() { bounded::run_hook_executable(&hook); } | src/app.rs:2: direct commit as the agent outside its owner
src/app.rs | fn f() { git::run_as_the_agent(); } | src/app.rs:2: direct commit as the agent outside its owner
src/app.rs | fn f() { commit::commit_mine(&root); } | src/app.rs:2: direct commit as the agent outside its owner
src/app.rs | fn f() { db.execute(sql, params![x, y]); } | src/app.rs:2: direct sql outside its owner: use crate::store
src/app.rs | fn f() { db.prepare(sql); } | src/app.rs:2: direct sql outside its owner: use crate::store
src/app.rs | use rusqlite::Connection; | src/app.rs:2: direct sql outside its owner: use crate::store
src/app.rs | fn f() { println!(); } | src/app.rs:2: direct stdout outside its owner: write logs to stderr
src/app.rs | fn f() { eprintln!(); } | src/app.rs:2: direct stderr outside its owner: write logs with crate::text::log_line
src/app.rs | use std::net::TcpStream; | src/app.rs:2: direct network outside its owner: LangSpan opens no network socket
a.py | x = 1 | a.py: a Python file; write new tooling in Rust
src/store.rs | use crate::app; | src/store.rs:2: store app (cycle): 1 module edges, 0 allowed. Move the shared item to a lower module
src/text.rs | use crate::hook; | src/text.rs:2: text hook (outward (utility -> interface)): 1 module edges
src/cli.rs | use crate::mcp; | src/cli.rs:2: cli mcp (only-list (mcp is imported only from main)): 1 module edges
src/store.rs | use crate::disk; | src/store.rs:2: store disk (same-layer (infrastructure, no `allow store disk` row)): 1 module edges
src/hook/codex.rs | use crate::app; | src/hook/codex.rs:2: hook::codex app (hook adapter (use the hook port or the host catalog)): 1 module edges
src/hook.rs | fn f() { is("codex"); } | src/hook.rs:2: get host identity from the host catalog
src/extra.rs | use a; | src/extra.rs: extra is not a namespace in scripts/ratchets/namespaces.tsv; move it into a namespace
src/app/a/b/c.rs | use a; | src/app/a/b/c.rs: deeper than src/<namespace>/<sub>/<file>.rs; move it up
"##;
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
            ("fuzz/corpus/graph_python/sample.py", "x = 1  # kept\n"),
            (".gitignore", "cache/\n"),
            ("cache/made.py", ""),
            (
                ".config/nextest.toml",
                "[profile.default]\nslow-timeout = { period = \"60s\", terminate-after = 3 }\n",
            ),
            ("scripts/ratchets/namespaces.tsv", NAMESPACES),
            (
                "src/lib.rs",
                "mod app;\nmod cli;\nmod disk;\nmod hook;\nmod land;\nmod mcp;\nmod store;\nmod text;\n",
            ),
            ("src/text.rs", TRAPS),
            ("src/disk.rs", "fn read() {}\n"),
            ("src/hook.rs", "mod codex;\n"),
            ("src/hook/codex.rs", "fn is() { \"codex\"; }\n"),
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
    let long_file = format!("{}\n", "use a::b;\n".repeat(1498));
    let long_fn = format!("fn f() {{\n{}}}", "    g();\n".repeat(149));
    let agents = "a".repeat(1438);
    let mut planted: Vec<[&str; 3]> = vec![
        [
            "src/text.rs",
            &long_file,
            "src/text.rs:1: src/text.rs: 1501 production lines, 1500 allowed. Split the file",
        ],
        [
            "src/text.rs",
            &long_fn,
            "src/text.rs:2: src/text.rs f: 151 lines in one function, 150 allowed. Split the function",
        ],
        [
            "AGENTS.md",
            &agents,
            "AGENTS.md: 1440 bytes in 2 lines, at most 1438 in 19; it is loaded into every agent session",
        ],
        [
            "CLAUDE.md",
            "a\na\na\na",
            "CLAUDE.md: 9 bytes in 5 lines, at most 241 in 4",
        ],
    ];
    for line in PLANTED.lines().skip(1) {
        let fields: Vec<&str> = line.splitn(3, " | ").collect();
        planted.push(fields.try_into().unwrap());
    }
    for (number, [path, text, wanted]) in planted.into_iter().enumerate() {
        let tree = Tree::clean(&number.to_string());
        tree.write(path, &format!("\n{text}\n"));
        let (code, out) = tree.check();
        assert_eq!(code, Some(1), "{path} {text}: {out}");
        let failed = out.lines().filter(|line| line.starts_with("FAILED: "));
        let failed: Vec<&str> = failed.collect();
        let edges = if wanted.contains("(cycle)") { 2 } else { 1 };
        assert_eq!(failed.len(), edges, "{path} {text}: {out}");
        let named = |line: &&str| line[8..].starts_with(wanted);
        assert!(failed.iter().any(named), "{path} {text}: {out}");
    }
}

#[test]
fn a_test_file_that_no_program_includes_is_named() {
    let tree = Tree::clean("orphans");
    tree.write(
        "tests/a.rs",
        "#[path = \"shared/by_path.rs\"]\nmod other;\nmod folder;\n",
    );
    tree.write("tests/shared/by_path.rs", "mod beside;\n");
    tree.write("tests/folder/mod.rs", "mod near;\n");
    tree.write("tests/folder/near.rs", "mod below;\n");
    for path in ["other", "shared/beside", "folder/near/below"] {
        tree.write(&format!("tests/{path}.rs"), "fn a() {}\n");
    }
    assert_eq!(tree.check().0, Some(0), "{}", tree.check().1);
    tree.write("tests/gone/parent.rs", "mod written;\n");
    tree.write("tests/gone/parent/written.rs", "fn a() {}\n");
    tree.write("tests/folder/near/said.rs", "fn a() {}\n");
    tree.write(
        "tests/folder/near.rs",
        "mod below;\nconst A: &str = \"mod x;\"; // mod said;\n",
    );
    let (code, out) = tree.check();
    assert_eq!(code, Some(1), "{out}");
    let named = |line: &&str| line.contains("no test program includes it");
    let named: Vec<&str> = out.lines().filter(named).collect();
    assert_eq!(named.len(), 3, "{out}");
    for file in [
        "gone/parent.rs",
        "gone/parent/written.rs",
        "folder/near/said.rs",
    ] {
        let wanted = format!("FAILED: tests/{file}: ");
        assert!(named.iter().any(|line| line.starts_with(&wanted)), "{out}");
    }
}

const COUNTERS: &str = "scripts/ratchets/counters.tsv";

#[test]
fn of_many_places_only_the_new_ones_are_named() {
    let tree = Tree::clean("new");
    let landed = "refs/remotes/origin/main";
    tree.git(&["update-ref", landed, "HEAD"]);
    tree.write("src/app.rs", &"fn f() { x[0]; }\n".repeat(12));
    tree.write(COUNTERS, "index\tlangspan\t12\n");
    tree.commit();
    assert_eq!(tree.check().0, Some(0));
    tree.write("src/store.rs", "\nfn f() { x[0]; }\n");
    let (_, out) = tree.check();
    let row = "set the row `index\tlangspan\t13` in scripts/ratchets/counters.tsv";
    assert!(
        out.starts_with("FAILED: src/store.rs:2: langspan: 13 index expressions, 12 allowed."),
        "{out}"
    );
    assert!(out.contains(row), "{out}");
    tree.commit();
    let since = |base| {
        let out = tree.run(&["ratchets", "--check"], base);
        String::from_utf8(out.stdout).unwrap()
    };
    let out = since("HEAD~1");
    assert!(
        out.starts_with("FAILED: src/store.rs:2: langspan: 13 index expressions"),
        "{out}"
    );
    let hint = "no base to tell which are new";
    let out = since("");
    assert!(out.starts_with("FAILED: src/app.rs:1, "), "{out}");
    assert!(!out.contains(hint), "{out}");
    tree.git(&["update-ref", "-d", landed]);
    let out = since("");
    assert!(out.contains(hint), "{out}");
}

#[test]
fn tighten_lowers_a_limit_to_what_is_left_and_never_raises_one() {
    let tree = Tree::clean("tighten");
    tree.write("src/app.rs", "fn f() { x[0]; x[0]; x[0..1]; }\n");
    tree.write(
        COUNTERS,
        "# note\nindex\tlangspan\t4\npub\tlangspan\t3\nslice\tlangspan\t0\n",
    );
    let (_, out) = tree.check();
    assert!(
        out.contains("improved: index langspan: 2, 4 allowed"),
        "{out}"
    );
    let out = tree.run(&["ratchets", "--tighten"], "HEAD");
    assert!(out.status.success(), "{out:?}");
    let table = std::fs::read_to_string(tree.0.join(COUNTERS)).unwrap();
    assert_eq!(table, "# note\nindex\tlangspan\t2\n");
    let (code, out) = tree.check();
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.contains("src/app.rs:1: langspan: 1 slice expressions, 0 allowed"),
        "{out}"
    );
}

#[test]
fn a_row_that_cannot_be_read_stops_the_check_and_is_named() {
    let tree = Tree::clean("unreadable");
    for row in [
        "pub langspan 2",
        "pub\tlangspan\tx",
        "git\tlangspan\t1",
        "fn\ta f\t2\nfn\ta f\t3",
    ] {
        tree.write(COUNTERS, &format!("{row}\n"));
        let (code, out) = tree.check();
        assert_eq!(code, Some(2), "{row}: {out}");
        assert!(out.contains("scripts/ratchets/counters.tsv:"), "{out}");
        let out = tree.run(&["ratchets", "--tighten"], "HEAD");
        assert_eq!(out.status.code(), Some(2), "{row}: {out:?}");
        let said = String::from_utf8(out.stderr).unwrap();
        let place = format!("{COUNTERS}:{}: ", row.lines().count());
        assert!(
            said.contains(&place) && said.contains("tab-separated"),
            "{said}"
        );
        let kept = std::fs::read_to_string(tree.0.join(COUNTERS)).unwrap();
        assert_eq!(kept, format!("{row}\n"));
    }
}

#[test]
fn a_limit_nextest_cannot_state_stops_the_check() {
    let tree = Tree::clean("nextest");
    let config = "[profile.default]\nslow-timeout = \"60s\"\n";
    tree.write(".config/nextest.toml", config);
    let (code, out) = tree.check();
    assert_eq!(code, Some(2), "{out}");
    assert!(out.contains("nextest.toml:2:"), "{out}");
}
