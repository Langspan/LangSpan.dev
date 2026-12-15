use langspan_core::Outcome;

use super::model::App;

pub(crate) fn semantic_conflict(_app: &mut App, _outcome: &Outcome) -> bool {
    false
}

mod tests;
