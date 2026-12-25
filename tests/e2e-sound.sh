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
  record() { sox -q --buffer 32768 -t coreaudio "$1" -r 48000 -b 16 -c 1 "$2" trim 0 "$3" remix 1; }
  wait_ready() { sleep 8; }
else
  CONF="$HOME/.config/com.syncall.app"
  SRC=test_a.monitor B=test_b C=test_c
  sox -q -r 48000 -c 2 -n "$OUT/tone.wav" synth 30 sine 440 vol 0.5
  play() { timeout "$1" paplay --device=test_a "$OUT/tone.wav" || true; }
  record() { timeout "$3" parecord --device="$1.monitor" --rate=48000 --channels=1 --file-format=wav "$2" || true; }
  wait_ready() { # until both outputs are open, at most 40 s
    for _ in $(seq 40); do [ "$(pactl list short sink-inputs | wc -l)" -ge "$ROUTED" ] && break; sleep 1; done
    sleep 1
    echo "streams: $(pactl list short sink-inputs | wc -l) playing, $(pactl list short source-outputs | wc -l) recording"
  }
fi

row() { printf '{"uid":"%s","deviceId":"%s","deviceName":"%s","enabled":true,"volume":100,"muted":%s,"delayMs":0,"bassDb":0,"trebleDb":0,"channelMode":"stereo"}' "$1" "$2" "$2" "$3"; }
start_app() { # $1 = is output C muted?
  mkdir -p "$CONF"
  printf '{"schemaVersion":2,"sourceId":"%s","sourceName":"%s","autoStart":true,"includeVirtual":true,"masterVolume":100,"outputs":[%s,%s]}' \
    "$SRC" "$SRC" "$(row b "$B" false)" "$(row c "$C" "$1")" > "$CONF/$ID"
  "$APP" > "$OUT/app.log" 2>&1 & PID=$!
  wait_ready
  kill -0 "$PID" || { echo "FAIL: the app exited"; cat "$OUT/app.log"; exit 1; }
}
stop_app() { [ -z "$PID" ] || { kill "$PID" 2>/dev/null || true; wait "$PID" 2>/dev/null || true; }; PID=""; }
finish() { code=$?; stop_app; [ "$code" = 0 ] || { echo "app log:"; tail -n 15 "$OUT/app.log" 2>/dev/null || true; }; }
trap finish EXIT
PID=""
ROUTED=2

# Prints: level, pitch in Hz, and how much of the recording is a gap (in percent).
analyse() {
  python3 - "$1" <<'PY'
import array, statistics, sys, wave
w = wave.open(sys.argv[1]); rate = w.getframerate()
x = array.array("h", w.readframes(rate * 60)); x = x[: len(x) // 480 * 480]
if not x: sys.exit("empty recording")
level = (sum(v * v for v in x) / len(x)) ** 0.5 / 32768
peaks = [max(map(abs, x[i : i + 240])) for i in range(0, len(x), 240)]  # 5 ms windows
gaps = 100 * sum(p < 300 for p in peaks) / len(peaks)
up = [i for i in range(1, len(x)) if x[i - 1] < 0 <= x[i]]
periods = [b - a for a, b in zip(up, up[1:])]
print(f"{level:.3f} {rate / statistics.mean(sorted(periods)[len(periods)//4 : -len(periods)//4]) if len(periods) > 8 else 0:.0f} {gaps:.1f}")
PY
}

CONTROL=0
listen_to() { # name, expected (tone|silence|control)
  play 6 & local player=$!
  sleep 2
  record "$1" "$OUT/rec.wav" 3
  wait "$player" || true
  local level pitch gaps; read -r level pitch gaps <<< "$(analyse "$OUT/rec.wav")"
  echo "$1: level $level, pitch $pitch Hz, gaps $gaps % (expected $2)"
  case "$2" in
    control) CONTROL=$gaps ;;
    tone) awk -v l="$level" -v p="$pitch" -v g="$gaps" -v c="$CONTROL" \
      'BEGIN { exit !(l > 0.3 && p > 435 && p < 445 && g <= c + 5) }' || { echo FAIL; exit 1; } ;;
    silence) awk -v l="$level" 'BEGIN { exit !(l < 0.001) }' || { echo FAIL; exit 1; } ;;
  esac
}

echo "== without the app: the tone itself, and nothing on B"; listen_to "${SRC%.monitor}" control; listen_to "$B" silence
echo "== routing to B and C"; start_app false; listen_to "$B" tone; listen_to "$C" tone; stop_app
echo "== C muted"; start_app true; listen_to "$B" tone; listen_to "$C" silence; stop_app
echo "PASS"
