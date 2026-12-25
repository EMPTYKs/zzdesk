#!/usr/bin/env bash

cargo install flutter_rust_bridge_codegen --version 1.80.1 --features uuid --locked
flutter pub get
~/.cargo/bin/flutter_rust_bridge_codegen --rust-input ../src/flutter_ffi.rs --dart-output ./lib/generated_bridge.dart --c-output ./macos/Runner/bridge_generated.h
# call `flutter clean` if cargo build fails
# export LLVM_HOME=/Library/Developer/CommandLineTools/usr/
# Use the same codec capabilities as desktop release packages.
python_cmd=python3
command -v "$python_cmd" >/dev/null || python_cmd=python
features=$(cd .. && "$python_cmd" build.py --flutter --print-features) || exit 1
cargo build --locked --features "$features" || exit 1
flutter run "$@"
