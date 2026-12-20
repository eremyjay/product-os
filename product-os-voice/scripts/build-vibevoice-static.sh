#!/usr/bin/env bash
# Build the pinned VibeVoice C++ runtime as a static, mobile-only archive.
#
# This intentionally owns no app paths. Callers provide their cache/output
# locations and the reviewed patches for the pinned upstream revision:
#   VIBEVOICE_ROOT_PATCH=/path/root.patch \
#   VIBEVOICE_GGML_PATCH=/path/ggml.patch \
#   VIBEVOICE_OUT=/path/out bash scripts/build-vibevoice-static.sh ios all
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VOICE_CRATE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
ARCHIVE_AUDIT="$SCRIPT_DIR/audit-mobile-static-archive.sh"
SOURCE_DIR="${VIBEVOICE_SOURCE_DIR:-$VOICE_CRATE_DIR/.vibevoice-src}"
OUTPUT_ROOT="${VIBEVOICE_OUT:-$VOICE_CRATE_DIR/.vibevoice-out}"
ARCHIVE_NAME="${VIBEVOICE_ARCHIVE_NAME:-libvibevoice_mobile_merged.a}"
ROOT_PATCH="${VIBEVOICE_ROOT_PATCH:?Set VIBEVOICE_ROOT_PATCH to the reviewed mobile static patch}"
GGML_PATCH="${VIBEVOICE_GGML_PATCH:?Set VIBEVOICE_GGML_PATCH to the reviewed ggml mobile static patch}"
VIBEVOICE_REVISION="000e37282bc5bb09edc20f7047a47924122ba3a0"
PLATFORM="${1:?usage: $0 ios|android [target]}"
TARGET="${2:-all}"

apply_patch_once() {
  local repo="$1" patch="$2"
  if git -C "$repo" apply --reverse --check "$patch" 2>/dev/null; then
    return 0
  fi
  git -C "$repo" apply --check "$patch"
  git -C "$repo" apply "$patch"
}

ensure_source() {
  if [[ ! -d "$SOURCE_DIR/.git" ]]; then
    git clone --recursive https://github.com/localai-org/vibevoice.cpp.git "$SOURCE_DIR"
  fi
  git -C "$SOURCE_DIR" fetch --depth 1 origin "$VIBEVOICE_REVISION"
  # This is an owned, pinned upstream checkout, not application source. Reset
  # the prior patch application before applying the current reviewed patches;
  # otherwise an updated patch cannot be applied over an older build checkout.
  git -C "$SOURCE_DIR" checkout --detach --force "$VIBEVOICE_REVISION"
  git -C "$SOURCE_DIR" submodule sync --recursive
  git -C "$SOURCE_DIR" submodule update --init --recursive
  apply_patch_once "$SOURCE_DIR" "$ROOT_PATCH"
  apply_patch_once "$SOURCE_DIR/third_party/ggml" "$GGML_PATCH"
}

merge_archives() {
  local build_dir="$1" output="$2" archive_list="$build_dir/archives.txt"
  find "$build_dir" -type f -name 'lib*.a' ! -name "$ARCHIVE_NAME" -print | sort > "$archive_list"
  [[ -s "$archive_list" ]] || { echo "No VibeVoice static archives produced: $build_dir" >&2; exit 1; }
  if [[ "$PLATFORM" == ios ]]; then
    xcrun libtool -static -o "$output" $(<"$archive_list")
  else
    local llvm_ar
    llvm_ar="$(find "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt" -type f -path '*/bin/llvm-ar' | head -1)"
    [[ -n "$llvm_ar" ]] || { echo "Unable to find Android llvm-ar" >&2; exit 1; }
    { printf 'CREATE %s\n' "$output"; while IFS= read -r archive; do printf 'ADDLIB %s\n' "$archive"; done < "$archive_list"; printf 'SAVE\nEND\n'; } | "$llvm_ar" -M
    "$llvm_ar" s "$output"
  fi
}

configure_and_build() {
  local build_dir="$1" output="$2"
  shift 2
  cmake -S "$SOURCE_DIR" -B "$build_dir" \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_POSITION_INDEPENDENT_CODE=ON \
    -DVIBEVOICE_BUILD_TESTS=OFF -DVIBEVOICE_BUILD_EXAMPLES=OFF \
    -DVIBEVOICE_BUILD_SERVER=OFF -DVIBEVOICE_SHARED=OFF \
    -DVIBEVOICE_MOBILE_STATIC_ONLY=ON -DVIBEVOICE_GGML_CUDA=OFF \
    -DVIBEVOICE_GGML_METAL=OFF -DVIBEVOICE_GGML_VULKAN=OFF \
    -DVIBEVOICE_GGML_HIPBLAS=OFF -DBUILD_SHARED_LIBS=OFF -DGGML_METAL=OFF \
    -DGGML_BLAS=OFF -DGGML_OPENMP=OFF -DGGML_NATIVE=OFF "$@"
  cmake --build "$build_dir" --target vibevoice --parallel
  mkdir -p "$(dirname "$output")"
  rm -f "$output"
  merge_archives "$build_dir" "$output"
  bash "$ARCHIVE_AUDIT" "$output" VibeVoice
}

ensure_source
case "$PLATFORM" in
  ios)
    case "$TARGET" in
      all) triples=(aarch64-apple-ios x86_64-apple-ios aarch64-apple-ios-sim) ;;
      device|arm64) triples=(aarch64-apple-ios) ;;
      simulator|sim) [[ "$(uname -m)" == arm64 ]] && triples=(aarch64-apple-ios-sim) || triples=(x86_64-apple-ios) ;;
      aarch64-apple-ios|x86_64-apple-ios|aarch64-apple-ios-sim) triples=("$TARGET") ;;
      *) echo "unsupported iOS target: $TARGET" >&2; exit 2 ;;
    esac
    for triple in "${triples[@]}"; do
      case "$triple" in
        aarch64-apple-ios) sdk=iphoneos; arch=arm64 ;;
        x86_64-apple-ios) sdk=iphonesimulator; arch=x86_64 ;;
        aarch64-apple-ios-sim) sdk=iphonesimulator; arch=arm64 ;;
      esac
      configure_and_build "$OUTPUT_ROOT/ios/$triple/build" "$OUTPUT_ROOT/ios/$triple/$ARCHIVE_NAME" \
        -DCMAKE_OSX_SYSROOT="$sdk" -DCMAKE_OSX_ARCHITECTURES="$arch" -DCMAKE_OSX_DEPLOYMENT_TARGET=13.0
    done
    ;;
  android)
    : "${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME to build Android VibeVoice runtime}"
    case "$TARGET" in all) abis=(arm64-v8a x86_64) ;; arm64-v8a|x86_64) abis=("$TARGET") ;; *) echo "unsupported Android target: $TARGET" >&2; exit 2 ;; esac
    for abi in "${abis[@]}"; do
      configure_and_build "$OUTPUT_ROOT/android/$abi/build" "$OUTPUT_ROOT/android/$abi/$ARCHIVE_NAME" \
        -DCMAKE_TOOLCHAIN_FILE="$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake" -DANDROID_ABI="$abi" -DANDROID_PLATFORM=android-26
    done
    ;;
  *) echo "platform must be ios or android" >&2; exit 2 ;;
esac

echo "VibeVoice static runtime built under $OUTPUT_ROOT/$PLATFORM"
