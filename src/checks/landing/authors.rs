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
        own_folder::{parent_of, unfinished},
    },
};
use langspan_core::{Command, Outcome, Request, StatusRecord};
use std::collections::BTreeSet;

pub(super) const REFUSAL_TOLD: &str = "refused-told";
const THE_COORDINATOR_TAKES: usize = 400;

enum Recipient {
    Author,
    Parent(String),
    NextSession,
}

impl Place {
    pub(super) fn tells(&self, held: &mut Held, on_line: &Remade) -> Result<(), Error> {
        let authors = Authors::read(&self.own)?;
        let of = |piece: &str| authors.of(piece);
        self.is_all_told.set(false);
        unfinished::retain(&self.own, &on_line.off);
        for (piece, commit, why) in &on_line.off {
            let Some(to) = of(piece).filter(|to| !self.says_itself(to)) else {
                continue;
            };
            if authors.has_heard(piece) || unfinished::piece_note(&self.own, piece).exists() {
                continue;
            }
            let Some(recipient) = self.recipient(to) else {
                return Ok(());
            };
            if matches!(recipient, Recipient::NextSession) {
                self.leaves_it_to_the_next(piece, to, why)?;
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
            let subject = crate::text::clean(&self.subject(piece), 40);
            let text = format!("Your piece {subject:?} {how}. {back}");
            let what = [piece.as_str(), commit, why];
            let delivery = match recipient {
                Recipient::Parent(parent) => self.tells_parent(&parent, to, &what, &text),
                _ => self.delivers(to, &what, &text),
            };
            match delivery {
                Some(true) => match self.recipient(to) {
                    Some(Recipient::NextSession) => self.leaves_it_to_the_next(piece, to, why)?,
                    Some(_) => note_told(&self.own, piece)?,
                    None => return Ok(()),
                },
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

    fn leaves_it_to_the_next(&self, piece: &str, to: &Sent, why: &str) -> Result<(), Error> {
        let how = match why {
            "taken out" => {
                let lines = super::gate_log::failure_lines(&self.log_of(piece));
                let error = lines.into_iter().next().unwrap_or_default();
                format!("fails the check and is off the line. The check says: {error}")
            }
            why => format!("is off the line: {}", crate::text::redact::redact(why)),
        };
        unfinished::refused(&self.own, to, &self.subject(piece), &how)
    }

    fn says_itself(&self, sent: &Sent) -> bool {
        self.asked_for.borrow().contains(&sent.commit)
    }

    fn subject(&self, piece: &str) -> String {
        let ask = ["log", "-1", "--format=%s", piece];
        run(&self.root, &ask).unwrap_or_default()
    }

    fn recipient(&self, to: &Sent) -> Option<Recipient> {
        let Some(author) = &to.session else {
            return Some(Recipient::Author);
        };
        let mut current = Some(author.clone());
        let mut seen = BTreeSet::new();
        let deadline = super::line::soon();
        while let Some(id) = &current {
            if !seen.insert(id.clone()) {
                break;
            }
            let known = client::records_of(
                &["session", "session_liveness", "activity"],
                &BTreeSet::from([id.as_str()]),
                client::asking(&self.state_dir, deadline),
            )
            .ok()?;
            let ended = known.activity().get(id).is_some_and(|a| a.ended)
                || known
                    .session_liveness()
                    .get(id)
                    .is_some_and(|l| l.status == langspan_core::LivenessStatus::Exited);
            let session = known.sessions().get(id);
            let is_known = session.is_some() || parent_of(id).is_none();
            if !ended && id == author && is_known {
                return Some(Recipient::Author);
            }
            if !ended && session.is_some() {
                return Some(Recipient::Parent(id.clone()));
            }
            current = session
                .and_then(|s| s.parent.clone())
                .or_else(|| parent_of(id).map(str::to_owned));
        }
        Some(Recipient::NextSession)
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
            Some(parent) => self.tells_parent(parent, to, what, text),
            None => Some(is_told),
        }
    }

    fn tells_parent(&self, parent: &str, to: &Sent, what: &[&str], text: &str) -> Option<bool> {
        let place = format!("in {}", to.folder.display());
        self.delivers_to(parent, to, what, &text.replace("in your folder", &place))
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
