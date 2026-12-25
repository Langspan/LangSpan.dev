use crate::{
    own_folders::World,
    support::{self, git},
};
use serde_json::json;
use std::{fs, time::Instant};

#[test]
#[ignore = "measures; run it by name on a quiet machine"]
fn an_agent_waits_this_long() {
    let files = std::env::var("SPEED_FILES").map_or(1000, |files| files.parse().unwrap());
    let world = World::new();
    let person = world.person();
    let text = "fn line() { let x = 1; }\n".repeat(200);
    for file in 0..files {
        let dir = person.join(format!("d{}", file / 50));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(format!("f{file}.rs")),
            format!("// {file}\n{text}"),
        )
        .unwrap();
    }
    git(&person, &["add", "-A"]);
    git(&person, &["commit", "-qm", "many"]);
    git(&person, &["push", "-q", "origin", "main"]);
    world.agrees();
    world.on();
    let _daemon = world.coordinator();
    for name in ["first", "second"] {
        let agent = world.agent(name);
        let begins = Instant::now();
        let mut said = String::new();
        support::wait_until("a folder", crate::line_by_itself::LIMIT, || {
            said = agent.write(&person.join("mine.txt"), "x\n").unwrap_err();
            said.contains("ready: ")
        });
        let folder = agent.sent_away_in(&said);
        let ready = begins.elapsed().as_millis();
        fs::write(folder.join(name), "x\n").unwrap();
        let run = json!({"command": format!("cd {} && git commit", folder.display())});
        let begins = Instant::now();
        git(&folder, &["add", name]);
        git(&folder, &["commit", "-qm", name]);
        let commit = begins.elapsed().as_millis();
        agent.event("PostToolUse", &person, "Bash", &run);
        support::wait_until("main to have it", crate::line_by_itself::LIMIT, || {
            world.on_main().first().is_some_and(|one| one == name)
        });
        let main = begins.elapsed().as_millis();
        let begins = Instant::now();
        agent.event("PreToolUse", &person, "Bash", &run);
        let moved = begins.elapsed().as_millis();
        println!(
            "SPEED files={files} agent={name} folder={ready} commit={commit} main={main} moved={moved} ms"
        );
    }
}
