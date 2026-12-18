#!/bin/sh
printf '%s\n' "$*" >> "$HOME/launchctl.log" || exit 1
case "${1:-}" in
  bootstrap|bootout|kickstart|enable) exit 0 ;;
  print)
    target=${2:-}
    case "$target" in
      gui/*/*)
        rest=${target#gui/}
        printf 'Bad request.\nCould not find service "%s" in domain for user gui: %s\n' "${target##*/}" "${rest%%/*}" >&2
        exit 113 ;;
    esac
    printf 'Bad request.\nCould not find service "%s" in domain for port\n' "${target##*/}" >&2
    exit 113 ;;
  *) exit 1 ;;
esac
