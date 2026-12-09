"""Unit tests of the catch-all registry ceiling ratchet.

    python3 -I -B scripts/ratchets/test_registries.py
"""
import contextlib
import io
import os
import sys
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import HERE, Workspace, ratchets  # noqa: E402 imported after the sys.path insert above


class RegistriesRatchet(unittest.TestCase):
    """Catch-all registry files may not grow past scripts/ratchets/registries.tsv."""

    MCP_BASE = 'fn tools() { let _ = ("langspan_status", "langspan_events"); }\n'
    HOSTS_BASE = (
        "struct Host { id: &'static str }\n"
        "impl Host { fn id(&self) -> &str { self.id } }\n"
        'const CLAUDE: Host = Host { id: "claude" };\n'
        'const HOSTS: &[Host] = &[CLAUDE, Host { id: "codex" }];\n'
    )
    INSTALL_BASE = (
        "impl Vendor {\n"
        "    fn kind(self) -> u8 {\n"
        "        match self {\n"
        "            Self::ClaudeCode => 1,\n"
        "            Self::Cursor | Self::Hermes => 2,\n"
        "            _ => 0,\n"
        "        }\n"
        "    }\n"
        "}\n"
        "fn outside(v: Vendor) -> bool {\n"
        "    v == Vendor::Antigravity\n"
        "}\n"
    )
    RATCHETS_BASE = (
        "def helper():\n"
        "    failures = []\n"
        "    failures += []\n"
        "    return failures\n\n"
        "def check(root):\n"
        "    failures, improvements = [], []\n"
        "    failures += []\n"
        "    failures += []\n"
        "    return failures, improvements\n"
    )
    NAMESPACES_BASE = (
        "namespace\ta\tutility\n"
        "namespace\tb\tutility\n"
        "namespace\tmcp\tinterface\n"
        "namespace\tswarm\tapplication\n"
        "namespace\tinstall\tinfrastructure\n"
        "role\ta::x\tmodule\n"
        "allow\ta\tb\n"
        "only\tb\ta\n"
    )
    SUPPORT_BASE = "mod a;\n\nmod b;\npub use a::*;\n"

    TABLE = (
        "# Catch-all registry ceilings.\n"
        "src/mcp.rs\tmcp_tool_names\t2\n"
        "src/swarm/hosts.rs\thost_literals\t2\n"
        "src/install.rs\tvendor_match_arms\t3\n"
        "scripts/ratchets.py\tcheck_rule_calls\t2\n"
        "scripts/ratchets/namespaces.tsv\trole_and_allow_rows\t2\n"
        "tests/support/mod.rs\tnon_blank_lines\t3\n"
    )

    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("src/a.rs", "")
        self.ws.write("src/a/x.rs", "")
        self.ws.write("src/b.rs", "")
        self.ws.write("src/mcp.rs", self.MCP_BASE)
        self.ws.write("src/swarm.rs", "")
        self.ws.write("src/swarm/hosts.rs", self.HOSTS_BASE)
        self.ws.write("src/install.rs", self.INSTALL_BASE)
        self.ws.write("scripts/ratchets.py", self.RATCHETS_BASE)
        self.ws.write("scripts/ratchets/namespaces.tsv", self.NAMESPACES_BASE)
        self.ws.write("tests/support/mod.rs", self.SUPPORT_BASE)
        self.ws.write("scripts/ratchets/registries.tsv", self.TABLE)

    def run_main(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = ratchets.main(["ratchets.py", *args])
        return code, out.getvalue(), err.getvalue()

    def test_at_ceiling_passes(self):
        self.assertEqual(ratchets._registry_ceiling(self.ws.root), ([], []))
        self.assertEqual(self.ws.check(), ([], []))

    def test_rising_above_ceiling_fails_with_file_count_ceiling_and_remedy(self):
        cases = (
            ("src/mcp.rs", self.MCP_BASE + 'const EXTRA: &str = "langspan_extra";\n', 3, 2),
            ("src/swarm/hosts.rs", self.HOSTS_BASE + 'const EXTRA: Host = Host { id: "agy" };\n', 3, 2),
            (
                "src/install.rs",
                self.INSTALL_BASE + "impl Vendor { fn extra(self) -> u8 { match self { Self::Codex => 1, _ => 0 } } }\n",
                4,
                3,
            ),
            (
                "scripts/ratchets.py",
                self.RATCHETS_BASE.replace(
                    "    return failures, improvements\n",
                    "    failures += []\n    return failures, improvements\n",
                ),
                3,
                2,
            ),
            (
                "scripts/ratchets/namespaces.tsv",
                self.NAMESPACES_BASE + "allow\tb\ta\n",
                3,
                2,
            ),
            ("tests/support/mod.rs", self.SUPPORT_BASE + "pub use b::*;\n", 4, 3),
        )
        for path, body, actual, cap in cases:
            with self.subTest(path=path):
                ws = Workspace(self)
                ws.write(path, body)
                metric = {
                    "src/mcp.rs": "mcp_tool_names",
                    "src/swarm/hosts.rs": "host_literals",
                    "src/install.rs": "vendor_match_arms",
                    "scripts/ratchets.py": "check_rule_calls",
                    "scripts/ratchets/namespaces.tsv": "role_and_allow_rows",
                    "tests/support/mod.rs": "non_blank_lines",
                }[path]
                if path == "src/swarm/hosts.rs":
                    ws.write("src/swarm.rs", "")
                if path == "scripts/ratchets/namespaces.tsv":
                    ws.write("src/a.rs", "")
                    ws.write("src/a/x.rs", "")
                    ws.write("src/b.rs", "")
                    ws.write("src/mcp.rs", "")
                    ws.write("src/swarm.rs", "")
                    ws.write("src/install.rs", "")
                ws.write(ratchets.REGISTRIES, f"{path}\t{metric}\t{cap}\n")
                failures, improvements = ws.check()
                reg_failures = [f for f in failures if f.startswith(f"{path}: {actual} ")]
                self.assertEqual(len(reg_failures), 1, failures)
                msg = reg_failures[0]
                self.assertIn(f"ceiling {cap}", msg)
                self.assertIn("own file/module", msg)
                self.assertEqual(improvements, [])

    def test_below_ceiling_passes_and_reports_improved(self):
        ws = Workspace(self)
        ws.write("src/mcp.rs", 'const ONLY: &str = "langspan_status";\n')
        ws.write(ratchets.REGISTRIES, "src/mcp.rs\tmcp_tool_names\t2\n")
        failures, improvements = ws.check()
        self.assertEqual(failures, [])
        self.assertEqual(len(improvements), 1)
        self.assertIn("src/mcp.rs: 1 ", improvements[0])
        self.assertIn("ceiling 2", improvements[0])
        self.assertIn(f"--tighten {ratchets.REGISTRIES}", improvements[0])
        code, out, _ = self.run_main("--check", ws.root)
        self.assertEqual(code, 0, out)
        self.assertIn("improved: src/mcp.rs: 1 ", out)
        self.assertIn("ratchets: 0 failed, 1 can be tightened", out)

    def test_tighten_lowers_ceilings_and_never_raises_them(self):
        ws = Workspace(self)
        ws.write("src/mcp.rs", 'const ONLY: &str = "langspan_status";\n')
        ws.write("tests/support/mod.rs", "mod a;\nmod b;\n")
        ws.write(
            ratchets.REGISTRIES,
            "# Keep header comment.\n"
            "  # Keep indented comment.\n"
            "src/mcp.rs\tmcp_tool_names\t2\n"
            "tests/support/mod.rs\tnon_blank_lines\t2\n",
        )
        ws.tighten(ratchets.REGISTRIES)
        with open(os.path.join(ws.root, ratchets.REGISTRIES), encoding="utf-8") as f:
            updated = f.read()
        self.assertIn("# Keep header comment.\n", updated)
        self.assertIn("  # Keep indented comment.\n", updated)
        self.assertIn("src/mcp.rs\tmcp_tool_names\t1\n", updated)
        self.assertIn("tests/support/mod.rs\tnon_blank_lines\t2\n", updated)
        self.assertEqual(ws.check(), ([], []))

        ws.write("src/mcp.rs", 'const A: &str = "langspan_status";\nconst B: &str = "langspan_events";\n')
        ws.tighten(ratchets.REGISTRIES)
        with open(os.path.join(ws.root, ratchets.REGISTRIES), encoding="utf-8") as f:
            self.assertIn("src/mcp.rs\tmcp_tool_names\t1\n", f.read())
        self.assertEqual(len(ws.check()[0]), 1)

    def test_missing_watched_file_fails_cleanly(self):
        ws = Workspace(self)
        ws.write(ratchets.REGISTRIES, "src/missing.rs\tmcp_tool_names\t0\n")
        failures, improvements = ws.check()
        self.assertEqual(improvements, [])
        self.assertEqual(len(failures), 1)
        self.assertIn("src/missing.rs", failures[0])
        self.assertIn("missing", failures[0])
        code, out, err = self.run_main("--check", ws.root)
        self.assertEqual(code, 1)
        self.assertEqual(err, "")
        self.assertIn("FAILED:", out)
        with self.assertRaises(ratchets.RatchetError):
            ws.tighten(ratchets.REGISTRIES)

    def test_without_registries_table_rule_is_inactive(self):
        ws = Workspace(self)
        ws.write("src/mcp.rs", 'const X: &str = "langspan_a";\n' * 50)
        self.assertEqual(ws.check(), ([], []))

    def test_malformed_table_raises_ratchet_error(self):
        for body in (
            "src/mcp.rs\tmcp_tool_names\n",
            "src/mcp.rs\tmcp_tool_names\ttwo\n",
            "src/mcp.rs\tunknown_metric\t2\n",
            "src/mcp.rs\tmcp_tool_names\t2\nsrc/mcp.rs\tmcp_tool_names\t2\n",
        ):
            with self.subTest(body=body):
                ws = Workspace(self)
                ws.write("src/mcp.rs", "")
                ws.write(ratchets.REGISTRIES, body)
                with self.assertRaises(ratchets.RatchetError):
                    ws.check()

    def test_host_literals_excludes_declarations_comments_strings_and_cfg_test(self):
        src = (
            "pub(super) struct Host { id: &'static str }\n"
            "impl Host {}\n"
            "impl Display for Host {}\n"
            '// Host { id: "comment" }\n'
            'const TEXT: &str = "Host { id: string }";\n'
            "struct MyHost { x: u8 }\n"
            "const M: MyHost = MyHost { x: 1 };\n"
            'const A: Host = Host { id: "a" };\n'
            'const LIST: &[Host] = &[Host { id: "b" }];\n'
            "#[cfg(test)]\n"
            "mod tests {\n"
            '    fn helper() -> Host { Host { id: "test" } }\n'
            "}\n"
        )
        self.assertEqual(ratchets._count_host_literals(src), 2)

    def test_host_literals_in_cfg_test_module_do_not_trip_ceiling(self):
        ws = Workspace(self)
        ws.write("src/swarm.rs", "")
        ws.write(
            "src/swarm/hosts.rs",
            self.HOSTS_BASE
            + "#[cfg(test)]\n"
            + "mod tests {\n"
            + '    fn test_host() -> Host { Host { id: "helper" } }\n'
            + "}\n",
        )
        ws.write(ratchets.REGISTRIES, "src/swarm/hosts.rs\thost_literals\t2\n")
        self.assertEqual(ws.check(), ([], []))

    def test_vendor_match_arms_counts_impl_vendor_patterns(self):
        src = (
            "impl Vendor {\n"
            "    fn f(self, ok: bool) -> Vendor {\n"
            "        match (self, ok) {\n"
            "            (Self::ClaudeCode, true) => Vendor::Codex,\n"
            "            (\n"
            "                Self::Cursor\n"
            "                | Self::Hermes,\n"
            "                false,\n"
            "            ) => Self::Antigravity,\n"
            "            v if v == (Vendor::Codex, false) => Self::ClaudeCode,\n"
            "            // Self::Cursor => Self::Codex,\n"
            '            _ => { let _ = "Self::Hermes => 1"; Self::ClaudeCode }\n'
            "        }\n"
            "    }\n"
            "}\n"
            "impl Presence {\n"
            "    fn parse(self) -> bool {\n"
            "        match self {\n"
            "            Self::Shown => true,\n"
            "            _ => false,\n"
            "        }\n"
            "    }\n"
            "}\n"
            "fn outside(v: Vendor) -> u8 {\n"
            "    if v == Vendor::Antigravity { return 0; }\n"
            "    match v {\n"
            "        Vendor::ClaudeCode => 1,\n"
            "        _ => 2,\n"
            "    }\n"
            "}\n"
        )
        self.assertEqual(ratchets._count_vendor_match_arms(src), 4)

    def test_check_rule_calls_counts_failures_plus_equals_and_two_line_forms(self):
        src = (
            "def other():\n"
            "    failures += a()\n"
            "    grown, shrunk = b()\n"
            "    failures, improvements = failures + grown, improvements + shrunk\n"
            "\n"
            "def check(root):\n"
            "    failures, improvements = [], []\n"
            "    failures += one(root)\n"
            "    # failures += commented(root)\n"
            "    # failures, improvements = failures + x, improvements + y\n"
            "    for name, *rule in CEILINGS:\n"
            "        grown, shrunk = _ceiling(root, name)\n"
            "        failures, improvements = failures + grown, improvements + shrunk\n"
            "    grown, shrunk = two(root)\n"
            "    failures, improvements = failures + grown, improvements + shrunk\n"
            "    failures += three(root)\n"
            "    return failures, improvements\n"
        )
        self.assertEqual(ratchets._count_check_rule_calls(src), 4)

    def test_check_rule_calls_two_line_form_trips_ceiling(self):
        ws = Workspace(self)
        ws.write(
            "scripts/ratchets.py",
            self.RATCHETS_BASE.replace(
                "    return failures, improvements\n",
                "    grown, shrunk = _extra(root)\n"
                "    failures, improvements = failures + grown, improvements + shrunk\n"
                "    return failures, improvements\n",
            ),
        )
        ws.write(ratchets.REGISTRIES, "scripts/ratchets.py\tcheck_rule_calls\t2\n")
        failures, improvements = ws.check()
        self.assertEqual(improvements, [])
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("scripts/ratchets.py: 3 ", failures[0])
        self.assertIn("ceiling 2", failures[0])

    def test_namespaces_role_and_allow_rows_ignores_other_rows(self):
        text = (
            "# role comment\n"
            "namespace\ta\tutility\n"
            "role\ta::x\tmodule\n"
            "allow\ta\tb\n"
            "only\tb\ta\n"
            "\n"
            "allow\tb\ta\n"
        )
        self.assertEqual(ratchets._count_namespace_role_allow(text), 3)

    def test_repository_registries_table_covers_all_six_files_at_ceiling(self):
        repo = os.path.abspath(os.path.join(HERE, "..", ".."))
        rows = ratchets.load_registry_caps(repo)
        self.assertEqual(
            [(path, metric) for path, metric, _ in rows],
            [
                ("src/mcp.rs", "mcp_tool_names"),
                ("src/swarm/hosts.rs", "host_literals"),
                ("src/install.rs", "vendor_match_arms"),
                ("scripts/ratchets.py", "check_rule_calls"),
                ("scripts/ratchets/namespaces.tsv", "role_and_allow_rows"),
                ("tests/support/mod.rs", "non_blank_lines"),
            ],
        )
        failures, _ = ratchets._registry_ceiling(repo)
        self.assertEqual(failures, [])


if __name__ == "__main__":
    unittest.main()
