#![cfg(target_os = "linux")]

use std::{fs::OpenOptions, os::fd::AsRawFd};
use vulkan_sys as _;

unsafe extern "C" {
    fn rv_dmabuf_size_at_least(fd: i32, required: u64) -> bool;
    fn rv_linear_extent(width: u32, height: u32, offset: u64, stride: u64, format: i32) -> u64;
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
    // An open fd that cannot seek is the driver's to judge.
    let (reader, _writer) = std::io::pipe().unwrap();
    assert!(unsafe { rv_dmabuf_size_at_least(reader.as_raw_fd(), 1 << 40) });
}

#[test]
fn a_linear_buffer_needs_only_the_bytes_its_texels_reach() {
    const RGBA8: i32 = 1;
    const RGBA16F: i32 = 4;
    let extent = |width, height, offset, stride, format| unsafe { rv_linear_extent(width, height, offset, stride, format) };
    // Mesa's own size for this image is 780 rows; a program allocates the 777 it has, rounded to pages.
    let needed = extent(333, 777, 0, 1344, RGBA8);
    assert_eq!(needed, 1344 * 776 + 333 * 4);
    assert!(needed <= (1344 * 777_u64).next_multiple_of(4096) && needed <= 1344 * 777);
    assert_eq!(extent(1, 1, 64, 256, RGBA16F), 64 + 8);
    // No 32-bit wrap at the largest stride a buffer can name.
    assert_eq!(extent(16384, 16384, 0, u64::from(u32::MAX), RGBA8), u64::from(u32::MAX) * 16383 + 16384 * 4);
}
