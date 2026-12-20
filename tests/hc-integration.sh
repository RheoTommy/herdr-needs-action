#!/usr/bin/env bash
# Starts an isolated herdr-core session and hc-needs-action watcher, then drives
# OSC 7501 status transitions from a live terminal to verify herdr.needs_review.
#
# Usage: tests/hc-integration.sh HC_NEEDS_ACTION_BIN
# Needs hc and jq on PATH. Touches no herdr-core session but its own.
set -euo pipefail

watcher_bin=$(realpath "$1")
hc_bin=$(command -v hc)

# A short path: the socket lives under XDG_RUNTIME_DIR, and Unix socket paths
# are limited to about 100 bytes.
work=$(mktemp -d -t hcna.XXXXXX)
for name in $(env | grep -o '^HC_[A-Z_]*' || true); do
  unset "$name"
done
export HOME=$work XDG_CONFIG_HOME=$work/.config XDG_STATE_HOME=$work/.local/state \
  XDG_DATA_HOME=$work/.local/share XDG_RUNTIME_DIR=$work/run HC_SESSION=hcna-test
mkdir -p "$XDG_CONFIG_HOME" "$XDG_STATE_HOME" "$XDG_DATA_HOME" "$XDG_RUNTIME_DIR"

watcher_pid=""
cleanup() {
  if [[ -n "$watcher_pid" ]]; then
    kill "$watcher_pid" 2>/dev/null || true
    wait "$watcher_pid" 2>/dev/null || true
  fi
  hc server stop >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

fail() {
  echo "FAIL: $*" >&2
  echo "--- watcher.log ---" >&2
  cat "$work/watcher.log" >&2 || true
  echo "--- hc ls --all ---" >&2
  hc ls --all --json >&2 || true
  exit 1
}

label_of() {
  hc get --json "$1" | jq -r '.labels["herdr.needs_review"] // ""'
}

status_of() {
  hc get --json "$1" | jq -r '.status.state // ""'
}

wait_status() {
  local term=$1 expected=$2
  for _ in $(seq 100); do
    if [[ $(status_of "$term") == "$expected" ]]; then
      return
    fi
    sleep 0.05
  done
  fail "timed out waiting for $term status=$expected (got '$(status_of "$term")')"
}

wait_label() {
  local term=$1 expected=$2 desc=$3
  for _ in $(seq 100); do
    if [[ $(label_of "$term") == "$expected" ]]; then
      return
    fi
    sleep 0.05
  done
  fail "$desc: expected herdr.needs_review='$expected', got '$(label_of "$term")'"
}

assert_stays_label() {
  local term=$1 expected=$2 desc=$3
  sleep 0.3
  local actual
  actual=$(label_of "$term")
  [[ "$actual" == "$expected" ]] || fail "$desc: expected herdr.needs_review='$expected', got '$actual'"
}

spawn_osc_terminal() {
  local fifo=$1
  mkfifo "$fifo"
  # Open the FIFO read-write on fd 3 so repeated writes from the test script do
  # not send EOF to cat.
  hc run --bg --json sh -c 'exec 3<>"$1"; exec cat <&3' _ "$fifo" | jq -r .address
}

emit_state() {
  local fifo=$1 term=$2 state=$3
  printf '\033]7501;state=%s:app=claude\033\\' "$state" >"$fifo"
  wait_status "$term" "$state"
}

hc server start >/dev/null

"$watcher_bin" --hc "$hc_bin" >"$work/watcher.log" 2>&1 &
watcher_pid=$!
# Give the watcher a moment to subscribe before the first terminal starts.
sleep 0.3
kill -0 "$watcher_pid" 2>/dev/null || fail "watcher exited prematurely"

fifo1="$work/osc1.fifo"
t1=$(spawn_osc_terminal "$fifo1")

# 1. First seen idle -> unmarked.
emit_state "$fifo1" "$t1" idle
assert_stays_label "$t1" "" "an agent first seen idle"

# 2. working -> done -> marked.
emit_state "$fifo1" "$t1" working
emit_state "$fifo1" "$t1" done
wait_label "$t1" "1" "an agent that finished a turn (working -> done)"

# 3. Viewing (done -> idle) -> keeps mark.
emit_state "$fifo1" "$t1" idle
assert_stays_label "$t1" "1" "viewing the pane (done -> idle)"

# 4. Starting a new turn (-> working) -> clears mark.
emit_state "$fifo1" "$t1" working
wait_label "$t1" "" "starting a new turn (-> working)"

# 5. Declining a question (working -> blocked -> idle) -> not marked.
emit_state "$fifo1" "$t1" blocked
emit_state "$fifo1" "$t1" idle
assert_stays_label "$t1" "" "declining a question (blocked -> idle)"

# 6. Answering a question and finishing (working -> blocked -> working -> idle) -> marked.
emit_state "$fifo1" "$t1" working
emit_state "$fifo1" "$t1" blocked
emit_state "$fifo1" "$t1" working
emit_state "$fifo1" "$t1" idle
wait_label "$t1" "1" "finishing after a question (working -> blocked -> working -> idle)"

# 7. Error state (working -> error -> idle) -> marked and kept.
emit_state "$fifo1" "$t1" working
wait_label "$t1" "" "clearing mark before error test"
emit_state "$fifo1" "$t1" error
wait_label "$t1" "1" "stopping with an error (working -> error)"
emit_state "$fifo1" "$t1" idle
assert_stays_label "$t1" "1" "returning to idle after an error"

# 8. Manual clear and manual mark via hc label stay synced with watcher.
hc label "$t1" herdr.needs_review= >/dev/null
wait_label "$t1" "" "manual clear"
hc label "$t1" herdr.needs_review=1 >/dev/null
wait_label "$t1" "1" "manual mark"
emit_state "$fifo1" "$t1" idle
assert_stays_label "$t1" "1" "manual mark survives repeated idle"
emit_state "$fifo1" "$t1" working
wait_label "$t1" "" "manual mark is cleared on next working turn"

# 9. Reconnects after `hc server restart` and keeps tracking new transitions.
hc kill "$t1" >/dev/null 2>&1 || true
hc server restart >/dev/null
# Initial backoff is 500ms; wait briefly so the watcher resubscribes.
sleep 0.8
kill -0 "$watcher_pid" 2>/dev/null || fail "watcher exited after hc server restart"

fifo2="$work/osc2.fifo"
t2=$(spawn_osc_terminal "$fifo2")
emit_state "$fifo2" "$t2" working
emit_state "$fifo2" "$t2" done
wait_label "$t2" "1" "marking after hc server restart reconnect"

echo "hc-integration: all checks passed"
