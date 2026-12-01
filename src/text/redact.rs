//! Redaction of likely secrets from owner and agent text before it is
//! recorded. Clients apply `redact_command` before sending, and the daemon
//! applies it again on receipt; bounded fields stay within their bound after
//! redaction.
//!
//! Replaced with `[redacted]`:
//! - provider key shapes (`sk-`, `sk_live_`, `sk_test_`, `gh?_`,
//!   `github_pat_`, `xox[abpr]-`, AWS `AKIA`/`ASIA` + 16 chars, Google `AIza`);
//! - JWTs (three base64url segments starting `eyJ`);
//! - PEM blocks (`-----BEGIN ` through `-----END ...-----`, or end of text);
//! - URL `user:pass`;
//! - assignment or query values whose name suggests a secret (`password`,
//!   `passwd`, `secret`, `token`, `apikey`, `credential(s)`, or final `key`);
//! - CLI values after `--password`, `--passwd`, `--token`, `--secret`,
//!   `--api-key` and `--api_key`;
//! - conservative high-entropy tokens (at least 32 `[A-Za-z0-9_+-]` chars plus
//!   `=` padding, upper + lower + digit, <= 5 consecutive lowercase, Shannon
//!   entropy >= 4.0 bits/byte).
//!
//! The owner's home directory at the start of a path becomes `~`.
//! Redaction is a safety net, not a guarantee, and is idempotent.

use langspan_core::Command;

const MARK: &str = "[redacted]";

/// `text` with likely secrets replaced and the owner's home shortened.
pub(crate) fn redact(text: &str) -> String {
    let home = std::env::var("HOME").ok();
    redact_with_home(text, home.as_deref())
}

/// Whether `text` holds something redaction would replace, apart from the
/// owner's home directory.
pub fn contains_secret(text: &str) -> bool {
    redact_with_home(text, None) != text
}

/// Why `command` is refused before anything of it is recorded: a field that
/// names something, which redaction cannot rewrite without naming another
/// thing, looks like a secret. `None` for every other command.
pub(crate) fn refuse_secret(command: &Command) -> Option<langspan_core::Outcome> {
    match command {
        Command::ForgetFlakyTest { name, test, .. }
            if contains_secret(test) || name.as_deref().is_some_and(contains_secret) =>
        {
            Some(langspan_core::Outcome::Error {
                code: langspan_core::ErrorCode::SecretInTestName.into(),
                message: "The test or check name looks like a secret, so it was not recorded; a test whose name looks like a secret is never learned about, so there is nothing to forget".into(),
            })
        }
        // Redaction rewrites message text, not paths; a secret-shaped path
        // must not leave the machine (ADR 0041).
        Command::SendMessage {
            remote: true,
            paths,
            ..
        } if paths.iter().any(|path| contains_secret(path)) => {
            Some(langspan_core::Outcome::Error {
                code: langspan_core::ErrorCode::MessageSecretShape.into(),
                message: "A path of the message looks like a secret, so it was not sent. Remove that path, or send without `--remote`.".into(),
            })
        }
        _ => None,
    }
}

/// Redact every field of `command` that carries owner or agent text.
pub fn redact_command(command: &mut Command) {
    match command {
        Command::SessionPrompt { summary, .. } => {
            *summary = redact_bounded(summary, langspan_core::MAX_PROMPT_SUMMARY_BYTES);
        }
        Command::IntentSet { summary, .. } | Command::IntentPlan { summary, .. } => {
            *summary = redact_bounded(summary, langspan_core::MAX_INTENT_SUMMARY_BYTES);
        }
        Command::Remember { text, .. }
        | Command::SendMessage { text, .. }
        | Command::Handoff { text, .. } => *text = redact(text),
        Command::RecordCheck {
            command,
            tests,
            rerun,
            symbol_findings,
            ..
        } => {
            *command = redact_bounded(command, langspan_core::MAX_CHECK_COMMAND_BYTES);
            for finding in symbol_findings.iter_mut().flat_map(|f| &mut f.findings) {
                for text in [
                    &mut finding.name,
                    &mut finding.path,
                    &mut finding.before,
                    &mut finding.other_path,
                ]
                .into_iter()
                .chain(&mut finding.after)
                .chain(&mut finding.renamed_to)
                .chain(&mut finding.other_after)
                {
                    *text = redact_bounded(text, langspan_core::MAX_SYMBOL_FINDING_TEXT);
                }
            }
            // Drop secret-looking test names rather than rewriting them.
            for results in tests.iter_mut().chain(rerun.iter_mut()) {
                for list in [
                    &mut results.failed,
                    &mut results.passed,
                    &mut results.skipped,
                ] {
                    list.retain(|name| !contains_secret(name));
                }
            }
        }
        Command::ObserveCheckoutRun {
            command: Some(command),
            ..
        } => {
            *command = redact_bounded(command, langspan_core::MAX_CHECKOUT_COMMAND_BYTES);
        }
        _ => {}
    }
}

/// Redact the command line of a check record that may have been stored
/// before check commands were redacted, so it is never shown as typed.
pub fn redact_check(check: &mut langspan_core::CheckRecord) {
    check.command = redact_bounded(&check.command, langspan_core::MAX_CHECK_COMMAND_BYTES);
}

fn redact_bounded(text: &str, limit: usize) -> String {
    let home = std::env::var("HOME").ok();
    bounded(text, limit, home.as_deref())
}

fn fixed_point(mut text: String, fallback: &str, step: impl Fn(&str) -> String) -> String {
    for _ in 0..4 {
        let next = step(&text);
        if next == text {
            return text;
        }
        text = next;
    }
    fallback.to_owned()
}

/// `text` redacted and kept within `limit` bytes, as a fixed point.
pub(crate) fn bounded(text: &str, limit: usize, home: Option<&str>) -> String {
    let mark_within = |n: usize| MARK.get(..MARK.len().min(n)).unwrap_or(MARK);
    fixed_point(text.to_owned(), mark_within(limit), |current| {
        let text = redact_with_home(current, home);
        if text.len() <= limit {
            return text;
        }
        let cut = text.floor_char_boundary(limit.saturating_sub(MARK.len()));
        format!(
            "{}{}",
            text.get(..cut).unwrap_or(""),
            mark_within(limit - cut)
        )
    })
}

/// Repeat redaction until a fixed point (e.g. a PEM block ending inside a
/// secret value can merge with what follows on a second pass).
fn redact_with_home(text: &str, home: Option<&str>) -> String {
    fixed_point(redact_once(text, home), MARK, |t| redact_once(t, home))
}

type Spans = Vec<(usize, usize)>;

fn redact_once(text: &str, home: Option<&str>) -> String {
    let mut spans = Vec::new();
    for scan in [
        pem_blocks,
        url_userinfo,
        secret_assignments,
        secret_arguments,
        provider_keys,
        jwts,
        high_entropy,
    ] {
        scan(text, &mut spans);
    }
    spans.sort_unstable();
    let mut merged: Spans = Vec::new();
    for (start, end) in spans {
        match merged.last_mut() {
            Some((_, last_end)) if start <= *last_end => *last_end = (*last_end).max(end),
            _ => merged.push((start, end)),
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end) in merged {
        out.push_str(text.get(at..start).unwrap_or(""));
        out.push_str(MARK);
        at = end;
    }
    out.push_str(text.get(at..).unwrap_or(""));
    tilde(out, home)
}

fn base64url(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

fn run_len(bytes: &[u8], from: usize, allowed: impl Fn(u8) -> bool) -> usize {
    bytes
        .get(from..)
        .unwrap_or(&[])
        .iter()
        .take_while(|&&byte| allowed(byte))
        .count()
}

fn prev_byte(bytes: &[u8], index: usize) -> Option<u8> {
    index.checked_sub(1).and_then(|i| bytes.get(i).copied())
}

fn occurrences<'a>(text: &'a str, needle: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices(needle).map(|(index, _)| index)
}

fn pem_blocks(text: &str, spans: &mut Spans) {
    let mut from = 0;
    while let Some(offset) = text.get(from..).and_then(|s| s.find("-----BEGIN ")) {
        let start = from + offset;
        let end = text
            .get(start..)
            .and_then(|s| s.find("-----END "))
            .and_then(|end| {
                let after = start + end + "-----END ".len();
                text.get(after..)?
                    .find("-----")
                    .map(|close| after + close + 5)
            })
            .unwrap_or(text.len());
        spans.push((start, end));
        from = end;
    }
}

fn url_userinfo(text: &str, spans: &mut Spans) {
    let bytes = text.as_bytes();
    for index in occurrences(text, "://") {
        let start = index + 3;
        let end = start
            + run_len(bytes, start, |b| {
                !matches!(b, b'/' | b'?' | b'#' | b'@') && !b.is_ascii_whitespace()
            });
        if bytes.get(end) == Some(&b'@') && bytes.get(start..end).is_some_and(|s| s.contains(&b':'))
        {
            spans.push((start, end));
        }
    }
}

/// Whether an assignment or parameter name suggests its value is a secret.
fn secret_name(name: &str) -> bool {
    let (mut word, mut after_lower, mut last_is_key) = (String::new(), false, false);
    for c in name.chars().chain(std::iter::once('\0')) {
        let split = !c.is_ascii_alphanumeric() || (c.is_ascii_uppercase() && after_lower);
        if split && !word.is_empty() {
            if ["password", "passwd", "secret", "token", "apikey"]
                .iter()
                .any(|suffix| word.ends_with(suffix))
                || matches!(word.as_str(), "credential" | "credentials")
            {
                return true;
            }
            last_is_key = word == "key";
            word.clear();
        }
        after_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        if c.is_ascii_alphanumeric() {
            word.push(c.to_ascii_lowercase());
        }
    }
    last_is_key
}

fn secret_assignments(text: &str, spans: &mut Spans) {
    let bytes = text.as_bytes();
    for (index, _) in text.match_indices('=') {
        if bytes.get(index + 1) == Some(&b'=')
            || prev_byte(bytes, index).is_some_and(|b| matches!(b, b'=' | b'!' | b'<' | b'>'))
        {
            continue;
        }
        let name_start = bytes
            .get(..index)
            .unwrap_or(&[])
            .iter()
            .rposition(|&b| !(base64url(b) || b == b'.'))
            .map_or(0, |before| before + 1);
        if !text.get(name_start..index).is_some_and(secret_name) {
            continue;
        }
        let from = index + 1;
        let (start, end) = match bytes.get(from) {
            Some(&quote @ (b'"' | b'\'')) => {
                let start = from + 1;
                (start, start + run_len(bytes, start, |b| b != quote))
            }
            _ => (
                from,
                from + run_len(bytes, from, |b| {
                    !b.is_ascii_whitespace() && !matches!(b, b'&' | b'"' | b'\'')
                }),
            ),
        };
        if end > start {
            spans.push((start, end));
        }
    }
}

fn secret_arguments(text: &str, spans: &mut Spans) {
    let bytes = text.as_bytes();
    for index in occurrences(text, "--") {
        if prev_byte(bytes, index).is_some_and(|b| !b.is_ascii_whitespace()) {
            continue;
        }
        let name_start = index + 2;
        let name_end = name_start + run_len(bytes, name_start, base64url);
        if !matches!(
            text.get(name_start..name_end),
            Some("password" | "passwd" | "token" | "secret" | "api-key" | "api_key")
        ) {
            continue;
        }
        let start = name_end + run_len(bytes, name_end, |b| b == b' ' || b == b'\t');
        if start == name_end || bytes.get(start).is_none_or(|&b| b == b'-') {
            continue;
        }
        spans.push((
            start,
            start + run_len(bytes, start, |b| !b.is_ascii_whitespace()),
        ));
    }
}

fn provider_keys(text: &str, spans: &mut Spans) {
    let bytes = text.as_bytes();
    let word: fn(u8) -> bool = |b| b.is_ascii_alphanumeric();
    let pat: fn(u8) -> bool = |b| b.is_ascii_alphanumeric() || b == b'_';
    let slack: fn(u8) -> bool = |b| b.is_ascii_alphanumeric() || b == b'-';
    let upper: fn(u8) -> bool = |b| b.is_ascii_uppercase() || b.is_ascii_digit();
    type Shape = (&'static [&'static str], fn(u8) -> bool, usize, bool);
    let shapes: &[Shape] = &[
        (&["sk-"], base64url, 20, false),
        (&["sk_live_", "sk_test_"], word, 10, false),
        (&["ghp_", "gho_", "ghu_", "ghs_", "ghr_"], word, 20, false),
        (&["github_pat_"], pat, 20, false),
        (&["xoxa-", "xoxb-", "xoxp-", "xoxr-"], slack, 10, false),
        (&["AKIA", "ASIA"], upper, 16, true),
        (&["AIza"], base64url, 30, false),
    ];
    for &(prefixes, allowed, minimum, exact) in shapes {
        for &prefix in prefixes {
            for start in occurrences(text, prefix) {
                if prev_byte(bytes, start).is_some_and(word) {
                    continue;
                }
                let after = start + prefix.len();
                let length = run_len(bytes, after, allowed);
                let fits = if exact {
                    length == minimum && bytes.get(after + length).is_none_or(|&b| !word(b))
                } else {
                    length >= minimum
                };
                if fits {
                    spans.push((start, after + length));
                }
            }
        }
    }
}

fn jwts(text: &str, spans: &mut Spans) {
    let bytes = text.as_bytes();
    for start in occurrences(text, "eyJ") {
        if prev_byte(bytes, start).is_some_and(base64url) {
            continue;
        }
        let header = run_len(bytes, start, base64url);
        let payload_start = start + header + 1;
        if header < 10 || bytes.get(start + header) != Some(&b'.') {
            continue;
        }
        let payload = run_len(bytes, payload_start, base64url);
        let signature_start = payload_start + payload + 1;
        if payload < 10 || bytes.get(payload_start + payload) != Some(&b'.') {
            continue;
        }
        spans.push((
            start,
            signature_start + run_len(bytes, signature_start, base64url),
        ));
    }
}

fn high_entropy(text: &str, spans: &mut Spans) {
    let bytes = text.as_bytes();
    let token = |b: u8| base64url(b) || b == b'+';
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        if !token(byte) {
            index += 1;
            continue;
        }
        let start = index;
        let mut end = start + run_len(bytes, start, token);
        index = end;
        if end - start < 32 {
            continue;
        }
        end += run_len(bytes, end, |b| b == b'=');
        let Some(run) = bytes.get(start..end) else {
            continue;
        };
        let longest_lower = run
            .split(|b| !b.is_ascii_lowercase())
            .map(<[u8]>::len)
            .max()
            .unwrap_or(0);
        if run.iter().any(u8::is_ascii_uppercase)
            && run.iter().any(u8::is_ascii_lowercase)
            && run.iter().any(u8::is_ascii_digit)
            && longest_lower <= 5
            && entropy(run) >= 4.0
        {
            spans.push((start, end));
        }
    }
}

/// Shannon entropy in bits per byte.
fn entropy(run: &[u8]) -> f64 {
    let mut counts = [0_u32; 256];
    for &byte in run {
        if let Some(slot) = counts.get_mut(usize::from(byte)) {
            *slot += 1;
        }
    }
    let total = run.len() as f64;
    counts
        .iter()
        .filter(|&&count| count > 0)
        .map(|&count| {
            let p = f64::from(count) / total;
            -p * p.log2()
        })
        .sum()
}

/// Replace the home directory with `~` where it begins a path.
fn tilde(text: String, home: Option<&str>) -> String {
    let Some(home) = home
        .map(|home| home.trim_end_matches('/'))
        .filter(|home| home.len() > 1 && home.starts_with('/'))
    else {
        return text;
    };
    let bytes = text.as_bytes();
    let path = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.');
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for start in occurrences(&text, home) {
        if start < from {
            continue;
        }
        let end = start + home.len();
        let begins = prev_byte(bytes, start).is_none_or(|b| !(path(b) || b == b'/'));
        let ends = bytes.get(end).is_none_or(|&b| b == b'/' || !path(b));
        out.push_str(text.get(from..start).unwrap_or(""));
        out.push_str(if begins && ends { "~" } else { home });
        from = end;
    }
    out.push_str(text.get(from..).unwrap_or(""));
    out
}

#[cfg(test)]
#[path = "../../tests/support/secret_shape.rs"]
pub mod secret_shape;

#[cfg(test)]
mod tests {
    use super::secret_shape::secret_shape;
    use super::*;

    fn r(text: &str) -> String {
        redact_with_home(text, Some("/Users/owner"))
    }

    #[test]
    fn provider_key_shapes_are_redacted() {
        for secret in [
            secret_shape("sk-", "proj-AbCdEfGhIjKlMnOpQrStUvWx0123"),
            secret_shape("sk-", "ant-api03-AbCdEfGhIjKlMnOpQrSt"),
            secret_shape("sk_", "live_51HqLZ2EYpK8dQ8X5vT3nR9bC"),
            secret_shape("sk_", "test_4eC39HqLyjWDarjtT1zdp7dc"),
            secret_shape("gh", "p_16C7e42F292c6912E7710c838347Ae178B4a"),
            secret_shape("gh", "o_16C7e42F292c6912E7710c838347Ae178B4a"),
            secret_shape(
                "github_",
                "pat_11ABCDEFG0abcdefghijkl_mnopqrstuvwxyz0123456789",
            ),
            secret_shape("xo", "xb-123456789012-1234567890123-AbCdEfGhIjKl"),
            secret_shape("xo", "xp-1234-5678-abcdefgh"),
            secret_shape("AK", "IAIOSFODNN7EXAMPLE"),
            secret_shape("AS", "IAY34FZKBOKMUTVV7A"),
            secret_shape("AI", "zaSyD-9tSrke72PouQMnMX-a7eZSW0jkFMBWY"),
        ] {
            let text = format!("use {secret} for the call");
            assert_eq!(r(&text), "use [redacted] for the call", "{secret}");
        }
    }

    #[test]
    fn a_jwt_is_redacted() {
        let jwt = secret_shape(
            "eyJhbGciOiJIUzI1NiJ9.",
            "eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
        );
        assert_eq!(
            r(&format!("token {jwt} expired")),
            "token [redacted] expired"
        );
    }

    #[test]
    fn a_pem_block_is_redacted_whole_and_an_unterminated_one_to_the_end() {
        let pem = secret_shape(
            "-----BEGIN RSA PRIVATE",
            " KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----",
        );
        assert_eq!(r(&format!("key: {pem} done")), "key: [redacted] done");
        assert_eq!(
            r(&secret_shape(
                "paste -----BEGIN OPENSSH PRIVATE",
                " KEY----- b3BlbnNzaC1rZXk"
            )),
            "paste [redacted]"
        );
    }

    #[test]
    fn url_userinfo_is_redacted_and_the_host_kept() {
        assert_eq!(
            r("clone https://jon:hunter2@git.example.com/repo.git now"),
            "clone https://[redacted]@git.example.com/repo.git now"
        );
        assert_eq!(
            r("ssh://git@example.com/repo.git"),
            "ssh://git@example.com/repo.git"
        );
    }

    #[test]
    fn secret_named_assignments_and_query_values_are_redacted() {
        for (input, expected) in [
            ("STRIPE_KEY=abc123 run", "STRIPE_KEY=[redacted] run"),
            (
                "export GITHUB_TOKEN=\"two words\" ok",
                "export GITHUB_TOKEN=\"[redacted]\" ok",
            ),
            (
                "GET /login?user=jon&password=hunter2&next=/",
                "GET /login?user=jon&password=[redacted]&next=/",
            ),
            ("?token=abc&x=1", "?token=[redacted]&x=1"),
            ("secret=s3", "secret=[redacted]"),
            ("api_key=k", "api_key=[redacted]"),
            ("PGPASSWORD=pw psql", "PGPASSWORD=[redacted] psql"),
            ("clientSecret=xyz", "clientSecret=[redacted]"),
            ("--password=pw", "--password=[redacted]"),
        ] {
            assert_eq!(r(input), expected, "{input}");
        }
    }

    #[test]
    fn password_and_token_arguments_are_redacted() {
        assert_eq!(
            r("mysql --password hunter2 -u root"),
            "mysql --password [redacted] -u root"
        );
        assert_eq!(r("gh auth --token abc123"), "gh auth --token [redacted]");
    }

    #[test]
    fn long_high_entropy_tokens_are_redacted() {
        assert_eq!(
            r("value aB3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3 here"),
            "value [redacted] here"
        );
    }

    #[test]
    fn ordinary_text_paths_commit_ids_and_uuids_are_kept() {
        for text in [
            "fix the login retry in src/auth/session.rs",
            "/etc/hosts has a typo",
            "rename MyVeryLongClassNameForTesting1234 to Short",
            "XMLHttpRequestFactoryProviderBean2 is unused",
            "test_a_prompt_summary_is_the_first_line_only_and_at_most_its_cap",
            "revert 2580adc4f1e9a4b0c3d2e1f00112233445566778",
            "sha256 e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "session 123e4567-e89b-12d3-a456-426614174000 ended",
            "max_tokens=100 is fine? no: tokens are not a token",
            "task-list and sk-learn are words",
            "compare a == b and x=1",
            "see https://example.com/path?q=rust&page=2",
            "components/UserProfile2Settings/IndexPageWrapper.tsx",
        ] {
            assert_eq!(r(text), text);
        }
    }

    #[test]
    fn the_owners_home_prefix_becomes_a_tilde() {
        assert_eq!(
            r("edit /Users/owner/work/app/src/main.rs"),
            "edit ~/work/app/src/main.rs"
        );
        assert_eq!(r("cd /Users/owner"), "cd ~");
        assert_eq!(
            r("/Users/ownership/x and /Users/owner2"),
            "/Users/ownership/x and /Users/owner2",
            "only the whole home directory is replaced"
        );
        assert_eq!(redact_with_home("/ is root", Some("/")), "/ is root");
    }

    #[test]
    fn redaction_is_idempotent() {
        for text in [
            secret_shape("STRIPE_KEY=sk_", "live_51HqLZ2EYpK8dQ8X5vT3nR9bC now"),
            "https://a:b@h/x --token t password=p /Users/owner/x".to_owned(),
            "password=-----BEGIN -----END -----BEGIN ".to_owned(),
            "password=-----BEGIN -----END ------x ".to_owned(),
            "--token -----BEGIN -----END x-----&y".to_owned(),
            "password='-----BEGIN -----END x-----' z\nnext".to_owned(),
        ] {
            let once = r(&text);
            assert_eq!(r(&once), once);
        }
    }

    fn send_message(text: &str, paths: &[&str], remote: bool) -> Command {
        Command::SendMessage {
            workspace_id: "w".into(),
            from: None,
            to: None,
            text: text.into(),
            paths: paths.iter().map(|p| (*p).into()).collect(),
            to_paths: Vec::new(),
            to_symbol: None,
            remote,
            sender_source: None,
            now: false,
        }
    }

    #[test]
    fn every_command_carrying_owner_or_agent_text_is_redacted() {
        let secret = "token=abc";
        let mut commands = [
            Command::SessionPrompt {
                session_id: "s".into(),
                summary: secret.into(),
                line_digests: Vec::new(),
            },
            Command::IntentSet {
                session_id: "s".into(),
                paths: vec![],
                summary: secret.into(),
            },
            Command::Remember {
                workspace_id: "w".into(),
                author: None,
                text: secret.into(),
                paths: vec![],
                symbol: None,
                tags: Vec::new(),
            },
            send_message(secret, &[], true),
            Command::Handoff {
                session_id: "s".into(),
                text: secret.into(),
                paths: vec![],
            },
        ];
        for command in &mut commands {
            redact_command(command);
            let json = serde_json::to_string(command).unwrap();
            assert!(json.contains("token=[redacted]"), "{json}");
        }
    }

    #[test]
    fn a_remote_message_naming_a_secret_shaped_path_is_refused() {
        let token = secret_shape("ghp_", "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789");
        for (case, path) in ["config/token=abc123", &format!("keys/{token}.txt")]
            .into_iter()
            .enumerate()
        {
            let refused = refuse_secret(&send_message("see these", &["src/ok.rs", path], true));
            let Some(langspan_core::Outcome::Error { code, .. }) = refused else {
                panic!("case {case} was not refused");
            };
            assert_eq!(code, "message_secret_shape", "case {case}");
            assert!(
                refuse_secret(&send_message("see these", &[path], false)).is_none(),
                "case {case}"
            );
        }
        assert_eq!(
            refuse_secret(&send_message("see these", &["src/api/upload.rs"], true)),
            None
        );
    }

    #[test]
    fn a_secret_looking_test_name_is_left_out_of_every_list_of_a_record() {
        let secret = secret_shape("ghp_", "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789");
        let results = || langspan_core::TestResults {
            failed: vec![secret.clone(), "net::times_out".into()],
            passed: vec![secret.clone(), "parser::keeps_order".into()],
            skipped: vec![secret.clone(), "needs_net".into()],
            all_passed: false,
            more_failed: false,
        };
        let mut command = Command::RecordCheck {
            workspace_id: "w".into(),
            name: "tests".into(),
            command: "cargo test".into(),
            command_id: Some("a".repeat(64)),
            tree_oid: "a".repeat(40),
            head_oid: None,
            inputs: vec![],
            result: langspan_core::CheckResult::Failed { exit_code: 101 },
            duration_ms: 1,
            symbol_findings: None,
            report: None,
            tests: Some(results()),
            rerun: Some(results()),
            writes_before: Some(0),
        };
        redact_command(&mut command);
        let Command::RecordCheck { tests, rerun, .. } = &command else {
            unreachable!()
        };
        for results in [tests, rerun] {
            let results = results.as_ref().unwrap();
            assert_eq!(results.failed, ["net::times_out"]);
            assert_eq!(results.passed, ["parser::keeps_order"]);
            assert_eq!(results.skipped, ["needs_net"]);
        }
    }

    #[test]
    fn bounded_redaction_stays_within_each_limit_and_is_a_fixed_point() {
        let home = Some("/Users/owner");
        let token = secret_shape("ghp_", "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789");
        for limit in [
            langspan_core::MAX_CHECK_COMMAND_BYTES,
            langspan_core::MAX_PROMPT_SUMMARY_BYTES,
            langspan_core::MAX_INTENT_SUMMARY_BYTES,
        ] {
            let mut texts = vec![
                String::from("cargo test --workspace"),
                format!("{} --token x", "a".repeat(limit - 11)),
                format!("{} --token x", "é".repeat((limit - 10) / 2)),
                format!("{} token=", "a".repeat(limit - 7)),
                format!("{}{token}", "a ".repeat((limit - token.len()) / 2)),
                format!("{} --password p --secret s", "b".repeat(limit - 32)),
                MARK.to_owned(),
            ];
            for width in limit - 24..=limit {
                let tail = " --token x password=y";
                let lead = if (width - tail.len()).is_multiple_of(2) {
                    ""
                } else {
                    "a"
                };
                let pad = "é".repeat((width - lead.len() - tail.len()) / 2);
                texts.push(format!("{lead}{pad}{tail}"));
            }
            for text in texts {
                assert!(text.len() <= limit, "fixture within the limit");
                let once = bounded(&text, limit, home);
                assert!(
                    !once.is_empty() && once.len() <= limit,
                    "{} bytes",
                    once.len()
                );
                assert_eq!(bounded(&once, limit, home), once, "{once}");
                for secret in [" x", "=y", "=p", " s", &token] {
                    assert!(!once.contains(secret), "{once}");
                }
                if text.len() + 9 > limit && text.contains("--token x") {
                    assert!(once.ends_with(MARK), "{once}");
                    let redacted = r(&text);
                    let cut = redacted.floor_char_boundary(limit - MARK.len());
                    let kept = once.strip_suffix(MARK).unwrap();
                    assert!(redacted.starts_with(kept), "{once}");
                    assert!(
                        kept.len() == cut || redacted[kept.len()..cut].starts_with('['),
                        "{once}"
                    );
                }
            }
        }
    }

    #[test]
    fn non_ascii_text_is_kept_intact() {
        assert_eq!(r("café token=été ünïcode"), "café token=[redacted] ünïcode");
    }
}
