use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
};

/// A loopback HTTP server that asks for Basic authentication on every
/// request, so Git consults its credential helpers. It records whether a
/// request carried credentials, never their value.
pub fn asks_for_credentials() -> (String, std::sync::mpsc::Receiver<bool>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (sent, seen) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut authorised = false;
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 0) && line != "\r\n" {
                authorised |= line.to_ascii_lowercase().starts_with("authorization:");
                line.clear();
            }
            let _ = sent.send(authorised);
            let mut stream = stream;
            let _ = stream.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"t\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    (format!("http://{address}/repo.git"), seen)
}

pub const GIT_SETTINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/gitconfig");

fn git_command(root: &std::path::Path, args: &[&str]) -> std::process::Command {
    let mut command = std::process::Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "maintenance.auto=false"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", GIT_SETTINGS);
    command
}

/// Runs `git -C root ARGS` as user `t`, without the machine's system or
/// global Git configuration, and returns its stdout. Fails the test, with
/// Git's output, unless it succeeds.
#[track_caller]
pub fn git(root: &std::path::Path, args: &[&str]) -> String {
    let output = git_command(root, args).output().unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// As [`git`], with fixed author and committer dates so commit IDs stay the
/// same across runs.
#[track_caller]
pub fn git_fixed_date(root: &std::path::Path, args: &[&str]) -> String {
    git_dated(root, "2026-01-01T00:00:00Z", args)
}

#[track_caller]
pub fn git_dated(root: &std::path::Path, at: &str, args: &[&str]) -> String {
    let output = git_command(root, args)
        .env("GIT_AUTHOR_DATE", at)
        .env("GIT_COMMITTER_DATE", at)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// As [`git`], returning whether Git succeeded and its trimmed stdout instead
/// of failing the test on a non-zero exit (for tests that trigger a merge
/// conflict).
pub fn try_git(root: &std::path::Path, args: &[&str]) -> (bool, String) {
    let output = git_command(root, args).output().unwrap();
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).trim().to_owned(),
    )
}

pub fn pack_branches(root: &std::path::Path, folder: &str, count: usize) {
    let head = git(root, &["rev-parse", "HEAD"]);
    let mut packed = String::from("# pack-refs with: peeled fully-peeled sorted \n");
    for at in 0..count {
        packed += &format!("{} refs/heads/{folder}/{at:05}\n", head.trim());
    }
    std::fs::write(root.join(".git/packed-refs"), packed).unwrap();
}
