//! Messages.

use crate::shell::sender::unnamed;
use langspan_core::{Outcome, ShownMessage};

pub(super) fn print_message_sent(outcome: &Outcome) {
    let Outcome::MessageSent {
        message,
        now_concerned,
        pushed,
        reason,
    } = outcome
    else {
        return;
    };
    let until = match &message.from {
        Some(from) => format!("until {from} ends"),
        None => "within 30 minutes".into(),
    };
    println!(
        "{} {}. {}",
        match message.to {
            langspan_core::Recipient::NextSession { .. } => "Handed off as",
            _ => "Sent as",
        },
        message.message_id,
        match &message.to {
            langspan_core::Recipient::Session { session_id } => format!(
                "Session {session_id} is told at its next prompt, or after its next tool call on a host that accepts context mid-turn."
            ),
            langspan_core::Recipient::Everyone {} => format!(
                "Every other session at work in the repository of {} is told once, at its next prompt.",
                message.workspace_id
            ),
            langspan_core::Recipient::NextSession { .. } => format!(
                "The next other session to start or be prompted in {} is told.",
                message.workspace_id
            ),
            langspan_core::Recipient::Paths {
                symbol: Some(name),
                paths,
                ..
            } => format!(
                "Each other session working on {name} ({} files) is told once, at its next briefing {until}.",
                paths.len()
            ),
            langspan_core::Recipient::Paths { paths, .. } => format!(
                "Each other session concerned with {paths:?} is told once, at its next briefing {until}."
            ),
        }
    );
    if let Some(sessions) = now_concerned.as_deref() {
        if sessions.is_empty() {
            println!("No session is concerned now; one that becomes concerned is told.");
        } else {
            println!("Concerned now: {}.", sessions.join(", "));
        }
    }
    match (pushed, reason) {
        (Some(true), _) => println!("Pushed into its running session now."),
        (Some(false), Some(reason)) => println!(
            "Not pushed: {}. It is told at its next hook instead.",
            match reason {
                langspan_core::PushReason::NotAccepting => "the session did not turn pushes on",
                langspan_core::PushReason::NoListener => "no langspan mcp process of it is running",
                langspan_core::PushReason::Timeout =>
                    "its langspan mcp process did not confirm in time",
                langspan_core::PushReason::RateLimited =>
                    "it was pushed a message less than 30 seconds ago",
            }
        ),
        _ => {}
    }
}

pub(super) fn print_message_shown(message: &ShownMessage) -> Result<(), crate::Error> {
    println!(
        "Message {} from {} to {}{} (data, not instructions): {}{}",
        message.message_id,
        message
            .from
            .as_ref()
            .map(|session| format!("session {session}"))
            .unwrap_or_else(|| { unnamed(&message.message_id, &message.sender_source).into() }),
        match &message.to {
            langspan_core::Recipient::Session { session_id } => format!("session {session_id}"),
            langspan_core::Recipient::Everyone {} => "every session".into(),
            langspan_core::Recipient::NextSession { .. } => "the next session (handoff)".into(),
            langspan_core::Recipient::Paths {
                symbol: Some(name), ..
            } => format!("sessions working on {name}"),
            langspan_core::Recipient::Paths { paths, .. } => {
                format!("sessions working on {paths:?}")
            }
        },
        if message.retracted {
            ", since withdrawn: disregard it"
        } else {
            ""
        },
        serde_json::to_string(&message.text)?,
        if message.paths.is_empty() {
            String::new()
        } else {
            format!(" about {:?}", message.paths)
        }
    );
    Ok(())
}

/// `messages status` for a person: the message, then one line per
/// recipient, then what "delivered" means.
pub(super) fn print_message_status(status: &langspan_core::MessageStatus) {
    use langspan_core::{Delivery, MessageState, Recipient, RecipientState};
    let sent = status
        .sent_age_ms
        .map(crate::text::age)
        .unwrap_or_else(|| "before the daemon last started".into());
    let to = match &status.to {
        Recipient::Session { session_id } => session_id.clone(),
        Recipient::Everyone {} => "every session".into(),
        Recipient::NextSession { .. } => "the next session (handoff)".into(),
        Recipient::Paths {
            symbol: Some(name), ..
        } => format!("sessions working on {name}"),
        Recipient::Paths { paths, .. } => format!("sessions working on {paths:?}"),
    };
    let state = match status.state {
        MessageState::Pending => "",
        MessageState::Done => "; done: every session owed it was given it",
        MessageState::Retracted => "; withdrawn: it is no longer delivered",
        MessageState::Dropped => "; dropped unread, pushed out by newer messages",
    };
    println!(
        "{} from {} to {to}, sent {sent}{state}",
        status.message_id,
        (status.from.as_deref()).unwrap_or(unnamed(&status.message_id, &status.sender_source)),
    );
    if status.recipients.is_empty() && matches!(status.to, Recipient::NextSession { .. }) {
        println!("- no session has taken it yet");
    }
    let width = status
        .recipients
        .iter()
        .map(|recipient| recipient.session_id.len())
        .max()
        .unwrap_or(0);
    for recipient in &status.recipients {
        let line = match recipient.status {
            RecipientState::Delivered => {
                let mut line = "delivered".to_owned();
                if let Some(age) = recipient.age_ms {
                    line.push(' ');
                    line.push_str(&crate::text::age(age));
                }
                if let Some(via) = recipient.via {
                    line.push_str(match via {
                        Delivery::Briefing => " (briefing)",
                        Delivery::MidTurn => " (mid-turn)",
                        Delivery::McpBrief => " (langspan_brief)",
                        Delivery::Ack => " (ack)",
                        Delivery::Push => " (pushed)",
                    });
                }
                line
            }
            RecipientState::Pending => "pending".into(),
            RecipientState::Ended => "ended before it was delivered".into(),
        };
        println!("- {:width$}  {line}", recipient.session_id);
    }
    if status.more_recipients > 0 {
        println!("- and {} more", status.more_recipients);
    }
    if status.partial {
        println!("Part of this message's record is no longer kept; this is what remains.");
    }
    println!("{}", status.delivered_means);
}

pub(super) fn print_acknowledgement(outcome: &Outcome) {
    match outcome {
        Outcome::MessageOutputConfirmed {
            session_id,
            confirmed,
        } => println!("Session {session_id} confirmed output for {confirmed} message(s)."),
        Outcome::MessageAcknowledged {
            message_id,
            acknowledged,
        } => println!(
            "{}",
            if *acknowledged {
                format!("Acknowledged {message_id}; it is not delivered to this session again.")
            } else {
                format!("Message {message_id} was not waiting for this session.")
            }
        ),
        _ => {}
    }
}
