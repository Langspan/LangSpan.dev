use std::collections::BTreeMap;

pub(crate) fn report(
    kind: &str,
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, langspan::Error> {
    let now_s = i64::try_from(langspan::store::wall_now_ms() / 1000)?;
    print!("{}", langspan::cli::report(kind, options, json, now_s)?);
    Ok(0)
}
