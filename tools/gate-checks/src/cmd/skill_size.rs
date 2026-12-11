use crate::{py, re, re_at};
use std::path::Path;

const SOURCES: [&str; 2] = ["src/cli/task_skills.rs", "src/task_skills.rs"];
const LIMIT: usize = 4096;

fn header(name: &str, description: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: \"{description}\"\n---\n<!-- langspan-managed:task-skill:v1 -->\n<!-- Written by `langspan install --skill`; `langspan uninstall` removes this file. -->\n\n"
    )
}

fn rendered_sizes(mut each: impl FnMut(&str, usize) -> Result<(), String>) -> Result<(), String> {
    let source_path = Path::new(
        SOURCES
            .iter()
            .find(|path| Path::new(path).is_file())
            .unwrap_or(&SOURCES[0]),
    );
    let source = py::read_text(source_path)?;
    let table = re!(r"(?ms)^pub const SKILLS: \[TaskSkill; \d+\] = \[\s*(.*?)^\];")
        .captures(&source)
        .and_then(|c| c.get(1).map(|m| m.as_str()))
        .filter(|entries| !entries.is_empty())
        .ok_or_else(|| {
            format!(
                "cannot find the SKILLS entries in {}",
                source_path.display()
            )
        })?;
    let mut entries = table;
    while !entries.is_empty() {
        let entry = re_at!(
            r#"TaskSkill\s*\{\s*name:\s*"([^"\\\n]+)",\s*description:\s*"([^"\\\n]*)",\s*body:\s*include_str!\("([^"\\\n]+)"\),?\s*\}\s*,?\s*"#
        )
        .captures(entries)
        .ok_or_else(|| {
            format!(
                "cannot read a SKILLS entry in {}; check its fields",
                source_path.display()
            )
        })?;
        let group = |i: usize| entry.get(i).map_or("", |m| m.as_str());
        let (name, description, body) = (group(1), group(2), group(3));
        let path = source_path.parent().unwrap_or(Path::new("")).join(body);
        let size = std::fs::metadata(&path)
            .map_err(|e| py::os_error(&e, &path))?
            .len() as usize;
        each(name, header(name, description).len() + size)?;
        let end = entry.get(0).map_or(entries.len(), |m| m.end());
        entries = &entries[end..];
    }
    Ok(())
}

pub fn main(_args: &[String]) -> i32 {
    let checked = rendered_sizes(|name, size| {
        let report = format!("{name}: {size} bytes");
        if size > LIMIT {
            return Err(format!(
                "{report}; shorten the rendered skill to {LIMIT} bytes or fewer"
            ));
        }
        println!("{report}");
        Ok(())
    });
    match checked {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("skill-size: {e}");
            1
        }
    }
}
