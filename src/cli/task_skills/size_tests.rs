use super::*;
use std::process::{Command, Output};

fn skill_size(root: &Path) -> Output {
    let cache = std::env::var_os("LANGSPAN_GATE_CHECKS_CACHE").map_or_else(
        || {
            std::env::current_exe()
                .unwrap()
                .parent()
                .unwrap()
                .with_file_name("gate-checks-cache")
        },
        std::path::PathBuf::from,
    );
    Command::new("bash")
        .args([
            concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/gate-checks.sh"),
            "skill-size",
        ])
        .env("LANGSPAN_GATE_CHECKS_CACHE", cache)
        .current_dir(root)
        .output()
        .unwrap()
}

#[test]
fn tier1_reports_the_rendered_byte_count_of_every_task_skill() {
    let result = skill_size(Path::new("."));
    assert!(result.status.success(), "{result:?}");
    let expected: Vec<_> = SKILLS
        .iter()
        .map(|skill| format!("{}: {} bytes", skill.name, render(skill).len()))
        .collect();
    assert_eq!(
        String::from_utf8_lossy(&result.stdout)
            .lines()
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn the_land_skill_says_when_to_quarantine_for_how_long_and_when_to_remove_it() {
    let land = SKILLS
        .iter()
        .find(|skill| skill.name == "langspan-land")
        .unwrap();
    let text = render(land)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for phrase in [
        "Quarantine a confirmed flake",
        "open issue",
        "at most 14 days",
        "`quarantine` file",
        "drop it with the fix",
    ] {
        assert!(text.contains(phrase), "{phrase:?} missing from: {text}");
    }
}

#[test]
fn tier1_and_rust_agree_at_the_rendered_skill_limit() {
    let root = std::env::temp_dir().join(format!("langspan-skill-size-{}", std::process::id()));
    let cli = root.join("src").join("cli");
    fs::create_dir_all(&cli).unwrap();
    let skill = TaskSkill {
        name: "fixture",
        description: "café",
        body: "é\r\n",
    };
    fs::write(
        cli.join("task_skills.rs"),
        format!(
            r#"
pub const SKILLS: [TaskSkill; 1] = [
    TaskSkill {{ name: "{}", description: "{}", body: include_str!("body.md"), }},
];
"#,
            skill.name, skill.description
        ),
    )
    .unwrap();
    let rendered = render(&skill);
    let mut padding = "x".repeat(4096 - rendered.len());
    for expected in [true, false] {
        fs::write(cli.join("body.md"), format!("{}{padding}", skill.body)).unwrap();
        let rust = tests::fits_size_limit(rendered.len() + padding.len());
        assert_eq!(rust, expected);
        let result = skill_size(&root);
        assert_eq!(result.status.success(), rust, "{result:?}");
        if !expected {
            assert!(
                String::from_utf8_lossy(&result.stderr).contains("fixture: 4097 bytes"),
                "{result:?}"
            );
        }
        padding.push('x');
    }
    fs::remove_dir_all(root).unwrap();
}
