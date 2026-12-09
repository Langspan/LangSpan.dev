"""Unit tests of the wall-clock, stdout, stderr JSON and network ratchets.

    python3 -I -B scripts/ratchets/test_io_and_clock.py
"""
import os
import sys
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import Workspace, ratchets  # noqa: E402 imported after the sys.path insert above


class WallClockRatchet(unittest.TestCase):
    def test_system_time_now_banned_outside_owner_and_shrink_only(self):
        ws = Workspace(self)
        ws.write("src/store.rs", "fn wall() { let _ = std::time::SystemTime::now(); }\n")
        ws.write("src/a.rs", "fn deadline() {\n    let _ = SystemTime::now();\n}\n")
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/a.rs:2", failures[0])
        self.assertIn("crate::time::clock::now_ms", failures[0])
        ws.write(ratchets.WALL_CLOCK, "src/a.rs\t1\n")
        self.assertEqual(ws.check(), ([], []))
        ws.write("src/a.rs", "#[cfg(test)]\nmod tests { fn t() { let _ = SystemTime::now(); } }\n")
        failures, improvements = ws.check()
        self.assertEqual(failures, [])
        self.assertEqual(len(improvements), 1, improvements)
        self.assertIn(ratchets.WALL_CLOCK, improvements[0])
        self.assertIn("src/a.rs", improvements[0])

    def test_wall_clock_lower_count_prints_improved_and_tightens(self):
        import contextlib
        import io

        ws = Workspace(self)
        ws.write("src/a.rs", "fn d() { let _ = SystemTime::now(); }\n")
        ws.write("src/b.rs", "fn clean() {}\n")
        ws.write(ratchets.WALL_CLOCK, "# wall clock\nsrc/a.rs\t2\nsrc/b.rs\t1\n")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = ratchets.main(["ratchets.py", "--check", ws.root])
        self.assertEqual(code, 0, out.getvalue())
        self.assertIn("improved: ", out.getvalue())
        self.assertIn("src/a.rs", out.getvalue())
        self.assertIn("src/b.rs", out.getvalue())

        ws.write("src/a.rs", "fn d() { let _ = (SystemTime::now(), SystemTime::now(), SystemTime::now()); }\n")
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(ratchets.main(["ratchets.py", "--check", ws.root]), 1)
        ws.tighten(ratchets.WALL_CLOCK)
        with open(os.path.join(ws.root, ratchets.WALL_CLOCK), encoding="utf-8") as f:
            self.assertEqual(f.read(), "# wall clock\nsrc/a.rs\t2\n")

        ws.write("src/a.rs", "fn d() { let _ = SystemTime::now(); }\n")
        ws.tighten(ratchets.WALL_CLOCK)
        with open(os.path.join(ws.root, ratchets.WALL_CLOCK), encoding="utf-8") as f:
            self.assertEqual(f.read(), "# wall clock\nsrc/a.rs\t1\n")
        self.assertEqual(ws.check(), ([], []))


class StdoutRatchet(unittest.TestCase):
    def test_stdout_banned_outside_cli_while_eprintln_allowed(self):
        ws = Workspace(self)
        ws.write("src/cli.rs", "mod render;\n")
        ws.write("src/cli/render.rs", 'fn ok() { println!("json"); }\n')
        ws.write("src/a.rs", 'fn log() {\n    eprintln!("stderr");\n    println!("oops");\n}\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/a.rs:3", failures[0])
        self.assertIn("log_json", failures[0])
        ws.write(ratchets.STDOUT_ALLOWLIST, "src/a.rs\t1\n")
        self.assertEqual(ws.check(), ([], []))
        ws.write("src/a.rs", 'fn log() { eprintln!("stderr"); }\n')
        failures, improvements = ws.check()
        self.assertEqual(failures, [])
        self.assertEqual(len(improvements), 1, improvements)
        self.assertIn(ratchets.STDOUT_ALLOWLIST, improvements[0])
        self.assertIn("src/a.rs", improvements[0])

    def test_stdout_lower_count_prints_improved_and_tightens(self):
        import contextlib
        import io

        ws = Workspace(self)
        ws.write("src/a.rs", 'fn log() { println!("one"); }\n')
        ws.write("src/b.rs", 'fn ok() { eprintln!("err"); }\n')
        ws.write(ratchets.STDOUT_ALLOWLIST, "src/a.rs\t2\nsrc/b.rs\t1\n")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = ratchets.main(["ratchets.py", "--check", ws.root])
        self.assertEqual(code, 0, out.getvalue())
        self.assertIn("improved: ", out.getvalue())
        self.assertIn("src/a.rs", out.getvalue())
        self.assertIn("src/b.rs", out.getvalue())

        ws.tighten(ratchets.STDOUT_ALLOWLIST)
        with open(os.path.join(ws.root, ratchets.STDOUT_ALLOWLIST), encoding="utf-8") as f:
            self.assertEqual(f.read(), "src/a.rs\t1\n")
        self.assertEqual(ws.check(), ([], []))

        ws.write("src/a.rs", 'fn log() { println!("one"); println!("two"); }\n')
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(ratchets.main(["ratchets.py", "--check", ws.root]), 1)
        ws.tighten(ratchets.STDOUT_ALLOWLIST)
        with open(os.path.join(ws.root, ratchets.STDOUT_ALLOWLIST), encoding="utf-8") as f:
            self.assertEqual(f.read(), "src/a.rs\t1\n")


class StderrJsonRatchet(unittest.TestCase):
    def test_eprintln_of_a_json_value_is_banned_in_every_crate(self):
        ws = Workspace(self)
        ws.write("src/a.rs", 'fn log() {\n    eprintln!("{}", json!({"level": "warn"}));\n}\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/a.rs:2", failures[0])
        self.assertIn("log_json", failures[0])
        planted = {
            "src/a.rs": 'fn log(v: &Value) {\n    eprintln!(\n        "{}",\n        serde_json::json!({"event": "x"})\n    );\n}\n',
            "src/b.rs": 'fn log(v: &Value) {\n    eprint!("{}\\n", serde_json::to_string(v).unwrap());\n}\n',
            "crates/core/src/lib.rs": 'fn log() {\n    writeln!(std::io::stderr(), "{}", json!({"a": 1})).ok();\n}\n',
            "src/c.rs": 'fn log(e: E) {\n    eprintln!("{}: {}", e.kind(), json!({"a": 1}));\n}\n',
        }
        for path, text in planted.items():
            with self.subTest(path=path):
                ws = Workspace(self)
                ws.write(path, text)
                failures, _ = ws.check()
                self.assertEqual(len(failures), 1, failures)
                self.assertIn(f"{path}:2", failures[0])
        ws = Workspace(self)
        ws.write("src/a.rs", 'fn f(r: R) {\n    match r {\n        Err(e) => eprintln!("could not send: {e}"),\n'
                 '        Ok(v) => send(json!({"v": v})),\n    }\n}\n'
                 '#[cfg(test)]\nmod tests { fn t() { eprintln!("{}", json!({})); } }\n')
        self.assertEqual(ws.check(), ([], []))

    def test_json_reaching_stderr_another_way_is_banned_in_a_file_without_the_helper(self):
        planted = {
            "binding": ('fn log() {\n    let line = json!({"level": "info"});\n    eprintln!("{line}");\n}\n', 3),
            "match binding": ('fn log(r: R) {\n    let line = match r {\n        Ok(_) => serde_json::json!({"a": 1}),\n'
                              '        Err(_) => serde_json::json!({"b": 2}),\n    };\n    eprintln!("{}", line);\n}\n', 6),
            "typed parameter": ('fn log(value: serde_json::Value) {\n    eprintln!("{value}");\n}\n', 2),
            "raw literal": ('fn log() {\n    eprintln!(r#"{{"level":"error","event":"x"}}"#);\n}\n', 2),
            "escaped literal": ('fn log() {\n    eprint!("{{\\"level\\":\\"warn\\"}}\\n");\n}\n', 2),
            "stderr binding": ('fn log() {\n    let mut e = std::io::stderr();\n    writeln!(e, "{}", json!({"a": 1})).ok();\n}\n', 3),
            "locked binding": ('fn log() {\n    let mut err = io::stderr().lock();\n'
                               '    let _ = write!(err, "{}\\n", serde_json::json!({"a": 1}));\n}\n', 3),
            "write_all": ('fn log(v: &V) -> R {\n    std::io::stderr().write_all(serde_json::to_string(v)?.as_bytes())?;\n'
                          '    Ok(())\n}\n', 2),
            "write_all on a binding": ('fn log(v: &V) -> R {\n    let mut out = stderr().lock();\n'
                                       '    out.write_all(&serde_json::to_vec(v)?)?;\n    Ok(())\n}\n', 3),
            "imported to_string": ('use serde_json::to_string;\nfn log(v: &V) -> R {\n    eprintln!("{}", to_string(v)?);\n'
                                   '    Ok(())\n}\n', 3),
            "nested parentheses": ('fn log(a: A) {\n    eprintln!("{} {}", f(g(h(1))), wrap(inner(json!({"a": 1}))));\n}\n', 2),
        }
        for name, (text, line) in planted.items():
            with self.subTest(name):
                ws = Workspace(self)
                ws.write("src/a.rs", text)
                failures, _ = ws.check()
                self.assertEqual(len(failures), 1, failures)
                self.assertIn(f"src/a.rs:{line}:", failures[0])
                self.assertIn("log_json", failures[0])
        ws = Workspace(self)
        ws.write("src/a.rs", 'fn parse(s: &str) -> R {\n    match serde_json::from_str::<V>(s) {\n'
                 '        Err(error) => eprintln!("could not parse: {error}"),\n        Ok(_) => {}\n    }\n'
                 '    let error: serde_json::Error = make();\n    eprintln!("{error}");\n'
                 '    eprintln!("{}", serde_json::from_str::<V>(s).unwrap_err());\n'
                 '    std::io::stderr().write_all(format!("{s} ").as_bytes())?;\n'
                 '    let record = json!({"a": 1});\n    send(record);\n    eprintln!("sent {}", s);\n    Ok(())\n}\n')
        self.assertEqual(ws.check(), ([], []))

    def assert_each_flagged(self, planted):
        for name, (text, line) in planted.items():
            with self.subTest(name):
                ws = Workspace(self)
                ws.write("src/a.rs", text)
                failures, _ = ws.check()
                self.assertEqual(len(failures), 1, failures)
                self.assertIn(f"src/a.rs:{line}:", failures[0])
                self.assertIn("log_json", failures[0])

    def assert_none_flagged(self, planted):
        for name, text in planted.items():
            with self.subTest(name):
                ws = Workspace(self)
                ws.write("src/a.rs", text)
                self.assertEqual(ws.check(), ([], []))

    def test_a_fully_qualified_write_to_a_stderr_handle_is_banned(self):
        self.assert_each_flagged({
            "std::io::Write::write_all": (
                'fn log(v: &V) -> R {\n'
                '    std::io::Write::write_all(&mut std::io::stderr(), serde_json::to_string(v)?.as_bytes())?;\n'
                '    Ok(())\n}\n', 2),
            "Write::write_all on a handle": (
                'fn log(v: &V) -> R {\n    let mut handle = std::io::stderr().lock();\n'
                '    Write::write_all(&mut handle, &serde_json::to_vec(v)?)?;\n    Ok(())\n}\n', 3),
            "io::Write::write_all on a lock": (
                'fn log() {\n    let _ = io::Write::write_all(\n        &mut io::stderr().lock(),\n'
                '        json!({"a": 1}).to_string().as_bytes(),\n    );\n}\n', 2),
        })
        self.assert_none_flagged({
            "plain text, as in src/cli/hook.rs": (
                'fn wake(watched: W) {\n    let _ = std::io::Write::write_all(\n'
                '        &mut std::io::stderr().lock(),\n        watched.stderr.as_bytes(),\n    );\n}\n'),
            "JSON to a file": (
                'fn save(p: &P, v: &V) -> R {\n    let mut file = File::create(p)?;\n'
                '    Write::write_all(&mut file, &serde_json::to_vec(v)?)?;\n    Ok(())\n}\n'),
        })

    def test_renamed_and_glob_imports_and_two_step_bindings_are_caught(self):
        self.assert_each_flagged({
            "renamed import": (
                'use serde_json::to_string as ser;\nfn log(v: &V) -> R {\n    eprintln!("{}", ser(v)?);\n'
                '    Ok(())\n}\n', 3),
            "renamed in a group": (
                'use serde_json::{to_vec as bytes, Value};\nfn log(v: &V) -> R {\n'
                '    std::io::stderr().write_all(&bytes(v)?)?;\n    Ok(())\n}\n', 3),
            "glob import": (
                'use serde_json::*;\nfn log(v: &V) -> R {\n    eprintln!("{}", to_string(v)?);\n    Ok(())\n}\n', 3),
            "glob-imported Value": ('use serde_json::*;\nfn log(v: Value) {\n    eprintln!("{v}");\n}\n', 3),
            "two-step binding": (
                'fn log() {\n    let v = json!({"a": 1});\n    let s = v.to_string();\n    eprintln!("{s}");\n}\n', 4),
            "two-step binding through format!": (
                'fn log() {\n    let v = json!({"a": 1});\n    let s = format!("{v}");\n'
                '    eprintln!("{}", s);\n}\n', 4),
        })
        self.assert_none_flagged({
            "renamed import from another crate": (
                'use crate::text::to_string as ser;\nfn log(v: &V) {\n    eprintln!("{}", ser(v));\n}\n'),
            "renamed serde_json parser": (
                'use serde_json::from_str as parse;\nfn log(s: &str) {\n'
                '    eprintln!("{:?}", parse::<V>(s).err());\n}\n'),
            "a number read from a JSON value": (
                'fn log() {\n    let v = json!({"a": 1});\n    let n = v.as_object().map(|o| o.len());\n'
                '    eprintln!("{n:?}");\n}\n'),
        })

    def test_a_crate_or_module_alias_of_serde_json_is_followed(self):
        self.assert_each_flagged({
            "use serde_json as sj, sj::to_string": (
                'use serde_json as sj;\nfn log(v: &V) -> R {\n    eprintln!("{}", sj::to_string(v)?);\n'
                '    Ok(())\n}\n', 3),
            "use serde_json as sj, &sj::Value": (
                'use serde_json as sj;\nfn log(v: &sj::Value) {\n    eprintln!("{v}");\n}\n', 3),
            "use serde_json::{self as sj}": (
                'use serde_json::{self as sj};\nfn log(v: &V) -> R {\n'
                '    std::io::stderr().write_all(&sj::to_vec(v)?)?;\n    Ok(())\n}\n', 3),
            "use serde_json::value, value::Value": (
                'use serde_json::value;\nfn log(v: value::Value) {\n    eprintln!("{v}");\n}\n', 3),
            "use serde_json::value, value::to_value": (
                'use serde_json::value;\nfn log(v: &V) -> R {\n    eprintln!("{}", value::to_value(v)?);\n'
                '    Ok(())\n}\n', 3),
        })
        self.assert_none_flagged({
            "use toml as sj": (
                'use toml as sj;\nfn log(v: &V) -> R {\n    eprintln!("{}", sj::to_string(v)?);\n    Ok(())\n}\n'),
        })

    def test_json_names_are_scoped_to_their_function_and_value_to_serde_json(self):
        self.assert_none_flagged({
            "a name reused in another function": (
                'fn a() {\n    let value = json!({"a": 1});\n    send(value);\n}\n'
                'fn b(value: &str) {\n    eprintln!("{}", value);\n}\n'),
            "Value from another crate beside a renamed serde_json Value": (
                'use serde_json::{to_vec, Value as Json};\nuse toml::Value;\n'
                'fn f(value: Value) {\n    eprintln!("{value}");\n}\n'),
            "Value from another crate in another module": (
                'mod a {\n    use serde_json::Value;\n    fn f(v: Value) -> V {\n        v\n    }\n}\n'
                'mod b {\n    use toml::Value;\n    fn g(value: Value) {\n        eprintln!("{value}");\n    }\n}\n'),
        })
        self.assert_each_flagged({
            "a renamed serde_json Value": (
                'use serde_json::{to_vec, Value as Json};\nfn f(value: Json) {\n    eprintln!("{value}");\n}\n', 3),
            "serde_json Value in this module": (
                'mod a {\n    use toml::Value;\n    fn f(v: Value) -> V {\n        v\n    }\n}\n'
                'mod b {\n    use serde_json::Value;\n    fn g(value: Value) {\n        eprintln!("{value}");\n    }\n}\n',
                10),
            "a binding in the same function": (
                'fn a(value: &str) {\n    send(value);\n}\n'
                'fn b() {\n    let value = json!({"a": 1});\n    eprintln!("{}", value);\n}\n', 6),
            "a serde_json Value field": (
                'struct S {\n    line: serde_json::Value,\n}\nimpl S {\n    fn log(&self) {\n'
                '        eprintln!("{}", self.line);\n    }\n}\n', 6),
        })

    def test_raw_eprintln_is_banned_in_a_file_that_logs_json_through_the_helper(self):
        ws = Workspace(self)
        ws.write("src/b.rs", 'fn ask() {\n    eprintln!("Enter y to apply.");\n}\n')
        ws.write("src/a.rs", 'fn log(line: Value) {\n    log_json(&json!({"event": "x"}));\n'
                 '    eprintln!("{line}");\n}\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/a.rs:3", failures[0])
        self.assertIn("log_text", failures[0])
        ws.write("src/a.rs", 'fn log(out: &mut W) {\n    write_json_line(out, &json!({"event": "x"}));\n'
                 '    eprint!("plain");\n}\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/a.rs:3", failures[0])
        ws.write("src/a.rs", 'fn log(line: Value) {\n    log_json(&json!({"event": "x"}));\n'
                 '    log_text("for a person");\n}\n')
        self.assertEqual(ws.check(), ([], []))
        ws.write("src/a.rs", 'fn log() {\n    crate::log_line(&json!({"event": "x"}));\n'
                 '    eprintln!("for a person");\n}\n')
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/a.rs:3", failures[0])


class NetworkRatchet(unittest.TestCase):
    def test_network_sockets_banned_outside_documented_loopback_servers(self):
        ws = Workspace(self)
        ws.write("src/dashboard.rs", "fn serve() { let _ = TcpListener::bind(addr); }\n")
        ws.write("src/daemon.rs", "mod websocket;\n")
        ws.write("src/daemon/websocket.rs", "fn serve() { let _ = TcpListener::bind(addr); }\n")
        self.assertEqual(ws.check(), ([], []))
        ws.write("src/a.rs", "fn bad() {\n    let _ = UdpSocket::bind(addr);\n}\n")
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/a.rs:2", failures[0])
        self.assertIn("no telemetry or undocumented network calls", failures[0])
        ws.write("src/a.rs", "fn bad() {\n    let _ = TcpListener::bind(addr);\n}\n")
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("documented loopback servers", failures[0])
        ws.write("src/a.rs", "")
        ws.write("src/dashboard.rs", "fn leak() {\n    let _ = TcpStream::connect(addr);\n}\n")
        failures, _ = ws.check()
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/dashboard.rs:2", failures[0])


if __name__ == "__main__":
    unittest.main()
