use super::*;
use std::{fs, io::Write, path::PathBuf, process::Command, time::Duration};

struct Repository(PathBuf);

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// xorshift: the same histories on every run.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(limit).unwrap()).unwrap()
    }
}

fn git(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    command
}

/// `count` commits with none to three earlier parents each, most of them near.
fn history(random: &mut Random, count: usize) -> (Repository, Vec<String>) {
    let name = format!("ls-push-history-{}-{}", std::process::id(), random.0);
    let dir = Repository(std::env::temp_dir().join(name));
    fs::create_dir_all(&dir.0).unwrap();
    assert!(git(&dir.0, &["init", "-q"]).status().unwrap().success());
    let mut import = String::new();
    for mark in 1..=count {
        import += &format!("commit refs/heads/b{mark}\nmark :{mark}\n");
        import += &format!("committer t <t@example.invalid> {mark} +0000\ndata 1\nx\n");
        let near = 1 + random.below(mark.min(6));
        let mut parents: Vec<usize> = (0..random.below(4))
            .map(|_| mark.saturating_sub(1 + random.below(near)))
            .filter(|parent| *parent > 0)
            .collect();
        parents.sort_unstable();
        parents.dedup();
        for (at, parent) in parents.iter().enumerate() {
            let word = if at == 0 { "from" } else { "merge" };
            import += &format!("{word} :{parent}\n");
        }
    }
    let mut child = git(
        &dir.0,
        &[
            "-c",
            "fastimport.unpackLimit=100000",
            "fast-import",
            "--quiet",
            "--force",
            "--export-marks=marks",
        ],
    )
    .stdin(std::process::Stdio::piped())
    .spawn()
    .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(import.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    let marks = fs::read_to_string(dir.0.join("marks")).unwrap();
    let mut commits: Vec<(usize, String)> = marks
        .lines()
        .filter_map(|line| line.strip_prefix(':')?.split_once(' '))
        .map(|(mark, commit)| (mark.parse().unwrap(), commit.to_owned()))
        .collect();
    commits.sort_unstable();
    (dir, commits.into_iter().map(|(_, commit)| commit).collect())
}

#[derive(Debug, Clone, Copy)]
enum Damage {
    None,
    Shallow,
    Missing,
}

/// Every answer is the one `git merge-base --is-ancestor` gives, and most
/// need no such process.
#[test]
fn a_push_loses_exactly_what_merge_base_says() {
    let mut random = Random(0x2545_F491_4F6C_DD1D);
    let until = Instant::now() + Duration::from_secs(100);
    for damage in [Damage::None, Damage::Shallow, Damage::Missing] {
        let (mut told, mut asked) = (0, 0);
        for _ in 0..6 {
            let (dir, commits) = history(&mut random, 40);
            let root = dir.0.as_path();
            let hit: Vec<&String> = (0..3).map(|_| &commits[random.below(40)]).collect();
            match damage {
                Damage::None => {}
                Damage::Shallow => {
                    let mut cut: Vec<String> = hit.iter().map(|c| format!("{c}\n")).collect();
                    cut.sort_unstable();
                    cut.dedup();
                    fs::write(root.join(".git/shallow"), cut.concat()).unwrap();
                }
                Damage::Missing => {
                    for commit in hit {
                        let (folder, rest) = commit.split_at(2);
                        let object = root.join(".git/objects").join(folder).join(rest);
                        let _ = fs::remove_file(object);
                    }
                }
            }
            for size in [2, 5, 12] {
                let pairs: Vec<(&str, &str)> = (0..size)
                    .map(|_| {
                        let new = random.below(40);
                        let any = random.below(3) == 0;
                        let old = random.below(if any { 40 } else { new + 1 });
                        (commits[old].as_str(), commits[new].as_str())
                    })
                    .collect();
                for (pair, answer) in pairs.iter().zip(lost(root, &pairs, until)) {
                    let kept = git(root, &["merge-base", "--is-ancestor", pair.0, pair.1])
                        .stderr(std::process::Stdio::null())
                        .status()
                        .unwrap()
                        .success();
                    asked += usize::from(answer.is_none());
                    told += usize::from(answer.is_some());
                    assert!(
                        answer.is_none_or(|lost| lost != kept),
                        "{damage:?} {pair:?}"
                    );
                }
            }
        }
        assert!(told > 0, "{damage:?}: {told} told, {asked} left to ask");
        println!("{damage:?}: {told} told, {asked} left to ask");
    }
}

/// The usual push of many branches leaves none to ask of Git one by one.
#[test]
fn branches_a_push_moves_forward_need_no_process_each() {
    let mut random = Random(7);
    let (dir, commits) = history(&mut random, 1);
    let root = dir.0.as_path();
    let tree = String::from_utf8(
        git(root, &["mktree"])
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let on = |parent: &str, message: &str| {
        let args = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit-tree",
            tree.trim(),
            "-p",
            parent,
            "-m",
            message,
        ];
        let made = git(root, &args).output().unwrap();
        String::from_utf8(made.stdout).unwrap().trim().to_owned()
    };
    let olds: Vec<String> = (0..4)
        .map(|n| on(&commits[0], &format!("old {n}")))
        .collect();
    let news: Vec<String> = olds.iter().map(|old| on(old, "new")).collect();
    let pairs: Vec<(&str, &str)> = olds
        .iter()
        .map(String::as_str)
        .zip(news.iter().map(String::as_str))
        .collect();
    let until = Instant::now() + Duration::from_secs(60);
    assert_eq!(lost(root, &pairs, until), [Some(false); 4]);
    let absent = "1".repeat(40);
    let pairs = [pairs[0], (absent.as_str(), pairs[1].1)];
    assert_eq!(lost(root, &pairs, until), [Some(false), Some(true)]);
}
