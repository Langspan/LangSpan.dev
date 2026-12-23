//! What is missing, and who can put it right.
use super::codex_set::HookSet;
use std::fmt;

/// How a requirement can be met.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fix {
    /// LangSpan runs this `langspan` command itself after a yes.
    Run(String),
    /// Codex's own approval of these hooks: LangSpan passes on a yes to exactly
    /// this set, or the person reviews them in Codex.
    Codex(Option<HookSet>),
    /// Only the person can do it, outside LangSpan.
    Person,
}

/// One thing that is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Requirement {
    pub(crate) why: String,
    pub(crate) fix: Fix,
}

impl fmt::Display for Requirement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.why)
    }
}

impl std::error::Error for Requirement {}

impl Requirement {
    /// The requirement an error states. One that names no fix is the person's.
    pub(crate) fn of(error: crate::Error) -> Self {
        match error.downcast::<Self>() {
            Ok(requirement) => *requirement,
            Err(error) => Self {
                why: error.to_string(),
                fix: Fix::Person,
            },
        }
    }
}

/// Everything missing for a swarm, each with the tool that needs it; none
/// names tmux, which every swarm needs.
#[derive(Debug)]
pub(crate) struct Unmet(pub(crate) Vec<(Option<&'static str>, Requirement)>);

impl fmt::Display for Unmet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (n, (_, requirement)) in self.0.iter().enumerate() {
            let gap = if n == 0 { "" } else { "\n\n" };
            write!(f, "{gap}{requirement}")?;
            if let Fix::Codex(Some(set)) = &requirement.fix {
                write!(f, "\n{}\n{}", set.describe(), set.how_to_approve())?;
            }
        }
        Ok(())
    }
}

impl std::error::Error for Unmet {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swarm_names_everything_missing_at_once_and_keeps_each_fix() {
        let run = Requirement {
            why: "Claude Code has no hooks.".into(),
            fix: Fix::Run("langspan install --hosts claude-code --apply".into()),
        };
        let kept = Requirement::of(run.clone().into());
        assert_eq!(kept, run);
        let other = Requirement::of("agy is not on PATH.".into());
        assert_eq!(other.fix, Fix::Person);
        let unmet = Unmet(vec![
            (Some("claude-code"), kept),
            (Some("antigravity"), other),
        ]);
        assert_eq!(
            unmet.to_string(),
            "Claude Code has no hooks.\n\nagy is not on PATH."
        );
    }
}
