use crate::fs::{local, set_aside::set_aside_or_finish};
use crate::store::{Store, StoreResult, carried::DoesNotFit, earlier_format};
use crate::text::log_line::log_json;
use std::path::Path;

pub(crate) fn open_or_set_aside(directory: &Path) -> StoreResult<Store> {
    let database = directory.join("state.sqlite3");
    let (mut earlier, mut does_not_fit) = (earlier_format(&database), false);
    loop {
        let to = set_aside_or_finish(directory, earlier, does_not_fit)
            .map_err(|error| format!("set the earlier coordination store aside: {error}"))?;
        if let Some(to) = to {
            log_json(&serde_json::json!({"level":"info","event":"store_set_aside","to":to}));
        }
        local::open_private(&database)?;
        local::check_parts(&database)?;
        let error = match Store::open(&database) {
            Ok(store) => return Ok(store),
            Err(error) => error,
        };
        let Some(unfit) = error.downcast_ref::<DoesNotFit>() else {
            return Err(format!("open coordination store: {error}").into());
        };
        let why = error.to_string();
        log_json(&serde_json::json!({"level":"warn","event":"store_does_not_fit","detail":why}));
        (earlier, does_not_fit) = (Some(unfit.format), true);
    }
}
