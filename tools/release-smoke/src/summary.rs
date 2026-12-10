use crate::report::{Status, Step, TOTAL};
use std::fmt::Write as _;

pub const UNAVAILABLE: &str = "unavailable";
pub const SMOKE_SUITES: &[(&str, &str)] = &[
    ("packaged", "Packaged-binary smoke"),
    ("upgrade", "Upgrade smoke"),
    ("upgrade-npm-latest", "Upgrade from `langspan@latest`"),
];
pub const PERF_METRICS: &[&str] = &["startup", "gate-checks", "replay"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Perf {
    pub metric: String,
    pub measured_ms: u128,
    pub ceiling_ms: Option<u128>,
    pub enforced: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateChart {
    Changed,
    Unchanged,
}

#[derive(Default)]
pub struct Inputs {
    pub target_sha: Option<String>,
    pub previous_sha: Option<String>,
    pub checksums: Vec<(String, String)>,
    pub smoke: Vec<Step>,
    pub perf: Vec<Perf>,
    pub state_chart: Option<StateChart>,
    pub flake_rate: Option<String>,
    pub reverts: Option<u64>,
}

pub fn state_chart(word: &str) -> Result<StateChart, String> {
    match word {
        "changed" => Ok(StateChart::Changed),
        "unchanged" => Ok(StateChart::Unchanged),
        _ => Err(format!(
            "--stateright takes changed or unchanged, not {word:?}; leave it out when the diff did not run"
        )),
    }
}

pub fn sha(text: &str, flag: &str) -> Result<String, String> {
    let ok = (7..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit());
    if ok {
        Ok(text.to_ascii_lowercase())
    } else {
        Err(format!(
            "{flag} takes a hexadecimal commit SHA of 7 to 64 digits, not {text:?}"
        ))
    }
}

pub fn checksums(sums: &str) -> Result<Vec<(String, String)>, String> {
    let mut rows = Vec::new();
    for (index, line) in sums.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let parsed = line.split_once(' ').and_then(|(digest, rest)| {
            let name = rest.trim_start_matches([' ', '*']);
            (digest.len() == 64
                && digest.bytes().all(|b| b.is_ascii_hexdigit())
                && !name.is_empty())
            .then(|| (digest.to_ascii_lowercase(), name.to_owned()))
        });
        rows.push(parsed.ok_or_else(|| {
            format!(
                "checksum line {} is not `SHA256  NAME` as sha256sum prints it: {line:?}",
                index + 1
            )
        })?);
    }
    Ok(rows)
}

pub fn perf(text: &str) -> Result<Vec<Perf>, String> {
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let number = index + 1;
        let fields: Vec<&str> = line.split('\t').collect();
        let [metric, measured, ceiling, mode] = fields[..] else {
            return Err(format!(
                "perf line {number} has {} tab-separated fields; it needs 4: metric, measured ms, ceiling ms or -, enforced|record-only",
                fields.len()
            ));
        };
        let measured_ms = measured.parse().map_err(|_| {
            format!("perf line {number}: measured {measured:?} is not whole milliseconds")
        })?;
        let ceiling_ms = match ceiling {
            "-" => None,
            value => Some(value.parse().map_err(|_| {
                format!("perf line {number}: ceiling {value:?} is not whole milliseconds or -")
            })?),
        };
        let enforced = match mode {
            "enforced" => true,
            "record-only" => false,
            _ => {
                return Err(format!(
                    "perf line {number}: mode {mode:?} is not enforced or record-only"
                ));
            }
        };
        if enforced && ceiling_ms.is_none() {
            return Err(format!(
                "perf line {number}: an enforced metric needs a ceiling"
            ));
        }
        rows.push(Perf {
            metric: metric.to_owned(),
            measured_ms,
            ceiling_ms,
            enforced,
        });
    }
    Ok(rows)
}

pub fn duration(millis: u128) -> String {
    if millis < 1000 {
        format!("{millis} ms")
    } else {
        format!("{}.{} s", millis / 1000, millis % 1000 / 100)
    }
}

fn clipped(text: &str) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(160).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn smoke_line(steps: &[Step], suite: &str) -> String {
    let mine: Vec<&Step> = steps.iter().filter(|step| step.suite == suite).collect();
    let Some(total) = mine.iter().rev().find(|step| step.step == TOTAL) else {
        return UNAVAILABLE.into();
    };
    let took = duration(total.millis);
    match total.status {
        Status::Pass => format!("pass in {took}"),
        Status::Skip => format!("skipped: {}", clipped(&total.detail)),
        Status::Fail => match mine
            .iter()
            .find(|step| step.step != TOTAL && step.status == Status::Fail)
        {
            Some(failed) => format!(
                "**fail** in {took} at `{}`: {}",
                failed.step,
                clipped(&failed.detail)
            ),
            None => format!("**fail** in {took}: {}", clipped(&total.detail)),
        },
    }
}

fn perf_entry(row: &Perf) -> String {
    let measured = duration(row.measured_ms);
    match (row.ceiling_ms, row.enforced) {
        (Some(ceiling), true) if row.measured_ms > ceiling => {
            format!("{measured}, **over** its {} ceiling", duration(ceiling))
        }
        (Some(ceiling), true) => format!("{measured} of {} ceiling", duration(ceiling)),
        (Some(ceiling), false) => {
            format!(
                "{measured} (record only; proposed ceiling {})",
                duration(ceiling)
            )
        }
        (None, _) => format!("{measured} (record only; no ceiling yet)"),
    }
}

pub fn render(inputs: &Inputs) -> String {
    let mut out = String::from("### Verification summary\n\n");
    let target = inputs.target_sha.as_deref();
    let range = match (inputs.previous_sha.as_deref(), target) {
        (Some(previous), Some(target)) => format!("`{previous}..{target}`"),
        (None, Some(_)) => "unavailable (no previous `@next` cut)".into(),
        _ => UNAVAILABLE.into(),
    };
    let _ = writeln!(
        out,
        "- **Target:** {}",
        target.map_or(UNAVAILABLE.into(), |sha| format!("`{sha}`"))
    );
    let _ = writeln!(out, "- **Commit range:** {range}");
    if inputs.checksums.is_empty() {
        let _ = writeln!(out, "- **Artifacts (SHA-256):** {UNAVAILABLE}");
    } else {
        let _ = writeln!(out, "- **Artifacts (SHA-256):**");
        for (digest, name) in &inputs.checksums {
            let _ = writeln!(out, "  - `{digest}` {name}");
        }
    }
    for (suite, label) in SMOKE_SUITES {
        let _ = writeln!(out, "- **{label}:** {}", smoke_line(&inputs.smoke, suite));
    }
    let mut metrics: Vec<String> = PERF_METRICS.iter().map(|m| (*m).to_owned()).collect();
    for row in &inputs.perf {
        if !metrics.contains(&row.metric) {
            metrics.push(row.metric.clone());
        }
    }
    let perf: Vec<String> = metrics
        .iter()
        .map(|metric| {
            let shown = inputs
                .perf
                .iter()
                .find(|row| &row.metric == metric)
                .map_or(UNAVAILABLE.into(), perf_entry);
            format!("`{metric}` {shown}")
        })
        .collect();
    let _ = writeln!(out, "- **Perf ratchets:** {}", perf.join("; "));
    let chart = match inputs.state_chart {
        Some(StateChart::Changed) => "changed",
        Some(StateChart::Unchanged) => "unchanged",
        None => UNAVAILABLE,
    };
    let _ = writeln!(out, "- **State chart (stateright) diff:** {chart}");
    let _ = writeln!(
        out,
        "- **`ledger-nightly` flake rate:** {}",
        inputs.flake_rate.as_deref().unwrap_or(UNAVAILABLE)
    );
    let _ = writeln!(
        out,
        "- **`trunk` reverts, last 7 days:** {}",
        inputs
            .reverts
            .map_or(UNAVAILABLE.into(), |count| count.to_string())
    );
    out
}
