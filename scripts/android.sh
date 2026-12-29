#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:?expected jniLibs directory}
ndk=${ANDROID_NDK_HOME:-${ANDROID_HOME:?set ANDROID_HOME}/ndk/28.2.13676358}
case $(uname -s) in
    Darwin) host=darwin-x86_64 ;;
    Linux) host=linux-x86_64 ;;
    *) echo "Use the Linux or macOS NDK" >&2; exit 1 ;;
esac
bin="$ndk/toolchains/llvm/prebuilt/$host/bin"
export CARGO_TARGET_DIR="$PWD/target"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$bin/aarch64-linux-android26-clang"
export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER="$bin/x86_64-linux-android26-clang"
export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,-z,max-page-size=16384"
for abi in arm64-v8a x86_64; do
    target=aarch64-linux-android
    if [[ $abi == x86_64 ]]; then target=x86_64-linux-android; fi
    cargo build --locked --release --lib --target "$target"
    mkdir -p "$out/$abi"
    cp "$CARGO_TARGET_DIR/$target/release/libdexsql_android.so" "$out/$abi/"
done
