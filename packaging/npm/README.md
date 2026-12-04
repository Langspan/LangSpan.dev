# langspan

**The shipping layer for AI coding agents.**

[LangSpan](https://langspan.dev/) helps agents coordinate edits and tests their combined changes before they land. This npm package installs the verified native CLI for macOS and Linux.

```shell
npx langspan
```

To install LangSpan and choose which agents to connect:

```shell
npm install -g langspan && langspan
```

On a computer with no agent set up, `langspan` opens the setup guide and then the terminal interface; once one is, it opens the interface. `langspan setup --interactive` opens the guide again.

## What the package does

The package holds a launcher, an install script and the SHA-256 of each release archive. It has no dependencies.

- When npm installs the package, the install script downloads the archive for your platform from this version's [GitHub release](https://github.com/Langspan/LangSpan.dev/releases). That is its only download, and it sends nothing.
- It checks the archive against the SHA-256 in the package before it extracts anything. If the download fails or the checksum differs, nothing is installed and the install fails.
- `langspan` then runs that binary with your arguments and returns its exit status.

The install script doesn't run `langspan setup` or change any agent's configuration. With `--ignore-scripts`, npm skips it; run `npm rebuild langspan` to run it later.

Linux needs glibc 2.35 or later, so the binary doesn't run on Alpine. For other ways to install, and how to check where an archive was built, see the [install guide](https://github.com/Langspan/LangSpan.dev/blob/main/docs/install.md).
