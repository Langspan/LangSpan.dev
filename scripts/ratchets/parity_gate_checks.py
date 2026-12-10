import atexit
import contextlib
import io
import os
import runpy
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
import unittest.mock
from pathlib import Path

import ratchet_testlib
from ratchet_testlib import git, ratchets

SCRIPTS = Path(ratchet_testlib.HERE).parent
REPO = SCRIPTS.parent
PLANTED = (
    "test_comments", "test_exec_modes", "test_indexing", "test_io_and_clock", "test_interface",
    "test_lib_aliases", "test_namespaces", "test_planted_slices", "test_registries",
    "test_restricted_apis", "test_scripts_owners", "test_signatures", "test_size_and_surface",
    "test_src_top_level", "test_suppressions",
)
ORIGINAL_MAIN = ratchets.main
BINARY = []
REFUSED = []
PLANTED_REFUSALS = 0
PLANTED_COMPARISONS = {
    "test_comments": 11, "test_exec_modes": 19, "test_indexing": 27, "test_interface": 10, "test_io_and_clock": 69,
    "test_lib_aliases": 8, "test_namespaces": 252, "test_planted_slices": 47, "test_registries": 23,
    "test_restricted_apis": 49, "test_scripts_owners": 22, "test_signatures": 13, "test_size_and_surface": 43,
    "test_src_top_level": 13, "test_suppressions": 20,
}
NEIGHBOURS = tuple(map(chr, (0x301, 0x345, 0xb2, 0xbd, 0x4e2d, 0x2160, 0x2167, 0x1f600, 0xa0, 0x200d, 0x203f,
                             0x24b6, 0x3000, 0x10107)))
TIER1 = runpy.run_path(str(SCRIPTS / "land-tier1.py"))


def parity_cache():
    shared = os.environ.get("GATE_CHECKS_PARITY_CACHE")
    if shared:
        return Path(shared)
    cache = tempfile.TemporaryDirectory(prefix="gate-checks-parity-")
    atexit.register(cache.cleanup)
    return Path(cache.name)


def binary():
    if not BINARY:
        cache = parity_cache()
        with contextlib.redirect_stdout(sys.stderr):
            TIER1["build_gate_checks"](cache=cache, timeout=600)
        BINARY.append(str(TIER1["gate_checks_binary"](cache=cache)))
    return BINARY[0]


def rust(args, cwd, env=None):
    done = subprocess.run([binary(), *args], cwd=cwd, capture_output=True, text=True, env=env)
    return done.returncode, done.stdout, done.stderr


def python_main(argv):
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        try:
            code = ORIGINAL_MAIN(argv)
        except Exception as error:
            return None, out.getvalue(), f"{type(error).__name__}: {error}"
    return code, out.getvalue(), err.getvalue()


def snapshot(root):
    files = {}
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = [d for d in dirnames if d != ".git"]
        for name in filenames:
            full = os.path.join(dirpath, name)
            files[os.path.relpath(full, root)] = None if os.path.islink(full) else Path(full).read_bytes()
    return files


def normalized(result, roots):
    code, out, err = result
    for root in roots:
        for form in {root, os.path.realpath(root)}:
            out, err = out.replace(form, "<root>"), err.replace(form, "<root>")
    return code, out, err


def ratchet_root(args):
    if "--root" in args and args.index("--root") + 1 < len(args):
        return args.index("--root") + 1
    if args[:1] == ["--check"] and len(args) == 2:
        return 1
    return None


def ratchets_parity(argv, copy=True):
    args = list(argv[1:])
    at = ratchet_root(args)
    with tempfile.TemporaryDirectory() as left, tempfile.TemporaryDirectory() as right:
        if at is not None and os.path.isdir(args[at]) and copy and args[0] != "--check":
            source = args[at]
            mine, theirs = list(args), list(args)
            shutil.copytree(source, os.path.join(left, "t"), symlinks=True)
            shutil.copytree(source, os.path.join(right, "t"), symlinks=True)
            mine[at], theirs[at] = os.path.join(left, "t"), os.path.join(right, "t")
            cwd = left
        else:
            mine = theirs = args
            cwd = left if copy else str(REPO)
        before = os.getcwd()
        os.chdir(cwd)
        try:
            expected = python_main(["ratchets.py", *mine])
        finally:
            os.chdir(before)
        actual = rust(["ratchets", *theirs], cwd if mine is theirs else right)
        expected = normalized(expected, [os.path.join(left, "t"), left])
        actual = normalized(actual, [os.path.join(right, "t"), right, left])
        if expected[0] is None:
            if actual[0] != 2 or not actual[2].startswith("ratchets: "):
                return f"{argv}: Python raised {expected[2]!r}, Rust gave {actual!r}"
            REFUSED.append((argv, expected[2]))
            return None
        if expected != actual:
            return f"{argv}:\n python {expected!r}\n rust   {actual!r}"
        if mine is not theirs and snapshot(mine[at]) != snapshot(theirs[at]):
            return f"{argv}: the trees differ after the run"
    return None


class PlantedParity(unittest.TestCase):
    def test_every_planted_module_has_a_pinned_comparison_count(self):
        self.assertEqual(sorted(PLANTED_COMPARISONS), sorted(PLANTED))
        self.assertGreater(sum(PLANTED_COMPARISONS.values()), 150)
        self.assertEqual(PLANTED_REFUSALS, 0)

    def planted(self, name):
        mismatches, compared = [], []
        Workspace = ratchet_testlib.Workspace
        saved = (Workspace.check, Workspace.record, Workspace.tighten)

        def compare(argv):
            compared.append(argv)
            problem = ratchets_parity(argv)
            if problem:
                mismatches.append(problem)

        def check(ws):
            compare(["ratchets.py", "--check", ws.root])
            return saved[0](ws)

        def record(ws, *paths):
            if paths:
                compare(["ratchets.py", "--record", *paths, "--root", ws.root])
            return saved[1](ws, *paths)

        def tighten(ws, path):
            compare(["ratchets.py", "--tighten", path, "--root", ws.root])
            return saved[2](ws, path)

        def main(argv):
            compare(list(argv))
            return ORIGINAL_MAIN(argv)

        Workspace.check, Workspace.record, Workspace.tighten, ratchets.main = check, record, tighten, main
        REFUSED.clear()
        try:
            loader = unittest.TestLoader()
            suite = loader.loadTestsFromName(name)
            stream = io.StringIO()
            result = unittest.TextTestRunner(stream=stream, verbosity=1).run(suite)
        finally:
            Workspace.check, Workspace.record, Workspace.tighten = saved
            ratchets.main = ORIGINAL_MAIN
        self.assertTrue(result.wasSuccessful(), stream.getvalue())
        self.assertGreater(result.testsRun, 0, name)
        self.assertEqual(len(compared), PLANTED_COMPARISONS.get(name), name)
        self.assertEqual(mismatches, [], f"{len(mismatches)} of {len(compared)} differ:\n" + "\n".join(mismatches[:5]))
        self.assertEqual(len(REFUSED), PLANTED_REFUSALS, REFUSED)


for _name in PLANTED:
    setattr(PlantedParity, f"test_planted_{_name[len('test_'):]}_cases_match_python",
            lambda self, name=_name: self.planted(name))


class GateChecksParity(unittest.TestCase):
    def test_the_real_tree_matches_python(self):
        self.assertIsNone(ratchets_parity(["ratchets.py", "--check", str(REPO)], copy=False))

    def test_the_parity_binary_is_built_outside_the_user_cache(self):
        self.assertFalse(Path(binary()).is_relative_to(TIER1["gate_checks_cache"]()))

    def test_the_lexer_fixtures_match_python(self):
        fixtures = sorted((SCRIPTS / "ratchets" / "fixtures").glob("*"))
        self.assertTrue(fixtures)
        for fixture in fixtures:
            ws = ratchet_testlib.Workspace(self)
            ws.write("src/a.rs", fixture.read_text(encoding="utf-8"))
            ws.write("src/b.rs", "pub fn b() {}\n")
            git(ws.root, "init", "-q")
            git(ws.root, "add", "-A")
            git(ws.root, "commit", "-qm", "fixture")
            for argv in (["ratchets.py", "--check", ws.root], ["ratchets.py", "--record", "src/a.rs", "--root", ws.root],
                         ["ratchets.py", "--tighten", "--all", "--root", ws.root]):
                with self.subTest(fixture=fixture.name, argv=argv[1]):
                    self.assertIsNone(ratchets_parity(argv))

    def test_non_ascii_neighbours_of_word_boundaries_match_python(self):
        ws = ratchet_testlib.Workspace(self)
        lines = []
        for at, n in enumerate(NEIGHBOURS):
            lines += [f"fn w{at}() {{ let _ = {n}SystemTime::now(); {n}println!(\"x\"); }}",
                      f"pub fn v{at}{n}x() {{ let _ = SystemTime::now(){n}; std::thread::sleep(d){n}; }}",
                      f"pub struct S{at}{n}T {{ pub a{n}: u8, pub {n}b: u8 }}",
                      f"fn u{at}() {{ {n}Command::new(\"x\"); let _ = TcpStream{n}; {n}eprintln!(\"{{}}\", x); }}"]
        ws.write("src/a.rs", "\n".join(lines) + "\n")
        ws.write("src/b.rs", "pub fn b() {}\n")
        git(ws.root, "init", "-q")
        git(ws.root, "add", "-A")
        git(ws.root, "commit", "-qm", "neighbours")
        for argv in (["ratchets.py", "--check", ws.root], ["ratchets.py", "--record", "src/a.rs", "--root", ws.root],
                     ["ratchets.py", "--tighten", "--all", "--root", ws.root]):
            with self.subTest(argv=argv[1]):
                self.assertIsNone(ratchets_parity(argv))

    def test_comment_lines_of_every_counted_file_match_python(self):
        paths = list(ratchets.counted_sources(str(REPO)))
        paths += [str(p.relative_to(REPO)) for p in sorted((SCRIPTS / "ratchets" / "fixtures").glob("*.rs"))]
        self.assertGreater(len(paths), 100)
        expected = []
        for path in paths:
            try:
                text = (REPO / path).read_text(encoding="utf-8")
                expected += [f"{path}:{line}:{kind}" for line, kind in ratchets.comment_lines(path, text)]
            except (ratchets.RatchetError, UnicodeDecodeError, OSError):
                expected.append(f"{path}: error")
        code, out, _ = rust(["comment-lines", *paths], REPO)
        actual = [line.split(": error: ")[0] + ": error" if ": error: " in line else line for line in out.splitlines()]
        self.assertEqual(code, 0)
        self.assertEqual(actual, expected)


def term(*parts):
    return "".join(parts)


class ContentParity(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.root = os.path.join(self.dir.name, "tree")
        self.lists = os.path.join(self.dir.name, "lists")
        os.makedirs(self.lists)
        os.makedirs(self.root)
        entry = runpy.run_path(str(SCRIPTS / "content-check.py"))["entry"]
        self.blocklist = self.list("blocklist.txt", f"{entry('zorblax')}\n{entry('quux frobnicate')}\n")

    def list(self, name, text):
        path = os.path.join(self.lists, name)
        Path(path).write_text(text, encoding="utf-8")
        return path

    def write(self, path, data):
        full = os.path.join(self.root, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        Path(full).write_bytes(data.encode() if isinstance(data, str) else data)

    def plant(self):
        self.write("home.txt", term("see /", "Users", "/zed", "dy/x and /", "home", "/owner/y\n"))
        self.write("links.txt", term("claude", ".ai/code/session_abc\n", "cursor", ".com/agents\n", "grok", ".bot/r\n"))
        self.write("name.txt", term("lang", "span/", "lang", "span.git here\n"))
        self.write("wording.txt", term("repository access is ", "required\n"))
        self.write("keys.txt", term("gh", "p_", "a1b2c3d4e5f6\n", "sk", "_live_", "abcdefgh12\n"))
        self.write("terms.txt", "one xxzorblaxyy two\nsay quux\nfrobnicate now\nquux frob\n")
        self.write("big.txt", "a" * (1024 * 1024 + 1))
        self.write("blob.bin", b"\0" + term("claude", ".ai/code/session_").encode())
        self.write("docs/README.md", "[ok](../home.txt) [gone](missing.md) [web](https://x.test)\n```\n[f](nope.md)\n```\n")
        self.write("docs/CLAUDE.md", "@missing.md\n@../home.txt\n")
        self.write("utf.txt", b"caf\xe9 zorblax\r\nnext\rline\n")
        os.symlink("/etc/hosts", os.path.join(self.root, "abs-link"))
        os.symlink("home.txt", os.path.join(self.root, "rel-link"))

    def commit(self, message, *extra):
        git(self.root, "add", "-A")
        git(self.root, "commit", "-qm", message, *extra)
        return subprocess.run(["git", "rev-parse", "HEAD"], cwd=self.root, capture_output=True, text=True).stdout.strip()

    def compare(self, args, env=None, combined=False):
        env = {**os.environ, "LANGSPAN_GATE_BASE": "", "LANGSPAN_GATE_TIP": "", **(env or {})}
        python = [sys.executable, "-I", "-B", str(SCRIPTS / "content-check.py"), *args]
        rust_args = [binary(), "content", *args]
        if combined:
            ran = [subprocess.run(cmd, cwd=self.dir.name, env=env, stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT, text=True) for cmd in (python, rust_args)]
            self.assertEqual((ran[1].returncode, ran[1].stdout), (ran[0].returncode, ran[0].stdout))
            return ran[0].returncode
        ran = [subprocess.run(cmd, cwd=self.dir.name, env=env, capture_output=True, text=True) for cmd in (python, rust_args)]
        expected, actual = [(r.returncode, r.stdout, r.stderr) for r in ran]
        self.assertEqual(actual, expected, args)
        return expected[0]

    def test_the_real_tree_matches_python_in_tree_mode(self):
        self.compare(["--blocklist", str(SCRIPTS / "content-blocklist.txt"), str(REPO)])

    def test_the_real_tree_matches_python_in_committed_mode(self):
        self.compare(["--committed", "--blocklist", str(SCRIPTS / "content-blocklist.txt"), str(REPO)])

    def test_every_category_matches_in_tree_and_committed_mode(self):
        self.plant()
        git(self.root, "init", "-q")
        self.write("LICENSE", "MIT\n")
        base = self.commit("fix(x): start")
        self.write("LICENSE", "Apache License\nVersion 2.0\n")
        self.commit(term("bad subject\n\nClaude-", "Session: x\n", "claude", ".ai/code/session_q\n"))
        self.write("late.txt", "fine\n")
        self.commit("docs: ok", "--allow-empty")
        self.write("untracked.txt", term("/Users", "/zelda/a\n"))
        for args in (["--blocklist", self.blocklist, self.root], ["--committed", "--blocklist", self.blocklist, self.root]):
            with self.subTest(args=args[0]):
                self.assertEqual(self.compare(args, {"LANGSPAN_GATE_BASE": base}), 1)
                self.compare(args, {"LANGSPAN_GATE_BASE": base}, combined=True)
        variable = term("x /", "Users", "/zork/q\nClaude-", "Session: y\nquux\nfrobnicate\n")
        self.assertEqual(self.compare(["--text-env", "PLANTED", "--text-env", "PLANTED", "--blocklist", self.blocklist,
                                       self.root], {"PLANTED": variable}), 1)
        self.assertEqual(self.compare(["--text-env", "UNSET_FOR_PARITY", "--blocklist", self.blocklist, self.root]), 2)
        self.assertEqual(self.compare(["--committed", "--blocklist", self.blocklist, self.root]), 1)

    def test_clean_trees_licences_and_arguments_match(self):
        self.write("ok.txt", "plain words\n")
        self.assertEqual(self.compare(["--blocklist", self.blocklist, self.root]), 1)
        self.write("LICENSE", "Apache License\nVersion 2.0\n")
        self.assertEqual(self.compare(["--blocklist", self.blocklist, self.root]), 0)
        self.compare(["--blocklist", self.blocklist, self.root], combined=True)
        for args in ([], [self.root, self.root], ["--blocklist", self.blocklist], ["--nope", self.root],
                     ["--blocklist", self.list("empty.txt", "# none\n"), self.root],
                     ["--blocklist", self.list("bad.txt", "1 x y\n"), self.root],
                     ["--blocklist", os.path.join(self.lists, "absent.txt"), self.root],
                     ["--entry", "Quux  Frobnicate!"], ["--entry", "zorblax"]):
            with self.subTest(args=args):
                self.compare(args)

    def test_gate_checks_content_requires_a_blocklist_where_python_has_a_default(self):
        self.write("scripts/content-blocklist.txt", (SCRIPTS / "content-blocklist.txt").read_text(encoding="utf-8"))
        self.write("LICENSE", "Apache License\nVersion 2.0\n")
        self.write("notes.txt", "plain words\n")
        python = subprocess.run([sys.executable, "-I", "-B", str(SCRIPTS / "content-check.py"), self.root],
                                capture_output=True, text=True)
        self.assertEqual((python.returncode, python.stdout), (0, "content-check: clean\n"))
        for args in ([self.root], ["--committed", self.root], ["--text-env", "PATH", self.root]):
            code, out, err = rust(["content", *args], self.dir.name)
            self.assertEqual((code, out), (2, ""), args)
            self.assertIn("--blocklist FILE is required", err)
        self.assertEqual(self.compare(["--blocklist"]), 2)

    def test_non_ascii_neighbours_and_case_folding_match_python(self):
        entry = runpy.run_path(str(SCRIPTS / "content-check.py"))["entry"]
        blocklist = self.list("unicode.txt", f"{entry('zorblax')}\n{entry('krakle')}\n{entry('quiz')}\n"
                                             f"{entry('quux frobnicate')}\n")
        key, npm = term("sk", "-abcdefgh12"), term("npm", "_", "a" * 16)
        lines = []
        for n in NEIGHBOURS:
            lines += [f"{n}{key}", f"x{n}{key}", f"{key}{n}", f"{npm}{n}", f"{n}{npm}", f"{n}zorblax{n}"]
        lines += [term("claude.a", chr(0x131), "/code/session_x"), term("CLAUDE.A", chr(0x130), "/CODE/SESS", chr(0x130),
                                                                         "ON_x"),
                  term("clau", "de.ai/code/se", chr(0x17f), "sion_x"), term("gro", chr(0x212a), ".bot"),
                  term(chr(0x130), "/work", "space/rep", "orts"), term("lang", "span/", "lang", "span", chr(0x131)),
                  term("lang", "span/", "lang", "span", chr(0x212a)), term("repository access is ", "requ", chr(0x130), "red"),
                  term(chr(0x212a), "RAKLE"), term("QU", chr(0x130), "Z"), term("ZORBLA", chr(0x3a3), "X"),
                  term("quux", chr(0xa0), "frobnicate"), term("quux", chr(0x2028), "frobnicate"),
                  term("/Users/", chr(0x130), "me/x"), term("/ho", "me/o", chr(0x301), "wner/y")]
        self.write("unicode.txt", "\n".join(lines) + "\n")
        self.write("LICENSE", "Apache License\nVersion 2.0\n")
        self.assertEqual(self.compare(["--blocklist", blocklist, self.root]), 1)
        after = [chr(n) for n in range(0x21, 0x7f)] + list(NEIGHBOURS) + [chr(0x130), chr(0x131), chr(0x17f)]
        self.write("classes.txt", "".join(f"{term('lang', 'span/', 'Lang', 'span')}{c}x\n" for c in after))
        self.write("unicode.txt", "plain\n")
        report = self.compare(["--blocklist", blocklist, self.root])
        self.assertEqual(report, 1)
        variable = "\n".join(lines[:12] + lines[-6:])
        self.assertEqual(self.compare(["--text-env", "PLANTED", "--blocklist", blocklist, self.root],
                                      {"PLANTED": variable}), 1)


class GateChecksBuild(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.cache = Path(self.dir.name) / "cache"
        checkout = Path(self.dir.name) / "checkout"
        shutil.copytree(REPO / "tools" / "gate-checks", checkout / "tools" / "gate-checks",
                        ignore=shutil.ignore_patterns("target"))
        shutil.copy(REPO / "rust-toolchain.toml", checkout / "rust-toolchain.toml")
        self.tool = checkout / "tools" / "gate-checks"
        self.main = self.tool / "src" / "main.rs"
        self.source = self.main.read_text(encoding="utf-8")
        self.assertIn('"usage: gate-checks ', self.source)

    def variant(self, marker, when=None):
        self.main.write_text(self.source.replace('"usage: gate-checks ', f'"usage: gate-checks-{marker} '),
                             encoding="utf-8")
        if when is not None:
            for path in self.tool.parent.parent.rglob("*"):
                os.utime(path, (when, when))

    def usage(self):
        binary = TIER1["gate_checks_binary"](self.tool, self.cache)
        return subprocess.run([str(binary)], capture_output=True, text=True).stderr

    def test_an_older_tree_runs_its_own_code_and_stale_keys_are_pruned(self):
        hostile = {"RUSTC_WRAPPER": "/usr/bin/false", "RUSTFLAGS": "--no-such-flag", "CARGO_TARGET_DIR": "/dev/null"}
        self.variant("first")
        with unittest.mock.patch.dict(os.environ, hostile), contextlib.redirect_stdout(sys.stderr):
            TIER1["build_gate_checks"](self.tool, self.cache, 600)
            self.assertIn("usage: gate-checks-first ", self.usage())
            first = TIER1["gate_checks_binary"](self.tool, self.cache).parent
            self.assertEqual(sorted(p.name for p in first.iterdir()), ["build.lock", "gate-checks"])
            stale, fresh = self.cache / ("0" * 20), self.cache / ("1" * 20)
            stale.mkdir()
            fresh.mkdir()
            os.utime(stale, (time.time() - 7200, time.time() - 7200))
            self.variant("second", 946684800)
            TIER1["build_gate_checks"](self.tool, self.cache, 600)
            self.assertIn("usage: gate-checks-second ", self.usage())
        self.assertFalse(stale.exists())
        self.assertTrue(fresh.exists() and first.exists())
        second = TIER1["gate_checks_binary"](self.tool, self.cache).parent
        self.assertEqual(sorted(p.name for p in second.iterdir()), ["build.lock", "gate-checks"])
        self.assertEqual(sorted(p.name for p in self.cache.rglob("target")), [])

    def test_the_build_env_drops_ad_hoc_cargo_settings(self):
        given = {"PATH": "/bin", "CARGO_HOME": "/h", "CARGO_BUILD_JOBS": "6", "CARGO_BUILD_TARGET_DIR": "t",
                 "CARGO_BUILD_RUSTC_WRAPPER": "sccache", "RUSTC_WRAPPER": "sccache", "RUSTC_WORKSPACE_WRAPPER": "w",
                 "RUSTFLAGS": "-Cx", "CARGO_ENCODED_RUSTFLAGS": "x", "CARGO_PROFILE_RELEASE_LTO": "true",
                 "CARGO_TARGET_DIR": "t", "RUSTUP_TOOLCHAIN": "nightly", "CARGO_INCREMENTAL": "1",
                 "SDKROOT": "/sdk", "CPATH": "/a:/usr/local/include", "LIBRARY_PATH": "/b:/usr/local/lib"}
        self.assertEqual(TIER1["gate_checks_build_env"](given),
                         {"PATH": "/bin", "CARGO_HOME": "/h", "CARGO_BUILD_JOBS": "6", "CPATH": "/a", "LIBRARY_PATH": "/b"})

    def build_step(self, timeout):
        code = ("import runpy, sys\nfrom pathlib import Path\ntier1 = runpy.run_path(sys.argv[1])\n"
                "tier1['build_gate_checks'](Path(sys.argv[2]), Path(sys.argv[3]), float(sys.argv[4]))\n")
        return subprocess.Popen([sys.executable, "-I", "-B", "-c", code, str(SCRIPTS / "land-tier1.py"),
                                 str(self.tool), str(self.cache), str(timeout)],
                                start_new_session=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

    def cargo_for(self, target):
        found = subprocess.run(["pgrep", "-f", str(target)], capture_output=True, text=True)
        return found.stdout.split()

    def assert_no_cargo_for(self, target):
        give_up = time.monotonic() + 1.5
        while self.cargo_for(target) and time.monotonic() < give_up:
            time.sleep(0.1)
        self.assertEqual(self.cargo_for(target), [])

    def test_a_build_past_its_deadline_stops_its_group_and_leaves_no_cargo(self):
        self.variant("slow")
        target = TIER1["gate_checks_binary"](self.tool, self.cache).parent / "target"
        step = self.build_step(0.5)
        _, err = step.communicate(timeout=120)
        self.assertEqual(step.returncode, -signal.SIGKILL, err)
        self.assertIn("land-gate: building tools/gate-checks passed its deadline; stopping the gate", err)
        self.assertFalse(TIER1["gate_checks_binary"](self.tool, self.cache).exists())
        self.assert_no_cargo_for(target)

    def test_killing_the_build_step_group_mid_build_leaves_no_cargo(self):
        self.variant("killed")
        target = TIER1["gate_checks_binary"](self.tool, self.cache).parent / "target"
        step = self.build_step(600)
        give_up = time.monotonic() + 120
        while not self.cargo_for(target) and time.monotonic() < give_up and step.poll() is None:
            time.sleep(0.05)
        self.assertTrue(self.cargo_for(target), "cargo never started")
        os.killpg(step.pid, signal.SIGKILL)
        step.wait(timeout=60)
        self.assert_no_cargo_for(target)
        step.communicate(timeout=120)
        self.assertFalse(TIER1["gate_checks_binary"](self.tool, self.cache).exists())

    def test_reuse_waits_for_the_build_lock_and_a_lock_wait_respects_the_deadline(self):
        import fcntl
        self.variant("shared")
        with contextlib.redirect_stdout(sys.stderr):
            TIER1["build_gate_checks"](self.tool, self.cache, 600)
        with open(self.cache / "build.lock", "a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            reuse = self.build_step(600)
            time.sleep(1)
            self.assertIsNone(reuse.poll())
            late = self.build_step(0.5)
            _, err = late.communicate(timeout=60)
            self.assertEqual(late.returncode, -signal.SIGKILL, err)
            self.assertIn("waited past its deadline for the build lock", err)
            self.assertIsNone(reuse.poll())
        reuse.communicate(timeout=60)
        self.assertEqual(reuse.returncode, 0)

    def test_a_build_holds_only_its_own_key(self):
        import fcntl
        self.variant("ready")
        with contextlib.redirect_stdout(sys.stderr):
            TIER1["build_gate_checks"](self.tool, self.cache, 600)
        ready = TIER1["gate_checks_binary"](self.tool, self.cache)
        self.variant("building")
        building = TIER1["gate_checks_binary"](self.tool, self.cache).parent
        building.mkdir()
        with open(building / "build.lock", "a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            late = self.build_step(0.5)
            _, err = late.communicate(timeout=60)
            self.assertEqual(late.returncode, -signal.SIGKILL, err)
            self.assertIn("waited past its deadline for the build lock", err)
            self.variant("ready")
            reuse = self.build_step(600)
            _, err = reuse.communicate(timeout=60)
            self.assertEqual(reuse.returncode, 0, err)
            self.assertTrue(ready.is_file())
