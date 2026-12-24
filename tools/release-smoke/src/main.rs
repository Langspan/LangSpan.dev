use release_smoke::{report, summary};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
Usage:
  release-smoke packaged --binary FILE [--source DIR] [--report FILE] [--keep]
  release-smoke packaged --release-dir DIR [--npm-tarball FILE] [--source DIR] [--report FILE] [--keep]
  release-smoke summary [--target-sha SHA] [--previous-sha SHA] [--checksums SHA256SUMS]
                        [--smoke REPORT]... [--perf FILE] [--stateright changed|unchanged]
                        [--flake-rate TEXT] [--reverts N]
  release-smoke upgrade --binary FILE [--fixture DIR] [--report FILE] [--keep]
  release-smoke upgrade --binary FILE --from-npm-latest [--npm-registry URL] [--report FILE] [--keep]
  release-smoke perf --binary FILE [--gate-checks FILE] [--fixture DIR] [--ceilings FILE]
                     [--runs N] [--out FILE]
  release-smoke golden --binary RELEASED --out DIR

packaged installs the candidate the way the npm package does, into a fresh HOME
with a scrubbed environment, and runs --version, the coordinator, doctor, a
repository with a landing policy, a gated land onto a local bare remote and
replay. --binary packs FILE as a release archive and the npm package around it;
--release-dir takes a release's SHA256SUMS and archives as the release workflow
builds them. --source is the LangSpan checkout that holds packaging/npm
(default: the checkout this tool was built from). --report writes one line per
step: suite, step, pass|fail|skip, milliseconds, detail. --keep keeps the
scratch directory, which a failed run always keeps.

summary prints the compact verification block for a pre-release from those
reports. Every input is optional; a missing one reads \"unavailable\".

upgrade restores a golden store an earlier release wrote (default:
fixtures/golden-0.70.0) and runs events verify, replay, the coordinator, doctor
and replay on it with the candidate. --from-npm-latest instead installs
langspan@latest from npm, records state with it and runs the candidate on that;
without the registry it reports skip and exits 0.

perf prints the median of --runs (default 5) timings of --version, gate-checks
ratchets --check on a fixed repository, and replay on the golden store, each
against perf-ceilings.tsv. It fails only on an enforced ceiling.

golden records a store with a released binary and writes it as a fixture.
";

struct Flags {
    values: Vec<(String, String)>,
    switches: Vec<String>,
}

impl Flags {
    fn parse(args: &[String], switches: &[&str], valued: &[&str]) -> Result<Self, String> {
        let mut flags = Flags {
            values: Vec::new(),
            switches: Vec::new(),
        };
        let mut rest = args.iter();
        while let Some(arg) = rest.next() {
            if switches.contains(&arg.as_str()) {
                flags.switches.push(arg.clone());
            } else if valued.contains(&arg.as_str()) {
                let value = rest.next().ok_or_else(|| format!("{arg} needs a value"))?;
                flags.values.push((arg.clone(), value.clone()));
            } else {
                return Err(format!("unknown argument {arg:?}"));
            }
        }
        Ok(flags)
    }

    fn all(&self, name: &str) -> Vec<&str> {
        self.values
            .iter()
            .filter(|(flag, _)| flag == name)
            .map(|(_, value)| value.as_str())
            .collect()
    }

    fn one(&self, name: &str) -> Result<Option<&str>, String> {
        match self.all(name)[..] {
            [] => Ok(None),
            [value] => Ok(Some(value)),
            _ => Err(format!("{name} may be given once")),
        }
    }

    fn has(&self, name: &str) -> bool {
        self.switches.iter().any(|flag| flag == name)
    }
}

fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|error| format!("read {path}: {error}"))
}

fn summary(args: &[String]) -> Result<ExitCode, String> {
    let flags = Flags::parse(
        args,
        &[],
        &[
            "--target-sha",
            "--previous-sha",
            "--checksums",
            "--smoke",
            "--perf",
            "--stateright",
            "--flake-rate",
            "--reverts",
        ],
    )?;
    let mut inputs = summary::Inputs {
        target_sha: flags
            .one("--target-sha")?
            .map(|sha| summary::sha(sha, "--target-sha"))
            .transpose()?,
        previous_sha: flags
            .one("--previous-sha")?
            .map(|sha| summary::sha(sha, "--previous-sha"))
            .transpose()?,
        state_chart: flags
            .one("--stateright")?
            .map(summary::state_chart)
            .transpose()?,
        flake_rate: flags.one("--flake-rate")?.map(str::to_owned),
        reverts: flags
            .one("--reverts")?
            .map(|count| {
                count
                    .parse()
                    .map_err(|_| format!("--reverts takes a whole number, not {count:?}"))
            })
            .transpose()?,
        ..summary::Inputs::default()
    };
    if let Some(path) = flags.one("--checksums")? {
        inputs.checksums = summary::checksums(&read(path)?).map_err(|e| format!("{path}: {e}"))?;
    }
    for path in flags.all("--smoke") {
        inputs
            .smoke
            .extend(report::parse(&read(path)?).map_err(|e| format!("{path}: {e}"))?);
    }
    if let Some(path) = flags.one("--perf")? {
        inputs.perf = summary::perf(&read(path)?).map_err(|e| format!("{path}: {e}"))?;
    }
    print!("{}", summary::render(&inputs));
    Ok(ExitCode::SUCCESS)
}

#[cfg(unix)]
fn packaged(args: &[String]) -> Result<ExitCode, String> {
    use release_smoke::packaged::{self, Candidate, Options};
    let flags = Flags::parse(
        args,
        &["--keep"],
        &[
            "--binary",
            "--release-dir",
            "--npm-tarball",
            "--source",
            "--report",
        ],
    )?;
    let absolute =
        |path: &str| std::path::absolute(path).map_err(|error| format!("resolve {path}: {error}"));
    let candidate = match (
        flags.one("--binary")?,
        flags.one("--release-dir")?,
        flags.one("--npm-tarball")?,
    ) {
        (Some(binary), None, None) => Candidate::Binary(absolute(binary)?),
        (None, Some(dir), tarball) => Candidate::Release {
            dir: absolute(dir)?,
            tarball: tarball.map(absolute).transpose()?,
        },
        (Some(_), _, Some(_)) => {
            return Err(
                "--npm-tarball needs --release-dir: the tarball pins that release's archives"
                    .into(),
            );
        }
        _ => return Err("give exactly one of --binary FILE or --release-dir DIR".into()),
    };
    let source = match flags.one("--source")? {
        Some(dir) => absolute(dir)?,
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."),
    };
    let outcome = packaged::run(&Options {
        candidate,
        source,
        keep: flags.has("--keep"),
    });
    let lines = report::render(&outcome.steps);
    print!("{lines}");
    if let Some(path) = flags.one("--report")? {
        std::fs::write(path, &lines).map_err(|error| format!("write {path}: {error}"))?;
    }
    match outcome.error {
        None => Ok(ExitCode::SUCCESS),
        Some(error) => {
            eprintln!(
                "release-smoke packaged: FAILED: {error}\nScratch directory kept for inspection: {}",
                outcome.base.display()
            );
            Ok(ExitCode::from(1))
        }
    }
}

#[cfg(unix)]
fn emit(
    command: &str,
    outcome: release_smoke::packaged::Outcome,
    report_path: Option<&str>,
) -> Result<ExitCode, String> {
    let lines = report::render(&outcome.steps);
    print!("{lines}");
    if let Some(path) = report_path {
        std::fs::write(path, &lines).map_err(|error| format!("write {path}: {error}"))?;
    }
    match outcome.error {
        None => Ok(ExitCode::SUCCESS),
        Some(error) => {
            eprintln!(
                "release-smoke {command}: FAILED: {error}\nScratch directory kept for inspection: {}",
                outcome.base.display()
            );
            Ok(ExitCode::from(1))
        }
    }
}

#[cfg(unix)]
fn absolute(path: &str) -> Result<PathBuf, String> {
    std::path::absolute(path).map_err(|error| format!("resolve {path}: {error}"))
}

#[cfg(unix)]
fn golden(args: &[String]) -> Result<ExitCode, String> {
    let flags = Flags::parse(args, &[], &["--binary", "--out"])?;
    let binary = flags
        .one("--binary")?
        .ok_or("golden needs --binary RELEASED")?;
    let out = flags.one("--out")?.ok_or("golden needs --out DIR")?;
    let outcome = release_smoke::upgrade::golden(&absolute(binary)?, &absolute(out)?);
    emit("golden", outcome, None)
}

#[cfg(unix)]
fn upgrade(args: &[String]) -> Result<ExitCode, String> {
    use release_smoke::upgrade::{self, Options};
    let flags = Flags::parse(
        args,
        &["--keep", "--from-npm-latest"],
        &["--binary", "--fixture", "--report", "--npm-registry"],
    )?;
    if flags.one("--npm-registry")?.is_some() && !flags.has("--from-npm-latest") {
        return Err("--npm-registry applies only with --from-npm-latest".into());
    }
    let options = Options {
        npm_registry: flags.one("--npm-registry")?.map(str::to_owned),
        candidate: absolute(
            flags
                .one("--binary")?
                .ok_or("upgrade needs --binary CANDIDATE")?,
        )?,
        fixture: match flags.one("--fixture")? {
            Some(dir) => absolute(dir)?,
            None => upgrade::default_fixture(),
        },
        from_npm_latest: flags.has("--from-npm-latest"),
        keep: flags.has("--keep"),
    };
    let outcome = if options.from_npm_latest {
        upgrade::run_from_npm_latest(&options)
    } else {
        upgrade::run(&options)
    };
    emit("upgrade", outcome, flags.one("--report")?)
}

#[cfg(unix)]
fn perf(args: &[String]) -> Result<ExitCode, String> {
    use release_smoke::perf::{self, Options};
    let flags = Flags::parse(
        args,
        &[],
        &[
            "--binary",
            "--gate-checks",
            "--fixture",
            "--ceilings",
            "--runs",
            "--out",
        ],
    )?;
    let runs = match flags.one("--runs")? {
        Some(count) => count
            .parse()
            .ok()
            .filter(|count| (1..=100).contains(count))
            .ok_or_else(|| format!("--runs takes a whole number from 1 to 100, not {count:?}"))?,
        None => 5,
    };
    let measured = perf::measure(&Options {
        candidate: absolute(
            flags
                .one("--binary")?
                .ok_or("perf needs --binary CANDIDATE")?,
        )?,
        gate_checks: flags.one("--gate-checks")?.map(absolute).transpose()?,
        fixture: match flags.one("--fixture")? {
            Some(dir) => absolute(dir)?,
            None => release_smoke::upgrade::default_fixture(),
        },
        ceilings: match flags.one("--ceilings")? {
            Some(file) => absolute(file)?,
            None => perf::default_ceilings(),
        },
        runs,
        clock: perf::Clock::Wall,
    })?;
    let lines = perf::render(&measured.rows);
    print!("{lines}");
    for note in &measured.notes {
        eprintln!("release-smoke perf: {note}");
    }
    if let Some(path) = flags.one("--out")? {
        std::fs::write(path, &lines).map_err(|error| format!("write {path}: {error}"))?;
    }
    if measured.over.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    for over in &measured.over {
        eprintln!("release-smoke perf: FAILED: {over}");
    }
    Ok(ExitCode::from(1))
}

#[cfg(not(unix))]
fn golden(_: &[String]) -> Result<ExitCode, String> {
    Err("golden runs on macOS and Linux".into())
}

#[cfg(not(unix))]
fn upgrade(_: &[String]) -> Result<ExitCode, String> {
    Err("the upgrade smoke test runs on macOS and Linux".into())
}

#[cfg(not(unix))]
fn perf(_: &[String]) -> Result<ExitCode, String> {
    Err(
        "perf runs on macOS and Linux for now; Windows needs a port of the bounded process runner"
            .into(),
    )
}

#[cfg(not(unix))]
fn packaged(_: &[String]) -> Result<ExitCode, String> {
    Err(
        "the npm package installs only on macOS and Linux, so the packaged smoke test runs there"
            .into(),
    )
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("packaged") => packaged(&args[1..]),
        Some("summary") => summary(&args[1..]),
        Some("golden") => golden(&args[1..]),
        Some("upgrade") => upgrade(&args[1..]),
        Some("perf") => perf(&args[1..]),
        Some("--help" | "-h") => {
            print!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        _ => Err(format!("name a command\n{USAGE}")),
    };
    result.unwrap_or_else(|error| {
        eprintln!("release-smoke: {error}");
        ExitCode::from(2)
    })
}
