use crate::text::clean;
use langspan_core::StatusSummary;

const PLACE_COLUMNS: usize = 26;

pub(super) fn text(summary: &StatusSummary, columns: usize) -> String {
    let Some((working, more, idle)) = &summary.at_work else {
        return "Overview unavailable. Run langspan status.\n".into();
    };
    let count = working.len() + *more as usize;
    let mut out = match count {
        0 => "Nobody is at work.\n".to_owned(),
        count => format!("{count} at work\n"),
    };
    let rows: Vec<_> = working
        .iter()
        .map(|(id, folder, branch, _, age, _)| row(id, folder, branch.as_deref(), *age))
        .collect();
    let [tool, place, seen] = rows.iter().fold([0; 3], |[a, b, c], [tool, place, seen]| {
        [
            a.max(tool.chars().count()),
            b.max(place.chars().count()),
            c.max(seen.chars().count()),
        ]
    });
    for ((_, _, _, request, _, helpers), [a, b, c]) in working.iter().zip(&rows) {
        let prefix = format!("  {a:tool$}  {b:place$}  {c:seen$}  ");
        let task = task(
            request.as_deref(),
            *helpers,
            columns.saturating_sub(prefix.len()),
        );
        out.push_str(&format!("{prefix}{task}\n"));
    }
    if *more > 0 {
        out.push_str(&format!("  and {more} more\n"));
    }
    match *idle {
        0 => {}
        1 => out.push_str("1 open session is idle.\n"),
        idle => out.push_str(&format!("{idle} open sessions are idle.\n")),
    }
    out.push_str("\nDetails: langspan status. Every command: langspan --help\n");
    out
}

fn row(id: &str, folder: &str, branch: Option<&str>, age_ms: u64) -> [String; 3] {
    let host = (id.split_once('.')).map_or("agent", |(host, _)| host);
    let branch = branch.unwrap_or_default();
    let branch = branch.strip_prefix("refs/heads/").unwrap_or(branch);
    let place = match branch {
        "" => clean(folder, PLACE_COLUMNS),
        branch => {
            let branch = clean(branch, 14);
            let folder = clean(folder, PLACE_COLUMNS - branch.len() - 3);
            format!("{folder} ({branch})")
        }
    };
    let seen = match age_ms {
        0..60_000 => "now".into(),
        age_ms => super::ago(age_ms),
    };
    [crate::hosts::display_name(&clean(host, 14)), place, seen]
}

fn task(request: Option<&str>, subagents: u32, columns: usize) -> String {
    let helpers = match subagents {
        0 => String::new(),
        1 => " (+1 subagent)".into(),
        more => format!(" (+{more} subagents)"),
    };
    let task = request.unwrap_or("no request yet");
    if columns < helpers.len() + 8 {
        return clean(task, columns);
    }
    format!("{}{helpers}", clean(task, columns - helpers.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_from_an_older_coordinator_cannot_confirm_nobody_is_working() {
        let old: StatusSummary = serde_json::from_str("{}").unwrap();
        let shown = text(&old, 80);
        assert!(
            shown.contains("unavailable") && shown.contains("langspan status"),
            "{shown}"
        );
    }

    #[test]
    fn two_at_work_are_two_lines_with_tool_folder_branch_and_task() {
        let summary = StatusSummary {
            at_work: Some((
                vec![
                    (
                        "claude-code.b".into(),
                        "shop".into(),
                        Some("refs/heads/main".into()),
                        Some("Add a page\u{1b}[2J that shows the newest users.".into()),
                        5_000,
                        0,
                    ),
                    ("codex.a".into(), "shop".into(), None, None, 125_000, 2),
                ],
                0,
                3,
            )),
            ..StatusSummary::default()
        };
        assert_eq!(
            text(&summary, 72),
            "2 at work\n  \
             Claude Code  shop (main)  now     Add a page [2J that shows the new…\n  \
             Codex        shop         2m ago  no request yet (+2 subagents)\n\
             3 open sessions are idle.\n\n\
             Details: langspan status. Every command: langspan --help\n"
        );
    }

    #[test]
    fn long_peer_text_leaves_space_for_the_branch_and_task() {
        let one = (
            format!("a\r{}.one", "b".repeat(90)),
            format!("a\n{}", "z".repeat(90)),
            Some("refs/heads/fix\tme".into()),
            Some("Check the page".into()),
            120_000,
            0,
        );
        let shown = text(
            &StatusSummary {
                at_work: Some((vec![one], 0, 0)),
                ..Default::default()
            },
            72,
        );
        let line = shown.lines().nth(1).unwrap();
        assert!(
            line.len() <= 72 && !line.contains(char::is_control),
            "{line:?}"
        );
        assert!(
            line.contains("(fix me)") && line.contains("Check the page"),
            "{line:?}"
        );
    }

    #[test]
    fn a_full_list_fits_one_screen_and_says_how_many_more() {
        let long = "A task ".repeat(40);
        let summary = StatusSummary {
            at_work: Some((
                (0..12)
                    .map(|n| {
                        (
                            format!("codex.{n}"),
                            "shop".into(),
                            Some("refs/heads/main".into()),
                            Some(long.clone()),
                            90_000,
                            0,
                        )
                    })
                    .collect(),
                30,
                1,
            )),
            ..StatusSummary::default()
        };
        let shown = text(&summary, 80);
        assert!(shown.lines().count() <= 18, "{shown}");
        assert!(
            shown.lines().all(|line| line.chars().count() <= 80),
            "{shown}"
        );
        assert!(shown.starts_with("42 at work\n") && shown.contains("  and 30 more\n"));
        let nobody = text(
            &StatusSummary {
                at_work: Some(Default::default()),
                ..Default::default()
            },
            80,
        );
        assert!(nobody.starts_with("Nobody is at work.\n"), "{nobody}");
    }
}
