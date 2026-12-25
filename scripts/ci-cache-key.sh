#!/usr/bin/env bash
set -euo pipefail
sed '/^name = "langspan/{n;/^version = /d;}' Cargo.lock | git hash-object --stdin
