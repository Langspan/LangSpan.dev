//! Option values shared by the drivers in main.rs and the library.

use std::collections::BTreeMap;

/// An `on`/`off` option that is on unless switched off.
pub(crate) fn switch(
    options: &mut BTreeMap<String, String>,
    name: &str,
) -> Result<bool, crate::Error> {
    match options.remove(name).as_deref() {
        None | Some("on") => Ok(true),
        Some("off") => Ok(false),
        Some(_) => Err(format!("{name} must be on or off").into()),
    }
}
