use ratatui::{
    Frame,
    layout::Rect,
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};

use super::{
    model::{App, State, Worker},
    progress::host,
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
        _ => host(worker, false).to_owned(),
    };
    let inner = panel(frame, rect, &title, app.palette.focus(true));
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
    let workers = &app.data().workers;
    let name = host(worker, false);
    let raw_file = worker.display_file();
    let file = match width(raw_file) + width(name) + 12 > room {
        true => raw_file.rsplit('/').next().unwrap_or(raw_file),
        false => raw_file,
    };
    if let Some(edge) = worker.wait {
        let owner = workers
            .get(edge.owner)
            .map_or("another tool", |w| host(w, false));
        if let Some(symbol) = worker.wait_symbol() {
            return format!(
                "{name} uses {symbol}, which {owner} is changing. {name} paused so its build won't break."
            );
        }
        return format!("{name} is waiting for {owner} to finish editing {file}.");
    }
    let reason = worker.error.as_deref().unwrap_or("A test failed");
    let mut text = match worker.state {
        State::Moving if file.is_empty() => format!("{name} is active in this workspace."),
        State::Moving => format!("{name} is editing {file}."),
        State::Hold => format!(
            "{name} needs your OK because this change {}.",
            worker.blast_radius
        ),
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
    let name = host(worker, false);
    let waiting: Vec<&str> = workers
        .iter()
        .filter(|child| child.wait.is_some_and(|edge| edge.owner == id))
        .map(|child| host(child, false))
        .collect();
    let mut lines = vec![
        Line::from(explain(app, worker, &waiting, room)).bold(),
        Line::from(worker.safety()),
        Line::from("─".repeat(room)).dim(),
    ];
    let mut field = |key: &str, value: String| {
        lines.push(Line::from(format!("{key:<15} {value}")).dim());
    };
    let mark = |w: &Worker| w.state.mark().0;
    field(
        "session",
        format!("{} {name} · {}", mark(worker), worker.display_name()),
    );
    if !waiting.is_empty() {
        field("waiting", format!("◐ {}", joined(waiting)));
    }
    let file = worker.display_file();
    let lease = match worker.wait.is_some() || worker.state.hidden() || file.is_empty() {
        true => "none".into(),
        false => truncate_middle(file, room.saturating_sub(16)),
    };
    field("lease", lease);
    let handoff = if worker.switching_owner {
        "pending"
    } else {
        "none"
    };
    field("handoff", handoff.into());
    field(
        "door",
        format!(
            "{} · {} · {}",
            worker.door,
            worker.blast_radius,
            pluralize(worker.files_touched as u32, "file", "files")
        ),
    );
    if let Some(edge) = worker.wait {
        let owner = workers.get(edge.owner).map_or_else(String::new, |w| {
            format!(" · {} {}", mark(w), host(w, false))
        });
        let relation = worker.wait_label().unwrap_or_default();
        field("relation", format!("{relation}{owner}"));
        field("hops", "1".into());
        if !worker.live.live || worker.live.refusal.is_some() {
            field("retry_after_ms", worker.retry_after_ms.to_string());
        }
        if worker.is_semantic_wait() {
            field("error", "SEMANTIC_CONFLICT · -32005".into());
        }
    }
    let receipt = if worker.live.live {
        worker
            .live
            .receipt
            .as_deref()
            .unwrap_or("current checks pending")
    } else {
        match (worker.wait.is_some(), worker.proofs.is_empty()) {
            (true, _) => "last verified oid 830a203",
            (false, true) => "current checks pending",
            (false, false) => "oid 830a203",
        }
    };
    field("receipt", receipt.into());
    if let Some(symbol) = worker.wait_symbol().or_else(|| worker.display_symbol()) {
        field("symbol", symbol.into());
    }
    for proof in &worker.proofs {
        let mark = if proof.passed { '✓' } else { '✗' };
        field("check", format!("{mark} {}", proof.command));
    }
    for (command, passed) in &worker.live.proofs {
        let mark = if *passed { '✓' } else { '✗' };
        field("check", format!("{mark} {command}"));
    }
    if let Some(pr) = worker.pr {
        field("pull request", format!("#{pr}"));
    }
    field("branch", worker.branch.clone());
    if let Some(title) = &worker.pr_title {
        field("title", title.clone());
    }
    if let Some(error) = &worker.error {
        let key = match worker.state {
            State::Failed => "failure",
            State::Hold => "needs your OK",
            State::Stalled => "stuck",
            State::Soaking => "watching",
            _ => "note",
        };
        field(key, error.clone());
    }
    field("worktree", worker.worktree.clone());
    if !file.is_empty() {
        field("file", file.into());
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
