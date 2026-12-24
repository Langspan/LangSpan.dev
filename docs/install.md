# Install and verify LangSpan

LangSpan ships as one binary for macOS and Linux. This page covers every way to install it, how to check the download, how to upgrade and how to remove it. Each [release](https://github.com/Langspan/LangSpan.dev/releases/latest) has an archive per target, a `SHA256SUMS` file, an SBOM per target and a provenance bundle. You need only the archive for your target and `SHA256SUMS`. To check your platform, run `uname -sm`.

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

To install a particular release, give its version: `curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh -s -- v0.62.0`.

The script does the following:

1. Finds your target from `uname -sm`. On another platform it stops and points to [Build from source](#build-from-source).
2. Downloads `SHA256SUMS` and your target's archive over HTTPS.
3. Checks the archive's SHA-256 against `SHA256SUMS` before it extracts anything.
4. If the [GitHub CLI](https://cli.github.com/) is installed and signed in to github.com, runs `gh attestation verify` on the archive for this repository's `release.yml` ([verify where the archive was built](#verify-a-download)); a failed check installs nothing. gh uses its own sign-in, which the script doesn't read. Only the active github.com account counts, so another account's expired sign-in doesn't skip the check. Without gh, signed out, or with gh older than 2.49, the script says the check was skipped.
5. Copies `langspan` to `~/.local/bin`. It doesn't use root or change your shell startup files.
6. Prints the installed path and shows how to put it first on `PATH` if needed. In a foreground terminal it opens the new binary's TUI. Review the plan and choose which agent files to change. Press `q` at the first prompt to finish with just the binary installed.

For an install without onboarding, pipe the script into `LANGSPAN_NO_SETUP=1 sh`. In CI, a background job or redirected output, the installer prints the command to start onboarding later.

A failed download, a checksum that doesn't match or an unknown platform stops it with a message that says what failed and what to do; nothing is installed. Each release attaches the script as `install.sh`, and `SHA256SUMS` lists it.

To read the script before you run it, download it, read it, then run the copy you read:

```shell
curl -fsSLO https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh
less install.sh
sh install.sh
```

To also check that the release workflow built it, run `gh attestation verify install.sh -R Langspan/LangSpan.dev` ([verify where the archive was built](#verify-a-download)). The source is [`scripts/install.sh`](../scripts/install.sh).

To check the install, run `langspan --version`. It prints the version you installed.

<a id="a-browser-download-on-macos"></a>

### A browser download on macOS

macOS marks a file that a browser downloads, and Gatekeeper rejects the marked `langspan` binary because it has no Apple Developer ID signature. `curl` doesn't set that mark, so the script and the steps below install a binary that runs. If you downloaded the archive in a browser, remove the mark from the installed binary:

```shell
xattr -d com.apple.quarantine "$HOME/.local/bin/langspan"
```

## Use Homebrew

On macOS or Linux with [Homebrew](https://brew.sh), close Claude Code and run:

```shell
brew install langspan/tap/langspan && langspan setup
```

The second command shows its plan and asks once before it connects your tools. If Homebrew refuses to load the formula from an untrusted tap, run `brew trust --formula langspan/tap/langspan` and install again.

The formula installs the latest release's archive for your target, checks it against the SHA-256 the formula holds, and links `langspan` into Homebrew's `bin`. `brew test langspan` runs the installed `langspan --version`. `brew update && brew upgrade langspan` installs a newer release; without `brew update`, Homebrew may read stale tap data and report the installed version as current. Then run `langspan doctor`, which names a coordinator still running the earlier build and the command that restarts it ([mixed versions](usage.md#mixed-versions-after-an-upgrade)). Hooks that `langspan setup` installs name Homebrew's `opt` link, so they run the upgraded binary. `brew uninstall langspan` removes the binary; [Remove LangSpan](#remove-langspan) removes the rest.

The tap is [Langspan/homebrew-tap](https://github.com/Langspan/homebrew-tap). After each release passes `verify-published`, the release workflow's `homebrew-tap` job checks every archive against `SHA256SUMS` and with `gh attestation verify`, writes `Formula/langspan.rb` with [`scripts/homebrew-formula.sh`](../scripts/homebrew-formula.sh) and commits it to the tap. [Evidence](evidence/homebrew/README.md) of an install on macOS.

## Use npm

Set up directly with `npx langspan setup`. To keep the CLI installed, run:

```shell
npm install -g langspan && langspan setup
```

The package needs Node.js 18 or later and supports the four targets above.

The package holds a launcher, an install step and the SHA-256 of each archive of its release; it has no dependencies. When npm installs it, the install step downloads your target's archive from the package version's release and checks it against the digest the package holds before it extracts anything. That archive is the only download, and nothing is sent. A failed download or a checksum that doesn't match installs nothing, and the install fails with a message that says what to do. The launcher then runs that binary with your arguments, standard input and output, and ends with its exit status or signal. The install step doesn't run `langspan setup` or change any agent's configuration. With `--ignore-scripts`, npm skips it; run `npm rebuild langspan` to run it later.

Each release is published to npm with provenance, after the release workflow has checked the published archives. npm's `latest` tag names the release these docs describe. The `next` tag names a pre-release built from `main`; install it with `npm install -g langspan@next`. The [threat model](security/threat-model.md#npm-publishing) describes how both are published. The source is [`packaging/npm`](../packaging/npm).

## Use the Claude Code plugin

With the `langspan` plugin you set up everything and start a swarm without leaving Claude Code:

```text
/plugin install langspan --marketplace Langspan/LangSpan.dev
/langspan:start Fix the failing parser test
```

`/langspan:start` checks what is missing, asks you one question, does what you agreed to and starts the agents. If the `langspan` program is missing, it runs the install script above after you approve it. For Codex it shows LangSpan's hooks in full first. For what only you can do, it opens the right place, waits and carries on. Every command that changes something goes through Claude Code's own permission prompt.

The plugin also gives Claude Code LangSpan's hooks and MCP server, for use without setup. Its hooks do nothing until `langspan` is on your `PATH`; `/mcp` lists the server as failed until then, and connects it in the next session or when you reconnect it there.

The plugin registers the same ten hook events as a user-level `langspan setup` and serves `langspan mcp`; `/mcp` lists it as `plugin:langspan:langspan`. Its commands run the `langspan` on your `PATH` and name no state directory, so they use the default every other command uses: `LANGSPAN_STATE_DIR`, then `XDG_STATE_HOME/langspan`, then `~/.local/state/langspan`. Start the coordinator with that same default (`langspan setup --hosts codex`, for example, sets up another host and the login service without touching Claude Code).

A swarm needs setup's hooks, which name the program by its full path: `/langspan:start` adds them. Beside them the plugin's own hooks leave each event to setup's, and its MCP server lists no tools, so nothing runs or shows twice. The source is [`packaging/claude-code-plugin`](../packaging/claude-code-plugin); this repository's [`.claude-plugin/marketplace.json`](../.claude-plugin/marketplace.json) lists it.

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
langspan &&
langspan doctor
```

Each `&&` runs the next step only if the one before succeeds. A failed download, a checksum that doesn't match, or a missing checksum tool stops the block there: nothing is extracted, installed or run. Fix the reported error and paste the block again.

The block does the following:

1. Downloads `SHA256SUMS` from the latest release and finds your target's archive name in it.
2. Downloads the archive and checks it against `SHA256SUMS`. The check prints `OK`; on Linux without `shasum`, use `sha256sum -c` instead.
3. Extracts the archive into a folder of the same name and enters it.
4. Installs `langspan` in `~/.local/bin`, and adds that folder to `PATH` in your shell's startup file (`~/.zshrc` or `~/.bashrc`) for new shells.
5. Runs `langspan setup`. Review the plan and answer yes to apply it.

zsh and bash 5.1 or later take a pasted block as a whole, so setup's question waits for you. An older bash, such as macOS's `/bin/bash` 3.2, runs pasted lines one at a time, and this block isn't tested there; use zsh.

On a new install, `doctor` reports that no workspace is registered yet; your first agent session registers one. Setup shows LangSpan's Codex hooks and asks about them on their own. Run your agents in one checkout of a Git repository, which is the default ([ADR 0046](adr/0046-shared-checkout-by-default.md)): LangSpan refuses their overlapping edits, and each agent commits only its own lines with `langspan commit --mine`. A worktree per agent works too. Run `langspan watch` to follow their activity. The [usage guide](usage.md#set-up-in-one-command) covers setup in detail.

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

## Connect a native agent

For [user-level setup](usage.md#all-repositories-for-this-user), use `langspan setup`. For a single checkout, see [project-level installation](usage/connect-a-native-agent.md#one-project). To remove installed hooks, MCP configuration and the service, run `langspan uninstall --apply`.

## Upgrade LangSpan

Upgrade the same way you installed:

| Installed with | Upgrade with |
| --- | --- |
| The install script | Run the [install script](#use-the-install-script) again |
| Homebrew | `brew update && brew upgrade langspan` |
| npm | `npm install -g langspan@latest` |
| A source build | `git pull`, then the [build](#build-from-source) again |

The Claude Code plugin runs the `langspan` on your `PATH`, so it uses the upgraded binary.

Then run `langspan doctor`. It names a coordinator still running the earlier build and the command that restarts it ([mixed versions](usage.md#mixed-versions-after-an-upgrade)).

A coordinator store last written by a release before 0.70.0 is refused when it opens, and `doctor` reports it. Start 0.70.0 once on the store, then the new version: nothing is lost. To start with an empty store instead, stop the coordinator and move aside only `state.sqlite3`, and `state.sqlite3-wal` and `state.sqlite3-shm` if present, in the state directory. Don't move the whole state directory: it also holds `config.json`, the source index and the landing queue. This discards the coordination history.

## Remove LangSpan

The first line shows what would change. The second removes the hooks, MCP entries, skill and login service, stops the coordinator and deletes its state directory. The third deletes the binary.

```sh
langspan uninstall --purge
langspan uninstall --purge --apply
rm "$(command -v langspan)"
```

Without `--purge`, the state directory stays, and uninstall prints the `rm` command for it and for the binary.

Each host's verified versions and evidence are on its page under [hosts](hosts/claude-code.md), and in [implementation status](IMPLEMENTATION_STATUS.md).
