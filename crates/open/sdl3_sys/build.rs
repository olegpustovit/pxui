use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

// Locate SDL3 or one of its satellites (`pkg` is the pkg-config name, `lib` the library, e.g. SDL3_image):
// $SDL3_DIR (include/ and lib/ beneath it), then pkg-config, then the MSYS2 prefix.
fn run_pkg_config(pkg: &str, lib: &str, argument: &str) -> String {
    println!("cargo:rerun-if-env-changed=SDL3_DIR");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        let directory = env::var_os("SDL3_DIR")
            .unwrap_or_else(|| build_failure("iOS requires SDL3_DIR from packaging/build-sdl-ios.sh; host SDL cannot be used".into()));
        let directory = PathBuf::from(directory);
        let output = Command::new("pkg-config")
            .env_remove("PKG_CONFIG_PATH")
            .env_remove("PKG_CONFIG_SYSROOT_DIR")
            .env("PKG_CONFIG_LIBDIR", directory.join("lib/pkgconfig"))
            .args(["--static", argument, pkg])
            .output().expect("pkg-config is required for the iOS SDL static dependencies");
        if !output.status.success() {
            build_failure(format!("iOS {pkg}: {}", String::from_utf8_lossy(&output.stderr)));
        }
        return String::from_utf8(output.stdout).expect("pkg-config output must be UTF-8");
    }
    let prefix = |dir: &str| {
        if argument == "--cflags" {
            format!("-I{dir}/include")
        } else if lib == "SDL3" {
            format!("-L{dir}/lib -lSDL3")
        } else {
            format!("-L{dir}/lib -l{lib} -lSDL3")
        }
    };
    if let Some(dir) = env::var_os("SDL3_DIR") {
        return prefix(&dir.to_string_lossy().replace('\\', "/"));
    }
    let program = env::var_os("PKG_CONFIG").unwrap_or_else(|| "pkg-config".into());
    if let Ok(output) = Command::new(program).arg(argument).arg(pkg).output() {
        if output.status.success() {
            return String::from_utf8(output.stdout).expect("pkg-config output must be UTF-8");
        }
    }
    let msys = ["C:/msys64/mingw64", "C:/msys64/ucrt64"]
        .into_iter()
        .find(|dir| std::path::Path::new(dir).join("include/SDL3/SDL.h").exists());
    match msys {
        Some(dir) => prefix(dir),
        None => build_failure(format!("{pkg} not found: set SDL3_DIR, or install pkg-config with its development package")),
    }
}

fn words(value: &str) -> Vec<&str> {
    value.split_whitespace().collect()
}

fn emit_sdl_link_flags(pkg: &str, library: &str, out: &std::path::Path) {
    let flags = run_pkg_config(pkg, library, "--libs");
    if env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-gnu") {
        let archive = format!("lib{library}.dll.a");
        let source = flags.split_whitespace().filter_map(|flag| flag.strip_prefix("-L"))
            .map(|dir| PathBuf::from(dir).join(&archive)).find(|path| path.is_file());
        if let Some(source) = source {
            // MSYS2 import archives contain COFF objects with prebuilt import
            // tables. LLD can delay imports only when it builds those tables
            // itself. Preserve the same exports in a short COFF archive.
            println!("cargo:rerun-if-changed={}", source.display());
            let bytes = fs::read(&source).expect("read SDL import archive");
            let entries = gnu_archive_symbols(&bytes);
            let definition = out.join(format!("{library}.def"));
            let mut exports = format!("LIBRARY {library}.dll\nEXPORTS\n");
            for entry in &entries {
                if let Some(name) = entry.strip_prefix("__imp_") {
                    let data = if entries.contains(name) { "" } else { " DATA" };
                    exports.push_str(&format!("{name}{data}\n"));
                }
            }
            fs::write(&definition, exports).expect("write SDL export definition");
            let rustc = env::var_os("RUSTC").expect("Cargo sets RUSTC");
            let target = Command::new(rustc).args(["--print", "target-libdir", "--target", "x86_64-pc-windows-gnu"])
                .output().expect("query Windows toolchain");
            assert!(target.status.success(), "rustc could not locate its Windows toolchain");
            let target = String::from_utf8(target.stdout).expect("UTF-8 toolchain directory");
            let rust_lld = PathBuf::from(target.trim()).join("../bin").join(format!("rust-lld{}", env::consts::EXE_SUFFIX));
            let status = Command::new(rust_lld).args(["-flavor", "link", "/lib", "/machine:x64"])
                .arg(format!("/def:{}", definition.display())).arg(format!("/out:{}", out.join(archive).display()))
                .status().expect("generate short SDL import archive");
            assert!(status.success(), "could not produce short COFF imports for {library}");
            println!("cargo:rustc-link-search=native={}", out.display());
        }
    }
    emit_link_flags(&flags);
}

fn gnu_archive_symbols(bytes: &[u8]) -> BTreeSet<&str> {
    assert!(bytes.starts_with(b"!<arch>\n/ "), "missing GNU archive symbol directory");
    let size: usize = std::str::from_utf8(&bytes[56..66]).expect("archive size").trim().parse().expect("numeric archive size");
    let table = &bytes[68..68 + size];
    let count = u32::from_be_bytes(table[..4].try_into().unwrap()) as usize;
    table[4 + 4 * count..].split(|byte| *byte == 0)
        .map(|name| std::str::from_utf8(name).expect("UTF-8 archive symbol"))
        .collect()
}

fn apply_cflags(c: &mut cc::Build, cflags: &str) {
    for flag in words(cflags) {
        if let Some(path) = flag.strip_prefix("-I") {
            c.include(path);
        } else if let Some(definition) = flag.strip_prefix("-D") {
            c.define(definition.split('=').next().unwrap(), definition.split_once('=').map(|(_, value)| value));
        } else {
            c.flag(flag);
        }
    }
}

fn emit_link_flags(libs: &str) {
    let library_flags: Vec<_> = words(libs);
    let mut index = 0;
    while index < library_flags.len() {
        let flag = library_flags[index];
        if let Some(path) = flag.strip_prefix("-L") {
            println!("cargo:rustc-link-search=native={path}");
        } else if let Some(path) = flag.strip_prefix("-F") {
            println!("cargo:rustc-link-search=framework={path}");
        } else if let Some(library) = flag.strip_prefix("-l") {
            println!("cargo:rustc-link-lib={library}");
        } else if flag == "-pthread" {
            println!("cargo:rustc-link-arg=-pthread");
        } else if flag == "-framework" {
            index += 1;
            println!("cargo:rustc-link-lib=framework={}", library_flags[index]);
        } else if let Some(framework) = flag.strip_prefix("-framework=") {
            println!("cargo:rustc-link-lib=framework={framework}");
        } else if let Some(framework) = flag.strip_prefix("-Wl,-framework,") {
            println!("cargo:rustc-link-lib=framework={framework}");
        } else if let Some(framework) = flag.strip_prefix("-Wl,-weak_framework,") {
            // SDL's optional CoreHaptics framework is present throughout the iOS 18 deployment floor.
            println!("cargo:rustc-link-lib=framework={framework}");
        } else {
            println!("cargo:rustc-link-arg={flag}");
        }
        index += 1;
    }
}

// One bridge per satellite (`{key}` of the lock entry); the lock floor becomes a compile-time assertion on its headers.
fn satellite(root: &std::path::Path, out: &std::path::Path, lock: &str, key: &str, pkg: &str, lib: &str) {
    let source = format!("src/{}_bridge.c", key.trim_start_matches("sdl3_"));
    println!("cargo:rerun-if-changed={source}");
    let entry = lock
        .lines()
        .map(|line| line.trim().trim_start_matches('('))
        .find(|line| line.starts_with(&format!("{key} ")))
        .unwrap_or_else(|| build_failure(format!("{key} entry in packaging/sdl3.lock")));
    let floor = entry
        .split("(floor ")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .expect("floor in packaging/sdl3.lock");
    let v: Vec<u32> = floor.split('.').map(|part| part.parse().expect("numeric floor")).collect();
    assert_eq!(v.len(), 3, "floor must be major.minor.patch");
    let dir = out.join(key);
    fs::create_dir_all(&dir).expect("create satellite out dir");
    fs::write(
        dir.join("floor.h"),
        format!(
            "#define PXUI_FLOOR_MAJOR {}\n#define PXUI_FLOOR_MINOR {}\n#define PXUI_FLOOR_PATCH {}\n",
            v[0], v[1], v[2]
        ),
    )
    .expect("write floor.h");
    let mut c = cc::Build::new();
    c.file(root.join(&source)).include(&dir).std("c11").warnings(true).flag_if_supported("-Werror");
    apply_cflags(&mut c, &run_pkg_config(pkg, lib, "--cflags"));
    c.compile(&format!("pxui_{key}_sys"));
    emit_sdl_link_flags(pkg, lib, out);
}

fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let lock_path = root.join("../../../packaging/sdl3.lock");
    let abi_path = root.join("abi.sexp");
    println!("cargo:rerun-if-changed={}", lock_path.display());
    println!("cargo:rerun-if-changed={}", abi_path.display());
    println!("cargo:rerun-if-changed=src/bridge.c");
    println!("cargo:rerun-if-changed=src/dialog.c");
    println!("cargo:rerun-if-changed=src/dialog.h");
    println!("cargo:rerun-if-changed=src/test_helpers.c");
    println!("cargo:rerun-if-changed=src/platform.c");
    println!("cargo:rerun-if-changed=src/app_chrome.h");
    println!("cargo:rerun-if-changed=src/app_chrome_queue.c");

    let lock = fs::read_to_string(&lock_path).expect("read packaging/sdl3.lock");
    let entry = lock.lines()
        .map(str::trim)
        .find(|line| line.starts_with("((sdl3 "))
        .expect("sdl3 entry in packaging/sdl3.lock");
    let lock_words: Vec<_> = words(entry);
    let floor = lock_words
        .windows(2)
        .find(|pair| pair[0] == "(floor")
        .and_then(|pair| pair[1].strip_suffix(')'))
        .expect("SDL3 floor in packaging/sdl3.lock");
    let version: Vec<u32> = floor
        .split('.')
        .map(|part| part.parse().expect("numeric SDL3 floor"))
        .collect();
    assert_eq!(version.len(), 3, "SDL3 floor must be major.minor.patch");

    let abi = fs::read_to_string(&abi_path).expect("read SDL3 ABI manifest");
    let mut header = format!(
        "#include <SDL3/SDL.h>\n#include <stddef.h>\n\
         _Static_assert(SDL_MAJOR_VERSION == {major}, \"SDL3 major version changed\");\n\
         _Static_assert(SDL_VERSION >= SDL_VERSIONNUM({major}, {minor}, {patch}), \"SDL3 headers are below packaging/sdl3.lock floor\");\n",
        major = version[0],
        minor = version[1],
        patch = version[2]
    );
    for line in abi.lines().map(str::trim).filter(|line| !line.starts_with(';')) {
        let fields: Vec<_> = line
            .split(|character: char| character == '(' || character == ')' || character.is_whitespace())
            .filter(|field| !field.is_empty())
            .collect();
        if fields.first().is_none_or(|name| !name.starts_with("SDL_")) {
            continue;
        }
        assert!(fields.len() >= 3, "malformed SDL ABI entry: {line}");
        let name = fields[0];
        let size: usize = fields[1].parse().expect("SDL ABI size");
        let align: usize = fields[2].parse().expect("SDL ABI alignment");
        header.push_str(&format!(
            "_Static_assert(sizeof({name}) == {size}, \"{name} size changed\");\n\
             _Static_assert(_Alignof({name}) == {align}, \"{name} alignment changed\");\n"
        ));
        for pair in fields[3..].chunks_exact(2) {
            let offset: usize = pair[1].parse().expect("SDL ABI field offset");
            header.push_str(&format!(
                "_Static_assert(offsetof({name}, {field}) == {offset}, \"{name}.{field} moved\");\n",
                field = pair[0]
            ));
        }
    }
    fs::write(out.join("sdl3_abi.h"), header).expect("write SDL3 ABI assertions");

    let target = env::var("CARGO_CFG_TARGET_OS").unwrap();
    if target == "macos" || target == "ios" {
        println!("cargo:rerun-if-changed=src/preferences.m");
        println!("cargo:rerun-if-changed=src/preferences.h");
        println!("cargo:rerun-if-changed=src/metal_link.h");
        println!("cargo:rerun-if-changed=src/metal_link.m");
        let mut preferences = cc::Build::new();
        preferences.files(["src/preferences.m", "src/metal_link.m"]).flag("-fobjc-arc").flag("-fblocks")
            .warnings(true).flag_if_supported("-Werror");
        if env::var_os("CARGO_FEATURE_TEST_UTIL").is_some() { preferences.define("PXUI_SDL3_TEST_UTIL", None); }
        apply_cflags(&mut preferences, &run_pkg_config("sdl3", "SDL3", "--cflags"));
        preferences.compile("pxui_sdl3_preferences");
    }
    let mut c = cc::Build::new();
    c.files(["src/bridge.c", "src/dialog.c", "src/platform.c", "src/app_chrome_queue.c", "src/test_helpers.c"])
        .include("src")
        .include(&out)
        .std("c11")
        .warnings(true)
        .flag_if_supported("-Werror");
    apply_cflags(&mut c, &run_pkg_config("sdl3", "SDL3", "--cflags"));
    if env::var_os("CARGO_FEATURE_TEST_UTIL").is_some() {
        c.define("PXUI_SDL3_TEST_UTIL", None);
    }
    if target == "macos" {
        c.define("PXUI_SDL3_MACOS", None).flag_if_supported("-fblocks");
    } else if target == "ios" {
        c.define("PXUI_SDL3_IOS", None);
    }
    c.compile("pxui_sdl3_sys");

    emit_sdl_link_flags("sdl3", "SDL3", &out);
    for (key, pkg, lib) in [("sdl3_image", "sdl3-image", "SDL3_image"), ("sdl3_mixer", "sdl3-mixer", "SDL3_mixer")] {
        if env::var_os(format!("CARGO_FEATURE_{}", key.trim_start_matches("sdl3_").to_uppercase())).is_some() {
            satellite(&root, &out, &lock, key, pkg, lib);
        }
    }
    if target == "macos" || target == "ios" { println!("cargo:rerun-if-changed=src/clipboard_apple.m"); }
    if target == "macos" {
        println!("cargo:rerun-if-changed=src/chrome.m");
        println!("cargo:rerun-if-changed=src/chrome.h");
        println!("cargo:rerun-if-changed=src/pacing_mac.m");
        println!("cargo:rerun-if-changed=src/pointing.m");
        println!("cargo:rerun-if-changed=src/ax.m");
        println!("cargo:rerun-if-changed=src/ax.h");
        println!("cargo:rerun-if-changed=src/app_chrome_mac.m");
        println!("cargo:rerun-if-changed=src/keys_mac.m");
        let mut chrome = cc::Build::new();
        chrome.files(["src/chrome.m", "src/ax.m", "src/pacing_mac.m", "src/pointing.m", "src/app_chrome_mac.m", "src/keys_mac.m", "src/clipboard_apple.m"]).define("PXUI_SDL3_MACOS", None).flag("-fobjc-arc").flag("-fblocks").warnings(true).flag_if_supported("-Werror");
        if env::var_os("CARGO_FEATURE_TEST_UTIL").is_some() {
            chrome.define("PXUI_SDL3_TEST_UTIL", None);
            println!("cargo:rustc-link-lib=framework=Metal");
        }
        apply_cflags(&mut chrome, &run_pkg_config("sdl3", "SDL3", "--cflags"));
        chrome.compile("pxui_sdl3_chrome");
        println!("cargo:rustc-link-lib=framework=AppKit");
        println!("cargo:rustc-link-lib=framework=QuartzCore");
        println!("cargo:rustc-link-lib=objc");
        println!("cargo:rustc-link-lib=framework=CoreFoundation");
        println!("cargo:rustc-link-lib=framework=ApplicationServices");
        println!("cargo:rustc-link-lib=framework=UserNotifications");
    } else if target == "ios" {
        println!("cargo:rerun-if-changed=src/dialog_ios.m");
        println!("cargo:rustc-link-lib=framework=UniformTypeIdentifiers");
        println!("cargo:rerun-if-changed=src/ios.m");
        println!("cargo:rerun-if-changed=src/text_ios.m");
        println!("cargo:rerun-if-changed=src/text_ios.h");
        println!("cargo:rerun-if-changed=src/ios.h");
        println!("cargo:rerun-if-changed=src/app_chrome_ios.m");
        println!("cargo:rustc-link-lib=framework=UserNotifications");
        let mut native = cc::Build::new();
        native.file("src/ios.m").file("src/dialog_ios.m").file("src/text_ios.m").file("src/app_chrome_ios.m").file("src/clipboard_apple.m").include("src").define("PXUI_SDL3_IOS", None)
            .flag("-fobjc-arc").flag("-fblocks").warnings(true).flag_if_supported("-Werror");
        if env::var_os("CARGO_FEATURE_TEST_UTIL").is_some() { native.define("PXUI_SDL3_TEST_UTIL", None); }
        apply_cflags(&mut native, &run_pkg_config("sdl3", "SDL3", "--cflags"));
        native.compile("pxui_sdl3_ios");
    }
}

fn build_failure(message: String) -> ! {
    eprintln!("{message}");
    std::process::exit(1)
}
