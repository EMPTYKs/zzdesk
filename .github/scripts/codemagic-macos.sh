#!/usr/bin/env bash
# Manual Apple Silicon macOS build, mirroring the existing arm64 CI.
set -euo pipefail
cd "${CM_BUILD_DIR:-$(git rev-parse --show-toplevel)}"
repo="$PWD"
: "${ZZDESK_RUST:=1.81}"
: "${ZZDESK_VCPKG_COMMIT:=9e593bb18ea69cc5095e012465dcd675a822ed0d}"
root="$HOME/.zzdesk-codemagic"
export VCPKG_ROOT="$root/vcpkg"
export VCPKG_DOWNLOADS="$root/vcpkg-downloads"
export VCPKG_BINARY_SOURCES="clear;files,$root/vcpkg-archives,readwrite"
export PATH="$root/tools/bin:$HOME/.cargo/bin:$PATH"
export RUSTUP_TOOLCHAIN="$ZZDESK_RUST"
export CARGO_BUILD_JOBS=4 COCOAPODS_DISABLE_STATS=true MACOSX_DEPLOYMENT_TARGET=12.3
mkdir -p "$root/tools/bin" "$root/vcpkg-archives" "$VCPKG_DOWNLOADS"

case "${1:-}" in
prepare)
    test "$(uname -s)" = Darwin
    test "$(uname -m)" = arm64
    xcodebuild -version
    xcrun --sdk macosx --show-sdk-path
    flutter --version | grep -F 'Flutter 3.44.9'
    pod --version
    git rev-parse HEAD
    test -f libs/hbb_common/Cargo.toml
    test -f Cargo.lock
    if ! "$root/tools/bin/nasm" -v 2>/dev/null | grep -q '2.16.03'; then
        tmp="$(mktemp -d)"
        curl -fL --retry 3 https://www.nasm.us/pub/nasm/releasebuilds/2.16.03/macosx/nasm-2.16.03-macosx.zip -o "$tmp/nasm.zip"
        echo "0d29bcd8a5fc617333f4549c7c1f93d1866a4a0915c40359e0a8585bb1a5aa75  $tmp/nasm.zip" | shasum -a 256 -c -
        unzip -q "$tmp/nasm.zip" -d "$tmp"
        install -m 755 "$tmp/nasm-2.16.03/nasm" "$root/tools/bin/nasm"
    fi
    for t in yasm automake autoconf cmake ninja pkg-config; do
        command -v "$t" >/dev/null || HOMEBREW_NO_AUTO_UPDATE=1 brew install "$t"
    done
    command -v glibtoolize >/dev/null || HOMEBREW_NO_AUTO_UPDATE=1 brew install libtool
    HOMEBREW_NO_AUTO_UPDATE=1 brew install gnu-sed
    python3 -m venv "$root/python"
    "$root/python/bin/python" -m pip install --disable-pip-version-check setuptools
    if ! command -v rustup >/dev/null; then
        env -u RUSTUP_TOOLCHAIN sh -c 'curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none'
    fi
    rustup toolchain install "$ZZDESK_RUST" --profile minimal --component rustfmt --target aarch64-apple-darwin
    rustup toolchain install 1.75 --profile minimal --component rustfmt
    rustc --version
    if [ ! -d "$VCPKG_ROOT/.git" ]; then
        git clone --filter=blob:none --no-checkout https://github.com/microsoft/vcpkg.git "$VCPKG_ROOT"
    fi
    git -C "$VCPKG_ROOT" checkout --detach "$ZZDESK_VCPKG_COMMIT"
    test "$(git -C "$VCPKG_ROOT" rev-parse HEAD)" = "$ZZDESK_VCPKG_COMMIT"
    "$VCPKG_ROOT/bootstrap-vcpkg.sh" -disableMetrics
    export PATH="$root/python/bin:$PATH"
    "$VCPKG_ROOT/vcpkg" install --triplet arm64-osx --host-triplet arm64-osx --x-install-root="$VCPKG_ROOT/installed"
    test -s "$VCPKG_ROOT/installed/arm64-osx/lib/libaom.a"
    for archive in "$VCPKG_ROOT/installed/arm64-osx/lib/"*.a; do
        test -s "$archive"
        xcrun lipo -archs "$archive" | grep -Fx arm64
        xcrun otool -l "$archive" | awk -v archive="$archive" '
            $1 == "cmd" && $2 == "LC_VERSION_MIN_MACOSX" { mac++ }
            $1 == "cmd" && $2 ~ /^LC_VERSION_MIN_/ && $2 != "LC_VERSION_MIN_MACOSX" { bad++ }
            $1 == "platform" {
                platform = toupper($2)
                if (platform == "1" || platform == "MACOS" || platform == "PLATFORM_MACOS") mac++
                else bad++
            }
            END { if (bad || !mac) { print archive ": wrong Mach-O platform" > "/dev/stderr"; exit 1 } }'
    done
    ;;
bridge)
    export PATH="$(brew --prefix gnu-sed)/libexec/gnubin:$PATH"
    flutter --version | grep -F 'Flutter 3.44.9'
    flutter config --no-enable-swift-package-manager
    flutter_root="$(python3 -c 'import pathlib,shutil; print(pathlib.Path(shutil.which("flutter")).resolve().parents[1])')"
    sed -i 's/^[[:space:]]*_setFramesEnabledState(false);/\/\/_setFramesEnabledState(false);/' "$flutter_root/packages/flutter/lib/src/scheduler/binding.dart"
    bash .github/patches/apply_flutter_3.44_source_patches.sh
    (cd flutter && flutter pub get --enforce-lockfile)
    export RUSTUP_TOOLCHAIN=1.75
    if ! "$root/tools/bin/cargo-expand" --version 2>/dev/null | grep -Fq '1.0.95'; then
        cargo install cargo-expand --version 1.0.95 --locked --root "$root/tools"
    fi
    if ! "$root/tools/bin/flutter_rust_bridge_codegen" --version 2>/dev/null | grep -Fq '1.80.1'; then
        cargo install flutter_rust_bridge_codegen --version 1.80.1 --features uuid --locked --root "$root/tools"
    fi
    flutter_rust_bridge_codegen --rust-input ./src/flutter_ffi.rs --dart-output ./flutter/lib/generated_bridge.dart --c-output ./flutter/macos/Runner/bridge_generated.h
    cp flutter/macos/Runner/bridge_generated.h flutter/ios/Runner/bridge_generated.h
    for f in src/bridge_generated.rs src/bridge_generated.io.rs flutter/lib/generated_bridge.dart flutter/lib/generated_bridge.freezed.dart flutter/macos/Runner/bridge_generated.h; do
        test -s "$f"
    done
    ;;
package)
    export PATH="$root/python/bin:$(brew --prefix gnu-sed)/libexec/gnubin:$PATH"
    flutter --version | grep -F 'Flutter 3.44.9'
    # The existing arm64 workflow sets the same minimum across Xcode, pods and Rust.
    sed -i 's/MACOSX_DEPLOYMENT_TARGET=[0-9]*\.[0-9]*/MACOSX_DEPLOYMENT_TARGET=12.3/' build.py
    sed -i "s/platform :osx, '.*'/platform :osx, '12.3'/" flutter/macos/Podfile
    sed -i 's/osx_minimum_system_version = "[0-9]*\.[0-9]*"/osx_minimum_system_version = "12.3"/' Cargo.toml
    sed -i 's/MACOSX_DEPLOYMENT_TARGET = [0-9]*\.[0-9]*;/MACOSX_DEPLOYMENT_TARGET = 12.3;/' flutter/macos/Runner.xcodeproj/project.pbxproj
    (cd flutter && flutter pub get --enforce-lockfile)
    python3 build.py --flutter --hwcodec --unix-file-copy-paste --screencapturekit
    app="$repo/flutter/build/macos/Build/Products/Release/ZZDesk.app"
    test -d "$app"
    test "$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$app/Contents/Info.plist")" = com.zzk.zzdesk
    executable="$(/usr/libexec/PlistBuddy -c 'Print CFBundleExecutable' "$app/Contents/Info.plist")"
    xcrun lipo -archs "$app/Contents/MacOS/$executable" | grep -Fx arm64
    test -s "$app/Contents/MacOS/service"
    test -s "$app/Contents/Frameworks/liblibzzdesk.dylib"
    xcrun lipo -archs "$app/Contents/Frameworks/liblibzzdesk.dylib" | grep -Fx arm64
    # build.py copies service into the app after Flutter signs it.
    bash .github/scripts/sign-macos-app.sh "$app" - flutter/macos/Runner/Release.entitlements
    mkdir -p "$repo/dist"
    stage="$(mktemp -d)"
    ditto "$app" "$stage/ZZDesk.app"
    ln -s /Applications "$stage/Applications"
    hdiutil create -volname ZZDesk -srcfolder "$stage" -format UDZO "$repo/dist/ZZDesk-macos-arm64-unnotarized.dmg"
    hdiutil verify "$repo/dist/ZZDesk-macos-arm64-unnotarized.dmg"
    (cd dist && shasum -a 256 ZZDesk-macos-arm64-unnotarized.dmg > SHA256SUMS.txt)
    git rev-parse HEAD > dist/SOURCE_COMMIT.txt
    ;;
*)
    echo "Usage: $0 {prepare|bridge|package}" >&2
    exit 2
    ;;
esac