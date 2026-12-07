use crate::work_mix::{
    issue_areas::POLICY_PATH as PATH,
    policy::{NONE_DECLARED, Policy},
};
use serde_json::{Value, json};

/// The page's policy section: where it was read, then its shares, that
/// `branch` declares none and how to declare one, or why it can't be read.
pub(super) fn section(policy: &Result<Option<Policy>, String>, branch: &str) -> Value {
    let source = format!("{PATH} on {branch}");
    let mix = |[feature, bug, enabler]: [u64; 3]| json!({"feature": feature, "bug": bug, "enabler": enabler});
    match policy {
        Ok(Some(Policy { mix: m, per_area })) => {
            json!({"source": source, "state": "ok", "mix": mix(*m), "per_area": per_area})
        }
        // Without one, the page measures against the default (issue #743).
        Ok(None) => {
            json!({"source": source, "state": "none", "mix": mix(NONE_DECLARED.mix), "detail": format!(
                "{branch} declares no work mix, so the default of 70% features, 20% bugs and 10% enablers applies. To set one, commit {PATH} there, such as {{\"version\": 1, \"mix\": {{\"feature\": 70, \"bug\": 20, \"enabler\": 10}}}}"
            )})
        }
        Err(error) => super::failed(&source, error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work_mix::policy::{CLASSES, class, issue_class, parse, read};
    use std::time::Instant;

    #[test]
    fn each_known_type_has_one_class_and_others_have_none() {
        let classes: Vec<_> = super::super::history::TYPES
            .into_iter()
            .map(|kind| class(Some(kind)))
            .collect();
        let want = [
            "feature", "bug", "enabler", "enabler", "enabler", "enabler", "enabler",
        ];
        assert_eq!(classes, want.map(Some));
        assert_eq!(class(None), None);
        assert_eq!(class(Some("perf")), None);
    }

    #[test]
    fn an_issue_type_gives_the_class_of_the_work_it_names() {
        let classes = super::super::github::TYPES.map(issue_class);
        let want = [Some("feature"), Some("bug"), Some("enabler"), None, None];
        assert_eq!(classes, want);
        assert!(classes.iter().flatten().all(|c| CLASSES.contains(c)));
    }

    /// What Git answers for a branch with the file and one without it is
    /// what this verifies, so it runs Git on a temporary repository.
    #[test]
    fn read_takes_the_file_from_the_branch_and_none_when_it_has_none() {
        let repo = super::super::history::tests::TestRepo::new("work-mix");
        std::fs::create_dir_all(repo.root.join(".langspan")).unwrap();
        repo.git(&["commit", "--quiet", "--allow-empty", "-m", "start"]);
        repo.git(&["branch", "bare"]);
        let file = r#"{"version": 1, "mix": {"feature": 50, "bug": 25, "enabler": 25}}"#;
        std::fs::write(repo.root.join(PATH), file).unwrap();
        repo.git(&["add", "."]);
        repo.git(&["commit", "--quiet", "-m", "chore: the policy"]);
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        let found = read(&repo.root, "main", deadline).unwrap();
        assert_eq!(
            found,
            Some(Policy {
                mix: [50, 25, 25],
                per_area: None
            }),
            "version 1"
        );
        assert_eq!(read(&repo.root, "bare", deadline).unwrap(), None);
        std::fs::write(repo.root.join(PATH), "{}").unwrap();
        repo.git(&["commit", "--quiet", "-am", "chore: break it"]);
        let error = read(&repo.root, "main", deadline).unwrap_err().to_string();
        assert!(error.contains("not valid"), "{error}");
    }

    #[test]
    fn the_section_gives_the_shares_or_says_how_to_declare_them() {
        let ok = section(
            &Ok(Some(Policy {
                mix: [70, 20, 10],
                per_area: Some(2),
            })),
            "trunk",
        );
        assert_eq!(ok["mix"], json!({"feature": 70, "bug": 20, "enabler": 10}));
        assert_eq!(ok["per_area"], 2, "the limit is given");
        assert_eq!(ok["source"], ".langspan/work-mix.json on trunk");
        let none = section(&Ok(None), "trunk");
        assert_eq!(none["state"], "none");
        assert_eq!(none["mix"], ok["mix"], "the default is 70/20/10");
        let detail = none["detail"].as_str().unwrap();
        let example = detail.split_once("such as ").unwrap().1;
        assert!(parse(example.as_bytes()).is_ok(), "{detail}");
        let failed = section(&Err("cannot read".into()), "trunk");
        assert_eq!(
            (&failed["state"], &failed["error"]),
            (&json!("failed"), &json!("cannot read"))
        );
    }
}
