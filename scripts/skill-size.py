from pathlib import Path
import re
import sys


SOURCES = (Path("src/cli/task_skills.rs"), Path("src/task_skills.rs"))
LIMIT = 4096
HEADER = (
    '---\nname: {}\ndescription: "{}"\n---\n'
    '<!-- langspan-managed:task-skill:v1 -->\n'
    '<!-- Written by `langspan install --skill`; `langspan uninstall` removes this file. -->\n\n'
)
ENTRY = re.compile(
    r'TaskSkill\s*\{\s*name:\s*"([^"\\\n]+)",\s*description:\s*"([^"\\\n]*)",'
    r'\s*body:\s*include_str!\("([^"\\\n]+)"\),?\s*\}\s*,?\s*'
)


def rendered_sizes():
    source_path = next((path for path in SOURCES if path.is_file()), SOURCES[0])
    source = source_path.read_text(encoding="utf-8")
    table = re.search(r"^pub const SKILLS: \[TaskSkill; \d+\] = \[\s*(.*?)^\];", source, re.M | re.S)
    if not table or not table[1]:
        raise ValueError(f"cannot find the SKILLS entries in {source_path}")
    entries = table[1]
    while entries:
        entry = ENTRY.match(entries)
        if not entry:
            raise ValueError(f"cannot read a SKILLS entry in {source_path}; check its fields")
        name, description, body = entry.groups()
        header = HEADER.format(name, description).encode("utf-8")
        yield name, len(header) + len((source_path.parent / body).read_bytes())
        entries = entries[entry.end():]


if __name__ == "__main__":
    try:
        for name, size in rendered_sizes():
            report = f"{name}: {size} bytes"
            if size > LIMIT:
                raise ValueError(f"{report}; shorten the rendered skill to {LIMIT} bytes or fewer")
            print(report)
    except (OSError, ValueError) as error:
        sys.exit(f"skill-size: {error}")
