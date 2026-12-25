//! A card without memory, stood in for by the layer of `tools/t/vk_refuse.c`: every Vulkan call that can fail is refused in turn, once
//! and for a while. The step it was part of fails as [`Error::OutOfMemory`] (or does without it), and the same step again, when
//! there is memory, leaves the picture a host that never ran short holds.
use super::*;
use pxui::{Error, Label, Point};
use std::{collections::BTreeMap, path::PathBuf, process::Command};

/// The layer is picked when the Vulkan instance is made, so the test proper runs in a process of its own.
pub(crate) fn gpu_a_refused_call_costs_a_frame_and_no_more() {
    if let Some(dir) = std::env::var_os("VK_REFUSE_DIR") { return every_call_in_turn(&Card { dir: dir.into(), blocks: 0.into() }); }
    let dir = std::env::temp_dir().join(format!("pxui-refuse-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let library = dir.join("libvk_refuse.so");
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../tools/t/vk_refuse.c");
    let built = Command::new("cc").args(["-shared", "-fPIC", "-O1", "-pthread", "-o"]).arg(&library).arg(source).status().unwrap();
    assert!(built.success(), "the layer did not build");
    std::fs::write(dir.join("vk_refuse.json"), r#"{"file_format_version":"1.2.0","layer":{"name":"VK_LAYER_pxui_refuse","type":"GLOBAL",
"library_path":"./libvk_refuse.so","api_version":"1.3.0","implementation_version":"1","description":"refuses calls for tests"}}"#).unwrap();
    let ran = Command::new(std::env::current_exe().unwrap()).args(["--exact", "gpu_a_refused_call_costs_a_frame_and_no_more"])
        .env("VK_ADD_LAYER_PATH", &dir).env("VK_INSTANCE_LAYERS", "VK_LAYER_pxui_refuse").env("VK_REFUSE_DIR", &dir).status().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(ran.success(), "see above");
}

struct Card {
    dir: PathBuf,
    /// Blocks of memory taken and not given back, as far as looked.
    blocks: std::cell::Cell<isize>,
}

impl Card {
    /// Of the calls of `name` from now on, `after` go through and the next `count` are refused.
    fn refuse(&self, name: &str, after: usize, count: usize) { std::fs::write(self.dir.join("refuse"), format!("{name} {after} {count}")).unwrap(); }
    fn give(&self) { std::fs::write(self.dir.join("refuse"), "").unwrap(); }
    /// While busy, the card says of no frame that it is done unless it is waited for.
    fn busy(&self, busy: bool) {
        let file = self.dir.join("busy");
        if busy { std::fs::write(file, "").unwrap(); } else { std::fs::remove_file(file).unwrap(); }
    }
    /// How often each call was made since the last look; `refused` ones are counted under `!name`.
    fn calls(&self) -> BTreeMap<String, usize> {
        let path = self.dir.join("calls");
        let mut calls = BTreeMap::new();
        for line in std::fs::read_to_string(&path).unwrap_or_default().lines() {
            let (name, what) = line.split_once(' ').unwrap();
            *calls.entry(if what == "ok" { name.to_owned() } else { format!("!{name}") }).or_insert(0) += 1;
        }
        let _ = std::fs::remove_file(path);
        let [taken, given] = ["vkAllocateMemory", "vkFreeMemory"].map(|name| calls.get(name).copied().unwrap_or(0) as isize);
        self.blocks.set(self.blocks.get() + taken - given);
        calls
    }
}

/// A compositor with one window, and what its next picture must show.
struct Desk {
    ui: Ui,
    graphics: Graphics,
    window: PictureId,
    buffer: gbm::Buffer,
    screen: gbm::Buffer,
    target: Option<TargetId>,
    turn: u8,
    /// Of the window's texture, what was shown last: it may be larger.
    size: u32,
    /// The word beside the window as it was before anything failed.
    word: Vec<u8>,
}

const SIDE: u32 = 32;

impl Desk {
    fn color(&self) -> [u8; 4] { [self.turn.wrapping_mul(40), 200 - self.turn % 5 * 30, 90, 255] }
    fn show(&mut self, size: (f32, f32)) {
        let (image, shown) = (self.graphics.picture(self.window).unwrap(), self.size as f32);
        self.ui.frame(&FrameIn::new(size.0, size.1), &mut |ui| {
            let node = ui.node("window", Node::stack().at(8., 8.).w_px(SIDE as f32).h_px(SIDE as f32));
            ui.canvas(&node, move |paint, rect| paint.image_region(rect, &image, Rect::new(0., 0., shown, shown), [0.; 4], WHITE).unwrap());
            // Text, from the renderer's glyphs: a new renderer has to hold them all again.
            let node = ui.node("word", Node::stack().at(40., 44.).w_px(24.).h_px(18.));
            ui.canvas(&node, |paint, rect| { paint.text(Point::new(rect.x, rect.y), Label::BODY, 0., "Ag"); });
        }).unwrap();
    }
    /// The window's new pixels, in ordinary memory.
    fn paint(&mut self) -> Result<(), Error> {
        let color = self.color();
        self.graphics.show_pixels(&mut self.ui, self.window, &pixels(SIDE, dmabuf::ARGB8888, &solid(SIDE, color)), &[])?;
        self.size = SIDE;
        Ok(())
    }
    fn draw(&mut self) -> Result<(), Error> {
        match self.target { Some(target) => self.graphics.render_to(&self.ui, target).map(drop), None => self.graphics.render(&self.ui).map(drop) }
    }
    /// The picture is the one of the colour painted last, with the word beside it.
    #[track_caller]
    fn check(&mut self, what: &str) {
        let [blue, green, red, alpha] = self.color();
        assert_eq!(pixel(&mut self.graphics, 20, 20), [red, green, blue, alpha], "{what}");
        let (width, _, pixels) = self.graphics.read_canvas().unwrap();
        let word: Vec<u8> = (44..62).flat_map(|row| pixels[(row * width as usize + 40) * 4..][..24 * 4].iter().copied()).collect();
        if self.word.is_empty() {
            assert!(word.chunks_exact(4).any(|pixel| pixel != [0x20, 0x40, 0x60, 255]), "{what}: the word is not there");
            self.word = word.clone();
        }
        assert!(word == self.word, "{what}: the word is not as it was");
    }
}

/// One thing a compositor does, as the steps it would try again each by itself.
type Case = (&'static str, &'static [fn(&mut Desk) -> Result<(), Error>]);

fn frame(d: &mut Desk) -> Result<(), Error> { d.show((64., 64.)); d.draw() }

/// A window of another size needs a new texture.
fn new_window(d: &mut Desk) -> Result<(), Error> {
    let size = SIDE + u32::from(d.turn % 3) * 8;
    let color = d.color();
    d.graphics.show_pixels(&mut d.ui, d.window, &pixels(size, dmabuf::ARGB8888, &solid(size, color)), &[])?;
    d.size = size;
    Ok(())
}

/// The canvas drawn anew and compared, which leaves a renderer that has to be made again.
fn new_renderer(d: &mut Desk) -> Result<(), Error> {
    assert!(d.graphics.verify_canvas(&d.ui, 1.0)?, "a partial repaint differs from a full one");
    Ok(())
}

fn resize(d: &mut Desk) -> Result<(), Error> {
    let side = 64 + u32::from(d.turn % 3) * 40;
    d.graphics.resize((side, side), 1.0)
}

/// A picture larger than the staging memory held: more of it is taken and mapped.
fn large_window(d: &mut Desk) -> Result<(), Error> {
    d.graphics.trim()?;
    let (size, color) = (1536, d.color());
    d.graphics.show_pixels(&mut d.ui, d.window, &pixels(size, dmabuf::ARGB8888, &solid(size, color)), &[])?;
    d.size = size;
    Ok(())
}

/// A client's buffer comes and goes.
fn dmabuf_window(d: &mut Desk) -> Result<(), Error> {
    let planes = [Plane { fd: d.buffer.fd.as_fd(), offset: d.buffer.offset, stride: d.buffer.stride }];
    let id = d.graphics.import_buffer(&Dmabuf { width: d.buffer.width, height: d.buffer.height, fourcc: d.buffer.fourcc, modifier: d.buffer.modifier, planes: &planes })?;
    let shown = d.graphics.show_buffer(&mut d.ui, d.window, id, &[]).map(drop);
    if shown.is_ok() { d.size = SIDE; }
    d.show((64., 64.));
    let drawn = shown.and_then(|_| d.draw());
    d.graphics.forget_buffer(id);
    drawn
}

/// A screen's buffer comes and goes.
fn new_target(d: &mut Desk) -> Result<(), Error> {
    if let Some(old) = d.target.take() { d.graphics.remove_target(old)?; }
    let planes = [Plane { fd: d.screen.fd.as_fd(), offset: d.screen.offset, stride: d.screen.stride }];
    d.target = Some(d.graphics.add_target(&Dmabuf { width: d.screen.width, height: d.screen.height, fourcc: d.screen.fourcc, modifier: d.screen.modifier, planes: &planes })?);
    Ok(())
}

/// A frame fails while the one before may still run: its renderer may not go before that is done.
fn behind_a_running_frame(d: &mut Desk, card: &Card, name: &str) {
    card.busy(true);
    d.turn = d.turn.wrapping_add(1);
    d.paint().unwrap();
    frame(d).unwrap();
    d.turn = d.turn.wrapping_add(1);
    d.paint().unwrap();
    card.calls();
    card.refuse(name, 0, 1);
    assert_eq!(frame(d), Err(Error::OutOfMemory), "{name}");
    card.give();
    frame(d).unwrap();
    card.busy(false);
    let made = card.calls();
    assert!(made.contains_key(&format!("!{name}")), "{name} was not called");
    assert!(!made.contains_key("early"), "after a refused {name}, what a running frame reads was destroyed: {made:?}");
    d.check(name);
}

/// A frame fails and the new renderer is refused too. A buffer that arrives meanwhile, pixels and a closed window are all
/// there when there is memory again.
fn without_a_renderer(d: &mut Desk, card: &Card) {
    let Some(sent) = buffer(&d.graphics, (SIDE, SIDE), dmabuf::ARGB8888) else { return };
    fill(&[(&sent, [10, 220, 30, 255], [10, 220, 30, 255])]);
    let round = |d: &mut Desk| {
        let [buffered, painted, closed] = [(); 3].map(|()| d.graphics.add_picture(&d.ui).unwrap());
        d.graphics.show_pixels(&mut d.ui, closed, &pixels(SIDE, dmabuf::ARGB8888, &solid(SIDE, [1, 2, 3, 255])), &[]).unwrap();
        d.turn = d.turn.wrapping_add(1);
        d.paint().unwrap();
        frame(d).unwrap();
        d.turn = d.turn.wrapping_add(1);
        d.paint().unwrap();
        card.refuse("vkQueueSubmit2", 0, 1);
        assert_eq!(frame(d), Err(Error::OutOfMemory), "the frame");
        card.calls();
        card.refuse("vkCreateGraphicsPipelines", 0, 1000);
        assert_eq!(frame(d), Err(Error::OutOfMemory), "the new renderer");
        assert!(card.calls().contains_key("!vkCreateGraphicsPipelines"), "no new renderer was tried");
        let arrived = import(&mut d.graphics, &sent);
        d.graphics.show_buffer(&mut d.ui, buffered, arrived, &[]).unwrap();
        d.graphics.show_pixels(&mut d.ui, painted, &pixels(SIDE, dmabuf::ARGB8888, &solid(SIDE, [200, 40, 90, 255])), &[]).unwrap();
        d.graphics.remove_picture(&mut d.ui, closed).unwrap();
        assert!(d.graphics.picture(closed).is_none());
        card.give();
        let windows = [(d.graphics.picture(buffered).unwrap(), Rect::new(0., 0., 32., 32.)), (d.graphics.picture(painted).unwrap(), Rect::new(32., 32., 32., 32.))];
        desk(&mut d.ui, (64., 64.), &windows);
        d.draw().unwrap();
        assert_eq!(pixel(&mut d.graphics, 16, 16), [10, 220, 30, 255], "the buffer that arrived");
        assert_eq!(pixel(&mut d.graphics, 48, 48), [90, 40, 200, 255], "the pixels shown");
        for id in [buffered, painted] { d.graphics.remove_picture(&mut d.ui, id).unwrap(); }
        d.graphics.forget_buffer(arrived);
        frame(d).unwrap();
        d.check("after a spell without a renderer");
    };
    let held = |d: &mut Desk| { d.graphics.trim().unwrap(); card.calls(); card.blocks.get() };
    for _ in 0..3 { round(d); }
    let before = held(d);
    for _ in 0..6 { round(d); }
    let after = held(d);
    assert!(after <= before + 2, "memory was kept: {before} blocks, then {after}");
}

fn every_call_in_turn(card: &Card) {
    card.give();
    let canvas: [Case; 6] = [
        ("a large window", &[large_window, frame]),
        ("a frame", &[Desk::paint, frame]),
        ("a new renderer", &[Desk::paint, frame, new_renderer, Desk::paint, frame]),
        ("a window of another size", &[new_window, frame]),
        ("a resize", &[resize, Desk::paint, frame]),
        ("a client's buffer", &[dmabuf_window, Desk::paint, frame]),
    ];
    let scanout: [Case; 3] = [
        ("a frame to the screen", &[Desk::paint, frame]),
        ("a window of another size on the screen", &[new_window, frame]),
        ("a new screen buffer", &[new_target, Desk::paint, frame]),
    ];
    let mut refused_names = std::collections::BTreeSet::new();
    for straight in [false, true] {
        let mut ui = ui();
        let mut graphics = if straight { Graphics::scanout(&mut ui, (64, 64), 1.0) } else { Graphics::headless(&mut ui, (64, 64), 1.0) }.unwrap();
        assert!(!card.calls().is_empty(), "the layer is not there");
        let Some(client) = buffer(&graphics, (SIDE, SIDE), dmabuf::ARGB8888) else { return };
        let screen = buffer(&graphics, (64, 64), dmabuf::XRGB8888).unwrap();
        let window = graphics.add_picture(&ui).unwrap();
        let mut d = Desk { ui, graphics, window, buffer: client, screen, target: None, turn: 0, size: SIDE, word: Vec::new() };
        if straight { new_target(&mut d).unwrap(); }
        let cases = if straight { &scanout[..] } else { &canvas[..] };
        // Each case some times over, and the blocks of memory held after it.
        let held = |d: &mut Desk| {
            for _ in 0..4 { for &(_, steps) in cases { d.turn = d.turn.wrapping_add(1); for step in steps { step(d).unwrap(); } } }
            d.graphics.trim().unwrap();
            card.calls();
            card.blocks.get()
        };
        let before = held(&mut d);
        d.check("before anything failed");
        for name in ["vkQueueSubmit2", "vkEndCommandBuffer"] { behind_a_running_frame(&mut d, card, name); }
        if !straight { without_a_renderer(&mut d, card); }
        for &(what, steps) in cases {
            // Warm, then see which calls one round makes.
            for _ in 0..4 { d.turn = d.turn.wrapping_add(1); for step in steps { step(&mut d).unwrap(); } }
            card.calls();
            d.turn = d.turn.wrapping_add(1);
            for step in steps { step(&mut d).unwrap(); }
            let made = card.calls();
            for (name, &times) in made.iter().filter(|(name, _)| *name != "vkFreeMemory") {
                // The first, a middle one and the last of many; every one of a few. Once, then for several tries in a row.
                let mut which: Vec<usize> = if times <= 4 { (0..times).collect() } else { vec![0, times / 2, times - 1] };
                which.dedup();
                for after in which {
                    for count in [1, 9] {
                        d.turn = d.turn.wrapping_add(1);
                        card.refuse(name, after, count);
                        let context = format!("{what}: {name} number {after}, refused {count} times");
                        for step in steps {
                            let mut tries = 0;
                            while let Err(error) = step(&mut d) {
                                assert_eq!(error, Error::OutOfMemory, "{context}");
                                tries += 1;
                                if tries == 3 { card.give(); }
                                assert!(tries < 6, "{context}: still failing with memory to spare");
                            }
                        }
                        card.give();
                        if card.calls().contains_key(&format!("!{name}")) { refused_names.insert(name.clone()); }
                        d.check(&context);
                        card.calls();
                    }
                }
            }
        }
        let after = held(&mut d);
        println!("blocks of memory held: {before} before, {after} after");
        assert!(after <= before + 2, "memory was kept by what failed");
        // What it went through leaves warm frames as they were.
        for _ in 0..6 { d.turn = d.turn.wrapping_add(1); d.paint().unwrap(); frame(&mut d).unwrap(); }
        d.turn = d.turn.wrapping_add(1);
        d.paint().unwrap();
        d.show((64., 64.));
        mem_sys::local_reset();
        d.draw().unwrap();
        assert_eq!(mem_sys::local_alloc_count(), 0, "a warm frame allocated");
        d.check("at the end");
    }
    println!("refused at least once: {refused_names:?}");
}
