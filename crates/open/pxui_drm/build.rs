fn main() {
    println!("cargo:rerun-if-changed=src");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }
    let libs = [
        "libdrm",
        "gbm",
        "libseat",
        "libinput",
        "libudev",
        "xkbcommon",
    ];
    let mut build = cc::Build::new();
    if cfg!(feature = "test-device") {
        build.define("PXUI_DRM_TEST_DEVICE", None);
    }
    if let Ok(flags) = std::process::Command::new("pkg-config")
        .args(["--cflags-only-I", "--libs-only-L"])
        .args(libs)
        .output()
    {
        for flag in String::from_utf8_lossy(&flags.stdout).split_whitespace() {
            if let Some(dir) = flag.strip_prefix("-I") {
                build.include(dir);
            }
            if let Some(dir) = flag.strip_prefix("-L") {
                println!("cargo:rustc-link-search=native={dir}");
            }
        }
    }
    build
        .file("src/shim.c")
        .file("src/svg.c")
        .warnings_into_errors(true)
        .compile("pxui_drm_shim");
    for lib in libs {
        println!("cargo:rustc-link-lib={}", lib.trim_start_matches("lib"));
    }
}
