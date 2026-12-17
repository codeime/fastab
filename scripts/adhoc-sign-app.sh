#!/bin/bash
set -euo pipefail

# ── Ad-hoc sign an assembled Fastab.app ───────────────────────────────
#
# Usage: scripts/adhoc-sign-app.sh APP
#
# The in-app updater refuses a bundle that fails the check at the end, so a
# failure stops the build. Intel binaries come out of the linker unsigned,
# while arm64 ones already carry an ad-hoc signature.

APP="${1:?usage: $0 APP}"
codesign --force --deep --sign - "${APP}/Contents/Frameworks/Sparkle.framework"
codesign --force --sign - "${APP}/Contents/MacOS/ftab"
codesign --force --sign - "${APP}/Contents/MacOS/fterm"
codesign --force --deep --sign - "${APP}/Contents/Helpers/FastabInputMethod.app"
codesign --force --sign - "${APP}/Contents/Helpers/FastabSettings.app"
codesign --force --deep --sign - "$APP"
codesign --verify --deep --strict "$APP"
