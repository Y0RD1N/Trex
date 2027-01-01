fn main() {
    // Las bibliotecas de reconocimiento (sherpa-onnx y onnxruntime) se cargan solo al usarlas. Esto vale para las pruebas de
    // este paquete; el programa que lo use tiene que pedir lo mismo en su propio `build.rs`.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/DELAYLOAD:sherpa-onnx-c-api.dll");
        println!("cargo:rustc-link-lib=delayimp");
    }
}
