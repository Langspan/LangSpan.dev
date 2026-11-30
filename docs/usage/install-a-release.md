# Install a release

**For:** developers on macOS or Linux who want a prebuilt `langspan` binary.
**Covers:** the install script and what it checks.
**Before you start:** a shell with `curl`. The GitHub CLI, signed in, adds
one more check. A source build is optional
([build from source](build-from-source.md)).

## Install with the script

The [latest stable release](https://github.com/Langspan/LangSpan.dev/releases/latest)
provides macOS and Linux binaries. The quickest way to install one is the
[install script](../install.md#use-the-install-script):

```shell
curl -fsSL https://github.com/Langspan/LangSpan.dev/releases/latest/download/install.sh | sh
```

```mermaid
flowchart LR
    Script["install.sh"] -->|"downloads"| Archive["Release archive"]
    Archive -->|"checked against"| Sums["SHA256SUMS"]
    Archive -->|"with gh signed in, checked against"| Att["Release workflow attestation"]
    Sums -->|"match"| Bin["~/.local/bin/langspan"]
    Att -->|"match"| Bin
```

*Figure 1. The install script checks the archive before it installs
`langspan`; the attestation check runs only with the GitHub CLI signed in.*

| Step | Detail |
| --- | --- |
| Checksum | The archive is checked against `SHA256SUMS`. |
| Attestation | With the GitHub CLI signed in, the archive is also checked against the release workflow's attestation. |
| Install | `langspan` goes in `~/.local/bin`, without root. |
| Output | The script prints each check it made. |

For the platform downloads, manual verification and installation, follow
[install LangSpan](../install.md) before you start the coordinator.

## Check that it worked

Run `langspan --version`. It prints the version you installed.

## Next steps

- [Set up in one command](set-up-in-one-command.md)
- [Start the coordinator](start-the-coordinator.md)
