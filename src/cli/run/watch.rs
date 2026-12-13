use std::{collections::BTreeMap, path::Path};

pub(super) fn run(
    state_dir: &Path,
    options: &mut BTreeMap<String, String>,
) -> Result<u8, langspan::Error> {
    if options.remove("--ndjson").is_none() {
        return Err("Use langspan watch --ndjson.".into());
    }
    let root = options.remove("--root");
    let limit = crate::flags::number(options, "--max-lines", u64::MAX)?;
    langspan::cli::options::no_unused_options(options)?;
    langspan::person::watch::watch(
        state_dir,
        root.as_deref(),
        limit,
        &mut std::io::stdout().lock(),
    )
}
