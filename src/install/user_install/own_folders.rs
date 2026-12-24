use serde_json::{Value, json};
use std::path::Path;

const PERMISSIONS: &str = "permissions";
const MORE: &str = "additionalDirectories";

pub(crate) fn plan(
    settings: &mut Value,
    (state_dir, allowed, with_landing): (&Path, bool, bool),
) -> Result<(), crate::Error> {
    if allowed && !with_landing {
        return Ok(());
    }
    let folders = state_dir.join("folders");
    let folders = folders.to_str().ok_or("the state folder is not UTF-8")?;
    let all = settings.as_object_mut().ok_or("not a JSON object")?;
    if !allowed && !all.contains_key(PERMISSIONS) {
        return Ok(());
    }
    let permissions = all.entry(PERMISSIONS).or_insert_with(|| json!({}));
    let permissions = permissions.as_object_mut();
    let permissions = permissions.ok_or("`permissions` is not a JSON object")?;
    if !allowed && !permissions.contains_key(MORE) {
        return Ok(());
    }
    let more = permissions.entry(MORE).or_insert_with(|| json!([]));
    let more = more.as_array_mut();
    let more = more.ok_or("`permissions.additionalDirectories` is not a list")?;
    let known = more.iter().position(|one| one == folders);
    match known {
        None if allowed => more.push(folders.into()),
        Some(at) if !allowed => {
            more.remove(at);
            if more.is_empty() {
                permissions.shift_remove(MORE);
            }
            if permissions.is_empty() {
                all.shift_remove(PERMISSIONS);
            }
        }
        _ => {}
    }
    Ok(())
}
