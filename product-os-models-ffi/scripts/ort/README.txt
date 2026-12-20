# ONNX Runtime setup

The Models FFI crate does not include ONNX Runtime binaries. Supply an archive built for each target platform before building with `inference_onnx`.

## Prerequisites

- iOS builds: Xcode, Python 3, CMake, and Git.
- Android downloads: `curl` and `unzip`.
- Android source builds: Git, CMake, the Android SDK, and the Android NDK.

## Prepare runtime archives

Android releases are available as Maven AAR packages containing `libonnxruntime.so`; the download helper extracts the libraries for the supported ABIs. iOS static libraries are built from the ONNX Runtime source with Xcode.

Run these commands from the repository root or another directory:

```bash
bash product-os-models-ffi/scripts/ort/download-ort-android.sh
bash product-os-models-ffi/scripts/ort/build-ort-ios.sh
```

To build Android ONNX Runtime from source, use `build-ort-android.sh`; this requires the Android NDK and takes longer than downloading the AAR.

The helpers place generated archives under `product-os-models-ffi/vendor/onnxruntime/` by default:

```text
android/{arm64-v8a,x86_64}/libonnxruntime.so
ios/{aarch64-apple-ios,x86_64-apple-ios,aarch64-apple-ios-sim}/libonnxruntime.a
```

These are local build outputs and are excluded from the published crate archive. They can be regenerated with the scripts above.

## Configure Cargo builds

Source the environment helper before building a mobile target:

```bash
source product-os-models-ffi/scripts/ort/ensure-ort-env.sh
```

The helper sets `ORT_IOS_ROOT` and `ORT_ANDROID_ROOT` to the corresponding local archive directories. Set either variable directly if your archives are stored elsewhere. Android applications using the `ort_dynamic` feature must include the matching `libonnxruntime.so` in their native-library package and load it before creating an inference session.
