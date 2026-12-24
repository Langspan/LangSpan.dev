#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output};

const BINARY: &str = env!("CARGO_BIN_EXE_gate-checks");
const ZERO: &str = "0000000000000000000000000000000000000000";

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn new(name: &str) -> Repo {
        let root = std::env::temp_dir().join(format!("gate-checks-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tree")).expect("make the repo");
        std::fs::write(root.join("blocklist.txt"), "1 5 000000000000000000000000\n")
            .expect("write a blocklist");
        let repo = Repo(root);
        repo.git(&["init", "-q"]);
        repo
    }

    fn tree(&self) -> PathBuf {
        self.0.join("tree")
    }

    fn git_output(&self, args: &[&str]) -> Output {
        Command::new("git")
            .arg("-C")
            .arg(self.tree())
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("run git")
    }

    fn git(&self, args: &[&str]) {
        let output = self.git_output(args);
        assert!(output.status.success(), "git {args:?}: {output:?}");
    }

    fn commit(&self, file: &str, message: &str) -> String {
        std::fs::write(self.tree().join(file), "plain words\n").expect("write a file");
        self.git(&["add", "-A"]);
        self.git(&[
            "-c",
            "user.name=Planted",
            "-c",
            "user.email=planted@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            message,
        ]);
        let head = self.git_output(&["rev-parse", "HEAD"]);
        String::from_utf8_lossy(&head.stdout).trim()[..12].to_string()
    }

    fn content(&self, base: &str) -> Output {
        Command::new(BINARY)
            .arg("content")
            .arg("--committed")
            .arg("--blocklist")
            .arg(self.0.join("blocklist.txt"))
            .arg(self.tree())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("LANGSPAN_GATE_BASE", base)
            .env_remove("LANGSPAN_GATE_TIP")
            .output()
            .expect("run gate-checks content")
    }
}

#[test]
fn a_zero_push_base_checks_the_commits_after_origin_trunk() {
    let repo = Repo::new("content-zero-base");
    let on_trunk = repo.commit("trunk.txt", "planted trunk subject");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    repo.commit("good.txt", "fix(planted): keep a good subject");
    let bad = repo.commit("bad.txt", "planted branch subject");
    repo.commit("tip.txt", "fix(planted): add a valid tip");

    let output = repo.content(ZERO);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(!stderr.contains("git log"), "{stderr}");
    let flagged: Vec<&str> = stdout
        .lines()
        .filter(|line| line.starts_with("commit "))
        .collect();
    assert_eq!(flagged.len(), 1, "{stdout}");
    assert!(
        flagged[0].starts_with(&format!(
            "commit {bad}:1: subject not in Conventional Commits form"
        )),
        "{stdout}"
    );
    assert!(!stdout.contains(&on_trunk), "{stdout}");
}

fn entry(phrase: &str) -> String {
    let args = ["content", "--entry", phrase];
    let made = Command::new(BINARY)
        .args(args)
        .output()
        .expect("make an entry");
    String::from_utf8(made.stdout).expect("an entry is text")
}

impl Repo {
    fn clean(name: &str) -> Repo {
        let repo = Repo::new(name);
        let list = ["zorblax", "quux frob"].map(entry).concat();
        std::fs::write(repo.0.join("blocklist.txt"), list).expect("write a blocklist");
        let docs = "[ok](home.txt#top) [web](https://x.test)\n```\n[code](gone.md)\n```\n";
        for (file, text) in [
            ("LICENSE", "Apache License\nVersion 2.0\n"),
            ("home.txt", "/Users/owner/x, /home/user/y and sk-short\n"),
            ("docs.md", docs),
            ("data.bin", "\0zorblax\n"),
        ] {
            std::fs::write(repo.tree().join(file), text).expect("write a file");
        }
        repo
    }

    fn scan(&self, args: &[&str]) -> (Option<i32>, String, String) {
        let out = Command::new(BINARY)
            .args(["content", "--blocklist"])
            .arg(self.0.join("blocklist.txt"))
            .args(args)
            .arg(self.tree())
            .env("PLANTED_TITLE", "fix: call zorblax")
            .output()
            .expect("run gate-checks content");
        let text = |bytes| String::from_utf8(bytes).expect("the report is text");
        (out.status.code(), text(out.stdout), text(out.stderr))
    }
}

#[test]
fn a_tree_without_private_text_is_clean() {
    let repo = Repo::clean("content-clean");
    let clean = (Some(0), "content-check: clean\n".into(), String::new());
    assert_eq!(repo.scan(&[]), clean);
}

#[test]
fn each_kind_of_private_text_is_refused_with_its_file_and_line() {
    let session = ["claude.ai/code/", "session_01"].concat();
    let folded = ["CLAUDE.A\u{130}/code/", "SESS\u{130}ON_01"].concat();
    let sandbox = ["cursor.com/", "agents/1"].concat();
    let earlier = ["langspan/", "langspan.git here"].concat();
    let report = ["grok", ".bot/r"].concat();
    let access = ["private ", "repository"].concat();
    let home = ["/Users/", "zeddy/x"].concat();
    let sk = ["(sk", "-abcdefgh1)"].concat();
    let marked = ["e\u{301}sk", "-abcdefgh1"].concat();
    let live = ["sk", "_live_abcdefgh12"].concat();
    let ghp = ["ghp", "_a1b2c3d4e5f6"].concat();
    let npm = ["npm", "_abcdefghijklmnop"].concat();
    let key = "literal live-key-shaped string; keep secrets";
    for (name, file, text, wanted) in [
        (
            "home",
            "a.txt",
            home.as_str(),
            "home directory; keep personal",
        ),
        ("session", "a.txt", &session, "agent session link; public"),
        ("folded", "a.txt", &folded, "agent session link; public"),
        ("sandbox", "a.txt", &sandbox, "agent sandbox link"),
        ("earlier", "a.txt", &earlier, "earlier repository name"),
        ("report", "a.txt", &report, "externally hosted report link"),
        ("access", "a.txt", &access, "restricted-access wording"),
        ("sk", "a.txt", &sk, key),
        ("marked", "a.txt", &marked, key),
        ("live", "a.txt", &live, key),
        ("ghp", "a.txt", &ghp, key),
        ("npm", "a.txt", &npm, key),
        ("word", "a.txt", "the xZorblaxy one", "blocked term"),
        ("phrase", "a.txt", "say QUUX, frob", "blocked term"),
        ("wrapped", "a.txt", "quux\nfrob", "blocked term"),
        (
            "link",
            "a.md",
            "[x](gone.md)",
            "broken relative link gone.md",
        ),
        (
            "include",
            "CLAUDE.md",
            "@gone.md",
            "broken relative link gone.md",
        ),
    ] {
        let repo = Repo::clean(&format!("content-{name}"));
        std::fs::write(repo.tree().join(file), format!("plain\n{text}\n")).expect("plant");
        let (code, out, err) = repo.scan(&[]);
        assert_eq!(
            (code, err.as_str()),
            (Some(1), "content-check: 1 hit(s)\n"),
            "{name}: {out}"
        );
        assert!(
            out.starts_with(&format!("{file}:2: {wanted}")),
            "{name}: {out}"
        );
    }
}

#[test]
fn a_link_out_a_large_file_and_a_wrong_licence_are_refused() {
    let repo = Repo::clean("content-files");
    std::os::unix::fs::symlink("/etc/hosts", repo.tree().join("abs")).expect("link");
    std::fs::write(repo.tree().join("big"), "a".repeat(1024 * 1024 + 1)).expect("write");
    std::fs::write(repo.tree().join("LICENSE"), "MIT\n").expect("write");
    let wanted = "abs: symbolic link to an absolute path\nbig: file over 1 MiB\nLICENSE: not the Apache-2.0 text\n";
    assert_eq!(repo.scan(&[]).1, wanted);
    std::fs::remove_file(repo.tree().join("LICENSE")).expect("remove");
    assert!(repo.scan(&[]).1.ends_with("LICENSE: missing\n"));
}

#[test]
fn a_title_and_a_commit_message_are_read_as_public_text() {
    let repo = Repo::clean("content-title");
    let (code, out, _) = repo.scan(&["--text-env", "PLANTED_TITLE"]);
    assert_eq!(
        (code, out.as_str()),
        (Some(1), "PLANTED_TITLE:1: blocked term\n")
    );
    assert_eq!(repo.scan(&["--text-env", "PLANTED_UNSET"]).0, Some(2));

    repo.commit("trunk.txt", "fix: a base");
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let trailer = ["Claude-", "Session: https://claude.ai/code/", "session_01"].concat();
    let sha = repo.commit("a.txt", &format!("fix: a change\n\n{trailer}"));
    let out = String::from_utf8(repo.content("").stdout).expect("text");
    let hits: Vec<&str> = out
        .lines()
        .map(|line| line.split(';').next().unwrap_or(""))
        .collect();
    let at = format!("commit {sha}:3: agent session");
    assert_eq!(hits, [format!("{at} link"), format!("{at} trailer")]);
}

#[test]
fn without_a_list_or_a_base_nothing_is_called_clean() {
    let repo = Repo::clean("content-missing");
    let tree = repo.tree();
    let bare = Command::new(BINARY)
        .arg("content")
        .arg(&tree)
        .output()
        .expect("run");
    assert_eq!(bare.status.code(), Some(2), "{bare:?}");
    assert!(String::from_utf8_lossy(&bare.stderr).contains("--blocklist FILE is required"));
    repo.commit("a.txt", "fix: a change");
    let out = repo.content("");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("found no base to compare against"));
    std::fs::write(repo.0.join("blocklist.txt"), "# none\n").expect("empty the list");
    assert_eq!(repo.scan(&[]).0, Some(2));
}
