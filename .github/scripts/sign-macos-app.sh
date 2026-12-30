#!/usr/bin/env bash

set -euo pipefail

app_path=$1
identity=$2
entitlements=$3

sign_args=(--force --options runtime --sign "$identity")
main_entitlements="$entitlements"
if [[ "$identity" != "-" ]]; then
  sign_args+=(--timestamp)
else
  # An ad-hoc signature has no TeamIdentifier. Hardened Runtime's library
  # validation otherwise rejects our own ad-hoc signed private Flutter
  # frameworks on newer macOS releases. Retain runtime protections; use only
  # Apple's narrowly scoped library-validation exception for this unsigned-team
  # main app, not the service, and never alter Developer ID entitlements.
  entitlement_dir="$(mktemp -d)"
  trap 'rm -f "$entitlement_dir/main.entitlements"; rmdir "$entitlement_dir"' EXIT
  main_entitlements="$entitlement_dir/main.entitlements"
  cp "$entitlements" "$main_entitlements"
  /usr/libexec/PlistBuddy -c 'Add :com.apple.security.cs.disable-library-validation bool true' "$main_entitlements"
  plutil -lint "$main_entitlements"
fi

frameworks_path="$app_path/Contents/Frameworks"
if [[ -d "$frameworks_path" ]]; then
  while IFS= read -r -d '' code; do
    if file -b "$code" | grep -q 'Mach-O'; then
      codesign "${sign_args[@]}" "$code"
    fi
  done < <(find "$frameworks_path" -type f -print0)

  while IFS= read -r -d '' framework; do
    codesign "${sign_args[@]}" "$framework"
  done < <(find "$frameworks_path" -depth -type d -name '*.framework' -print0)
fi

service_path="$app_path/Contents/MacOS/service"
if [[ -f "$service_path" ]]; then
  codesign "${sign_args[@]}" "$service_path"
fi

codesign "${sign_args[@]}" --generate-entitlement-der \
  --entitlements "$main_entitlements" "$app_path"
codesign --verify --deep --strict --verbose=2 "$app_path"

actual_entitlements=$(codesign -d --entitlements :- "$app_path" 2>/dev/null)
audio_input=$(plutil -extract 'com\.apple\.security\.device\.audio-input' raw - \
  <<<"$actual_entitlements")
if [[ "$audio_input" != "true" ]]; then
  echo "Missing com.apple.security.device.audio-input entitlement" >&2
  exit 1
fi

if [[ "$identity" == "-" ]]; then
  bash "$(dirname "$0")/verify-macos-adhoc-app.sh" "$app_path" "$entitlements"
fi
