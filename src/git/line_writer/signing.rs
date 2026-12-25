use super::{Answer, Git, LineWriter, Seen};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::Duration,
};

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
            "commit.gpgsign" => self.wanted = crate::git::is_on(value),
            "gpg.program" | "gpg.openpgp.program" => self.openpgp = value.map(str::to_owned),
            "gpg.x509.program" => self.x509 = value.map(str::to_owned),
            _ => {}
        }
    }

    pub(super) fn scripts_that_never_ask(
        &self,
        programs: &Path,
    ) -> Result<Vec<(&'static str, String)>, crate::Error> {
        let mut settings = Vec::new();
        let [gpg, gpgsm] = USUAL;
        for (name, program, usual) in [
            ("gpg.program", &self.openpgp, gpg),
            ("gpg.openpgp.program", &self.openpgp, gpg),
            ("gpg.x509.program", &self.x509, gpgsm),
        ] {
            let script = script_for(programs, program.as_deref().unwrap_or(usual))?;
            settings.push((name, script.display().to_string()));
        }
        Ok(settings)
    }
}

const USUAL: [&str; 2] = ["gpg", "gpgsm"];

fn script_for(programs: &Path, program: &str) -> Result<PathBuf, crate::Error> {
    let quoted = program.replace('\'', r"'\''");
    let quoted = match quoted.strip_prefix("~/") {
        Some(below) => format!("\"$HOME\"/'{below}'"),
        None => format!("'{quoted}'"),
    };
    let text = format!(
        "#!/bin/sh\n[ $# -gt 0 ] || exit 0\nexec {quoted} --batch --pinentry-mode error \"$@\"\n"
    );
    let name = crate::ids::wire_id("signs", &[&text]);
    crate::git::program::shared(programs, &name, &text)
}

pub(crate) fn write_usual_scripts(programs: &Path) -> Result<(), crate::Error> {
    USUAL
        .iter()
        .try_for_each(|program| script_for(programs, program).map(drop))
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
            let (line, _, _) = git.line(&[])?;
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
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    #[test]
    fn each_program_has_one_script_and_its_first_start_does_not_reach_the_program() {
        let place = std::env::temp_dir().join(format!("ls-signs-{}", std::process::id()));
        let (program, reached) = (place.join("key program"), place.join("reached"));
        fs::create_dir_all(place.join("scripts")).unwrap();
        fs::write(
            &program,
            format!("#!/bin/sh\n: > '{}'\n", reached.display()),
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        let mut signing = Signing::default();
        let scripts = place.join("scripts");
        let mut names = |program: &str| {
            signing.read("gpg.program", Some(program));
            let settings = signing.scripts_that_never_ask(&scripts).unwrap();
            settings
                .into_iter()
                .map(|(_, script)| script)
                .collect::<Vec<_>>()
        };
        let first = names(program.to_str().unwrap());
        assert_eq!(first[0], first[1]);
        assert!(!reached.exists(), "nobody signs yet");
        let written = |script: &str| fs::metadata(script).unwrap().modified().unwrap();
        let at = written(&first[0]);
        let other = names("/bin/two");
        assert!(other[0] != first[0] && other[2] == first[2]);
        assert_eq!(names(program.to_str().unwrap()), first);
        assert_eq!(written(&first[0]), at, "it is not written again");
        assert!(
            Command::new(&first[0])
                .arg("-x")
                .status()
                .unwrap()
                .success()
        );
        assert!(reached.exists());
        fs::remove_dir_all(place).unwrap();
    }
}
