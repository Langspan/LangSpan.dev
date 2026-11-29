//! The hook's read of one session's transcript at a stop (issue #92): only
//! the bytes added since that session's last read. The offset is kept per
//! session in `usage/` under the state directory, with the transcript's
//! device and inode, and the file stays locked from the read until the
//! counts are kept, so two hooks of one session never count a line twice.
//! A transcript replaced by another file is read from its start.

use std::{
    fs::{File, TryLockError},
    io::{Read, Seek, SeekFrom, Write},
    os::unix::fs::MetadataExt,
    path::Path,
};

use super::{Delta, READ_LIMIT, open, read_from};
use crate::{Error, local};

/// The directory under the state directory holding one offset per session.
const DIRECTORY: &str = "usage";

/// One stop's read, holding its session's offset file locked until `keep`.
#[derive(Debug)]
pub(crate) struct Turn {
    record: File,
    identity: (u64, u64),
    pub(crate) start: u64,
    pub(crate) delta: Delta,
}

/// Read `transcript`'s lines added since `session_id`'s last kept read.
/// Fails, naming the reason, for a path that is not an absolute `.jsonl`
/// file, an unreadable file or offset, or another hook of the session
/// reading at the same time; nothing is kept then.
pub(crate) fn read_turn(
    state_dir: &Path,
    session_id: &str,
    transcript: &Path,
) -> Result<Turn, Error> {
    if !transcript.is_absolute() || transcript.extension().is_none_or(|ext| ext != "jsonl") {
        return Err(format!(
            "transcript path {} is not an absolute .jsonl file",
            transcript.display()
        )
        .into());
    }
    if session_id.is_empty()
        || session_id.starts_with('.')
        || !session_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    {
        return Err(format!("session ID {session_id:?} cannot name an offset file").into());
    }
    let directory = state_dir.join(DIRECTORY);
    local::private_directory(&directory)?;
    let mut record = local::private_file(&directory.join(session_id), true)?;
    match record.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            return Err("another hook of this session is reading its transcript".into());
        }
        Err(TryLockError::Error(error)) => {
            return Err(format!("cannot lock the usage offset of {session_id}: {error}").into());
        }
    }
    let mut kept = String::new();
    (&record).take(64).read_to_string(&mut kept)?;
    let mut file = open(transcript)?;
    let metadata = file.metadata()?;
    let identity = (metadata.dev(), metadata.ino());
    let start = match parse(&kept) {
        Some((dev, ino, offset)) if (dev, ino) == identity => offset,
        _ => 0,
    };
    let delta = read_from(&mut file, start, READ_LIMIT)?;
    record.seek(SeekFrom::Start(0))?;
    Ok(Turn {
        record,
        identity,
        start,
        delta,
    })
}

impl Turn {
    /// Keep the offset this read reached, once its counts are recorded.
    pub(crate) fn keep(mut self) -> Result<(), Error> {
        let (dev, ino) = self.identity;
        self.record.set_len(0)?;
        self.record.seek(SeekFrom::Start(0))?;
        writeln!(self.record, "{dev} {ino} {}", self.delta.offset)?;
        Ok(())
    }
}

fn parse(kept: &str) -> Option<(u64, u64, u64)> {
    let mut words = kept.strip_suffix('\n')?.split(' ');
    let mut number = || words.next()?.parse().ok();
    let parsed = (number()?, number()?, number()?);
    words.next().is_none().then_some(parsed)
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn an_offset_reads_back_only_in_the_form_written() {
        assert_eq!(parse("1 2 3\n"), Some((1, 2, 3)));
        for bad in ["", "1 2 3", "1 2\n", "1 2 3 4\n", "1 x 3\n", "-1 2 3\n"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }
}
