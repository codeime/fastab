#!/bin/bash
set -euo pipefail

# ── Check a Fastab.app before it is packaged for a release ────────────
#
# Usage: scripts/verify-release-app.sh APP VERSION arm64|x86_64|universal

if [ "$#" -ne 3 ]; then
  echo "usage: $0 APP VERSION arm64|x86_64|universal" >&2
  exit 2
fi
APP="$1"
VERSION="$2"
ARCH="$3"
REPO_DIR="$(cd "$(dirname "$0")/.." && pwd)"

expect() {
  local plist="$1" key="$2" expected="$3" actual
  actual="$(plutil -extract "$key" raw -o - "$plist")"
  if [ "$actual" != "$expected" ]; then
    echo "error: ${key} is ${actual}, expected ${expected}: ${plist}" >&2
    exit 1
  fi
}

plist="$APP/Contents/Info.plist"
expect "$plist" CFBundleShortVersionString "$VERSION"
expect "$plist" CFBundleVersion "$VERSION"
expect "$plist" CFBundleIdentifier app.fastab
expect "$plist" CFBundleExecutable fastab
expect "$plist" LSEnvironment.MallocSpaceEfficient 1
expect "$plist" LSMinimumSystemVersion 13.0
expect "$plist" CFBundleName Fastab
expect "$plist" CFBundleDisplayName Fastab
expect "$plist" CFBundleDevelopmentRegion en

names="$APP/Contents/Resources/en.lproj/InfoPlist.strings"
expect "$names" CFBundleName Fastab
expect "$names" CFBundleDisplayName Fastab

settings="$APP/Contents/Helpers/FastabSettings.app"
test -x "$settings/Contents/MacOS/FastabSettings"
expect "$settings/Contents/Info.plist" CFBundleIdentifier app.fastab.settings
expect "$settings/Contents/Info.plist" CFBundleShortVersionString "$VERSION"

# The updater keeps the running input method when this digest is unchanged.
digest="$(plutil -extract FastabCodeDigest raw -o - "$APP/Contents/Helpers/FastabInputMethod.app/Contents/Info.plist")"
test -n "$digest"

"${REPO_DIR}/scripts/verify-app-arch.sh" "$APP" "$ARCH"
"${REPO_DIR}/scripts/verify-license-bundle.sh" "$APP"
"${REPO_DIR}/scripts/assert-no-runtime-js.sh" "$APP/Contents/Resources"
codesign --verify --deep --strict "$APP"
