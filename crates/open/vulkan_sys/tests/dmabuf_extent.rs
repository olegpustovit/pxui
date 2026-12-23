#![cfg(target_os = "linux")]

use std::{fs::OpenOptions, os::fd::AsRawFd};
use vulkan_sys as _;

unsafe extern "C" {
    fn rv_dmabuf_size_at_least(fd: i32, required: u64) -> bool;
}

#[test]
fn checks_external_allocation_extent_before_import() {
    let path = std::env::temp_dir().join(format!("pxui-vulkan-extent-{}", std::process::id()));
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .unwrap();
    std::fs::remove_file(path).unwrap();
    file.set_len(4096).unwrap();
    let fd = file.as_raw_fd();
    assert!(unsafe { rv_dmabuf_size_at_least(fd, 4096) });
    assert!(!unsafe { rv_dmabuf_size_at_least(fd, 4097) });
    assert!(!unsafe { rv_dmabuf_size_at_least(-1, 0) });
}
