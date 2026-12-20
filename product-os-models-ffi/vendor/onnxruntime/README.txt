# Local ONNX Runtime archives

This directory is used for ONNX Runtime archives prepared for local mobile builds. The published Models FFI crate does not include the generated `.so` or `.a` files.

Expected local layout:

```text
android/arm64-v8a/libonnxruntime.so
android/x86_64/libonnxruntime.so
ios/aarch64-apple-ios/libonnxruntime.a
ios/x86_64-apple-ios/libonnxruntime.a
ios/aarch64-apple-ios-sim/libonnxruntime.a
```

Prepare Android archives with `scripts/ort/download-ort-android.sh`; build iOS archives with `scripts/ort/build-ort-ios.sh`. See [the setup guide](../../scripts/ort/README.txt) for prerequisites and Cargo environment variables.
