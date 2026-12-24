use super::revision;
use crate::Error;
use serde::Deserialize;
use std::{path::Path, time::Instant};

pub(crate) const CONFIG_PATH: &str = ".langspan/land.json";
const CONFIG_LIMIT: usize = 64 * 1024;
const MAX_TIMEOUT_S: u64 = 3600;
const MAX_WORDS: usize = 64;
const MAX_WORD_BYTES: usize = 4096;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Policy {
    version: u32,
    pub(crate) onto: String,
    #[serde(default = "origin")]
    pub(crate) remote: String,
    pub(crate) gate: Vec<String>,
    #[serde(default = "half_an_hour")]
    pub(crate) timeout_s: u64,
    #[serde(default)]
    pub(crate) policy: Vec<String>,
}

fn origin() -> String {
    "origin".into()
}

fn half_an_hour() -> u64 {
    1800
}

impl Policy {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let bad = |why: String| Error::from(format!("{CONFIG_PATH} is not valid: {why}"));
        let read: Self = serde_json::from_slice(bytes).map_err(|why| bad(why.to_string()))?;
        if read.version != 1 {
            return Err(bad(format!("it has version {}, not 1", read.version)));
        }
        revision(&read.onto).map_err(|why| bad(format!("onto {why}")))?;
        revision(&read.remote).map_err(|why| bad(format!("remote {why}")))?;
        let fits = |word: &String| word.len() <= MAX_WORD_BYTES && !word.contains('\0');
        if read.gate.first().is_none_or(String::is_empty)
            || read.gate.len() > MAX_WORDS
            || !read.gate.iter().all(fits)
        {
            return Err(bad(format!(
                "give the command to run as gate, a list of 1 to {MAX_WORDS} words of at most {MAX_WORD_BYTES} bytes"
            )));
        }
        if !(1..=MAX_TIMEOUT_S).contains(&read.timeout_s) {
            return Err(bad(format!("give a timeout_s of 1 to {MAX_TIMEOUT_S}")));
        }
        Ok(read)
    }

    pub(crate) fn read(root: &Path, commit: &str, deadline: Instant) -> Result<Self, Error> {
        Self::find(root, commit, deadline)?.ok_or_else(|| {
            format!(
                "{commit} has no {CONFIG_PATH}, which names the branch to land on and its check"
            )
            .into()
        })
    }

    pub(crate) fn find(
        root: &Path,
        commit: &str,
        deadline: Instant,
    ) -> Result<Option<Self>, Error> {
        let spec = format!("{commit}:{CONFIG_PATH}");
        let ask = ["cat-file", "blob", &spec];
        let (status, bytes) = super::run_with_env(root, &ask, &[], deadline, CONFIG_LIMIT)?;
        if !status.success() {
            let ask = ["ls-tree", "--full-tree", commit, "--", CONFIG_PATH];
            return match super::output(root, &ask, deadline, 1024)?.is_empty() {
                true => Ok(None),
                false => Err(format!("{CONFIG_PATH} at {commit} cannot be read").into()),
            };
        }
        let read = Self::parse(&bytes).map_err(|why| format!("at {commit}, {why}"))?;
        Ok(Some(read))
    }
}

pub(crate) fn declared(root: &Path, commit: &str, deadline: Instant) -> bool {
    let spec = format!("{commit}:{CONFIG_PATH}");
    super::run_with_env(root, &["cat-file", "-e", &spec], &[], deadline, 64)
        .is_ok_and(|(status, _)| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_policy_that_cannot_be_read_is_not_a_missing_one() {
        let root = std::env::temp_dir().join(format!("ls-policy-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let until = Instant::now() + std::time::Duration::from_secs(60);
        let git = |args: &[&str]| crate::git::output(&root, args, until, 8192).unwrap();
        git(&["init", "-q"]);
        let commit = |subject| {
            let who = [
                "-c",
                "user.name=Dev",
                "-c",
                "user.email=dev@example.invalid",
            ];
            let how = ["commit", "-q", "--allow-empty", "-m", subject];
            git(&[who.as_slice(), &how].concat());
        };
        commit("none");
        assert!(Policy::find(&root, "HEAD", until).unwrap().is_none());
        assert!(Policy::find(&root, &"1".repeat(40), until).is_err());
        std::fs::create_dir(root.join(".langspan")).unwrap();
        std::fs::write(root.join(CONFIG_PATH), "{}").unwrap();
        git(&["add", "."]);
        commit("one");
        let blob = git(&["rev-parse", &format!("HEAD:{CONFIG_PATH}")]);
        let (two, rest) = std::str::from_utf8(&blob).unwrap().trim().split_at(2);
        std::fs::remove_file(root.join(".git/objects").join(two).join(rest)).unwrap();
        let lost = Policy::find(&root, "HEAD", until).unwrap_err().to_string();
        assert!(lost.contains("cannot be read"), "{lost}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_unknown_key_is_refused_by_its_name() {
        let read = |keys: &str| {
            let file = format!(r#"{{"version":1,"onto":"main","gate":["true"]{keys}}}"#);
            Policy::parse(file.as_bytes()).map_err(|why| why.to_string())
        };
        assert!(read("").is_ok_and(|read| read.remote == "origin" && read.timeout_s == 1800));
        for key in ["gaet", "close_issue", "issue_ci", "quarantine", "promote"] {
            let why = read(&format!(r#","{key}":[]"#)).unwrap_err();
            assert!(why.contains(&format!("unknown field `{key}`")), "{why}");
        }
        for (keys, why) in [
            (r#","timeout_s":0"#, "timeout_s"),
            (r#","remote":"--all""#, "remote"),
        ] {
            assert!(read(keys).unwrap_err().contains(why));
        }
        let no_gate = Policy::parse(br#"{"version":1,"onto":"main","gaet":["true"]}"#);
        assert!(no_gate.unwrap_err().to_string().contains("`gaet`"));
        for gate in ["[]", r#"[""]"#, r#"["a\u0000"]"#] {
            let file = format!(r#"{{"version":1,"onto":"main","gate":{gate}}}"#);
            assert!(Policy::parse(file.as_bytes()).is_err(), "{gate}");
        }
    }
}
