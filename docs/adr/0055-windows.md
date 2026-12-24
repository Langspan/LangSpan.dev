# ADR 0055: Native Windows: a named-pipe transport and Win32 calls in one crate

**Status:** Removed, 24 December 2026. The slices that were built were never
released, and LangSpan runs on macOS and Linux, also under WSL. Kept as the
record of what was planned and built.

Before: planned, 29 November 2026
([issue #85](https://github.com/Langspan/LangSpan.dev/issues/85), roadmap I6).
Meets the condition [ADR 0025](0025-distribution-lifecycle-and-store-beyond-the-first-release.md)
set for Windows: a named-pipe transport design. The owner asked for Windows
in issue #85 and ran the first native build on 28 November 2026.

## Context

LangSpan runs on Linux and macOS only. Issue #85 records a native build on
Windows 11 Pro with the MSVC toolchain on 28 November 2026. In `langspan-core`,
541 tests passed and 4 failed, all on line endings, since fixed by
`.gitattributes`. `langspan-graph` passed all 41. The `langspan` crate
failed to compile with 80 errors, from five causes:

1. The coordinator listens on `daemon.sock`, a Unix socket in the owner-only
   state directory. It checks that the socket file belongs to the user with
   mode 0600, and that each accepted peer's effective user is its own
   ([ADR 0039](0039-caller-authority.md)).
2. Checks and child processes run in a process group, which is stopped as
   one.
3. Files and directories are created with mode 0600 and 0700, and existing
   ones are refused unless they are owner-only.
4. The monotonic clock (`langspan::time::clock`) uses `clock_gettime` through
   `rustix`, which promises to keep counting while the machine sleeps. Other
   platforms are a compile error.
5. The process probe reads `/proc` on Linux and a process listing on macOS.

Every crate sets `unsafe_code = "forbid"`. On Unix, `rustix` wraps the system
calls above as safe functions. Their Windows equivalents are Win32 calls
without a safe wrapper in the standard library.

## Decision

**Windows becomes a supported platform in five slices, each landed and
tested on its own.** The protocol, the store and the hooks stay the same on
every platform. Only the adapters change.

### The transport: a named pipe per state directory

- **Name.** The pipe is `\\.\pipe\langspan-SID-DIGEST`. `SID` is the current
  user's security identifier, and `DIGEST` is the first 16 hex digits of the
  SHA-256 of the canonical state-directory path. Every participant in one
  coordination domain derives the same name, so no file has to announce it.
- **Owner-only security descriptor.** The coordinator creates the pipe with a
  protected DACL that grants access to the current user only. Another user's
  process can't open it.
- **No squatting.** The first instance is created with
  `FILE_FLAG_FIRST_PIPE_INSTANCE`. If another process already holds the name,
  the coordinator refuses to start and says the name is taken. It doesn't
  name the holder's process ID, as first planned: reading that means
  connecting to the holder, which sends a request to a process it doesn't
  trust (changed with slice (c)).
- **Both ends check the other's user.** The coordinator reads each client's
  process ID with `GetNamedPipeClientProcessId` and refuses a client whose
  token user isn't its own, as `peer_is_owner` does on Unix. The client reads
  the server's process ID with `GetNamedPipeServerProcessId` and refuses a
  server run by another user. Pipe names are visible to every user, so this
  check is what stops a pipe that another user created first.
- **Local only.** `PIPE_REJECT_REMOTE_CLIENTS` refuses connections over the
  network.
- **Same frames.** The pipe is in byte mode and carries the same
  newline-terminated JSON frames of at most 64 KiB. The protocol version
  doesn't change, and every request keeps its deadline.
- **Failure mode.** A pipe that can't be created, opened or checked is
  reported as an unavailable coordinator. A safety control that relies on it
  denies, as it does when the socket is missing.

### Win32 calls in one small crate

A workspace crate, `langspan-windows`, holds every Win32 call. It depends on
`windows-sys`, Microsoft's raw bindings, and on `tokio`, whose
`NamedPipeServer` is the pipe's server end, so the coordinator serves it as it
serves the socket (added with slice (c); `tokio` was already a dependency of
`langspan`). It is empty on other platforms.
`langspan` depends on it only on Windows. The `langspan`, `langspan-core` and
`langspan-graph` crates keep `unsafe_code = "forbid"`.

- Its API is a few safe functions. No raw pointer or handle leaves the crate.
- Each `unsafe` block is one documented Win32 call with a `SAFETY` comment,
  enforced by `clippy::undocumented_unsafe_blocks`.
- Its tests are real. They create pipes, files and directories, read their
  security descriptors back, and start child processes.

**Amended 4 December 2026.** Place a `// SAFETY:` comment directly before each
unsafe block and explain why the Win32 call is sound. Include the Windows target
in `cargo deny` whenever `Cargo.lock` or `deny.toml` changes and in the daily
policy run. Revisit if a raw Win32 call escapes this crate or the policy run
misses a Windows dependency.
[ADR 0064](0064-block-code-comments-in-favor-of-checks.md)
[ADR 0061](0061-land-gate-matches-ci-full-lane.md)

### The other four causes

- **Clock.** `QueryInterruptTime` counts since boot and includes sleep and
  hibernation. `QueryUnbiasedInterruptTime` excludes sleep, so LangSpan
  doesn't use it.
- **Owner-only files.** A file or directory is created with a security
  descriptor owned by the current user, whose protected DACL grants access
  to that user and SYSTEM only. An existing path with an inherited entry, an
  unprotected DACL or a grant to any other account is refused, as mode bits
  open to group or others are on Unix.
- **Process control.** A job object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
  takes the place of a process group. Stopping a check terminates its job.
- **Process probe.** A process is identified by its ID and creation time.
  A reused ID has a different creation time, so the probe reports the old
  process as exited. A probe that fails answers `Unknown`, never `Exited`.

### Paths

Repository-relative paths are stored with `/` on every platform. The edge
converts `\` and refuses a path that names a drive, a UNC share or an
alternate data stream inside a repository. Canonical workspace roots drop the
`\\?\` prefix that `std::fs::canonicalize` adds. NTFS names are
case-insensitive by default, so on Windows two paths that differ only in
ASCII case are one admission key. A directory with per-directory case
sensitivity turned on isn't detected; that gap is recorded in the threat
model.

### Slices

1. **(a)** The `langspan-windows` crate, the clock and the owner-only file
   helpers. Branch `feat/windows-clock-fs` (PR #586, closed unmerged when
   work moved to one shared checkout) is the starting point.
2. **(b)** Process control with job objects, and the process probe.
3. **(c)** The named-pipe transport, with its threat-model entry.
4. **(d)** CI on `windows-latest`: `langspan-core` and `langspan-graph` first,
   then the whole workspace. `cargo deny` adds the Windows target in the same
   change.
5. **(e)** A real Windows run with Claude Code: two sessions see each
   other's admissions through the pipe, and a process of another user can't
   connect. The evidence goes under `docs/evidence/`.

## Consequences

- Windows isn't a release target until slice (d) passes. A Windows archive
  is a `.zip`, added to the release workflow, `SHA256SUMS` and the npm
  launcher with slice (e). `install.sh` stays for macOS and Linux.
- LangSpan's code is `unsafe`-free except for `langspan-windows`. A review of
  `unsafe` reads one crate, and the threat model says so.
- `cargo deny` checks `windows-sys` and the other Windows-only crates since
  slice (d) added `x86_64-pc-windows-msvc` to its targets.
- The pipe name shows the user's SID and a digest of the state directory to
  other local users. Neither is a credential.

## Alternatives considered

- **AF_UNIX sockets on Windows 10 1803 and later.** The socket file can carry
  an ACL, but Windows doesn't report a peer's user on a Unix socket, so the
  coordinator couldn't check each peer as ADR 0039 requires. `tokio` doesn't
  support them on Windows either.
- **A loopback TCP port.** Any local user can connect to it, and the
  coordinator learns nothing about the peer. A token file would add a
  credential to protect.
- **WSL only.** It works today with the Linux build, but doesn't coordinate
  native Windows hosts, whose hooks run outside WSL.
