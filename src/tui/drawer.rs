use ratatui::{
    Frame,
    layout::Rect,
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};

use super::{
    model::{App, State, Worker},
    shell::{column, panel, pluralize, truncate_middle, width},
};

fn split(body: Rect, app: &App) -> u16 {
    match app.layout {
        1 => (u32::from(body.width) * 60 / 100) as u16,
        _ => body.width / 2,
    }
}

fn selected(app: &App) -> Option<usize> {
    app.visible()
        .get(app.selection)
        .copied()
        .filter(|_| app.expanded)
}

pub(super) fn content(body: Rect, app: &App, wide: bool) -> Rect {
    match selected(app) {
        Some(_) if wide => column(body, 0, split(body, app)),
        _ => body,
    }
}

pub(super) fn render(frame: &mut Frame, body: Rect, app: &App, wide: bool) {
    let Some(id) = selected(app) else {
        return;
    };
    let Some(worker) = app.data().workers.get(id) else {
        return;
    };
    let rect = if wide {
        column(body, split(body, app), body.width)
    } else {
        frame.render_widget(Clear, body);
        let w = body.width.saturating_sub(8);
        let h = body.height.min(17);
        Rect::new(
            body.x + (body.width - w) / 2,
            body.y + (body.height - h) / 2,
            w,
            h,
        )
    };
    frame.render_widget(Clear, rect);
    let file = worker.display_file();
    let title = match (app.layout, worker.wait_symbol()) {
        (1, Some(symbol)) => format!("uses {symbol}"),
        _ if !file.is_empty() => truncate_middle(file, usize::from(rect.width.saturating_sub(5))),
        _ => worker.display_name().to_owned(),
    };
    let inner = panel(frame, rect, &title, app.palette.focus(matches!(0, 1)));
    let lines = wrap(details(app, id, worker, inner.width.into()), inner.width);
    let last = lines.len().saturating_sub(inner.height.into());
    let scroll = (last * usize::from(app.detail_scroll) / 4) as u16;
    frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), inner);
}

fn joined(mut names: Vec<&str>) -> String {
    match names.pop() {
        None => String::new(),
        Some(last) if names.is_empty() => last.into(),
        Some(last) if names.len() == 1 => format!("{} and {last}", names.join("")),
        Some(last) => format!("{}, and {last}", names.join(", ")),
    }
}

fn explain(app: &App, worker: &Worker, waiting: &[&str], room: usize) -> String {
    let name = worker.display_name();
    let raw_file = worker.display_file();
    let file = if width(raw_file) + width(name) + 12 > room {
        raw_file.rsplit('/').next().unwrap_or(raw_file)
    } else {
        raw_file
    };
    if let Some(edge) = worker.wait {
        let owner = app
            .data()
            .workers
            .get(edge.owner)
            .map(Worker::display_name)
            .unwrap_or("another agent");
        if let Some(symbol) = worker.wait_symbol() {
            return format!(
                "{name} uses {symbol}, which {owner} is changing. {name} paused so its build won't break."
            );
        }
        return format!("{name} is waiting for {owner} to finish editing {file}.");
    }
    let reason = worker.error.as_deref().unwrap_or("A test failed");
    let mut text = match worker.state {
        State::Moving if file.is_empty() => format!("{name} is working in this workspace."),
        State::Moving => format!("{name} is editing {file}."),
        State::Idle => format!("{name} is idle in this workspace."),
        State::Hold => match worker.sensitive_change() {
            Some(blast) => format!("{name} needs your OK because this change {blast}."),
            None => match worker.live.wait_kind {
                Some(langspan_core::WaitKind::Permission) => {
                    format!("{name} is waiting on a permission prompt.")
                }
                Some(langspan_core::WaitKind::Question) => {
                    format!("{name} asked a question and is waiting for you.")
                }
                _ => format!("{name} needs your OK."),
            },
        },
        State::Stalled => format!(
            "{name} has been stuck for {}{}.",
            pluralize(worker.minutes_in_stage as u32, "minute", "minutes"),
            if worker.tokens_per_min > 0 {
                " and is still using tokens"
            } else {
                ""
            }
        ),
        State::Failed => format!(
            "Checks failed for {name}. {}.",
            reason.split(" in ").next().unwrap_or(reason)
        ),
        State::Settled => format!("{name} finished work on {file}."),
        State::Soaking => format!("{name} is watching {file} after the checks passed."),
        State::Waiting => format!("{name} is waiting to continue work on {file}."),
    };
    if !waiting.is_empty() {
        let verb = if waiting.len() == 1 { "waits" } else { "wait" };
        text.push_str(&format!(
            " {} {verb} until it finishes.",
            joined(waiting.to_vec())
        ));
    }
    text
}

fn details(app: &App, id: usize, worker: &Worker, room: usize) -> Vec<Line<'static>> {
    let workers = &app.data().workers;
    let waiting: Vec<&str> = workers
        .iter()
        .filter(|child| child.wait.is_some_and(|edge| edge.owner == id))
        .map(Worker::display_name)
        .collect();
    let mut lines = vec![Line::from(explain(app, worker, &waiting, room)).bold()];
    if let Some(blast) = worker.sensitive_change() {
        lines.push(Line::from(format!("Sensitive change · {blast}")));
    }
    lines.push(Line::from("─".repeat(room)).dim());
    let mut field = |key: &str, value: String| {
        lines.push(Line::from(format!("{key:<12} {value}")));
    };
    if !waiting.is_empty() {
        field("waiting", joined(waiting));
    }
    let file = worker.display_file();
    if !file.is_empty() {
        field("file", truncate_middle(file, room.saturating_sub(13)));
    }
    if let Some(symbol) = worker.wait_symbol().or_else(|| worker.display_symbol()) {
        field("symbol", symbol.to_owned());
    }
    if let Some(edge) = worker.wait {
        let owner = workers
            .get(edge.owner)
            .map(Worker::display_name)
            .unwrap_or("another agent");
        field("with", owner.to_owned());
    }
    for proof in &worker.proofs {
        let mark = if proof.passed { '✓' } else { '✗' };
        field("check", format!("{mark} {}", proof.command));
    }
    for (command, passed) in &worker.live.proofs {
        let mark = if *passed { '✓' } else { '✗' };
        field("check", format!("{mark} {command}"));
    }
    if let Some(receipt) = worker.live.receipt.as_deref() {
        field("receipt", receipt.to_owned());
    }
    if let Some(error) = &worker.error {
        field("note", error.clone());
    }
    lines
}

fn wrap(lines: Vec<Line<'static>>, room: u16) -> Vec<Line<'static>> {
    let room = usize::from(room);
    let mut wrapped = Vec::new();
    for line in lines {
        let mut row = Line::default();
        for word in line
            .spans
            .iter()
            .flat_map(|span| span.content.split_inclusive(' '))
        {
            if row.width() > 0 && row.width() + width(word.trim_end()) > room {
                wrapped.push(std::mem::take(&mut row));
            }
            let span = Span::styled(word.to_owned(), line.style);
            for grapheme in span.styled_graphemes(Style::default()) {
                if row.width() + width(grapheme.symbol) > room {
                    wrapped.push(std::mem::take(&mut row));
                }
                row.push_span(Span::styled(grapheme.symbol.to_owned(), grapheme.style));
            }
        }
        wrapped.push(row);
    }
    wrapped
}

#[cfg(test)]
mod tests;
