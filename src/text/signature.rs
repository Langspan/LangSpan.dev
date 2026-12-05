use langspan_core::{Arity, MAX_ARITY};
use langspan_graph::Language;

/// A function's parameter counts from its signature, within `MAX_ARITY` ([ADR 0029]).
///
/// [ADR 0029]: ../../docs/adr/0029-break-alerts-at-write-time.md
pub(crate) fn arity(language: Language, signature: &str) -> Option<Arity> {
    let arity = langspan_graph::arity(language, signature)?;
    Some(Arity {
        min: arity.min,
        max: arity.max,
        receiver: arity.receiver,
    })
    .filter(|a| a.min <= MAX_ARITY && a.max.is_none_or(|max| max <= MAX_ARITY))
}
