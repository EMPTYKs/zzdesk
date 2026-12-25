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

4. 生成便携安装包：

   ```bash
   cd libs/portable
   python ./generate.py -f ../../flutter/build/windows/x64/runner/Release/ -o . -e ../../flutter/build/windows/x64/runner/Release/zzdesk.exe
   ```

   - 会重新生成 `libs/portable/data.bin` 与 `app_metadata.toml`，并编译 `target/release/zzdesk-portable-packer.exe`（内置 data.bin）
   - Windows 的 git-bash 下用 `python`（没有 `python3` 命令）

5. 复制 `target/release/zzdesk-portable-packer.exe` → 仓库根目录 `zzdesk-<version>-install.exe`。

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
