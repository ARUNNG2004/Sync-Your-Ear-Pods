#!/usr/bin/env bash
# End-to-end sound test for macOS and Linux (used by .github/workflows/check.yml).
# Plays a 440 Hz tone on virtual device A and checks that SyncAll copies it to B and C.
# It writes the app's settings file, so do not run it on a computer where you use SyncAll.
set -euo pipefail
APP="$1"
OUT="$(mktemp -d)"
ID=sync_your_ear_pods_config.json

if [ "$(uname)" = Darwin ]; then
  CONF="$HOME/Library/Application Support/com.syncall.app"
  SRC="BlackHole 2ch" B="BlackHole 16ch" C="BlackHole 64ch"
  play() { sox -q -r 48000 -n -t coreaudio "$SRC" synth "$1" sine 440 vol 0.5; }
  record() { sox -q -t coreaudio "$1" -r 48000 -c 1 "$2" trim 0 "$3" remix 1; }
else
  CONF="$HOME/.config/com.syncall.app"
  SRC=test_a.monitor B=test_b C=test_c
  sox -q -r 48000 -c 2 -n "$OUT/tone.wav" synth 30 sine 440 vol 0.5
  play() { timeout "$1" paplay --device=test_a "$OUT/tone.wav" || true; }
  record() { timeout "$3" parecord --device="$1.monitor" --rate=48000 --channels=1 --file-format=wav "$2" || true; }
fi

row() { printf '{"uid":"%s","deviceId":"%s","deviceName":"%s","enabled":true,"volume":100,"muted":%s,"delayMs":0,"bassDb":0,"trebleDb":0,"channelMode":"stereo"}' "$1" "$2" "$2" "$3"; }
start_app() { # $1 = is output C muted?
  mkdir -p "$CONF"
  printf '{"schemaVersion":2,"sourceId":"%s","sourceName":"%s","autoStart":true,"includeVirtual":true,"masterVolume":100,"outputs":[%s,%s]}' \
    "$SRC" "$SRC" "$(row b "$B" false)" "$(row c "$C" "$1")" > "$CONF/$ID"
  "$APP" > "$OUT/app.log" 2>&1 & PID=$!
  sleep 8
  kill -0 "$PID" || { echo "FAIL: the app exited"; cat "$OUT/app.log"; exit 1; }
}
stop_app() { [ -z "$PID" ] || { kill "$PID" 2>/dev/null || true; wait "$PID" 2>/dev/null || true; }; PID=""; }
trap stop_app EXIT
PID=""

value() { sox "$1" -n stat 2>&1 | awk -F: -v key="$2" '$1 ~ key { gsub(/ /, "", $2); v = $2 } END { print v }'; }
listen_to() { # name, expected (tone|silence)
  play 6 & local player=$!
  sleep 2
  record "$1" "$OUT/rec.wav" 3
  wait "$player" || true
  local rms freq; rms=$(value "$OUT/rec.wav" "^RMS.*amplitude"); freq=$(value "$OUT/rec.wav" "^Rough")
  echo "$1: level $rms, frequency $freq Hz (expected $2)"
  if [ "$2" = tone ]; then
    awk -v r="$rms" -v f="$freq" 'BEGIN { exit !(r > 0.2 && f > 425 && f < 455) }' || { echo "FAIL"; exit 1; }
  else
    awk -v r="$rms" 'BEGIN { exit !(r < 0.001) }' || { echo "FAIL"; exit 1; }
  fi
}

echo "== without the app, nothing may reach B"; listen_to "$B" silence
echo "== routing to B and C"; start_app false; listen_to "$B" tone; listen_to "$C" tone; stop_app
echo "== C muted"; start_app true; listen_to "$B" tone; listen_to "$C" silence; stop_app
echo "PASS"
