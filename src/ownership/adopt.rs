use crate::{
    ownership::{uncommitted, worktree::left_sessions},
    protocol::Request,
};
use langspan_core::{AdoptReason, Command, Outcome};
use serde::Serialize;
use std::{path::Path, time::Instant};

#[derive(Debug, Clone, Serialize)]
pub struct AdoptReport {
    pub result: &'static str,
    pub session_id: String,
    pub from: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<AdoptReason>,
    pub paths: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub live: Vec<String>,
}

impl AdoptReport {
    pub fn text(&self) -> String {
        let mut text = match self.result {
            "adopted" => format!(
                "Session {} adopted the uncommitted work of ended session {}.",
                self.session_id, self.from
            ),
            _ => format!(
                "Session {} had already adopted the work of session {}.",
                self.session_id, self.from
            ),
        };
        text.push_str(&match &self.reason {
            Some(AdoptReason::Handoff { message_id }) => {
                format!(" Reason: its message {message_id} to this session.")
            }
            Some(AdoptReason::SameTask {}) => {
                " Reason: both sessions have the same task line.".into()
            }
            None => " No handoff or shared task line links the two sessions; the choice was yours."
                .into(),
        });
        if self.paths.is_empty() {
            text.push_str(" No journaled lines of it were left to credit.");
        } else {
            text.push_str(&format!(
                " Its lines in {} file(s) are now this session's: {}. `langspan status --mine` lists them, and `langspan commit --mine` commits them; lines another session also wrote stay shared.",
                self.paths.len(),
                self.paths.join(", ")
            ));
        }
        if !self.live.is_empty() {
            text.push_str(&format!(
                " Its subagent(s) {} have not ended, so their lines stay theirs.",
                self.live.join(", ")
            ));
        }
        text
    }
}

pub fn adopt(
    state_dir: &Path,
    request_id: &str,
    sender: &crate::shell::sender::Sender,
    from: &str,
    deadline: Instant,
) -> Result<AdoptReport, crate::Error> {
    let (session_id, _) = sender.named()?;
    adopt_if(state_dir, request_id, session_id, from, false, deadline)?
        .map_err(|(code, message)| format!("{code}: {message}").into())
}

const NOT_TAKEN: [&str; 5] = [
    "different_task",
    "session_live",
    "already_adopted",
    "other_workspace",
    "session_not_found",
];

pub fn adopt_same_task(
    state_dir: &Path,
    root: &Path,
    sender: &crate::shell::sender::Sender,
    deadline: Instant,
) -> Result<Vec<AdoptReport>, crate::Error> {
    let (session_id, _) = sender.named()?;
    let mut adopted = Vec::new();
    for from in left_sessions(state_dir, root, session_id, deadline) {
        let request_id = crate::ids::wire_id("adopt-same-task", &[session_id, &from]);
        match adopt_if(state_dir, &request_id, session_id, &from, true, deadline)? {
            Ok(report) => adopted.push(report),
            Err((code, _)) if NOT_TAKEN.contains(&code.as_str()) => {}
            Err((code, message)) => return Err(format!("{code}: {message}").into()),
        }
    }
    Ok(adopted)
}

fn adopt_if(
    state_dir: &Path,
    request_id: &str,
    session_id: &str,
    from: &str,
    same_task: bool,
    deadline: Instant,
) -> Result<Result<AdoptReport, (String, String)>, crate::Error> {
    let request = Request::new(
        request_id,
        Command::Adopt {
            session_id: session_id.into(),
            from: from.into(),
            same_task,
        },
    );
    let response = crate::ipc::client::call_until(state_dir, &request, deadline)?;
    let (adoption, root, recorded, live, earlier, kept) = match response.outcome {
        Outcome::Adopted {
            adoption,
            root,
            recorded,
            live,
            earlier,
            kept,
        } => (adoption, root, recorded, live, earlier, kept),
        Outcome::Error { code, message } => return Ok(Err((code, message))),
        other => return Err(format!("the coordinator answered {other:?}").into()),
    };
    let stay: Vec<String> = live.iter().chain(&kept).cloned().collect();
    let sources = std::iter::once(from).chain(earlier.iter().map(String::as_str));
    let paths = uncommitted::credit_adopted(state_dir, Path::new(&root), sources, &stay, session_id)
        .map_err(|error| {
            format!(
                "the adoption is recorded, but its lines could not all be credited ({error}); run `langspan adopt {from}` again"
            )
        })?;
    Ok(Ok(AdoptReport {
        result: if recorded {
            "adopted"
        } else {
            "already_adopted"
        },
        session_id: adoption.session_id,
        from: adoption.from,
        reason: adoption.reason,
        paths,
        live,
    }))
}
