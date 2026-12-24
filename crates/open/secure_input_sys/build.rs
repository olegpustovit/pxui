fn main() {
    println!("cargo:rerun-if-changed=src/secure_mac.m");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos") {
        let mut native = cc::Build::new();
        native.file("src/secure_mac.m").flag("-fobjc-arc").warnings(true).flag("-Werror");
        if std::env::var_os("CARGO_FEATURE_TEST_UTIL").is_some() {
            native.define("PXUI_SECURE_TEST_UTIL", None);
        }
        native.compile("pxui_secure_input");
        println!("cargo:rustc-link-lib=framework=AppKit");
        println!("cargo:rustc-link-lib=framework=Carbon");
    }
}
