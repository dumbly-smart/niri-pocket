#!/bin/sh
# Build the Rust core for arm64 phones and place it where Gradle picks it up.
#
# Needs `rustup target add aarch64-linux-android` and an NDK in ANDROID_NDK_HOME.
set -eu
cd "$(dirname "$0")/.."

: "${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME to an Android NDK (r28 or newer)}"
bin=$(echo "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*/bin)
flags=--target=aarch64-linux-android30

export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$bin/clang"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-Clink-arg=$flags -Clink-arg=-Wl,-z,max-page-size=16384"
export CC_aarch64_linux_android="$bin/clang"
export CFLAGS_aarch64_linux_android="$flags"
export AR_aarch64_linux_android="$bin/llvm-ar"

"${CARGO:-cargo}" build --release --locked --lib -p niri-pocket-app \
    --target aarch64-linux-android --target-dir target/android
install -D target/android/aarch64-linux-android/release/libniri_pocket.so \
    android/app/build/rust/arm64-v8a/libniri_pocket.so
