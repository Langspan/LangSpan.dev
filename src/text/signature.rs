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

#[cfg(test)]
mod tests {
    use super::*;
    use langspan_graph::Language::Python;

    #[test]
    fn bounded_arity_keeps_optional_variadic_and_receiver_parameters() {
        for (signature, max) in [
            ("def send(self, item, mode=0)", Some(2)),
            ("def send(self, item, *rest)", None),
        ] {
            assert_eq!(
                arity(Python, signature),
                Some(Arity {
                    min: 1,
                    max,
                    receiver: true
                })
            );
        }
        assert_eq!(arity(Python, "def send(self, …"), None);
    }

    #[test]
    fn required_and_optional_counts_stop_at_the_core_limit() {
        let parameters = (0..MAX_ARITY)
            .map(|index| format!("p{index}"))
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(
            arity(Python, &format!("def f({parameters})")),
            Some(Arity {
                min: MAX_ARITY,
                max: Some(MAX_ARITY),
                receiver: false
            })
        );
        assert_eq!(arity(Python, &format!("def f({parameters},extra=0)")), None);
        assert_eq!(
            arity(Python, &format!("def f({parameters},extra,*rest)")),
            None
        );
    }
}
