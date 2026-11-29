# Release v0.15.1, its install script and the npm launcher: evidence

**Recorded:** 29 November 2026, macOS 27.2 arm64, gh 2.103.3, node 26.13.0,
npm 11.20.0, Docker 29.8.2 (OrbStack). Release
[v0.15.1](https://github.com/Langspan/LangSpan.dev/releases/tag/v0.15.1), tag
commit `75902fef`, built by release workflow
[run 46225692240](https://github.com/Langspan/LangSpan.dev/actions/runs/46225692240).
Issue #85.

## The live test

```sh
LANGSPAN_LIVE_RELEASE=1 cargo nextest run --test release_install --run-ignored only
```

[`tests/live/release_install.rs`](../../../tests/live/release_install.rs)
downloads the latest release (or `LANGSPAN_RELEASE`) from GitHub. Each of its
tests runs in a temporary `HOME`. Only `gh` runs with the real `HOME`, through a
wrapper, because on macOS its sign-in is in the login keychain. Result: 3
tests run, 3 passed.

| Test | Observed |
| --- | --- |
| `the_release_carries_every_asset_and_each_archive_attestation_verifies` | The release holds exactly the four archives (`aarch64-apple-darwin`, `x86_64-apple-darwin`, `aarch64-unknown-linux-gnu`, `x86_64-unknown-linux-gnu`), a CycloneDX SBOM for each, `SHA256SUMS`, `install.sh` and `langspan-v0.15.1.sigstore.json`. `shasum -a 256 -c SHA256SUMS` passed for every other asset. `gh attestation verify --signer-workflow Langspan/LangSpan.dev/.github/workflows/release.yml` passed for each archive, both online and offline with `--bundle langspan-v0.15.1.sigstore.json`. The certificate names run 46225692240, `refs/heads/main` and commit `75902fef`. |
| `the_release_install_script_installs_the_release_and_writes_nothing_else` | `sh install.sh v0.15.1`, using the release's own `install.sh`, printed `SHA-256 matches SHA256SUMS` and `Provenance verified by gh attestation verify: built by Langspan/LangSpan.dev/.github/workflows/release.yml`. Afterwards the only file under `HOME` was `.local/bin/langspan`: no host configuration, shell startup file or LangSpan state. Its `--version` printed `langspan 0.15.1`. |
| `the_npm_launcher_runs_the_verified_binary_and_passes_arguments_and_exit_codes_through` | `node packaging/npm/stage.js SHA256SUMS staged`, `npm pack`, then `npm install` of that tarball. The install step downloaded the real `aarch64-apple-darwin` archive and checked it against the pinned digest. `npx --no -- langspan ARGS` gave the same exit status, stdout and stderr as the binary in `vendor/` for `--version`, `no-such-command --with "two words"` and `status --no-such-flag`. |

## Clean Linux containers

The release's install script, run in a fresh `ubuntu:22.04` container per
Linux target with only `curl` and `ca-certificates` added and `HOME=/tmp/h`:

```sh
docker run --rm --platform linux/arm64 ubuntu:22.04 sh -c '...
  curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/download/v0.15.1/install.sh | sh -s -- v0.15.1
  find "$HOME" -type f; "$HOME/.local/bin/langspan" --version'
```

| Platform | glibc | Observed |
| --- | --- | --- |
| `linux/arm64` (native) | 2.35 | Downloaded `langspan-v0.15.1-aarch64-unknown-linux-gnu.tar.gz`; SHA-256 `58673960…7d60ae` matched `SHA256SUMS`; provenance not checked (no `gh` in the container); the only file under `HOME` was `.local/bin/langspan`; `--version` printed `langspan 0.15.1`; exit 0 |
| `linux/amd64` (emulated) | 2.35 | Downloaded `langspan-v0.15.1-x86_64-unknown-linux-gnu.tar.gz`; SHA-256 `b92e0ba2…0384aef8` matched; the same single file; `langspan 0.15.1`; exit 0 |

On macOS the live test above is the install script's run.

## Covered elsewhere

- A tampered `SHA256SUMS` line installs nothing and exits non-zero:
  `a_checksum_mismatch_installs_nothing` in `tests/install_script.rs` (real
  `sh`, `awk`, `tar` and checksum tool, with a local release folder). The npm
  install step's digest mismatch is covered in `packaging/npm/test/`.
- The Claude Code plugin in a real session:
  [claude-code-plugin](../claude-code-plugin/README.md).

## Not shown

- `brew install langspan/tap/langspan`: the tap repository doesn't exist.
- An install from the npm registry: the package isn't published. This run
  installed the staged package tarball, which `npm publish` would upload.
- Provenance checked inside the Linux containers, which had no `gh`.
- Windows, which needs its own ADR and a named-pipe transport first.
