#!/usr/bin/env bash
# Shadow Mode visibility test on macOS.
# Compares launch methods and reports on-screen Chrome windows scoped to test profile.
set -euo pipefail

CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
SWIFT_COUNT='import Cocoa
let profile = CommandLine.arguments[1]
let opts: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
let list = CGWindowListCopyWindowInfo(opts, kCGNullWindowID) as? [[String: Any]] ?? []
var count = 0
for w in list {
    guard let owner = w[kCGWindowOwnerName as String] as? String, owner == "Google Chrome" else { continue }
    guard let pid = w[kCGWindowOwnerPID as String] as? Int32 else { continue }
    let task = Process()
    task.launchPath = "/bin/ps"
    task.arguments = ["-p", String(pid), "-o", "command="]
    let pipe = Pipe()
    task.standardOutput = pipe
    try? task.run()
    task.waitUntilExit()
    let data = pipe.fileHandleForReading.readDataToEndOfFile()
    let cmd = String(data: data, encoding: .utf8) ?? ""
    if !cmd.contains(profile) { continue }
    let bounds = w[kCGWindowBounds as String] as? [String: CGFloat] ?? [:]
    let w = bounds["Width"] ?? 0
    let h = bounds["Height"] ?? 0
    if w < 50 || h < 50 { continue }
    count += 1
    print("VISIBLE pid=\(pid) size=\(Int(w))x\(Int(h))")
}
print("COUNT=\(count)")
'

count_visible() {
  local profile="$1"
  swift -e "$SWIFT_COUNT" "$profile" 2>/dev/null | tee /dev/stderr | grep '^COUNT=' | cut -d= -f2
}

main_pid_for_profile() {
  local profile="$1"
  ps ax -o pid=,command= | grep "$profile" | grep -v Helper | grep -v crashpad | grep "Google Chrome" | head -1 | awk '{print $1}'
}

kill_profile() {
  local profile="$1"
  pkill -f "$profile" 2>/dev/null || true
  sleep 1
}

sample_visibility() {
  local label="$1"
  local profile="$2"
  shift 2
  echo ""
  echo "========== $label =========="
  echo "profile: $profile"
  for t in 0 1 2 3 5 8; do
    if [ "$t" -gt 0 ]; then sleep "$t"; fi
    # re-sample at absolute times from start: sleep cumulative handled below
    :
  done
}

run_test() {
  local label="$1"
  shift
  local TMP
  TMP=$(mktemp -d)
  local UD="$TMP/profile"
  mkdir -p "$UD"

  echo ""
  echo "========== $label =========="
  echo "profile: $UD"

  "$@" "$UD" &
  local launcher_pid=$!

  local max=0
  local t=0
  while [ "$t" -le 10 ]; do
    sleep 1
    t=$((t + 1))
    local c
    c=$(count_visible "$UD" 2>/dev/null | tail -1 || echo 0)
    [ -z "$c" ] && c=0
    echo "  t=${t}s visible_windows=$c main_pid=$(main_pid_for_profile "$UD" || echo none)"
    if [ "$c" -gt "$max" ]; then max=$c; fi
    # stop early if profile dead
    if ! pgrep -f "$UD" >/dev/null 2>&1; then
      echo "  (profile processes exited early)"
      break
    fi
  done

  kill_profile "$UD"
  rm -rf "$TMP"

  if [ "$max" -eq 0 ]; then
    echo "  RESULT: PASS (no visible windows)"
  else
    echo "  RESULT: FAIL (saw $max on-screen window(s))"
  fi
  echo "$max"
}

launch_direct_start_minimized() {
  local UD="$1"
  "$CHROME" \
    --user-data-dir="$UD" \
    --no-first-run --no-default-browser-check \
    --start-minimized \
    --window-size=1280,720 \
    "https://www.google.com"
}

launch_direct_no_minimize() {
  local UD="$1"
  "$CHROME" \
    --user-data-dir="$UD" \
    --no-first-run --no-default-browser-check \
    --window-size=1280,720 \
    "https://www.google.com"
}

launch_open_jn() {
  local UD="$1"
  open -jn -a "Google Chrome" --args \
    --user-data-dir="$UD" \
    --no-first-run --no-default-browser-check \
    --window-size=1280,720 \
    "https://www.google.com"
}

launch_open_jn_full_stealth() {
  local UD="$1"
  open -jn -a "Google Chrome" --args \
    --user-data-dir="$UD" \
    --no-first-run --no-default-browser-check \
    --disable-features=IsolateOrigins,site-per-process \
    --window-size=1280,720 \
    --hide-scrollbars \
    --ignore-certificate-errors \
    --allow-insecure-localhost \
    "https://www.google.com"
}

echo "=== Shadow visibility matrix (existing Chrome may be running) ==="
echo "Existing Chrome PIDs: $(pgrep -c 'Google Chrome' 2>/dev/null || echo 0)"

r1=$(run_test "A: direct spawn + --start-minimized" launch_direct_start_minimized)
sleep 2
r2=$(run_test "B: direct spawn (no minimize)" launch_direct_no_minimize)
sleep 2
r3=$(run_test "C: open -jn new hidden instance" launch_open_jn)
sleep 2
r4=$(run_test "D: open -jn + stealth-ish flags" launch_open_jn_full_stealth)

echo ""
echo "=== SUMMARY ==="
echo "A direct+start-minimized: $([ "$r1" -eq 0 ] && echo PASS || echo "FAIL ($r1 visible)")"
echo "B direct no minimize:     $([ "$r2" -eq 0 ] && echo PASS || echo "FAIL ($r2 visible)")"
echo "C open -jn:               $([ "$r3" -eq 0 ] && echo PASS || echo "FAIL ($r3 visible)")"
echo "D open -jn + stealth:     $([ "$r4" -eq 0 ] && echo PASS || echo "FAIL ($r4 visible)")"
