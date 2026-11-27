#!/bin/sh
# A `wx` for checking the voice pill on headless Sway: `wx voice` is the real
# voice engine ($WX_REAL, the built wx), and `wx do` is the stand-in plan
# that waits for Run (fake-wx.sh), so no capd or model service is needed.
case "${1:-}" in
  voice) exec "$WX_REAL" "$@" ;;
  do) exec "$(dirname "$0")/fake-wx.sh" ;;
  *) echo "fake-wx-voice: only voice and do" >&2; exit 2 ;;
esac
