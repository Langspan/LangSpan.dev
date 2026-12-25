//! What a Git remote's answer to a push means.

/// True when Git's text says the host decided, rather than that it could not
/// be reached: HTTP 401 or 403, or a refusal, denial or protection rule.
pub(crate) fn permanent(said: &str) -> bool {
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

/// True when Git's text, in the C locale, says that no host answered.
pub(crate) fn unreachable(said: &str) -> bool {
    let lower = said.to_ascii_lowercase();
    let no_answer = [
        "could not resolve",
        "timed out",
        "connection refused",
        "connection reset",
        "connection closed",
        "failed to connect",
        "couldn't connect",
        "network is",
        "no route to host",
        "early eof",
        "empty reply",
        "error: 5",
        "http 5",
    ];
    !permanent(said) && no_answer.iter().any(|needle| lower.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_host_that_did_not_answer_may_answer_later() {
        for said in [
            "ssh: Could not resolve hostname example.com: nodename nor servname provided",
            "fatal: unable to access: Failed to connect to 127.0.0.1 port 1: Couldn't connect to server",
            "ssh: connect to host example.com port 22: Network is unreachable",
            "error: RPC failed; HTTP 503 curl 22 The requested URL returned error: 503",
        ] {
            assert!(unreachable(said), "{said}");
        }
        for said in [
            "remote: Repository not found.",
            "Git operation deadline elapsed",
            "fatal: '/gone' does not appear to be a git repository",
            "fatal: couldn't find remote ref refs/heads/main",
            "Host key verification failed.",
            "git@example.com: Permission denied (publickey).",
            "fatal: could not read Username for 'https://example.com': terminal prompts disabled",
        ] {
            assert!(!unreachable(said), "{said}");
        }
    }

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
