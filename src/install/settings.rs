use serde_json::{Value, json};
use std::{fs, path::Path};

use super::Vendor;
use crate::fs::settings_file::read_bytes;
use crate::fs::settings_file::{Written, write_bytes};

pub fn read(path: &Path) -> Result<Option<Value>, crate::Error> {
    parse_json(path, read_bytes(path)?.as_deref())
}

pub fn read_mcp(vendor: Vendor, path: &Path) -> Result<Option<Value>, crate::Error> {
    parse_mcp_json(vendor, path, read_bytes(path)?.as_deref())
}

pub fn parse_mcp_json(
    vendor: Vendor,
    path: &Path,
    bytes: Option<&[u8]>,
) -> Result<Option<Value>, crate::Error> {
    match bytes {
        Some(bytes)
            if vendor == Vendor::Antigravity && bytes.iter().all(u8::is_ascii_whitespace) =>
        {
            Ok(Some(json!({})))
        }
        bytes => parse_json(path, bytes),
    }
}

pub fn parse_json(path: &Path, bytes: Option<&[u8]>) -> Result<Option<Value>, crate::Error> {
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    Ok(Some(serde_json::from_slice(bytes).map_err(|error| {
        format!(
            "{} is not valid JSON ({error}); nothing was changed",
            path.display()
        )
    })?))
}

pub fn read_text(path: &Path) -> Result<Option<String>, crate::Error> {
    parse_text(path, read_bytes(path)?.as_deref())
}

pub fn parse_text(path: &Path, bytes: Option<&[u8]>) -> Result<Option<String>, crate::Error> {
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    Ok(Some(String::from_utf8(bytes.to_vec()).map_err(|_| {
        format!("{} is not UTF-8; nothing was changed", path.display())
    })?))
}

pub fn json_bytes(value: &Value) -> Result<Vec<u8>, crate::Error> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub type Planner<'a> = dyn Fn(Option<&[u8]>) -> Result<Vec<u8>, crate::Error> + 'a;

pub fn write_planned(
    path: &Path,
    from: Option<&[u8]>,
    plan: &Planner,
) -> Result<bool, crate::Error> {
    write_planned_with(path, from, plan, &mut || {})
}

pub(super) fn write_planned_with(
    path: &Path,
    from: Option<&[u8]>,
    plan: &Planner,
    before_rename: &mut dyn FnMut(),
) -> Result<bool, crate::Error> {
    let bytes = plan(from)?;
    let now = match write_bytes(path, from, &bytes, before_rename)? {
        Written::Replaced => return Ok(true),
        Written::Changed(now) => now,
    };
    let bytes = plan(now.as_deref())?;
    if now.as_deref() == Some(bytes.as_slice()) {
        return Ok(false);
    }
    match write_bytes(path, now.as_deref(), &bytes, before_rename)? {
        Written::Replaced => Ok(true),
        Written::Changed(_) => Err(format!(
            "{} changed while LangSpan was writing it, twice; nothing was written. Close the program that keeps changing it (for example Claude Code) and run this again",
            path.display()
        )
        .into()),
    }
}

pub fn json_left_empty(bytes: &[u8]) -> bool {
    matches!(serde_json::from_slice::<Value>(bytes), Ok(Value::Object(map)) if map.is_empty())
}

pub type LeftEmpty<'a> = dyn Fn(&[u8]) -> bool + 'a;

#[derive(Debug, PartialEq, Eq)]
pub enum Applied {
    Written,
    Removed,
    Unchanged,
}

pub fn write_or_remove_planned(
    path: &Path,
    from: Option<&[u8]>,
    plan: &Planner,
    empty: &LeftEmpty,
) -> Result<Applied, crate::Error> {
    write_or_remove_with(path, from, plan, empty, &mut || {})
}

pub(super) fn write_or_remove_with(
    path: &Path,
    from: Option<&[u8]>,
    plan: &Planner,
    empty: &LeftEmpty,
    before_change: &mut dyn FnMut(),
) -> Result<Applied, crate::Error> {
    let mut from = from.map(<[u8]>::to_vec);
    for _ in 0..2 {
        if !empty(&plan(from.as_deref())?) {
            return Ok(
                match write_planned_with(path, from.as_deref(), plan, before_change)? {
                    true => Applied::Written,
                    false => Applied::Unchanged,
                },
            );
        }
        before_change();
        let now = read_bytes(path)?;
        if now == from {
            if now.is_none() {
                return Ok(Applied::Unchanged);
            }
            fs::remove_file(path).map_err(|e| format!("remove {}: {e}", path.display()))?;
            return Ok(Applied::Removed);
        }
        from = now;
    }
    Err(format!(
        "{} changed while LangSpan was removing it, twice; nothing was removed. Close the program that keeps changing it and run this again",
        path.display()
    )
    .into())
}
