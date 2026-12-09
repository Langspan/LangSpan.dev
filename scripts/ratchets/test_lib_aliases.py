"""Unit tests of the src/lib.rs compatibility alias allowlist ratchet.

    python3 -I -B scripts/ratchets/test_lib_aliases.py
"""
import os
import sys
import unittest

_HERE = os.path.dirname(os.path.abspath(__file__))
if _HERE not in sys.path:
    sys.path.insert(0, _HERE)
from ratchet_testlib import Workspace, ratchets  # noqa: E402 imported after the sys.path insert above


class LibAliases(unittest.TestCase):
    def setUp(self):
        self.ws = Workspace(self)
        self.ws.write("src/a.rs", "")
        self.ws.write("src/b.rs", "pub(crate) mod inner;\n")
        self.ws.write("src/b/inner.rs", "")

    def test_new_pub_or_private_alias_in_lib_rs_fails(self):
        self.ws.write(ratchets.LIB_ALIASES, "use b::inner;\tsrc/frozen.rs\n")
        self.ws.write("src/lib.rs", "mod a;\nmod b;\nuse b::inner;\n")
        self.ws.write("src/a.rs", "use crate::inner;\n")
        self.assertEqual(self.ws.check(), ([], []))

        self.ws.write("src/lib.rs", "mod a;\nmod b;\nuse b::inner;\npub use b::inner as extra;\n")
        self.ws.write("src/a.rs", "use crate::{extra, inner};\n")
        failures = self.ws.check()[0]
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("src/lib.rs:4:", failures[0])
        self.assertIn("import the real path crate::<owner>::<module>; lib.rs re-exports no compatibility aliases", failures[0])

    def test_widening_allowlisted_alias_to_pub_use_fails(self):
        self.ws.write(ratchets.LIB_ALIASES, "use b::inner;\tsrc/frozen.rs\n")
        self.ws.write("src/lib.rs", "mod a;\nmod b;\npub use b::inner;\n")
        self.ws.write("src/a.rs", "use crate::inner;\n")
        failures = self.ws.check()[0]
        self.assertEqual(len(failures), 2, failures)
        self.assertIn("compatibility alias `pub use b::inner;` is disallowed", failures[0])
        self.assertIn("allowlisted alias `use b::inner;` is no longer in src/lib.rs", failures[1])

    def test_allowlist_is_shrink_only_and_rejects_pub_rows(self):
        self.ws.write(ratchets.LIB_ALIASES, "use b::inner;\tsrc/frozen.rs\n")
        self.ws.write("src/lib.rs", "mod a;\nmod b;\n")
        failures = self.ws.check()[0]
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("remove its row from the shrink-only allowlist", failures[0])

        self.ws.write(ratchets.LIB_ALIASES, "pub use b::inner;\tsrc/frozen.rs\n")
        with self.assertRaises(ratchets.RatchetError):
            self.ws.check()


if __name__ == "__main__":
    unittest.main()
