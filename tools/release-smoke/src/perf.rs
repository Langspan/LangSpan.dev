use crate::packaged::{QUICK, copy, write};
use crate::sandbox::Sandbox;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const METRICS: &[&str] = &["startup", "gate-checks", "replay"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ceiling {
    pub metric: String,
    pub ceiling_ms: Option<u128>,
    pub enforced: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Perf {
    pub metric: String,
    pub measured_ms: u128,
    pub ceiling_ms: Option<u128>,
    pub enforced: bool,
}

/// `Wall` records each run's real elapsed time. `Fixed` records every timed run
/// as the given duration so a test decides what was measured. Commands still run and must succeed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock {
    Wall,
    Fixed(Duration),
}

impl Clock {
    fn read(self, elapsed: Duration) -> Duration {
        match self {
            Self::Wall => elapsed,
            Self::Fixed(duration) => duration,
        }
    }
}

pub struct Options {
    pub candidate: PathBuf,
    pub gate_checks: Option<PathBuf>,
    pub fixture: PathBuf,
    pub ceilings: PathBuf,
    pub runs: usize,
    pub clock: Clock,
}

pub struct Measured {
    pub rows: Vec<Perf>,
    pub notes: Vec<String>,
    pub over: Vec<String>,
}

pub fn default_ceilings() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("perf-ceilings.tsv")
}

pub fn ceilings(text: &str) -> Result<Vec<Ceiling>, String> {
    let mut rows: Vec<Ceiling> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let number = index + 1;
        let fields: Vec<&str> = line.split('\t').collect();
        let [metric, ceiling, mode] = fields[..] else {
            return Err(format!(
                "ceilings line {number} has {} tab-separated fields; it needs 3: metric, ceiling ms or -, enforced|record-only",
                fields.len()
            ));
        };
        if !METRICS.contains(&metric) {
            return Err(format!(
                "ceilings line {number}: {metric:?} is not one of {}",
                METRICS.join(", ")
            ));
        }
        if rows.iter().any(|row| row.metric == metric) {
            return Err(format!("ceilings line {number}: {metric} is listed twice"));
        }
        let ceiling_ms = match ceiling {
            "-" => None,
            value => Some(value.parse().map_err(|_| {
                format!("ceilings line {number}: {value:?} is not whole milliseconds or -")
            })?),
        };
        let enforced = match mode {
            "enforced" => true,
            "record-only" => false,
            _ => {
                return Err(format!(
                    "ceilings line {number}: mode {mode:?} is not enforced or record-only"
                ));
            }
        };
        if enforced && ceiling_ms.is_none() {
            return Err(format!(
                "ceilings line {number}: {metric} is enforced but has no ceiling"
            ));
        }
        rows.push(Ceiling {
            metric: metric.to_owned(),
            ceiling_ms,
            enforced,
        });
    }
    Ok(rows)
}

pub fn render(rows: &[Perf]) -> String {
    let mut out = String::new();
    for row in rows {
        let ceiling = row
            .ceiling_ms
            .map_or("-".to_owned(), |ceiling| ceiling.to_string());
        let mode = if row.enforced {
            "enforced"
        } else {
            "record-only"
        };
        let _ = writeln!(
            out,
            "{}\t{}\t{ceiling}\t{mode}",
            row.metric, row.measured_ms
        );
    }
    out
}

pub fn judge(metric: &str, samples: &[Duration], ceilings: &[Ceiling]) -> Perf {
    let mut millis: Vec<u128> = samples.iter().map(Duration::as_millis).collect();
    millis.sort_unstable();
    let ceiling = ceilings.iter().find(|row| row.metric == metric);
    Perf {
        metric: metric.to_owned(),
        measured_ms: millis.get(millis.len() / 2).copied().unwrap_or_default(),
        ceiling_ms: ceiling.and_then(|row| row.ceiling_ms),
        enforced: ceiling.is_some_and(|row| row.enforced),
    }
}

pub fn over(row: &Perf) -> Option<String> {
    let ceiling = row.ceiling_ms?;
    (row.enforced && row.measured_ms > ceiling).then(|| {
        format!(
            "{} took {} ms (median), over its enforced ceiling of {ceiling} ms",
            row.metric, row.measured_ms
        )
    })
}

fn module(index: usize) -> String {
    let mut text = String::new();
    for function in 0..8 {
        let _ = write!(
            text,
            "pub(crate) fn value_{index}_{function}(input: u64) -> u64 {{\n    let doubled = input.wrapping_mul({});\n    doubled.rotate_left({})\n}}\n\n",
            function + 2,
            (index + function) % 31 + 1
        );
    }
    text
}

pub fn gate_fixture(sandbox: &Sandbox, root: &Path) -> Result<(), String> {
    fs::create_dir_all(root.join("src")).map_err(|error| format!("create fixture: {error}"))?;
    fs::create_dir_all(root.join("tests")).map_err(|error| format!("create fixture: {error}"))?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"perf-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    let mut main = String::new();
    for index in 0..64 {
        let _ = writeln!(main, "mod m{index};");
        write(&root.join(format!("src/m{index}.rs")), &module(index))?;
    }
    main.push_str("\nfn main() {\n    std::process::exit((m0::value_0_0(1) % 2) as i32);\n}\n");
    write(&root.join("src/main.rs"), &main)?;
    for index in 0..16 {
        write(
            &root.join(format!("tests/t{index}.rs")),
            &format!(
                "#[test]\nfn adds_{index}() {{\n    assert_eq!({index} + 1, {});\n}}\n",
                index + 1
            ),
        )?;
    }
    sandbox.git(
        &sandbox.base,
        &["init", "-q", "-b", "trunk", &root.to_string_lossy()],
    )?;
    sandbox.git(root, &["add", "."])?;
    sandbox.git(root, &["commit", "-q", "-m", "perf fixture"])?;
    Ok(())
}

fn samples(
    sandbox: &Sandbox,
    runs: usize,
    clock: Clock,
    mut make: impl FnMut() -> std::process::Command,
) -> Result<(Duration, Vec<Duration>), String> {
    let first = clock.read(sandbox.ok(&mut make(), QUICK)?.elapsed);
    let mut rest = Vec::with_capacity(runs);
    for _ in 0..runs {
        rest.push(clock.read(sandbox.ok(&mut make(), QUICK)?.elapsed));
    }
    Ok((first, rest))
}

pub fn measure(options: &Options) -> Result<Measured, String> {
    let limits = ceilings(
        &fs::read_to_string(&options.ceilings)
            .map_err(|error| format!("read {}: {error}", options.ceilings.display()))?,
    )
    .map_err(|error| format!("{}: {error}", options.ceilings.display()))?;
    let sandbox = Sandbox::new("perf", &[])?;
    let result = (|| {
        let mut measured = Measured {
            rows: Vec::new(),
            notes: Vec::new(),
            over: Vec::new(),
        };
        let bin = sandbox.base.join("bin");
        fs::create_dir_all(&bin).map_err(|error| format!("create {}: {error}", bin.display()))?;
        let langspan = bin.join("langspan");
        copy(&options.candidate, &langspan)?;
        let (first, runs) = samples(&sandbox, options.runs, options.clock, || {
            let mut command = sandbox.command(&langspan, &sandbox.home);
            command.arg("--version");
            command
        })?;
        measured.notes.push(format!(
            "startup: the first run of the freshly copied binary took {} ms and is not counted",
            first.as_millis()
        ));
        measured.rows.push(judge("startup", &runs, &limits));
        match &options.gate_checks {
            Some(gate_checks) => {
                let root = sandbox.base.join("gate-fixture");
                gate_fixture(&sandbox, &root)?;
                let (_, runs) = samples(&sandbox, options.runs, options.clock, || {
                    let mut command = sandbox.command(gate_checks, &root);
                    command.args(["ratchets", "--check", "."]);
                    command
                })?;
                measured.rows.push(judge("gate-checks", &runs, &limits));
            }
            None => measured.notes.push(
                "gate-checks: not measured; pass --gate-checks with a built gate-checks binary"
                    .into(),
            ),
        }
        crate::upgrade::unpack_store(&sandbox, &options.fixture)?;
        let (_, runs) = samples(&sandbox, options.runs, options.clock, || {
            let mut command = sandbox.command(&langspan, &sandbox.home);
            command.arg("replay");
            command
        })?;
        measured.rows.push(judge("replay", &runs, &limits));
        measured.over = measured.rows.iter().filter_map(over).collect();
        Ok(measured)
    })();
    let _ = fs::remove_dir_all(&sandbox.base);
    result
}
