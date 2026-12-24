/// `OWNER/NAME` from a GitHub remote URL, or `None`. The URL itself may hold
/// a credential, so it is never kept or shown.
pub(crate) fn repository(url: &str) -> Option<String> {
    let path = match url.strip_prefix("git@github.com:") {
        Some(path) => path,
        None => {
            let rest = (url.strip_prefix("https://")).or_else(|| url.strip_prefix("ssh://"))?;
            let (host, path) = rest.split_once('/')?;
            let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
            (host == "github.com").then_some(path)?
        }
    };
    let path = path.trim_end_matches('/');
    let (owner, name) = path.strip_suffix(".git").unwrap_or(path).split_once('/')?;
    let valid = |part: &str| {
        !part.is_empty() && (part.bytes()).all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    (valid(owner) && valid(name)).then(|| format!("{owner}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_github_remote_names_its_repository_and_nothing_else_does() {
        for url in [
            "git@github.com:Langspan/LangSpan.dev.git",
            "https://github.com/Langspan/LangSpan.dev",
            "https://x-access:secret@github.com/Langspan/LangSpan.dev.git/",
            "ssh://git@github.com/Langspan/LangSpan.dev.git",
        ] {
            let named = repository(url);
            assert_eq!(named.as_deref(), Some("Langspan/LangSpan.dev"), "{url}");
        }
        for url in [
            "https://gitlab.com/o/r.git",
            "https://github.com.evil.example/o/r",
            "https://github.com/o",
            "https://github.com/o/r/extra",
            "git@github.com:o/r;rm -rf",
            "/srv/repo.git",
            "",
        ] {
            assert_eq!(repository(url), None, "{url}");
        }
    }
}
