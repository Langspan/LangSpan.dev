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
