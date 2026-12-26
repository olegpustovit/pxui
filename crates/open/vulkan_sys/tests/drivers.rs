//! Which Vulkan drivers a start opens, on machines made of folders. None means that the loader searches for itself.
#![cfg(target_os = "linux")]
use std::ffi::{CString, c_char};
use std::path::{Path, PathBuf};
use vulkan_sys as _;

unsafe extern "C" { fn rv_driver_choice(root: *const c_char, env: *const c_char, out: *mut c_char, size: usize) -> u32; }

struct Machine(PathBuf);
impl Drop for Machine { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

impl Machine {
    /// A machine with these kernel drivers, one a GPU, and every driver file Fedora installs.
    fn new(name: &str, gpus: &[&str]) -> Self {
        let root = std::env::temp_dir().join(format!("vulkan-drivers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let this = Self(root);
        std::fs::create_dir_all(this.0.join("sys/class/drm/card0-DP-1")).unwrap();
        for (at, gpu) in gpus.iter().enumerate() {
            let device = this.0.join(format!("sys/class/drm/renderD{}/device", 128 + at));
            std::fs::create_dir_all(&device).unwrap();
            std::os::unix::fs::symlink(format!("../../../../bus/pci/drivers/{gpu}"), device.join("driver")).unwrap();
        }
        for driver in ["nvidia", "radeon", "intel", "intel_hasvk", "nouveau", "asahi", "lvp", "virtio"] {
            this.file("/usr/share", &format!("{driver}_icd.x86_64.json"), &format!("/usr/lib64/{driver}.so"));
        }
        this
    }
    fn file(&self, folder: &str, name: &str, library: &str) {
        let folder = self.0.join(folder.trim_start_matches('/')).join("vulkan/icd.d");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(name), format!("{{\n  \"ICD\": {{ \"api_version\": \"1.4.0\", \"library_path\" : \"{library}\" }}\n}}")).unwrap();
    }
    fn remove(&self, path: &str) { std::fs::remove_file(self.0.join(path)).unwrap(); }
    fn opens(&self, env: &str) -> Vec<String> {
        let text = |s: &Path| CString::new(s.to_str().unwrap()).unwrap();
        let (root, env, mut out) = (text(&self.0), CString::new(env).unwrap(), [0u8; 4096]);
        unsafe { rv_driver_choice(root.as_ptr(), env.as_ptr(), out.as_mut_ptr().cast(), out.len()) };
        let out = std::ffi::CStr::from_bytes_until_nul(&out).unwrap().to_str().unwrap();
        out.lines().map(|l| l.rsplit('/').next().unwrap().trim_end_matches(".so").to_owned()).collect()
    }
}

const NONE: [&str; 0] = [];

#[test]
fn each_gpu_gets_its_own_drivers() {
    for (name, gpus, drivers) in [
        ("nvidia", &["nvidia"][..], &["nvidia"][..]), ("amd", &["amdgpu"], &["radeon"]), ("two-amd", &["amdgpu", "amdgpu"], &["radeon"]),
        ("intel", &["i915"], &["intel", "intel_hasvk"]), ("xe", &["xe"], &["intel"]), ("nouveau", &["nouveau"], &["nouveau"]),
        // Apple's GPU. The screen is another device there, without a render node.
        ("asahi", &["asahi"], &["asahi"]),
        ("intel-nvidia", &["i915", "nvidia"], &["nvidia", "intel", "intel_hasvk"]), ("amd-nvidia", &["amdgpu", "nvidia"], &["nvidia", "radeon"]),
        // one driver for both, listed once
        ("i915-xe", &["i915", "xe"], &["intel", "intel_hasvk"]),
    ] {
        assert_eq!(Machine::new(name, gpus).opens("HOME=/home/me"), drivers, "{name}");
    }
}

#[test]
fn an_uncertain_machine_is_left_to_the_loader() {
    // software only, a virtual machine, an old Radeon, an unknown one beside a known one
    for (name, gpus) in [("software", &[][..]), ("virtual", &["virtio-pci"]), ("old", &["radeon"]), ("mixed", &["i915", "strange"])] {
        assert_eq!(Machine::new(name, gpus).opens(""), NONE, "{name}");
    }
    let hidden = Machine::new("nvidia-without-node", &["i915"]);
    std::fs::create_dir_all(hidden.0.join("sys/module/nvidia")).unwrap();
    assert_eq!(hidden.opens(""), NONE);

    let missing = Machine::new("missing", &["i915", "nvidia"]);
    missing.remove("usr/share/vulkan/icd.d/nvidia_icd.x86_64.json");
    assert_eq!(missing.opens(""), NONE, "one GPU of two has no driver");
    missing.file("/usr/share", "nvidia_icd.json", "/usr/lib/wrong-architecture.so");
    assert_eq!(missing.opens(""), NONE);
    missing.file("/usr/share", "nvidia_icd.json", "../lib/relative.so");
    assert_eq!(missing.opens(""), NONE);
    missing.file("/etc", "nvidia_icd.json", "libGLX_nvidia.so.0");
    assert_eq!(missing.opens(""), ["libEGL_nvidia.so.0", "intel", "intel_hasvk"], "a name for the system to find, in /etc");

    let optional = Machine::new("no-hasvk", &["i915"]);
    optional.remove("usr/share/vulkan/icd.d/intel_hasvk_icd.x86_64.json");
    assert_eq!(optional.opens(""), ["intel"], "only old GPUs need the other one");
    std::fs::write(optional.0.join("usr/share/vulkan/icd.d/intel_icd.x86_64.json"), "{ \"ICD\": { \"library_path\"").unwrap();
    assert_eq!(optional.opens(""), NONE, "a damaged file");
}

#[test]
fn nvidia_opens_without_x11_where_there_is_none() {
    let machine = Machine::new("lean", &["nvidia"]);
    for (library, env, opened) in [("/usr/lib64/libGLX_nvidia.so.0", "", "libEGL_nvidia.so.0"), ("/usr/lib64/libGLX_nvidia.so.0", "DISPLAY=", "libEGL_nvidia.so.0"),
        ("/usr/lib64/libGLX_nvidia.so.0", "DISPLAY=:0", "libGLX_nvidia.so.0"), ("/old/libGLX_nvidia.so.0", "", "libGLX_nvidia.so.0")] {
        machine.file("/usr/share", "nvidia_icd.x86_64.json", library);
        assert_eq!(machine.opens(env), [opened], "{library} {env}");
    }
}

#[test]
fn a_choice_of_the_user_wins() {
    let machine = Machine::new("chosen", &["nvidia"]);
    for name in ["VK_DRIVER_FILES", "VK_ICD_FILENAMES", "VK_ADD_DRIVER_FILES", "VK_LOADER_DRIVERS_SELECT", "VK_LOADER_DRIVERS_DISABLE"] {
        assert_eq!(machine.opens(&format!("{name}=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json")), NONE, "{name}");
        assert_eq!(machine.opens(&format!("{name}=")), NONE, "{name} set to nothing");
    }
    let usual = "HOME=/home/me\nXDG_DATA_DIRS=/usr/local/share/:/usr/share/:/opt/more";
    assert_eq!(machine.opens(usual), ["nvidia"]);
    std::fs::create_dir_all(machine.0.join("home/me/.local/share/vulkan/icd.d")).unwrap();
    assert_eq!(machine.opens(usual), ["nvidia"], "an empty folder");
    // Mesa built at home, a driver in another folder the loader reads
    for (at, (folder, env)) in [("/home/me/.local/share", usual), ("/home/me/.config", usual), ("/opt/more", usual), ("/etc/xdg", usual),
        ("/data", "XDG_DATA_HOME=/data"), ("/config", "XDG_CONFIG_HOME=/config"), ("/dirs", "XDG_CONFIG_DIRS=/etc/xdg:/dirs")].into_iter().enumerate() {
        let machine = Machine::new(&format!("own-{at}"), &["nvidia"]);
        machine.file(folder, "radeon_icd.x86_64.json", "/home/me/mesa/radeon.so");
        assert_eq!(machine.opens(env), NONE, "{folder}");
    }
}
