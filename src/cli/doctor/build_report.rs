use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const GIT_BUDGET: Duration = Duration::from_secs(3);
const SIZING_BUDGET: Duration = Duration::from_millis(1500);
const GIT_LIMIT: usize = 1 << 20;
const MAX_SIZED_ENTRIES: usize = 100_000;
const MAX_WORKERS: usize = 8;
const CORES_PER_BUILD: usize = 3;
const BUILD_LAUNCHERS: [&str; 2] = ["cargo", "cargo-nextest"];
const COMPILER: &str = "rustc";

pub(super) fn findings(root: &Path) -> Vec<(bool, String)> {
    report(root, &Machine::observe(), Instant::now() + GIT_BUDGET)
}

pub(super) fn in_parallel<T: Sync, R: Send>(
    items: &[T],
    work: impl Fn(&T) -> R + Sync,
) -> Vec<Option<R>> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = items.len().clamp(1, MAX_WORKERS);
    let done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut finished = Vec::new();
                    loop {
                        let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(item) = items.get(at) else {
                            break finished;
                        };
                        let result =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(item)));
                        if let Ok(result) = result {
                            finished.push((at, result));
                        }
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap_or_default())
            .collect()
    });
    let mut results: Vec<Option<R>> = items.iter().map(|_| None).collect();
    for (at, result) in done {
        if let Some(slot) = results.get_mut(at) {
            *slot = Some(result);
        }
    }
    results
}

struct Machine {
    cargo_target_dir: Option<PathBuf>,
    processes: Processes,
    cores: usize,
    now_ms: u64,
}

type Processes = Result<Vec<Process>, Unavailable>;

type Process = (u32, u32, String);

struct Unavailable(String);

impl Machine {
    fn observe() -> Self {
        Self {
            cargo_target_dir: std::env::var_os("CARGO_TARGET_DIR")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
            processes: listing::processes(),
            cores: std::thread::available_parallelism().map_or(1, std::num::NonZero::get),
            now_ms: crate::store::wall_now_ms(),
        }
    }
}

struct Checkout {
    path: PathBuf,
    head: Option<String>,
    branch: Option<String>,
    main: bool,
    prunable: bool,
    locked: bool,
}

struct Described {
    text: String,
    removable: bool,
}

enum Landing {
    Landed,
    Ahead(u64),
    Unknown(String),
}

fn report(root: &Path, machine: &Machine, deadline: Instant) -> Vec<(bool, String)> {
    let Some(checkouts) = checkouts(root, deadline) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let integration = integration_branch(root, deadline);
    let main = checkouts
        .iter()
        .find(|checkout| checkout.main)
        .map_or_else(|| root.to_path_buf(), |checkout| checkout.path.clone());
    let linked = checkouts.iter().filter(|checkout| !checkout.main).count();
    out.push((
        true,
        format!(
            "Checkouts of the repository at {}: {} ({}{}); {}.",
            main.display(),
            checkouts.len(),
            if checkouts.iter().any(|checkout| checkout.main) {
                "the main checkout and "
            } else {
                ""
            },
            plural(linked, "linked worktree", "linked worktrees"),
            match &integration {
                Some(branch) => format!("integration branch {branch}"),
                None => "no integration branch is known (.langspan/land.json names none and origin/HEAD is not set), so landing is not checked".to_owned(),
            }
        ),
    ));
    let present: Vec<&Checkout> = checkouts
        .iter()
        .filter(|checkout| !checkout.prunable)
        .collect();
    let missing = checkouts.len() - present.len();
    let described = in_parallel(&present, |checkout| {
        (Instant::now() < deadline)
            .then(|| describe(checkout, integration.as_deref(), machine.now_ms, deadline))
    });
    let mut removable = Vec::new();
    let mut unchecked = Vec::new();
    let mut failed = Vec::new();
    for (checkout, described) in present.iter().zip(described) {
        match described {
            Some(Some(described)) => {
                if described.removable {
                    removable.push(checkout.path.display().to_string());
                }
                out.push((true, described.text));
            }
            Some(None) => unchecked.push(checkout.path.display().to_string()),
            None => failed.push(checkout.path.display().to_string()),
        }
    }
    if !unchecked.is_empty() {
        out.push((
            true,
            format!(
                "{} not checked within doctor's time limit: {}.",
                plural(unchecked.len(), "checkout was", "checkouts were"),
                unchecked.join(", ")
            ),
        ));
    }
    if !failed.is_empty() {
        out.push((
            true,
            format!(
                "{} could not be checked: {}.",
                plural(failed.len(), "checkout", "checkouts"),
                failed.join(", ")
            ),
        ));
    }
    if let (false, Some(branch)) = (removable.is_empty(), &integration) {
        let one = removable.len() == 1;
        out.push((
            true,
            format!(
                "{} fully landed on {branch} and {} no uncommitted changes: remove {} with `git worktree remove <path>`, which removes only the worktree and keeps its branch: {}.",
                if one { "1 worktree has".to_owned() } else { format!("{} worktrees have", removable.len()) },
                if one { "has" } else { "have" },
                if one { "it" } else { "them" },
                removable.join(", ")
            ),
        ));
    }
    if missing > 0 {
        out.push((
            true,
            format!(
                "{} registered but {} directory is gone: `git worktree prune` forgets {}.",
                plural(missing, "worktree is", "worktrees are"),
                if missing == 1 { "its" } else { "their" },
                if missing == 1 { "it" } else { "them" },
            ),
        ));
    }
    out.extend(cache_findings(&present, machine));
    out.push((true, heavy_build_text(&machine.processes, machine.cores)));
    out
}

fn checkouts(root: &Path, deadline: Instant) -> Option<Vec<Checkout>> {
    let listed = crate::git::output(
        root,
        &["worktree", "list", "--porcelain", "-z"],
        deadline,
        GIT_LIMIT,
    )
    .ok()?;
    let mut records: Vec<(Checkout, bool)> = Vec::new();
    for field in listed.split(|byte| *byte == 0) {
        let field = String::from_utf8_lossy(field);
        if let Some(path) = field.strip_prefix("worktree ") {
            records.push((
                Checkout {
                    path: PathBuf::from(path),
                    head: None,
                    branch: None,
                    main: records.is_empty(),
                    prunable: false,
                    locked: false,
                },
                false,
            ));
            continue;
        }
        let Some((checkout, bare)) = records.last_mut() else {
            continue;
        };
        if let Some(head) = field.strip_prefix("HEAD ") {
            checkout.head = Some(head.to_owned());
        } else if let Some(branch) = field.strip_prefix("branch ") {
            checkout.branch = Some(
                branch
                    .strip_prefix("refs/heads/")
                    .unwrap_or(branch)
                    .to_owned(),
            );
        } else if field == "bare" {
            *bare = true;
        } else if field == "prunable" || field.starts_with("prunable ") {
            checkout.prunable = true;
        } else if field == "locked" || field.starts_with("locked ") {
            checkout.locked = true;
        }
    }
    Some(
        records
            .into_iter()
            .filter(|(_, bare)| !bare)
            .map(|(checkout, _)| checkout)
            .collect(),
    )
}

fn integration_branch(root: &Path, deadline: Instant) -> Option<String> {
    let resolves = |reference: &str| {
        crate::git::output(
            root,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("{reference}^{{commit}}"),
            ],
            deadline,
            GIT_LIMIT,
        )
        .is_ok()
    };
    if let Ok(policy) = crate::git::landing_policy::File::read(root, "HEAD", deadline) {
        let remote = format!("{}/{}", policy.remote(), policy.onto);
        let candidates = [
            (format!("refs/remotes/{remote}"), remote),
            (format!("refs/heads/{}", policy.onto), policy.onto.clone()),
        ];
        return candidates
            .into_iter()
            .find(|(reference, _)| resolves(reference))
            .map(|(_, name)| name);
    }
    let head = crate::git::output(
        root,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
        deadline,
        GIT_LIMIT,
    )
    .ok()?;
    let head = String::from_utf8_lossy(&head).trim().to_owned();
    (!head.is_empty() && resolves(&format!("refs/remotes/{head}"))).then_some(head)
}

fn describe(
    checkout: &Checkout,
    integration: Option<&str>,
    now_ms: u64,
    deadline: Instant,
) -> Described {
    let path = &checkout.path;
    let label = match (&checkout.branch, &checkout.head) {
        (Some(branch), _) => format!("branch {branch}"),
        (None, Some(head)) => format!("detached at {}", head.get(..12).unwrap_or(head)),
        (None, None) => "no commit yet".to_owned(),
    };
    let age = crate::git::output(path, &["log", "-1", "--format=%ct"], deadline, GIT_LIMIT)
        .ok()
        .and_then(|bytes| String::from_utf8_lossy(&bytes).trim().parse::<u64>().ok())
        .map_or_else(
            || "no last commit read".to_owned(),
            |seconds| {
                format!(
                    "last commit {}",
                    age_text(now_ms.saturating_sub(seconds.saturating_mul(1000)))
                )
            },
        );
    let changes = match crate::git::output(
        path,
        &["status", "--porcelain", "-z", "--untracked-files=normal"],
        deadline,
        GIT_LIMIT,
    ) {
        Ok(bytes) if bytes.is_empty() => Ok(false),
        Ok(_) | Err(crate::git::GitError::Corrupt(_)) => Ok(true),
        Err(error) => Err(error),
    };
    let landing = match (integration, &checkout.head) {
        (None, _) => Landing::Unknown("landing not checked".to_owned()),
        (Some(_), None) => Landing::Unknown("nothing committed to land".to_owned()),
        (Some(branch), Some(head)) => landing(path, head, branch, deadline),
    };
    let removable = !checkout.main
        && !checkout.locked
        && checkout.branch.is_some()
        && matches!(changes, Ok(false))
        && matches!(landing, Landing::Landed);
    let branch = integration.unwrap_or_default();
    let text = format!(
        "Checkout {}{}, {label}: {age}; {}; {}.",
        path.display(),
        if checkout.main {
            " (main checkout)"
        } else {
            ""
        },
        match changes {
            Ok(false) => "no uncommitted changes".to_owned(),
            Ok(true) => "uncommitted changes".to_owned(),
            Err(error) => format!("uncommitted changes not checked: {error}"),
        },
        match landing {
            Landing::Landed => format!("fully landed on {branch}"),
            Landing::Ahead(count) => format!(
                "{} not yet on {branch}",
                plural(
                    usize::try_from(count).unwrap_or(usize::MAX),
                    "commit",
                    "commits"
                )
            ),
            Landing::Unknown(why) => why,
        }
    );
    Described { text, removable }
}

fn landing(path: &Path, head: &str, branch: &str, deadline: Instant) -> Landing {
    match crate::git::output(
        path,
        &[
            "rev-list",
            "--count",
            "--cherry-pick",
            "--right-only",
            "--end-of-options",
            &format!("{branch}...{head}"),
        ],
        deadline,
        GIT_LIMIT,
    ) {
        Ok(bytes) => match String::from_utf8_lossy(&bytes).trim().parse::<u64>() {
            Ok(0) => Landing::Landed,
            Ok(count) => Landing::Ahead(count),
            Err(_) => Landing::Unknown(format!("landing on {branch} not read")),
        },
        Err(error) => Landing::Unknown(format!("landing on {branch} not checked: {error}")),
    }
}

fn cache_findings(checkouts: &[&Checkout], machine: &Machine) -> Vec<(bool, String)> {
    let shared = machine.cargo_target_dir.as_deref();
    let shared_real = shared.and_then(|dir| std::fs::canonicalize(dir).ok());
    let mut seen = BTreeSet::new();
    let own: Vec<PathBuf> = checkouts
        .iter()
        .filter(|checkout| checkout.path.join("Cargo.toml").is_file())
        .map(|checkout| checkout.path.join("target"))
        .filter(|target| target.is_dir())
        .filter(|target| {
            let real = std::fs::canonicalize(target).unwrap_or_else(|_| target.clone());
            shared_real.as_ref() != Some(&real) && seen.insert(real)
        })
        .collect();
    let caches: Vec<&Path> = shared
        .filter(|dir| dir.is_dir())
        .into_iter()
        .chain(own.iter().map(PathBuf::as_path))
        .collect();
    let deadline = Instant::now() + SIZING_BUDGET;
    let mut sizes = in_parallel(&caches, |dir| size(dir, deadline)).into_iter();
    let mut out = Vec::new();
    if let Some(shared) = shared {
        let text = if shared.is_dir() {
            sized_text(sizes.next().flatten().as_ref())
        } else {
            "does not exist yet; cargo creates it at the first build".to_owned()
        };
        out.push((
            true,
            format!("Build cache CARGO_TARGET_DIR={}: {text}.", shared.display()),
        ));
    }
    let mut total = Size {
        bytes: 0,
        complete: true,
    };
    for (target, sized) in own.iter().zip(sizes) {
        out.push((
            true,
            format!(
                "Build cache {}: {}.",
                target.display(),
                sized_text(sized.as_ref())
            ),
        ));
        total.bytes = total
            .bytes
            .saturating_add(sized.as_ref().map_or(0, |sized| sized.bytes));
        total.complete &= sized.is_some_and(|sized| sized.complete);
    }
    if own.len() > 1 {
        out.push((
            true,
            format!(
                "{} checkouts build into their own target/ directory ({}{} in all), so each compiles everything again: to share one build cache, set CARGO_TARGET_DIR to one directory for every agent on this machine.",
                own.len(),
                if total.complete { "" } else { "at least " },
                bytes_text(total.bytes)
            ),
        ));
    }
    out
}

fn sized_text(sized: Option<&Size>) -> String {
    sized.map_or_else(|| "could not be sized".to_owned(), Size::text)
}

struct Size {
    bytes: u64,
    complete: bool,
}

impl Size {
    fn text(&self) -> String {
        match (self.complete, self.bytes) {
            (true, bytes) => bytes_text(bytes),
            (false, 0) => "not sized within doctor's time limit".to_owned(),
            (false, bytes) => format!(
                "at least {}; doctor stopped sizing it at its limit",
                bytes_text(bytes)
            ),
        }
    }
}

fn size(dir: &Path, deadline: Instant) -> Size {
    let mut bytes = 0u64;
    let mut entries = MAX_SIZED_ENTRIES;
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        let Ok(listing) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in listing.flatten() {
            if entries == 0 || Instant::now() >= deadline {
                return Size {
                    bytes,
                    complete: false,
                };
            }
            entries -= 1;
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                pending.push(entry.path());
            } else {
                bytes = bytes.saturating_add(meta.len());
            }
        }
    }
    Size {
        bytes,
        complete: true,
    }
}

fn bytes_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS.get(unit).unwrap_or(&"TiB"))
}

fn age_text(ms: u64) -> String {
    let minutes = ms / 60_000;
    match minutes {
        0..=89 => plural(usize::try_from(minutes).unwrap_or(0), "minute", "minutes") + " ago",
        90..=2879 => format!("{} hours ago", minutes / 60),
        _ => format!("{} days ago", minutes / 1440),
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn heavy_build_text(processes: &Processes, cores: usize) -> String {
    let budget = (cores / CORES_PER_BUILD).max(1);
    let processes = match processes {
        Err(Unavailable(why)) => {
            return format!(
                "Heavy builds on this machine: unavailable, {why}; the budget is about one per three cores, {budget} for {cores} cores."
            );
        }
        Ok(processes) => processes,
    };
    let launcher = |name: &str| BUILD_LAUNCHERS.contains(&name);
    let launchers: BTreeSet<u32> = processes
        .iter()
        .filter(|(_, _, name)| launcher(name))
        .map(|(pid, _, _)| *pid)
        .collect();
    let builds = processes
        .iter()
        .filter(|(_, parent, name)| launcher(name) && !launchers.contains(parent))
        .count();
    let compilers = processes
        .iter()
        .filter(|(_, _, name)| name == COMPILER)
        .count();
    format!(
        "Heavy builds on this machine now: {} ({} as cargo or cargo-nextest, {} running); the budget is about one per three cores, {budget} for {cores} cores.{}",
        builds,
        if builds == 1 {
            "started"
        } else {
            "each started"
        },
        plural(compilers, "rustc process", "rustc processes"),
        if builds > budget {
            " That is over the budget: let one finish before starting another, or lower CARGO_BUILD_JOBS."
        } else {
            ""
        }
    )
}

#[cfg(target_os = "macos")]
mod listing {
    use super::{Process, Processes, Unavailable};
    use crate::process::bounded::{self, BoundedOutput, Capture, Environment};
    use std::time::Instant;

    const OUTPUT_LIMIT: usize = 4 * 1024 * 1024;

    pub(super) fn processes() -> Processes {
        let ran = bounded::run_program(
            "/bin/ps",
            &["-A", "-o", "pid=,ppid=,ucomm="],
            Environment {
                clear: true,
                set: &[("LC_ALL", "C")],
            },
            Instant::now() + crate::process::LISTING_TIMEOUT,
            Capture::Complete(OUTPUT_LIMIT),
            Capture::Prefix(0),
        );
        match ran {
            Ok(BoundedOutput::Exited { status, stdout, .. }) if status.success() => {
                Ok(String::from_utf8_lossy(&stdout)
                    .lines()
                    .filter_map(parse)
                    .collect())
            }
            Ok(BoundedOutput::Exited { status, .. }) => Err(Unavailable(format!(
                "the process listing failed ({status})"
            ))),
            Ok(BoundedOutput::TimedOut { .. }) => Err(Unavailable(
                "the process listing did not finish in time".to_owned(),
            )),
            Err(error) => Err(Unavailable(format!(
                "the process listing could not run: {}",
                std::io::Error::from(error)
            ))),
        }
    }

    pub(super) fn parse(line: &str) -> Option<Process> {
        let mut fields = line.split_whitespace();
        let pid = fields.next()?.parse().ok()?;
        let parent = fields.next()?.parse().ok()?;
        let name = fields.collect::<Vec<_>>().join(" ");
        (!name.is_empty()).then_some((pid, parent, name))
    }
}

#[cfg(target_os = "linux")]
mod listing {
    use super::{Process, Processes, Unavailable};
    use std::{io::Read, time::Instant};

    const MAX_PROCESSES: usize = 100_000;

    pub(super) fn processes() -> Processes {
        let deadline = Instant::now() + crate::process::LISTING_TIMEOUT;
        let entries = match std::fs::read_dir("/proc") {
            Ok(entries) => entries,
            Err(error) => {
                return Err(Unavailable(format!("/proc could not be read: {error}")));
            }
        };
        let mut processes = Vec::new();
        for entry in entries.flatten().take(MAX_PROCESSES) {
            if Instant::now() >= deadline {
                return Err(Unavailable(
                    "the process listing did not finish in time".to_owned(),
                ));
            }
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            let mut stat = String::new();
            let read = std::fs::File::open(entry.path().join("stat"))
                .and_then(|file| file.take(4096).read_to_string(&mut stat));
            if read.is_ok()
                && let Some(process) = parse(pid, &stat)
            {
                processes.push(process);
            }
        }
        Ok(processes)
    }

    pub(super) fn parse(pid: u32, stat: &str) -> Option<Process> {
        let (prefix, rest) = stat.rsplit_once(") ")?;
        let (_, name) = prefix.split_once('(')?;
        let parent = rest.split_whitespace().nth(1)?.parse().ok()?;
        Some((pid, parent, name.to_owned()))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod listing {
    use super::{Processes, Unavailable};

    pub(super) fn processes() -> Processes {
        Err(Unavailable(format!(
            "LangSpan does not list processes on {}",
            std::env::consts::OS
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, parent: u32, name: &str) -> Process {
        (pid, parent, name.to_owned())
    }

    #[test]
    fn a_build_is_counted_once_however_many_cargo_and_rustc_processes_it_starts() {
        let listed: Processes = Ok(vec![
            process(1, 0, "launchd"),
            process(10, 1, "zsh"),
            process(11, 10, "cargo"),
            process(12, 11, "cargo-nextest"),
            process(13, 12, "cargo"),
            process(14, 13, "rustc"),
            process(15, 13, "rustc"),
            process(20, 10, "cargo"),
            process(21, 20, "rustc"),
            process(30, 1, "rust-analyzer"),
        ]);
        assert_eq!(
            heavy_build_text(&listed, 12),
            "Heavy builds on this machine now: 2 (each started as cargo or cargo-nextest, 3 rustc processes running); the budget is about one per three cores, 4 for 12 cores."
        );
    }

    #[test]
    fn builds_over_one_per_three_cores_say_how_to_get_back_under_the_budget() {
        let listed: Processes = Ok(vec![
            process(11, 1, "cargo"),
            process(12, 1, "cargo"),
            process(13, 1, "cargo-nextest"),
        ]);
        assert_eq!(
            heavy_build_text(&listed, 6),
            "Heavy builds on this machine now: 3 (each started as cargo or cargo-nextest, 0 rustc processes running); the budget is about one per three cores, 2 for 6 cores. That is over the budget: let one finish before starting another, or lower CARGO_BUILD_JOBS."
        );
        assert!(heavy_build_text(&Ok(Vec::new()), 2).contains(": 0 ("));
        assert!(heavy_build_text(&Ok(Vec::new()), 2).ends_with("1 for 2 cores."));
    }

    #[test]
    fn a_platform_without_a_process_listing_reports_the_count_as_unavailable() {
        assert_eq!(
            heavy_build_text(
                &Err(Unavailable(
                    "LangSpan does not list processes on windows".into()
                )),
                8
            ),
            "Heavy builds on this machine: unavailable, LangSpan does not list processes on windows; the budget is about one per three cores, 2 for 8 cores."
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_ps_line_keeps_a_name_with_spaces() {
        assert_eq!(
            listing::parse("  412     1 cargo-nextest"),
            Some(process(412, 1, "cargo-nextest"))
        );
        assert_eq!(
            listing::parse(" 7 1 Google Chrome"),
            Some(process(7, 1, "Google Chrome"))
        );
        assert!(listing::parse("garbage").is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_proc_stat_line_keeps_a_name_with_parentheses() {
        assert_eq!(
            listing::parse(412, "412 (cargo) S 1 412 412 0"),
            Some(process(412, 1, "cargo"))
        );
        assert_eq!(
            listing::parse(9, "9 (a) b) R 3 9"),
            Some(process(9, 3, "a) b"))
        );
    }

    #[test]
    fn a_worker_that_panics_leaves_no_result_for_its_item_only() {
        let results = in_parallel(&[1, 2, 3], |item| {
            assert_ne!(*item, 2, "planted failure");
            *item * 10
        });
        assert_eq!(results, vec![Some(10), None, Some(30)]);
        assert_eq!(sized_text(None), "could not be sized");
    }

    #[test]
    fn sizes_and_ages_read_as_a_person_would_say_them() {
        assert_eq!(bytes_text(1000), "1000 bytes");
        assert_eq!(bytes_text(3000), "2.9 KiB");
        assert_eq!(bytes_text(5 << 30), "5.0 GiB");
        assert_eq!(age_text(60_000), "1 minute ago");
        assert_eq!(age_text(3 * 3_600_000), "3 hours ago");
        assert_eq!(age_text(10 * 86_400_000), "10 days ago");
    }
}
