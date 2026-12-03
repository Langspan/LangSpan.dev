# Who can turn on Codex worker commits?

[Issue #981](https://github.com/Langspan/LangSpan.dev/issues/981) requires the
owner to control unattended commits for one registered linked worktree and one
exact local branch ([ADR 0062](../../adr/0062-codex-worker-commit-permission.md)).

## Initial trunk review (`20fe7a24`)

[ADR 0039](../../adr/0039-caller-authority.md) uses an out-of-band file in the
coordinator's state directory as the owner's control. It assumes the worker
can reach the socket but cannot write the state directory. The daemon reads
`config.json` again for each owner-grant request. Its `owner_grants` switch
applies to every owner-grant command from every same-user client. Neither that
switch nor a session ID supplied on the socket establishes the narrower
authority required here.

At `20fe7a24`, the [Codex launcher](../../../src/dispatch/host.rs) canonicalized
the checkout, the per-worktree Git directory and the common Git directory, added
filesystem write access to both Git directories, and placed the state directory
in the Unix socket allowlist. Its preflight probed temporary-file creation in
each Git directory, but it did not reject a state directory inside the writable
checkout or verify that the sandbox denied writes to the policy directory.

## Slice 1 enforcement (policy store and boundary checks)

Slice 1 of [issue #981](https://github.com/Langspan/LangSpan.dev/issues/981)
adds the owner-control precondition and policy store without turning on
unattended commit execution:

- **Owner-only policy store (`STATE_DIR/worker-commit-policy.json`).**
  `langspan dispatch worker-commit enable|disable|status` records default-off
  grants keyed by exact `(canonical_worktree_root, refs/heads/<branch>)` in an
  owner-only (`0600`) file written atomically through
  `crate::fs::local::replace_private`. Relative paths, symbolic links, hard
  links, widened modes, detached `HEAD` and non-local refs fail closed. No MCP
  tool or coordinator socket command exposes or edits this policy.
- **Live revocation on disk.** `is_worker_commit_allowed` re-reads
  `worker-commit-policy.json` from disk on every check without caching, so
  `langspan dispatch worker-commit disable` revokes the grant immediately.
- **Static and dynamic sandbox boundary checks.** Before enabling a grant or
  starting an enrolled Codex worker, `src/dispatch/host.rs` canonicalizes the
  state directory, policy path and every ancestor directory and refuses
  enrollment if any of them equals or lies inside a sandbox writable root
  (checkout root, per-worktree Git directory, common Git directory, or any
  configured writable path). When a worktree and local branch are enrolled,
  the Codex preflight also runs a policy-boundary probe under the same
  `langspan-dispatch` profile to confirm the sandbox denies creating, modifying
  and unlinking a probe file in the state directory. Default dispatch behavior
  stays unchanged when no grant applies.

## Slice 2 implementation (confined channel and trusted publisher)

Slice 2 of [issue #981](https://github.com/Langspan/LangSpan.dev/issues/981)
implements the confined per-job request channel, the strict ADR 0026 trusted
commit publisher, and dispatch integration:

- **Immutable job enrollment and confined per-job socket
  (`src/dispatch/worker_commit_channel.rs`).** Each enrolled Codex worker is
  bound at launch to its registered workspace, canonical linked-worktree
  identity (`canonical_worktree_root`, `canonical_git_dir`,
  `canonical_git_common_dir`), exact local work branch (`refs/heads/<branch>`),
  host (`codex`), trusted-side session ID, unique job ID, 256-bit OS-random
  bearer token (verified in constant time), and expiry. The per-job Unix domain
  socket (`0600`) lives in `STATE_DIR/wc/` (`0700`, verified outside checkout
  and Git dirs) with kernel peer-UID checks (`SO_PEERCRED` / `getpeereid`) and
  a single typed `commit` request (`#[serde(deny_unknown_fields)]`). Enrolled
  workers receive zero direct write access to `git_dir` or `git_common_dir`,
  send requests through `langspan dispatch worker-commit request`, and have
  their socket shut down and unlinked on exit while exposing recorded commit
  SHAs for parent recovery.
- **Strict ADR 0026 unattended commit publisher
  (`src/dispatch/worker_commit_publisher.rs`).** Requires positive attribution
  in the trusted line journal, disables path-based claiming of unobserved lines
  (`claimed`), excludes adopted entries (`langspan adopt`), never overrides
  peer revert holds on retry, never takes another session's staged work from
  the shared index, and refuses ambiguous attribution with a recoverable
  conflict naming only paths, lines, session IDs, and reasons (never peer line
  content). Repository-controlled mandatory hooks (`pre-commit`,
  `prepare-commit-msg`, `commit-msg`), filters, external diff drivers,
  `core.fsmonitor`, and local signing programs never execute with the trusted
  writer's rights and invalidate the attempt without committing. Publish
  attempts serialize per `(git_common_dir, branch)`, recheck owner revocation
  and job liveness immediately before `git update-ref` expected-`HEAD` CAS,
  retry boundedly on concurrent `HEAD` moves, persist durable `0600`
  request-ID-to-SHA receipts for idempotent replay across restarts, and report
  post-commit shared-index reconciliation failures together with the committed
  SHA.
- **Verified with real Git linked worktrees and stand-in host scripts.** Unit
  tests in `src/dispatch/worker_commit_publisher.rs`,
  `src/dispatch/worker_commit_channel.rs`, and `src/dispatch/host.rs`, plus
  real-binary integration tests in `tests/worker_commit.rs` and
  `tests/dispatch.rs`, exercise linked worktrees, overlapping peer staged and
  unstaged edits, unobserved edits, live revocation, CAS races, idempotent
  replay, hook/filter refusal, and SHA recovery.

## Recover a request interrupted during publication

Before changing the branch, the writer synchronizes a private receipt with
the request digest, original parent, proposed tree and proposed commit. Git
records a request-specific marker in the reflog with the branch update.
After a restart, a matching commit and marker recover the published SHA even
if the dispatcher missed the reply. The parent can read this evidence after
the job expires. The original interactive commit and the worker commit both
identify the session for the existing landing and peer-revert checks.

If the writer stopped before recording the index reconciliation result, a
retry reports `reconciliation_unknown` with the SHA. If only a prepared
receipt survives, a retry reports `publication_unknown` and leaves the
branch alone. A missing or expired reflog can limit recovery. The mere
presence of the proposed Git object does not establish publication.

```sh
cargo test --locked --lib retry_recovers_the_sha_after_interruption_immediately_after_ref_update
```

The test exits a child publisher immediately after its ref update and reads
the receipt in the surviving parent. It also checks an interruption before
the ref update, including when another request later publishes the same
content.

## What remains pending before rollout

Slices 1 and 2 establish unit and real-binary linked-worktree tests with
stand-in host scripts; they provide no native-host Codex evidence. Native-host
Codex `workspace-write` verification against [ADR 0062 release evidence gates
1–5](../../adr/0062-codex-worker-commit-permission.md#release-evidence-and-rollout-gates)
remains pending separately before unattended Codex worker commits are turned on
for rollout.
