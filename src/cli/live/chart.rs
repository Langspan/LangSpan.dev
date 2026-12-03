//! Text charts and tables for Live's Value section: a column chart in
//! eighth-cell steps with its scale, an optional target row and an overlay
//! drawn inside each column, the least-squares trend said in words, and
//! aligned tables. Everything is a list of lines, so it scrolls with the
//! rest of the section.

use super::Tones;
use ratatui::{
    style::Style,
    text::{Line, Span},
};

/// Rows of a chart's plot.
const HEIGHT: usize = 5;

/// One chart: its title, a note under it, the values in order (a gap is
/// `None`), and how they are drawn.
pub(super) struct Chart<'a> {
    pub title: &'a str,
    pub note: &'a str,
    pub values: Vec<Option<f64>>,
    /// Drawn inside each column from the bottom, such as the completed part
    /// of the refused writes.
    pub inner: Option<Vec<Option<f64>>>,
    /// Labels under the first and last column.
    pub first: String,
    pub last: String,
    /// Cells per column: 3 for days (two filled and a gap), 1 for windows.
    pub cell: usize,
    pub target: Option<(f64, &'a str)>,
    pub unit: &'a str,
    /// What one step is, for the trend: "a day" or "a window".
    pub step: &'a str,
    /// Whether the last value is of a span still open, left out of the trend.
    pub partial: bool,
}

/// The chart as lines: title, note, the plot with its scale, the axis with
/// the first and last label, then the trend and the target.
pub(super) fn draw(c: &Chart<'_>, t: &Tones) -> Vec<Line<'static>> {
    let top = (c.values.iter().flatten())
        .chain(c.target.iter().map(|(v, _)| v))
        .fold(0.0_f64, |a, b| a.max(*b));
    let scale = |v: f64| {
        if top > 0.0 {
            v / top * (HEIGHT * 8) as f64
        } else {
            0.0
        }
    };
    let label = |v: f64| format!("{}{}", short(v), c.unit);
    let axis = label(top).chars().count().max(label(0.0).chars().count());
    let target_row = c
        .target
        .map(|(v, _)| (scale(v) / 8.0).ceil().clamp(1.0, HEIGHT as f64) as usize);
    // Title, note and target on lines of their own keep a chart narrow
    // enough for two side by side at 80 columns.
    let mut out = vec![
        Line::styled(c.title.to_owned(), Style::new().bold()),
        Line::styled(c.note.to_owned(), t.muted),
    ];
    for row in (1..=HEIGHT).rev() {
        let edge = if row == HEIGHT {
            label(top)
        } else {
            String::new()
        };
        let mut spans = vec![Span::styled(format!("{edge:>axis$} │"), t.muted)];
        for (i, value) in c.values.iter().enumerate() {
            let inner = (c.inner.as_ref()).and_then(|inner| inner.get(i).copied().flatten());
            let (glyph, style) = cell(value.map(scale), inner.map(scale), row, t);
            let on_target = target_row == Some(row) && glyph == ' ';
            let filled = (c.cell.max(2) - 1).min(c.cell);
            let (body, gap) = if on_target {
                ("┄".repeat(filled), if c.cell > 1 { "┄" } else { "" })
            } else {
                (
                    glyph.to_string().repeat(filled),
                    if c.cell > 1 { " " } else { "" },
                )
            };
            spans.push(Span::styled(body, if on_target { t.warn } else { style }));
            spans.push(Span::styled(
                gap.to_owned(),
                if on_target { t.warn } else { style },
            ));
        }
        out.push(Line::from(spans));
    }
    let span = c.values.len() * c.cell;
    out.push(Line::styled(
        format!("{:>axis$} └{}", label(0.0), "─".repeat(span)),
        t.muted,
    ));
    let ends = span
        .saturating_sub(c.first.chars().count() + c.last.chars().count())
        .max(1);
    out.push(Line::styled(
        format!("{:axis$}  {}{:ends$}{}", "", c.first, "", c.last),
        t.muted,
    ));
    out.push(Line::styled(
        trend(&c.values, c.partial, c.unit, c.step),
        t.muted,
    ));
    if let Some((_, target)) = c.target {
        out.push(Line::from(vec![
            Span::styled("┄ ", t.warn),
            Span::styled(target.to_owned(), t.muted),
        ]));
    }
    out
}

/// The glyph and style of one cell `row` (1 at the bottom) of a column
/// `height` eighths tall, with `inner` eighths of it in the inner tone.
fn cell(height: Option<f64>, inner: Option<f64>, row: usize, t: &Tones) -> (char, Style) {
    let Some(height) = height else {
        return (' ', Style::new());
    };
    let floor = (row - 1) as f64 * 8.0;
    let eighths = (height - floor).round().clamp(0.0, 8.0) as u32;
    // A value above zero shows at least the lowest eighth.
    let eighths = if row == 1 && height > 0.0 {
        eighths.max(1)
    } else {
        eighths
    };
    let glyph = match eighths {
        0 => ' ',
        // ▁ (U+2581) to █ (U+2588).
        n => char::from_u32(0x2580 + n).unwrap_or('█'),
    };
    let under_inner = inner.is_some_and(|inner| inner > floor + 4.0 || (inner > 0.0 && row == 1));
    (glyph, if under_inner { t.good } else { t.accent })
}

/// The least-squares slope over the closed values, said with its direction;
/// fewer than 3 values give no trend.
fn trend(values: &[Option<f64>], partial: bool, unit: &str, step: &str) -> String {
    let closed = if partial {
        values.len().saturating_sub(1)
    } else {
        values.len()
    };
    let points: Vec<(f64, f64)> = (values.iter().take(closed).enumerate())
        .filter_map(|(i, v)| v.map(|v| (i as f64, v)))
        .collect();
    if points.len() < 3 {
        return "Too few values for a trend".to_owned();
    }
    let n = points.len() as f64;
    let (sx, sy) = points
        .iter()
        .fold((0.0, 0.0), |(a, b), (x, y)| (a + x, b + y));
    let (mx, my) = (sx / n, sy / n);
    let (num, den) = points.iter().fold((0.0, 0.0), |(a, b), (x, y)| {
        (a + (x - mx) * (y - my), b + (x - mx) * (x - mx))
    });
    let slope = if den > 0.0 { num / den } else { 0.0 };
    let size = short(slope.abs());
    if size == "0" {
        "Trend → flat".to_owned()
    } else if slope > 0.0 {
        format!("Trend ↗ +{size}{unit} {step}")
    } else {
        format!("Trend ↘ −{size}{unit} {step}")
    }
}

/// A figure in at most three significant places: 1234, 12.3, 0.12.
pub(super) fn short(v: f64) -> String {
    if v == 0.0 || v.abs() < 0.005 {
        "0".to_owned()
    } else if v.abs() >= 100.0 || v.fract() == 0.0 {
        format!("{v:.0}")
    } else if v.abs() >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}").trim_end_matches('0').to_owned()
    }
}

/// Two blocks of lines next to each other, the second starting at `at`
/// columns; the shorter is padded with blank lines.
pub(super) fn beside(
    left: Vec<Line<'static>>,
    right: Vec<Line<'static>>,
    at: usize,
) -> Vec<Line<'static>> {
    let rows = left.len().max(right.len());
    let mut left = left.into_iter();
    let mut right = right.into_iter();
    (0..rows)
        .map(|_| {
            let mut line = left.next().unwrap_or_default();
            let pad = at.saturating_sub(line.width());
            line.spans.push(Span::raw(" ".repeat(pad)));
            line.spans.extend(right.next().unwrap_or_default().spans);
            line
        })
        .collect()
}

/// An aligned table: the header in bold over a rule, every column but the
/// first aligned right, indented by two.
pub(super) fn table(head: &[&str], rows: &[Vec<String>], t: &Tones) -> Vec<Line<'static>> {
    let widths: Vec<usize> = (0..head.len())
        .map(|c| {
            (rows.iter().filter_map(|r| r.get(c)))
                .map(|s| s.chars().count())
                .chain(head.get(c).map(|h| h.chars().count()))
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |cells: Vec<String>, style: Style| {
        let text: Vec<String> = (cells.iter().zip(&widths).enumerate())
            .map(|(i, (s, w))| {
                if i == 0 {
                    format!("{s:<w$}")
                } else {
                    format!("{s:>w$}")
                }
            })
            .collect();
        Line::styled(format!("  {}", text.join("  ")), style)
    };
    let mut out = vec![line(
        head.iter().map(|h| (*h).to_owned()).collect(),
        Style::new().bold(),
    )];
    let total = widths.iter().sum::<usize>() + 2 * widths.len().saturating_sub(1);
    out.push(Line::styled(format!("  {}", "─".repeat(total)), t.muted));
    out.extend(rows.iter().map(|r| line(r.clone(), Style::new())));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tones() -> Tones {
        Tones {
            accent: Style::new(),
            muted: Style::new(),
            good: Style::new(),
            warn: Style::new(),
            bad: Style::new(),
        }
    }

    fn text(lines: &[Line<'_>]) -> Vec<String> {
        lines.iter().map(Line::to_string).collect()
    }

    #[test]
    fn a_column_chart_has_its_scale_target_axis_labels_and_trend() {
        let chart = Chart {
            title: "Lead time",
            note: "hours, landed to released",
            values: vec![Some(1.0), None, Some(4.0), Some(8.0), Some(2.0)],
            inner: None,
            first: "Thu".into(),
            last: "Mon".into(),
            cell: 3,
            target: Some((10.0, "Elite: 10 h")),
            unit: " h",
            step: "a day",
            partial: true,
        };
        let lines = text(&draw(&chart, &tones()));
        let line = |i: usize| lines.get(i).cloned().unwrap_or_default();
        assert_eq!(lines.len(), 2 + HEIGHT + 4, "{lines:#?}");
        assert_eq!(
            (line(0), line(1)),
            ("Lead time".into(), "hours, landed to released".into())
        );
        assert!(
            line(2).starts_with("10 h │"),
            "the top is the target: {lines:#?}"
        );
        assert!(line(2).contains('┄'), "the target's row: {lines:#?}");
        assert!(line(1 + HEIGHT).contains('█'), "the bottom row: {lines:#?}");
        assert!(line(2 + HEIGHT).contains("└───────────────"));
        assert!(line(3 + HEIGHT).contains("Thu") && line(3 + HEIGHT).ends_with("Mon"));
        // 1, 4, 8 on days 0, 2 and 3: up 2.21 h a day; the partial 2 is left out.
        assert_eq!(line(4 + HEIGHT), "Trend ↗ +2.21 h a day");
        assert_eq!(line(5 + HEIGHT), "┄ Elite: 10 h");
    }

    #[test]
    fn trends_need_three_closed_values_and_say_their_direction() {
        let v = |xs: &[f64]| xs.iter().map(|x| Some(*x)).collect::<Vec<_>>();
        assert_eq!(
            trend(&v(&[1.0, 2.0]), false, "", "a day"),
            "Too few values for a trend"
        );
        assert_eq!(
            trend(&v(&[3.0, 3.0, 3.0]), false, "", "a day"),
            "Trend → flat"
        );
        assert_eq!(
            trend(&v(&[6.0, 4.0, 2.0, 99.0]), true, "%", "a day"),
            "Trend ↘ −2% a day"
        );
        assert_eq!(
            (short(1234.0), short(12.34), short(0.126), short(0.0)),
            ("1234".into(), "12.3".into(), "0.13".into(), "0".into())
        );
    }

    #[test]
    fn tables_align_and_blocks_sit_side_by_side() {
        let rows = vec![
            vec!["v1.0".into(), "3".into()],
            vec!["v1.10".into(), "12".into()],
        ];
        let lines = text(&table(&["Release", "Fixes"], &rows, &tones()));
        assert_eq!(
            lines,
            [
                "  Release  Fixes",
                "  ──────────────",
                "  v1.0         3",
                "  v1.10       12"
            ]
        );
        let both = text(&beside(
            vec![Line::raw("ab")],
            vec![Line::raw("x"), Line::raw("y")],
            5,
        ));
        assert_eq!(both, ["ab   x", "     y"]);
    }
}
