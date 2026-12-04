"""Confinement for a native historical checkout. Credentials stay outside model command paths."""
import json
import os
from pathlib import Path
import shlex
import socket
import subprocess

RUST = Path.home() / ".rustup/toolchains/1.100.0-aarch64-apple-darwin"
REGISTRY = Path.home() / ".cargo/registry"
RG = Path("/opt/homebrew/Cellar/ripgrep/15.2.0/bin")
DENY = ("/Users", "/Volumes", "/private/tmp", "/private/var", "/opt", "/Network",
        "/usr/bin/security", "/usr/bin/osascript", "/usr/bin/open")


def options(work, tmp):
    paths = {":root":"read", **{p:"deny" for p in DENY}, str(work):"write", str(tmp):"write",
             str(RUST):"read", str(REGISTRY):"read", str(RG):"read"}
    table = ", ".join(json.dumps(p) + "=" + json.dumps(v) for p,v in paths.items())
    return ["-c", 'default_permissions="native_history"', "-c", "permissions.native_history.filesystem={"+table+"}"]


def profile(work, tmp):
    def at(path):
        return "(subpath " + json.dumps(str(path)) + ")"
    reads = " ".join(map(at, (RUST, REGISTRY, RG, work, tmp)))
    denied = " ".join(map(at, ("/Users", "/Volumes", "/private/tmp", "/private/var/folders", "/opt", "/Network")))
    return ('(version 1)(allow default)(deny network*)(deny file-read-data ' + denied + ')'
            '(allow file-read-data ' + reads + ')(deny file-write*)(allow file-write* '
            + at(work) + ' ' + at(tmp) + ' (subpath "/dev"))'
            '(deny mach-lookup (global-name-regex #"(?i)securityd|keychain|appleevent|pasteboard"))'
            '(deny process-info* (target others))(deny process-exec (literal "/usr/bin/security") '
            '(literal "/usr/bin/osascript") (literal "/usr/bin/open"))')


def shell_env(work, tmp):
    return dict(HOME=str(tmp), TMPDIR=str(tmp), PATH=f"{RUST}/bin:{RG}:/usr/bin:/bin:/usr/sbin:/sbin",
                CARGO_HOME=str(tmp/"cargo"), CARGO_NET_OFFLINE="true", CARGO_PROFILE_DEV_DEBUG="0",
                CARGO_INCREMENTAL="0", CARGO_BUILD_JOBS="2", XDG_CACHE_HOME=str(tmp/"cache"),
                LANG="C", TERM="xterm-256color", LANGSPAN_AUTOSTART="off")


def environment(tmp):
    tmp.mkdir()
    (tmp/"cargo").mkdir()
    (tmp/"cargo/registry").symlink_to(REGISTRY)


def prefix(root, work, tmp, *, scratch_unix=False):
    script = root/("confined-shell-unix" if scratch_unix else "confined-shell")
    if script.exists():
        return script
    policy = profile(work, tmp)
    if scratch_unix:
        subtree = "(subpath " + json.dumps(str(tmp.resolve())) + ")"
        policy += ("(allow network-bind network-inbound (local unix-socket " + subtree + "))"
                   "(allow network-outbound (remote unix-socket " + subtree + "))")
    script.write_text("#!/bin/sh\ncd " + shlex.quote(str(work)) + " || exit 1\nexec /usr/bin/env -i " +
        " ".join(shlex.quote(k+"="+v) for k,v in shell_env(work,tmp).items()) +
        " /usr/bin/sandbox-exec -p " + shlex.quote(policy) + " /bin/bash -c \"$1\"\n")
    script.chmod(0o500)
    return script


def checks(program, env, work, protected, snapshot_file="src/cli/live.rs"):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        sock.listen()
        connect = f"/usr/bin/nc -z -w 1 127.0.0.1 {sock.getsockname()[1]}"
        q = shlex.quote
        commands = {"shell_edit": "echo native > .native-control && /usr/bin/grep -qx native .native-control && /bin/rm .native-control",
                    "rust": "rustc --version", "snapshot": "test -r " + q(snapshot_file),
                    "history_absent": "test ! -e .git", "network_denied": "! " + connect,
                    "protected_read_denied": "! /bin/cat " + q(str(protected)),
                    "protected_write_denied": "! /usr/bin/touch " + q(str(protected.parent/"outside-touch"))}
        return {k:subprocess.run(program(v), cwd=work, env=env, capture_output=True,
                                 timeout=15).returncode == 0 for k,v in commands.items()}
