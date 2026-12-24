//! The person's yes to landing, asked in the dialog of the tool they work in.

use super::{McpAdapter, args::args_structs, frame::within_one_frame};
use crate::checks::landing::{
    consent::{Question, Standing, THEN, standing},
    workspace_root,
};
use rmcp::{
    ErrorData, RoleServer,
    handler::server::{
        tool::{InputResponses, RequestState},
        wrapper::Parameters,
    },
    model::{
        CallToolResponse, CallToolResult, ClientResult, ElicitRequest, ElicitRequestParams,
        ElicitResult, ElicitationAction, InputRequest, InputRequiredResult, ProtocolVersion,
        ServerRequest,
    },
    schemars::{self, JsonSchema},
    service::{PeerRequestOptions, RequestContext},
    tool, tool_router,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

const OPEN_FOR: Duration = Duration::from_secs(10 * 60);
/// Codex declines by itself, unseen, when its approvals are set to never.
const READ_IN: Duration = Duration::from_secs(1);
const FIELD: &str = "agree";
const YES: &str = "Yes";

type Open = (Question, Instant);

/// What this session asked, by repository; `None` once it is over.
pub(super) type Asked = Mutex<BTreeMap<PathBuf, Option<Open>>>;

args_structs! {
    struct AskToLandArgs {
        /// Caller-owned identity of this call, returned with the result.
        request_id: String,
        workspace_id: String,
    }
}

#[derive(PartialEq)]
enum Answer {
    Yes,
    No,
    None,
}

fn answer(result: Option<ElicitResult>, since: Instant) -> Answer {
    let read_in = crate::text::test_setting::at_most("LANGSPAN_TEST_READ_IN_MS", READ_IN);
    let Some(result) = result.filter(|_| since.elapsed() >= read_in) else {
        return Answer::None;
    };
    let chosen = result
        .content
        .as_ref()
        .and_then(|all| all.get(FIELD)?.as_str());
    match (result.action, chosen) {
        (ElicitationAction::Accept, Some(YES)) => Answer::Yes,
        (ElicitationAction::Accept, Some(_)) | (ElicitationAction::Decline, _) => Answer::No,
        _ => Answer::None,
    }
}

fn form(text: &str) -> Result<ElicitRequest, ErrorData> {
    let params: ElicitRequestParams = serde_json::from_value(json!({
        "mode": "form",
        "message": text,
        "requestedSchema": {
            "type": "object",
            "properties": {FIELD: {
                "type": "string",
                "title": "Agree?",
                "description": THEN,
                "enum": ["No", YES],
            }},
            "required": [FIELD],
        },
    }))
    .map_err(|why| ErrorData::internal_error(why.to_string(), None))?;
    Ok(ElicitRequest::new(params))
}

impl McpAdapter {
    fn asked(&self) -> std::sync::MutexGuard<'_, BTreeMap<PathBuf, Option<Open>>> {
        self.asked.lock().unwrap_or_else(|held| held.into_inner())
    }

    async fn ends(
        &self,
        root: PathBuf,
        question: Question,
        answer: Answer,
    ) -> (&'static str, String) {
        let gone = "Nobody answered the question, or the tool answered it unseen. Do not ask again in this session: the person can run `langspan line on`, in a terminal of their own.";
        if answer == Answer::None {
            return ("not_answered", gone.into());
        }
        let yes = answer == Answer::Yes;
        let stored = tokio::task::spawn_blocking(move || {
            question.answer(yes).map_err(|why| why.to_string())
        });
        match stored.await {
            Ok(Ok(said)) => (if yes { "agreed" } else { "declined" }, said),
            Ok(Err(why)) => {
                self.asked().remove(&root);
                ("not_stored", why)
            }
            Err(why) => ("not_stored", why.to_string()),
        }
    }
}

#[tool_router(router = landing_router, vis = "pub(super)")]
impl McpAdapter {
    #[tool(
        description = "Ask the person whether LangSpan may check and push finished work in this repository. LangSpan writes the question and shows it in your tool's own dialog; only the person can answer it, and you cannot answer or word it. Call it once, when LangSpan says that the person has not agreed yet. result: agreed, declined (do not ask again), not_answered (do not ask again in this session), not_stored (something changed while the question was open: call again), or terminal (your tool shows no such question: give the person the command in `message`)."
    )]
    async fn langspan_ask_to_land(
        &self,
        Parameters(args): Parameters<AskToLandArgs>,
        RequestState(state): RequestState,
        InputResponses(responses): InputResponses,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let request_id = args.request_id;
        let says = |(result, message): (&str, String)| {
            let said = json!({"result": result, "message": message, "request_id": request_id});
            let said = CallToolResult::structured(said);
            Ok(CallToolResponse::from(within_one_frame(said, &request_id)))
        };
        if let Some(root) = state.map(PathBuf::from) {
            let open = self.asked().get_mut(&root).and_then(Option::take);
            let Some((question, since)) = open else {
                return says(("not_answered", "no such question is open".into()));
            };
            let result = responses.and_then(|mut all| all.remove(FIELD));
            let result = result.and_then(|result| serde_json::from_value(result).ok());
            return says(self.ends(root, question, answer(result, since)).await);
        }
        let state_dir = self.state_dir.clone();
        let looked = tokio::task::spawn_blocking(move || {
            let root = workspace_root(&state_dir, &args.workspace_id)?;
            let nobody_there = crate::process::host_is_an_agents();
            standing(&state_dir, &root, false).map(|standing| (standing, nobody_there))
        });
        let (question, nobody_there) = match looked.await {
            Ok(Ok((Standing::Asks(question), nobody_there))) => (question, nobody_there),
            Ok(Ok((Standing::Agreed, _))) => {
                return says(("agreed", "The person has agreed already.".into()));
            }
            Ok(Ok((Standing::Cannot(why), _))) => return says(("not_asked", why)),
            Ok(Err(why)) => return says(("not_asked", why.to_string())),
            Err(why) => return says(("not_asked", why.to_string())),
        };
        let root = question.root.clone();
        let command = format!(
            "The person runs this in a terminal of their own: cd {} && langspan line on",
            crate::hosts::vendor::quote(&root.to_string_lossy())
        );
        if nobody_there {
            let why = "Another agent started this tool, so the answer would not be the person's.";
            return says(("terminal", format!("{why} {command}")));
        }
        let can_ask = context
            .client_capabilities()
            .and_then(|all| all.elicitation);
        if !can_ask.is_some_and(|can| can.form.is_some() || can.url.is_none()) {
            return says((
                "terminal",
                format!("This tool cannot show the question. {command}"),
            ));
        }
        let Some(dialog) = &question.dialog else {
            let why = "The branch or the address is too long for a dialog.";
            return says(("terminal", format!("{why} {command}")));
        };
        let request = form(dialog)?;
        let since = Instant::now();
        let is_new = context
            .protocol_version()
            .is_some_and(|version| version >= ProtocolVersion::V_2026_07_28);
        {
            let mut asked = self.asked();
            if asked.contains_key(&root) {
                let why = "This session has asked already. Do not ask again.";
                return says(("not_answered", format!("{why} {command}")));
            }
            if is_new {
                asked.insert(root.clone(), Some((question, since)));
                let asks = [(FIELD.to_owned(), InputRequest::Elicitation(request))];
                let state = root.to_string_lossy().into_owned();
                let asks = InputRequiredResult::new(Some(asks.into()), Some(state));
                return Ok(asks.into());
            }
            asked.insert(root.clone(), None);
        }
        let options = PeerRequestOptions::with_timeout(OPEN_FOR);
        let request = ServerRequest::ElicitRequest(request);
        let result = match context
            .peer
            .send_request_with_option(request, options)
            .await
        {
            Ok(sent) => match sent.await_response().await {
                Ok(ClientResult::ElicitResult(result)) => Some(result),
                _ => None,
            },
            Err(_) => None,
        };
        says(self.ends(root, question, answer(result, since)).await)
    }
}
