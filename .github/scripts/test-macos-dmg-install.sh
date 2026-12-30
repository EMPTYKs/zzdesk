#!/usr/bin/env bash
# Launch a DMG exactly as delivered. No xattr stripping or Gatekeeper changes.
set -euo pipefail
dmg="$1"
app="$2"
entitlements="$3"
evidence="$4"
[[ "$app" == /Applications/ZZDesk.app ]]
test ! -e "$app"
mkdir -p "$evidence"
exec > >(tee "$evidence/install.log") 2>&1
mount="$(mktemp -d)"
pid=""
cleanup() {
  if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; fi
  hdiutil detach "$mount" >/dev/null 2>&1 || true
  rmdir "$mount" 2>/dev/null || true
}
trap cleanup EXIT
sw_vers
uname -m
install() {
  test ! -e "$app"
  mkdir -p "$mount"
  hdiutil attach -readonly -nobrowse -mountpoint "$mount" "$dmg"
  test -d "$mount/ZZDesk.app"
  test "$(readlink "$mount/Applications")" = /Applications
  ditto "$mount/ZZDesk.app" "$app"
  hdiutil detach "$mount"
  bash "$(dirname "$0")/verify-macos-adhoc-app.sh" "$app" "$entitlements"
  echo "Expected Gatekeeper status for ad-hoc, not notarized:"
  spctl --assess --type execute --verbose=2 "$app" || true
}
# Inspect window ownership through Apple's CoreGraphics. No accessibility,
# screen recording or system configuration permissions are requested.
cat > "$evidence/window.swift" <<'SWIFT'
import CoreGraphics
import Foundation
let pid = Int(CommandLine.arguments[1])!
let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
let own = windows.filter { w in
    guard (w[kCGWindowOwnerPID as String] as? Int) == pid,
          (w[kCGWindowLayer as String] as? Int) == 0,
          let bounds = w[kCGWindowBounds as String] as? [String: Any],
          let width = bounds["Width"] as? Double,
          let height = bounds["Height"] as? Double else { return false }
    return width > 64 && height > 64
}
if own.isEmpty { exit(1) }
print("Visible main-level application window: \(own.count)")
SWIFT
xcrun swiftc "$evidence/window.swift" -o "$evidence/check-window"
touch "$evidence/start-marker"
launch() {
  local round="$1" executable pattern window_found
  executable=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$app/Contents/Info.plist")
  pattern="^${app}/Contents/MacOS/${executable}( |$)"
  pid=""
  open -n -a "$app"
  for i in {1..30}; do
    pid="$(pgrep -f "$pattern" | head -n 1 || true)"
    [[ -n "$pid" ]] && break
    sleep 1
  done
  test -n "$pid"
  window_found=false
  for i in {1..30}; do
    kill -0 "$pid"
    if "$evidence/check-window" "$pid"; then window_found=true; break; fi
    sleep 1
  done
  test "$window_found" = true
  sleep 30
  kill -0 "$pid"
  ps -p "$pid" -o pid,etime,command
  echo "Launch $round: normal LaunchServices open, visible window, live process."
  kill "$pid"
  for i in {1..15}; do
    if ! kill -0 "$pid" 2>/dev/null; then break; fi
    sleep 1
  done
  if kill -0 "$pid" 2>/dev/null; then
    echo "ZZDesk did not terminate cleanly" >&2
    exit 1
  fi
  pid=""
  local report
  report="$(find "$HOME/Library/Logs/DiagnosticReports" -maxdepth 1 -type f -newer "$evidence/start-marker" -name 'ZZDesk*.ips' -print 2>/dev/null || true)"
  if [[ -n "$report" ]]; then
    printf '%s\n' "$report"
    echo "ZZDesk crash report detected" >&2
    exit 1
  fi
}
install
launch 1
# Reinstall only on this disposable CI runner, never on a user machine.
rm -rf -- /Applications/ZZDesk.app
install
launch 2
echo "INSTALL TEST OK: actual DMG, clean copy to /Applications, verified nested signatures and exact entitlements, uninstall/reinstall, two visible successful launches."
