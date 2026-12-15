#!/bin/bash
set -euo pipefail

REPO_DIR="$(cd "$(dirname "$0")/.." && pwd)"
MENU_BAR_SVG="${REPO_DIR}/assets/menu-bar.svg"
SVG_RENDERER_SOURCE="${REPO_DIR}/scripts/render-svg.m"
DESKTOP_ICONS="${REPO_DIR}/crates/fastab_desktop/icons"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

for tool in clang iconutil python3; do
  command -v "$tool" >/dev/null 2>&1 || {
    echo "error: $tool is required (run this script on macOS)" >&2
    exit 1
  }
done

SVG_RENDERER="${WORK_DIR}/render-svg"

clang -fobjc-arc -framework AppKit "$SVG_RENDERER_SOURCE" -o "$SVG_RENDERER"

render_png() {
  local source="$1"
  local size="$2"
  local output="$3"
  local inset="${4:-0}"
  local check_corners="${5:-1}"
  local candidate="${WORK_DIR}/$(basename "$output").${size}.${inset}.png"

  # Render every target directly from its SVG source. Scaling a 1024 px
  # intermediate bitmap with sips makes the small AppKit icons noticeably soft.
  "$SVG_RENDERER" "$source" "$size" "$candidate" "$inset"
  if [[ "$check_corners" == "1" ]]; then
    "$SVG_RENDERER" --check-transparent-corners "$candidate"
  fi
  if [[ ! -f "$output" ]] || ! cmp -s "$candidate" "$output"; then
    cp "$candidate" "$output"
  fi
}

copy_if_changed() {
  local source="$1"
  local output="$2"

  if [[ ! -f "$output" ]] || ! cmp -s "$source" "$output"; then
    cp "$source" "$output"
  fi
}

# The app icon is a picture, not an SVG: see assets/app-icon/render.html.
python3 "${REPO_DIR}/scripts/make-app-icons.py"

render_png "$MENU_BAR_SVG" 512 "${REPO_DIR}/assets/menu-bar.png"
# tray-icon displays macOS tray icons at 18 pt. Keep a logical 18 px asset for
# 1x displays and provide a native 36 px @2x asset for Retina displays.
render_png "$MENU_BAR_SVG" 18 "${DESKTOP_ICONS}/icon-monochrome.png"
render_png "$MENU_BAR_SVG" 36 "${DESKTOP_ICONS}/icon-monochrome@2x.png"
copy_if_changed "${DESKTOP_ICONS}/icon-monochrome.png" "${DESKTOP_ICONS}/icon-monochrome-light.png"
copy_if_changed "${DESKTOP_ICONS}/icon-monochrome.png" "${DESKTOP_ICONS}/not-logged-in.png"
copy_if_changed "${DESKTOP_ICONS}/icon-monochrome@2x.png" "${DESKTOP_ICONS}/not-logged-in@2x.png"
copy_if_changed "${DESKTOP_ICONS}/icon-monochrome.png" "${DESKTOP_ICONS}/not-logged-in-light.png"

echo "Generated Fastab app and menu-bar icons."
