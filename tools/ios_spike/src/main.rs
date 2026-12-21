#[cfg(target_os = "ios")]
mod picker;
#[cfg(target_os = "ios")]
mod touch;
#[cfg(target_os = "ios")]
mod text;
#[cfg(target_os = "ios")]
mod push;

#[cfg(target_os = "ios")]
use pxui_host::Graphics;
#[cfg(target_os = "ios")]
#[path = "../../t/link_promotion.rs"]
mod link_promotion;

#[cfg(target_os = "ios")]
mod ios {
    use pxui_sdl::ios::{Schedule, Signal};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    struct Probe {
        ui: pxui::Ui,
        preferences: pxui_sdl::Preferences,
        system: pxui_sdl::PreferencesSnapshot,
        gallery: pxui_gallery::Gallery,
        graphics: pxui_host::Graphics,
        platform: pxui_host::Platform,
        encoded: pxui_host::Events,
        events: Vec<input::Event>,
        frames: usize,
        lifecycle: bool,
        paused: bool,
        resumed: bool,
        holding: bool,
        idle_until: Option<f64>,
        idle_callbacks: usize,
        worker: Option<std::thread::JoinHandle<bool>>,
        worker_started: f64,
        worker_woke: bool,
        keyboard_check: bool,
        saw_keyboard: bool,
        keyboard_hiding: bool,
        saw_hidden: bool,
        keyboard_samples: [usize; 2],
        keyboard_last: f32,
        background_worker: Option<(Arc<AtomicBool>, std::thread::JoinHandle<bool>)>,
        background_woke: bool,
        background_deadline: Option<f64>,
        background_timed: bool,
        background_reentrant: u8,
        picker: Option<super::picker::Probe>,
        touch: Option<super::touch::Probe>,
        text: Option<super::text::Probe>,
        push: Option<super::push::Probe>,
    }
    impl Probe {
        fn open(window: &mut pxui_sdl::Window) -> Result<Self, String> {
            extern "C" fn wake() {
                pxui_sdl::wake();
            }
            let preferences = window.preferences(wake)?;
            let extent = window.extent();
            let scale = window.scale();
            if extent.logical.0 <= 0
                || extent.logical.1 <= 0
                || extent.drawable.0 < extent.logical.0
                || extent.drawable.1 < extent.logical.1
                || !scale.is_finite()
                || scale < 1.0
            {
                return Err(format!("Invalid iOS extent: {extent:?}, scale={scale}"));
            }
            if !window.token()?.alive() {
                return Err("Metal layer token is not live".into());
            }
            let mut ui = pxui::Ui::new(&pxui::UiDesc::new(pxui::Platform::Apple).fonts(&[pxui::FontData(include_bytes!(
                    "../../../assets/fonts/Pragmasevka-Regular.ttf"
                ))])).expect("pxui Ui");
            let graphics = pxui_host::Graphics::open(window, &mut ui)
                .map_err(|error| error.to_string())?;
            Ok(Self {
                ui,
                preferences,
                system: pxui_sdl::PreferencesSnapshot {
                    appearance: u32::MAX,
                    reduced_motion: u32::MAX,
                    ..pxui_sdl::PreferencesSnapshot::default()
                },
                graphics,
                gallery: pxui_gallery::Gallery::new(),
                platform: pxui_host::Platform::default(),
                encoded: pxui_host::Events::default(),
                events: Vec::with_capacity(64),
                frames: 0,
                lifecycle: std::env::var_os("PXUI_IOS_LIFECYCLE_CHECK").is_some(),
                paused: false,
                resumed: false,
                holding: false,
                idle_until: None,
                idle_callbacks: 0,
                worker: None,
                worker_started: 0.0,
                worker_woke: false,
                keyboard_check: std::env::var_os("PXUI_IOS_KEYBOARD_CHECK").is_some() || std::env::var_os("PXUI_IOS_TEXT_CHECK").is_some(),
                saw_keyboard: false,
                keyboard_hiding: false,
                saw_hidden: false,
                keyboard_samples: [0; 2],
                keyboard_last: f32::NAN,
                background_worker: None,
                background_woke: false,
                background_deadline: None,
                background_timed: false,
                background_reentrant: 0,
                picker: std::env::var_os("PXUI_IOS_PICKER_CHECK").map(|_| super::picker::Probe::new(window.time())),
                touch: std::env::var_os("PXUI_IOS_TOUCH_CHECK").map(|_| super::touch::Probe::new()),
                text: std::env::var_os("PXUI_IOS_TEXT_CHECK").map(|_| super::text::Probe::new()),
                push: std::env::var_os("PXUI_IOS_PUSH_CHECK").map(|_| super::push::Probe::new(window.time())),
            })
        }
        fn sample_keyboard(&mut self, window: &pxui_sdl::Window) -> Result<sdl3_sys::ios::Environment, String> {
            let mut value = pxui_sdl::ios::environment(window)?;
            let keyboard = self.platform.keyboard();
            (value.keyboard_current, value.keyboard_flags) = (keyboard.frame, keyboard.flags);
            if value.keyboard_flags & 1 == 0 { return Err("Native keyboard guide is missing".into()); }
            let bottom = window.extent().logical.1 as f32 - value.safe_area[2];
            let from = value.keyboard_from[1].min(bottom);
            let to = value.keyboard_frame[1].min(bottom);
            let y = value.keyboard_current[1];
            if y > from.min(to) + 0.5 && y < from.max(to) - 0.5
                && (!self.keyboard_last.is_finite() || (y-self.keyboard_last).abs()>0.1) {
                let direction = usize::from(self.keyboard_hiding);
                self.keyboard_samples[direction] += 1;
                if self.keyboard_samples[direction] == 1 {
                    println!("PXUI_IOS_KEYBOARD_PRESENTATION direction={direction} current={:?} flags={}", value.keyboard_current, value.keyboard_flags);
                }
            }
            self.keyboard_last = y;
            Ok(value)
        }
        fn signal(
            &mut self,
            window: &mut pxui_sdl::Window,
            signal: Signal,
        ) -> Result<Schedule, String> {
            match signal {
                Signal::Paused => {
                    let frames = self.frames;
                    mem_sys::local_reset();
                    if self.graphics.can_draw()
                        || self.graphics.draw(window, &self.ui, None)
                            .map_err(|error| error.to_string())?
                        || self.frames != frames
                        || mem_sys::local_alloc_count() != 0
                    {
                        return Err("Inactive host submitted or allocated a frame".into());
                    }
                    self.paused = true;
                    println!("PXUI_IOS_PAUSED frames={frames} warm_rust_allocs=0");
                    if self.lifecycle && !self.background_woke && self.background_worker.is_none() {
                        let ready = Arc::new(AtomicBool::new(false));
                        let signal = ready.clone();
                        self.background_worker = Some((
                            ready,
                            std::thread::spawn(move || {
                                // Manual runtime diagnostic, not a unit-test wait.
                                std::thread::sleep(std::time::Duration::from_millis(150));
                                signal.store(true, Ordering::Release);
                                pxui_sdl::wake()
                            }),
                        ));
                    }
                    return Ok(Schedule::WaitUntil(None));
                }
                Signal::Control => {
                    let frames = self.frames;
                    mem_sys::local_reset();
                    if self.background_reentrant == 1 {
                        if self
                            .background_deadline
                            .is_none_or(|at| window.time() >= at)
                        {
                            return Err(
                                "Inactive nested-run-loop wake was lost until the timer".into()
                            );
                        }
                        self.background_reentrant = 2;
                        println!("PXUI_IOS_BACKGROUND_REENTRANT_OK frames={frames}");
                    }
                    if self.graphics.can_draw()
                        || self.graphics.draw(window, &self.ui, None)
                            .map_err(|error| error.to_string())?
                    {
                        return Err("Inactive control callback submitted a frame".into());
                    }
                    if self
                        .background_worker
                        .as_ref()
                        .is_some_and(|(ready, _)| ready.load(Ordering::Acquire))
                    {
                        let (_, worker) = self.background_worker.take().unwrap();
                        if !worker.join().map_err(|_| "Background worker panicked")? {
                            return Err("Background worker could not wake SDL".into());
                        }
                        self.background_woke = true;
                        self.background_deadline = Some(window.time() + 0.1);
                        if !sdl3_sys::ios::test_nested_wake() {
                            return Err(
                                "Native nested wake was not consumed by the busy guard".into()
                            );
                        }
                        self.background_reentrant = 1;
                        println!("PXUI_IOS_BACKGROUND_WORKER_OK frames={frames}");
                    }
                    if self
                        .background_deadline
                        .is_some_and(|at| window.time() >= at)
                    {
                        self.background_deadline = None;
                        self.background_timed = true;
                        println!("PXUI_IOS_BACKGROUND_DEADLINE_OK frames={frames}");
                    }
                    if self.frames != frames || mem_sys::local_alloc_count() != 0 {
                        return Err("Inactive control callback built or allocated a frame".into());
                    }
                    return Ok(Schedule::WaitUntil(self.background_deadline));
                }
                Signal::Resumed => {
                    if self.paused {
                        self.resumed = true;
                    }
                    self.ui.request_frame();
                    println!("PXUI_IOS_RESUMED frames={}", self.frames);
                    return Ok(Schedule::NextFrame);
                }
                Signal::LowMemory => return Ok(Schedule::NextFrame),
                Signal::Frame => {}
                _ => return Ok(Schedule::NextFrame),
            }
            if let Some(picker) = self.picker.as_mut() {
                if picker.step(window)? { self.picker = None; }
                return Ok(Schedule::NextFrame);
            }
            if let Some(push) = self.push.as_mut() {
                if push.step(window, &mut self.platform, &mut self.ui, &mut self.gallery)? {
                    self.push = None;
                }
                return Ok(Schedule::NextFrame);
            }
            mem_sys::local_reset();
            let system = self.preferences.snapshot();
            if system.appearance > 2
                || system.reduced_motion > 1
                || mem_sys::local_alloc_count() != 0
            {
                return Err("Invalid or allocating cached system preferences".into());
            }
            if system != self.system {
                self.system = system;
                println!(
                    "PXUI_IOS_PREFERENCES appearance={} reduced_motion={}",
                    system.appearance, system.reduced_motion
                );
            }
            if self.lifecycle && self.frames == 90 && !self.resumed {
                if !self.holding {
                    self.holding = true;
                    println!("PXUI_IOS_LIFECYCLE_READY frames=90");
                }
                return Ok(Schedule::WaitUntil(None));
            }
            if self.frames == 182 {
                if self.keyboard_check && !self.keyboard_hiding {
                    if !self.saw_keyboard {
                        return Err("Native keyboard geometry was never observed".into());
                    }
                    window.set_text_input(None)?;
                    self.keyboard_hiding = true;
                }
                if self.keyboard_check && !self.saw_hidden {
                    self.events.clear();
                    if !self.platform.pump(window, &mut self.events)
                        .map_err(|error| error.to_string())?
                    {
                        return Err("Window closed while hiding keyboard".into());
                    }
                    let k = self.platform.environment().keyboard_frame;
                    let current = self.sample_keyboard(window)?;
                    if self.platform.environment().keyboard_visible != 0
                        || (k[2] > 0.0
                            && k[3] > 0.0
                            && k[1] < window.extent().logical.1 as f32
                            && k[1] + k[3] > 0.0)
                        || current.keyboard_flags & 2 != 0
                        || current.keyboard_current[1] < window.extent().logical.1 as f32 - current.safe_area[2] - 0.5
                    {
                        return Ok(Schedule::NextFrame);
                    }
                    self.saw_hidden = true;
                    println!("PXUI_IOS_KEYBOARD_HIDDEN frame={k:?}");
                }
                if let Some(worker) = self.worker.take() {
                    if window.time() - self.worker_started < 0.1 {
                        return Err("Indefinitely idle loop polled before the worker wake".into());
                    }
                    if !worker.join().map_err(|_| "Wake worker panicked")? {
                        return Err("Idle worker could not wake SDL".into());
                    }
                    self.worker_woke = true;
                    println!("PXUI_IOS_WORKER_WAKE_OK frames=182");
                    return Ok(Schedule::Exit);
                }
                if let Some(at) = self.idle_until {
                    self.idle_callbacks += 1;
                    if window.time() >= at {
                        if self.idle_callbacks > 3 {
                            return Err(format!(
                                "Idle loop kept polling: {} callbacks",
                                self.idle_callbacks
                            ));
                        }
                        println!(
                            "PXUI_IOS_IDLE_OK callbacks={} frames=182",
                            self.idle_callbacks
                        );
                        self.worker_started = window.time();
                        // Manual runtime probe: leave the native display link fully idle first.
                        self.worker = Some(std::thread::spawn(|| {
                            std::thread::sleep(std::time::Duration::from_millis(150));
                            pxui_sdl::wake()
                        }));
                        return Ok(Schedule::WaitUntil(None));
                    }
                    return Ok(Schedule::WaitUntil(Some(at)));
                }
                self.idle_until = Some(window.time() + 0.25);
                return Ok(Schedule::WaitUntil(self.idle_until));
            }
            mem_sys::local_reset();
            self.events.clear();
            if let Some(touch) = &self.touch { touch.push(self.frames)?; }
            if let Some(text) = self.text.as_mut() {text.inject(self.frames)?;}
            if !self.platform.pump(window, &mut self.events)
                .map_err(|error| error.to_string())?
            {
                return Err("iOS gallery window closed during probe".into());
            }
            if let Some(error) = window.take_failure() {
                return Err(error);
            }
            if let Some(text) = &self.text {text.check_events(self.frames,&self.events)?;}
            if self.keyboard_check { self.sample_keyboard(window)?; }
            if self.keyboard_check && matches!(self.frames, 1 | 90) {
                self.keyboard_hiding = false;
                self.events.push(input::Event::KeyPressed(input::Key::Tab));
                self.events.push(input::Event::KeyReleased(input::Key::Tab));
            }
            if self.keyboard_check && matches!(self.frames, 40 | 130) {
                self.keyboard_hiding = true;
                self.ui.unfocus();
            }
            let extent = window.extent();
            let pumped = mem_sys::local_alloc_count();
            let wire = self.encoded.encode(&self.events);
            let encoded = mem_sys::local_alloc_count();
            let mut bounds = None;
            self.ui
                .frame(
                    &{
                        let mut frame = pxui::FrameIn::new(extent.logical.0 as f32, extent.logical.1 as f32).scale(window.scale() as f32).time(window.time()).environment(self.platform.environment()).keyboard(self.platform.keyboard());
                        frame.wire.appearance = self.system.appearance;
                        frame.wire.reduced_motion = self.system.reduced_motion;
                        frame.events(&wire[..])
                    },
                    &mut |ui| {
                        use pxui::ui::{Edges, Node, Size};
                        let [t, r, b, l] = ui.environment().safe_area;
                        let (t, r, b, l) = if self.keyboard_check {
                            let rect = ui.content_rect();
                            (rect.y, extent.logical.0 as f32-rect.x-rect.w, extent.logical.1 as f32-rect.y-rect.h, rect.x)
                        } else { (t, r, b, l) };
                        let content = ui.node(
                            "iOS safe content",
                            Node::DEFAULT.w(Size::Grow).h(Size::Grow).padding(Edges::new(l, t, r, b)),
                        );
                        ui.within(&content, &mut |ui| {
                            let inner = ui.node(
                                "iOS safe bounds",
                                Node::DEFAULT.w(Size::Grow).h(Size::Grow),
                            );
                            bounds = Some(inner);
                            ui.within(&inner, &mut |ui| {
                                if let Some(touch) = self.touch.as_mut() {
                                    touch.view(ui);
                                } else if self.keyboard_check {
                                    ui.label("PXUI native keyboard", pxui::Label::DEFAULT);
                                    ui.node("field spacer", Node::DEFAULT.w(Size::Grow).h(Size::Grow));
                                    if let Some(text) = self.text.as_mut() {text.view(ui,self.frames);}
                                    else {ui.text_field("Mobile input", "café track", &pxui::TextField::DEFAULT);}
                                } else {
                                    pxui_gallery::app(ui, &mut self.gallery);
                                }
                            });
                        });
                    },
                )
                .map_err(|code| format!("iOS gallery frame failed ({code})"))?;
            let rect = self
                .ui
                .rect(&bounds.ok_or("Safe-area content was not built")?);
            let [t, r, b, l] = self.platform.environment().safe_area;
            let expected = [
                l,
                t,
                (extent.logical.0 as f32 - l - r).max(0.0),
                (extent.logical.1 as f32 - t - b).max(0.0),
            ];
            let expected = if self.keyboard_check {
                let content = self.ui.content_rect();
                [content.x, content.y, content.w, content.h]
            } else { expected };
            if [rect.x, rect.y, rect.w, rect.h]
                .iter()
                .zip(expected)
                .any(|(a, b)| (*a - b).abs() > 0.001)
            {
                return Err(format!(
                    "Safe-area bounds mismatch: {rect:?}, expected={expected:?}"
                ));
            }
            if self.keyboard_check {
                if let Some(pxui::Ime { rect: pxui::Rect { x, y, w, h }, .. }) = self.ui.ime() {
                    if x < rect.x - 1.0 || y < rect.y - 1.0
                        || x+w > rect.x+rect.w+1.0 || y+h > rect.y+rect.h+1.0 {
                        return Err(format!("Focused field is outside usable content: {:?}, content={rect:?}", (x,y,w,h)));
                    }
                }
            }
            let built = mem_sys::local_alloc_count();
            if let Some(text) = &self.text {text.check(&self.ui,self.frames)?;}
            if let Some(touch) = self.touch.as_mut() { touch.check(&self.ui, self.frames)?; }
            self.platform.apply(window, &self.ui).map_err(|error| error.to_string())?;
            let output = mem_sys::local_alloc_count();
            // The probe checks a fixed number of GPU frames, including settled gallery output.
            if !self.graphics.draw_forced(window, &self.ui, None)
                .map_err(|error| error.to_string())?
            {
                return Ok(Schedule::NextFrame);
            }
            let allocations = mem_sys::local_alloc_count();
            if self.frames >= 82 && allocations != 0 {
                return Err(format!(
                    "Warm gallery frame {} allocated {allocations} Rust objects (pump={pumped}, encode={encoded}, build={built}, output={output}, input={:?})",
                    self.frames, self.events
                ));
            }
            if self.keyboard_check && !self.saw_keyboard {
                let env = self.platform.environment();
                let k = env.keyboard_frame;
                if env.keyboard_visible != 0
                    && k[2] > 0.0
                    && k[3] > 0.0
                    && k[1] < extent.logical.1 as f32
                    && k[1] + k[3] > 0.0
                {
                    if env.keyboard_started > window.time() || env.keyboard_duration < 0.0 {
                        return Err("Invalid native keyboard clock".into());
                    }
                    self.saw_keyboard = true;
                    println!(
                        "PXUI_IOS_KEYBOARD_SHOWN frame={k:?} from={:?} started={} duration={} curve={}",
                        env.keyboard_from,
                        env.keyboard_started,
                        env.keyboard_duration,
                        env.keyboard_curve
                    );
                }
            }
            if self.frames == 82 {
                println!("PXUI_IOS_MEASURED_BEGIN frames=82");
            }
            if self.frames == 0 {
                println!(
                    "PXUI_IOS_GALLERY_FIRST_FRAME safe_area={:?} content={rect:?}",
                    self.platform.environment().safe_area
                );
            }
            self.frames += 1;
            Ok(Schedule::NextFrame)
        }
        fn finish(self, window: &mut pxui_sdl::Window) -> Result<(), String> {
            let complete = self.frames == 182
                && self.picker.is_none()
                && self.push.is_none()
                && self.idle_callbacks > 0
                && self.worker_woke
                && self.text.as_ref().is_none_or(|text|text.complete())
                && (!self.keyboard_check || (self.saw_keyboard && self.saw_hidden && self.keyboard_samples.iter().all(|samples| *samples > 0)))
                && (!self.lifecycle
                    || (self.paused
                        && self.resumed
                        && self.holding
                        && self.background_woke
                        && self.background_reentrant == 2
                        && self.background_timed));
            self.graphics.close().map_err(|error| error.to_string())?;
            if !complete {
                return Err("iOS probe did not complete its frame/lifecycle/idle checks".into());
            }
            if self.text.is_some() {println!("PXUI_IOS_TEXT_OK fixtures=10 marked_utf8=true done=true queue_limits=true native_field_ownership=true warm_rust_allocs=0");}
            let footprint =
                mem_sys::phys_footprint().ok_or("iOS physical footprint unavailable")?;
            let peak = mem_sys::peak_footprint().ok_or("iOS peak footprint unavailable")?;
            if footprint <= 0 || peak < footprint {
                return Err(format!(
                    "Invalid iOS memory metrics: footprint={footprint}, peak={peak}"
                ));
            }
            let extent = window.extent();
            let scale = window.scale();
            let token = window.token()?;
            window.destroy()?;
            if token.alive() {
                return Err("Destroyed window left its Metal layer token live".into());
            }
            println!(
                "PXUI_IOS_SPIKE_OK logical={:?} drawable={:?} scale={scale} frames=182 measured=100 warm_rust_allocs=0 lifecycle={} footprint={footprint} peak={peak}",
                extent.logical, extent.drawable, self.lifecycle
            );
            Ok(())
        }
    }
    pub fn run() -> Result<(), String> {
        let mut probe = None;
        pxui_sdl::ios::run(
            "PXUI iOS host spike",
            390,
            778,
            Box::new(move |window, signal| {
                if signal == Signal::Initialize {
                    probe = Some(Probe::open(window)?);
                    return Ok(Schedule::NextFrame);
                }
                if signal == Signal::Finish {
                    if let Some(probe) = probe.take() {
                        probe.finish(window)?;
                    }
                    return Ok(Schedule::Exit);
                }
                probe
                    .as_mut()
                    .ok_or("iOS probe was not initialized")?
                    .signal(window, signal)
            }),
        )
    }
}

#[cfg(target_os = "ios")]
fn main() {
    let result = if std::env::var_os("PXUI_IOS_PROMOTION_CHECK").is_some() {
        link_promotion::run()
    } else {
        ios::run()
    };
    if let Err(error) = result {
        eprintln!("PXUI_IOS_SPIKE_FAILED {error}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "ios"))]
fn main() {
    eprintln!("Build with packaging/ios-spike.sh for an iOS device or simulator.");
}
