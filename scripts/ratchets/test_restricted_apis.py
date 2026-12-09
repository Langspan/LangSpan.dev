"""Unit tests of the restricted APIs ratchet.

    python3 -I -B scripts/ratchets/test_restricted_apis.py
"""
import os
import sys
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import Workspace, ratchets  # noqa: E402 imported after the sys.path insert above


class RestrictedApis(unittest.TestCase):
    table = "scripts/ratchets/restricted-apis.tsv"

    def test_shared_hooks_get_host_identity_from_the_catalog(self):
        ws = Workspace(self)
        ws.write("src/hook.rs", "mod lifecycle;\n")
        for path in ("src/hook.rs", "src/hook/lifecycle.rs"):
            for identity in ('"claude-code"', 'r#"codex"#', '"codex."', 'Vendor::Cursor',
                             'crate::hosts::HERMES_SOURCE', 'crate::codex::SOURCE'):
                with self.subTest(path=path, identity=identity):
                    ws.write(path, f"fn check() {{ let _ = {identity}; }}\n")
                    failures, _ = ws.check()
                    self.assertEqual(len(failures), 1, failures)
                    self.assertIn(path, failures[0])
                    self.assertIn("host catalog", failures[0])
            ws.write(path, 'use std::io::Cursor;\n#[cfg(test)]\nmod tests { fn check() { let _ = "cursor"; } }\n')
            self.assertEqual(ws.check()[0], [])

    def check_api(self, api, call, abstraction, fix, *, hard_ban=False):
        ws = Workspace(self)
        path = "crates/core/src/new.rs"
        source = f"fn run() {{\n    {call};\n}}\n"
        for module in ("process", "graph", "hook"):
            ws.write(f"src/{module}.rs", "")
        ws.write(abstraction, source)
        ws.write(path, source)
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn(f"{path}:2", failures[0])
        self.assertIn(fix, failures[0])
        ws.write(self.table, f"{api}\t{path}\t1\n")
        if hard_ban:
            with self.assertRaisesRegex(ratchets.RatchetError, f"{api} does not allow a baseline"):
                ws.check()
            return
        self.assertEqual(ws.check(), ([], []))
        ws.write(path, "")
        failures, improvements = ws.check()
        self.assertEqual(failures, [])
        self.assertEqual(len(improvements), 1)
        self.assertIn(f"{self.table}:1", improvements[0])
        self.assertIn(path, improvements[0])
        self.assertIn("0", improvements[0])
        ws.remove(path)
        self.assertEqual(ws.check(), ([], improvements))
        ws.write(self.table, "")
        self.assertEqual(ws.check(), ([], []))

    def test_lower_count_prints_improved_and_tighten_lowers_or_removes_rows(self):
        import contextlib
        import io

        ws = Workspace(self)
        ws.write("src/a.rs", 'fn run() {\n    Command::new("one");\n}\n')
        ws.write("src/b.rs", "fn clean() {}\n")
        ws.write("src/c.rs", 'fn grew() {\n    Command::new("a");\n    Command::new("b");\n}\n')
        ws.write(
            self.table,
            "process\tsrc/a.rs\t2\nprocess\tsrc/b.rs\t1\nprocess\tsrc/c.rs\t1\n",
        )
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = ratchets.main(["ratchets.py", "--check", ws.root])
        self.assertEqual(code, 1)
        self.assertIn("improved: ", out.getvalue())
        self.assertIn("src/a.rs", out.getvalue())
        self.assertIn("src/b.rs", out.getvalue())
        self.assertIn("FAILED: src/c.rs:2, src/c.rs:3: process count 2 exceeds baseline 1", out.getvalue())

        ws.write("src/c.rs", 'fn ok() {\n    Command::new("a");\n}\n')
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = ratchets.main(["ratchets.py", "--check", ws.root])
        self.assertEqual(code, 0, out.getvalue())
        self.assertIn("improved: ", out.getvalue())

        ws.write("src/c.rs", 'fn grew() {\n    Command::new("a");\n    Command::new("b");\n}\n')
        ws.tighten(self.table)
        with open(os.path.join(ws.root, self.table), encoding="utf-8") as f:
            self.assertEqual(f.read(), "process\tsrc/a.rs\t1\nprocess\tsrc/c.rs\t1\n")

    def test_git(self):
        self.check_api("git", 'std::process::Command::new(\n        /* program */ r#"git"#,\n    )',
                       "src/git.rs", "crate::git", hard_ban=True)

    def test_process(self):
        self.check_api("process", 'Command::new("git-lfs")',
                       "src/process/bounded.rs", "crate::process::bounded")

    def test_dispatch_group_launch_belongs_to_the_process_adapter(self):
        ws = Workspace(self)
        host = "src/dispatch/host.rs"
        ws.write("src/dispatch.rs", "mod host;\n")
        ws.write("src/process.rs", "mod group;\n")
        call = "fn launch() { Command::new(agent); }\n"
        ws.write("src/process/group.rs", call)
        ws.write(host, call)
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn(f"{host}:1", failures[0])
        self.assertIn("crate::process::group", failures[0])

    def test_dashboard_handoff_belongs_to_the_terminal_adapter(self):
        ws = Workspace(self)
        wizard = "src/cli/setup/dashboard_offer.rs"
        adapter = "src/process/terminal.rs"
        ws.write("src/cli/mod.rs", "mod setup;\n")
        ws.write("src/cli/setup.rs", "mod dashboard_offer;\n")
        ws.write("src/process.rs", "mod terminal;\n")
        call = "fn launch() { Command::new(std::env::current_exe()?); }\n"
        ws.write(adapter, call)
        ws.write(wizard, call)
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn(f"{wizard}:1", failures[0])
        self.assertIn("crate::process::terminal::open_dashboard", failures[0])

    def test_sql(self):
        for call, owner in [('db.prepare(sql)', "src/graph/query.rs"),
                            ('db.execute(sql, params![x, y])', "src/store.rs"),
                            ('rusqlite::Connection::open(path)', "src/hook/hermes/state.rs")]:
            with self.subTest(call=call):
                self.check_api("sql", call, owner, "crate::store", hard_ban=True)

    def test_the_index_format_cannot_open_a_database(self):
        ws = Workspace(self)
        path = "src/graph/index_file.rs"
        ws.write("src/graph.rs", "mod index_file;\n")
        ws.write(path, "fn open() { rusqlite::Connection::open(path); }\n")
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn(f"{path}:1: direct sql outside its owner", failures[0])

    def test_sleep(self):
        for call in ["std::thread::sleep(delay)", "tokio::time::sleep(delay).await"]:
            with self.subTest(call=call):
                self.check_api("sleep", call, "src/process/bounded.rs", "caller-owned deadline")

    def test_only_the_windows_pipe_deadline_owner_can_wait_for_a_busy_pipe(self):
        ws = Workspace(self)
        root = "crates/langspan-windows"
        ws.write(f"{root}/Cargo.toml", '[package]\nname = "langspan-windows"\n')
        ws.write(f"{root}/src/lib.rs", "mod pipe_client;\n")
        call = "async fn retry() { tokio::time::sleep(delay).await; }\n"
        ws.write(f"{root}/src/pipe_client.rs", "mod deadline;\n" + call)
        ws.write(f"{root}/src/pipe_client/deadline.rs", call)
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn(f"{root}/src/pipe_client.rs:2", failures[0])
        self.assertIn("caller-owned deadline", failures[0])

    def test_only_the_setup_frame_pacer_can_sleep_for_a_blink(self):
        ws = Workspace(self)
        ws.write("src/cli/mod.rs", "mod setup;\n")
        ws.write("src/cli/setup.rs", "mod brand;\nmod pace;\n")
        call = "fn hold_frame() { std::thread::sleep(duration); }\n"
        ws.write("src/cli/setup/pace.rs", call)
        ws.write("src/cli/setup/brand.rs", call)
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/cli/setup/brand.rs:1", failures[0])
        self.assertIn("pace::hold_frame", failures[0])

    def test_test_code_strings_comments_and_store_operations_do_not_count(self):
        ws = Workspace(self)
        ws.write("src/a.rs", 'fn run() {\n    let s = r#"Command::new("git") db.prepare(sql)"#;\n'
                 '    /* tokio::time::sleep(delay) */\n    store.execute(id, cmd, prepared, now);\n}\n'
                 '#[cfg(test)]\nmod tests { fn check() { Command::new("sh"); } }\n')
        self.assertEqual(ws.check(), ([], []))

    def test_test_modules_with_child_files_or_a_path_attribute_are_excluded(self):
        ws = Workspace(self)
        ws.write("src/a.rs", '#[cfg(test)]\nmod tests { mod child; }\n'
                 '#[cfg(test)]\n#[path = "elsewhere.rs"]\nmod separate;\n')
        for path in ("src/a/tests/child.rs", "src/elsewhere.rs"):
            ws.write(path, 'fn helper() { Command::new("git"); }\n')
        self.assertEqual(ws.check(), ([], []))

    def test_imported_names_still_identify_the_api(self):
        ws = Workspace(self)
        ws.write("src/a.rs", 'use std::process::Command as Process;\n'
                 'use tokio::time::sleep as pause;\n'
                 'fn run() { Process::new("git"); pause(delay); }\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 2)
        self.assertTrue(any("crate::git" in msg for msg in failures))
        self.assertTrue(any("caller-owned deadline" in msg for msg in failures))

    def test_a_nested_test_module_does_not_exempt_a_production_sibling(self):
        ws = Workspace(self)
        root = "crates/core/src"
        ws.write(f"{root}/lib.rs", "mod helpers;\nmod inner {\n#[cfg(test)]\nmod helpers { mod child; }\n}\n")
        ws.write(f"{root}/helpers.rs", "mod child;\n")
        for path in ("inner/helpers/child.rs", "helpers/child.rs"):
            ws.write(f"{root}/{path}", 'fn helper() { Command::new("git"); }\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn(f"{root}/helpers/child.rs:1", failures[0])


if __name__ == "__main__":
    unittest.main()
