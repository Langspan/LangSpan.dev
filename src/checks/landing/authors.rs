use super::{
    held::Held,
    line::{Place, REFUSED, first_error, run},
};
use crate::{
    Error,
    git::line_writer::Remade,
    ipc::client,
    ownership::line_authors::{Authors, Sent, note_told},
};
use std::collections::BTreeSet;

pub(super) const REFUSAL_TOLD: &str = "refused-told";
const THE_COORDINATOR_TAKES: usize = 400;

impl Place {
    pub(super) fn tells(&self, held: &mut Held, on_line: &Remade) -> Result<(), Error> {
        let authors = Authors::read(&self.own);
        let of = |piece: &str| authors.of(piece);
        self.is_all_told.set(false);
        for (piece, commit, why) in &on_line.off {
            let Some(to) = of(piece).filter(|to| !self.says_itself(to)) else {
                continue;
            };
            if authors.has_heard(piece) {
                continue;
            }
            let back = match to.folder == self.root {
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
            if !self.delivers(to, &[piece, commit, why], &text) {
                return Ok(());
            }
            note_told(&self.own, piece)?;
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
            for to in waits.iter().filter(|to| !self.says_itself(to)) {
                if !self.delivers(to, &[&to.piece, "refused"], &why) {
                    return Ok(());
                }
            }
            std::fs::write(refusal_told, "")?;
        }
        let rests = (on_line.pieces.last()).and_then(|(_, last)| held.rests_at(last));
        if let Some((why, _)) = rests.and_then(|why| why.split_once(". Nobody is blamed")) {
            let text = format!(
                "{why}. What you committed waits on the line and is not at fault; it lands when {} is repaired.",
                self.onto
            );
            for to in waits {
                let session = to.session.clone().unwrap_or_default();
                let has_heard = held.told.contains(&session) || self.says_itself(to);
                if !has_heard && !self.delivers(to, &[&to.piece, "broken"], &text) {
                    return Ok(());
                }
                held.told.insert(session);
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

    fn delivers(&self, to: &Sent, what: &[&str], text: &str) -> bool {
        let Some(session) = &to.session else {
            return true;
        };
        let home = crate::ids::user_workspace_id(&self.root);
        let workspace = crate::ids::user_workspace_id(&to.folder);
        let there = session
            .split_once('.')
            .filter(|_| workspace != home)
            .and_then(|(tool, host)| {
                let there = crate::ids::workspace_session(host, &workspace)?;
                Some((workspace, format!("{tool}.{there}")))
            });
        let (mut heard, mut answers) = (false, Vec::new());
        for (workspace, to) in there.into_iter().chain([(home, session.clone())]) {
            let fields = [what, &[&*to]].concat();
            let to = (&*workspace, &*to);
            let text = crate::text::clean(text, THE_COORDINATOR_TAKES);
            let notice = crate::shell::sender::notice(("line", &fields), to, text, vec![]);
            let Ok(answer) = client::call(&self.state_dir, &notice) else {
                return false;
            };
            heard |= matches!(answer.outcome, langspan_core::Outcome::MessageSent { .. });
            answers.push(answer.outcome);
        }
        if !heard {
            crate::text::log_line::log_json(&serde_json::json!({
                "level": "warn", "event": "author_not_told", "piece": to.piece,
                "detail": format!("{answers:?}"),
            }));
        }
        true
    }
}
