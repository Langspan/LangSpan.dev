use crate::client::{ClientError, call_until};
use crate::protocol::{Request, Response};
use langspan_core::{Command, ErrorCode, Outcome};
use std::{
    path::Path,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(crate) struct HookDeadline {
    pub(crate) by: Instant,
    pre_tool: bool,
}

impl From<Instant> for HookDeadline {
    fn from(by: Instant) -> Self {
        Self::new(by, false)
    }
}

impl HookDeadline {
    pub(crate) fn new(by: Instant, pre_tool: bool) -> Self {
        Self { by, pre_tool }
    }

    pub(crate) fn call(self, state: &Path, request: &Request) -> Result<Response, ClientError> {
        let mut reconcile = matches!(request.command, Command::AdmitTool { .. });
        let mut backoff = Duration::from_millis(10);
        loop {
            let reply = call_until(state, request, self.by);
            let retry = match &reply {
                Ok(response) => matches!(&response.outcome, Outcome::Error { code, .. }
                    if code == ErrorCode::CoordinationUnavailable.as_str()),
                Err(ClientError::Unavailable(_)) => std::mem::take(&mut reconcile),
                Err(_) => false,
            };
            if !self.pre_tool || !retry {
                return reply;
            }
            crate::process::bounded::wait_for_deadline((Instant::now() + backoff).min(self.by));
            if Instant::now() >= self.by {
                return reply;
            }
            backoff = (backoff * 2).min(Duration::from_millis(50));
        }
    }
}
