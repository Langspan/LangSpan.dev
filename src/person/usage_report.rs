//! What `langspan usage` prints (issue #92): tokens per session, host and
//! model. A cost column appears only when the owner keeps a price file,
//! `prices.json` in the state directory, and is labeled as computed from
//! it; without one, no currency figure is printed.
//!
//! ```json
//! {"currency": "USD",
//!  "per_million_tokens": {"claude-opus-5-5":
//!    {"input": 5, "output": 25, "cache_write": 6.25, "cache_read": 0.5}}}
//! ```

use std::{collections::BTreeMap, path::Path};

use serde::Deserialize;

use langspan_core::{Outcome, TokenCounts, UsageTotals};

use crate::{Error, fs::local};

/// The price file's name in the state directory.
const PRICES: &str = "prices.json";
const PRICES_LIMIT: u64 = 64 << 10;
const MAX_PRICED_MODELS: usize = 200;
/// How much of a session ID the table shows.
const SESSION_CHARS: usize = 16;

/// What one million tokens of each kind cost with one model.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Price {
    input: f64,
    output: f64,
    cache_write: f64,
    cache_read: f64,
}

/// The owner's price file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Prices {
    currency: String,
    per_million_tokens: BTreeMap<String, Price>,
}

impl Prices {
    /// The price file in `state_dir`, `None` when there is none. A file
    /// that is not owner-only, too large or malformed is an error that says
    /// how to fix it.
    fn load(state_dir: &Path) -> Result<Option<Self>, Error> {
        let path = state_dir.join(PRICES);
        let Some(bytes) = local::read_private(&path, PRICES_LIMIT)? else {
            return Ok(None);
        };
        let fix = |why: &str| -> Error {
            let file = path.display();
            format!("{file} is not a price file LangSpan can use: {why}; fix it or remove it")
                .into()
        };
        let prices: Self = serde_json::from_slice(&bytes).map_err(|e| {
            Error::from(crate::text::or_newer(
                &path,
                &e,
                fix(&e.to_string()).to_string(),
            ))
        })?;
        if prices.currency.len() != 3 || !prices.currency.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(fix("`currency` is a three-letter code such as USD"));
        }
        if prices.per_million_tokens.len() > MAX_PRICED_MODELS {
            return Err(fix(&format!(
                "it prices more than {MAX_PRICED_MODELS} models"
            )));
        }
        let usable = |price: &Price| {
            let all = [
                price.input,
                price.output,
                price.cache_write,
                price.cache_read,
            ];
            all.into_iter().all(|each| each.is_finite() && each >= 0.0)
        };
        if let Some((model, _)) = prices.per_million_tokens.iter().find(|(_, p)| !usable(p)) {
            return Err(fix(&format!(
                "{model:?} has a negative or non-number price"
            )));
        }
        Ok(Some(prices))
    }

    fn cost(&self, model: Option<&str>, tokens: TokenCounts) -> Option<f64> {
        let price = self.per_million_tokens.get(model?)?;
        let part = |count: u64, per_million: f64| count as f64 * per_million / 1e6;
        Some(
            part(tokens.input, price.input)
                + part(tokens.output, price.output)
                + part(tokens.cache_write, price.cache_write)
                + part(tokens.cache_read, price.cache_read),
        )
    }
}

/// A count as the table shows it: `539`, `41.2k`, `220k`, `3.1M`.
fn short(count: u64) -> String {
    let scaled = |value: u64, unit: f64, suffix: &str| {
        let value = value as f64 / unit;
        if value < 100.0 {
            format!("{value:.1}{suffix}")
        } else {
            format!("{value:.0}{suffix}")
        }
    };
    match count {
        0..1_000 => count.to_string(),
        1_000..1_000_000 => scaled(count, 1e3, "k"),
        _ => scaled(count, 1e6, "M"),
    }
}

/// A session ID cut to `SESSION_CHARS` characters, as the table shows it.
fn session(id: &str) -> String {
    if id.chars().count() <= SESSION_CHARS {
        return id.to_owned();
    }
    let kept: String = id.chars().take(SESSION_CHARS).collect();
    format!("{kept}…")
}

/// Print the `usage` outcome as the table, with the prices of the state
/// directory's price file, if any, and `usage_recorded` as one line.
pub fn print(outcome: &Outcome, state_dir: &Path) -> Result<(), Error> {
    match outcome {
        Outcome::Usage { usage } => print!("{}", table(usage, Prices::load(state_dir)?.as_ref())),
        Outcome::UsageRecorded { session_id } => println!("Usage recorded for {session_id}."),
        _ => {}
    }
    Ok(())
}

/// The table: one row per session and model, then the total and what the
/// answer left out.
fn table(usage: &UsageTotals, prices: Option<&Prices>) -> String {
    if usage.turns == 0 {
        let mut text = "No token counts recorded".to_owned();
        text.push_str(if usage.undated_turns > 0 {
            " in that window that can be placed in time."
        } else {
            ". Install the hooks with --usage on to record each turn's at its stop."
        });
        return format!("{text}\n{}", notes(usage));
    }
    let mut header: Vec<String> = ["session", "host", "model", "input", "output"]
        .into_iter()
        .chain(["cache_w", "cache_r"])
        .map(str::to_owned)
        .collect();
    if let Some(prices) = prices {
        header.push(format!("cost ({}, from {PRICES})", prices.currency));
    }
    let mut lines = vec![header];
    for row in &usage.rows {
        let (model, tokens) = (row.model.as_deref(), row.tokens);
        let mut cells = vec![
            session(&row.session_id),
            row.host.clone(),
            model.unwrap_or("-").to_owned(),
            short(tokens.input),
            short(tokens.output),
            short(tokens.cache_write),
            short(tokens.cache_read),
        ];
        if let Some(prices) = prices {
            let cost = prices.cost(model, tokens);
            cells.push(cost.map_or("-".into(), |cost| format!("{cost:.2}")));
        }
        lines.push(cells);
    }
    let mut widths = vec![0; lines.first().map_or(0, Vec::len)];
    for cells in &lines {
        for (width, cell) in widths.iter_mut().zip(cells) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let mut text = String::new();
    for cells in &lines {
        let padded: Vec<String> = cells
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        text.push_str(padded.join("  ").trim_end());
        text.push('\n');
    }
    let total = usage.tokens;
    text.push_str(&format!(
        "{} turn(s): {} input, {} output, {} cache write and {} cache read tokens in all.\n",
        usage.turns,
        short(total.input),
        short(total.output),
        short(total.cache_write),
        short(total.cache_read),
    ));
    text.push_str(&notes(usage));
    text
}

fn notes(usage: &UsageTotals) -> String {
    let mut text = String::new();
    if usage.omitted_rows > 0 {
        text.push_str(&format!(
            "{} more session and model row(s) are in the total but not listed.\n",
            usage.omitted_rows
        ));
    }
    if usage.undated_turns > 0 {
        text.push_str(&format!(
            "{} turn(s) recorded by a build without a clock anchor are left out of the window.\n",
            usage.undated_turns
        ));
    }
    if usage.older_unread {
        text.push_str("Only the newest recorded turns were read; older ones may be missing.\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{PRICES, Prices, local, session, short};

    #[test]
    fn a_price_file_for_a_newer_build_is_refused_naming_the_file() {
        let state = std::env::temp_dir().join(format!("ls-prices-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        local::replace_private(
            &state,
            PRICES,
            br#"{"currency":"USD","per_million_tokens":{},"from_the_future":1}"#,
        )
        .unwrap();
        let shown = state.join(PRICES).display().to_string();
        let error = Prices::load(&state).unwrap_err().to_string();
        assert!(
            error.starts_with(&format!(
                "{shown} is not a price file LangSpan can use: unknown field `from_the_future`"
            )) && error.ends_with(&format!(
                "; fix it or remove it; if a newer LangSpan wrote it, upgrade, or move {shown} aside"
            )),
            "{error}"
        );
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn counts_and_session_ids_are_shortened_as_the_table_shows_them() {
        let shown: Vec<String> = [539, 41_200, 220_000, 3_100_000].map(short).into();
        assert_eq!(shown, ["539", "41.2k", "220k", "3.1M"]);
        assert_eq!(session("claude-code.4f1a9b2c"), "claude-code.4f1a…");
        assert_eq!(session("codex.ab"), "codex.ab");
    }
}
