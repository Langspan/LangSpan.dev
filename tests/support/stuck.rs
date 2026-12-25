use std::{collections::BTreeSet, fmt::Write, fs, path::Path, process::Command};

const LAST_LINES: usize = 20;

fn said(program: &str, args: &[&str]) -> String {
    let ran = Command::new(program).args(args).output();
    ran.map_or_else(
        |error| format!("{program}: {error}"),
        |ran| String::from_utf8_lossy(&ran.stdout).into_owned(),
    )
}

fn logs(folder: &Path, report: &mut String) {
    for one in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = one.path();
        if one.file_type().is_ok_and(|kind| kind.is_dir()) {
            logs(&path, report);
        } else if path.extension().is_some_and(|end| end == "log") {
            let text = fs::read(&path).unwrap_or_default();
            let text = String::from_utf8_lossy(&text);
            let lines: Vec<_> = text.lines().rev().take(LAST_LINES).collect();
            let last = lines.into_iter().rev().collect::<Vec<_>>().join("\n");
            writeln!(report, "--- {}\n{last}", path.display()).unwrap();
        }
    }
}

pub fn report(leader: u32, home: &Path) -> String {
    let all = said("ps", &["-axo", "pid=,ppid=,pgid=,stat=,etime=,command="]);
    let row = |line: &str| {
        let mut fields = line.split_whitespace().map(str::parse::<u32>);
        let [pid, parent, group] = [(); 3].map(|()| fields.next()?.ok());
        Some((pid?, parent?, group?))
    };
    let mut ours = BTreeSet::from([leader]);
    let base = home.parent().filter(|base| base.parent().is_some());
    let is_here = |line: &str| base.is_some_and(|base| line.contains(&*base.to_string_lossy()));
    for _ in 0..all.lines().count() {
        let before = ours.len();
        for line in all.lines() {
            let Some((pid, parent, group)) = row(line) else {
                continue;
            };
            if group == leader || ours.contains(&parent) || is_here(line) {
                ours.insert(pid);
            }
        }
        if ours.len() == before {
            break;
        }
    }
    let is_ours = |line: &&str| row(line).is_some_and(|(pid, ..)| ours.contains(&pid));
    let shown: Vec<_> = all.lines().filter(is_ours).collect();
    let mut report = format!("=== processes\n{}\n", shown.join("\n"));
    let pids: Vec<_> = ours.iter().map(u32::to_string).collect();
    let open = said("lsof", &["-nP", "-w", "-p", &pids.join(",")]);
    let locks = open
        .lines()
        .filter(|line| line.contains("lock") || line.ends_with("/starting"));
    let locks = locks.collect::<Vec<_>>().join("\n");
    writeln!(report, "=== locks they hold or wait for\n{locks}").unwrap();
    for pid in &pids {
        let stack = match cfg!(target_os = "macos") {
            true => said("sample", &[pid, "1", "-mayDie"]),
            false => said(
                "cat",
                &[
                    &format!("/proc/{pid}/wchan"),
                    &format!("/proc/{pid}/syscall"),
                ],
            ),
        };
        let calls = stack
            .split("\nTotal number in stack")
            .next()
            .unwrap_or_default();
        writeln!(report, "=== where {pid} is\n{calls}").unwrap();
    }
    logs(home, &mut report);
    report
}
