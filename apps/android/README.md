# Couchjet for Android

Compose app over the Rust engine (`ffi`, UniFFI Kotlin bindings). Scaffold only: it finds
consoles and has a debug screen that proves the native window path.

## Prerequisites

- Android SDK with platform 37 and build-tools, `ANDROID_HOME` or `local.properties` (`sdk.dir=...`)
- NDK 27.1.12297006 (`ANDROID_NDK_HOME` overrides the default `~/Library/Android/sdk/ndk/...`)
- `rustup target add aarch64-linux-android`, `cargo install cargo-ndk`
- JDK 17 or newer for Gradle's wrapper (9.8.1, downloaded on first run)

## Build

```sh
cd apps/android
./gradlew assembleDebug        # runs scripts/build-rust.sh first
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

`scripts/build-rust.sh [debug|release]` builds `libcouchjet_ffi.so` into `app/build/rustJniLibs/arm64-v8a/`
and the Kotlin bindings into `app/build/generated/uniffi/`. Cargo output goes to `target/android`
and `target/android-host`. Only arm64-v8a is built (emulators must be arm64 images).

## Rust decode tests on a device

```sh
cargo ndk -t arm64-v8a -P 30 test -p media --test android_decode --no-run
adb push <test binary printed by cargo> /data/local/tmp/android_decode
adb shell chmod +x /data/local/tmp/android_decode
adb shell /data/local/tmp/android_decode
```
