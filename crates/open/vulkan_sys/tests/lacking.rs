//! A GPU without shaderFloat64 and without stores from vertex shaders, as with Mesa's driver for Apple's GPUs: PXUI still starts.
//! The GPU is this machine's; lacking_layer.c, a Vulkan layer, hides the two features and refuses a device that asks for them.
//! Set VK_ADD_LAYER_PATH to the folder PXUI_LACKING_KEEP names and VK_INSTANCE_LAYERS=VK_LAYER_PXUI_lacking to run anything so.
#![cfg(target_os = "linux")]
use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use vulkan_sys as _;

unsafe extern "C" {
    fn rv_device_create(validation: bool, fatal: bool, rays: bool, cache: *const c_char, other: *const c_char, shaders: u64,
        out: *mut *mut c_void, second: *mut *mut c_void) -> i32;
    fn rv_device_destroy(device: *mut c_void);
}

fn layer(folder: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    let library = folder.join("libpxui_lacking.so");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/lacking_layer.c");
    let built = Command::new("cc").args(["-shared", "-fPIC", "-O1", "-Wall", "-Werror", "-o"]).args([&library, &source]).status().unwrap();
    assert!(built.success(), "the stand-in layer did not compile");
    std::fs::write(folder.join("pxui_lacking.json"), format!(
        r#"{{"file_format_version": "1.2.0", "layer": {{"name": "VK_LAYER_PXUI_lacking", "type": "GLOBAL", "library_path": "{}",
"api_version": "1.3.0", "implementation_version": "1", "description": "A GPU without doubles and vertex stores"}}}}"#,
        library.display())).unwrap();
}

#[test]
fn starts_without_doubles_and_vertex_stores() {
    if std::env::var_os("PXUI_LACKING_CHILD").is_some() {
        let mut device = null_mut();
        assert_eq!(unsafe { rv_device_create(false, false, false, null(), null(), 0, &mut device, null_mut()) }, 0);
        unsafe { rv_device_destroy(device) };
        return;
    }
    let keep = std::env::var_os("PXUI_LACKING_KEEP").map(PathBuf::from);
    let folder = keep.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("pxui-lacking-{}", std::process::id())));
    layer(&folder);
    let run = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "starts_without_doubles_and_vertex_stores", "--nocapture"])
        .env("PXUI_LACKING_CHILD", "1").env("VK_ADD_LAYER_PATH", &folder).env("VK_INSTANCE_LAYERS", "VK_LAYER_PXUI_lacking")
        .output().unwrap();
    let said = String::from_utf8_lossy(&run.stderr);
    if keep.is_none() {
        std::fs::remove_dir_all(&folder).unwrap();
    }
    assert!(run.status.success(), "{}\n{said}", String::from_utf8_lossy(&run.stdout));
    assert!(said.contains("stand-in: a device without"), "the layer was not in the way: {said}");
}
