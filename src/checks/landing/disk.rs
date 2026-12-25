use crate::Error;
use std::path::Path;

const GB: u64 = 1_000_000_000;

fn volume_bytes(state: &Path) -> Result<(u64, u64), Error> {
    let volume = rustix::fs::statvfs(state)?;
    let of = |blocks: u64| blocks.saturating_mul(volume.f_frsize);
    Ok((of(volume.f_bavail), of(volume.f_blocks)))
}

fn default_floor(total: u64) -> u64 {
    (total / 10).min(10 * GB)
}

pub(super) fn has_room(state: &Path) -> Result<(), Error> {
    let (free, total) = volume_bytes(state)?;
    let floor = match std::env::var("LANGSPAN_STATE_FLOOR_BYTES") {
        Ok(bytes) => bytes
            .parse()
            .map_err(|_| "LANGSPAN_STATE_FLOOR_BYTES must be a byte count")?,
        Err(_) => default_floor(total),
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

#[cfg(test)]
mod tests {
    use super::{GB, default_floor};

    #[test]
    fn a_tenth_of_the_disk_stays_free_and_never_more_than_ten_gigabytes() {
        let floors = [40, 100, 228].map(|size| default_floor(size * GB) / GB);
        assert_eq!(floors, [4, 10, 10]);
    }
}
