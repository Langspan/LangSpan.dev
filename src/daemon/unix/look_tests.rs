use super::{
    owner::READ_AGAIN_EVERY,
    prune_tests::{Harness, snapshot_of},
};
use crate::daemon::scan_worker::Looked;
use langspan_core::{Command, Outcome, SourceOrigin, ToolIdentity, ToolResult};

const FILE: &str = "src/lib.rs";
const BODY: &str = "pub fn one_fn() {}\n";

fn begins(session_id: &str, workspace_id: &str) -> Command {
    Command::SessionRegister {
        session_id: session_id.into(),
        workspace_id: workspace_id.into(),
        parent: None,
        headless: false,
    }
}

fn by(tool: &str) -> ToolIdentity {
    ToolIdentity {
        operation_id: format!("operation-{tool}"),
        source: "claude-code".into(),
        tool: tool.into(),
        input_digest: "0".repeat(64),
    }
}

fn changed(session_id: &str, tool: &str) -> Command {
    Command::ObserveTool {
        session_id: session_id.into(),
        operation: by(tool),
        paths: vec![FILE.into()],
        result: ToolResult::Succeeded,
        lease_id: None,
        written: None,
    }
}

struct Looks(Harness, Vec<String>);

impl Looks {
    fn new(tag: &str) -> Self {
        Self(Harness::new(tag, &[("app", BODY)]).0, Vec::new())
    }

    fn within(&mut self, ms: u64) -> Vec<(String, Vec<String>)> {
        let mut looks = Vec::new();
        for _ in 0..ms / 100 {
            self.0.clock.advance(100);
            self.0.step(None);
            if let Ok((of, (previous, Looked { named, again }))) = self.0.scan_jobs.try_recv() {
                self.1.extend(again);
                looks.push((of.workspace_id.clone(), named));
                let snapshot = snapshot_of(&of.root, BODY);
                self.0.deliver_after(previous.unwrap(), of, snapshot);
            }
        }
        looks
    }

    fn says(&mut self, id: &str, command: Command) -> Outcome {
        let said = self.0.request(id, command);
        assert!(!matches!(said, Outcome::Error { .. }), "{id}: {said:?}");
        said
    }
}

#[test]
fn an_edit_the_host_names_asks_for_a_look_at_its_files_alone() {
    let mut looks = Looks::new("named");
    looks.within(20_000);
    while looks.within(100).is_empty() {}
    looks.within(3000);
    let session_id = String::from("in-app");
    let admit = Command::AdmitTool {
        session_id: session_id.clone(),
        paths: vec![FILE.into()],
        ttl_ms: 60_000,
        operation: by("Edit"),
        base: Vec::new(),
        regions: Vec::new(),
        exclusive_files: true,
        revalidated_from: Vec::new(),
        overwrites: Vec::new(),
        whole_file: Vec::new(),
        called: Vec::new(),
    };
    looks.says("again", begins(&session_id, "app"));
    let Outcome::Admitted { lease } = looks.says("admit", admit) else {
        panic!("not admitted");
    };
    let mut seen = looks.within(500);
    let source = Command::ObserveSource {
        session_id: session_id.clone(),
        files: vec![langspan_core::ObservedFile {
            path: FILE.into(),
            state: langspan_core::FileState::Missing,
        }],
        origin: SourceOrigin::Write,
    };
    let over = Command::Complete {
        session_id: session_id.clone(),
        lease_id: lease.lease_id,
    };
    for (id, command) in [
        ("edited", changed(&session_id, "Edit")),
        ("source", source),
        ("over", over),
    ] {
        looks.says(id, command);
        seen.extend(looks.within(500));
    }
    let named = ("app".to_owned(), vec![FILE.to_owned()]);
    assert_eq!(seen, [named.clone(), named], "before the edit and after it");
    looks.says("first", changed(&session_id, "Write"));
    looks.says("shell", changed(&session_id, "Bash"));
    looks.says("both", changed(&session_id, "Write"));
    let seen: Vec<_> = looks.within(500).into_iter().map(|(_, at)| at).collect();
    let one_whole = [vec![FILE.to_owned()], Vec::new()];
    assert_eq!(seen, one_whole, "a shell call can change any file");
}

#[test]
fn a_file_a_session_read_is_read_again_every_half_hour_and_no_other() {
    let mut looks = Looks::new("again");
    looks.says("in", begins("s1", "app"));
    let read = Command::ObserveSource {
        session_id: "s1".into(),
        files: vec![langspan_core::ObservedFile {
            path: FILE.into(),
            state: langspan_core::FileState::Missing,
        }],
        origin: SourceOrigin::Read,
    };
    looks.says("read", read);
    looks.within(20_000);
    let half_an_hour = READ_AGAIN_EVERY.as_millis() as u64;
    for round in 1..3 {
        assert!(looks.1.is_empty(), "{round}: {:?}", looks.1);
        looks.0.clock.advance(half_an_hour - 40_000 * (2 - round));
        looks.within(40_000);
        assert_eq!(std::mem::take(&mut looks.1), [FILE], "{round}");
        looks.within(40_000);
    }
}

#[test]
fn an_agents_own_folder_is_left_to_its_hooks_until_its_session_ends() {
    let mut looks = Looks::new("own");
    let state = looks.0.owner.as_ref().unwrap().parts.directory.clone();
    let folder = state.join("folders/work-1/alice");
    std::fs::create_dir_all(&folder).unwrap();
    let register = Command::WorkspaceRegister {
        workspace_id: "own".into(),
        root: folder.display().to_string(),
    };
    looks.says("register", register);
    let (alice, bob) = ("claude-code.alice", "codex.bob");
    looks.says("alice", begins(alice, "own"));
    let count = |looks: &mut Looks, ms, of: &str| {
        let looks = looks.within(ms).into_iter();
        looks.filter(|(id, _)| id == of).count()
    };
    assert!(count(&mut looks, 60_000, "own") > 0, "its first look");
    assert_eq!(
        count(&mut looks, 300_000, "own"),
        0,
        "nothing was done there"
    );
    assert!(count(&mut looks, 60_000, "app") > 0, "a person works there");
    let seen = Command::SessionSeen {
        session_id: alice.into(),
    };
    looks.says("seen", seen);
    assert_eq!(count(&mut looks, 60_000, "own"), 1, "after a shell call");
    looks.says("bob", begins(bob, "own"));
    assert!(count(&mut looks, 120_000, "own") > 2, "two work there");
    for (session_id, looked) in [(bob, false), (alice, true)] {
        let session_id = session_id.to_owned();
        looks.says(
            &format!("{session_id}-ends"),
            Command::SessionEnd { session_id },
        );
        assert_eq!(count(&mut looks, 5_000, "own"), usize::from(looked));
        assert_eq!(count(&mut looks, 60_000, "own"), 0);
    }
}
