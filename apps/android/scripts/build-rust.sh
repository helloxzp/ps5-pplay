#!/bin/sh
# Builds the Rust engine (ffi) as libcouchjet_ffi.so for arm64-v8a and refreshes the UniFFI Kotlin
# bindings. Usage: build-rust.sh [debug|release]. Runs as a Gradle task before preBuild; cargo
# keeps it incremental. Outputs are only rewritten when they change, so Gradle stays up to date.
set -eu

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
APP="$ROOT/apps/android/app"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"

PROFILE="${1:-debug}"
FLAG=""
case "$PROFILE" in
  debug) ;;
  release) FLAG="--release" ;;
  *) echo "usage: build-rust.sh [debug|release]" >&2; exit 1 ;;
esac

# Gradle passes its own NDK (android.ndkDirectory); the default is for running the script by hand.
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$HOME/Library/Android/sdk/ndk/27.1.12297006}"
# Its own cargo dirs, so other builds in the repo never wait on or rebuild over this one.
TARGET="${CARGO_TARGET_DIR:-$ROOT/target/android}"
HOST_TARGET="$ROOT/target/android-host"

JNI="$APP/build/rustJniLibs/arm64-v8a"
GEN="$APP/build/generated/uniffi"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

cd "$ROOT"
# `rustc --crate-type cdylib` leaves ffi's own crate-type list alone.
# shellcheck disable=SC2086
CARGO_TARGET_DIR="$TARGET" cargo ndk -t arm64-v8a -P 30 -o "$TMP/jni" rustc --locked -p ffi --lib --crate-type cdylib $FLAG
mkdir -p "$JNI"
SO="$TMP/jni/arm64-v8a/libcouchjet_ffi.so"
cmp -s "$SO" "$JNI/libcouchjet_ffi.so" || cp "$SO" "$JNI/libcouchjet_ffi.so"

# Bindings are read from the built library, so they always match it.
CARGO_TARGET_DIR="$HOST_TARGET" cargo run --locked --quiet -p ffi --features cli --bin uniffi-bindgen -- \
  generate --library "$TARGET/aarch64-linux-android/$PROFILE/libcouchjet_ffi.so" \
  --config "$ROOT/apps/android/uniffi.toml" --language kotlin --out-dir "$TMP/kt" --no-format
KT="uniffi/couchjet_ffi/couchjet_ffi.kt"
mkdir -p "$GEN/uniffi/couchjet_ffi"
cmp -s "$TMP/kt/$KT" "$GEN/$KT" || cp "$TMP/kt/$KT" "$GEN/$KT"
