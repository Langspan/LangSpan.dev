#![cfg(test)]
#[cfg(test)]
mod tests;

use crate::*;

pub(super) struct SymbolEdit<'a> {
    lease_id: &'a str,
    path: &'a str,
    symbol: &'a str,
    public: bool,
    claimed: bool,
    interface_changed: bool,
}

pub(crate) struct DirectUse<'a> {
    workspace: &'a str,
    path: &'a str,
    imported_module: Option<&'a str>,
    reference: &'a str,
}

#[derive(Default)]
pub(crate) struct SemanticClaims {
    recorded: bool,
}

pub(super) fn replay_events(
    state: &mut State,
    events: &[Event],
    tracking: Option<(&mut SemanticClaims, &[SymbolEdit<'_>])>,
) -> Result<(), CoreError> {
    for event in events {
        apply(state, event)?;
    }
    if let Some((claims, edits)) = tracking {
        for edit in edits {
            claims.observe_edit(edit);
        }
    }
    Ok(())
}

impl SemanticClaims {
    pub(crate) fn observe_edit(&mut self, edit: &SymbolEdit<'_>) {
        self.recorded = edit.public || edit.claimed || edit.interface_changed;
        let _ = (edit.lease_id, edit.path, edit.symbol);
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct SemanticAdmission<'a> {
    claims: Option<&'a SemanticClaims>,
    uses: &'a [DirectUse<'a>],
}

pub(crate) fn decide_with_semantics(
    state: &State,
    command: &Command,
    request_id: &str,
    now_ms: u64,
    semantic: SemanticAdmission<'_>,
) -> Decision {
    let _ = semantic.claims.map(|claims| claims.recorded);
    let _ = semantic.uses.first().map(|usage| {
        (
            usage.workspace,
            usage.path,
            usage.imported_module,
            usage.reference,
        )
    });
    decide(state, command, request_id, now_ms)
}
