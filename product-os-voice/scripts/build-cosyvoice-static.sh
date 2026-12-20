#!/usr/bin/env bash
# Build the pinned CosyVoice C++ core as a static CPU-only mobile archive.
#
# The output is inference code only: no CLI, server, audio frontend, ICU,
# ONNX Runtime, dynamically discovered backend, or subprocess debugger path.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VOICE_CRATE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
SOURCE_DIR="${COSYVOICE_SOURCE_DIR:-$VOICE_CRATE_DIR/.cosyvoice-src}"
OUTPUT_ROOT="${COSYVOICE_OUT:-$VOICE_CRATE_DIR/.cosyvoice-out}"
SIMDE_INCLUDE_DIR="${SIMDE_INCLUDE_DIR:?Set SIMDE_INCLUDE_DIR to the directory containing simde/x86/avx2.h}"
ROOT_PATCH="$VOICE_CRATE_DIR/patches/cosyvoice-mobile-static.patch"
IOS13_PATCH="$VOICE_CRATE_DIR/patches/cosyvoice-mobile-ios13-format.patch"
GGML_PATCH="$VOICE_CRATE_DIR/patches/cosyvoice-mobile-static-ggml.patch"
REVISION="19ce7cf9a3cd9c586f189b58572c17b87367104d"
GGML_REVISION="36da57138425487184aa1da2eee2cde155909c6f"
PLATFORM="${1:?usage: $0 ios|android [target]}"
TARGET="${2:-all}"

apply_patch_once() {
  local repo="$1" patch="$2"
  if git -C "$repo" apply --reverse --check "$patch" 2>/dev/null; then return 0; fi
  git -C "$repo" apply --check "$patch"
  git -C "$repo" apply "$patch"
}

ensure_source() {
  if [[ ! -d "$SOURCE_DIR/.git" ]]; then
    git clone --recursive https://github.com/Lourdle/cosyvoice.cpp.git "$SOURCE_DIR"
  fi
  git -C "$SOURCE_DIR" fetch --depth 1 origin "$REVISION"
  git -C "$SOURCE_DIR" checkout --detach "$REVISION"
  git -C "$SOURCE_DIR" submodule sync --recursive
  git -C "$SOURCE_DIR" submodule update --init --recursive
  apply_patch_once "$SOURCE_DIR" "$ROOT_PATCH"
  apply_patch_once "$SOURCE_DIR" "$IOS13_PATCH"
}

configure() {
  local build_dir="$1"
  shift
  # The first configure checks out upstream ggml. Apply its patch, then rerun
  # configure so CMake regenerates the graph without dynamic registry sources.
  cmake -S "$SOURCE_DIR" -B "$build_dir" "$@"
  [[ -d "$SOURCE_DIR/vendor/ggml/.git" ]] || { echo "CosyVoice did not fetch ggml" >&2; exit 1; }
  git -C "$SOURCE_DIR/vendor/ggml" fetch --depth 1 origin "$GGML_REVISION"
  git -C "$SOURCE_DIR/vendor/ggml" checkout --detach "$GGML_REVISION"
  apply_patch_once "$SOURCE_DIR/vendor/ggml" "$GGML_PATCH"
  cmake -S "$SOURCE_DIR" -B "$build_dir" "$@"
}

merge_and_audit() {
  local build_dir="$1" output="$2" archive_list="$build_dir/archives.txt"
  find "$build_dir/lib" -maxdepth 1 -type f -name '*.a' -print | sort > "$archive_list"
  [[ -s "$archive_list" ]] || { echo "No CosyVoice static libraries produced" >&2; exit 1; }
  mkdir -p "$(dirname "$output")"
  rm -f "$output"
  if [[ "$PLATFORM" == ios ]]; then
    xcrun libtool -static -o "$output" $(<"$archive_list")
    xcrun strip -S "$output"
  else
    local llvm_ar
    llvm_ar="$(find "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt" \( -type f -o -type l \) -path '*/bin/llvm-ar' | head -1)"
    { printf 'CREATE %s\n' "$output"; while IFS= read -r archive; do printf 'ADDLIB %s\n' "$archive"; done < "$archive_list"; printf 'SAVE\nEND\n'; } | "$llvm_ar" -M
    "$llvm_ar" s "$output"
    local llvm_strip
    llvm_strip="$(find "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt" \( -type f -o -type l \) -path '*/bin/llvm-strip' | head -1)"
    [[ -n "$llvm_strip" ]] || { echo "Android NDK llvm-strip was not found" >&2; exit 1; }
    "$llvm_strip" --strip-debug "$output"
    # Android's NDK does not provide a store-safe OpenMP runtime to be loaded
    # beside the app. GGML OpenMP is disabled above, so an unresolved OpenMP
    # symbol means an old object survived in an incremental CMake build. Fail
    # here rather than producing a .so that only fails at dlopen time.
    local llvm_nm
    llvm_nm="$(find "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt" \( -type f -o -type l \) -path '*/bin/llvm-nm' | head -1)"
    [[ -n "$llvm_nm" ]] || { echo "Android NDK llvm-nm was not found" >&2; exit 1; }
    if "$llvm_nm" -u "$output" | grep -Eq '(__kmpc_|omp_(get|set|in)_?)'; then
      echo "CosyVoice Android archive has unresolved OpenMP symbols. Remove the affected build directory and rebuild; OpenMP must remain disabled for mobile." >&2
      exit 1
    fi
  fi
  bash "$SCRIPT_DIR/audit-mobile-static-archive.sh" "$output" CosyVoice
}

build_one() {
  local build_dir="$1" output="$2"
  shift 2
  configure "$build_dir" \
    -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF \
    -DCOSYVOICE_MOBILE_STATIC_ONLY=ON -DCOSYVOICE_BUILD_TOOLS=OFF \
    -DCOSYVOICE_NO_AUDIO=ON -DCOSYVOICE_NO_FRONTEND=ON -DCOSYVOICE_NO_ICU=ON \
    -DGGML_METAL=OFF -DGGML_BLAS=OFF -DGGML_OPENMP=OFF -DGGML_NATIVE=OFF \
    -DSIMDE_INCLUDE_DIR="$SIMDE_INCLUDE_DIR" "$@"
  cmake --build "$build_dir" --target cosyvoice --parallel
  merge_and_audit "$build_dir" "$output"
}

ensure_source
case "$PLATFORM" in
  ios)
    # The local compatibility patch removes std::format, whose floating-point
    # support is unavailable below iOS 16.3 in libc++.
    case "$TARGET" in
      all) triples=(aarch64-apple-ios x86_64-apple-ios aarch64-apple-ios-sim) ;;
      device|arm64) triples=(aarch64-apple-ios) ;;
      simulator|sim) [[ "$(uname -m)" == arm64 ]] && triples=(aarch64-apple-ios-sim) || triples=(x86_64-apple-ios) ;;
      aarch64-apple-ios|x86_64-apple-ios|aarch64-apple-ios-sim) triples=("$TARGET") ;;
      *) echo "unsupported iOS target: $TARGET" >&2; exit 2 ;;
    esac
    for triple in "${triples[@]}"; do
      ios_build_args=()
      case "$triple" in
        aarch64-apple-ios) sdk=iphoneos; arch=arm64 ;;
        # CosyVoice's x86 vector helpers directly use AVX/FMA intrinsics.
        # CMake's ggml target enables those flags only for ggml itself, so pass
        # them to CosyVoice's C++ sources too. This slice is Simulator-only;
        # device and arm64-Simulator builds retain the portable CPU settings.
        x86_64-apple-ios) sdk=iphonesimulator; arch=x86_64; ios_build_args+=(-DCMAKE_CXX_FLAGS=-msse4.2\ -mf16c\ -mfma\ -mbmi2\ -mavx\ -mavx2) ;;
        aarch64-apple-ios-sim) sdk=iphonesimulator; arch=arm64 ;;
      esac
      ios_build_args+=(-DCMAKE_OSX_SYSROOT="$sdk" -DCMAKE_OSX_ARCHITECTURES="$arch" -DCMAKE_OSX_DEPLOYMENT_TARGET=13.0)
      build_one "$OUTPUT_ROOT/ios/$triple/build" "$OUTPUT_ROOT/ios/$triple/libcosyvoice_mobile_merged.a" \
        "${ios_build_args[@]}"
    done
    ;;
  android)
    : "${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME to build Android CosyVoice runtime}"
    case "$TARGET" in all) abis=(arm64-v8a x86_64) ;; arm64-v8a|x86_64) abis=("$TARGET") ;; *) echo "unsupported Android target: $TARGET" >&2; exit 2 ;; esac
    for abi in "${abis[@]}"; do
      build_one "$OUTPUT_ROOT/android/$abi/build" "$OUTPUT_ROOT/android/$abi/libcosyvoice_mobile_merged.a" \
        -DCMAKE_TOOLCHAIN_FILE="$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake" -DANDROID_ABI="$abi" -DANDROID_PLATFORM=android-26
    done
    ;;
  *) echo "platform must be ios or android" >&2; exit 2 ;;
esac
