//! Private, synchronized write-ahead and final worker-commit receipts.
use super::{
    MAX_RECEIPTS_PER_JOB, RECEIPT_FILE_LIMIT, RECEIPT_VERSION, RECEIPTS_DIR, ReceiptFile,
    ReceiptRecord,
};
use crate::{Error, local};
use std::path::Path;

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
