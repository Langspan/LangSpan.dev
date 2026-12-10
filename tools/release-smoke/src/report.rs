use std::fmt::Write as _;

pub const TOTAL: &str = "total";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Pass,
    Fail,
    Skip,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Pass => "pass",
            Status::Fail => "fail",
            Status::Skip => "skip",
        }
    }

    fn parse(word: &str) -> Option<Self> {
        match word {
            "pass" => Some(Status::Pass),
            "fail" => Some(Status::Fail),
            "skip" => Some(Status::Skip),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub suite: String,
    pub step: String,
    pub status: Status,
    pub millis: u128,
    pub detail: String,
}

fn one_line(text: &str) -> String {
    text.split(['\t', '\n', '\r'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn render(steps: &[Step]) -> String {
    let mut out = String::new();
    for step in steps {
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}",
            one_line(&step.suite),
            one_line(&step.step),
            step.status.word(),
            step.millis,
            one_line(&step.detail)
        );
    }
    out
}

pub fn parse(text: &str) -> Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let number = index + 1;
        let fields: Vec<&str> = line.splitn(5, '\t').collect();
        let [suite, step, status, millis, detail] = fields[..] else {
            return Err(format!(
                "line {number} has {} tab-separated fields; a smoke report line has 5: suite, step, pass|fail|skip, milliseconds, detail",
                fields.len()
            ));
        };
        let status = Status::parse(status)
            .ok_or_else(|| format!("line {number}: status {status:?} is not pass, fail or skip"))?;
        let millis = millis.parse().map_err(|_| {
            format!("line {number}: duration {millis:?} is not a whole number of milliseconds")
        })?;
        steps.push(Step {
            suite: suite.to_owned(),
            step: step.to_owned(),
            status,
            millis,
            detail: detail.to_owned(),
        });
    }
    Ok(steps)
}
