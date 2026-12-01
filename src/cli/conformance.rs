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

use crate::text::clean;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// The longest line either side reads: a starting log, a request or an
/// answer with the entries it appended.
const MAX_LINE_BYTES: u64 = 1 << 20;
/// The largest vector file the suite reads.
const MAX_VECTOR_BYTES: u64 = 4 << 20;
/// How long the suite waits for one answer, and for the adapter to exit
/// once its input ends.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
const NO_ADAPTER: &str = "no adapter was named; put its command line after `--`";

/// The next line of `input`, or `None` at its end; an error past
/// `MAX_LINE_BYTES`.
fn read_line(input: &mut impl BufRead) -> Result<Option<String>, crate::Error> {
    let mut line = String::new();
    if input
        .by_ref()
        .take(MAX_LINE_BYTES + 1)
        .read_line(&mut line)?
        == 0
    {
        return Ok(None);
    }
    if line.len() as u64 > MAX_LINE_BYTES {
        return Err(format!(
            "a line is longer than {MAX_LINE_BYTES} bytes; send one JSON object on each line"
        )
        .into());
    }
    Ok(Some(line))
}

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

/// A running adapter. A thread of its own writes each line and reads the
/// answer, so one wait with a deadline bounds both; past it the adapter is
/// killed, which ends the thread's read or write.
struct Adapter {
    child: Child,
    lines: Option<Sender<(String, bool)>>,
    answers: Receiver<Result<String, String>>,
    timeout: Duration,
}

impl Adapter {
    fn start(command: &[String], timeout: Duration) -> Result<Self, crate::Error> {
        let (program, args) = command.split_first().ok_or(NO_ADAPTER)?;
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| format!("could not start the adapter {program:?}: {error}"))?;
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("the adapter started without its pipes".into());
        };
        let mut stdout = BufReader::new(stdout);
        let (lines, sent) = channel::<(String, bool)>();
        let (answered, answers) = channel();
        std::thread::spawn(move || {
            for (line, answered_line) in sent {
                let answer = match writeln!(stdin, "{line}").and_then(|()| stdin.flush()) {
                    Err(error) => Err(format!("the adapter ended before it read a line: {error}")),
                    Ok(()) if !answered_line => Ok(String::new()),
                    Ok(()) => match read_line(&mut stdout) {
                        Ok(Some(line)) => Ok(line),
                        Ok(None) => Err("the adapter ended before it answered".into()),
                        Err(error) => Err(error.to_string()),
                    },
                };
                if answered.send(answer).is_err() {
                    return;
                }
            }
        });
        Ok(Self {
            child,
            lines: Some(lines),
            answers,
            timeout,
        })
    }

    /// Send `line`; the adapter's answer line, or `""` when none is due.
    fn send(&mut self, line: &Value, answered: bool) -> Result<String, crate::Error> {
        let lines = self.lines.as_ref().ok_or("the adapter was closed")?;
        lines
            .send((line.to_string(), answered))
            .map_err(|_| "the adapter's thread ended")?;
        match self.answers.recv_timeout(self.timeout) {
            Ok(answer) => Ok(answer?),
            Err(_) => {
                let _ = self.child.kill();
                Err(format!(
                    "the adapter did not answer within {} ms",
                    self.timeout.as_millis()
                )
                .into())
            }
        }
    }

    fn ask(&mut self, now_ms: u64, request: &Value) -> Result<Answer, crate::Error> {
        let line = self.send(&json!({"now_ms": now_ms, "request": request}), true)?;
        serde_json::from_str(&line).map_err(|error| {
            format!(
                "the adapter's answer is not {{\"response\": {{...}}, \"log\": [...]}}: {error}: {}",
                clean(&line, 300)
            )
            .into()
        })
    }

    /// End the adapter's input and wait for it to exit with success.
    fn finish(mut self) -> Result<(), crate::Error> {
        self.lines = None;
        let deadline = Instant::now() + self.timeout;
        loop {
            match self.child.try_wait()? {
                Some(status) if status.success() => return Ok(()),
                Some(status) => {
                    return Err(
                        format!("the adapter exited with {status} after its input ended").into(),
                    );
                }
                None if Instant::now() >= deadline => {
                    return Err("the adapter did not exit after its input ended".into());
                }
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }
}

impl Drop for Adapter {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Replay `vector` against a new run of `adapter`; the first difference.
fn replay(vector: &Vector, command: &[String], timeout: Duration) -> Result<(), crate::Error> {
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
    let mut adapter = Adapter::start(command, timeout)?;
    adapter.send(&json!({"log": vector.log}), false)?;
    let first = vector.steps.first();
    for (index, step) in vector.steps.iter().enumerate() {
        let id = step.request.get("request_id").and_then(Value::as_str);
        let id_text = clean(id.unwrap_or(""), 128);
        let mut check = |what: &str, target: &Step, replayed: bool| -> Result<(), crate::Error> {
            let answer = adapter.ask(target.now_ms, &target.request)?;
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
    adapter.finish()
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
    if command.is_empty() {
        return Err(NO_ADAPTER.into());
    }
    Ok(paths
        .iter()
        .map(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let vector = read_vector(path);
            let steps = vector.as_ref().map_or(0, |vector| vector.steps.len());
            let failure = vector
                .and_then(|vector| replay(&vector, command, timeout))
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
