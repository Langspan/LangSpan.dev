pub mod bin_writes;
pub mod comments;
pub mod common;
pub mod files;
pub mod restricted;
pub mod simple;
pub mod suppressions;
pub mod test_waits;

use crate::ws::Workspace;
use common::Outcome;

pub fn run_all(ws: &Workspace) -> Outcome {
    let root = ws.root.as_str();
    let results = [
        restricted::check(ws)?,
        bin_writes::check(root)?,
        simple::wall_clock(ws)?,
        simple::stdout(ws)?,
        simple::network(ws)?,
        simple::ceilings(ws)?,
        suppressions::check(ws)?,
        comments::check(root)?,
        files::check(root)?,
        test_waits::check(root)?,
    ];
    let (mut failures, mut improvements) = (Vec::new(), Vec::new());
    for (f, i) in results {
        failures.extend(f);
        improvements.extend(i);
    }
    Ok((failures, improvements))
}

type Tighten = fn(&str) -> Result<(), String>;

pub const TIGHTEN: [(&str, Tighten); 9] = [
    (restricted::RESTRICTED, restricted::tighten),
    (bin_writes::TEST_BIN_WRITES, bin_writes::tighten),
    (simple::WALL_CLOCK, simple::tighten_wall_clock),
    (simple::STDOUT, simple::tighten_stdout),
    (simple::STRING_ERRORS, simple::tighten_string_errors),
    (suppressions::SUPPRESSIONS, suppressions::tighten),
    (comments::COMMENTS, comments::tighten),
    (files::FILE_CEILINGS, files::tighten),
    (test_waits::TEST_WAITS, test_waits::tighten),
];
