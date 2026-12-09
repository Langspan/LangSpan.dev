"""Planted-violation proofs for landed #1297 layout slices.

    python3 -I -B scripts/ratchets/test_planted_slices.py
"""
import os
import sys
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import Workspace, ratchets  # noqa: E402 imported after the sys.path insert above


class PlantedSliceViolations(unittest.TestCase):
    """Planted-violation proofs for the 7 landed #1297 layout slices."""

    def test_slice_time_planted_violations(self):
        ws = Workspace(self)
        ws.write(
            ratchets.NAMESPACES,
            "namespace\ttime\tutility\n"
            "role\ttime::clock\tfeature\n"
            "role\ttime::local_day\tfeature\n"
            "role\ttime::zone\tfeature\n"
            "namespace\ttext\tutility\n"
            "namespace\tfs\tinfrastructure\n"
            "namespace\tperson\tapplication\n"
            "role\tperson::today\tmodule\n",
        )
        ws.write("src/lib.rs", "mod time;\nmod text;\nmod fs;\nmod person;\n")
        ws.write(
            "src/time.rs",
            "pub(crate) mod clock;\nmod local_day;\nmod zone;\n"
            "pub(crate) use local_day::local_midnight_ms;\npub(crate) use zone::Zone;\n",
        )
        ws.write("src/time/clock.rs", "pub(crate) fn now() {}\n")
        ws.write("src/time/local_day.rs", "use super::zone::Zone;\n")
        ws.write("src/time/zone.rs", "use crate::time::clock::now;\n")
        ws.write("src/text.rs", "")
        ws.write("src/fs.rs", "")
        ws.write("src/person/mod.rs", "pub(crate) mod today;\n")
        ws.write("src/person/today.rs", "use crate::time::clock::now;\n")
        self.assertEqual(ws.check(), ([], []))

        cases = [
            (
                "src/time/clock.rs",
                "use super::local_day;\n",
                "src/time/clock.rs: module time::clock now depends on time::local_day, a new cycle edge",
            ),
            (
                "src/time/clock.rs",
                "use super::zone;\n",
                "src/time/clock.rs: module time::clock now depends on time::zone, a new cycle edge",
            ),
            (
                "src/time/clock.rs",
                "use crate::fs;\n",
                "src/time/clock.rs: module time::clock now depends on fs, a new outward (utility -> infrastructure) edge",
            ),
            (
                "src/time/clock.rs",
                "use crate::text;\n",
                "src/time/clock.rs: module time::clock now depends on text, a new same-layer (utility, no `allow time text` row) edge",
            ),
            (
                "src/time/clock.rs",
                "use crate::person::today;\n",
                "src/time/clock.rs: module time::clock now depends on person::today, a new cycle edge",
            ),
        ]
        for path, code, expected in cases:
            with self.subTest(code=code.strip()):
                ws.write(path, code)
                failures = ws.check()[0]
                self.assertTrue(any(expected in f for f in failures), failures)
                ws.write(path, "pub(crate) fn now() {}\n")
        self.assertEqual(ws.check(), ([], []))

    def test_slice_install_user_install_planted_violations(self):
        ws = Workspace(self)
        ws.write(
            ratchets.NAMESPACES,
            "namespace\tinstall\tinfrastructure\n"
            "role\tinstall::user_install\tmodule\n"
            "role\tinstall::service\tmodule\n"
            "namespace\tfs\tinfrastructure\n"
            "role\tfs::settings_file\tfeature\n"
            "namespace\tgit\tinfrastructure\n"
            "namespace\tdaemon\tinterface\n"
            "allow\tinstall\tfs::settings_file\n"
            "allow\tinstall::user_install\tfs\n"
            "allow\tinstall::user_install\tinstall\n"
            "allow\tinstall::service\tinstall::user_install\n",
        )
        ws.write("src/lib.rs", "mod install;\nmod fs;\nmod git;\nmod daemon;\n")
        ws.write("src/install.rs", "mod plan;\npub(crate) mod service;\npub(crate) mod user_install;\n")
        ws.write("src/install/plan.rs", "use crate::fs::settings_file;\n")
        ws.write("src/install/user_install.rs", "pub(crate) mod detect;\nuse crate::fs;\nuse crate::install::plan;\n")
        ws.write("src/install/user_install/detect.rs", "use super::plan;\n")
        ws.write("src/install/service.rs", "use super::user_install;\n")
        ws.write("src/fs.rs", "pub(crate) mod settings_file;\n")
        ws.write("src/fs/settings_file.rs", "")
        ws.write("src/git.rs", "")
        ws.write("src/daemon.rs", "")
        self.assertEqual(ws.check(), ([], []))

        cases = [
            (
                "src/install/user_install/detect.rs",
                "use super::plan;\n",
                "use super::super::service;\n",
                "src/install/user_install.rs: module install::user_install now depends on install::service, a new cycle edge",
            ),
            (
                "src/install/user_install/detect.rs",
                "use super::plan;\n",
                "use crate::fs::settings_file;\n",
                "src/install/user_install.rs: module install::user_install now depends on fs::settings_file, "
                "a new same-layer (infrastructure, no `allow install::user_install fs::settings_file` row) edge",
            ),
            (
                "src/install/user_install/detect.rs",
                "use super::plan;\n",
                "use crate::git;\n",
                "src/install/user_install.rs: module install::user_install now depends on git, "
                "a new same-layer (infrastructure, no `allow install::user_install git` row) edge",
            ),
            (
                "src/install/user_install/detect.rs",
                "use super::plan;\n",
                "use crate::daemon;\n",
                "src/install/user_install.rs: module install::user_install now depends on daemon, "
                "a new outward (infrastructure -> interface) edge",
            ),
            (
                "src/install/plan.rs",
                "use crate::fs::settings_file;\n",
                "use super::user_install;\n",
                "src/install.rs: module install now depends on install::user_install, a new cycle edge",
            ),
        ]
        for path, clean, planted, expected in cases:
            with self.subTest(path=path, planted=planted.strip()):
                ws.write(path, planted)
                failures = ws.check()[0]
                self.assertTrue(any(expected in f for f in failures), failures)
                ws.write(path, clean)
        self.assertEqual(ws.check(), ([], []))

    def test_slice_ipc_client_planted_violations(self):
        ws = Workspace(self)
        ws.write(
            ratchets.NAMESPACES,
            "namespace\tipc\tinfrastructure\n"
            "role\tipc::client\tmodule\n"
            "role\tipc::autostart\tmodule\n"
            "namespace\tfs\tinfrastructure\n"
            "role\tfs::settings_file\tfeature\n"
            "namespace\tgit\tinfrastructure\n"
            "namespace\tinstall\tinfrastructure\n"
            "namespace\tlanding\tapplication\n"
            "namespace\tdaemon\tinterface\n"
            "allow\tipc::client\tfs\n"
            "allow\tipc::autostart\tipc::client\n"
            "allow\tinstall\tfs::settings_file\n",
        )
        ws.write(
            "src/lib.rs",
            "mod ipc;\nmod fs;\nmod git;\nmod install;\nmod landing;\nmod daemon;\nuse ipc::client;\n",
        )
        ws.write("src/ipc/mod.rs", "pub(crate) mod autostart;\npub(crate) mod client;\n")
        ws.write("src/ipc/client.rs", "use crate::fs;\n")
        ws.write("src/ipc/autostart.rs", "use super::client;\n")
        ws.write("src/fs.rs", "pub(crate) mod settings_file;\n")
        ws.write("src/fs/settings_file.rs", "")
        ws.write("src/git.rs", "")
        ws.write("src/install.rs", "use crate::fs::settings_file;\n")
        ws.write("src/landing.rs", "use crate::client;\n")
        ws.write("src/daemon.rs", "")
        self.assertEqual(ws.check(), ([], []))

        cases = [
            (
                "src/ipc/client.rs",
                "use crate::fs;\n",
                "use super::autostart;\n",
                "src/ipc/client.rs: module ipc::client now depends on ipc::autostart, a new cycle edge",
            ),
            (
                "src/ipc/client.rs",
                "use crate::fs;\n",
                "use crate::fs::settings_file;\n",
                "src/ipc/client.rs: module ipc::client now depends on fs::settings_file, "
                "a new same-layer (infrastructure, no `allow ipc::client fs::settings_file` row) edge",
            ),
            (
                "src/git.rs",
                "",
                "use crate::client;\n",
                "src/git.rs: module git now depends on ipc::client, "
                "a new same-layer (infrastructure, no `allow git ipc::client` row) edge",
            ),
            (
                "src/ipc/client.rs",
                "use crate::fs;\n",
                "use crate::daemon;\n",
                "src/ipc/client.rs: module ipc::client now depends on daemon, "
                "a new outward (infrastructure -> interface) edge",
            ),
        ]
        for path, clean, planted, expected in cases:
            with self.subTest(path=path, planted=planted.strip()):
                ws.write(path, planted)
                failures = ws.check()[0]
                self.assertTrue(any(expected in f for f in failures), failures)
                ws.write(path, clean)
        self.assertEqual(ws.check(), ([], []))

    def test_slice_person_value_planted_violations(self):
        ws = Workspace(self)
        ws.write(
            ratchets.NAMESPACES,
            "namespace\tperson\tapplication\n"
            "role\tperson::today\tmodule\n"
            "role\tperson::report\tmodule\n"
            "role\tperson::value\tmodule\n"
            "namespace\tdispatch\tapplication\n"
            "namespace\tlanding\tapplication\n"
            "namespace\tdaemon\tinterface\n"
            "allow\tperson::value\tperson::today\n"
            "allow\tlanding\tperson::value\n",
        )
        ws.write(
            "src/lib.rs",
            "mod person;\nmod dispatch;\nmod landing;\nmod daemon;\nuse person::value;\n",
        )
        ws.write("src/person/mod.rs", "pub(crate) mod today;\npub(crate) mod report;\npub(crate) mod value;\n")
        ws.write("src/person/today.rs", "")
        ws.write("src/person/report.rs", "")
        ws.write("src/person/value/mod.rs", "mod history;\nuse super::today;\n")
        ws.write("src/person/value/history.rs", "")
        ws.write("src/dispatch.rs", "")
        ws.write("src/landing.rs", "use crate::value;\n")
        ws.write("src/daemon.rs", "")
        self.assertEqual(ws.check(), ([], []))

        cases = [
            (
                "src/person/value/history.rs",
                "",
                "use super::super::report;\n",
                "src/person/value/mod.rs: module person::value now depends on person::report, "
                "a new same-layer (application, no `allow person::value person::report` row) edge",
            ),
            (
                "src/person/today.rs",
                "",
                "use super::value;\n",
                "src/person/today.rs: module person::today now depends on person::value, a new cycle edge",
            ),
            (
                "src/dispatch.rs",
                "",
                "use crate::value;\n",
                "src/dispatch.rs: module dispatch now depends on person::value, "
                "a new same-layer (application, no `allow dispatch person::value` row) edge",
            ),
            (
                "src/person/value/history.rs",
                "",
                "use crate::daemon;\n",
                "src/person/value/mod.rs: module person::value now depends on daemon, "
                "a new outward (application -> interface) edge",
            ),
        ]
        for path, clean, planted, expected in cases:
            with self.subTest(path=path, planted=planted.strip()):
                ws.write(path, planted)
                failures = ws.check()[0]
                self.assertTrue(any(expected in f for f in failures), failures)
                ws.write(path, clean)
        self.assertEqual(ws.check(), ([], []))

    def test_slice_checks_planted_violations(self):
        ws = Workspace(self)
        ws.write(
            ratchets.NAMESPACES,
            "namespace\tchecks\tapplication\n"
            "role\tchecks::auto_check\tmodule\n"
            "role\tchecks::definitions\tmodule\n"
            "namespace\tintegrate\tapplication\n"
            "namespace\tbriefing\tapplication\n"
            "namespace\tdaemon\tinterface\n"
            "allow\tchecks\tchecks::definitions\n"
            "allow\tchecks::auto_check\tintegrate\n",
        )
        ws.write("src/lib.rs", "mod checks;\nmod integrate;\nmod briefing;\nmod daemon;\n")
        ws.write(
            "src/checks/mod.rs",
            "pub(crate) mod auto_check;\npub(crate) mod definitions;\npub use definitions::lines;\n",
        )
        ws.write("src/checks/auto_check.rs", "mod build_errors;\nmod timing;\nuse crate::integrate;\n")
        ws.write("src/checks/auto_check/build_errors.rs", "")
        ws.write("src/checks/auto_check/timing.rs", "")
        ws.write("src/checks/definitions.rs", "")
        ws.write("src/integrate.rs", "")
        ws.write("src/briefing.rs", "")
        ws.write("src/daemon.rs", "")
        self.assertEqual(ws.check(), ([], []))

        cases = [
            (
                "src/checks/auto_check/timing.rs",
                "",
                "use super::super::definitions;\n",
                "src/checks/auto_check.rs: module checks::auto_check now depends on checks::definitions, "
                "a new same-layer (application, no `allow checks::auto_check checks::definitions` row) edge",
            ),
            (
                "src/checks/auto_check/build_errors.rs",
                "",
                "use crate::briefing;\n",
                "src/checks/auto_check.rs: module checks::auto_check now depends on briefing, "
                "a new same-layer (application, no `allow checks::auto_check briefing` row) edge",
            ),
            (
                "src/checks/definitions.rs",
                "",
                "use crate::integrate;\n",
                "src/checks/definitions.rs: module checks::definitions now depends on integrate, "
                "a new same-layer (application, no `allow checks::definitions integrate` row) edge",
            ),
            (
                "src/integrate.rs",
                "",
                "use crate::checks::auto_check;\n",
                "src/integrate.rs: module integrate now depends on checks::auto_check, a new cycle edge",
            ),
            (
                "src/checks/auto_check/timing.rs",
                "",
                "use crate::daemon;\n",
                "src/checks/auto_check.rs: module checks::auto_check now depends on daemon, "
                "a new outward (application -> interface) edge",
            ),
        ]
        for path, clean, planted, expected in cases:
            with self.subTest(path=path, planted=planted.strip()):
                ws.write(path, planted)
                failures = ws.check()[0]
                self.assertTrue(any(expected in f for f in failures), failures)
                ws.write(path, clean)
        self.assertEqual(ws.check(), ([], []))

    def test_slice_work_mix_planted_violations(self):
        ws = Workspace(self)
        ws.write(
            ratchets.NAMESPACES,
            "namespace\twork_mix\tapplication\n"
            "role\twork_mix::issue_areas\tmodule\n"
            "role\twork_mix::policy\tmodule\n"
            "namespace\thook\tapplication\n"
            "namespace\tdispatch\tapplication\n"
            "namespace\tperson\tapplication\n"
            "role\tperson::value\tmodule\n"
            "namespace\tdaemon\tinterface\n"
            "allow\twork_mix::policy\twork_mix::issue_areas\n"
            "allow\thook\twork_mix::issue_areas\n"
            "allow\tdispatch\twork_mix::issue_areas\n"
            "allow\tdispatch\twork_mix::policy\n"
            "allow\tperson::value\twork_mix::issue_areas\n"
            "allow\tperson::value\twork_mix::policy\n",
        )
        ws.write("src/lib.rs", "mod work_mix;\nmod hook;\nmod dispatch;\nmod person;\nmod daemon;\n")
        ws.write("src/work_mix/mod.rs", "pub(crate) mod issue_areas;\npub(crate) mod policy;\n")
        ws.write("src/work_mix/issue_areas.rs", "")
        ws.write("src/work_mix/policy.rs", "use super::issue_areas;\n")
        ws.write("src/hook.rs", "use crate::work_mix::issue_areas;\n")
        ws.write("src/dispatch.rs", "use crate::work_mix::{issue_areas, policy};\n")
        ws.write("src/person/mod.rs", "pub(crate) mod value;\n")
        ws.write("src/person/value/mod.rs", "use crate::work_mix::{issue_areas, policy};\n")
        ws.write("src/daemon.rs", "")
        self.assertEqual(ws.check(), ([], []))

        cases = [
            (
                "src/work_mix/issue_areas.rs",
                "",
                "use super::policy;\n",
                "src/work_mix/issue_areas.rs: module work_mix::issue_areas now depends on work_mix::policy, a new cycle edge",
            ),
            (
                "src/work_mix/policy.rs",
                "use super::issue_areas;\n",
                "use crate::dispatch;\n",
                "src/work_mix/policy.rs: module work_mix::policy now depends on dispatch, a new cycle edge",
            ),
            (
                "src/hook.rs",
                "use crate::work_mix::issue_areas;\n",
                "use crate::work_mix::policy;\n",
                "src/hook.rs: module hook now depends on work_mix::policy, "
                "a new same-layer (application, no `allow hook work_mix::policy` row) edge",
            ),
            (
                "src/dispatch.rs",
                "use crate::work_mix::{issue_areas, policy};\n",
                "use crate::person::value;\n",
                "src/dispatch.rs: module dispatch now depends on person::value, "
                "a new same-layer (application, no `allow dispatch person::value` row) edge",
            ),
            (
                "src/work_mix/policy.rs",
                "use super::issue_areas;\n",
                "use crate::daemon;\n",
                "src/work_mix/policy.rs: module work_mix::policy now depends on daemon, "
                "a new outward (application -> interface) edge",
            ),
        ]
        for path, clean, planted, expected in cases:
            with self.subTest(path=path, planted=planted.strip()):
                ws.write(path, planted)
                failures = ws.check()[0]
                self.assertTrue(any(expected in f for f in failures), failures)
                ws.write(path, clean)
        self.assertEqual(ws.check(), ([], []))

    def test_slice_core_shared_operations_planted_violations(self):
        ws = Workspace(self)
        ws.write("src/lib.rs", "")
        ws.write("crates/langspan-core/Cargo.toml", '[package]\nname = "langspan-core"\n')
        ws.write(
            "crates/langspan-core/src/lib.rs",
            "mod messages;\nmod notices;\nmod sessions;\nmod shared;\n"
            "pub use notices::delivery::in_flight_delivered;\n",
        )
        ws.write("crates/langspan-core/src/shared.rs", "pub(crate) fn is_zero(v: &u32) -> bool { *v == 0 }\n")
        ws.write("crates/langspan-core/src/messages.rs", "pub(crate) mod reach;\n")
        ws.write("crates/langspan-core/src/messages/reach.rs", "pub(crate) fn owed_to() -> bool { true }\n")
        ws.write("crates/langspan-core/src/notices.rs", "pub(crate) mod delivery;\n")
        ws.write("crates/langspan-core/src/notices/delivery.rs", "pub fn in_flight_delivered() {}\n")
        ws.write("crates/langspan-core/src/sessions.rs", "pub(crate) mod activity;\n")
        ws.write("crates/langspan-core/src/sessions/activity.rs", "pub(crate) fn look() {}\n")
        ws.write("scripts/ratchets/baseline/crates/langspan-core/src/notices/delivery.rs.tsv", "pub\t1\n")
        ws.write(ratchets.STRING_ERRORS, "langspan-core\t0\n")
        ws.write(ratchets.STR_IDS, "langspan-core\t0\n")
        self.assertEqual(ws.check(), ([], []))

        cases = [
            (
                "crates/langspan-core/src/messages/reach.rs",
                "pub(crate) fn owed_to() -> bool { true }\n",
                'pub(crate) fn owed_to() { std::process::Command::new("git"); }\n',
                "crates/langspan-core/src/messages/reach.rs:1: direct git outside its owner",
            ),
            (
                "crates/langspan-core/src/notices/delivery.rs",
                "pub fn in_flight_delivered() {}\n",
                "pub fn in_flight_delivered() { rusqlite::Connection::open(p); }\n",
                "crates/langspan-core/src/notices/delivery.rs:1: direct sql outside its owner",
            ),
            (
                "crates/langspan-core/src/sessions/activity.rs",
                "pub(crate) fn look() {}\n",
                "pub(crate) fn look() { std::thread::sleep(d); }\n",
                "crates/langspan-core/src/sessions/activity.rs:1: sleep count 1 exceeds baseline 0",
            ),
            (
                "crates/langspan-core/src/messages/reach.rs",
                "pub(crate) fn owed_to() -> bool { true }\n",
                "pub fn leaked() {}\n",
                "crate langspan-core: 2 pub items, baseline 1, 1 more",
            ),
            (
                "crates/langspan-core/src/sessions/activity.rs",
                "pub(crate) fn look() {}\n",
                "pub(crate) fn look(session_id: &str) {}\n",
                "crate langspan-core: 1 signatures with a `&str` ID parameter, baseline 0",
            ),
        ]
        for path, clean, planted, expected in cases:
            with self.subTest(path=path, expected=expected):
                ws.write(path, planted)
                failures = ws.check()[0]
                self.assertTrue(any(expected in f for f in failures), failures)
                ws.write(path, clean)
        self.assertEqual(ws.check(), ([], []))


if __name__ == "__main__":
    unittest.main()
