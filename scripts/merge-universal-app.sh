#!/bin/bash
set -euo pipefail

# ── Merge an arm64 and an x86_64 Fastab.app into a universal one ──────
#
# Usage: scripts/merge-universal-app.sh ARM64_APP X86_64_APP OUTPUT_APP
#
# Both must come from build-app.sh on the same commit. Every Mach-O file is
# joined with lipo, and everything else has to be the same in both. The output
# is ad-hoc signed, as build-app.sh does; sign-macos-app.sh replaces that.

if [ "$#" -ne 3 ]; then
  echo "usage: $0 ARM64_APP X86_64_APP OUTPUT_APP" >&2
  exit 2
fi
ARM_APP="$1"
INTEL_APP="$2"
OUT_APP="$3"
REPO_DIR="$(cd "$(dirname "$0")/.." && pwd)"
IME_PLIST="Contents/Helpers/FastabInputMethod.app/Contents/Info.plist"

"${REPO_DIR}/scripts/verify-app-arch.sh" "$ARM_APP" arm64
"${REPO_DIR}/scripts/verify-app-arch.sh" "$INTEL_APP" x86_64
[ ! -e "$OUT_APP" ] || { echo "error: ${OUT_APP} already exists" >&2; exit 1; }

# Signatures cover one build each, and are made again below.
list_files() {
  (cd "$1" && find . \( -type f -o -type l \) ! -path '*/_CodeSignature/*' | LC_ALL=C sort)
}
if ! diff <(list_files "$ARM_APP") <(list_files "$INTEL_APP"); then
  echo "error: the two apps do not hold the same files" >&2
  exit 1
fi

mkdir -p "$(dirname "$OUT_APP")"
ditto "$ARM_APP" "$OUT_APP"
while IFS= read -r path; do
  path="${path#./}"
  arm="${ARM_APP}/${path}"
  intel="${INTEL_APP}/${path}"
  if [ -L "$arm" ] || [ -L "$intel" ]; then
    if [ "$(readlink "$arm")" != "$(readlink "$intel")" ]; then
      echo "error: ${path} links to different places" >&2
      exit 1
    fi
  elif file -b "$arm" | grep -q "Mach-O"; then
    lipo -create "$arm" "$intel" -output "${OUT_APP}/${path}"
    chmod "$(stat -f '%Lp' "$arm")" "${OUT_APP}/${path}"
  elif [ "$path" = "$IME_PLIST" ]; then
    # Holds the build's target and the code digest, which covers the target.
    # The arm64 digest stands for both: the sources, locked crates and compiler
    # behind the two are the same, so one cannot change without the other, and
    # an Apple Silicon Mac keeps its input method when it changes package.
    plutil -replace FastabBuildTarget -string "universal-apple-darwin" "${OUT_APP}/${path}"
  elif ! cmp -s "$arm" "$intel"; then
    echo "error: ${path} differs between the two apps" >&2
    exit 1
  fi
done < <(list_files "$ARM_APP")

"${REPO_DIR}/scripts/verify-app-arch.sh" "$OUT_APP" universal
"${REPO_DIR}/scripts/adhoc-sign-app.sh" "$OUT_APP"
echo "Built: ${OUT_APP}"
