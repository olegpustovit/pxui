//! Compiles the test-only GLSL conformance shaders with glslangValidator and spirv-link.
use std::{env, path::PathBuf, process::Command};

fn tool(name: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) { format!("{name}.exe") } else { name.to_owned() };
    let mut dirs: Vec<PathBuf> = env::var_os("PATH").map(|p| env::split_paths(&p).collect()).unwrap_or_default();
    for fallback in ["C:/msys64/mingw64/bin", "C:/msys64/ucrt64/bin", "C:/VulkanSDK/Bin"] {
        dirs.push(PathBuf::from(fallback));
    }
    dirs.into_iter().map(|d| d.join(&exe)).find(|p| p.is_file())
}

fn run(program: &PathBuf, dir: &PathBuf, args: &[&str]) -> bool {
    Command::new(program).current_dir(dir).args(args).status().is_ok_and(|s| s.success())
}

/// Builds the Wayland test shim where libwayland headers exist; the `wayland_probe` cfg gates the test that uses it.
/// Use the target pkg-config directories; only a native build can fall back to /usr/include.
fn wayland_probe() {
    println!("cargo:rustc-check-cfg=cfg(wayland_probe)");
    println!("cargo:rerun-if-changed=tests/wayland_probe.c");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }
    let pkg = Command::new("pkg-config").args(["--cflags-only-I", "wayland-client"]).output().ok().filter(|o| o.status.success());
    let mut dirs: Vec<String> = pkg.map(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().filter_map(|f| f.strip_prefix("-I")).map(str::to_owned).collect()).unwrap_or_default();
    if env::var_os("HOST") == env::var_os("TARGET") {
        dirs.push("/usr/include".to_owned());
    }
    if !dirs.iter().any(|d| std::path::Path::new(d).join("wayland-client.h").is_file()) {
        return;
    }
    cc::Build::new().file("tests/wayland_probe.c").includes(&dirs).cargo_metadata(false).warnings(true).compile("wayland_probe");
    // Link args are not propagated downstream, so only this package's own test binary gets the shim and libwayland-client.
    println!("cargo:rustc-link-arg={}/libwayland_probe.a", env::var("OUT_DIR").unwrap());
    println!("cargo:rustc-link-arg=-lwayland-client");
    println!("cargo:rustc-cfg=wayland_probe");
}

fn main() {
    wayland_probe();
    let source = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("tests/shaders");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed={}", source.display());
    println!("cargo:rerun-if-changed=build.rs");
    // Not PATH itself while the tools are there: every shell with another PATH would rebuild this crate and all that use it.
    let (Some(glslang), Some(link)) = (tool("glslangValidator"), tool("spirv-link")) else {
        println!("cargo:rerun-if-env-changed=PATH");
        println!("cargo:warning=glslangValidator or spirv-link not found: the gpu_ conformance tests cannot run");
        println!("cargo:rustc-env=OGPU_VK_SPV_DIR=");
        return;
    };
    for tool in [&glslang, &link] { println!("cargo:rerun-if-changed={}", tool.display()); }
    let target = "vulkan1.3";
    let compile = |entry: Option<&str>, name: &str, src: &str| -> bool {
        let output = out.join(format!("{name}.spv"));
        let input = source.join(src);
        let (output, input) = (output.to_string_lossy().into_owned(), input.to_string_lossy().into_owned());
        match entry {
            Some(entry) => run(&glslang, &source, &["--target-env", target, "-e", entry, "--source-entrypoint", "main", "-o", &output, &input]),
            None => run(&glslang, &source, &["--target-env", target, "-o", &output, &input]),
        }
    };
    let link_all = |names: &[&str], result: &str| -> bool {
        let mut args: Vec<String> = names.iter().map(|n| out.join(format!("{n}.spv")).to_string_lossy().into_owned()).collect();
        args.push("-o".to_owned());
        args.push(out.join(format!("{result}.spv")).to_string_lossy().into_owned());
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        run(&link, &source, &refs)
    };
    let mut ok = true;
    for name in ["sample_lod", "scale2", "scale3", "fill"] {
        ok &= compile(Some(name), name, &format!("{name}.comp"));
    }
    ok &= link_all(&["scale2", "scale3", "fill"], "library");
    for (name, src) in [
        ("flat_vertex", "flat_vertex.vert"),
        ("flat_fragment", "flat_fragment.frag"),
        ("argument_fragment", "argument_fragment.frag"),
        ("textured_fragment", "textured_fragment.frag"),
    ] {
        ok &= compile(None, name, src);
    }
    let traces = ["trace", "trace_instances", "trace_boxes", "trace_masked", "trace_capsules", "trace_motion", "trace_motion_instances", "emit_instances"];
    for name in traces {
        ok &= compile(Some(name), name, &format!("{name}.comp"));
    }
    ok &= link_all(&["trace", "trace_instances"], "rays");
    ok &= link_all(&["trace_boxes", "trace_masked", "trace_capsules", "trace_motion", "trace_motion_instances"], "rt_extra");
    if !ok {
        println!("cargo:warning=a conformance shader failed to compile");
        println!("cargo:rustc-env=OGPU_VK_SPV_DIR=");
        return;
    }
    println!("cargo:rustc-env=OGPU_VK_SPV_DIR={}", out.display());
}
