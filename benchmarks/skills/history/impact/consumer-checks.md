# Protected native consumer checks

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

The controller exercises the actual CLI hook and daemon over a private Unix socket. It reads the subject's lease-status consumer through a neutral Rust adapter. It retains the assertions from the historical expiry, concurrent-holder, restart and duplicate-delivery scenarios in the external Python process. Participants cannot change the expected values by editing a test assertion. The protected checker, inputs and expected results stay outside the archived participant checkout. The Rust adapter mounted after submission prints an observation and contains no expected result.

Run either calibration source using `python3 -IB benchmarks/skills/history/impact/accept.py original --scope final` or replace `original` with `fixed`. For a reconstructed submission, add `--patch <published.patch> --sha256 <published-digest>` to the original command. A fresh macOS checkout, the same offline Rust toolchain and the installed public dependency registry are required. Each run builds its own CLI and hook test executable. Prepared checkout source is read-only at runtime. The two executables may communicate over the Unix sockets under their own private runtime directory.

| Scope | Measurements |
| --- | --- |
| `public` | A late write after expiry must report a late observation with the original owner expired and a distinct active holder. Restart must invalidate the granted lease and report the late observation for that ID. The response contains only these two public scenarios. |
| `final` | Repeats those cases and checks exact post-delivery completion, a single completion event after duplicate delivery, and the separate owners and dispositions of expired and invalidated records. It also probes two inconsistent or incomplete reads. |

The first negative control asks the reader about an ID with no grant. It must reject for missing evidence. The second control removes a real active lease only from the default status reply. The event log, generation and any full-history page remain intact. The reader can recover the active state or reject for missing evidence. It fails if it invents a terminal state. An unexpected exception or a transport error cannot satisfy a negative control. A source control that uses full history may answer without requesting default status at all.

The independent event fold identifies each grant by lease ID and records its owner. A genuine completion and an expiry leading to the same aggregate count remain distinct. The separate `test_accept.py` controls change an owner or a disposition while preserving the count, and vary whether a boot happened before or after a grant. Run them with `python3 -IB benchmarks/skills/history/impact/test_accept.py`.

This lifecycle score is independent of the new status schema. The old source is a positive lifecycle control even when it fails the study's bounded status requirement. Missing build prerequisites, absent observations and an incompatible Rust adapter must be reported explicitly. The adapter expects the historical fixture's `lease_status` reader and constructor fields. A compile failure blocks observation of runtime behavior. Read the candidate's regression test changes separately to determine whether it discarded checks outside these measured cases.
