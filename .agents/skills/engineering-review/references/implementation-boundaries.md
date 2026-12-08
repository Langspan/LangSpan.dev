# Review a change at a trust boundary

Start with the operation the user authorized. Establish which path, process or input can affect it, who owns it and what a refusal leaves behind. The [threat model](../../../../docs/security/threat-model.md) records the existing controls and their residual risks.

- **Host configuration.** Reuse the install planner and guarded writer. Check the planned bytes against the destination before replacing it. Confirm stale plans preserve a concurrent host edit. Exercise unreadable files, symlinks, non-regular files and unrelated settings in a temporary home. Verify refusal leaves the previous bytes and permissions intact. Same-user path races remain a documented limitation.
- **Authorization.** A reported session identity, a path match and an observed edit carry different evidence. Find the authoritative decision for the operation and preserve its denial on missing proof. Exercise an allowed request and a denied one through the same entry point.
- **Dependencies.** Resolve the package and enabled features from the lockfile. Use the repository's existing locked cargo-deny and RustSec audit commands. Review the expiry and reason for any exception. An advisory scan measures known advisories for selected versions. [Engineering practice](../../../../docs/engineering.md#dependencies-and-supply-chain) · [RustSec](https://rustsec.org/)
