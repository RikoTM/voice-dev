use std::env;

fn main() {
    let lib = env::var("SHERPA_ONNX_LIB_DIR")
        .expect("SHERPA_ONNX_LIB_DIR must point to the sherpa-onnx Windows lib directory");
    println!("cargo:rustc-link-search=native={lib}");
    println!("cargo:rustc-link-lib=dylib=sherpa-onnx-c-api");
}
