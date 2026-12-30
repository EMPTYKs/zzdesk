# ZZDesk 1.0.3 — verified Apple build configuration

This is the reproducible configuration record for the successful QUIC-enabled Apple Silicon macOS and ARM64 iOS builds on 2026-12-30. It supplements [packaging.md](packaging.md). The actual workflow files are the authoritative executable recipes; do not replace their independently verified platform-specific Flutter versions or native targets with a generic recipe.

| Setting | macOS | iOS |
|---|---|---|
| GitHub workflow | [zzdesk-macos.yml](../.github/workflows/zzdesk-macos.yml) | [zzdesk-ios-manual.yml](../.github/workflows/zzdesk-ios-manual.yml) |
| Successful run | [52740648034, attempt 3](https://github.com/EMPTYKs/zzdesk/actions/runs/52740648034) | [52747081111](https://github.com/EMPTYKs/zzdesk/actions/runs/52747081111) |
| Build source | `75ad065892c4979b641bb2fa06909b9fee2d2112` | `11eb45a401a6eb34d4f58168ee743e1dac38b340` |
| Runner and target | Darwin arm64; `macos-latest` | Darwin arm64; `macos-latest` |
| Rust toolchain | 1.101.0, aarch64-apple-darwin | 1.101.0, aarch64-apple-ios |
| Flutter | 3.44.9 + existing macOS patches; bridge-artifact-flutter-3.44 | 3.24.5; bridge-artifact |
| Minimum OS | macOS 12.3 | iOS 15.0 |
| vcpkg pinned commit | 9e593bb18ea69cc5095e012465dcd675a822ed0d | same pin |
| Native triplet | arm64-osx | arm64-ios; host arm64-osx |
| Linker | Apple clang; `-fapple-link-rtlib` | Apple clang; `-fapple-link-rtlib` |
| Native build | `python3 build.py --flutter --hwcodec --unix-file-copy-paste --screencapturekit`, CI adds locked `zzlink-ice-quic-experimental` | pinned [codemagic-ios.sh](../.github/scripts/codemagic-ios.sh), locked `flutter,hwcodec,zzlink-ice-quic-experimental` |
| Output | DMG and ZIP, ad-hoc signed, not notarized | ARM64 device IPA, unsigned, requires appropriate signing |
| GitHub artifact ID | 18244020990 | 18240944870 |

Both workflows require genuine native compiler artifact records with the expected ZZLink QUIC features. The iOS controller builds the existing QUIC functionality but is not an incoming controlled host and does not enable iOS initial ICE-QUIC.

## Keep the passing configuration

1. Run the matching GitHub Actions workflow on the intended source commit with the recorded toolchain, deployment targets, and dependency pin. The runner image is floating: record the actual Xcode and SDK from the job output, and treat runner changes as a reason to rerun the existing link probe. Do not silently change the target or switch architectures to escape a queue.
2. Retain native platform link probes before costly dependency builds. Rust's default iOS deployment target (10.0) was incompatible with the existing iOS 15 native dependencies. macOS and iOS must use their own deployment targets and clang compiler runtime flags. Do not fake or define missing Apple runtime symbols.
3. Keep Rust 1.101.0 and Cargo.lock. The locked quinn-proto 0.11.15 requires Rust >=1.85. The earlier builds that omitted QUIC are not equivalent to these successful packages.
4. Parse Cargo's `compiler-artifact` and `build-finished` JSON records, matching the root manifest, real library target and filenames. Require both `zzlink-quic-experimental` and `zzlink-ice-quic-experimental`. Do not use the old `.fingerprint` path as proof; it caused a false failure despite a successful macOS compilation.
5. Mac: verify ARM64 app, DMG attach/packaging integrity, ad-hoc code signature and actual app launch smoke test. Independent post-download installer test: [zzdesk-macos-install-test.yml](../.github/workflows/zzdesk-macos-install-test.yml), specifying the exact successful source_run and source_sha. Gatekeeper default trust is not implied by an ad-hoc signature.
6. iOS: verify the unsigned IPA archive and device Mach-O platform (not simulator), minimum iOS 15, Info.plist version and expected source/hash. Never describe an unsigned IPA as directly installable.
7. If a hosted ARM64 runner is not acquired and the job is canceled before any build step, this is a capacity failure, not evidence of a code regression. Wait, then retry only the failed job; do not duplicate active jobs or change the proven configuration.

## Verification and distribution

Both successful runs completed all compile/package/verification/upload steps. macOS also passed its on-runner launch smoke test. This record does not claim a physical-device remote-control test, iOS installation with signing, or notarization. The public [1.0.3 release](https://github.com/EMPTYKs/zzdesk/releases/tag/v1.0.3) records asset-specific source revisions and hashes. Keep the original component notices and applicable corresponding-source provisions; packaging success is not a license grant. Experimental development such as the later independent TCP path and unified switch is not included in these verified binaries.

The previously successful Codemagic preparation scripts remain available for authorized Apple builds; the GitHub workflows are the newly proven recipes.
