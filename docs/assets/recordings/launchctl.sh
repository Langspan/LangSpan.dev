#!/bin/sh
printf '%s\n' "$*" >> "$HOME/launchctl.log" || exit 1
case "${1:-}" in
  bootstrap|bootout|kickstart|enable) exit 0 ;;
  print) printf 'Bad request.\nCould not find service "%s" in domain for port\n' "${2##*/}" >&2; exit 113 ;;
  *) exit 1 ;;
esac
