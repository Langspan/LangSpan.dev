use langspan_core::Outcome;

use super::{
    model::{App, Bucket, Relation, State, Wait, Worker},
    progress::host,
};

fn area(path: &str) -> &str {
    let mut parts = path.split('/');
    match (parts.next(), parts.next()) {
        (Some("crates"), Some(name)) => name,
        (Some(first), Some(_)) => first,
        _ => path,
    }
}

fn free(worker: &Worker, file: &str) -> bool {
    worker.wait.is_none() && !worker.state.hidden() && worker.file == file
}

pub(crate) fn semantic_conflict(app: &mut App, requester: &str, outcome: &Outcome) -> bool {
    let Outcome::SemanticConflict {
        holder_session_id,
        symbol,
        edge,
        requested_scope,
        holder_scope,
        retry_after_ms,
        ..
    } = outcome
    else {
        return false;
    };
    if edge.relation != "uses" || edge.hops != 1 || edge.symbol != *symbol {
        return false;
    }
    let Some(data) = app.fixtures.get_mut(app.fixture) else {
        return false;
    };
    let workers = &data.workers;
    let owner = workers.iter().position(|w| {
        w.session == *holder_session_id
            && free(w, holder_scope)
            && w.symbol == Some(symbol.as_str())
    });
    let requester = workers
        .iter()
        .position(|w| w.session == requester && free(w, requested_scope));
    let (Some(owner), Some(requester)) = (owner, requester) else {
        return false;
    };
    let (Some(held), Some(paused)) = (workers.get(owner), workers.get(requester)) else {
        return false;
    };
    let Some(name) = held.symbol.filter(|_| owner != requester) else {
        return false;
    };
    let notice = format!(
        "Breaking change prevented: {} paused on {} while {} updates {name} in {}",
        host(paused, false),
        paused.file,
        host(held, false),
        area(holder_scope)
    );
    let active = paused.state.bucket() == Bucket::Active;
    if active {
        data.summary.active = data.summary.active.saturating_sub(1);
        data.summary.waiting += 1;
    }
    data.summary.collisions_avoided_today += 1;
    data.notice = Some(notice);
    if let Some(paused) = data.workers.get_mut(requester) {
        paused.wait = Some(Wait {
            owner,
            relation: Relation::Uses(name),
        });
        if active {
            paused.state = State::Waiting;
        }
        paused.tokens_per_min = 0;
        paused.retry_after_ms = *retry_after_ms;
    }
    true
}

mod tests;
