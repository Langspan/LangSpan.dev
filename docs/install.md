# Install and verify LangSpan

LangSpan ships as one binary for macOS and Linux. Each [release](https://github.com/Langspan/LangSpan.dev/releases/latest) has an archive per target, a `SHA256SUMS` file, an SBOM per target and a provenance bundle. You need only the archive for your target and `SHA256SUMS`. To check your platform, run `uname -sm`.

| Platform | Target |
| --- | --- |
| macOS, Apple silicon (`Darwin arm64`) | `aarch64-apple-darwin` |
| macOS, Intel (`Darwin x86_64`) | `x86_64-apple-darwin` |
| Linux, ARM64 (`Linux aarch64`) | `aarch64-unknown-linux-gnu` |
| Linux, x86-64 (`Linux x86_64`) | `x86_64-unknown-linux-gnu` |

Linux requires glibc 2.35 or later. The macOS binary isn't signed with an Apple Developer ID.

## Use the install script

Close Claude Code. To install the latest release, run:

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

To install a particular release, give its version: `curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh -s -- v0.4.0`.

The script does the following:

1. Finds your target from `uname -sm`. On another platform it stops and points to [Build from source](#build-from-source).
2. Downloads `SHA256SUMS` and your target's archive over HTTPS.
3. Checks the archive's SHA-256 against `SHA256SUMS` before it extracts anything.
4. If the [GitHub CLI](https://cli.github.com/) is installed and signed in to github.com, runs `gh attestation verify` on the archive for this repository's `release.yml` ([verify where the archive was built](#verify-a-download)); a failed check installs nothing. gh uses its own sign-in, which the script doesn't read. Only the active github.com account counts, so another account's expired sign-in doesn't skip the check. Without gh, signed out, or with gh older than 2.49, the script says the check was skipped.
5. Copies `langspan` to `~/.local/bin`. It doesn't use root or change your shell startup files.
6. Prints the installed path and shows how to put it first on `PATH` if needed. In a foreground terminal it opens the new binary's setup guide. Review the plan and choose which agent files to change. Press `q` at the first prompt to finish with just the binary installed.

For an install without the guide, pipe the script into `LANGSPAN_NO_SETUP=1 sh`. In CI, a background job or redirected output, the installer prints the command to start the guide later.

A failed download, a checksum that doesn't match or an unknown platform stops it with a message that says what failed and what to do; nothing is installed. Each release attaches the script as `install.sh`, and `SHA256SUMS` lists it.

To read the script before you run it, download it, read it, then run the copy you read:

```shell
curl -fsSLO https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh
less install.sh
sh install.sh
```

To also check that the release workflow built it, run `gh attestation verify install.sh -R Langspan/LangSpan.dev` ([verify where the archive was built](#verify-a-download)). The source is [`scripts/install.sh`](../scripts/install.sh).

<a id="a-browser-download-on-macos"></a>

### A browser download on macOS

macOS marks a file that a browser downloads, and Gatekeeper rejects the marked `langspan` binary because it has no Apple Developer ID signature. `curl` doesn't set that mark, so the script and the steps below install a binary that runs. If you downloaded the archive in a browser, remove the mark from the installed binary:

```shell
xattr -d com.apple.quarantine "$HOME/.local/bin/langspan"
```

## Use Homebrew

On macOS or Linux with [Homebrew](https://brew.sh), close Claude Code and run:

```shell
brew install langspan/tap/langspan && langspan
```

On a computer with no agent set up, the second command opens the setup guide after Homebrew finishes; once one is, `langspan` opens the terminal interface and `langspan setup --interactive` opens the guide. If Homebrew refuses to load the formula from an untrusted tap, run `brew trust --formula langspan/tap/langspan` and install again.

The formula installs the latest release's archive for your target, checks it against the SHA-256 the formula holds, and links `langspan` into Homebrew's `bin`. `brew test langspan` runs the installed `langspan --version`. `brew upgrade langspan` installs a newer release; then run `langspan doctor`, which names a coordinator still running the earlier build and the command that restarts it ([mixed versions](usage.md#mixed-versions-after-an-upgrade)). Hooks that `langspan setup` installs name Homebrew's `opt` link, so they run the upgraded binary. `brew uninstall langspan` removes the binary; [Remove LangSpan](#remove-langspan) removes the rest.

The tap is [Langspan/homebrew-tap](https://github.com/Langspan/homebrew-tap). After each release passes `verify-published`, the release workflow's `homebrew-tap` job checks every archive against `SHA256SUMS` and with `gh attestation verify`, writes `Formula/langspan.rb` with [`scripts/homebrew-formula.sh`](../scripts/homebrew-formula.sh) and commits it to the tap. [Evidence](evidence/homebrew/README.md) of an install on macOS.

## Use npm

Run the guide directly with `npx langspan`. To keep the CLI installed and open the guide when installation succeeds, run:

```shell
npm install -g langspan && langspan
```

The package needs Node.js 18 or later and supports the four targets above.

The package holds a launcher, an install step and the SHA-256 of each archive of its release; it has no dependencies. When npm installs it, the install step downloads your target's archive from the package version's release and checks it against the digest the package holds before it extracts anything. That archive is the only download, and nothing is sent. A failed download or a checksum that doesn't match installs nothing, and the install fails with a message that says what to do. The launcher then runs that binary with your arguments, standard input and output, and ends with its exit status or signal. The install step doesn't run `langspan setup` or change any agent's configuration. With `--ignore-scripts`, npm skips it; run `npm rebuild langspan` to run it later.

The `npm publish` workflow (`.github/workflows/npm-publish.yml`) publishes it for every release, once the release workflow has verified the published archives, with npm provenance: it checks each archive against `SHA256SUMS` and with `gh attestation verify`, stages the package with `node packaging/npm/stage.js SHA256SUMS OUT` and publishes `OUT`. It publishes through npm trusted publishing, with no long-lived npm token; npm trusts only the release workflow (`release.yml`), so a manual dispatch of `npm-publish.yml` can't publish until the owner adds it as a second trusted publisher on npmjs.com. Its job runs in the `npm-release` environment, which allows the branch `main` alone, and each trusted publisher of the packages is bound to that environment. The `next pre-release` workflow (`.github/workflows/next.yml`) publishes automatic pre-releases of `trunk` under npm's `next` tag once the owner adds it as a trusted publisher bound to its `next` environment, which allows the branch `trunk` alone; the [threat model](security/threat-model.md#npm-publishing) lists that setup. The checkout's copy is marked `private`, so npm refuses to publish it unstaged. The source is [`packaging/npm`](../packaging/npm).

## Use the Claude Code plugin

The `langspan` plugin gives Claude Code LangSpan's hooks and its MCP server without `langspan setup` changing your Claude Code settings. It doesn't include the binary: install `langspan` first with the script, npm or by hand, so that `langspan` is on your `PATH`. Then, in Claude Code:

```text
/plugin marketplace add Langspan/LangSpan.dev
/plugin install langspan@langspan
```

The plugin registers the same ten hook events as a user-level `langspan setup` and serves `langspan mcp`; `/mcp` lists it as `plugin:langspan:langspan`. Its commands run the `langspan` on your `PATH` and name no state directory, so they use the default every other command uses: `LANGSPAN_STATE_DIR`, then `XDG_STATE_HOME/langspan`, then `~/.local/state/langspan`. Start the coordinator with that same default (`langspan setup --hosts codex`, for example, sets up another host and the login service without touching Claude Code).

Use the plugin or `langspan setup` for Claude Code, not both: with both, each hook runs twice and Claude Code lists two LangSpan MCP servers. `langspan uninstall --hosts claude-code --apply` removes setup's Claude Code entries. The source is [`packaging/claude-code-plugin`](../packaging/claude-code-plugin); this repository's [`.claude-plugin/marketplace.json`](../.claude-plugin/marketplace.json) lists it.

<a id="install-and-connect"></a>

## Install by hand

To install without the script, close Claude Code. In an empty folder, set your target on the first line and paste the block into zsh, or bash 5.1 or later:

```sh
target=aarch64-apple-darwin
url=https://github.com/Langspan/LangSpan.dev/releases/latest/download
curl -fsSLO "$url/SHA256SUMS" &&
archive=$(awk -v t="-$target.tar.gz" 'index($2, t) { print $2 }' SHA256SUMS) &&
curl -fsSLO "$url/$archive" &&
awk -v a="$archive" '$2 == a' SHA256SUMS | shasum -a 256 -c &&
tar -xzf "$archive" &&
cd "${archive%.tar.gz}" &&
mkdir -p "$HOME/.local/bin" &&
install -m 0755 langspan "$HOME/.local/bin/langspan" &&
echo 'export PATH="$HOME/.local/bin:$PATH"' >> "$HOME/.$(basename "$SHELL")rc" &&
export PATH="$HOME/.local/bin:$PATH" &&
langspan setup --interactive &&
langspan doctor
```

Each `&&` runs the next step only if the one before succeeds. A failed download, a checksum that doesn't match, or a missing checksum tool stops the block there: nothing is extracted, installed or run. Fix the reported error and paste the block again.

The block does the following:

1. Downloads `SHA256SUMS` from the latest release and finds your target's archive name in it.
2. Downloads the archive and checks it against `SHA256SUMS`. The check prints `OK`; on Linux without `shasum`, use `sha256sum -c` instead.
3. Extracts the archive into a folder of the same name and enters it.
4. Installs `langspan` in `~/.local/bin`, and adds that folder to `PATH` in your shell's startup file (`~/.zshrc` or `~/.bashrc`) for new shells.
5. Runs `langspan setup --interactive`. Choose your agents, review the changes and approve the plan to start the coordinator.

zsh and bash 5.1 or later take a pasted block as a whole, so setup's question waits for you. An older bash, such as macOS's `/bin/bash` 3.2, runs pasted lines one at a time, and this block isn't tested there; use zsh.

On a new install, `doctor` reports that no workspace is registered yet; your first agent session registers one. In Codex, use `/hooks` to review and trust the hooks. Run your agents in one checkout of a Git repository, which is the default ([ADR 0046](adr/0046-shared-checkout-by-default.md)): LangSpan refuses their overlapping edits, and each agent commits only its own lines with `langspan commit --mine`. A worktree per agent works too. Run `langspan dashboard --open` to watch their activity. The [usage guide](usage.md#set-up-in-one-command) covers setup in detail.

<a id="verify-a-download"></a>

### Verify where the archive was built

The checksum shows that the download is intact. To also check that this repository's release workflow built the archive, use the [GitHub CLI](https://cli.github.com/), signed in, in the folder where you downloaded the archive:

```sh
gh attestation verify "$archive" \
  -R Langspan/LangSpan.dev \
  --signer-workflow Langspan/LangSpan.dev/.github/workflows/release.yml
```

Add `--predicate-type https://cyclonedx.org/bom` to check the SBOM attestation instead. Builds are not bit-for-bit reproducible; the C code and the macOS linker vary between builds. [ADR 0031](adr/0031-releases.md) records how releases are made.

### Build from source

```sh
git clone https://github.com/Langspan/LangSpan.dev.git
cd LangSpan.dev
cargo build --workspace --release --locked
export PATH="$PWD/target/release:$PATH"
langspan
```

Requires Rust and a C compiler. Restart a running coordinator after upgrading; `langspan doctor` reports one that runs an older build ([mixed versions](usage.md#mixed-versions-after-an-upgrade)). See the [engineering guide](engineering.md).

### Connect a native agent

For [user-level setup](usage.md#all-repositories-for-this-user), use `langspan setup`. For a single checkout, see [project-level installation](reference-overview.md#one-project). To remove installed hooks, MCP configuration and the service, run `langspan uninstall --apply`.

### Remove LangSpan

The first line shows what would change. The second removes the hooks, MCP entries, skill and login service, stops the coordinator and deletes its state directory. The third deletes the binary.

```sh
langspan uninstall --purge
langspan uninstall --purge --apply
rm "$(command -v langspan)"
```

Without `--purge`, the state directory stays, and uninstall prints the `rm` command for it and for the binary.

See the [host evidence](IMPLEMENTATION_STATUS.md).
