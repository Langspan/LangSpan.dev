use std::process::Command;

const USAGE: &str = "Check that a pull request becomes one Conventional Commit when it is squashed.

main squash-merges every pull request, and the squash commit's subject is the
pull request's title, so the title is what release-please reads for the
version and the release notes.

Usage:
  gate-checks pr-title --title-env NAME [--base REV] [--head REV]
      The title (read from the environment variable NAME, never from the
      command line) must be type(scope)!: summary with a type the release
      notes know, or a git revert's `Revert \"...\"`. With --base, every
      commit in REV..HEAD (or ..--head) that is not a merge is read too: when
      one marks a breaking change (type!: or a BREAKING CHANGE: footer), the
      title must carry the `!`, since squashing keeps only the title.
  gate-checks pr-title --queue --base REV [--head REV]
      A merge-queue commit: every first-parent commit in REV..HEAD must be a
      squash commit (one parent) whose subject passes the title check above.
Exit status: 0 pass, 1 a check failed, 2 usage or git error.
";

const TYPES: &str = "feat|fix|perf|build|revert|docs|test|refactor|ci|chore|style";

fn conventional(subject: &str) -> bool {
    let pattern = format!(r#"\A(?:(?:{TYPES})(?:\([^()\s]+\))?!?: \S|Revert ")"#);
    regex::Regex::new(&pattern).is_ok_and(|re| re.is_match(subject))
}

fn marked_breaking(subject: &str) -> bool {
    let pattern = format!(r"\A(?:{TYPES})(?:\([^()\s]+\))?!: ");
    regex::Regex::new(&pattern).is_ok_and(|re| re.is_match(subject))
}

fn breaking(message: &str) -> bool {
    let subject = message.lines().next().unwrap_or("");
    let footer = regex::Regex::new(r"(?m)^BREAKING[ -]CHANGE: ");
    let typed = regex::Regex::new(r"\A[a-z]+(?:\([^()\s]+\))?!: ");
    typed.is_ok_and(|re| re.is_match(subject)) || footer.is_ok_and(|re| re.is_match(message))
}

struct Commit {
    sha: String,
    parents: usize,
    message: String,
}

fn commits(base: &str, head: &str, first_parent: bool) -> Result<Vec<Commit>, String> {
    let range = format!("{base}..{head}");
    let mut args = vec!["log", "--format=%H %P%x00%B%x01"];
    if first_parent {
        args.push("--first-parent");
    }
    args.push(&range);
    let out = Command::new("git")
        .args(&args)
        .output()
        .map_err(|e| format!("pr-title: cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "pr-title: git log {range} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut found = Vec::new();
    for record in text.split('\x01') {
        let record = record.trim_matches('\n');
        let Some((ids, message)) = record.split_once('\0') else {
            continue;
        };
        let mut words = ids.split_whitespace();
        let Some(sha) = words.next() else {
            continue;
        };
        found.push(Commit {
            sha: sha.chars().take(12).collect(),
            parents: words.count(),
            message: message.trim_end_matches('\n').to_string(),
        });
    }
    Ok(found)
}

fn title_problems(title: &str, base: Option<&str>, head: &str) -> Result<Vec<String>, String> {
    let mut problems = Vec::new();
    let title = title.trim();
    if title.contains('\n') {
        problems.push("the title has more than one line".to_string());
    }
    if !conventional(title) {
        problems.push(format!(
            "the title {title:?} is not a Conventional Commit; write it as type(scope): summary with a type of {}, such as fix(cli): name the missing flag",
            TYPES.replace('|', ", ")
        ));
        return Ok(problems);
    }
    let Some(base) = base else {
        return Ok(problems);
    };
    if marked_breaking(title) {
        return Ok(problems);
    }
    for commit in commits(base, head, false)? {
        if commit.parents < 2 && breaking(&commit.message) {
            problems.push(format!(
                "commit {} marks a breaking change, but the title does not; squashing keeps only the title, so add the ! (such as feat!: ...) or move the breaking change to a pull request of its own",
                commit.sha
            ));
        }
    }
    Ok(problems)
}

fn queue_problems(base: &str, head: &str) -> Result<Vec<String>, String> {
    let found = commits(base, head, true)?;
    if found.is_empty() {
        return Err(format!(
            "pr-title: the merge-queue commit has no commit in {base}..{head}"
        ));
    }
    let mut problems = Vec::new();
    for commit in found {
        let subject = commit.message.lines().next().unwrap_or("");
        if commit.parents != 1 {
            problems.push(format!(
                "commit {} has {} parents: the merge queue must squash (the main ruleset's merge method), so each pull request is one commit",
                commit.sha, commit.parents
            ));
        } else if !conventional(subject) {
            problems.push(format!(
                "commit {} has the subject {subject:?}, which is not a Conventional Commit; the pull request's title becomes it, so fix the title",
                commit.sha
            ));
        }
    }
    Ok(problems)
}

pub fn main(argv: &[String]) -> i32 {
    let (mut title_env, mut base, mut head, mut queue) = (None, None, "HEAD".to_string(), false);
    let mut index = 0;
    while index < argv.len() {
        match (argv[index].as_str(), argv.get(index + 1)) {
            ("--queue", _) => {
                queue = true;
                index += 1;
                continue;
            }
            ("--title-env", Some(v)) => title_env = Some(v.clone()),
            ("--base", Some(v)) if !v.is_empty() => base = Some(v.clone()),
            ("--head", Some(v)) if !v.is_empty() => head.clone_from(v),
            ("-h" | "--help", _) => {
                print!("{USAGE}");
                return 0;
            }
            _ => {
                eprint!("{USAGE}");
                return 2;
            }
        }
        index += 2;
    }
    let checked = match (queue, title_env, base.as_deref()) {
        (true, None, Some(base)) => queue_problems(base, &head),
        (false, Some(name), base) => match std::env::var(&name) {
            Ok(title) => title_problems(&title, base, &head),
            Err(_) => Err(format!(
                "pr-title: the environment variable {name} holding the title is not set"
            )),
        },
        _ => {
            eprint!("{USAGE}");
            return 2;
        }
    };
    match checked {
        Err(e) => {
            eprintln!("{e}");
            2
        }
        Ok(problems) if problems.is_empty() => {
            println!("pr-title: clean");
            0
        }
        Ok(problems) => {
            for problem in &problems {
                println!("pr-title: {problem}");
            }
            1
        }
    }
}
