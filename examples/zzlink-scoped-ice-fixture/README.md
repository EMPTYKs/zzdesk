# ZZLink scoped ICE fixture

This standalone regression crate consumes the exact optional Android scoped ICE stack at 
`libs/zzlink-scoped-ice-stack` (license and upstream revision recorded there). The test
adapter runs on localhost and does **not** simulate actual Android network binding.
No external endpoints, production services, global routing changes, or APK builds.

Run from the repository root:

```
cargo test --locked --offline --manifest-path examples/zzlink-scoped-ice-fixture/Cargo.toml
```

The tests verify separate concrete UDP providers, callback-controlled DNS, IPv4 and IPv6
loopback data exchange, fail-closed epoch errors, source membership and address-family
validation, the legacy native path unchanged, and a real ICE STUN Binding transaction
which must enter the provider before sending and preserve the mapped source port.
The Android JNI and platform behavior must separately be tested on actual supported devices.
## Android source checks (Windows host)

Use the existing SDK/NDK and native dependency caches. On the validation host the
cached NDK was Android SDK ndk/26.3.11579264, target API 21, and SDK compile API 36.
Adjust SDK, VCPKG and native library paths for your workstation. The following
checks validate Rust source for ARM64 without linking a final app or creating APKs:

```powershell
$env:ANDROID_HOME = "$env:LOCALAPPDATA\Android\Sdk"
$env:ANDROID_NDK_HOME = "$env:ANDROID_HOME\ndk\26.3.11579264"
$env:ANDROID_NDK_ROOT = $env:ANDROID_NDK_HOME
$env:VCPKG_ROOT = "D:\vcpkg"
$env:SODIUM_LIB_DIR = "$(Get-Location)\target\sodium-libs"
$sysroot = "$env:ANDROID_NDK_HOME/toolchains/llvm/prebuilt/windows-x86_64/sysroot".Replace("\", "/")
$env:BINDGEN_EXTRA_CLANG_ARGS = "--target=aarch64-linux-android21 --sysroot=$sysroot -I$sysroot/usr/include -I$sysroot/usr/include/aarch64-linux-android"
$env:CARGO_NET_OFFLINE = "true"
$env:CARGO_BUILD_JOBS = "2"
cargo +stable ndk -t arm64-v8a -p 21 check --release --lib --locked --offline --features flutter,hwcodec,zzlink-ice-quic-experimental
cargo +stable ndk -t arm64-v8a -p 21 check --release --lib --locked --offline --features flutter,hwcodec,zzlink-quic-experimental
cargo +stable ndk -t arm64-v8a -p 21 check --release --lib --locked --offline --features flutter,hwcodec
```

All three ARM64 source checks passed on the validation host (44.37 s, 18.67 s,
17.53 s respectively). Kotlin MainApplication was separately compiled with Kotlin
2.1.21 against Android SDK 36 with unrelated FFI/document-storage/annotation stubs.
A JVM mock ran the actual compiled bridge and passed its same-handle link change,
Wi-Fi/cell change during bind, DNS change during resolve, exact epoch rejection,
IPv4/IPv6 link filtering, descriptor-close and legacy behavior assertions.

None of those tests establishes handset OS behavior. Actual device verification
requires an authorized install and runs on both Wi-Fi and mobile data: compare
cold and warm authenticated sessions against a baseline, record the selected
path and first-frame latency, switch the active network during gathering and
established QUIC sessions, verify the old epoch closes and the authenticated
relay remains usable, and verify multiple distinct sessions are isolated. No
absolute direct-connect rate can be guaranteed when carrier NAT blocks peers.
An actual app Kotlin source compile (not the isolated mock) also passed with
Gradle 8.11.1, JDK17 and the existing Flutter assets: 54 s, 227 tasks (9 executed,
218 cached). Use the existing Gradle wrapper/cache and project build configuration.
The required intermediate JNI/assets and protobuf tasks must execute normally;
excluding them violates Gradle's task-provider order. The only exclusion is the
previously built Flutter AOT task. From flutter/android:

```
gradle --offline -Ptarget-platform=android-arm64 -Ptarget=lib/main.dart \
  -Dorg.gradle.jvmargs=-Xmx1024M -Pkotlin.incremental=false \
  -Pkotlin.compiler.execution.strategy=in-process --max-workers=1 \
  :app:compileReleaseKotlin -x :app:compileFlutterBuildRelease
```

This does not assemble, sign, install or publish an APK. Supply the project's
existing offline Maven init configuration where required.
