#!/bin/bash
# Builds the static library for iPhone (device) and the simulator.
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
TC=+nightly-2026-07-05
export IPHONEOS_DEPLOYMENT_TARGET=17.0
cargo $TC build --release --lib --target aarch64-apple-ios
cargo $TC build --release --lib --target aarch64-apple-ios-sim || true
ls -la target/aarch64-apple-ios/release/liblockon_core.a
