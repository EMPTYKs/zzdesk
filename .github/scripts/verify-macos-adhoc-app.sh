#!/usr/bin/env bash
# Verify the actual ad-hoc signed app, including nested Mach-O code.
set -euo pipefail
app="$1"
expected_entitlements="$2"
executable=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$app/Contents/Info.plist")
main="$app/Contents/MacOS/$executable"
runtime_entitlements=$(codesign -d --entitlements :- "$app" 2>/dev/null)
python3 - "$expected_entitlements" "$runtime_entitlements" <<'PYVERIFY'
import plistlib, sys
with open(sys.argv[1], "rb") as f:
    expected = plistlib.load(f)
expected["com.apple.security.cs.disable-library-validation"] = True
actual = plistlib.loads(sys.argv[2].encode())
assert actual == expected, (sorted(actual), sorted(expected))
print("Verified exact original main app entitlements + only library-validation exception")
PYVERIFY
codesign --verify --deep --strict --verbose=2 "$app"

verify_code() {
  local code="$1" detail
  detail=$(codesign -d --verbose=4 "$code" 2>&1)
  echo "Code: $code"
  printf '%s\n' "$detail" | grep -E '^CodeDirectory|^Signature=|^TeamIdentifier='
  printf '%s\n' "$detail" | grep -E '^CodeDirectory.*flags=.*\(.*runtime.*\)'
  printf '%s\n' "$detail" | grep -Fx 'Signature=adhoc'
  printf '%s\n' "$detail" | grep -Fx 'TeamIdentifier=not set'
  xcrun dwarfdump --uuid "$code"
  codesign --verify --strict "$code"
}
verify_code "$main"
verify_code "$app/Contents/MacOS/service"
engine="$app/Contents/Frameworks/FlutterMacOS.framework/Versions/A/FlutterMacOS"
test -s "$engine"
verify_code "$engine"
while IFS= read -r -d '' code; do
  if file -b "$code" | grep -q 'Mach-O'; then
    verify_code "$code"
  fi
done < <(find "$app/Contents/Frameworks" -type f -print0)
# The standalone helper must not receive the main app's exception.
if codesign -d --entitlements :- "$app/Contents/MacOS/service" 2>/dev/null |
   grep -Fq 'com.apple.security.cs.disable-library-validation'; then
  echo "Unexpected library-validation exception on standalone service" >&2
  exit 1
fi
otool -L "$main" "$app/Contents/MacOS/service"
