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

## What remains pending (Slice 2)

Slice 1 covers unit and real-binary CLI tests with stand-in host scripts; it
provides no native-host Codex evidence. Unattended worker commits remain
unavailable until Slice 2 ships the confined per-job request channel, the
trusted commit publisher (with publish-time revocation rechecks), and the
retained real linked-checkout run required by
[ADR 0062](../../adr/0062-codex-worker-commit-permission.md#release-evidence-and-rollout-gates).
