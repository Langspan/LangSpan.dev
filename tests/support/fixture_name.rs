pub(super) fn exact(module: &str, fixture: &str) -> String {
    match module.split_once("::") {
        Some((_, path)) => format!("{path}::{fixture}"),
        None => fixture.to_owned(),
    }
}
