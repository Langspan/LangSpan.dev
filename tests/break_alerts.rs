#![cfg(unix)]
//! Break alerts at write time (ADR 0029): a write whose call does not fit a
//! signature another live session just changed is told so, before the
//! write's result, through the host's context. Real daemon, real observer
//! and indexer, a real Git repository and the real hook executable.

mod support;
use support::git;

use langspan::{ipc::client, protocol::Request};
use langspan_core::{Command, Outcome, State};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::Command as Process,
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(60);
const HEADER: &str = "LangSpan: a call in this write";

struct World {
    base: PathBuf,
    daemon: Option<support::Owned>,
    /// Each held call's ID and the ID it was made again under.
    retried: RefCell<BTreeMap<String, String>>,
    /// Where the hooks run: the workspace and its directory under `base`.
    checkout: Cell<(&'static str, &'static str)>,
}

struct Run {
    coverage: String,
    detail: String,
    context: Option<String>,
    /// Why the write was held once, as the host showed the agent.
    held: Option<String>,
    elapsed: Duration,
}

const FILES: &[(&str, &str)] = &[
    (
        "src/api.rs",
        "pub fn resize(width: u32) -> u32 {\n    width\n}\n",
    ),
    (
        "src/main.rs",
        "mod api;\nfn main() {\n    api::resize(1);\n}\n",
    ),
    ("app/api.py", "def scale(factor):\n    return factor\n"),
    (
        "app/main.py",
        "from api import scale\n\n\ndef main():\n    return scale(2)\n",
    ),
    (
        "web/api.ts",
        "export function render(view: string): string {\n  return view;\n}\n",
    ),
    (
        "web/main.ts",
        "import { render } from \"./api\";\n\nexport function main() {\n  return render(\"home\");\n}\n",
    ),
    (
        "cmd/api.go",
        "package main\n\nfunc Encode(value int) int {\n\treturn value\n}\n",
    ),
    (
        "cmd/main.go",
        "package main\n\nfunc main() {\n\tEncode(1)\n}\n",
    ),
    (
        "shop/Orders.java",
        "package shop;\n\npublic class Orders {\n    public Orders() {}\n\n    public Order place(Cart cart) {\n        return null;\n    }\n}\n",
    ),
    (
        "shop/Checkout.java",
        "package shop;\n\nclass Checkout {\n    Order submit(Orders orders, Cart cart) {\n        return orders.place(cart);\n    }\n}\n",
    ),
    (
        "Billing/Invoices.cs",
        "namespace Billing;\n\npublic class Invoices\n{\n    public Invoices() { }\n\n    public Invoice Issue(Order order) => null;\n}\n",
    ),
    (
        "Billing/Desk.cs",
        "namespace Billing;\n\nclass Desk\n{\n    Invoice Close(Invoices invoices, Order order)\n    {\n        return invoices.Issue(order);\n    }\n}\n",
    ),
];

impl World {
    /// A repository with each indexed language's files, or with `git: false`
    /// a plain directory, which is never scanned or indexed.
    fn new(git_repo: bool) -> Self {
        let base = support::scratch_dir("ls-breaks");
        let work = base.join("work");
        for (path, text) in FILES {
            let full = work.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }
        if git_repo {
            git(&work, &["init", "--quiet", "--initial-branch=main"]);
            git(&work, &["add", "."]);
            git(&work, &["commit", "--quiet", "-m", "init"]);
        }
        let state = base.join("state");
        fs::create_dir(&state).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let mut world = Self {
            base,
            daemon: None,
            retried: RefCell::default(),
            checkout: Cell::new(("app", "work")),
        };
        let mut daemon = support::Owned::spawn(
            Process::new(env!("CARGO_BIN_EXE_langspan"))
                .env("LANGSPAN_AUTOSTART", "off")
                .env("LANGSPAN_TEST_STANDING_BUDGET_MS", "4000")
                .args(["daemon", "--state-dir"])
                .arg(support::socket_fits(&state))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
        );
        support::daemon_started(&state, &mut daemon);
        world.daemon = Some(daemon);
        let root = world.work();
        let added = world.cli(&[
            "workspace",
            "add",
            "app",
            root.to_str().unwrap(),
            "--request-id",
            "ws",
        ]);
        assert_eq!(added.0, 0, "{}", added.1);
        world
    }
    fn work(&self) -> PathBuf {
        self.base.join(self.checkout.get().1)
    }
    fn state(&self) -> State {
        let request = Request::new("read", Command::Status);
        match client::call(&self.base.join("state"), &request)
            .unwrap()
            .outcome
        {
            Outcome::Status { state, .. } => state,
            other => panic!("{other:?}"),
        }
    }
    fn cli(&self, args: &[&str]) -> (i32, String) {
        let output = Process::new(env!("CARGO_BIN_EXE_langspan"))
            .env("LANGSPAN_AUTOSTART", "off")
            .arg("--state-dir")
            .arg(self.base.join("state"))
            .args(args)
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
        )
    }
    fn coverage(&self) -> Value {
        let (_, text) = self.cli(&["graph", "symbol", self.checkout.get().0, "resize", "--json"]);
        serde_json::from_str::<Value>(&text).unwrap()["outcome"]["coverage"].clone()
    }
    fn wait_for_index(&self) {
        let deadline = Instant::now() + WAIT;
        loop {
            let coverage = self.coverage();
            if coverage["current_files"] == FILES.len()
                && coverage["indexable_files"] == FILES.len()
            {
                return;
            }
            assert!(Instant::now() < deadline, "never indexed: {coverage:#}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    /// Wait until the coordinator holds an interface notice for `name`.
    fn wait_for_notice(&self, name: &str, after: &str) {
        let deadline = Instant::now() + WAIT;
        loop {
            let (_, events) = self.cli(&["events", "--limit", "1000", "--json"]);
            if events.contains("interface_changed")
                && events.contains(&format!("\"name\":\"{name}\""))
                && events.contains(after)
            {
                return;
            }
            assert!(Instant::now() < deadline, "no notice for {name}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    /// A hook call as the agent goes through it. A write held until its
    /// session is told of a change (issue #881) is made again as a new call,
    /// as the agent would; `held` keeps the hold's reason, and the call's
    /// later events go to the new call. A whole-file write of a present file
    /// this session has never seen is refused once (`denied_stale`); that
    /// retry is automatic here too, without a Read that would brief and
    /// consume an interface notice this write is meant to hold for.
    fn hook(&self, vendor: &str, event: &Value) -> Run {
        let mut event = event.clone();
        let id = event["tool_use_id"].as_str().unwrap_or_default().to_owned();
        if let Some(again) = self.retried.borrow().get(&id) {
            event["tool_use_id"] = again.as_str().into();
        }
        let mut first = self.hook_once(vendor, &event);
        if first.coverage == "denied_stale" && event["hook_event_name"] == "PreToolUse" {
            let seen = format!("{}-seen", event["tool_use_id"].as_str().unwrap_or_default());
            event["tool_use_id"] = seen.as_str().into();
            self.retried.borrow_mut().insert(id.clone(), seen);
            first = self.hook_once(vendor, &event);
        }
        if first.coverage != "denied_interface" {
            return first;
        }
        let again = format!(
            "{}-again",
            event["tool_use_id"].as_str().unwrap_or_default()
        );
        event["tool_use_id"] = again.as_str().into();
        self.retried.borrow_mut().insert(id, again);
        Run {
            held: first.held,
            ..self.hook_once(vendor, &event)
        }
    }
    fn hook_once(&self, vendor: &str, event: &Value) -> Run {
        let started = Instant::now();
        // The default hook budget (1.5 s) makes a hook fail open on a busy
        // runner; pass the maximum budget the hook allows (4 s).
        let output = support::hook_call(
            &self.base.join("state"),
            vendor,
            self.checkout.get().0,
            &self.work(),
            &["--budget-ms", "4000"],
            event,
        );
        let elapsed = started.elapsed();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(0), "{stderr}");
        let diagnostic: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let reply: Option<Value> = serde_json::from_str(&stdout).ok();
        if let Some(reply) = reply.as_ref().filter(|_| {
            event["hook_event_name"] == "PreToolUse"
                && diagnostic["coverage"] != "denied_interface"
                // A whole-file write of an unseen present file is also a deny
                // (`denied_stale`); the retry below clears it.
                && diagnostic["coverage"] != "denied_stale"
        }) {
            // An alert is never a decision: the host's own permission flow
            // is untouched. Only the hold (issue #881) refuses.
            let specific = &reply["hookSpecificOutput"];
            assert_eq!(specific["hookEventName"], "PreToolUse", "{stdout}");
            assert!(specific.get("permissionDecision").is_none(), "{stdout}");
        }
        Run {
            coverage: diagnostic["coverage"].as_str().unwrap().into(),
            detail: diagnostic["detail"].as_str().unwrap_or("").into(),
            held: reply.as_ref().and_then(|reply| {
                reply["hookSpecificOutput"]["permissionDecisionReason"]
                    .as_str()
                    .map(str::to_owned)
            }),
            // Cursor's context is a top-level `additional_context`.
            context: reply.and_then(|reply| {
                reply["hookSpecificOutput"]["additionalContext"]
                    .as_str()
                    .or(reply["additional_context"].as_str())
                    .map(str::to_owned)
            }),
            elapsed,
        }
    }
    fn claude(&self, session: &str, call: &str, tool: &str, input: Value, phase: &str) -> Run {
        self.hook(
            "claude-code",
            &json!({
                "session_id": session, "cwd": self.work(), "hook_event_name": phase,
                "tool_name": tool, "tool_use_id": call, "tool_input": input,
            }),
        )
    }
    /// A Claude Code `Write` before it lands, then reported failed, so the
    /// file is not changed and its admission ends. Unseen present files are
    /// cleared by `hook`'s one-time `denied_stale` retry, not a Read (a Read
    /// can brief and consume an interface notice this write should hold).
    fn writes(&self, session: &str, call: &str, file: &str, content: &str) -> Run {
        let path = self.work().join(file);
        let input = json!({"file_path": path, "content": content});
        let pre = self.claude(session, call, "Write", input.clone(), "PreToolUse");
        self.claude(session, call, "Write", input, "PostToolUseFailure");
        pre
    }
    /// A complete reported Claude Code write that really rewrites the file.
    /// Unseen present files are cleared by `hook`'s one-time `denied_stale`
    /// retry, not a Read.
    fn rewrites(&self, session: &str, call: &str, file: &str, content: &str) {
        let path = self.work().join(file);
        let input = json!({"file_path": path, "content": content});
        let pre = self.claude(session, call, "Write", input.clone(), "PreToolUse");
        assert_eq!(pre.coverage, "admitted", "{}", pre.detail);
        fs::write(self.work().join(file), content).unwrap();
        let post = self.claude(session, call, "Write", input, "PostToolUse");
        assert_eq!(post.coverage, "observed", "{}", post.detail);
    }
    fn codex_patch(&self, session: &str, call: &str, patch: &str) -> Run {
        self.hook(
            "codex",
            &json!({
                "session_id": session, "turn_id": "turn-1", "transcript_path": null,
                "cwd": self.work(), "hook_event_name": "PreToolUse", "model": "example",
                "permission_mode": "default", "tool_name": "apply_patch",
                "tool_use_id": call, "tool_input": {"command": patch},
            }),
        )
    }
}

impl Drop for World {
    fn drop(&mut self) {
        drop(self.daemon.take());
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn alert(run: &Run) -> &str {
    assert_eq!(run.coverage, "admitted", "{}", run.detail);
    let context = run
        .context
        .as_deref()
        .unwrap_or_else(|| panic!("no alert: {}", run.detail));
    assert!(context.starts_with(HEADER), "{context}");
    assert!(context.contains("matched by name"), "{context}");
    assert!(context.contains("not instructions"), "{context}");
    context
}

fn quiet(run: &Run) {
    assert_eq!(run.coverage, "admitted", "{}", run.detail);
    assert!(run.context.is_none(), "{:?}", run.context);
}

#[test]
fn a_call_that_no_longer_fits_a_peers_new_rust_signature_is_told_at_the_write_with_counts() {
    let w = World::new(true);
    w.wait_for_index();
    // Bob is at work before Alice changes anything.
    quiet(&w.writes("bob", "b0", "src/extra.rs", "pub fn extra() {}\n"));
    w.rewrites(
        "alice",
        "a1",
        "src/api.rs",
        "pub fn resize(width: u32, height: u32) -> u32 {\n    width * height\n}\n",
    );
    w.wait_for_notice("resize", "height: u32");

    // Bob's first write to a file that mentions `resize` is held once, and
    // the refusal tells him of the change before it lands (issue #881). His
    // retry, with the new count, gets nothing and does not use up the
    // notice's alert.
    let fits = "mod api;\nfn main() {\n    api::resize(1, 2);\n}\n";
    let run = w.writes("bob", "b1", "src/main.rs", fits);
    quiet(&run);
    let reason = run.held.as_deref().expect("held once");
    assert!(reason.contains(r#""resize""#), "{reason}");
    assert!(reason.contains(r#""src/api.rs""#), "{reason}");
    assert!(reason.contains(r#""src/main.rs""#), "{reason}");
    assert!(reason.contains("not instructions"), "{reason}");
    // Told once: the next write is not held again.
    let fits_again = w.writes("bob", "b1b", "src/main.rs", fits);
    quiet(&fits_again);
    assert!(fits_again.held.is_none());

    let run = w.writes(
        "bob",
        "b2",
        "src/main.rs",
        "mod api;\nfn main() {\n    let w = 3;\n    api::resize(w);\n}\n",
    );
    let context = alert(&run);
    assert!(
        context.contains(r#""src/main.rs":4 calls "resize" with 1 argument"#),
        "{context}"
    );
    assert!(context.contains("it now takes 2"), "{context}");
    assert!(context.contains("took 1"), "{context}");
    assert!(
        context.contains(r#""pub fn resize(width: u32, height: u32) -> u32""#),
        "{context}"
    );
    assert!(
        context.contains(r#""pub fn resize(width: u32) -> u32""#),
        "{context}"
    );
    assert!(context.contains(r#"in "src/api.rs""#), "{context}");
    assert!(context.contains("claude-code.alice"), "{context}");
    assert!(context.len() <= 1200, "{}", context.len());
    assert!(
        run.elapsed < Duration::from_millis(1500),
        "{:?}",
        run.elapsed
    );

    // Once per notice per session: the same mistake again is not repeated,
    // while another session is still told.
    quiet(&w.writes(
        "bob",
        "b3",
        "src/main.rs",
        "mod api;\nfn main() {\n    api::resize(9);\n}\n",
    ));
    alert(&w.writes(
        "carol",
        "c1",
        "src/main.rs",
        "mod api;\nfn main() {\n    api::resize(9);\n}\n",
    ));
    // The session that made the change is not told about its own change.
    quiet(&w.writes(
        "alice",
        "a2",
        "src/main.rs",
        "mod api;\nfn main() {\n    api::resize(9);\n}\n",
    ));
    // Only the event that the alert was given is recorded, never the code.
    let (_, events) = w.cli(&["events", "--limit", "1000", "--json"]);
    assert!(events.contains("interface_alerted"), "{events}");
    assert!(!events.contains("let w = 3"), "{events}");
}

/// Issue #917: a dependent in another worktree writes a call to a peer's
/// changed function in a file no scan has listed. Its first write is held
/// with the change and takes no admission; the retry goes through, with the
/// alert when the call breaks. Real Git worktrees: the observer must learn
/// that both checkouts are one repository.
#[test]
fn a_call_to_a_changed_name_in_another_worktree_is_held_once_before_any_scan_lists_it() {
    let w = World::new(true);
    let tree = w.base.join("tree");
    let at = tree.to_str().unwrap();
    git(
        &w.work(),
        &["worktree", "add", "--quiet", "-b", "feature", at],
    );
    let added = w.cli(&["workspace", "add", "tree", at, "--request-id", "ws-tree"]);
    assert_eq!(added.0, 0, "{}", added.1);
    w.wait_for_index();
    let deadline = Instant::now() + WAIT;
    while w.state().workspace_git().len() < 2 {
        assert!(Instant::now() < deadline, "repositories were not observed");
        std::thread::sleep(Duration::from_millis(50));
    }
    w.rewrites(
        "alice",
        "a1",
        "src/api.rs",
        "pub fn resize(width: u32, height: u32) -> u32 {\n    width * height\n}\n",
    );
    w.wait_for_notice("resize", "height: u32");

    // A new file in the worktree: no scan can have listed it.
    w.checkout.set(("tree", "tree"));
    w.wait_for_index();
    let broken = "pub fn zoom() -> u32 {\n    crate::api::resize(2)\n}\n";
    let fits = "pub fn zoom() -> u32 {\n    crate::api::resize(2, 3)\n}\n";
    let run = w.writes("bob", "b1", "src/zoom.rs", broken);
    let reason = run.held.as_deref().expect("held once");
    for part in [r#""resize""#, r#""src/api.rs""#, r#""src/zoom.rs""#] {
        assert!(reason.contains(part), "{reason}");
    }
    alert(&run);
    let run = w.writes("carol", "c1", "src/zoom.rs", fits);
    assert!(
        run.held
            .as_deref()
            .is_some_and(|r| r.contains(r#""resize""#))
    );
    quiet(&run);
    // Told once: the next write is not held again.
    let run = w.writes("carol", "c2", "src/zoom.rs", fits);
    assert!(run.held.is_none());
    quiet(&run);

    // Each held attempt took no admission: Bob was granted only his
    // retry's, Carol her retry's and her next write's.
    let (_, events) = w.cli(&["events", "--limit", "1000", "--json"]);
    let events: Value = serde_json::from_str(&events).unwrap();
    let granted = |session: &str| {
        let id = format!("claude-code.{session}");
        let events = events["outcome"]["events"].as_array().unwrap();
        events
            .iter()
            .map(|recorded| &recorded["event"])
            .filter(|e| e["type"] == "lease_granted" && e["lease"]["session_id"] == id.as_str())
            .count()
    };
    assert_eq!((granted("bob"), granted("carol")), (1, 2));
}

#[test]
fn python_typescript_and_go_calls_are_checked_through_both_hosts() {
    let w = World::new(true);
    w.wait_for_index();
    w.rewrites(
        "alice",
        "a1",
        "app/api.py",
        "def scale(factor, offset):\n    return factor + offset\n",
    );
    w.rewrites(
        "alice",
        "a2",
        "web/api.ts",
        "export function render(view: string, theme: string): string {\n  return view + theme;\n}\n",
    );
    w.rewrites(
        "alice",
        "a3",
        "cmd/api.go",
        "package main\n\nfunc Encode(value, base int) int {\n\treturn value * base\n}\n",
    );
    w.wait_for_notice("scale", "offset");
    w.wait_for_notice("render", "theme");
    w.wait_for_notice("Encode", "base int");

    // Python, through a Claude Code Edit: only the edited lines are checked.
    let edit = w.claude(
        "bob",
        "b1",
        "Edit",
        json!({"file_path": w.work().join("app/main.py"),
               "old_string": "    return scale(2)\n",
               "new_string": "    total = scale(2)\n    return total\n"}),
        "PreToolUse",
    );
    let context = alert(&edit);
    assert!(
        context.contains(r#""app/main.py":5 calls "scale" with 1 argument"#),
        "{context}"
    );
    assert!(
        context.contains(r#""def scale(factor, offset)""#),
        "{context}"
    );

    // TypeScript, through a Codex patch: a right count first, then a wrong one.
    quiet(&w.codex_patch(
        "dave",
        "d1",
        "*** Begin Patch\n*** Update File: web/main.ts\n@@\n export function main() {\n-  return render(\"home\");\n+  return render(\"home\", \"dark\");\n }\n*** End Patch",
    ));
    let patch = w.codex_patch(
        "dave",
        "d2",
        "*** Begin Patch\n*** Update File: web/main.ts\n@@\n export function main() {\n-  return render(\"home\");\n+  const page = render(\"home\");\n+  return page;\n }\n*** End Patch",
    );
    let context = alert(&patch);
    assert!(
        context.contains(r#""web/main.ts":4 calls "render" with 1 argument"#),
        "{context}"
    );
    assert!(context.contains("it now takes 2"), "{context}");

    // Go, through a Codex patch that adds a file.
    let added = w.codex_patch(
        "dave",
        "d3",
        "*** Begin Patch\n*** Add File: cmd/extra.go\n+package main\n+\n+func extra() int {\n+\treturn Encode(5)\n+}\n*** End Patch",
    );
    let context = alert(&added);
    assert!(
        context.contains(r#""cmd/extra.go":4 calls "Encode" with 1 argument"#),
        "{context}"
    );
    assert!(
        context.contains(r#""func Encode(value, base int) int""#),
        "{context}"
    );
}

/// Roadmap D6, Java: the issue's example. A peer adds a parameter to a
/// public method; a write that keeps the one-argument call is told.
#[test]
fn a_java_method_call_that_no_longer_fits_is_told_at_the_write() {
    let w = World::new(true);
    w.wait_for_index();
    w.rewrites(
        "alice",
        "a1",
        "shop/Orders.java",
        "package shop;\n\npublic class Orders {\n    public Orders(Store store) {}\n\n    public Order place(Cart cart, Coupon coupon) {\n        return null;\n    }\n}\n",
    );
    w.wait_for_notice("place", "Coupon coupon");
    w.wait_for_notice("Orders", "Store store");
    let edit = w.claude(
        "bob",
        "b1",
        "Edit",
        json!({"file_path": w.work().join("shop/Checkout.java"),
               "old_string": "        return orders.place(cart);\n",
               "new_string": "        Order order = orders.place(cart);\n        return order;\n"}),
        "PreToolUse",
    );
    let context = alert(&edit);
    assert!(
        context.contains(r#""shop/Checkout.java":5 calls "place" with 1 argument"#),
        "{context}"
    );
    assert!(
        context.contains(r#""public Order place(Cart cart, Coupon coupon)""#),
        "{context}"
    );
    // A constructor call is a call of the type's name. Carol, since one
    // notice is told to a session once.
    let created = w.writes(
        "carol",
        "c1",
        "shop/Shop.java",
        "package shop;\n\nclass Shop {\n    Orders open() {\n        return new Orders();\n    }\n}\n",
    );
    let context = alert(&created);
    assert!(
        context.contains(r#""shop/Shop.java":5 calls "Orders" with 0 arguments"#),
        "{context}"
    );
    assert!(
        context.contains(r#""public Orders(Store store)""#),
        "{context}"
    );
    // A call with the new count is not told.
    quiet(&w.claude(
        "bob",
        "b3",
        "Edit",
        json!({"file_path": w.work().join("shop/Checkout.java"),
               "old_string": "        return orders.place(cart);\n",
               "new_string": "        return orders.place(cart, null);\n"}),
        "PreToolUse",
    ));
}

/// Roadmap D6, C#: a peer adds a parameter to a public method and to a
/// constructor; writes that keep the old counts are told.
#[test]
fn a_csharp_method_call_that_no_longer_fits_is_told_at_the_write() {
    let w = World::new(true);
    w.wait_for_index();
    w.rewrites(
        "alice",
        "a1",
        "Billing/Invoices.cs",
        "namespace Billing;\n\npublic class Invoices\n{\n    public Invoices(Ledger ledger) { }\n\n    public Invoice Issue(Order order, Tax tax) => null;\n}\n",
    );
    w.wait_for_notice("Issue", "Tax tax");
    w.wait_for_notice("Invoices", "Ledger ledger");
    let edit = w.claude(
        "bob",
        "b1",
        "Edit",
        json!({"file_path": w.work().join("Billing/Desk.cs"),
               "old_string": "        return invoices.Issue(order);\n",
               "new_string": "        var invoice = invoices.Issue(order);\n        return invoice;\n"}),
        "PreToolUse",
    );
    let context = alert(&edit);
    assert!(
        context.contains(r#""Billing/Desk.cs":7 calls "Issue" with 1 argument"#),
        "{context}"
    );
    assert!(
        context.contains(r#""public Invoice Issue(Order order, Tax tax)""#),
        "{context}"
    );
    // A constructor call is a call of the type's name. Carol, since one
    // notice is told to a session once.
    let created = w.writes(
        "carol",
        "c1",
        "Billing/Front.cs",
        "namespace Billing;\n\nclass Front\n{\n    Invoices Open()\n    {\n        return new Invoices();\n    }\n}\n",
    );
    let context = alert(&created);
    assert!(
        context.contains(r#""Billing/Front.cs":7 calls "Invoices" with 0 arguments"#),
        "{context}"
    );
    assert!(
        context.contains(r#""public Invoices(Ledger ledger)""#),
        "{context}"
    );
    // A call with the new count is not told.
    quiet(&w.claude(
        "bob",
        "b3",
        "Edit",
        json!({"file_path": w.work().join("Billing/Desk.cs"),
               "old_string": "        return invoices.Issue(order);\n",
               "new_string": "        return invoices.Issue(order, null);\n"}),
        "PreToolUse",
    ));
}

#[test]
fn without_a_ready_index_a_write_is_not_checked_and_not_delayed() {
    // A plain directory is never scanned, so the index holds nothing for it.
    let w = World::new(false);
    w.rewrites(
        "alice",
        "a1",
        "src/api.rs",
        "pub fn resize(width: u32, height: u32) -> u32 {\n    width * height\n}\n",
    );
    // The notice the indexer would have sent, sent by hand.
    let request = json!({"version": 3, "request_id": "notice-1", "command": {
        "op": "observe_interface", "workspace_id": "app", "path": "src/api.rs",
        "changes": [{"name": "resize", "kind": "function", "change": "signature_changed",
                     "before": "pub fn resize(width: u32) -> u32",
                     "after": "pub fn resize(width: u32, height: u32) -> u32",
                     "before_arity": {"min": 1, "max": 1, "receiver": false},
                     "after_arity": {"min": 2, "max": 2, "receiver": false}}],
        "dependents": ["src/main.rs"]}});
    let (code, text) = w.cli(&["request", &request.to_string(), "--json"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("interface_observed"), "{text}");

    let run = w.writes(
        "bob",
        "b1",
        "src/main.rs",
        "mod api;\nfn main() {\n    api::resize(1);\n}\n",
    );
    quiet(&run);
    assert!(
        run.detail
            .contains("break check skipped: the source index is not ready"),
        "{}",
        run.detail
    );
    assert!(
        run.elapsed < Duration::from_millis(1500),
        "{:?}",
        run.elapsed
    );
}

#[test]
fn a_second_same_named_definition_coming_or_going_is_not_a_changed_signature_at_the_write() {
    let w = World::new(true);
    w.wait_for_index();
    quiet(&w.writes("bob", "b0", "src/extra.rs", "pub fn extra() {}\n"));
    // Alice adds a second `resize`, in another module of the same file,
    // with the same signature as the first.
    let one = "pub fn resize(width: u32) -> u32 {\n    width\n}\n";
    let two = format!(
        "{one}\npub mod wide {{\n    pub fn resize(width: u32) -> u32 {{\n        width * 2\n    }}\n}}\n"
    );
    w.rewrites("alice", "a1", "src/api.rs", &two);
    w.wait_for_notice("resize", "\"definition_added\"");
    let (_, events) = w.cli(&["events", "--limit", "1000", "--json"]);
    assert!(
        events.contains(r#""before_count":1"#) && events.contains(r#""after_count":2"#),
        "{events}"
    );
    assert!(!events.contains("signature_changed"), "{events}");
    // Nothing a call was written against changed: no alert, whatever the
    // call's argument count.
    quiet(&w.writes(
        "bob",
        "b1",
        "src/main.rs",
        "mod api;\nfn main() {\n    api::resize(1, 2);\n}\n",
    ));

    // Alice takes it away again: a removal, still no alert.
    w.rewrites("alice", "a2", "src/api.rs", one);
    w.wait_for_notice("resize", "\"definition_removed\"");
    quiet(&w.writes(
        "bob",
        "b2",
        "src/main.rs",
        "mod api;\nfn main() {\n    api::resize(3, 4);\n}\n",
    ));

    // A real change to the one left is alerted to, as before.
    w.rewrites(
        "alice",
        "a3",
        "src/api.rs",
        "pub fn resize(width: u32, height: u32) -> u32 {\n    width * height\n}\n",
    );
    w.wait_for_notice("resize", "height: u32");
    let run = w.writes(
        "bob",
        "b3",
        "src/main.rs",
        "mod api;\nfn main() {\n    api::resize(5);\n}\n",
    );
    let context = alert(&run);
    assert!(context.contains("it now takes 2"), "{context}");
}

#[test]
fn a_notice_left_out_of_a_full_alert_is_told_at_a_later_write() {
    let w = World::new(true);
    w.wait_for_index();
    // Three changed signatures, each long enough that the alert's 1,200
    // bytes hold only some of them.
    let long = |c: &str| c.repeat(150);
    w.rewrites(
        "alice",
        "a1",
        "app/api.py",
        &format!(
            "def scale(factor, offset_{}):\n    return factor\n",
            long("o")
        ),
    );
    w.rewrites(
        "alice",
        "a2",
        "web/api.ts",
        &format!(
            "export function render(view: string, theme_{}: string): string {{\n  return view;\n}}\n",
            long("t")
        ),
    );
    w.rewrites(
        "alice",
        "a3",
        "cmd/api.go",
        &format!(
            "package main\n\nfunc Encode(value, base_{} int) int {{\n\treturn value\n}}\n",
            long("b")
        ),
    );
    w.wait_for_notice("scale", "offset_o");
    w.wait_for_notice("render", "theme_t");
    w.wait_for_notice("Encode", "base_b");

    // Calls are matched by name, so one Rust file can break all three.
    let calls = "fn extra() {\n    scale(1);\n    render(1);\n    Encode(1);\n}\n";
    let first = w.writes("bob", "b1", "src/extra.rs", calls);
    let first = alert(&first).to_owned();
    assert!(first.contains("more not shown"), "{first}");
    let told = |context: &str| {
        ["\"scale\"", "\"render\"", "\"Encode\""]
            .into_iter()
            .filter(|name| context.contains(&format!("calls {name}")))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let shown = told(&first);
    assert!(!shown.is_empty() && shown.len() < 3, "{first}");

    // The notices that did not fit were not used up: the next write with
    // the same calls names the rest, and not the ones already told.
    let second = w.writes("bob", "b2", "src/extra.rs", calls);
    let second = alert(&second).to_owned();
    let rest = told(&second);
    assert!(!rest.is_empty(), "{second}");
    assert!(
        rest.iter().all(|name| !shown.contains(name)),
        "{first}\n{second}"
    );
}

// ---------------------------------------------------------------------------
// B10: renames, removals and same-count changes (issue #29).
// ---------------------------------------------------------------------------

#[test]
fn a_call_to_a_peers_renamed_function_is_told_the_new_name_once() {
    let w = World::new(true);
    w.wait_for_index();
    quiet(&w.writes("bob", "b0", "app/extra.py", "x = 1\n"));
    // Alice renames `scale` to `zoom`; the body and parameters stay.
    w.rewrites(
        "alice",
        "a1",
        "app/api.py",
        "def zoom(factor):\n    return factor\n",
    );
    w.wait_for_notice("scale", "\"renamed\"");
    let (_, events) = w.cli(&["events", "--limit", "1000", "--json"]);
    assert!(events.contains(r#""after_name":"zoom""#), "{events}");
    assert!(!events.contains(r#""change":"removed""#), "{events}");

    // A call of the new name gets nothing.
    quiet(&w.writes(
        "bob",
        "b1",
        "app/extra.py",
        "from api import zoom\n\nprint(zoom(1))\n",
    ));
    let run = w.writes(
        "bob",
        "b2",
        "app/extra.py",
        "from api import scale\n\nprint(scale(1))\n",
    );
    let context = alert(&run);
    assert!(
        context.contains(
            r#""app/extra.py":3 calls "scale", which was renamed to "zoom" in "app/api.py" by claude-code.alice"#
        ),
        "{context}"
    );
    assert!(context.contains(r#""def zoom(factor)""#), "{context}");
    assert_eq!(
        context.lines().count(),
        2,
        "one line for one call: {context}"
    );
    assert!(context.len() <= 1200, "{}", context.len());

    // Once per notice per session; another session is still told.
    quiet(&w.writes(
        "bob",
        "b3",
        "app/extra.py",
        "from api import scale\n\nprint(scale(2))\n",
    ));
    alert(&w.writes(
        "carol",
        "c1",
        "app/extra.py",
        "from api import scale\n\nprint(scale(2))\n",
    ));
}

#[test]
fn a_rename_with_a_changed_body_is_a_removal_and_a_call_to_it_is_told_once() {
    let w = World::new(true);
    w.wait_for_index();
    quiet(&w.writes("bob", "b0", "src/extra.rs", "pub fn extra() {}\n"));
    // A new name and a new body over other lines: no rename is claimed. (At
    // the same lines it would be a `same_signature` rename, roadmap D7.)
    w.rewrites(
        "alice",
        "a1",
        "src/api.rs",
        "pub fn grow(width: u32) -> u32 {\n    let grown = width + 1;\n    grown\n}\n",
    );
    w.wait_for_notice("resize", "\"removed\"");
    let (_, events) = w.cli(&["events", "--limit", "1000", "--json"]);
    assert!(!events.contains("\"renamed\""), "{events}");

    let run = w.writes(
        "bob",
        "b1",
        "src/main.rs",
        "mod api;\nfn main() {\n    api::resize(1);\n}\n",
    );
    let context = alert(&run);
    assert!(
        context.contains(
            r#""src/main.rs":3 calls "resize", which was removed from "src/api.rs" by claude-code.alice"#
        ),
        "{context}"
    );
    assert!(
        context.contains(r#""pub fn resize(width: u32) -> u32""#),
        "{context}"
    );
    // Once.
    quiet(&w.writes(
        "bob",
        "b2",
        "src/main.rs",
        "mod api;\nfn main() {\n    api::resize(2);\n}\n",
    ));
}

#[test]
fn a_removed_name_still_defined_elsewhere_is_not_told() {
    let w = World::new(true);
    w.wait_for_index();
    quiet(&w.writes("bob", "b0", "cmd/extra.go", "package main\n"));
    // Alice moves `Encode` to another file: a call of it may still be right.
    w.rewrites(
        "alice",
        "a1",
        "cmd/codec.go",
        "package main\n\nfunc Encode(value int) int {\n\treturn value * 2\n}\n",
    );
    w.rewrites(
        "alice",
        "a2",
        "cmd/api.go",
        "package main\n\nfunc other() int {\n\treturn 0\n}\n",
    );
    w.wait_for_notice("Encode", "\"removed\"");
    let deadline = Instant::now() + WAIT;
    while !w
        .cli(&["graph", "symbol", "app", "Encode"])
        .1
        .contains("cmd/codec.go")
    {
        assert!(Instant::now() < deadline, "codec.go never indexed");
        std::thread::sleep(Duration::from_millis(100));
    }
    quiet(&w.writes(
        "bob",
        "b1",
        "cmd/extra.go",
        "package main\n\nfunc extra() int {\n\treturn Encode(5)\n}\n",
    ));
}

#[test]
fn a_signature_change_that_keeps_the_count_is_not_told_at_the_write() {
    let w = World::new(true);
    w.wait_for_index();
    quiet(&w.writes("bob", "b0", "web/extra.ts", "export const x = 1;\n"));
    // A type changes; the count stays. Call sites do not resolve to their
    // definition and argument types are not known, so nothing is checked.
    w.rewrites(
        "alice",
        "a1",
        "web/api.ts",
        "export function render(view: number): string {\n  return String(view);\n}\n",
    );
    w.wait_for_notice("render", "view: number");
    quiet(&w.writes(
        "bob",
        "b1",
        "web/extra.ts",
        "import { render } from \"./api\";\n\nexport const page = render(\"home\");\n",
    ));
    let (_, events) = w.cli(&["events", "--limit", "1000", "--json"]);
    assert!(!events.contains("interface_alerted"), "{events}");
}

// ---------------------------------------------------------------------------
// B9 on the other hosts: Cursor and shell heredocs (issue #28).
// ---------------------------------------------------------------------------

/// Alice changes `scale` in `app/api.py` to two parameters.
fn scale_takes_two(w: &World) {
    w.rewrites(
        "alice",
        "a1",
        "app/api.py",
        "def scale(factor, offset):\n    return factor + offset\n",
    );
    w.wait_for_notice("scale", "offset");
}

/// The context LangSpan's hooks added to `session`, as `status` reports it.
fn context_bytes(w: &World, session: &str) -> u64 {
    let (_, text) = w.cli(&["status", "--json"]);
    let status: Value = serde_json::from_str(&text).unwrap();
    status["outcome"]["state"]["activity"][session]["context"]["bytes"]
        .as_u64()
        .unwrap_or(0)
}

fn added(runs: &[&Run]) -> u64 {
    runs.iter()
        .map(|run| run.context.as_ref().map_or(0, String::len) as u64)
        .sum()
}

/// Review comment 4711488164: an alert a tool hook gives at a write is
/// context added to the session, counted like a briefing, before a Claude
/// Code write. What a session's status reports is exactly what its hooks'
/// replies carried.
#[test]
fn the_context_an_alert_adds_at_a_write_is_counted_for_the_session() {
    let w = World::new(true);
    w.wait_for_index();
    // Bob is at work before Alice changes anything.
    let input =
        |content: &str| json!({"file_path": w.work().join("src/main.rs"), "content": content});
    let bob = |call: &str, content: &str| {
        let pre = w.claude("bob", call, "Write", input(content), "PreToolUse");
        let post = w.claude("bob", call, "Write", input(content), "PostToolUseFailure");
        (pre, post)
    };
    let (pre, post) = bob("b0", "mod api;\nfn main() {}\n");
    let mut bob_runs = vec![pre, post];
    w.rewrites(
        "alice",
        "a0",
        "src/api.rs",
        "pub fn resize(width: u32, height: u32) -> u32 {\n    width * height\n}\n",
    );
    w.wait_for_notice("resize", "height: u32");

    let (pre, post) = bob("b1", "mod api;\nfn main() {\n    api::resize(1);\n}\n");
    let alert_bytes = alert(&pre).len() as u64;
    bob_runs.extend([pre, post]);
    let counted = context_bytes(&w, "claude-code.bob");
    assert!(counted >= alert_bytes, "{counted} < {alert_bytes}");
    assert_eq!(counted, added(&bob_runs.iter().collect::<Vec<_>>()));
}

#[test]
fn a_cursor_write_is_checked_only_once_a_captured_write_fixture_is_present() {
    let w = World::new(true);
    w.wait_for_index();
    let cursor = |call: &str, phase: &str, content: &str| {
        w.hook(
            "cursor",
            &json!({"conversation_id": "cora", "session_id": "cora", "generation_id": "g1",
                    "hook_event_name": phase, "workspace_roots": [w.work()], "cwd": w.work(),
                    "tool_name": "Write", "tool_use_id": call,
                    "tool_input": {"file_path": w.work().join("app/extra.py"), "content": content}}),
        )
    };
    let writes = |call: &str, content: &str| {
        let pre = cursor(call, "preToolUse", content);
        cursor(call, "postToolUseFailure", content);
        pre
    };
    quiet(&writes("c0", "x = 1\n"));
    scale_takes_two(&w);

    quiet(&writes(
        "c1",
        "from api import scale\n\nprint(scale(1, 2))\n",
    ));
    let run = writes("c2", "from api import scale\n\nprint(scale(1))\n");
    match langspan::hook::cursor::CAPTURED_WRITE {
        // Built from documentation only: no check, so no notice is spent.
        None => {
            quiet(&run);
            assert!(!run.detail.contains("break"), "{}", run.detail);
        }
        Some(_) => {
            let context = alert(&run);
            assert!(
                context.contains(r#""app/extra.py":3 calls "scale" with 1 argument"#),
                "{context}"
            );
        }
    }
}

#[test]
fn a_quoted_heredoc_writing_a_broken_call_is_told_before_it_runs() {
    let w = World::new(true);
    w.wait_for_index();
    let bash = |session: &str, call: &str, command: &str| {
        let input = json!({"command": command});
        let pre = w.claude(session, call, "Bash", input.clone(), "PreToolUse");
        w.claude(session, call, "Bash", input, "PostToolUse");
        pre
    };
    let heredoc = |delimiter: &str, call: &str| {
        format!("cat > app/extra.py <<{delimiter}\nfrom api import scale\n\nprint({call})\nEOF")
    };
    bash("bob", "b0", "echo start > notes.txt");
    scale_takes_two(&w);

    // A call with the new count gets nothing.
    let right = bash("bob", "b1", &heredoc("'EOF'", "scale(1, 2)"));
    assert!(right.context.is_none(), "{:?}", right.context);
    assert!(right.detail.contains("no call breaks"), "{}", right.detail);
    // An unquoted delimiter may expand its body: not checked.
    let unquoted = bash("bob", "b2", &heredoc("EOF", "scale(1)"));
    assert!(unquoted.context.is_none(), "{:?}", unquoted.context);
    assert!(!unquoted.detail.contains("break"), "{}", unquoted.detail);

    let run = bash("bob", "b3", &heredoc("'EOF'", "scale(1)"));
    let context = run
        .context
        .as_deref()
        .unwrap_or_else(|| panic!("no alert: {}", run.detail));
    assert!(context.starts_with(HEADER), "{context}");
    assert!(
        context.contains(r#""app/extra.py":3 calls "scale" with 1 argument; it now takes 2"#),
        "{context}"
    );
    // The other order of the redirection and the heredoc, after the notice
    // was told: not told again.
    let again = bash(
        "bob",
        "b4",
        "cat <<\"EOF\" > app/extra.py\nfrom api import scale\nscale(4)\nEOF",
    );
    assert!(again.context.is_none(), "{:?}", again.context);
    assert!(again.detail.contains("break check"), "{}", again.detail);
}

/// Review 4703578513: a name missing from the index is no proof it is gone
/// while the index cannot read every file. Alice moves `Encode` into a file
/// too large to index, then removes it from `cmd/api.go`; a call of it is
/// not told it was removed, and the notice is not used up.
#[test]
fn a_removed_name_is_not_told_while_the_index_cannot_read_every_file() {
    let w = World::new(true);
    w.wait_for_index();
    quiet(&w.writes("bob", "b0", "cmd/extra.go", "package main\n"));
    let mut big =
        String::from("package main\n\nfunc Encode(value int) int {\n\treturn value * 2\n}\n");
    while big.len() <= 1 << 20 {
        big.push_str("// padding to put the file over the index's size bound\n");
    }
    fs::write(w.work().join("cmd/codec.go"), &big).unwrap();
    w.rewrites(
        "alice",
        "a1",
        "cmd/api.go",
        "package main\n\nfunc other() int {\n\treturn 0\n}\n",
    );
    w.wait_for_notice("Encode", "\"removed\"");
    let deadline = Instant::now() + WAIT;
    while !w
        .cli(&["graph", "blind-spots", "app"])
        .1
        .contains("cmd/codec.go")
    {
        assert!(
            Instant::now() < deadline,
            "codec.go never seen as too large"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let call = "package main\n\nfunc extra() int {\n\treturn Encode(5)\n}\n";
    quiet(&w.writes("bob", "b1", "cmd/extra.go", call));
    let (_, events) = w.cli(&["events", "--limit", "1000", "--json"]);
    assert!(!events.contains("interface_alerted"), "{events}");
}

/// Advisory, whatever the conflict policy (roadmap B28, ADR 0036): with
/// the workspace waiting for holders, a peer's signature change is told at
/// the write, which is admitted without a wait.
#[test]
fn a_break_alert_admits_the_write_with_the_wait_policy_on() {
    let w = World::new(true);
    support::owner_grants(&w.base.join("state"), true);
    let (code, text) = w.cli(&[
        "policy",
        "set",
        "app",
        "conflict",
        "wait",
        "--request-id",
        "p1",
    ]);
    assert_eq!(code, 0, "{text}");
    w.wait_for_index();
    quiet(&w.writes("bob", "b0", "src/extra.rs", "pub fn extra() {}\n"));
    w.rewrites(
        "alice",
        "a1",
        "src/api.rs",
        "pub fn resize(width: u32, height: u32) -> u32 {\n    width * height\n}\n",
    );
    w.wait_for_notice("resize", "height: u32");
    let run = w.writes(
        "bob",
        "b1",
        "src/main.rs",
        "mod api;\nfn main() {\n    api::resize(3);\n}\n",
    );
    let context = alert(&run);
    assert!(context.contains("it now takes 2"), "{context}");
    assert!(!run.detail.contains("waiting"), "{}", run.detail);
    let (_, events) = w.cli(&["events", "--limit", "1000", "--json"]);
    assert!(events.contains("interface_alerted"), "{events}");
    assert!(!events.contains("write_waited"), "{events}");
    // A whole-file write of an unread present file is refused once as
    // stale; that refusal is not a conflict. The admitted retry alerts.
    assert!(!events.contains("\"kind\":\"conflict\""), "{events}");
}
