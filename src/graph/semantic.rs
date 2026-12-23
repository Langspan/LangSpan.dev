use super::{Failure, Index};
use crate::ids::registration::Registration;
use std::{cell::Cell, path::Path, time::Instant};

impl Index {
    pub(crate) fn built_for(&self, of: &Registration) -> Result<bool, Failure> {
        Ok(self.indexed_as(&of.workspace_id, &of.root, of.revision)?
            && self.is_marked_built(&of.workspace_id)?)
    }

    pub(crate) fn public_symbol(
        &self,
        of: &Registration,
        path: &str,
        name: &str,
        base: Option<&str>,
    ) -> Result<bool, Failure> {
        let snapshot = self.connection.unchecked_transaction()?;
        let found = self.indexed_as(&of.workspace_id, &of.root, of.revision)?
            && self.is_public(&of.workspace_id, path, name, base)?;
        snapshot.commit()?;
        Ok(found)
    }

    pub(crate) fn direct_use(
        &self,
        of: &Registration,
        module: &str,
        symbol: &str,
        requester: &str,
        deadline: Instant,
    ) -> Result<bool, Failure> {
        let snapshot = self.connection.unchecked_transaction()?;
        let ws = &of.workspace_id;
        let found = self.indexed_as(ws, &of.root, of.revision)?
            && self.usable_version(ws, module)?.is_some()
            && self.usable_version(ws, requester)?.is_some()
            && self.names(ws, requester, symbol)?
            && self.imports_from(ws, module, symbol, requester, deadline)?;
        snapshot.commit()?;
        Ok(found)
    }

    fn imports_from(
        &self,
        ws: &str,
        module: &str,
        symbol: &str,
        path: &str,
        deadline: Instant,
    ) -> Result<bool, Failure> {
        if module == path {
            return Ok(false);
        }
        let targets = self.import_targets(ws, path)?;
        let failed = Cell::new(None);
        let exists = |candidate: &str| {
            self.lists(ws, candidate).unwrap_or_else(|error| {
                failed.set(Some(error));
                false
            })
        };
        let mut root_item = false;
        let mut whole_module = false;
        for target in &targets {
            if Instant::now() >= deadline {
                return Err("the time for this admission's questions is over".into());
            }
            match langspan_graph::resolve_direct_import(path, target, exists) {
                Some(found) => whole_module |= found == module,
                None => root_item |= imports_root_item(path, target, module, symbol, exists),
            }
            if whole_module {
                break;
            }
        }
        match failed.take() {
            Some(error) => Err(error),
            None => Ok(whole_module || (root_item && self.is_public(ws, module, symbol, None)?)),
        }
    }
}

/// Whether `target`, which names no module, names `symbol` in the crate root
/// `module`.
fn imports_root_item(
    path: &str,
    target: &str,
    module: &str,
    symbol: &str,
    exists: impl Fn(&str) -> bool,
) -> bool {
    let Some(items) = target.strip_prefix("crate::") else {
        return false;
    };
    let items = items
        .strip_prefix('{')
        .and_then(|group| group.strip_suffix('}'))
        .unwrap_or(items);
    if !path.ends_with(".rs")
        || !items.split(',').any(|item| item.trim() == symbol)
        || !symbol.chars().all(|c| c.is_alphanumeric() || c == '_')
        || langspan_graph::resolve_direct_import(path, "crate::*", &exists).as_deref()
            != Some(module)
    {
        return false;
    }
    let alternate = if module.ends_with("lib.rs") {
        "main.rs"
    } else {
        "lib.rs"
    };
    let sibling = Path::new(module).with_file_name(alternate);
    let sibling = sibling.to_string_lossy();
    (sibling == path || !exists(&sibling))
        && langspan_graph::resolve_direct_import(path, &format!("crate::{symbol}"), &exists)
            .is_none()
}
