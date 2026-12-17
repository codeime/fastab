#!/bin/bash
set -euo pipefail

# ── Check which CPUs an app was built for ─────────────────────────────
#
# Every Mach-O file in the bundle must have exactly the slices asked for: one
# that lacks a slice breaks the app on that CPU, and an extra one is dead weight.
#
# Usage: scripts/verify-app-arch.sh APP arm64|x86_64|universal

APP="${1:?usage: $0 APP arm64|x86_64|universal}"
case "${2:-}" in
  arm64 | x86_64) expected="$2" ;;
  universal) expected="arm64 x86_64" ;;
  *) echo "usage: $0 APP arm64|x86_64|universal" >&2; exit 2 ;;
esac

count=0
while IFS= read -r -d '' binary; do
  file -b "$binary" | grep -q "Mach-O" || continue
  archs="$(lipo -archs "$binary" | tr ' ' '\n' | sed '/^$/d' | sort | xargs)"
  if [ "$archs" != "$expected" ]; then
    echo "error: ${binary} is built for ${archs}, expected ${expected}" >&2
    exit 1
  fi
  count=$((count + 1))
done < <(find "$APP" -type f -print0)
[ "$count" -gt 0 ] || { echo "error: no Mach-O files in ${APP}" >&2; exit 1; }
echo "Verified ${count} binaries for ${expected}: ${APP}"
