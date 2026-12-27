# ZZDesk 打包流程

## 产物约定

打好的包统一放在仓库根目录：

- Windows 安装包：`zzdesk-<version>-install.exe`
- Android 正式 APK：`zzdesk-<version>.apk`

`<version>` 以 `Cargo.toml` / `flutter/pubspec.yaml` 为准。

## Windows 安装包

前置：Rust（MSVC 工具链）、Flutter、Python（已安装 `brotli`）。

1. 编译 Rust 动态库：

   ```bash
   # Use vcpkg.json + res/vcpkg overlays and the CI static triplet.
   # On x64, FFmpeg must include amf,nvcodec,qsv; plain Flutter-only DLLs lack H.26x.
   # Check the selected features before packaging:
   python build.py --flutter --print-features
   # Always use the Windows static libsodium archive, not the shared
   # target/sodium-libs directory (which can contain a DLL import library).
   export SODIUM_LIB_DIR="$VCPKG_ROOT/installed/x64-windows-static/lib"
   # Match build.py and the official Windows target; do not omit codec features.
   FEATURES="$(python build.py --flutter --print-features)" || exit 1
   cargo build --locked --features "$FEATURES" --lib --release
   python .github/scripts/check_windows_native_loader.py target/release/libzzdesk.dll || exit 1
   ```

   产出 `target/release/libzzdesk.dll`。

2. 构建 Flutter Windows 应用：

   ```bash
   cd flutter
   flutter build windows --release
   ```

   产出 `flutter/build/windows/x64/runner/Release/`。

3. 确认 `dylib_virtual_display.dll` 位于 Release 目录（来源于 `target/release/deps/dylib_virtual_display.dll`）。

4. Prepare the original Windows printer payload before creating the installer.
   The signed INF must retain its upstream filename and driver identity; only
   the local print queue/port uses the ZZDesk app name. Do not edit, rename or
   re-sign the catalog or its members, or modify the upstream adapter.

   For authorized private use only, download and verify the pinned upstream
   v1.4 archives into a reusable local cache, then stage into Release:

   ```bash
   python .github/scripts/prepare_windows_printer_payload.py flutter/build/windows/x64/runner/Release --arch x64 --cache ../packaging-backups/printer-v1.4-official --fetch
   python .github/scripts/prepare_windows_printer_payload.py flutter/build/windows/x64/runner/Release --check
   ```

   Omit `--fetch` for previously verified cached archives. ARM64 packages use
   `--arch arm64` and the matching Release directory. Missing, altered or
   wrong-architecture payloads fail before the portable installer is produced.
   Driver catalog members remain bit-identical to the upstream signed package;
   the user-mode adapter is not Authenticode-signed, but its official release
   SHA-256 is pinned and checked. The package preparation does not install a
   printer or change any machine settings.

   Provenance: <https://github.com/rustdesk/hbb_common/releases/tag/driver>.
   Component-specific licensing and corresponding binary source terms remain
   unconfirmed (see <https://github.com/rustdesk/rustdesk/discussions/17076>).
   Do not commit the binary archives or publish/distribute a bundled installer
   until redistribution rights and obligations are clarified.

   Windows privacy dependencies (authorized private packaging):
   the official MIT-licensed RustDeskTempTopMostWindow source at commit
   ecd8d6a139eee76845ea66423fb739af450fda90 supplies the existing privacy
   overlay helper. Keep its original copyright/license as
   `licenses/WindowInjection-LICENSE.txt`. Only the existing visible window
   title/class literals are branded; all other behavior is unchanged.
   Build independently via `build_windows_privacy_helper.py`, and provide
   that verified DLL, LICENSE, and expected SHA256 to
   `prepare_windows_privacy_payload.py` before portable packaging.

   Virtual display driver acknowledgment: USB Mobile Monitor by Amyuni
   Technologies Inc. (https://www.amyuni.com), copyright 2014–2021.
   Original driver files remain unchanged under `usbmmidd_v2` with verbatim
   License.txt. The license permits use subject to its terms, including a
   possible advertisement page. The AMD64 driver is staged on x64 only;
   no ARM64 driver support is claimed. Preparation and preflight do not
   install or activate the driver.

5. 生成便携安装包：

   ```bash
   cd libs/portable
   python ./generate.py -f ../../flutter/build/windows/x64/runner/Release/ -o . -e ../../flutter/build/windows/x64/runner/Release/zzdesk.exe
   ```

   - 会重新生成 `libs/portable/data.bin` 与 `app_metadata.toml`，并编译 `target/release/zzdesk-portable-packer.exe`（内置 data.bin）
   - Windows 的 git-bash 下用 `python`（没有 `python3` 命令）

6. 复制 `target/release/zzdesk-portable-packer.exe` → 仓库根目录 `zzdesk-<version>-install.exe`。

### Windows manual EXE in-place upgrade

The installer follows the original upstream overwrite/install/uninstall and
portable extraction flow, retaining ZZDesk branding and package resources.
No additional custom update transaction or progress/result event is used.
An existing process may be closed by the original installer. The original
copy path can continue after a failed file copy; therefore a successful
launch does not prove every file was updated. If a file remains in use,
close ZZDesk and retry before relying on the new build. Use the normal
uninstall path only when needed and retain the separate user configuration.

## Android 正式 APK（arm64-v8a）

只打 arm64-v8a，`jniLibs` 里的 `.so` 不 strip。

git-bash 中必须设置（路径按当前环境解析，勿写死）：

- `ANDROID_NDK_HOME=<Android SDK>/ndk/26.3.11579264`
- `PATH` 前置 `<NDK>/toolchains/llvm/prebuilt/windows-x86_64/bin` 以及 vcpkg 自带的 msys2 perl `<VCPKG_ROOT>/downloads/tools/msys2/<hash>/usr/bin`
  （Git Bash 自带 perl 缺少 `Locale::Maketext::Simple`，OpenSSL vendored 构建需要它）
- `BINDGEN_EXTRA_CLANG_ARGS` 必须用 Windows 盘符风格路径（`X:/...`）指向 NDK sysroot
  （MSYS 风格 `/c/...` 路径 bindgen 读不到，会报 `stdlib.h` / `asm/types.h` not found）：

  ```text
  --target=aarch64-linux-android21 --sysroot=<NDK_WIN_PATH>/toolchains/llvm/prebuilt/windows-x86_64/sysroot -I<...>/sysroot/usr/include -I<...>/sysroot/usr/include/aarch64-linux-android
  ```

- `SODIUM_LIB_DIR=<repo>/target/sodium-libs`：仓库内融合目录，同时放入
  `$VCPKG_ROOT/installed/arm64-android/lib/libsodium.a` 与
  `$VCPKG_ROOT/installed/x64-windows/lib/libsodium.lib`
  （host build-script 与 Android target 共用该环境变量；缺 Windows 库会报 LNK1136）

步骤：

1. 编译 Rust 库：

   ```bash
   cargo ndk --platform 21 --target aarch64-linux-android build --locked --release --features flutter,hwcodec
   ```

2. 复制库到 jniLibs：

   ```text
   target/aarch64-linux-android/release/liblibzzdesk.so
     → flutter/android/app/src/main/jniLibs/arm64-v8a/libzzdesk.so
   ```

3. 构建正式 APK：

   ```bash
   cd flutter
   flutter build apk --split-per-abi --target-platform android-arm64 --release
   ```

   - 正式签名由 `flutter/android/key.properties` 指定（证书 CN=ZZDesk）
   - 产物：`flutter/build/app/outputs/flutter-apk/app-arm64-v8a-release.apk`

4. 复制产物 → 仓库根目录 `zzdesk-<version>.apk`。

## 常见问题

- 若改过 libsodium 相关配置导致构建失败，删除
  `target/aarch64-linux-android/release/build/{libsodium-sys,sodiumoxide}` 后重试。
- 验证 APK 签名：`apksigner.bat verify --print-certs <apk>`
  （需设置 `JAVA_HOME` 指向可用 JDK，如 Android Studio 自带 jbr）。

## Build date metadata

Before each formal native build, set ZZDESK_PACKAGE_BUILD_ID to a fresh unique
value (for example, the current UTC timestamp and commit). Cargo then reruns
the existing version generator; About displays the real local build time.
On PowerShell use: $env:ZZDESK_PACKAGE_BUILD_ID = (Get-Date).ToUniversalTime().ToString("o")
Build the Windows and Android native libraries sequentially because the original
generator writes the shared ignored src/version.rs. Verify the actual timestamp
in each compiled library before packaging. This does not change product version.

## Private GitHub Release assets (manual, no CI)

Use the existing private repository's Releases page to distribute authorized
personal builds. Repository access controls apply to its Release assets; a
private Release does not independently restrict an asset to one collaborator.
Before attaching any Windows package containing printer or privacy components,
verify the repository's actual readers and that private-use terms permit every
recipient. Do not publish it publicly without resolving redistribution rights.

1. Build and verify each intended platform from the same committed source.
   If an older platform package is retained instead, identify its distinct
   source revision explicitly; never label it as the new commit.
2. Record the full source commit, version, architecture, filename, byte size,
   SHA-256 digest, and signature/verification results. Add a SHA256SUMS.txt
   and source manifest to the planned assets; do not include secrets.
3. Confirm repository visibility/access, existing remote tags/Releases, and
   workflow triggers before creating a new uniquely named draft Release.
   Choose a tag like zzdesk-private-v1.0.1-YYYYMMDD-<short-commit>, targeting
   the exact source commit. Do not overwrite an existing tag.
4. Do not use a bare numeric version tag such as v1.0.1: flutter-tag.yml and
   fdroid.yml automatically run on those tag patterns. The prefixed private
   label is outside their current patterns. Current CI master pushes are
   separate; re-check all workflow trigger definitions before every release.
   Use the GitHub Release draft UI, not workflow dispatch or paid runners.
5. Attach only the verified APK/EXE plus checksum and source metadata. Verify
   asset names/sizes, access and target revision before publishing privately;
   download each asset and compare its SHA-256 to the verified local package.
   Release notes describe only actual changes and validation limits.

No repository visibility changes, automatic release publication, permission
grants or Actions runs are part of this process. Do not commit binary
installers, drivers, signing material or build caches to source history.
