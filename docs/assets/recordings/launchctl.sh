#!/bin/sh
printf '%s\n' "$*" >> "$HOME/launchctl.log" || exit 1
case "${1:-}" in
  bootstrap|bootout|print|kickstart|enable) exit 0 ;;
  *) exit 1 ;;
esac
