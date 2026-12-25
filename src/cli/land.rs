use std::collections::BTreeMap;

pub(crate) fn land_commits(
    state_dir: &std::path::Path,
    commits: &[&str],
    options: &mut BTreeMap<String, String>,
    json: bool,
) -> Result<u8, crate::Error> {
    let root = match options.remove("--root") {
        Some(root) => std::path::PathBuf::from(root),
        None => std::env::current_dir()?,
    };
    let commits: Vec<String> = commits.iter().map(|commit| (*commit).to_owned()).collect();
    let mut said = Vec::new();
    let mut say = |text: String| match json {
        true => said.push(text),
        false => println!("{text}"),
    };
    let landed = crate::checks::landing::land_commits(state_dir, &root, &commits, &mut say)?;
    if json {
        println!("{}", serde_json::json!({ "landed": landed, "said": said }));
    }
    Ok(u8::from(!landed))
}
