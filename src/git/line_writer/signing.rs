use super::{Answer, Git, LineWriter, Seen};
use std::{ffi::OsString, fs, io, os::unix::fs::PermissionsExt, path::Path, time::Duration};

fn limit() -> Duration {
    crate::text::test_setting::at_most("LANGSPAN_TEST_SIGN_LIMIT_MS", Duration::from_secs(20))
}

#[derive(Default)]
pub(super) struct Signing {
    pub(super) wanted: bool,
    openpgp: Option<String>,
    x509: Option<String>,
}

impl Signing {
    pub(super) fn read(&mut self, name: &str, value: Option<&str>) {
        match name {
            "commit.gpgsign" => {
                let off = ["false", "no", "off", "0", ""];
                self.wanted = value.is_none_or(|value| !off.contains(&&*value.to_lowercase()));
            }
            "gpg.program" | "gpg.openpgp.program" => self.openpgp = value.map(str::to_owned),
            "gpg.x509.program" => self.x509 = value.map(str::to_owned),
            _ => {}
        }
    }

    /// They stay from one landing to the next: macOS examines a new program file before its
    /// first start, all in one queue.
    pub(super) fn scripts_that_never_ask(
        &self,
        place: &Path,
    ) -> io::Result<Vec<(&'static str, String)>> {
        let mut settings = Vec::new();
        for (name, program, usual) in [
            ("gpg.program", &self.openpgp, "gpg"),
            ("gpg.openpgp.program", &self.openpgp, "gpg"),
            ("gpg.x509.program", &self.x509, "gpgsm"),
        ] {
            let program = program.as_deref().unwrap_or(usual).replace('\'', r"'\''");
            let program = match program.strip_prefix("~/") {
                Some(below) => format!("\"$HOME\"/'{below}'"),
                None => format!("'{program}'"),
            };
            let script = place.join(name);
            let text = format!("#!/bin/sh\nexec {program} --batch --pinentry-mode error \"$@\"\n");
            if !fs::read_to_string(&script).is_ok_and(|there| there == text) {
                let new = place.join(format!("{name}.new"));
                fs::write(&new, text)?;
                fs::set_permissions(&new, fs::Permissions::from_mode(0o700))?;
                fs::rename(new, &script)?;
            }
            settings.push((name, script.display().to_string()));
        }
        Ok(settings)
    }
}

pub(super) fn never_asks() -> [(String, OsString); 2] {
    [
        ("SSH_ASKPASS".into(), crate::git::NO_ASKPASS.into()),
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
    ]
}

impl Git<'_> {
    pub(super) fn wants_signed<'a>(&mut self, pieces: impl IntoIterator<Item = &'a Seen>) {
        let signed = pieces.into_iter().any(|one| one.signed);
        self.signing.wanted |= signed && !self.writer.unsigned;
    }

    pub(super) fn sign(
        &mut self,
        one: &Seen,
        id: &str,
        parent: &str,
        tree: &str,
    ) -> Result<String, Answer> {
        let who = String::from_utf8_lossy(&one.who).into_owned();
        let (mut ask, before) = (String::new(), self.environment.len());
        for line in who.lines() {
            let Some((kind, rest)) = line.split_once(' ') else {
                continue;
            };
            if kind == "encoding" {
                ask = format!("-c i18n.commitEncoding={} ", rest.replace(' ', ""));
                continue;
            }
            let (name, rest) = rest.split_once('<').unwrap_or_default();
            let (email, date) = rest.rsplit_once("> ").unwrap_or_default();
            let kind = kind.to_uppercase();
            for (what, value) in [
                ("NAME", name.trim_end()),
                ("EMAIL", email),
                ("DATE", &format!("@{date}")),
            ] {
                let name = format!("GIT_{kind}_{what}");
                self.environment.push((name, value.into()));
            }
        }
        ask += &format!("commit-tree {tree} -S -p {parent} -F -");
        let ran = self.run_within(limit(), &ask, one.named(id));
        self.environment.truncate(before);
        let why = match ran {
            Ok((status, made, _)) if status.success() => {
                return Ok(String::from_utf8_lossy(&made).trim_end().to_owned());
            }
            Ok((_, _, errors)) => super::said(&errors),
            Err(Answer::NotNow(why)) => why,
            Err(answer) => return Err(answer),
        };
        Err(Answer::NotNow(format!(
            "it could not be signed without asking a person: {why}"
        )))
    }
}

impl LineWriter {
    #[must_use]
    pub(crate) fn unsigned(mut self, unsigned: bool) -> Self {
        self.unsigned = unsigned;
        self
    }

    pub(crate) fn try_to_sign(&self) -> Option<Result<(), String>> {
        let mut turn = super::lock(&self.turn);
        let tried = Git::new(self, &mut turn).and_then(|mut git| {
            let (line, _) = git.line()?;
            let wanted = git.signing.wanted;
            let ask = format!("commit-tree {}^{{tree}} -S -m try", line.base);
            Ok((wanted, wanted.then(|| git.run_within(limit(), &ask, ""))))
        });
        match tried {
            Ok((false, _)) => None,
            Ok((_, Some(Ok((status, _, errors))))) => Some(match status.success() {
                true => Ok(()),
                false => Err(super::said(&errors)),
            }),
            Ok((_, Some(Err(answer)))) | Err(answer) => Some(Err(format!("{answer:?}"))),
            Ok((_, None)) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn a_script_is_written_again_only_for_another_program() {
        let place = std::env::temp_dir().join(format!("ls-signs-{}", std::process::id()));
        fs::create_dir_all(&place).unwrap();
        let mut signing = Signing::default();
        let mut written = |program: &str| {
            signing.read("gpg.program", Some(program));
            signing.scripts_that_never_ask(&place).unwrap();
            let script = place.join("gpg.program");
            let text = fs::read_to_string(&script).unwrap();
            assert!(text.contains(program), "{text}");
            script.metadata().unwrap().ino()
        };
        let first = written("/bin/one");
        assert_eq!(written("/bin/one"), first);
        assert_ne!(written("/bin/two"), first);
        fs::remove_dir_all(place).unwrap();
    }
}
