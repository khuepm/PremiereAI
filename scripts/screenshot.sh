#!/usr/bin/env bash
# Renders one screen of the app headlessly (Xvfb + software Vulkan) and
# saves a PNG, to compare the GPUI implementation with the mockups in
# ui/stitch_video/*/screen.png.
#
#   scripts/screenshot.sh editor out/editor.png
#
# Screens: ingest | processing | editor | assets | export | settings
# The mockup PNGs are 1280px-wide layouts exported at 1.25x, so the default
# 1280x1024 window is the like-for-like comparison (PNG widths differ by 1.25x).
# Env: SIZE=1280x1024  WAIT=8 (seconds before capture)  PROJECT=file.premiere; other env vars
# (e.g. PREMIEREAI_DEMO=1) are passed through to the app.
set -euo pipefail
SCREEN="${1:-ingest}"
OUT="${2:-out/${SCREEN}.png}"
SIZE="${SIZE:-1280x1024}"
WAIT="${WAIT:-8}"
mkdir -p "$(dirname "$OUT")"
cargo build -p premiere-app
BIN="$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')/debug/premiereai"
export PREMIEREAI_SCREEN="$SCREEN" PREMIEREAI_WINDOW="$SIZE" BIN OUT WAIT PROJECT="${PROJECT:-}"
xvfb-run -a -s "-screen 0 ${SIZE}x24" bash -c '
  "$BIN" ${PROJECT:+"$PROJECT"} &
  PID=$!
  sleep "$WAIT"
  # A pointer move forces a fresh frame to be presented before capturing.
  xdotool mousemove 5 5 || true
  sleep 1
  import -window root "$OUT"
  kill $PID 2>/dev/null || true
'
echo "wrote $OUT"
