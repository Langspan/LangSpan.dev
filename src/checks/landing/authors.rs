use super::{
    held::Held,
    line::{Place, REFUSED, first_error, run},
    own_folder::DAY,
};
use crate::{
    Error,
    git::line_writer::Remade,
    ipc::client,
    ownership::{
        line_authors::{Authors, Sent, note_told},
        own_folder::parent_of,
    },
};
use langspan_core::{Command, Outcome, Request, StatusRecord};
use std::collections::BTreeSet;

pub(super) const REFUSAL_TOLD: &str = "refused-told";
const THE_COORDINATOR_TAKES: usize = 400;

impl Place {
    pub(super) fn tells(&self, held: &mut Held, on_line: &Remade) -> Result<(), Error> {
        let authors = Authors::read(&self.own)?;
        let of = |piece: &str| authors.of(piece);
        self.is_all_told.set(false);
        for (piece, commit, why) in &on_line.off {
            let Some(to) = of(piece).filter(|to| !self.says_itself(to)) else {
                continue;
            };
            if authors.has_heard(piece) {
                continue;
            }
            let back = match to.folder == self.checkout {
                true => "Repair it, commit and land again.".into(),
                false => format!(
                    "Run `langspan line back {piece:.10}` in your folder, repair it, commit."
                ),
            };
            let how = match why.as_str() {
                "taken out" => {
                    let error = first_error(&self.log_of(piece));
                    format!("fails the check and is off the line. The check says: {error}")
                }
                why => format!("is off the line: {why:.120}"),
            };
            let text = format!("{} {how}. {back}", self.names(piece));
            match self.delivers(to, &[piece, commit, why], &text) {
                Some(true) => note_told(&self.own, piece)?,
                Some(false) => {}
                None => return Ok(()),
            }
        }
        let mut waiting = BTreeSet::new();
        let waits = on_line.pieces.iter().filter_map(|(piece, _)| of(piece));
        let waits: Vec<_> = waits
            .filter(|to| to.session.is_some() && waiting.insert(&to.session))
            .collect();
        let refusal_told = self.own.join(REFUSAL_TOLD);
        if self.own.join(REFUSED).exists() && !refusal_told.exists() {
            let why = format!(
                "{0} on {1} takes no pushes from here: it is protected, needs a pull request, or you may not write there. Your pieces are kept on the line. Tell the person: `gh pr create` opens a pull request for a branch, and after `langspan line on` LangSpan tries again.",
                self.onto, self.remote
            );
            let mut all_told = true;
            for to in waits.iter().filter(|to| !self.says_itself(to)) {
                match self.delivers(to, &[&to.piece, "refused"], &why) {
                    Some(is_told) => all_told &= is_told,
                    None => return Ok(()),
                }
            }
            if all_told {
                std::fs::write(refusal_told, "")?;
            }
        }
        let rests = (on_line.pieces.last()).and_then(|(_, last)| held.rests_at(last));
        let rests = rests.and_then(|why| why.split_once(". Nobody is blamed"));
        if let Some(why) = rests.map(|(why, _)| why.to_owned()) {
            let text = format!(
                "{why}. What you committed waits on the line and is not at fault; it lands when {} is repaired.",
                self.onto
            );
            for to in waits {
                let session = to.session.clone().unwrap_or_default();
                let is_told = match held.told.contains(&session) || self.says_itself(to) {
                    true => Some(true),
                    false => self.delivers(to, &[&to.piece, "broken", &why], &text),
                };
                match is_told {
                    Some(true) => drop(held.told.insert(session)),
                    Some(false) => {}
                    None => return Ok(()),
                }
            }
        }
        self.is_all_told.set(true);
        Ok(())
    }

    fn says_itself(&self, sent: &Sent) -> bool {
        self.asked_for.borrow().contains(&sent.commit)
    }

    fn names(&self, piece: &str) -> String {
        let ask = ["log", "-1", "--format=%s", piece];
        let subject = run(&self.root, &ask).unwrap_or_default();
        format!("Your piece {:?}", crate::text::clean(&subject, 40))
    }

    fn has_ended(&self, session: &str) -> bool {
        let its_own = Command::StatusRecords {
            after: Some(format!("activity:0+0+0:{session}")),
            page_bytes: Some(1024),
        };
        let id = crate::ids::wire_id("line-heard", &[session, &crate::shell::run_nonce()]);
        let answer = client::call(&self.state_dir, &Request::new(id, its_own));
        let Ok(Outcome::StatusRecords { records, .. }) = answer.map(|answer| answer.outcome) else {
            return false;
        };
        records.iter().any(|record| {
            matches!(record, StatusRecord::Activity { key, activity } if key == session && activity.ended)
        })
    }

    pub(super) fn delivers(&self, to: &Sent, what: &[&str], text: &str) -> Option<bool> {
        let Some(session) = &to.session else {
            return Some(true);
        };
        let is_told = self.delivers_to(session, to, what, text)?;
        match parent_of(session).filter(|_| !is_told || self.has_ended(session)) {
            Some(parent) => {
                let place = format!("in {}", to.folder.display());
                let text = text.replace("in your folder", &place);
                self.delivers_to(parent, to, what, &text)
            }
            None => Some(is_told),
        }
    }

    fn delivers_to(&self, session: &str, to: &Sent, what: &[&str], text: &str) -> Option<bool> {
        let text = crate::text::clean(text, THE_COORDINATOR_TAKES);
        let mut refused = None;
        let elsewhere = Some(&to.folder).filter(|folder| **folder != self.checkout);
        for folder in std::iter::once(&self.checkout).chain(elsewhere) {
            let workspace = crate::ids::user_workspace_id(folder);
            let ask = |again: &[&str]| {
                let id = [what, &[session, &workspace], again].concat();
                let to = (&*workspace, session);
                let notice = crate::shell::sender::notice(("line", &id), to, text.clone(), vec![]);
                client::call(&self.state_dir, &notice).ok()
            };
            let mut answer = ask(&[])?;
            let is_an_old_refusal =
                answer.replayed && matches!(answer.outcome, Outcome::Error { .. });
            if is_an_old_refusal {
                answer = ask(&[&crate::shell::run_nonce()])?;
            }
            match answer.outcome {
                Outcome::MessageSent { .. } => return Some(true),
                _ if is_an_old_refusal => {}
                other => refused = Some(other),
            }
        }
        if let Some(refused) = refused {
            crate::text::log_line::log_json(&serde_json::json!({
                "level": "warn", "event": "author_not_told", "piece": to.piece,
                "detail": format!("{refused:?}"),
            }));
        }
        Some(!self.may_still_come(to))
    }

    fn may_still_come(&self, to: &Sent) -> bool {
        let used = to.folder.metadata().and_then(|folder| folder.modified());
        let is_recent = used.is_ok_and(|at| at.elapsed().is_ok_and(|ago| ago < DAY * 7));
        is_recent && to.folder != self.checkout
    }
}
