//! Atomic KMS screen host. Linux only.
#![cfg(target_os = "linux")]

#[cfg(test)]
mod tests {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn pd_choices() -> i32;
        fn pd_probe(card: i32, render: i32) -> i32;
    }
    #[test]
    fn mode_and_plane_selection() {
        assert_eq!(unsafe { pd_choices() }, 1);
    }
    #[test]
    fn window_render_node() {
        if std::env::var_os("PXUI_DRM_PROBE").is_none() {
            return;
        }
        let card = std::env::var_os("PXUI_DRM_CARD").map(|path| std::fs::File::open(path).unwrap());
        let render = std::fs::File::options()
            .read(true)
            .write(true)
            .open("/dev/dri/renderD128")
            .unwrap();
        assert_eq!(
            unsafe {
                pd_probe(
                    card.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                    render.as_raw_fd(),
                )
            },
            0
        );
    }
}
