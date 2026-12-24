use crate::Error;
use std::path::Path;

const GB: u64 = 1_000_000_000;

fn volume_bytes(state: &Path) -> Result<(u64, u64), Error> {
    #[cfg(debug_assertions)]
    if let Ok(value) = crate::text::test_setting::var("LANGSPAN_TEST_STATE_VOLUME") {
        let (free, total) = value.split_once('/').ok_or("expected free/total bytes")?;
        return Ok((free.parse()?, total.parse()?));
    }
    let volume = rustix::fs::statvfs(state)?;
    let of = |blocks: u64| blocks.saturating_mul(volume.f_frsize);
    Ok((of(volume.f_bavail), of(volume.f_blocks)))
}

pub(super) fn has_room(state: &Path) -> Result<(), Error> {
    let (free, total) = volume_bytes(state)?;
    let floor = match std::env::var("LANGSPAN_STATE_FLOOR_BYTES") {
        Ok(bytes) => bytes
            .parse()
            .map_err(|_| "LANGSPAN_STATE_FLOOR_BYTES must be a byte count")?,
        Err(_) => (total / 10).min(10 * GB),
    };
    if free >= floor {
        return Ok(());
    }
    Err(format!(
        "the check does not start: {:.1} GB is free on the disk that holds {}, and LangSpan leaves {:.1} GB free. Free space, or set LANGSPAN_STATE_FLOOR_BYTES",
        free as f64 / GB as f64,
        state.display(),
        floor as f64 / GB as f64,
    )
    .into())
}
