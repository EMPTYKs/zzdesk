#!/usr/bin/env bash
# Reproduce zzdesk-ios-manual.yml and bridge.yml without GitHub-specific actions.
set -euo pipefail
cd "${CM_BUILD_DIR:-$(git rev-parse --show-toplevel)}"
repo="$PWD"
: "${ZZDESK_RUST:=1.75}"
: "${ZZDESK_IOS_FEATURES:=flutter,hwcodec}"
: "${ZZDESK_VCPKG_COMMIT:=9e593bb18ea69cc5095e012465dcd675a822ed0d}"
root="$HOME/.zzdesk-codemagic"
export VCPKG_ROOT="$root/vcpkg"
export VCPKG_DOWNLOADS="$root/vcpkg-downloads"
export VCPKG_BINARY_SOURCES="clear;files,$root/vcpkg-archives,readwrite"
export PATH="$root/tools/bin:$HOME/.cargo/bin:$PATH"
export RUSTUP_TOOLCHAIN="$ZZDESK_RUST"
export CARGO_BUILD_JOBS=4
export COCOAPODS_DISABLE_STATS=true
mkdir -p "$root/tools/bin" "$root/vcpkg-archives" "$VCPKG_DOWNLOADS"

# Detect the actual Mach-O platform, not merely the ARM64 architecture.
# CMake can otherwise emit native macOS objects on Apple Silicon even with
# the iOS triplet. Check target static archives before the costly Rust phase.
verify_ios_archive() {
    local archive="$1"
    xcrun lipo -archs "$archive" | grep -Fx arm64
    xcrun otool -l "$archive" | awk -v archive="$archive" '
        $1 == "cmd" && $2 == "LC_VERSION_MIN_IPHONEOS" { ios++ }
        $1 == "cmd" && $2 ~ /^LC_VERSION_MIN_/ && $2 != "LC_VERSION_MIN_IPHONEOS" {
            print archive ": unexpected " $2 > "/dev/stderr"; bad++
        }
        $1 == "platform" {
            platform = toupper($2)
            if (platform == "2" || platform == "IOS" || platform == "PLATFORM_IOS") ios++
            else { print archive ": unexpected Mach-O platform " $2 > "/dev/stderr"; bad++ }
        }
        END {
            if (bad || !ios) {
                print archive ": failed iOS device platform check" > "/dev/stderr"
                exit 1
            }
        }'
    echo "Verified iOS ARM64 archive: $archive"
}

case "${1:-}" in
prepare)
    test "$(uname -s)" = Darwin
    test "$(uname -m)" = arm64
    xcodebuild -version
    xcrun --sdk iphoneos --show-sdk-path
    flutter --version
    flutter --version | grep -F 'Flutter 3.24.5'
    pod --version
    git rev-parse HEAD
    test -f libs/hbb_common/Cargo.toml
    test -f flutter/ios/Podfile.lock
    test -f Cargo.lock
    test -f vcpkg.json

    # Match the repository's pinned assembler; avoid NASM 3.x CLI changes.
    if ! "$root/tools/bin/nasm" -v 2>/dev/null | grep -q '2.16.03'; then
        tmp="$(mktemp -d)"
        curl -fL --retry 3 https://www.nasm.us/pub/nasm/releasebuilds/2.16.03/macosx/nasm-2.16.03-macosx.zip -o "$tmp/nasm.zip"
        echo "0d29bcd8a5fc617333f4549c7c1f93d1866a4a0915c40359e0a8585bb1a5aa75  $tmp/nasm.zip" | shasum -a 256 -c -
        unzip -q "$tmp/nasm.zip" -d "$tmp"
        install -m 755 "$tmp/nasm-2.16.03/nasm" "$root/tools/bin/nasm"
    fi
    nasm -v
    nasm -v | grep '2.16.03'
    for t in yasm automake autoconf cmake ninja pkg-config; do
        command -v "$t" >/dev/null || HOMEBREW_NO_AUTO_UPDATE=1 brew install "$t"
    done
    command -v glibtoolize >/dev/null || HOMEBREW_NO_AUTO_UPDATE=1 brew install libtool
    # Homebrew Python is externally managed: avoid changing the system Python.
    python3 -m venv "$root/python"
    "$root/python/bin/python" -m pip install --disable-pip-version-check setuptools

    if ! command -v rustup >/dev/null; then
        env -u RUSTUP_TOOLCHAIN sh -c 'curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none'
    fi
    rustup toolchain install "$ZZDESK_RUST" --profile minimal --component rustfmt --target aarch64-apple-ios
    rustc --version
    rustup target list --installed | grep -Fx aarch64-apple-ios

    # Clone with full commit history for vcpkg's version registry; defer blobs.
    if [ ! -d "$VCPKG_ROOT/.git" ]; then
        git clone --filter=blob:none --no-checkout https://github.com/microsoft/vcpkg.git "$VCPKG_ROOT"
    fi
    git -C "$VCPKG_ROOT" checkout --detach "$ZZDESK_VCPKG_COMMIT"
    test "$(git -C "$VCPKG_ROOT" rev-parse HEAD)" = "$ZZDESK_VCPKG_COMMIT"
    "$VCPKG_ROOT/bootstrap-vcpkg.sh" -disableMetrics
    export PATH="$root/python/bin:$PATH"
    # Keep host tooling (macOS) separate from the iOS device archives.
    # The checked-in triplet explicitly pins iphoneos rather than relying
    # on the pinned vcpkg iOS toolchain's unspecified arm64 SDK default.
    "$VCPKG_ROOT/vcpkg" install --triplet arm64-ios --host-triplet arm64-osx \
        --x-install-root="$VCPKG_ROOT/installed"
    ios_libs="$VCPKG_ROOT/installed/arm64-ios/lib"
    test -s "$ios_libs/libaom.a"
    for archive in "$ios_libs"/*.a; do
        test -s "$archive"
        verify_ios_archive "$archive"
    done
    ;;
bridge)
    # The project's upstream bridge pipeline uses Flutter 3.22.3 plus a
    # temporary compatible lockfile, independently of the final app SDK.
    bridge_flutter="$root/tools/flutter-3.22.3"
    if [ ! -x "$bridge_flutter/bin/flutter" ]; then
        git clone --depth 1 --branch 3.22.3 https://github.com/flutter/flutter.git "$bridge_flutter"
    fi
    export PATH="$bridge_flutter/bin:$PATH"
    flutter --version | grep -F 'Flutter 3.22.3'
    toolroot="$root/tools"
    if ! "$toolroot/bin/cargo-expand" --version 2>/dev/null | grep -Fq '1.0.95'; then
        cargo install cargo-expand --version 1.0.95 --locked --root "$toolroot"
    fi
    if ! "$toolroot/bin/flutter_rust_bridge_codegen" --version 2>/dev/null | grep -Fq '1.80.1'; then
        cargo install flutter_rust_bridge_codegen --version 1.80.1 --features uuid --locked --root "$toolroot"
    fi
    saved="$(mktemp -d)"
    cp flutter/pubspec.yaml flutter/pubspec.lock "$saved/"
    restore_pubspec() {
        cp "$saved/pubspec.yaml" "$saved/pubspec.lock" "$repo/flutter/"
    }
    trap restore_pubspec EXIT
    python3 -c 'from pathlib import Path; p=Path("flutter/pubspec.yaml"); p.write_text(p.read_text().replace("extended_text: 14.0.0", "extended_text: 13.0.0"))'
    git apply --check .github/patches/flutter_3.22_bridge_pubspec.lock.diff
    git apply .github/patches/flutter_3.22_bridge_pubspec.lock.diff
    (cd flutter && flutter pub get --enforce-lockfile)
    flutter_rust_bridge_codegen --rust-input ./src/flutter_ffi.rs --dart-output ./flutter/lib/generated_bridge.dart --c-output ./flutter/macos/Runner/bridge_generated.h
    cp flutter/macos/Runner/bridge_generated.h flutter/ios/Runner/bridge_generated.h
    for f in src/bridge_generated.rs src/bridge_generated.io.rs flutter/lib/generated_bridge.dart flutter/lib/generated_bridge.freezed.dart flutter/ios/Runner/bridge_generated.h; do
        test -s "$f"
    done
    ;;
native)
    export PATH="$root/python/bin:$PATH"
    # Keep the original Codemagic profile unless CI explicitly opts into the
    # existing ZZLink transport feature; never change runtime defaults here.
    case "$ZZDESK_IOS_FEATURES" in
        flutter,hwcodec|flutter,hwcodec,zzlink-ice-quic-experimental) ;;
        *) echo "Unsupported iOS feature profile" >&2; exit 2 ;;
    esac
    if [ "$ZZDESK_IOS_FEATURES" = flutter,hwcodec,zzlink-ice-quic-experimental ]; then
        # Cargo JSON messages expose the actual compiler artifact and its features;
        # the internal fingerprint layout is not a stable interface.
        mkdir -p "$repo/target"
        cargo build --locked --features "$ZZDESK_IOS_FEATURES" --release --target aarch64-apple-ios --lib \
            --message-format=json-render-diagnostics | tee "$repo/target/zzdesk-ios-cargo-artifacts.jsonl"
    else
        cargo build --locked --features "$ZZDESK_IOS_FEATURES" --release --target aarch64-apple-ios --lib
    fi
    test -s target/aarch64-apple-ios/release/liblibzzdesk.a
    xcrun lipo -archs target/aarch64-apple-ios/release/liblibzzdesk.a | grep -w arm64
    ;;
package)
    flutter --version | grep -F 'Flutter 3.24.5'
    # Resolve the actual executable location (Codemagic can expose a symlink).
    flutter_root="$(python3 -c 'import pathlib,shutil; print(pathlib.Path(shutil.which("flutter")).resolve().parents[1])')"
    patch="$repo/.github/patches/flutter_3.24.4_dropdown_menu_enableFilter.diff"
    if git -C "$flutter_root" apply --check "$patch"; then
        git -C "$flutter_root" apply "$patch"
    elif ! git -C "$flutter_root" apply --reverse --check "$patch"; then
        echo 'Flutter patch does not match pinned SDK' >&2
        exit 1
    fi
    (cd flutter && flutter pub get --enforce-lockfile && flutter build ios --release --no-codesign --dart-define=APP_NAME=ZZDesk)
    app="$repo/flutter/build/ios/iphoneos/Runner.app"
    test -d "$app"
    test -f "$app/Info.plist"
    test "$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$app/Info.plist")" = com.zzk.zzdesk
    executable="$(/usr/libexec/PlistBuddy -c 'Print CFBundleExecutable' "$app/Info.plist")"
    xcrun lipo -archs "$app/$executable" | grep -w arm64
    mkdir -p "$repo/dist"
    stage="$(mktemp -d)"
    mkdir "$stage/Payload"
    ditto "$app" "$stage/Payload/Runner.app"
    (cd "$stage" && zip -qry "$repo/dist/ZZDesk-ios-unsigned.ipa" Payload)
    unzip -tq "$repo/dist/ZZDesk-ios-unsigned.ipa"
    (cd dist && shasum -a 256 ZZDesk-ios-unsigned.ipa > SHA256SUMS.txt)
    git rev-parse HEAD > dist/SOURCE_COMMIT.txt
    ;;
*)
    echo "Usage: $0 {prepare|bridge|native|package}" >&2
    exit 2
    ;;
esac