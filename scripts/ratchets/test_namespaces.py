"""Unit tests of module dependency and namespace ratchets.

    python3 -I -B scripts/ratchets/test_namespaces.py
"""
import os
import re
import sys
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import HERE, Workspace, ratchets  # noqa: E402 imported after the sys.path insert above


class ModuleDependencies(unittest.TestCase):
    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("src/a.rs", "use crate::b::Thing;\n")
        self.ws.write("src/b.rs", "pub struct Thing;\n")
        self.ws.record("src/b.rs")

    def test_a_new_cycle_fails_on_every_edge_in_it(self):
        self.ws.write("src/b.rs", "pub struct Thing;\nfn f() { crate::a::g() }\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 2)
        self.assertIn("module a now depends on b, a new cycle edge", failures[0])
        self.assertIn("module b now depends on a, a new cycle edge", failures[1])
        self.assertIn("--record src/b.rs", failures[1])

    def test_a_baselined_cycle_passes_and_tightens_once_broken(self):
        self.ws.write("src/b.rs", "pub struct Thing;\nuse crate::{c, a::{g}};\n")
        self.ws.write("src/c.rs", "")
        self.ws.record("src/a.rs", "src/b.rs")
        self.assertEqual(self.ws.baseline("src/b.rs"), "pub\t1\nedge\ta\n")
        self.assertEqual(self.ws.check(), ([], []))
        self.ws.write("src/b.rs", "pub struct Thing;\n")
        failures, improvements = self.ws.check()
        self.assertEqual(failures, [])
        self.assertEqual(len(improvements), 2)
        self.ws.tighten("src/b.rs")
        self.assertEqual(self.ws.baseline("src/b.rs"), "pub\t1\n")

    def test_submodule_files_belong_to_their_module(self):
        self.ws.write("src/b/inner.rs", "fn f() { crate::a::g() }\n")
        failures, _ = self.ws.check()
        self.assertIn("src/b.rs: module b now depends on a", failures[1])

    def test_main_names_library_modules_through_the_crate_name(self):
        self.ws.write("src/main.rs", "use langspan::a;\n")
        self.ws.write("src/a.rs", "use crate::main::x;\n")
        failures, _ = self.ws.check()
        self.assertIn("module a now depends on main", failures[0])

    def test_an_outward_edge_between_marked_layers_fails(self):
        self.ws.write("src/a.rs", "// layer: utility\nuse crate::b::Thing;\n")
        self.ws.write("src/b.rs", "// layer: interface\npub struct Thing;\n")
        failures, _ = self.ws.check()
        self.assertEqual(len(failures), 1)
        self.assertIn("a new outward (utility -> interface) edge", failures[0])

    def test_an_inward_edge_or_an_unmarked_module_passes(self):
        self.ws.write("src/a.rs", "// layer: interface\nuse crate::b::Thing;\n")
        self.ws.write("src/b.rs", "// layer: utility\npub struct Thing;\n")
        self.assertEqual(self.ws.check(), ([], []))
        self.ws.write("src/b.rs", "pub struct Thing;\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_an_unknown_layer_is_an_error(self):
        self.ws.write("src/a.rs", "// layer: domain\n")
        with self.assertRaisesRegex(ratchets.RatchetError, "src/a.rs: unknown layer 'domain'"):
            self.ws.check()


class Namespaces(unittest.TestCase):
    """namespaces.tsv, nested paths, lib.rs aliases and role files."""

    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("src/a.rs", "")
        self.ws.write("src/b.rs", "struct Thing;\n")

    def namespaces(self, *rows):
        self.ws.write("scripts/ratchets/namespaces.tsv", "# a comment\n" + "".join(r + "\n" for r in rows))

    def failures(self):
        failures, _ = self.ws.check()
        return failures

    def test_paths_resolve_nested_super_self_and_child_modules(self):
        with open(os.path.join(HERE, "fixtures", "paths.rs"), encoding="utf-8") as f:
            text = ratchets.Source(f.read()).text
        self.assertEqual(
            set(ratchets.named_paths(text, ["hook", "x"], {"k"})),
            {("a", "b"), ("c", "d"), ("e",), ("hook", "f"), ("g", "h"), ("hook", "x"),
             ("m", "n"), ("o",), ("o", "p")},
        )

    def test_a_rename_in_a_use_tree_names_only_its_source(self):
        cases = [
            ("use crate::{b as c};", None, set(), {("b",)}),
            ("use crate::{b::x as c, d};", None, set(), {("b", "x"), ("d",)}),
            ("use crate::{b as _};", None, set(), {("b",)}),
            ("use crate::b::{self as c, y};", None, set(), {("b",), ("b", "y")}),
            ("use crate::{b::{x as c}, d as e};", None, set(), {("b", "x"), ("d",)}),
            ("use crate::{b as k};", ["hook"], {"k"}, {("b",)}),
            ("use self::{k as c};", ["hook"], {"k"}, {("hook", "k")}),
            ("use super::{b as c};", ["hook", "x"], set(), {("hook", "b")}),
            ("use crate::b as c;", None, set(), {("b",)}),
        ]
        for text, module, children, want in cases:
            with self.subTest(text=text):
                self.assertEqual(set(ratchets.named_paths(text, module, children)), want)

    def test_super_and_self_resolve_within_their_inline_module(self):
        cases = [
            ("mod nested { use super::b::T; }", ["a"], {("a", "b")}),
            ("mod nested { use self::b::T; }", ["a"], {("a", "nested")}),
            ("mod nested { use super::super::b::T; }", ["a"], {("b", "T")}),
            ("mod n { mod m { use super::super::b; } }", ["a"], {("a", "b")}),
            ("mod n { fn f() {} }\nuse super::b;", ["a"], {("b",)}),
            ("pub(crate) mod n {}\nmod m { use super::b; }", ["a", "x"], {("a", "x")}),
            ("mod n { use super::b; }", [], {("b",)}),
            ("mod n { use k::x; }\nuse k::y;", ["a"], {("a", "k")}),
        ]
        for text, module, want in cases:
            with self.subTest(text=text):
                self.assertEqual(set(ratchets.named_paths(text, module, {"k"})), want)

    def test_an_inline_module_path_is_not_a_false_outward_edge(self):
        self.namespaces("namespace\ta\tutility", "namespace\tb\tinterface")
        self.ws.write("src/a.rs", "mod nested {\n    use super::b::Thing;\n}\n")
        self.assertEqual(self.ws.check(), ([], []))
        self.ws.write("src/a.rs", "mod nested {\n    use super::super::b::Thing;\n}\n")
        self.assertIn("module a now depends on b, a new outward (utility -> interface) edge",
                      self.failures()[0])

    def test_an_inline_module_in_a_role_file_stays_in_its_role(self):
        self.ws.write("src/b.rs", "mod x;\nmod y;\n")
        self.ws.write("src/b/x.rs", "// role: feature\nmod n { use super::y::Y; }\n")
        self.ws.write("src/b/y.rs", "// role: feature\nuse crate::b::x::X;\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_a_rename_to_an_outer_namespace_is_not_an_edge(self):
        self.namespaces("namespace\ta\tutility", "namespace\tb\tutility",
                        "namespace\tc\tinterface", "allow\ta\tb")
        self.ws.write("src/lib.rs", "mod a;\nmod b;\nmod c;\n")
        self.ws.write("src/c.rs", "")
        self.ws.write("src/a.rs", "use crate::{b as c};\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_a_layer_comes_from_namespaces_and_an_outward_edge_fails(self):
        self.namespaces("namespace\ta\tutility", "namespace\tb\tinterface")
        self.ws.write("src/a.rs", "use crate::b::Thing;\n")
        failures = self.failures()
        self.assertEqual(len(failures), 1)
        self.assertIn("module a now depends on b, a new outward (utility -> interface) edge", failures[0])

    def test_a_same_layer_edge_needs_an_allow_row(self):
        self.namespaces("namespace\ta\tutility", "namespace\tb\tutility")
        self.ws.write("src/a.rs", "use crate::b::Thing;\n")
        self.assertIn("a new same-layer (utility, no `allow a b` row) edge", self.failures()[0])
        self.namespaces("namespace\ta\tutility", "namespace\tb\tutility", "allow\ta\tb")
        self.assertEqual(self.ws.check(), ([], []))

    def test_swarm_cli_cannot_bypass_the_application(self):
        self.ws.write("src/cli/mod.rs", "mod swarm;\n")
        self.ws.write("src/cli/swarm.rs", "use langspan::tmux::Tmux;\n")
        self.assertIn("src/cli/swarm.rs: request terminal handoff through swarm", self.failures())

    def test_host_cannot_decide_member_rebind(self):
        self.ws.write("src/hook.rs", "mod swarm;\n")
        self.ws.write("src/hook/swarm.rs", "use langspan_core::SwarmMemberState;\n")
        self.assertIn("src/hook/swarm.rs: report member and pane through SwarmAttach", self.failures())

    def test_swarm_application_cannot_exec_the_terminal_itself(self):
        self.ws.write("src/swarm.rs", "fn attach(mut cmd: Command) { cmd.exec(); }\n")
        self.assertIn("src/swarm.rs: move interactive exec to the tmux adapter", self.failures())

    def test_an_import_outside_an_only_list_fails(self):
        self.namespaces("namespace\ta\t-", "namespace\tb\t-", "namespace\tc\t-", "only\tb\tc")
        self.ws.write("src/lib.rs", "mod a;\nmod b;\nmod c;\n")
        self.ws.write("src/c.rs", "use crate::b::Thing;\n")
        self.assertEqual(self.ws.check(), ([], []))
        self.ws.write("src/a.rs", "use crate::b::Thing;\n")
        failures = self.failures()
        self.assertEqual(len(failures), 1)
        self.assertIn("module a now depends on b, a new only-list (b is imported only from c) edge", failures[0])

    def test_a_new_top_level_file_must_be_a_namespace(self):
        self.namespaces("namespace\ta\t-", "namespace\tb\t-", "namespace\tgone\t-", "role\ta::x\tfeature")
        self.ws.write("src/c.rs", "")
        self.ws.write("src/d/mod.rs", "")
        self.assertEqual(self.failures(), [
            "src/c.rs: c is not a namespace in scripts/ratchets/namespaces.tsv; move it into "
            "a namespace (git mv, with a re-export in lib.rs's compatibility block) or add a "
            "`namespace c LAYER` row",
            "src/d/mod.rs: d is not a namespace in scripts/ratchets/namespaces.tsv; move it into "
            "a namespace (git mv, with a re-export in lib.rs's compatibility block) or add a "
            "`namespace d LAYER` row",
            "scripts/ratchets/namespaces.tsv: namespace gone has no src/gone.rs or "
            "src/gone/mod.rs; delete its rows",
            "scripts/ratchets/namespaces.tsv: role a::x has no src/a/x.rs; delete its row",
        ])

    def test_a_top_level_module_must_be_in_the_architecture_table(self):
        self.namespaces("namespace\ta\tutility", "namespace\tb\tutility", "namespace\tc\tutility",
                        "namespace\td\tinfrastructure", "namespace\te\t-")
        self.ws.write("docs/architecture.md", "# Architecture\n\n### Module map\n\n"
                      "| Layer | Namespace | Holds |\n| --- | --- | --- |\n"
                      "| utility | `a` | `a`, `c` |\n| | `b` | the b things |\n"
                      "| infrastructure | `f` | `f` |\n\n`d` and `e` are named outside the table.\n")
        for name in "abcde":
            self.ws.write(f"src/{name}.rs", "")
        self.assertEqual(self.failures(), [
            "src/d.rs: docs/architecture.md's module map doesn't place d in the infrastructure "
            "layer; move it into a namespace the table lists, or add it to the table",
            "src/e.rs: docs/architecture.md's module map doesn't place e; move it into a namespace "
            "the table lists, or add it to the table",
        ])
        self.namespaces("namespace\ta\tutility", "namespace\tb\tutility", "namespace\tc\tinfrastructure")
        self.ws.remove("src/d.rs")
        self.ws.remove("src/e.rs")
        self.assertEqual(self.failures(), [
            "src/c.rs: docs/architecture.md's module map doesn't place c in the infrastructure "
            "layer; move it into a namespace the table lists, or add it to the table",
        ])

    def test_a_new_top_level_module_of_the_repository_fails_until_the_table_lists_it(self):
        from pathlib import Path

        ws = Workspace(self)
        repo = Path(HERE).parents[1]
        rows = (repo / ratchets.NAMESPACES).read_text()
        ws.write(ratchets.NAMESPACES, rows)
        ws.write(ratchets.ARCHITECTURE, (repo / ratchets.ARCHITECTURE).read_text())
        namespaces = ratchets.parse_namespaces(rows, ratchets.NAMESPACES)
        for module in (*namespaces.layer, *namespaces.roles):
            ws.write("src/" + module.replace("::", "/") + ".rs", "")
        ws.write("src/lib.rs", "")
        self.assertEqual(ws.check()[0], [])
        ws.write(ratchets.NAMESPACES, rows + "namespace\tplanted\tapplication\n")
        ws.write("src/planted.rs", "")
        self.assertEqual(ws.check()[0], [
            "src/planted.rs: docs/architecture.md's module map doesn't place planted in the "
            "application layer; move it into a namespace the table lists, or add it to the table",
        ])

    def test_a_file_deeper_than_namespace_sub_file_fails(self):
        self.ws.write("src/b/one/two.rs", "")
        self.assertEqual(self.ws.check(), ([], []))
        self.ws.write("src/b/one/two/three.rs", "")
        self.assertEqual(self.failures(), [
            "src/b/one/two/three.rs: deeper than src/<namespace>/<sub>/<file>.rs; "
            "move it up into src/b/one/"
        ])

    def test_an_alias_resolves_to_its_namespace_and_carries_edge_rows(self):
        self.ws.write("src/lib.rs", "mod a;\nmod b;\n// Compatibility aliases\nuse b::c;\n")
        self.ws.write("src/b.rs", "mod c;\n")
        self.ws.write("src/a.rs", "fn g() {}\nuse crate::c::Thing;\n")
        self.ws.write("src/b/c.rs", "struct Thing;\nfn f() { super::super::a::g() }\n")
        failures = self.failures()
        self.assertIn("module a now depends on b, a new cycle edge", failures[0])
        self.assertIn("src/b.rs: module b now depends on a", failures[1])
        self.ws.write("scripts/ratchets/baseline/src/a.rs.tsv", "edge\tc\n")
        self.ws.write("scripts/ratchets/baseline/src/b/c.rs.tsv", "edge\ta\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_an_alias_with_no_users_fails_and_a_test_is_a_user(self):
        self.ws.write("src/lib.rs", "mod a;\nmod b;\npub use b::inner as old;\n")
        self.ws.write("src/b/inner.rs", "")
        self.assertEqual(self.failures(), [
            "src/lib.rs: compatibility alias old (b::inner) has no users; delete it"
        ])
        self.ws.write("tests/uses.rs", "use langspan::old::Thing;\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_the_crate_root_and_unit_tests_are_alias_users(self):
        alias = "mod a;\nmod b;\npub use b::inner as old;\n"
        inline_test = "#[cfg(test)]\nmod tests {\n    use crate::old::Thing;\n}\n"
        cases = [
            ("crate path in lib.rs", {"src/lib.rs": alias + "fn f() { crate::old::g() }\n"}),
            ("bare path in lib.rs", {"src/lib.rs": alias + "fn f() { old::g() }\n"}),
            ("inline unit test", {"src/a.rs": inline_test}),
            ("test module file", {"src/a.rs": "#[cfg(test)]\nmod tests;\n",
                                  "src/a/tests.rs": "use crate::old::Thing;\n"}),
            ("unit test in main.rs", {"src/main.rs": inline_test.replace("crate::", "langspan::")}),
        ]
        for name, files in cases:
            with self.subTest(name):
                ws = Workspace(self)
                ws.write("src/lib.rs", alias)
                ws.write("src/a.rs", "")
                ws.write("src/b.rs", "")
                ws.write("src/b/inner.rs", "")
                for path, text in files.items():
                    ws.write(path, text)
                self.assertEqual(ws.check(), ([], []))

    def test_a_pipeline_naming_an_adapter_fails(self):
        self.namespaces("namespace\ta\t-", "namespace\tb\t-", "role\tb::x\tadapter")
        self.ws.write("src/b.rs", "mod x;\nmod y;\nfn run() { x::parse() }\n")
        self.ws.write("src/b/x.rs", "fn parse() {}\n")
        self.ws.write("src/b/y.rs", "")
        self.assertEqual(len(self.failures()), 1)
        self.assertIn("src/b.rs: module b now depends on b::x, a new adapter (a pipeline may not name b::x) edge",
                      self.failures()[0])
        self.ws.write("src/b.rs", "mod x;\nmod y;\n")
        self.ws.write("src/b/x.rs", "fn parse() { super::Thing; }\n")
        self.ws.write("src/a.rs", "use crate::b::x::parse;\n")
        self.assertEqual(self.ws.check(), ([], []))

    def test_role_files_are_nodes_and_a_cycle_between_them_fails(self):
        self.ws.write("src/b.rs", "mod x;\nmod y;\n")
        self.ws.write("src/b/x.rs", "// role: feature\nuse super::y::Y;\n")
        self.ws.write("src/b/y/mod.rs", "// role: feature\nuse crate::b::x::X;\n")
        failures = self.failures()
        self.assertIn("src/b/x.rs: module b::x now depends on b::y, a new cycle edge", failures[0])
        self.ws.record("src/b/x.rs")
        self.assertEqual(self.ws.baseline("src/b/x.rs"), "edge\tb::y\n")

    def test_three_component_roles_are_distinct_nodes_and_reject_deeper_roles(self):
        self.namespaces(
            "namespace\thook\tapplication",
            "namespace\tother\tapplication",
            "namespace\tmcp\tinterface",
            "role\thook::watcher\tmodule",
            "role\thook::watcher::turn\tmodule",
            "allow\thook\thook::watcher::turn",
            "allow\thook::watcher\thook::watcher::turn",
            "only\thook\thook\thook::watcher",
        )
        self.ws.remove("src/a.rs")
        self.ws.remove("src/b.rs")
        self.ws.write("src/hook.rs", "mod watcher;\nfn f() { crate::hook::watcher::turn::mark(); }\n")
        self.ws.write("src/hook/watcher.rs", "mod turn;\nfn g() { turn::mark(); }\n")
        self.ws.write("src/hook/watcher/turn.rs", "pub(crate) fn mark() {}\n")
        self.ws.write("src/other.rs", "")
        self.ws.write("src/mcp.rs", "")
        self.assertEqual(self.failures(), [])
        self.ws.write("src/hook.rs", "mod watcher;\nfn f() { crate::hook::watcher::g(); }\n")
        self.assertIn("module hook now depends on hook::watcher, a new same-layer", "\n".join(self.failures()))
        self.ws.write("src/hook.rs", "mod watcher;\n")
        self.ws.write("src/hook/watcher/turn.rs", "fn mark() { super::g(); crate::other::x(); }\n")
        failures = "\n".join(self.failures())
        self.assertIn("module hook::watcher::turn now depends on hook::watcher, a new cycle", failures)
        self.assertIn("module hook::watcher::turn now depends on other, a new same-layer", failures)
        self.ws.write("src/hook/watcher/turn.rs", "")
        self.ws.write("src/mcp.rs", "fn f() { crate::hook::watcher::turn::mark(); }\n")
        self.assertIn("module mcp now depends on hook::watcher::turn, a new only-list", "\n".join(self.failures()))
        self.namespaces("namespace\ta\t-", "role\ta::b::c::d\tmodule")
        with self.assertRaisesRegex(ratchets.RatchetError, "namespaces.tsv:3: expected"):
            self.ws.check()

    def test_ownership_reads_the_journal_and_the_journal_cannot_call_commit(self):
        with open(os.path.join(HERE, "namespaces.tsv"), encoding="utf-8") as policy:
            self.ws.write(ratchets.NAMESPACES, policy.read())
        namespaces = ratchets.load_namespaces(self.ws.root)
        self.ws.remove("src/a.rs")
        self.ws.remove("src/b.rs")
        for module in (*namespaces.layer, *namespaces.roles):
            self.ws.write("src/" + module.replace("::", "/") + ".rs", "")
        self.ws.write("src/lib.rs", "mod ownership;\n")
        self.ws.write("src/ownership.rs", "pub mod journal;\nuse crate::{ownership::journal::entries_for, ownership::reformat::authors};\n")
        self.assertEqual(ratchets.Workspace(self.ws.root).debt(), {})
        baseline = "baseline/src/ownership/journal.rs.tsv"
        path = os.path.join(HERE, baseline)
        if os.path.isfile(path):
            with open(path, encoding="utf-8") as source:
                self.ws.write("scripts/ratchets/" + baseline, source.read())
        self.assertEqual(self.failures(), [])
        self.ws.write("src/lib.rs", "pub use ownership::commit;\n")
        self.ws.write("src/ownership/journal.rs", "use crate::commit::live_sessions;\n")
        debt = ratchets.Workspace(self.ws.root).debt()
        self.assertEqual(debt["ownership::journal"], {"ownership": "cycle"})
        self.assertIn("module ownership::journal now depends on ownership, a new cycle edge",
                      "\n".join(self.failures()))

    def test_ownership_readers_reject_retired_imports_with_the_repository_baselines(self):
        with open(os.path.join(HERE, "namespaces.tsv"), encoding="utf-8") as policy:
            self.ws.write(ratchets.NAMESPACES, policy.read())
        self.ws.remove("src/a.rs")
        self.ws.remove("src/b.rs")
        namespaces = ratchets.load_namespaces(self.ws.root)
        for module in (*namespaces.layer, *namespaces.roles):
            self.ws.write("src/" + module.replace("::", "/") + ".rs", "")
        cases = {
            "ownership/adopt": ("ownership::formatter", "ownership::journal"),
            "briefing": ("ownership::formatter", "ownership::journal"),
            "briefing/recent": ("ownership::formatter", "ownership::journal"),
            "briefing/trail": ("ownership::journal",),
            "ownership/formatter": ("commit", "ownership::commit", "ownership::journal", "hook"),
            "hook": ("ownership::adopt", "commit", "ownership::formatter", "ownership::journal", "ownership::lines", "recent", "since",
                     "trail", "ownership::commit", "briefing::recent", "briefing::since", "briefing::trail"),
        }
        for reader in cases:
            self.ws.write(f"src/{reader}.rs", "")
            baseline = f"baseline/src/{reader}.rs.tsv"
            path = os.path.join(HERE, baseline)
            if os.path.isfile(path):
                with open(path, encoding="utf-8") as source:
                    self.ws.write("scripts/ratchets/" + baseline, source.read())
        aliases = {"commit": "ownership", "recent": "briefing", "since": "briefing", "trail": "briefing"}
        self.ws.write("src/lib.rs", "".join(f"pub use {owner}::{name};\n" for name, owner in aliases.items()))
        self.ws.write("src/cli.rs", "use crate::{commit, recent, since, trail};\n")
        self.ws.write("src/hook.rs", "use crate::{ownership::worktree::guard_commit, briefing::context::away_section};\n")
        self.ws.write("src/ownership/formatter.rs", "use crate::ownership::rewrite_hold::assess;\n")
        self.assertEqual(self.failures(), [])
        for reader, targets in cases.items():
            for target in targets:
                with self.subTest(reader=reader, target=target):
                    path = f"src/{reader}.rs"
                    self.ws.write(path, f"use crate::{target};\n")
                    failures = self.failures()
                    self.assertEqual(len(failures), 1, failures)
                    node = {"ownership::commit": "ownership", "briefing::recent": "briefing",
                            "briefing::since": "briefing", "briefing::trail": "briefing"}.get(
                                target, aliases.get(target, target))
                    source = reader.split("/")[0] if reader.startswith("briefing/") else reader.replace("/", "::")
                    self.assertIn(f"module {source} now depends on {node}, a new ", failures[0])
                    self.ws.write(path, "")

    def assert_repository_edge_rejected(self, reader, *targets):
        from pathlib import Path

        ws = Workspace(self)
        policy = Path(HERE)
        ws.write(ratchets.NAMESPACES, (policy / "namespaces.tsv").read_text())
        namespaces = ratchets.load_namespaces(ws.root)
        for module in (*namespaces.layer, *namespaces.roles):
            ws.write("src/" + module.replace("::", "/") + ".rs", "")
        source = "src/" + reader.replace("::", "/") + ".rs"
        baseline = policy / "baseline" / (source + ".tsv")
        if baseline.exists():
            ws.write(ratchets._baseline_path(ws.root, source), baseline.read_text())
        self.assertEqual(ws.check()[0], [])
        for target in targets:
            with self.subTest(reader=reader, target=target):
                ws.write(source, f"use crate::{target};\n")
                failures = ws.check()[0]
                self.assertEqual(len(failures), 1, failures)
                self.assertIn(f"module {reader} now depends on {target}, a new ", failures[0])

    def test_moved_regions_modules_reject_unrelated_dependencies(self):
        self.assert_repository_edge_rejected("regions::breaks", "fs")

    def test_moved_ipc_modules_reject_unrelated_dependencies(self):
        for name in ("autostart", "client"):
            with self.subTest(name=name):
                self.assert_repository_edge_rejected(f"ipc::{name}", "daemon")

    def test_moved_install_modules_reject_unrelated_dependencies(self):
        for name in ("binary_version", "guidance", "service", "user_install"):
            with self.subTest(name=name):
                self.assert_repository_edge_rejected(f"install::{name}", "daemon")

    def test_moved_git_modules_reject_unrelated_dependencies(self):
        for name in ("observer", "remote", "sha1"):
            with self.subTest(name=name):
                self.assert_repository_edge_rejected(f"git::{name}", "daemon")
        self.assert_repository_edge_rejected("git", "git::remote")

    def test_moved_person_modules_reject_unrelated_dependencies(self):
        for name in ("briefing_stats", "collisions", "count", "diagnostics", "git_trouble",
                     "notify", "report", "status_line", "today", "tokens"):
            with self.subTest(name=name):
                self.assert_repository_edge_rejected(f"person::{name}", "daemon")

    def test_moved_cli_modules_reject_unrelated_dependencies(self):
        for name in ("demo", "skill"):
            with self.subTest(name=name):
                self.assert_repository_edge_rejected(f"cli::{name}", "mcp")

    def test_definition_checks_cannot_import_the_daemon(self):
        self.assert_repository_edge_rejected("checks::definitions", "daemon")

    def test_moved_checks_modules_reject_unrelated_dependencies(self):
        self.assert_repository_edge_rejected("checks::test_output", "daemon", "checks::definitions")
        self.assert_repository_edge_rejected("checks::rewrite", "daemon", "checks::test_output")
        self.assert_repository_edge_rejected("checks::integrate", "daemon", "checks::definitions")
        self.assert_repository_edge_rejected("checks::landing", "daemon", "briefing")

    def test_only_the_ownership_worktree_calls_the_formatter_and_lines(self):
        self.assert_repository_edge_rejected("ownership", "ownership::formatter", "ownership::lines")

    def test_moved_ownership_modules_reject_unrelated_dependencies(self):
        for name in ("adopt", "formatter", "journal", "lines", "reformat"):
            with self.subTest(name=name):
                self.assert_repository_edge_rejected(f"ownership::{name}", "daemon")

    def test_private_files_cannot_import_application_or_host_adapters(self):
        self.assert_repository_edge_rejected("fs", "ownership", "hook::codex")

    def test_settings_files_cannot_import_application_or_host_adapters(self):
        self.assert_repository_edge_rejected("fs::settings_file", "ownership", "hook::codex")

    def test_client_cannot_import_settings_files(self):
        self.assert_repository_edge_rejected("ipc::client", "fs::settings_file")

    def test_index_format_cannot_import_index_storage_or_other_adapters(self):
        self.assert_repository_edge_rejected("graph::index_file", "graph", "git", "ownership")

    def test_tokens_cannot_import_the_index_format(self):
        self.assert_repository_edge_rejected("person::tokens", "graph::index_file")

    def test_same_layer_access_to_a_feature_can_be_granted_separately(self):
        self.namespaces("namespace a infrastructure", "namespace b infrastructure",
                        "namespace c infrastructure", "role b::settings feature",
                        "allow a b::settings", "allow c b")
        self.ws.write("src/b/settings.rs", "")
        self.ws.write("src/a.rs", "use crate::b::settings;\n")
        self.ws.write("src/c.rs", "use crate::b;\n")
        self.assertEqual(self.failures(), [])
        self.ws.write("src/a.rs", "use crate::b;\n")
        self.ws.write("src/c.rs", "use crate::b::settings;\n")
        failures = self.failures()
        self.assertEqual(len(failures), 2, failures)
        self.assertIn("module a now depends on b, a new same-layer", failures[0])
        self.assertIn("module c now depends on b::settings, a new same-layer", failures[1])

    def test_moved_module_keeps_its_own_import_permissions(self):
        self.namespaces("namespace a application", "namespace b application",
                        "role a::x module", "role a::y module", "allow a::x b",
                        "allow b a", "only b a::x")
        self.ws.write("src/a/x.rs", "use crate::b;\n")
        self.ws.write("src/a/y.rs", "")
        self.assertEqual(self.failures(), [])
        self.ws.write("src/a/y.rs", "use crate::{a::x, b};\n")
        self.ws.write("src/a.rs", "use crate::b;\n")
        failures = "\n".join(self.failures())
        for reader, target, reason in [("a::y", "a::x", "same-layer"),
                                       ("a::y", "b", "only-list"), ("a", "b", "only-list")]:
            self.assertIn(f"module {reader} now depends on {target}, a new {reason}", failures)
        self.ws.write("src/a.rs", "")
        self.ws.write("src/a/x.rs", "")
        self.ws.write("src/b.rs", "use crate::a::x;\n")
        self.assertIn("module b now depends on a::x, a new same-layer", "\n".join(self.failures()))

    def test_module_cannot_import_a_sibling_adapter(self):
        self.namespaces("namespace a -", "namespace b -", "role a::x module", "role a::host adapter")
        self.ws.write("src/a/host.rs", "")
        self.ws.write("src/a/x.rs", "use super::host;\n")
        self.assertIn("module a::x now depends on a::host, a new adapter", "\n".join(self.failures()))

    def test_module_import_requires_both_parent_and_module_only_lists(self):
        self.namespaces("namespace a -", "namespace b -", "namespace c -", "role b::x module",
                        "only b c", "only b::x a c")
        self.ws.write("src/b/x.rs", "")
        self.ws.write("src/c.rs", "use crate::b::x;\n")
        self.assertEqual(self.failures(), [])
        self.ws.write("src/a.rs", "use crate::b::x;\n")
        self.assertIn("module a now depends on b::x, a new only-list (b is imported only from c)",
                      "\n".join(self.failures()))
        self.namespaces("namespace a -", "namespace b -", "namespace c -", "role b::x module",
                        "only b a c", "only b::x c")
        self.assertIn("module a now depends on b::x, a new only-list (b::x is imported only from c)",
                      "\n".join(self.failures()))

    def test_module_roles_preserve_hook_and_ownership_boundaries(self):
        for reader, target, boundary in [
            ("hook", "briefing::detail", "briefing"),
            ("hook", "recent::detail", "briefing"),
            ("hook", "adopt::detail", "ownership"),
            ("ownership::detail", "formatter", "ownership"),
            ("ownership", "formatter::detail", "ownership"),
            ("formatter", "ownership::detail", "ownership"),
        ]:
            with self.subTest(reader=reader, target=target):
                ws = Workspace(self)
                parents = [node.split("::")[0] for node in (reader, target)]
                module = reader if "::" in reader else target
                ws.write(ratchets.NAMESPACES, f"namespace {parents[0]} -\nnamespace {parents[1]} -\n"
                         f"role {module} module\n")
                for parent in parents:
                    ws.write(f"src/{parent}.rs", "")
                ws.write("src/" + target.replace("::", "/") + ".rs", "")
                ws.write("src/" + reader.replace("::", "/") + ".rs", f"use crate::{target};\n")
                failures, _ = ws.check()
                self.assertIn(f"module {reader} now depends on {target}, a new {boundary} boundary",
                              "\n".join(failures))

    def test_only_and_allow_from_require_module_roles(self):
        for role in ("adapter", "feature"):
            for row in ("allow a::x b", "only a::x b", "only b a a::x"):
                with self.subTest(role=role, row=row):
                    with self.assertRaisesRegex(ratchets.RatchetError, "namespaces.tsv:3: .*a::x.*module"):
                        ratchets.parse_namespaces(f"namespace a -\nnamespace b -\n{row}\nrole a::x {role}",
                                                  "namespaces.tsv")

    def test_time_children_cannot_import_other_capabilities(self):
        from pathlib import Path

        policy = Path(HERE)
        self.ws.write(ratchets.NAMESPACES, (policy / "namespaces.tsv").read_text())
        self.ws.remove("src/a.rs")
        self.ws.remove("src/b.rs")
        namespaces = ratchets.load_namespaces(self.ws.root)
        for module in (*namespaces.layer, *namespaces.roles):
            self.ws.write("src/" + module.replace("::", "/") + ".rs", "")
        readers = ["time/clock", "time/local_day", "time/zone"]
        for reader in readers:
            source = f"src/{reader}.rs"
            self.ws.write(source, "")
            baseline = policy / "baseline" / (source + ".tsv")
            if baseline.exists():
                self.ws.write("scripts/ratchets/" + str(baseline.relative_to(policy)), baseline.read_text())
        self.ws.write("src/time.rs", (policy.parents[1] / "src/time.rs").read_text())
        self.assertEqual(self.failures(), [])
        for reader in readers:
            node = reader.replace("/", "::")
            owner = reader.split("/")[0]
            source = f"src/{reader}.rs"
            self.ws.write("src/person/today.rs", f"use crate::{node};\n")
            for target, reason in [
                ("person::today", "cycle"),
                ("briefing", "outward (utility -> application)"),
                ("person::report", "outward (utility -> application)"),
                ("fs", "outward (utility -> infrastructure)"),
                ("cli", "outward (utility -> interface)"),
                ("text", f"same-layer (utility, no `allow {owner} text` row)"),
            ]:
                with self.subTest(reader=reader, target=target):
                    self.ws.write(source, f"use crate::{target};\n")
                    self.assertIn(f"module {node} now depends on {target}, a new {reason} edge",
                                  "\n".join(self.failures()))
                    self.ws.write(source, "")

    def test_autostart_cannot_read_host_directories_from_service(self):
        self.assert_repository_edge_rejected("ipc::autostart", "install::service")

    def test_hook_install_cannot_use_user_installation(self):
        self.assert_repository_edge_rejected("install", "install::user_install")

    def test_hook_install_cannot_open_private_files_directly(self):
        self.assert_repository_edge_rejected("install", "fs")

    def test_mcp_cannot_call_the_cli_doctor(self):
        self.assert_repository_edge_rejected("mcp", "cli")

    def test_cli_task_skills_keeps_its_dependency_boundaries(self):
        self.assert_repository_edge_rejected("mcp", "cli::task_skills")
        self.assert_repository_edge_rejected("cli::task_skills", "daemon")
        self.assert_repository_edge_rejected("cli::task_skills", "cli")

    def test_store_cannot_read_request_ids_from_the_wait_hook(self):
        self.assert_repository_edge_rejected("store", "hook::wait")

    def test_hook_spool_and_wait_cannot_import_other_application_modules(self):
        for reader in ("hook::spool", "hook::wait"):
            self.assert_repository_edge_rejected(reader, "briefing")

    def test_hook_between_steps_and_watch_turn_keep_their_boundaries(self):
        self.assert_repository_edge_rejected("hook", "hook::between_steps")
        self.assert_repository_edge_rejected("hook::between_steps", "hook")
        self.assert_repository_edge_rejected("hook::between_steps::watch_turn", "hook::between_steps")
        self.assert_repository_edge_rejected("hook::between_steps::watch_turn", "briefing")
        self.assert_repository_edge_rejected("hook::between_steps::watch_turn", "mcp")
        self.assert_repository_edge_rejected("mcp", "hook::between_steps")
        self.assert_repository_edge_rejected("mcp", "hook::between_steps::watch_turn")

    def test_hook_can_read_only_its_permitted_module_children(self):
        with open(os.path.join(HERE, "namespaces.tsv"), encoding="utf-8") as policy:
            rows = policy.read()
        self.ws.write(ratchets.NAMESPACES, rows + "\nrole hook::permitted module\n"
                      "role hook::private module\nallow hook hook::permitted\n")
        namespaces = ratchets.load_namespaces(self.ws.root)
        for module in (*namespaces.layer, *namespaces.roles):
            self.ws.write("src/" + module.replace("::", "/") + ".rs", "")
        self.ws.remove("src/a.rs")
        self.ws.remove("src/b.rs")
        self.ws.write("src/hook.rs", "use crate::hook::permitted;\n")
        self.assertEqual(self.failures(), [])
        self.ws.write("src/hook.rs", "use crate::hook::private;\n")
        self.ws.write("src/mcp.rs", "use crate::hook::permitted;\n")
        failures = "\n".join(self.failures())
        self.assertIn("module hook now depends on hook::private, a new same-layer", failures)
        self.assertIn("module mcp now depends on hook::permitted, a new only-list", failures)

    def test_hook_calls_a_capability_operation_without_access_to_its_internals(self):
        self.namespaces("namespace\ta\t-", "namespace\tb\t-", "namespace\thook\tapplication",
                        "namespace\townership\tapplication", "role\townership::worktree\tfeature",
                        "allow\thook\townership")
        self.ws.write("src/ownership.rs", "mod worktree;\nmod commit;\n")
        self.ws.write("src/ownership/worktree.rs", "")
        self.ws.write("src/ownership/commit.rs", "")
        self.ws.write("src/lib.rs", "pub use ownership::commit;\n")
        self.ws.write("tests/commit.rs", "use langspan::commit;\n")
        self.ws.write("src/hook.rs", "use crate::ownership::worktree::guard_commit;\n")
        self.assertEqual(self.failures(), [])
        for path in ("commit", "ownership::commit"):
            with self.subTest(path=path):
                self.ws.write("src/hook.rs", f"use crate::{path}::guard_hook;\n")
                self.assertIn("use ownership::worktree", "\n".join(self.failures()))

    def test_hook_adapters_keep_their_own_dependency_edges(self):
        self.namespaces("namespace\thook\tapplication", "namespace\ta\tutility", "namespace\tb\tutility",
                        "role\thook::x\tadapter", "role\thook::y\tadapter")
        self.ws.write("src/hook.rs", "mod x;\nmod y;\n")
        self.ws.write("src/a.rs", "")
        self.ws.write("src/hook/x.rs", 'fn f() { super::y::run("codex"); crate::a::run(); }')
        self.ws.write("src/hook/y.rs", "")
        failures = self.failures()
        self.assertEqual(len(failures), 2, failures)
        self.assertTrue(all("hook adapter" in failure for failure in failures))

    def test_hook_adapter_resolves_workspace_without_installer_access(self):
        self.namespaces("namespace\thook\tapplication", "namespace\thook_workspace\tapplication",
                        "namespace\tinstall\tinfrastructure", "namespace\ta\tutility",
                        "namespace\tb\tutility", "role\thook::x\tadapter",
                        "allow\thook\thook_workspace")
        self.ws.write("src/hook.rs", "mod x;\n")
        self.ws.write("src/hook_workspace.rs", "")
        self.ws.write("src/install.rs", "")
        self.ws.write("src/hook/x.rs", "use crate::hook_workspace::resolve_workspace;\n")
        self.assertEqual(self.failures(), [])
        self.ws.write("src/hook/x.rs", "use crate::install::read;\n")
        self.assertIn("hook adapter", self.failures()[0])

    def test_hook_adapter_cannot_parse_patch_sections(self):
        self.namespaces("namespace\thook\tapplication", "namespace\ta\tutility", "namespace\tb\tutility",
                        "role\thook::x\tadapter")
        self.ws.write("src/hook.rs", "mod x;\n")
        self.ws.write("src/hook/x.rs", "mod nested;\n")
        path = "src/hook/x/nested.rs"
        parser = 'fn added(line: &str) -> Option<&str> { line.strip_prefix(r#"*** Add File: "#) }\n'
        self.ws.write(path, "#[cfg(test)]\n" + parser)
        self.assertEqual(self.failures(), [])
        self.ws.write(path, parser)
        self.assertEqual(self.failures(), [f"{path}:1: parse patch text through crate::regions::patch"])

    def test_a_malformed_namespaces_row_names_the_line(self):
        for row, what in [("namespace\ta\tdomain", "unknown layer 'domain'"),
                          ("role\tb::x\tport", "unknown role 'port'"),
                          ("allow\tb\tnope", "nope is not a namespace"),
                          ("allow\tb\tb::missing", "b::missing has no role"),
                          ("namespace\ta", "expected `namespace NAME LAYER`")]:
            self.namespaces("namespace\tb\t-", row)
            with self.assertRaisesRegex(ratchets.RatchetError, "namespaces.tsv:3: .*" + re.escape(what)):
                self.ws.check()


if __name__ == "__main__":
    unittest.main()
