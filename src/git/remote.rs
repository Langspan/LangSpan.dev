//! What a Git remote's answer to a push means.

/// True when Git's text says the host decided, rather than that it could not
/// be reached: HTTP 401 or 403, or a refusal, denial or protection rule.
pub fn permanent(said: &str) -> bool {
    let lower = said.to_ascii_lowercase();
    [
        "error: 401",
        "error: 403",
        "http 401",
        "http 403",
        "refusing",
        "denied",
        "protected",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_is_permanent_only_when_git_says_the_host_decided() {
        for said in [
            "error: RPC failed; HTTP 403 curl 22 The requested URL returned error: 403",
            "fatal: unable to access: The requested URL returned error: 401",
            "remote: error: refusing refs/langspan/peers/x",
            "git@example.com: Permission denied (publickey).",
            "remote: error: GH006: Protected branch update failed",
        ] {
            assert!(permanent(said), "{said}");
        }
        for said in [
            "fatal: unable to access: Could not resolve host: example.com",
            "ssh: connect to host example.com port 22: Connection timed out",
            "",
        ] {
            assert!(!permanent(said), "{said}");
        }
    }
}
