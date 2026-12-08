//! Private, synchronized write-ahead and final worker-commit receipts.
use super::ReceiptRecord;
use crate::{Error, fs::local};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

const RECEIPTS_DIR: &str = "dispatch/worker-commit-receipts";
const RECEIPT_VERSION: u32 = 1;
const MAX_RECEIPTS_PER_JOB: usize = 512;
const RECEIPT_FILE_LIMIT: u64 = 256 << 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReceiptFile {
    version: u32,
    job_id: String,
    pub(super) receipts: BTreeMap<String, ReceiptRecord>,
}

impl ReceiptFile {
    fn empty(job_id: &str) -> Self {
        Self {
            version: RECEIPT_VERSION,
            job_id: job_id.to_owned(),
            receipts: BTreeMap::new(),
        }
    }
}

pub(super) fn read_receipts(state_dir: &Path, job_id: &str) -> Result<ReceiptFile, Error> {
    let dir = state_dir.join(RECEIPTS_DIR);
    let path = dir.join(format!("{job_id}.json"));
    let Some(bytes) = local::read_private(&path, RECEIPT_FILE_LIMIT)? else {
        return Ok(ReceiptFile::empty(job_id));
    };
    let parsed: ReceiptFile = serde_json::from_slice(&bytes).map_err(|e| {
        format!(
            "corrupt worker-commit receipt store {}: {e}",
            path.display()
        )
    })?;
    if parsed.version != RECEIPT_VERSION || parsed.job_id != job_id {
        return Err(format!(
            "worker-commit receipt store {} does not match job {job_id}",
            path.display()
        )
        .into());
    }
    Ok(parsed)
}

pub(super) fn save_receipt(
    state_dir: &Path,
    job_id: &str,
    record: ReceiptRecord,
) -> Result<(), Error> {
    let dir = state_dir.join(RECEIPTS_DIR);
    local::private_directory(&dir)?;
    let mut store = read_receipts(state_dir, job_id)?;
    if !store.receipts.contains_key(&record.request_id)
        && store.receipts.len() >= MAX_RECEIPTS_PER_JOB
    {
        return Err(format!(
            "worker-commit job {job_id} reached the limit of {MAX_RECEIPTS_PER_JOB} recorded requests"
        )
        .into());
    }
    store.receipts.insert(record.request_id.clone(), record);
    write_receipts(&dir, job_id, &store)
}

fn write_receipts(dir: &Path, job_id: &str, store: &ReceiptFile) -> Result<(), Error> {
    let mut bytes = serde_json::to_vec_pretty(store)?;
    bytes.push(b'\n');
    if bytes.len() as u64 > RECEIPT_FILE_LIMIT {
        return Err("worker-commit receipt store exceeded size limit".into());
    }
    local::replace_private(dir, &format!("{job_id}.json"), &bytes)
}

pub(super) fn discard_unpublished(
    state_dir: &Path,
    job_id: &str,
    record: &ReceiptRecord,
) -> Result<(), Error> {
    let mut store = read_receipts(state_dir, job_id)?;
    if store.receipts.get(&record.request_id) != Some(record) {
        return Err("worker-commit intent changed before publication".into());
    }
    store.receipts.remove(&record.request_id);
    write_receipts(&state_dir.join(RECEIPTS_DIR), job_id, &store)
}
