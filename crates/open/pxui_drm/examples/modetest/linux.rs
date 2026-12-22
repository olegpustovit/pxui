use ogpu_core::{
    backend as gpu, dmabuf,
    render_pass::{Load, Store},
};
use pxui_drm::{Console, Dmabuf, Window};
use std::{
    io::{BufWriter, Write},
    os::fd::AsFd,
    process::Command,
    time::{Duration, Instant},
};

type Failure = Box<dyn std::error::Error>;

// Clear both scanout surfaces once on the GPU. Flip between nearby shades without any per-frame GPU setup.
fn paint(buffers: [Dmabuf; 2]) -> Result<(), ogpu_core::error::Error> {
    let device = gpu::create_device(ogpu_vulkan::backend::create())?;
    let queue = gpu::create_queue(&device)?;
    for (i, b) in buffers.iter().enumerate() {
        let target = gpu::import_dmabuf(
            &device,
            &dmabuf::Dmabuf {
                width: b.width,
                height: b.height,
                fourcc: b.fourcc,
                modifier: b.modifier,
                planes: &[b.plane()],
            },
            true,
        )?;
        let commands = gpu::begin_commands(&queue)?;
        let encoder = gpu::render_encoder(
            &commands,
            &gpu::RenderTarget {
                colors: vec![gpu::ColorAttachment {
                    texture: target.clone(),
                    resolve: None,
                    load: Load::Clear,
                    store: Store::Store,
                    clear: (0.03, 0.22 + 0.01 * i as f64, 0.45, 1.),
                }],
                depth: None,
            },
        )?;
        gpu::end_render(&encoder)?;
        let receipt = gpu::commit(&commands)?;
        let fence = gpu::export_sync_file(&queue)?;
        if !ogpu_vulkan::vulkan::wait_sync_file(fence.as_fd(), Some(Duration::from_secs(2)))
            .unwrap_or(false)
            || gpu::status(&queue, receipt)? != gpu::Status::Completed
        {
            return Err(ogpu_core::error::make(
                "modetest",
                ogpu_core::error::ErrorKind::Io,
                "GPU clear fence",
            ));
        }
        gpu::destroy_texture(&target)?;
    }
    gpu::destroy_queue(&queue)?;
    gpu::destroy_device(&device)
}
fn test() -> Result<(), Failure> {
    let mut log = BufWriter::new(std::fs::File::create_new("modetest.csv")?);
    writeln!(log, "sequence,monotonic_ns,interval_ns")?;
    let mut w = Window::open("modetest", 0, 0)?;
    let mut events = Vec::with_capacity(4096);
    let mut previous = 0;
    let mut generation = 0;
    let mut end = None;
    loop {
        events.clear();
        if !w.pump(&mut events) {
            return Err("seat dispatch failed".into());
        }
        if events.contains(&input::Event::KeyPressed(input::Key::Escape)) {
            break;
        }
        let stats = w.frame_stats();
        let now = stats.presented_ns;
        if now != previous {
            writeln!(
                log,
                "{},{},{}",
                stats.presented,
                now,
                if previous == 0 {
                    0
                } else {
                    now.saturating_sub(previous)
                }
            )?;
            previous = now;
        }
        if end.is_some_and(|at| w.time() >= at) {
            break;
        }
        if w.frame_ready() {
            if w.generation() != generation {
                paint([w.export(0)?, w.export(1)?]).map_err(|e| ogpu_core::error::to_string(&e))?;
                generation = w.generation();
                end.get_or_insert(w.time() + 10.);
            }
            w.request_frame();
            w.present(None, None)?;
        }
        w.wait(end);
    }
    log.flush()?;
    if previous == 0 {
        return Err("no page flip events".into());
    }
    Ok(())
}
pub fn run() -> Result<(), Failure> {
    match std::env::args().nth(1).as_deref() {
        None => {
            paint([pxui_drm::probe(None)?, pxui_drm::probe(None)?])
                .map_err(|e| ogpu_core::error::to_string(&e))?;
            eprintln!("two Vulkan clears and sync_file waits passed");
            Ok(())
        }
        Some("--console") => {
            let _guard = Console::acquire()?;
            let start = Instant::now();
            let mut child = Command::new(std::env::current_exe()?)
                .arg("--worker")
                .env("PXUI_MODETEST_WORKER", "1")
                .spawn()?;
            loop {
                if let Some(status) = child.try_wait()? {
                    return if status.success() {
                        Ok(())
                    } else {
                        Err("modetest failed".into())
                    };
                }
                if start.elapsed() > Duration::from_secs(15) {
                    let _ = child.kill();
                    return Err("modetest watchdog timeout".into());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        Some("--worker") if std::env::var_os("PXUI_MODETEST_WORKER").is_some() => test(),
        _ => Err("usage: modetest [--console]".into()),
    }
}
