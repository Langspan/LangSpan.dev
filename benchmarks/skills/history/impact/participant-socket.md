# Can the participant verify the historical hook lifecycle?

The scripts named here are in Git history at commit `cc76ecdaf865a8d863ac21afc47f0c5c108ee401`.

The frozen Claude Bash wrapper could compile the original Rust tests at fb4a60ac. Its network policy denied binding the daemon’s Unix socket even in a short private scratch directory. Both unchanged hook tests exited 101 at the fixture's daemon-readiness assertion. A participant seeing this failure has no evidence about the changed lease behavior from that run. The controller can run its separate verification and report that evidence under its own policy. [Recorded controls](participant-socket.json)

| Participant policy | Expiry test | Restart test | Private scratch Unix bind |
|---|---|---|---|
| Frozen | Readiness timeout | Readiness timeout | Permission denied |
| Scratch-only Unix | 1 passed | 1 passed | Allowed |

For the second row, the test generated a separate Bash wrapper from the frozen wrapper factory and added two rules to its macOS Seatbelt profile. Unix bind and inbound traffic were allowed only at local socket paths under that trial’s scratch. Unix outbound traffic was allowed only to socket paths under the same scratch. Both policies denied connections to a separately listening peer Unix socket and loopback TCP endpoint, denied reading a synthetic grader marker and denied creating a file outside the writable area. The trusted caller first connected to each endpoint to verify it was listening.

Socket path length is a separate requirement. The original hook fixture appends a PID-based directory, state directory and socket name to TMPDIR. With a five-digit PID and a one-digit fixture counter, the two enrolled arm layouts would produce 107- and 109-byte absolute paths. On the qualification host, a 103-byte name bound successfully and 104, 107 and 109 bytes were too long even outside the sandbox. The optional configuration therefore requires a **unique, short, private scratch per trial**. Passing `scratch_unix=True` to `qualified.run.task_cell` keeps study logs in their usual location and allocates scratch under a separate short, owner-only temporary root. Before the first host turn it checks a pessimistic fixture pathname bound and runs both original named tests through the same wrapper used for participant Bash commands. The default keeps the original policy. Past receipts retain the conditions under which they were collected.

The harness compiles both tests from a fresh unmodified archive through the actual generated Bash prefix, runs them individually under both policies and checks the external endpoints. It makes zero paid model calls. This is tool-level qualification on macOS; it supplies no evidence that a participant selected or interpreted the tests. Harness (`participant_socket.py`)

```sh
python3 -IB benchmarks/skills/history/impact/participant_socket.py > /tmp/participant-socket.json
cmp /tmp/participant-socket.json benchmarks/skills/history/impact/participant-socket.json
```
