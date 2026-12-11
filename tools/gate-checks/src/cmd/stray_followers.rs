use crate::py;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

const USAGE: &str = "usage: gate-checks stray-followers [--record FILE | --baseline FILE] DIR...";

pub fn realpath(path: &str) -> PathBuf {
    let given = Path::new(path);
    let absolute = if given.is_absolute() {
        given.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(given)
    };
    let mut resolved = PathBuf::from("/");
    let mut parts = absolute.components().peekable();
    while let Some(part) = parts.next() {
        match part {
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(name) => {
                let next = resolved.join(name);
                match std::fs::canonicalize(&next) {
                    Ok(real) => resolved = real,
                    Err(_) => {
                        resolved = next;
                        for rest in parts.by_ref() {
                            match rest {
                                Component::ParentDir => {
                                    resolved.pop();
                                }
                                Component::Normal(name) => resolved.push(name),
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
    }
    resolved
}

fn partition(s: &str) -> (&str, &str) {
    s.split_once(' ').unwrap_or((s, ""))
}

pub fn followers<'l>(root: &str, listing: &'l str) -> Vec<(&'l str, &'l str, &'l str)> {
    let mut prefix = realpath(root).to_string_lossy().into_owned();
    if !prefix.ends_with('/') {
        prefix.push('/');
    }
    let mut found = Vec::new();
    for line in py::splitlines(listing) {
        let (pid, rest) = partition(py::strip(line));
        let (ppid, command) = partition(py::strip(rest));
        let words = py::words(command);
        let Some(first) = words.first() else { continue };
        if first.rsplit('/').next() != Some("langspan") {
            continue;
        }
        if !words.contains(&"promote") || !words.contains(&"--follow") {
            continue;
        }
        let under = words.windows(2).any(|pair| {
            pair[0] == "--state-dir"
                && realpath(pair[1])
                    .to_string_lossy()
                    .starts_with(prefix.as_str())
        });
        if under {
            found.push((pid, ppid, command));
        }
    }
    found
}

pub fn strays<'l>(
    root: &str,
    listing: &'l str,
    baseline: &BTreeSet<String>,
) -> Vec<(&'l str, &'l str)> {
    followers(root, listing)
        .into_iter()
        .filter(|(pid, ppid, _)| *ppid == "1" && !baseline.contains(*pid))
        .map(|(pid, _, command)| (pid, command))
        .collect()
}

fn listing() -> Result<String, String> {
    let output = std::process::Command::new("ps")
        .args(["-axww", "-o", "pid=,ppid=,command="])
        .output()
        .map_err(|e| format!("ps: {e}"))?;
    if !output.status.success() {
        return Err(format!("ps exited with {}", output.status));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

enum Mode {
    Check,
    Record(String),
    Baseline(String),
}

fn parse(args: &[String]) -> Option<(Mode, Vec<String>)> {
    let mut mode = Mode::Check;
    let mut dirs = Vec::new();
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        let value =
            |words: &mut std::slice::Iter<String>| inline.clone().or_else(|| words.next().cloned());
        match flag {
            "--record" | "--baseline" if !matches!(mode, Mode::Check) => return None,
            "--record" => mode = Mode::Record(value(&mut words)?),
            "--baseline" => mode = Mode::Baseline(value(&mut words)?),
            _ if arg.starts_with('-') => return None,
            _ => dirs.push(arg.clone()),
        }
    }
    Some((mode, dirs))
}

pub fn run(
    args: &[String],
    processes: impl FnOnce() -> Result<String, String>,
) -> (i32, String, String) {
    let Some((mode, dirs)) = parse(args) else {
        return (2, String::new(), format!("{USAGE}\n"));
    };
    if dirs.is_empty() || !dirs.iter().all(|d| Path::new(d).is_dir()) {
        return (2, String::new(), format!("{USAGE}\n"));
    }
    let processes = match processes() {
        Ok(listing) => listing,
        Err(e) => return (1, String::new(), format!("stray-followers: {e}\n")),
    };
    let named = dirs.join(" ");
    let baseline: BTreeSet<String> = match &mode {
        Mode::Record(file) => {
            let pids: BTreeSet<&str> = dirs
                .iter()
                .flat_map(|d| followers(d, &processes))
                .map(|(pid, _, _)| pid)
                .collect();
            let text: String = pids.iter().map(|pid| format!("{pid}\n")).collect();
            if let Err(e) = py::write_text(Path::new(file), &text) {
                return (1, String::new(), format!("stray-followers: {e}\n"));
            }
            return (
                0,
                format!(
                    "{} promotion follower(s) already running under {named}\n",
                    pids.len()
                ),
                String::new(),
            );
        }
        Mode::Baseline(file) => match py::read_text(Path::new(file)) {
            Ok(text) => py::words(&text).into_iter().map(str::to_string).collect(),
            Err(e) => return (1, String::new(), format!("stray-followers: {e}\n")),
        },
        Mode::Check => BTreeSet::new(),
    };
    let mut found: Vec<(&str, &str)> = Vec::new();
    let mut seen = BTreeMap::new();
    for dir in &dirs {
        for (pid, command) in strays(dir, &processes, &baseline) {
            match seen.get(pid) {
                Some(&at) => found[at] = (pid, command),
                None => {
                    seen.insert(pid, found.len());
                    found.push((pid, command));
                }
            }
        }
    }
    let out: String = found
        .iter()
        .map(|(pid, command)| format!("stray follower {pid}: {command}\n"))
        .collect();
    if !found.is_empty() {
        return (
            1,
            out,
            format!(
                "{} orphaned promotion follower(s) under {named} outlived their tests\n",
                found.len()
            ),
        );
    }
    (
        0,
        format!("no promotion follower under {named} outlived its test\n"),
        String::new(),
    )
}

pub fn main(args: &[String]) -> i32 {
    let (code, out, err) = run(args, listing);
    py::emit(&out, &err);
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Case {
        root: String,
        state: String,
    }

    impl Case {
        fn new(name: &str) -> Case {
            let dir =
                std::env::temp_dir().join(format!("stray-followers-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("case/state")).unwrap();
            let root = std::fs::canonicalize(&dir)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let state = format!("{root}/case/state");
            Case { root, state }
        }
    }

    impl Drop for Case {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn none() -> BTreeSet<String> {
        BTreeSet::new()
    }

    #[test]
    fn a_follower_whose_state_is_under_the_directory_is_a_stray() {
        let case = Case::new("under");
        let listing = format!(
            "  101     1 /usr/local/bin/langspan promote --follow --state-dir {}\n",
            case.state
        );
        let command = format!(
            "/usr/local/bin/langspan promote --follow --state-dir {}",
            case.state
        );
        assert_eq!(
            strays(&case.root, &listing, &none()),
            vec![("101", command.as_str())]
        );
    }

    #[test]
    fn followers_elsewhere_and_other_processes_are_not_strays() {
        let case = Case::new("elsewhere");
        let (state, root) = (&case.state, &case.root);
        let listing = format!(
            "  201     1 /usr/local/bin/langspan promote --follow --state-dir /elsewhere/state\n  202     1 /usr/local/bin/langspan promote --state-dir {state}\n  203     1 /usr/local/bin/langspan status --follow --state-dir {state}\n  204     1 /usr/bin/other promote --follow --state-dir {state}\n  205     1 /usr/local/bin/langspan promote --follow --state-dir {root}-sibling\n\n"
        );
        assert_eq!(strays(root, &listing, &none()), Vec::<(&str, &str)>::new());
    }

    #[test]
    fn a_missing_directory_is_a_usage_error() {
        let case = Case::new("missing");
        let (code, out, err) = run(&[format!("{}/missing", case.root)], || {
            panic!("a usage error must not list processes")
        });
        assert_eq!(code, 2);
        assert_eq!(out, "");
        assert_eq!(err, format!("{USAGE}\n"));
        let (code, _, err) = run(&["--bogus".to_string(), case.root.clone()], || {
            Ok(String::new())
        });
        assert_eq!((code, err.as_str()), (2, format!("{USAGE}\n").as_str()));
    }

    #[test]
    fn a_follower_whose_starter_still_runs_is_not_a_stray() {
        let case = Case::new("starter");
        let listing = format!(
            "  301  4242 /usr/local/bin/langspan promote --follow --state-dir {}\n",
            case.state
        );
        assert_eq!(
            strays(&case.root, &listing, &none()),
            Vec::<(&str, &str)>::new()
        );
    }

    #[test]
    fn an_orphaned_follower_running_before_the_tests_is_not_a_stray() {
        let case = Case::new("before");
        let listing = format!(
            "  401     1 /usr/local/bin/langspan promote --follow --state-dir {}\n",
            case.state
        );
        let baseline: BTreeSet<String> = ["401".to_string()].into();
        assert_eq!(
            strays(&case.root, &listing, &baseline),
            Vec::<(&str, &str)>::new()
        );
    }

    #[test]
    fn after_a_recorded_baseline_only_a_follower_orphaned_during_the_tests_is_reported() {
        let case = Case::new("baseline");
        let follow = format!(
            "/usr/local/bin/langspan promote --follow --state-dir {}",
            case.state
        );
        let before = format!("  501     1 {follow}\n  502   777 {follow}\n");
        let after = format!("{before}  503     1 {follow}\n  504   888 {follow}\n");
        let recorded = format!("{}/before", case.root);
        let (code, out, _) = run(
            &["--record".to_string(), recorded.clone(), case.root.clone()],
            || Ok(before.clone()),
        );
        assert_eq!(code, 0);
        assert_eq!(
            out,
            format!(
                "2 promotion follower(s) already running under {}\n",
                case.root
            )
        );
        assert_eq!(std::fs::read_to_string(&recorded).unwrap(), "501\n502\n");
        let (code, out, err) = run(
            &["--baseline".to_string(), recorded, case.root.clone()],
            || Ok(after.clone()),
        );
        assert_eq!(code, 1);
        assert_eq!(out, format!("stray follower 503: {follow}\n"));
        assert_eq!(
            err,
            format!(
                "1 orphaned promotion follower(s) under {} outlived their tests\n",
                case.root
            )
        );
    }
}
