//! Local uniffi-bindgen binary for generating Kotlin/Swift bindings from the cdylib.
//! Run: cargo run --bin uniffi-bindgen --features ffi_bindgen -- generate --library target/release/libproduct_os_models_ffi.dylib --language kotlin --out-dir <out>

fn main() {
    uniffi::uniffi_bindgen_main()
}
