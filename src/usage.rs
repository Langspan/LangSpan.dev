//! Token and model counts from the new lines of a Claude Code transcript
//! (#62 and #92, [ADR 0019](../docs/adr/0019-person-facing-surfaces-and-usage-accounting.md)).
//!
//! A transcript holds the owner's prompts and the model's output, so this
//! reader parses past them and keeps only the model name and four counts.
//! Each call reads at most `READ_LIMIT` bytes from `offset`, stops after the
//! last complete line and returns the offset to resume from, so a long
//! transcript is read over several calls and a line still being written is
//! left for the next one.
//!
//! Claude Code writes one line per content block, each repeating its message's
//! usage, so each message ID counts once, at its largest value. A message
//! whose lines straddle two calls counts in each; the read ends at a turn's
//! end, where its lines are complete.

mod turn;

use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

use serde::Deserialize;

use crate::Error;
pub use crate::person::usage_report::print;
pub(crate) use turn::read_turn;

/// The most bytes one call reads.
pub const READ_LIMIT: usize = 4 << 20;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Delta {
    /// The last model named by an assistant message in the bytes read.
    pub model: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// Distinct assistant messages counted.
    pub turns: u64,
    /// Where the next call starts.
    pub offset: u64,
    /// Lines with a usage that could not be read.
    pub unread_lines: u64,
}

/// One message's usage counts, as Claude Code records them.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub(crate) struct Usage {
    pub(crate) input_tokens: u64,
    pub(crate) cache_creation_input_tokens: u64,
    pub(crate) cache_read_input_tokens: u64,
    pub(crate) output_tokens: u64,
}

impl Usage {
    /// Input not served from the cache: fresh input and cache writes.
    pub(crate) fn uncached_input(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.cache_creation_input_tokens)
    }

    pub(crate) fn total(&self) -> u64 {
        self.uncached_input()
            .saturating_add(self.cache_read_input_tokens)
            .saturating_add(self.output_tokens)
    }

    pub(crate) fn plus(self, other: &Self) -> Self {
        Self {
            input_tokens: self.input_tokens.saturating_add(other.input_tokens),
            cache_creation_input_tokens: self
                .cache_creation_input_tokens
                .saturating_add(other.cache_creation_input_tokens),
            cache_read_input_tokens: self
                .cache_read_input_tokens
                .saturating_add(other.cache_read_input_tokens),
            output_tokens: self.output_tokens.saturating_add(other.output_tokens),
        }
    }

    /// Each count at its larger value: Claude Code repeats a message's usage
    /// on every line of it.
    pub(crate) fn max(self, other: Self) -> Self {
        Self {
            input_tokens: self.input_tokens.max(other.input_tokens),
            cache_creation_input_tokens: self
                .cache_creation_input_tokens
                .max(other.cache_creation_input_tokens),
            cache_read_input_tokens: self
                .cache_read_input_tokens
                .max(other.cache_read_input_tokens),
            output_tokens: self.output_tokens.max(other.output_tokens),
        }
    }
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
}

/// The counts in the complete lines of `path` after `offset`, at most
/// `limit` bytes of them. A missing or unreadable file is an error that
/// names it; the hook records nothing for that turn and logs why.
pub fn read_new(path: &Path, offset: u64, limit: usize) -> Result<Delta, Error> {
    read_from(&mut open(path)?, offset, limit)
}

/// `path` opened for reading, when it is a regular file. The open does not
/// wait, so a pipe put in a transcript's place cannot stall the hook.
pub(crate) fn open(path: &Path) -> Result<File, Error> {
    let file = crate::fs::local::open_no_wait(path)
        .map_err(|error| format!("cannot open transcript {}: {error}", path.display()))?;
    if !file.metadata()?.is_file() {
        return Err(format!("transcript {} is not a regular file", path.display()).into());
    }
    Ok(file)
}

/// `read_new` of a file already open.
pub(crate) fn read_from(file: &mut File, offset: u64, limit: usize) -> Result<Delta, Error> {
    let length = file.metadata()?.len();
    // A shorter file was replaced: start again rather than skip its new text.
    let start = if offset > length { 0 } else { offset };
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(limit as u64).read_to_end(&mut bytes)?;
    let mut delta = Delta {
        offset: start,
        ..Delta::default()
    };
    let complete = match bytes.iter().rposition(|byte| *byte == b'\n') {
        Some(last) => last + 1,
        // No newline in a full read: one line over the bound. Pass it, so
        // the transcript is not read from the same place forever.
        None if bytes.len() == limit => {
            delta.unread_lines += 1;
            bytes.len()
        }
        None => 0,
    };
    delta.offset = start + complete as u64;
    let mut messages: BTreeMap<String, Usage> = BTreeMap::new();
    for line in bytes[..complete].split(|byte| *byte == b'\n') {
        count(line, &mut messages, &mut delta);
    }
    delta.turns = messages.len() as u64;
    for usage in messages.values() {
        delta.input_tokens = delta.input_tokens.saturating_add(usage.input_tokens);
        delta.output_tokens = delta.output_tokens.saturating_add(usage.output_tokens);
        delta.cache_read_tokens = delta
            .cache_read_tokens
            .saturating_add(usage.cache_read_input_tokens);
        delta.cache_write_tokens = delta
            .cache_write_tokens
            .saturating_add(usage.cache_creation_input_tokens);
    }
    Ok(delta)
}

fn count(line: &[u8], messages: &mut BTreeMap<String, Usage>, delta: &mut Delta) {
    if !line.windows(7).any(|window| window == b"\"usage\"") {
        return;
    }
    let Ok(parsed) = serde_json::from_slice::<Line>(line) else {
        delta.unread_lines += 1;
        return;
    };
    if parsed.kind.as_deref() != Some("assistant") {
        return;
    }
    let Some(Message {
        id,
        model,
        usage: Some(usage),
    }) = parsed.message
    else {
        return;
    };
    let Some(id) = id else {
        delta.unread_lines += 1;
        return;
    };
    if let Some(model) = model.filter(|model| !model.starts_with('<') && model.len() <= 100) {
        delta.model = Some(model);
    }
    messages
        .entry(id)
        .and_modify(|seen| *seen = Usage::max(*seen, usage))
        .or_insert(usage);
}
