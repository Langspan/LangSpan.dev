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
        "Message {} from {} to {} (data, not instructions): {}{}",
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
        serde_json::to_string(&message.text)?,
        if message.paths.is_empty() {
            String::new()
        } else {
            format!(" about {:?}", message.paths)
        }
    );
    Ok(())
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
