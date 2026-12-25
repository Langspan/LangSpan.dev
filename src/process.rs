//! Process-incarnation observations; no credentials or process arguments are read.
use langspan_core::{LivenessStatus, ProcessIdentity};

pub(crate) mod bounded;
pub(crate) mod exit_signals;
pub(crate) mod git;
pub(crate) mod group;
#[cfg(test)]
#[path = "../tests/properties/terminal/scratch.rs"]
pub(crate) mod terminal_scratch;

use std::time::Duration;

/// A process listing that has not finished by then is stopped.
pub(crate) const LISTING_TIMEOUT: Duration = Duration::from_secs(2);
pub(crate) const STOP_LISTING_TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        fs,
        io::{self, Read},
        os::unix::fs::MetadataExt,
    };
    pub(crate) struct Sample {
        pub identity: ProcessIdentity,
        pub parent: u32,
        pub uid: u32,
        pub name: String,
        pub zombie: bool,
    }
    fn bounded(path: &str) -> io::Result<String> {
        let mut text = String::new();
        fs::File::open(path)?.take(8193).read_to_string(&mut text)?;
        if text.len() > 8192 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "process metadata exceeds bound",
            ));
        }
        Ok(text)
    }
    pub(crate) fn sample(pid: u32) -> io::Result<Sample> {
        own(of_anyone(pid)?)
    }
    pub(super) fn of_anyone(pid: u32) -> io::Result<Sample> {
        if pid == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "PID must be positive",
            ));
        }
        let metadata = fs::metadata(format!("/proc/{pid}"))?;
        let stat = bounded(&format!("/proc/{pid}/stat"))?;
        let (prefix, fields) = stat
            .rsplit_once(") ")
            .ok_or_else(|| io::Error::other("invalid process metadata"))?;
        let name = prefix
            .split_once('(')
            .map(|(_, name)| name)
            .ok_or_else(|| io::Error::other("invalid process name"))?;
        let fields: Vec<_> = fields.split_whitespace().collect();
        let parent = fields
            .get(1)
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| io::Error::other("invalid parent identity"))?;
        let start = fields
            .get(19)
            .filter(|v| v.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| io::Error::other("missing process start identity"))?;
        let boot = bounded("/proc/sys/kernel/random/boot_id")?;
        let input = format!("langspan-process-v1\0{}\0{}\0{}", boot.trim(), pid, start);
        let start_token = crate::ids::sha256::hex(&crate::ids::sha256::digest(input.as_bytes()));
        Ok(Sample {
            identity: ProcessIdentity { pid, start_token },
            parent,
            uid: metadata.uid(),
            name: name.into(),
            zombie: matches!(fields.first(), Some(&"Z") | Some(&"X")),
        })
    }
}

/// macOS: the kernel's process table (`sysctl` `KERN_PROC`) as `/bin/ps`
/// reports it, since LangSpan's own code stays free of `unsafe` and so
/// cannot call `proc_pidinfo` itself. Only the ID, parent, owner, state,
/// start time and accounting name are asked for; never arguments or
/// environment. The child has a clean environment, no input and a deadline.
#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::{
        collections::BTreeMap,
        io,
        time::{Duration, Instant},
    };
    pub(crate) struct Sample {
        pub identity: ProcessIdentity,
        pub parent: u32,
        pub uid: u32,
        pub name: String,
        pub zombie: bool,
    }
    /// One `ps` run's output is at most this; a longer one is an error.
    const OUTPUT_LIMIT: usize = 1024 * 1024;
    fn ps(select: &[&str], timeout: Duration) -> io::Result<String> {
        let mut args = select.to_vec();
        args.extend(["-o", "pid=,ppid=,uid=,state=,lstart=,ucomm="]);
        listing("/bin/ps", &args, timeout)
    }

    /// Runs one listing program, stopped after `timeout`, and returns its whole output.
    pub(super) fn listing(program: &str, args: &[&str], timeout: Duration) -> io::Result<String> {
        use super::bounded::{self, BoundedOutput, Capture, Environment, RunError};
        let output = bounded::run_program(
            program,
            args,
            Environment {
                clear: true,
                set: &[("LC_ALL", "C")],
            },
            Instant::now() + timeout,
            Capture::Complete(OUTPUT_LIMIT),
            Capture::Prefix(0),
        )
        .map_err(|error| match error {
            RunError::Overflow => {
                io::Error::new(io::ErrorKind::InvalidData, "process listing exceeds bound")
            }
            other => other.into(),
        })?;
        let BoundedOutput::Exited {
            status,
            stdout: bytes,
            ..
        } = output
        else {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "process listing timed out",
            ));
        };
        // `ps -p` exits 1, listing nothing, when none of the processes
        // exists; any other failure, or a signal, leaves the table
        // incomplete, and a process missing from it would read as exited.
        let none_found = status.code() == Some(1) && bytes.is_empty();
        if !status.success() && !none_found {
            return Err(io::Error::other(format!(
                "process listing failed ({status})"
            )));
        }
        String::from_utf8(bytes)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "process listing not UTF-8"))
    }

    /// One line: `PID PPID UID STATE Www Mmm dd hh:mm:ss yyyy NAME`, the
    /// name last because it may hold spaces.
    pub(crate) fn parse(line: &str) -> Option<Sample> {
        let mut rest = line.trim();
        let mut fields = Vec::with_capacity(9);
        for _ in 0..9 {
            let (field, tail) = rest.split_once(char::is_whitespace)?;
            fields.push(field);
            rest = tail.trim_start();
        }
        let name = rest.trim_end();
        let pid: u32 = fields[0].parse().ok()?;
        if pid == 0 || name.is_empty() {
            return None;
        }
        let start = fields[4..9].join(" ");
        let input = format!("langspan-process-v1-macos\0{pid}\0{start}");
        Some(Sample {
            identity: ProcessIdentity {
                pid,
                start_token: crate::ids::sha256::hex(&crate::ids::sha256::digest(input.as_bytes())),
            },
            parent: fields[1].parse().ok()?,
            uid: fields[2].parse().ok()?,
            name: name.into(),
            zombie: fields[3].contains('Z'),
        })
    }

    /// The listed processes, by ID. A process that is gone is absent.
    pub(crate) fn samples(pids: &[u32]) -> io::Result<BTreeMap<u32, Sample>> {
        let list: Vec<String> = pids
            .iter()
            .filter(|pid| **pid != 0)
            .map(u32::to_string)
            .collect();
        if list.is_empty() {
            return Ok(BTreeMap::new());
        }
        let text = ps(&["-x", "-p", &list.join(",")], super::LISTING_TIMEOUT)?;
        Ok(text
            .lines()
            .filter_map(parse)
            .map(|sample| (sample.identity.pid, sample))
            .collect())
    }

    pub(crate) fn sample(pid: u32) -> io::Result<Sample> {
        if pid == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "PID must be positive",
            ));
        }
        let sample = samples(&[pid])?
            .remove(&pid)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such process"))?;
        own(sample)
    }

    /// This user's processes only: an ancestor owned by anyone else ends
    /// the walk.
    pub(crate) fn own_processes(timeout: Duration) -> io::Result<BTreeMap<u32, Sample>> {
        let uid = rustix::process::geteuid().as_raw().to_string();
        let text = ps(&["-x", "-U", &uid], timeout)?;
        Ok(text
            .lines()
            .filter_map(parse)
            .filter_map(|sample| own(sample).ok())
            .map(|sample| (sample.identity.pid, sample))
            .collect())
    }
}

#[cfg(target_os = "linux")]
use linux::{Sample, sample};
#[cfg(target_os = "macos")]
use macos::{Sample, sample};

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn own(sample: Sample) -> std::io::Result<Sample> {
    if sample.uid != rustix::process::geteuid().as_raw() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "process belongs to another user",
        ));
    }
    Ok(sample)
}

#[cfg(target_os = "macos")]
pub(crate) fn is_throttled(pid: u32) -> bool {
    const BACKGROUND: u32 = 4;
    let args = ["-o", "pri=", "-p", &pid.to_string()];
    macos::listing("/bin/ps", &args, std::time::Duration::from_secs(1)).is_ok_and(|priority| {
        priority
            .trim()
            .parse::<u32>()
            .is_ok_and(|it| it <= BACKGROUND)
    })
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn is_throttled(_: u32) -> bool {
    false
}

pub fn identify(pid: u32) -> Result<ProcessIdentity, String> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        sample(pid)
            .map(|s| s.identity)
            .map_err(|e| format!("cannot identify process: {e}"))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        Err("process-incarnation observation is supported on Linux and macOS only".into())
    }
}

/// What one sample says of the incarnation `process`: a different
/// incarnation in its PID, or a zombie, is the one that exited; a sample that
/// could not be read, or of another user's process, says nothing.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn status_of(
    process: &ProcessIdentity,
    sample: Result<&Sample, std::io::ErrorKind>,
) -> LivenessStatus {
    match sample {
        Ok(sample) if sample.identity != *process || sample.zombie => LivenessStatus::Exited,
        Ok(sample) if sample.uid != rustix::process::geteuid().as_raw() => LivenessStatus::Unknown,
        Ok(_) => LivenessStatus::Alive,
        Err(std::io::ErrorKind::NotFound) => LivenessStatus::Exited,
        Err(_) => LivenessStatus::Unknown,
    }
}

pub fn probe(process: &ProcessIdentity) -> LivenessStatus {
    probe_all(std::slice::from_ref(process))
        .pop()
        .unwrap_or(LivenessStatus::Unknown)
}

/// Each process's status, in order. On macOS one process listing answers
/// for all of them; its failure leaves every one `Unknown`, never `Exited`.
pub fn probe_all(processes: &[ProcessIdentity]) -> Vec<LivenessStatus> {
    #[cfg(target_os = "linux")]
    {
        processes
            .iter()
            .map(|process| {
                let sample = linux::of_anyone(process.pid);
                status_of(process, sample.as_ref().map_err(std::io::Error::kind))
            })
            .collect()
    }
    #[cfg(target_os = "macos")]
    {
        let pids: Vec<u32> = processes.iter().map(|process| process.pid).collect();
        let listed = match macos::samples(&pids) {
            Ok(listed) => listed,
            Err(_) => return vec![LivenessStatus::Unknown; processes.len()],
        };
        processes
            .iter()
            .map(|process| {
                let sample = match listed.get(&process.pid) {
                    None if process.pid == 0 => Err(std::io::ErrorKind::InvalidInput),
                    None => Err(std::io::ErrorKind::NotFound),
                    Some(sample) => Ok(sample),
                };
                status_of(process, sample)
            })
            .collect()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        vec![LivenessStatus::Unknown; processes.len()]
    }
}

pub(crate) trait ProcessTable: Send + Sync {
    fn probe_all(&self, processes: &[ProcessIdentity]) -> Vec<LivenessStatus>;

    fn probe(&self, process: &ProcessIdentity) -> LivenessStatus {
        self.probe_all(std::slice::from_ref(process))
            .pop()
            .unwrap_or(LivenessStatus::Unknown)
    }
}

pub(crate) struct HostProcessTable;

impl ProcessTable for HostProcessTable {
    fn probe_all(&self, processes: &[ProcessIdentity]) -> Vec<LivenessStatus> {
        probe_all(processes)
    }
}

fn version_number(name: &str) -> bool {
    name.split('.').count() == 3
        && name
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn is_host(source: &str, name: &str) -> bool {
    match source {
        "codex" => name == "codex" || name.starts_with("codex-"),
        "claude-code" => matches!(name, "claude" | "claude-code") || version_number(name),
        "grok" => {
            matches!(name, "grok" | "grok-native")
                || name.strip_prefix("grok-").is_some_and(version_number)
        }
        "antigravity" => matches!(name, "antigravity" | "agy"),
        _ => false,
    }
}

#[cfg(test)]
mod host_name_tests {
    #[test]
    fn claude_code_is_known_by_its_name_or_its_installed_version() {
        for (host, name) in [
            ("antigravity", "agy"),
            ("grok", "grok-native"),
            ("grok", "grok-1.0.116"),
        ] {
            assert!(super::is_host(host, name), "{name}");
        }
        for name in ["claude", "claude-code", "2.1.332", "10.0.1"] {
            assert!(super::is_host("claude-code", name), "{name}");
        }
        for name in ["2.1", "2.1.332.4", "2..3", "v2.1.332", "node", "sh"] {
            assert!(!super::is_host("claude-code", name), "{name}");
        }
        assert!(!super::is_host("codex", "2.1.332"), "only Claude Code's");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn caller_host_skips_one_shell_wrapper_and_ignores_zombies() {
        let id = |pid: u32| super::ProcessIdentity {
            pid,
            start_token: format!("{pid:064x}"),
        };
        assert_eq!(
            super::select_caller_host("sh", false, id(10), Some((false, id(20)))),
            Some(id(20))
        );
        assert_eq!(
            super::select_caller_host("dash", false, id(10), Some((false, id(20)))),
            Some(id(20))
        );
        assert_eq!(
            super::select_caller_host("codex", false, id(10), Some((false, id(20)))),
            Some(id(10))
        );
        assert_eq!(
            super::select_caller_host("sh", false, id(10), Some((true, id(20)))),
            Some(id(10))
        );
        assert_eq!(
            super::select_caller_host("sh", true, id(10), Some((true, id(20)))),
            None
        );
    }
}

/// Only accept a recognized native host ancestor, never the short-lived hook or
/// shell itself. Ambiguous process trees remain unknown and can be attached
/// explicitly through the CLI. Other processes' arguments and environment are
/// never inspected. A test names the host it simulates in
/// `LANGSPAN_TEST_HOST_PID`, or none with an empty value, so a suite run inside
/// a real host's session does not find that host (issue #1145). `None`: no table.
pub(crate) fn host_parent(source: &str) -> Option<Option<ProcessIdentity>> {
    if let Ok(pid) = crate::text::test_setting::var("LANGSPAN_TEST_HOST_PID") {
        let Ok(pid) = pid.parse() else {
            return Some(None);
        };
        return identify(pid).ok().map(Some);
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(parent) = parent_id().and_then(|pid| sample(pid).ok())
        && !parent.zombie
        && is_host(source, &parent.name)
    {
        return Some(Some(parent.identity));
    }
    let mut above = ancestors(8, LISTING_TIMEOUT)?.0.into_iter();
    Some(above.find_map(|(process, name)| is_host(source, &name).then_some(process)))
}

/// What an agent's host sets for every command it runs.
const HOSTS: [(&str, &[&str]); 4] = [
    ("claude-code", &["CLAUDECODE", "AI_AGENT"]),
    ("codex", &["CODEX_THREAD_ID"]),
    ("antigravity", &[]),
    ("grok", &["GROK_AGENT"]),
];

pub(crate) fn markers() -> impl Iterator<Item = &'static str> {
    HOSTS.iter().flat_map(|(_, marks)| marks.iter().copied())
}

pub(crate) fn marker() -> bool {
    markers().any(|name| std::env::var_os(name).is_some())
}

pub(crate) fn is_agent(name: &str) -> bool {
    HOSTS.iter().any(|(host, _)| is_host(host, name))
}

/// Whether an agent's host is among this process's ancestors, if known.
pub(crate) fn started_by_agent() -> Option<bool> {
    if let Ok(pid) = crate::text::test_setting::var("LANGSPAN_TEST_HOST_PID") {
        return Some(!pid.is_empty());
    }
    let (above, _) = ancestors(64, LISTING_TIMEOUT)?;
    Some(above.iter().any(|(_, name)| is_agent(name)))
}

/// Whether a host's marker is set and there is no terminal, as in a process
/// that left its host. A person's program has both when an agent started it,
/// such as an editor that pushes later.
pub(crate) fn marked() -> bool {
    use std::io::IsTerminal;
    marker() && !std::io::stderr().is_terminal()
}

/// Whether what a person has to agree to must be refused: an agent started
/// this, or nobody can tell who did, as for a command that outlived its shell.
pub(crate) fn may_be_an_agents() -> bool {
    if marker() || crate::text::test_setting::var("LANGSPAN_TEST_HOST_PID").is_ok() {
        return marker() || started_by_agent() != Some(false);
    }
    ancestors(64, LISTING_TIMEOUT).is_none_or(|(above, start)| {
        let is_left = |top: Option<&(_, String)>| top.is_none_or(|(_, top)| is_shell_wrapper(top));
        above.iter().any(|(_, name)| is_agent(name)) || start == 1 && is_left(above.last())
    })
}

pub(crate) fn host_asks_the_person() -> bool {
    if let Ok(chain) = crate::text::test_setting::var("LANGSPAN_TEST_PARENTS") {
        return is_the_persons_host(chain.split(','));
    }
    let above = ancestors(64, LISTING_TIMEOUT);
    above.is_some_and(|(above, _)| is_the_persons_host(above.iter().map(|(_, name)| name.as_str())))
}

fn is_the_persons_host<'a>(above: impl Iterator<Item = &'a str>) -> bool {
    let mut above = above.map(|name| HOSTS.iter().find(|(host, _)| is_host(host, name)));
    let Some(Some((host, _))) = above.next() else {
        return false;
    };
    let is_same = |one: &Option<&(&str, &[&str])>| one.is_some_and(|(one, _)| one == host);
    let is_marked = |marks: &[&str]| marks.iter().any(|name| std::env::var_os(name).is_some());
    above.skip_while(is_same).all(|one| one.is_none())
        && !HOSTS
            .iter()
            .any(|(one, marks)| one != host && is_marked(marks))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn parent_id() -> Option<u32> {
    u32::try_from(rustix::process::getppid()?.as_raw_nonzero().get()).ok()
}

fn is_shell_wrapper(name: &str) -> bool {
    let base = name.rsplit('/').next().unwrap_or(name);
    matches!(
        base,
        "sh" | "bash" | "zsh" | "dash" | "fish" | "ksh" | "-sh" | "-bash" | "-zsh"
    )
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn select_caller_host(
    parent_name: &str,
    parent_zombie: bool,
    parent_identity: ProcessIdentity,
    grand: Option<(bool, ProcessIdentity)>,
) -> Option<ProcessIdentity> {
    if is_shell_wrapper(parent_name)
        && let Some((false, grand_identity)) = grand
    {
        return Some(grand_identity);
    }
    (!parent_zombie).then_some(parent_identity)
}

/// The ancestor process that launched this hook: the immediate parent, or its
/// parent when the hook was invoked through a one-shot shell wrapper (`sh -c`).
/// Used to tell whether a later CLI call runs under the same host process tree
/// (issue #1013). Returns `None` when the process table cannot be read.
pub(crate) fn caller_host() -> Option<ProcessIdentity> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        #[cfg(target_os = "macos")]
        let mut own = macos::own_processes(LISTING_TIMEOUT).ok()?;
        let ppid = parent_id()?;
        #[cfg(target_os = "linux")]
        let parent = linux::sample(ppid).ok()?;
        #[cfg(target_os = "macos")]
        let parent = own.remove(&ppid)?;
        let grand = if is_shell_wrapper(&parent.name) && parent.parent > 1 && parent.parent != ppid
        {
            #[cfg(target_os = "linux")]
            let sample = linux::sample(parent.parent).ok();
            #[cfg(target_os = "macos")]
            let sample = own.remove(&parent.parent);
            sample.map(|sample| (sample.zombie, sample.identity))
        } else {
            None
        };
        select_caller_host(&parent.name, parent.zombie, parent.identity, grand)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

/// This user's processes as (`pid`, `parent`, arguments joined by
/// spaces), or `None` when the whole table cannot be read: a process left
/// out would read as one that ended.
pub(crate) fn own_command_lines(timeout: Duration) -> Option<Vec<(u32, u32, String)>> {
    #[cfg(target_os = "macos")]
    {
        let uid = rustix::process::geteuid().as_raw().to_string();
        let text = macos::listing(
            "/bin/ps",
            &["-x", "-U", &uid, "-ww", "-o", "pid=,ppid=,args="],
            timeout,
        )
        .ok()?;
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                let mut rest = line.trim_start();
                let mut number = || {
                    let (field, tail) = rest.split_once(char::is_whitespace)?;
                    rest = tail.trim_start();
                    field.parse::<u32>().ok()
                };
                let (pid, parent) = (number()?, number()?);
                Some((pid, parent, rest.trim_end().to_owned()))
            })
            .collect()
    }
    #[cfg(target_os = "linux")]
    {
        let _ = timeout;
        let mut table = Vec::new();
        for entry in std::fs::read_dir("/proc").ok()?.filter_map(Result::ok) {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.parse::<u32>().ok())
            else {
                continue;
            };
            let sample = match linux::sample(pid) {
                Ok(sample) => sample,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
                    ) =>
                {
                    continue;
                }
                Err(_) => return None,
            };
            let args = match std::fs::read(format!("/proc/{pid}/cmdline")) {
                Ok(bytes) => String::from_utf8_lossy(&bytes).replace('\0', " "),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return None,
            };
            table.push((pid, sample.parent, args.trim_end().to_owned()));
        }
        Some(table)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = timeout;
        None
    }
}

/// Up to `max_depth` live ancestors of the current process, nearest first,
/// and the parent of the last one.
/// Returns `None` when the process table cannot be read (for example, a sandbox
/// that blocks `/bin/ps` on macOS).
pub(crate) fn ancestors(
    max_depth: usize,
    timeout: Duration,
) -> Option<(Vec<(ProcessIdentity, String)>, u32)> {
    #[cfg(not(target_os = "macos"))]
    let _ = timeout;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        #[cfg(target_os = "macos")]
        let mut own = macos::own_processes(timeout).ok()?;
        let mut pid = parent_id()?;
        let mut chain = Vec::new();
        let real = crate::text::test_setting::var("LANGSPAN_TEST_HOST_PID").is_err();
        for _ in 0..max_depth {
            #[cfg(target_os = "linux")]
            let sample = match linux::sample(pid) {
                Ok(sample) => sample,
                Err(_) => break,
            };
            #[cfg(target_os = "macos")]
            let Some(sample) = own.remove(&pid) else {
                break;
            };
            if !sample.zombie {
                let name = if real { sample.name } else { String::new() };
                chain.push((sample.identity, name));
            }
            let is_top = sample.parent <= 1 || sample.parent == pid;
            pid = sample.parent;
            if is_top {
                break;
            }
        }
        Some((chain, pid))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = max_depth;
        None
    }
}

#[cfg(all(test, target_os = "macos"))]
mod macos_tests {
    use super::*;

    #[test]
    fn a_listing_line_is_read_with_a_name_that_holds_spaces() {
        let sample =
            macos::parse("  4242   501   501 S    Wed Nov 25 09:12:01 2026     Google Chrome H")
                .unwrap();
        assert_eq!(sample.identity.pid, 4242);
        assert_eq!(sample.parent, 501);
        assert_eq!(sample.uid, 501);
        assert_eq!(sample.name, "Google Chrome H");
        assert!(!sample.zombie);
        assert_eq!(sample.identity.start_token.len(), 64);
        let zombie = macos::parse("7 1 501 Z+ Wed Nov 25 09:12:01 2026 sh").unwrap();
        assert!(zombie.zombie);
        for bad in [
            "",
            "4242 1 501 S Wed Nov 25 09:12:01 2026",
            "x 1 501 S Wed Nov 25 09:12:01 2026 sh",
            "0 1 501 S Wed Nov 25 09:12:01 2026 sh",
        ] {
            assert!(macos::parse(bad).is_none(), "{bad:?}");
        }
    }

    const LINE: &str = "4242 1 501 S Wed Nov 25 09:12:01 2026 sh";

    #[test]
    fn a_listing_is_complete_at_one_mib_and_refuses_one_more_byte() {
        let listing =
            |size| macos::listing("/usr/bin/head", &["-c", size, "/dev/zero"], LISTING_TIMEOUT);
        assert_eq!(listing("1048576").unwrap().as_bytes(), vec![0; 1 << 20]);
        let error = listing("1048577").unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(error.to_string(), "process listing exceeds bound");
    }

    /// A listing that fails or is killed part-way is no listing: its
    /// partial output must never read as "these processes are gone".
    #[test]
    fn a_failed_or_killed_listing_is_an_error_not_an_empty_table() {
        for script in [
            format!("printf '{LINE}\\n'; kill -9 $$"),
            format!("printf '{LINE}\\n'; exit 2"),
            format!("printf '{LINE}\\n'; exit 1"),
            "kill -9 $$".to_string(),
            "exit 2".to_string(),
        ] {
            let result = macos::listing("/bin/sh", &["-c", &script], LISTING_TIMEOUT);
            assert!(result.is_err(), "{script:?} gave {result:?}");
        }
        assert_eq!(
            macos::listing(
                "/bin/sh",
                &["-c", &format!("printf '{LINE}\\n'")],
                LISTING_TIMEOUT
            )
            .unwrap(),
            format!("{LINE}\n")
        );
        assert_eq!(
            macos::listing("/bin/sh", &["-c", "exit 1"], LISTING_TIMEOUT).unwrap(),
            ""
        );
    }

    /// The real `ps` really does exit 1 for a process that is not there,
    /// and that probe still says `exited`.
    #[test]
    fn a_listing_of_only_missing_processes_is_empty() {
        assert!(macos::samples(&[u32::MAX - 1]).unwrap().is_empty());
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn observes_a_real_process_incarnation_and_its_exit() {
        let mut child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let result = identify(child.id());
        if result.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let identity = result.unwrap();
        assert_eq!(probe(&identity), LivenessStatus::Alive);
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(probe(&identity), LivenessStatus::Exited);
    }

    #[test]
    fn a_reused_pid_is_not_the_same_process() {
        let mut identity = identify(std::process::id()).unwrap();
        identity.start_token = "0".repeat(64);
        assert_eq!(probe(&identity), LivenessStatus::Exited);
    }

    #[test]
    fn zero_is_never_a_valid_process_identity() {
        assert!(identify(0).is_err());
    }

    /// Process 1 belongs to the superuser.
    #[test]
    fn another_users_process_is_refused_and_unknown_and_a_reused_pid_exited() {
        if rustix::process::geteuid().is_root() {
            return;
        }
        let refused = identify(1).unwrap_err();
        assert!(refused.contains("another user"), "{refused}");
        let earlier = ProcessIdentity {
            pid: 1,
            start_token: "0".repeat(64),
        };
        assert_eq!(probe(&earlier), LivenessStatus::Exited);
        #[cfg(target_os = "macos")]
        let theirs = macos::samples(&[1]).unwrap().remove(&1).unwrap().identity;
        #[cfg(target_os = "linux")]
        let theirs = linux::of_anyone(1).unwrap().identity;
        assert_eq!(probe(&theirs), LivenessStatus::Unknown);
    }

    /// One listing answers for several processes, each in order.
    #[test]
    fn several_processes_are_probed_at_once() {
        let mut child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let alive = identify(child.id());
        child.kill().unwrap();
        child.wait().unwrap();
        let gone = alive.unwrap();
        let mine = identify(std::process::id()).unwrap();
        assert_eq!(
            probe_all(&[mine, gone]),
            vec![LivenessStatus::Alive, LivenessStatus::Exited]
        );
        assert!(probe_all(&[]).is_empty());
    }
}
