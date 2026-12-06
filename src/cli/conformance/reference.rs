//! The reference coordinator behind the conformance suite's adapter
//! contract (docs/protocol/README.md, "Conformance suite"): the pure core
//! held by a minimal host that keeps the rules of
//! docs/protocol/embedding.md. The log and each request's time arrive on
//! its input, so it reads no clock, no file and no socket, and two runs
//! given the same lines answer alike.

use crate::process::replay::read_line;
use crate::protocol::{self, Capabilities, Request, Response};
use langspan_core::{
    Command, ErrorCode, Event, Outcome, RecordedEvent, Route, State, apply, decide, expiry_events,
    validate_request_id,
};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::{BufRead, Write};

/// The first line: the log the coordinator starts from.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    log: Vec<RecordedEvent>,
}

/// Each later line: one request and the coordinator's time when it decides.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    now_ms: u64,
    request: Request,
}

/// One writer over the core: the state, the last sequence number, and each
/// decided request's command and outcome for an identical retry.
#[derive(Default)]
struct Host {
    state: State,
    seq: u64,
    receipts: BTreeMap<String, (Command, Outcome)>,
}

impl Host {
    fn start(log: Vec<RecordedEvent>) -> Result<Self, crate::Error> {
        let mut host = Self::default();
        for recorded in log {
            if recorded.seq != host.seq + 1 {
                return Err(format!(
                    "the starting log's entry {} has seq {}; number its entries from 1 without a gap",
                    host.seq + 1,
                    recorded.seq
                )
                .into());
            }
            apply(&mut host.state, &recorded.event)?;
            host.seq = recorded.seq;
        }
        Ok(host)
    }

    /// Fold `events` into the state as the log's next entries.
    fn commit(
        &mut self,
        events: Vec<Event>,
        appended: &mut Vec<RecordedEvent>,
    ) -> Result<(), crate::Error> {
        for event in events {
            apply(&mut self.state, &event)?;
            self.seq += 1;
            appended.push(RecordedEvent {
                seq: self.seq,
                event,
            });
        }
        Ok(())
    }

    /// The answer to `request` at `now_ms` and the entries it appended, in
    /// the store's order: the leases expired by then, a recorded request's
    /// outcome again, or else the core's decision.
    fn answer(
        &mut self,
        now_ms: u64,
        request: &Request,
    ) -> Result<(Response, Vec<RecordedEvent>), crate::Error> {
        let mut appended = Vec::new();
        let refusal = if protocol::answers(request.version) {
            validate_request_id(&request.request_id)
                .err()
                .map(|error| (error.code, error.message))
        } else {
            Some((
                ErrorCode::UnsupportedVersion.into(),
                format!(
                    "this coordinator answers versions {} to {}",
                    protocol::OLDEST_PROTOCOL_VERSION,
                    protocol::PROTOCOL_VERSION
                ),
            ))
        };
        let recorded = matches!(request.command.route(), Route::Decide | Route::Index);
        let (outcome, replayed) = if let Some((code, message)) = refusal {
            (Outcome::Error { code, message }, false)
        } else {
            self.commit(expiry_events(&self.state, now_ms), &mut appended)?;
            match self.receipts.get(&request.request_id) {
                Some((command, outcome)) if recorded && command.same_request(&request.command) => {
                    (outcome.clone(), true)
                }
                Some(_) if recorded => (
                    Outcome::Error {
                        code: ErrorCode::RequestIdConflict.into(),
                        message: "this request ID already belongs to another command; send this one under a new ID".into(),
                    },
                    false,
                ),
                _ => {
                    let decision =
                        decide(&self.state, &request.command, &request.request_id, now_ms);
                    self.commit(decision.events, &mut appended)?;
                    if recorded {
                        let receipt = (request.command.clone(), decision.outcome.clone());
                        self.receipts.insert(request.request_id.clone(), receipt);
                    }
                    (decision.outcome, false)
                }
            }
        };
        let response = Response {
            version: request.version,
            request_id: request.request_id.clone(),
            replayed,
            generation: self.state.generation(),
            lease_valid: crate::store::lease_valid(&self.state, &outcome, now_ms),
            outcome,
        };
        Ok((response, appended))
    }
}

/// Serve the adapter contract on `input` and `output` until the input
/// ends: the starting log, then one answer line for each request line.
pub fn adapter(mut input: impl BufRead, mut output: impl Write) -> Result<(), crate::Error> {
    let Some(first) = read_line(&mut input)? else {
        return Ok(());
    };
    let Start { log } = serde_json::from_str(&first).map_err(|error| {
        format!("the first line must be the starting log, {{\"log\": [...]}}: {error}")
    })?;
    let mut host = Host::start(log)?;
    while let Some(line) = read_line(&mut input)? {
        let Step { now_ms, request } = serde_json::from_str(&line).map_err(|error| {
            format!("each later line must be {{\"now_ms\": N, \"request\": {{...}}}}, with a request the wire decoder reads: {error}")
        })?;
        let (response, log) = host.answer(now_ms, &request)?;
        let named = request.capabilities.as_deref();
        let granted = Capabilities::negotiate(request.version, named);
        let frame: serde_json::Value =
            serde_json::from_slice(&protocol::encode_with(granted, named, &response)?)?;
        let answer = serde_json::json!({"response": frame, "log": log});
        writeln!(output, "{answer}")?;
        output.flush()?;
    }
    Ok(())
}
