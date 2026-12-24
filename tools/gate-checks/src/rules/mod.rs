pub mod comments;
pub mod common;
pub mod exec_modes;
pub mod files;
pub mod registries;
pub mod restricted;
pub mod simple;
pub mod stderr_json;
pub mod suppressions;
pub mod test_waits;

use crate::ws::Workspace;
use common::Outcome;

pub fn run_all(ws: &Workspace) -> Outcome {
    let root = ws.root.as_str();
    let results = [
        simple::src_top_level(ws)?,
        simple::lib_aliases(ws)?,
        simple::scripts_owners(root)?,
        restricted::check(ws)?,
        exec_modes::check(root)?,
        simple::wall_clock(ws)?,
        simple::stdout(ws)?,
        stderr_json::check(ws)?,
        simple::network(ws)?,
        simple::ceilings(ws)?,
        suppressions::check(ws)?,
        comments::check(root)?,
        registries::check(root)?,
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

pub const TIGHTEN: [(&str, Tighten); 15] = [
    (simple::SRC_TOP_LEVEL, simple::tighten_src_top_level),
    (simple::LIB_ALIASES, simple::tighten_lib_aliases),
    (simple::SCRIPTS_OWNERS, simple::tighten_scripts_owners),
    (restricted::RESTRICTED, restricted::tighten),
    (exec_modes::TEST_EXEC_MODES, exec_modes::tighten_exec_modes),
    (exec_modes::TEST_BIN_WRITES, exec_modes::tighten_bin_writes),
    (simple::WALL_CLOCK, simple::tighten_wall_clock),
    (simple::STDOUT, simple::tighten_stdout),
    (simple::STRING_ERRORS, tighten_string_errors),
    (simple::STR_IDS, tighten_str_ids),
    (suppressions::SUPPRESSIONS, suppressions::tighten),
    (comments::COMMENTS, comments::tighten),
    (registries::REGISTRIES, registries::tighten),
    (files::FILE_CEILINGS, files::tighten),
    (test_waits::TEST_WAITS, test_waits::tighten),
];

fn tighten_string_errors(root: &str) -> Result<(), String> {
    simple::tighten_ceiling(root, simple::STRING_ERRORS)
}

fn tighten_str_ids(root: &str) -> Result<(), String> {
    simple::tighten_ceiling(root, simple::STR_IDS)
}
