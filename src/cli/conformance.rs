//! `langspan conformance`: the protocol's scenario vectors replayed against
//! any coordinator (docs/protocol/README.md, "Conformance suite"; issue
//! #631). The coordinator under test sits behind an adapter, a program the
//! suite starts once for each vector and talks to in JSON lines: the
//! starting log, then each request with the time it is decided at. The
//! adapter's lines are data from another program: they are parsed, bounded
//! and compared, and quoted in a failure only cleaned and cut.

mod reference;
#[cfg(test)]
mod tests;

pub use reference::adapter;

use crate::{process::replay::ReplayAdapter, text::clean};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::Read;
use std::path::Path;
use std::time::Duration;

/// The largest vector file the suite reads.
const MAX_VECTOR_BYTES: u64 = 4 << 20;
/// How long the suite waits for one answer, and for the adapter to exit
/// once its input ends.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
const NO_ADAPTER: &str = "no adapter was named; put its command line after `--`";

#[derive(Deserialize)]
struct Vector {
    log: Vec<Value>,
    steps: Vec<Step>,
}

#[derive(Deserialize, Clone)]
struct Step {
    now_ms: u64,
    request: Value,
    reply: Value,
    /// The outcome as this request's client is sent it, where that differs
    /// from `reply`, and the response's `capabilities`.
    #[serde(default)]
    frame: Option<Frame>,
    log: Vec<Value>,
}

impl Step {
    fn outcome(&self) -> &Value {
        self.frame.as_ref().map_or(&self.reply, |f| &f.outcome)
    }
}

#[derive(Deserialize, Clone)]
struct Frame {
    outcome: Value,
    #[serde(default)]
    capabilities: Value,
}

/// One answer line of an adapter.
#[derive(Deserialize)]
struct Answer {
    response: Value,
    log: Vec<Value>,
}

/// One vector's result: `failure` names the first step that differed.
#[derive(Debug, Serialize)]
pub struct Verdict {
    pub name: String,
    pub steps: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

fn kind(outcome: &Value) -> &str {
    outcome.get("type").and_then(Value::as_str).unwrap_or("")
}

/// `what: expected WANT, got GOT` when the two differ.
fn expect(what: &str, want: &Value, got: &Value) -> Option<String> {
    (want != got).then(|| {
        format!(
            "{what}: expected {}, got {}",
            clean(&want.to_string(), 600),
            clean(&got.to_string(), 600)
        )
    })
}

/// `lease_valid` for a first answer of `outcome` at `now_ms`, from the
/// spec's rule; `None` where the vector alone does not say (an observation
/// that names a lease), which takes either boolean.
fn lease_valid(outcome: &Value, now_ms: u64, generation: u64) -> Option<Value> {
    match kind(outcome) {
        "admitted" => {
            let lease = outcome.get("lease")?;
            let active = lease.get("status")? == "active";
            let current = lease.get("generation")?.as_u64()? == generation;
            let unexpired = lease.get("expires_at_ms")?.as_u64()? > now_ms;
            Some(json!(active && current && unexpired))
        }
        "completed" => Some(json!(false)),
        "observed" if outcome.pointer("/observation/lease_id").is_some() => None,
        _ => Some(Value::Null),
    }
}

/// The first way `answer` differs from what `step` expects of a
/// coordinator at `generation`, answering for the first time or `replayed`.
fn differs(step: &Step, answer: &Answer, generation: u64, replayed: bool) -> Option<String> {
    let field = |name: &str| answer.response.get(name).unwrap_or(&Value::Null);
    let asked = |name: &str| step.request.get(name).unwrap_or(&Value::Null);
    let want = step.outcome();
    let got = field("outcome");
    // An error's code is the contract; a coordinator words its own message.
    let refused = kind(want) == "error";
    let outcome = if refused {
        let code = |v: &Value| json!({"type": kind(v), "code": v.get("code")});
        expect("the outcome", &code(want), &code(got))
    } else {
        expect("the outcome", want, got)
    };
    let lease = match lease_valid(want, step.now_ms, generation) {
        Some(valid) => expect("lease_valid", &valid, field("lease_valid")),
        None if field("lease_valid").is_boolean() => None,
        None => expect("lease_valid", &json!("a boolean"), field("lease_valid")),
    };
    outcome
        .or_else(|| (!refused).then(|| expect("version", asked("version"), field("version")))?)
        .or_else(|| expect("request_id", asked("request_id"), field("request_id")))
        .or_else(|| expect("replayed", &json!(replayed), field("replayed")))
        .or_else(|| {
            (!(refused && field("generation") == 0))
                .then(|| expect("generation", &json!(generation), field("generation")))?
        })
        .or(lease)
        .or_else(|| {
            expect(
                "capabilities",
                &step.frame.as_ref()?.capabilities,
                field("capabilities"),
            )
        })
        .or_else(|| {
            expect(
                "the entries appended to the log",
                &json!(step.log),
                &json!(answer.log),
            )
        })
}

fn ask(adapter: &mut ReplayAdapter, now_ms: u64, request: &Value) -> Result<Answer, crate::Error> {
    let line = adapter.send(
        json!({"now_ms": now_ms, "request": request}).to_string(),
        true,
    )?;
    serde_json::from_str(&line).map_err(|error| {
        format!(
            "the adapter's answer is not {{\"response\": {{...}}, \"log\": [...]}}: {error}: {}",
            clean(&line, 300)
        )
        .into()
    })
}

/// Replay `vector` against a new run of `adapter`; the first difference.
fn replay(
    vector: &Vector,
    program: &str,
    args: &[String],
    timeout: Duration,
) -> Result<(), crate::Error> {
    let generation = vector
        .log
        .iter()
        .rev()
        .find_map(|entry| {
            (entry.pointer("/event/type")? == "booted")
                .then(|| entry.pointer("/event/generation")?.as_u64())
                .flatten()
        })
        .ok_or("the vector's starting log has no `booted` entry")?;
    let mut adapter = ReplayAdapter::start(program, args, timeout)?;
    adapter.send(json!({"log": vector.log}).to_string(), false)?;
    let first = vector.steps.first();
    for (index, step) in vector.steps.iter().enumerate() {
        let id = step.request.get("request_id").and_then(Value::as_str);
        let id_text = clean(id.unwrap_or(""), 128);
        let mut check = |what: &str, target: &Step, replayed: bool| -> Result<(), crate::Error> {
            let answer = ask(&mut adapter, target.now_ms, &target.request)?;
            match differs(target, &answer, generation, replayed) {
                Some(diff) => Err(format!("step {} ({id_text}){what}: {diff}", index + 1).into()),
                None => Ok(()),
            }
        };
        check("", step, false)?;
        // A read is never recorded, and a refusal need not be.
        if step
            .request
            .pointer("/command/op")
            .is_some_and(|op| op == "events")
            || kind(step.outcome()) == "error"
        {
            continue;
        }
        let again = Step {
            log: Vec::new(),
            ..step.clone()
        };
        check(", sent again", &again, true)?;
        // The first step's request under this step's ID is another command.
        let Some(other) =
            first.filter(|first| first.request.get("command") != step.request.get("command"))
        else {
            continue;
        };
        let mut request = other.request.clone();
        if let (Some(request), Some(id)) = (request.as_object_mut(), id) {
            request.insert("request_id".into(), json!(id));
        }
        let conflict = Step {
            now_ms: step.now_ms,
            request,
            reply: json!({"type": "error", "code": "request_id_conflict"}),
            frame: None,
            log: Vec::new(),
        };
        check(
            ", its ID given to the first step's command",
            &conflict,
            false,
        )?;
    }
    adapter.stop_and_reap()
}

fn read_vector(path: &Path) -> Result<Vector, crate::Error> {
    let size = std::fs::metadata(path)?.len();
    if size > MAX_VECTOR_BYTES {
        return Err(format!("it has {size} bytes; a vector has at most {MAX_VECTOR_BYTES}").into());
    }
    let mut text = String::new();
    std::fs::File::open(path)?
        .take(MAX_VECTOR_BYTES)
        .read_to_string(&mut text)?;
    Ok(serde_json::from_str(&text)?)
}

/// Replay every `*.json` vector of the folder `vectors`, in name order,
/// against the adapter `command` starts, waiting `timeout` for each answer.
pub fn run(
    vectors: &Path,
    command: &[String],
    timeout: Duration,
) -> Result<Vec<Verdict>, crate::Error> {
    let mut paths: Vec<_> = std::fs::read_dir(vectors)
        .map_err(|error| {
            format!(
                "could not read the vectors in {}: {error}",
                vectors.display()
            )
        })?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    if paths.is_empty() {
        return Err(format!(
            "no scenario vector (*.json) in {}; name the folder docs/protocol/vectors of the LangSpan repository",
            vectors.display()
        )
        .into());
    }
    let (program, args) = command.split_first().ok_or(NO_ADAPTER)?;
    Ok(paths
        .iter()
        .map(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let vector = read_vector(path);
            let steps = vector.as_ref().map_or(0, |vector| vector.steps.len());
            let failure = vector
                .and_then(|vector| replay(&vector, program, args, timeout))
                .err()
                .map(|error| error.to_string());
            Verdict {
                name: clean(&name, 200),
                steps,
                failure,
            }
        })
        .collect())
}

/// The verdicts as lines for a person, ending with the count.
pub fn text(verdicts: &[Verdict]) -> String {
    let failed = verdicts.iter().filter(|v| v.failure.is_some()).count();
    let mut out = String::new();
    for v in verdicts {
        match &v.failure {
            None => out += &format!("ok      {} ({} steps)\n", v.name, v.steps),
            Some(failure) => out += &format!("FAILED  {}: {failure}\n", v.name),
        }
    }
    format!(
        "{out}{} vectors: {} passed, {failed} failed",
        verdicts.len(),
        verdicts.len() - failed
    )
}
