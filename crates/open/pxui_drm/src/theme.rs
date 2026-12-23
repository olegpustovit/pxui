//! The pointer's shapes from the person's Xcursor theme, at the screen's own pixels: a theme that ships its
//! drawings (cursors_scalable, as Breeze does) is drawn at the exact size, another gives its nearest bitmap, scaled
//! to it. A shape is read when it is first shown.
use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
};

unsafe extern "C" {
    fn pxui_drm_svg(drawing: *const u8, size: usize, factor: *mut f64, out: *mut u32, max: u32, width: *mut u32, height: *mut u32) -> i32;
}

/// One picture of a shape: premultiplied ARGB rows, `width` to a row.
pub(crate) struct Image {
    pub pixels: Vec<u32>,
    pub width: u32,
    pub height: u32,
    pub hot: (i32, i32),
    /// Milliseconds this frame of an animated shape stays.
    pub delay: u32,
    // Not drawn yet: `pixels` is empty and the size and hotspot are not known.
    drawing: Option<Drawing>,
}
struct Drawing {
    file: PathBuf,
    hot: (f64, f64),
    /// Device pixels to one of the drawing's, and the most each way.
    factor: f64,
    max: u32,
}
impl Image {
    // Whether there is a picture, drawn now if it was not yet.
    fn draw(&mut self) -> bool {
        if let Some(drawing) = self.drawing.take()
            && let Some(source) = small(&drawing.file, 4 << 20)
        {
            let (mut factor, max) = (drawing.factor, drawing.max);
            let mut pixels = vec![0u32; (max * max) as usize];
            // SAFETY: the drawing's bytes, and max x max pixels for a picture the call keeps within max each way.
            let failed = unsafe {
                pxui_drm_svg(source.as_ptr(), source.len(), &mut factor, pixels.as_mut_ptr(), max, &mut self.width, &mut self.height)
            };
            if failed == 0 {
                self.pixels = pixels[..(self.width * self.height) as usize].to_vec();
                self.hot = spot(drawing.hot, factor, (self.width, self.height));
            }
        }
        !self.pixels.is_empty()
    }
}

// What a theme may file each wp_cursor_shape_device_v1 shape under, by code: the CSS name, then X11's.
const NAMES: [&[&str]; 35] = [
    &[],
    &["default", "left_ptr", "arrow"],
    &["context-menu"],
    &["help", "question_arrow", "left_ptr_help"],
    &["pointer", "pointing_hand", "hand2", "hand1"],
    &["progress", "left_ptr_watch", "half-busy"],
    &["wait", "watch"],
    &["cell", "plus"],
    &["crosshair", "cross"],
    &["text", "xterm", "ibeam"],
    &["vertical-text"],
    &["alias", "link", "dnd-link"],
    &["copy", "dnd-copy"],
    &["move", "dnd-move", "fleur"],
    &["no-drop", "dnd-no-drop", "not-allowed"],
    &["not-allowed", "crossed_circle", "forbidden"],
    &["grab", "openhand", "hand1"],
    &["grabbing", "closedhand", "dnd-move"],
    &["e-resize", "right_side", "ew-resize", "size_hor"],
    &["n-resize", "top_side", "ns-resize", "size_ver"],
    &["ne-resize", "top_right_corner", "nesw-resize", "size_bdiag"],
    &["nw-resize", "top_left_corner", "nwse-resize", "size_fdiag"],
    &["s-resize", "bottom_side", "ns-resize", "size_ver"],
    &["se-resize", "bottom_right_corner", "nwse-resize", "size_fdiag"],
    &["sw-resize", "bottom_left_corner", "nesw-resize", "size_bdiag"],
    &["w-resize", "left_side", "ew-resize", "size_hor"],
    &["ew-resize", "size_hor", "sb_h_double_arrow", "h_double_arrow"],
    &["ns-resize", "size_ver", "sb_v_double_arrow", "v_double_arrow"],
    &["nesw-resize", "size_bdiag", "fd_double_arrow"],
    &["nwse-resize", "size_fdiag", "bd_double_arrow"],
    &["col-resize", "split_h", "sb_h_double_arrow"],
    &["row-resize", "split_v", "sb_v_double_arrow"],
    &["all-scroll", "fleur", "size_all"],
    &["zoom-in"],
    &["zoom-out"],
];

/// Where Xcursor themes live: `XCURSOR_PATH`, else the usual places.
pub(crate) fn search_path() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let mut paths: Vec<PathBuf> = if let Some(path) = std::env::var_os("XCURSOR_PATH").filter(|p| !p.is_empty()) {
        std::env::split_paths(&path).map(|p| p.strip_prefix("~").map(|rest| home.join(rest)).unwrap_or(p)).collect()
    } else {
        let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"));
        vec![data.join("icons"), home.join(".icons"), "/usr/local/share/icons".into(), "/usr/share/icons".into(), "/usr/share/pixmaps".into()]
    };
    // Without HOME some would be read from wherever the program was started.
    paths.retain(|p| p.is_absolute());
    paths
}

struct Theme {
    // The directories of the theme and of those it inherits, theme by theme in lookup order.
    chain: Vec<Vec<PathBuf>>,
    size: u32,
}

impl Theme {
    fn find(name: &str, size: u32, bases: &[PathBuf]) -> Option<Self> {
        let (mut chain, mut seen, mut next) = (Vec::new(), Vec::new(), vec![name.to_owned()]);
        while let Some(name) = next.pop() {
            if seen.contains(&name) || seen.len() >= 16 || name.is_empty() || name.contains('/') || name.starts_with('.') {
                continue;
            }
            let dirs: Vec<PathBuf> = bases.iter().map(|base| base.join(&name)).filter(|dir| dir.is_dir()).collect();
            seen.push(name);
            let index = dirs.iter().find_map(|dir| small(&dir.join("index.theme"), 1 << 16));
            if let Some(index) = index {
                let inherits = String::from_utf8_lossy(&index);
                let inherits = inherits.lines().find_map(|line| line.trim().strip_prefix("Inherits")?.trim_start().strip_prefix('='));
                // The last pushed is read first.
                next.extend(inherits.into_iter().flat_map(|list| list.rsplit([',', ';', ':'])).map(|n| n.trim().to_owned()));
            }
            if !dirs.is_empty() {
                chain.push(dirs);
            }
        }
        let has_shapes = chain.iter().flatten().any(|dir| dir.join("cursors").is_dir() || dir.join("cursors_scalable").is_dir());
        has_shapes.then_some(Self { chain, size })
    }
    /// The frames of a shape at `scale` device pixels to a point, none larger than `max` each way: the arrow's where
    /// no theme has the shape, none where none has that either.
    fn load(&self, code: u32, scale: f64, max: u32) -> Vec<Image> {
        let names = NAMES.get(code as usize).copied().unwrap_or(NAMES[1]);
        let want = f64::from(self.size) * scale;
        for theme in &self.chain {
            for name in names {
                for dir in theme {
                    let found = scalable(&dir.join("cursors_scalable").join(name), want, max)
                        .or_else(|| bitmap(&dir.join("cursors").join(name), want, max));
                    if let Some(found) = found {
                        return found;
                    }
                }
            }
        }
        if code == 1 { Vec::new() } else { self.load(1, scale, max) }
    }
}

// A whole file of at most `most` bytes. Asked for its kind first: opening a pipe would wait for its writer.
fn small(path: &Path, most: u64) -> Option<Vec<u8>> {
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let mut data = Vec::new();
    file.take(most + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= most).then_some(data)
}

// The value of `key` in one flat JSON object.
fn value<'a>(object: &'a str, key: &str) -> Option<&'a str> {
    let after = object.split_once(&format!("\"{key}\""))?.1;
    Some(after.trim_start().strip_prefix(':')?.trim_start())
}
fn number(object: &str, key: &str) -> Option<f64> {
    let value = value(object, key)?;
    let end = value.find(|c: char| !(c.is_ascii_digit() || "+-.eE".contains(c))).unwrap_or(value.len());
    value[..end].parse().ok().filter(|n: &f64| n.is_finite())
}

// cursors_scalable/NAME: metadata.json lists the drawings, their hotspots and the size they are drawn for. The first is drawn here,
// each later one of an animation when it is due: together they would hold up a frame of the screen.
fn scalable(dir: &Path, want: f64, max: u32) -> Option<Vec<Image>> {
    let metadata = small(&dir.join("metadata.json"), 1 << 16)?;
    let mut frames = Vec::new();
    for object in std::str::from_utf8(&metadata).ok()?.split('{').skip(1).take(256) {
        let object = object.split('}').next()?;
        let file = value(object, "filename")?.strip_prefix('"')?.split('"').next()?;
        let nominal = number(object, "nominal_size").filter(|n| *n >= 1.)?;
        let hot = (number(object, "hotspot_x")?, number(object, "hotspot_y")?);
        if file.contains('/') {
            return None;
        }
        frames.push(Image {
            pixels: Vec::new(),
            width: 0,
            height: 0,
            hot: (0, 0),
            delay: number(object, "delay").map_or(0, |d| d.clamp(0., 10_000.) as u32),
            drawing: Some(Drawing { file: dir.join(file), hot, factor: want / nominal, max }),
        });
    }
    frames.first_mut()?.draw().then_some(frames)
}

fn spot(hot: (f64, f64), factor: f64, size: (u32, u32)) -> (i32, i32) {
    let at = |v: f64, side: u32| ((v * factor).round() as i32).clamp(0, side as i32 - 1);
    (at(hot.0, size.0), at(hot.1, size.1))
}

// cursors/NAME, the Xcursor format: pictures at several nominal sizes, more than one of a size for an animation.
fn bitmap(path: &Path, want: f64, max: u32) -> Option<Vec<Image>> {
    let data = small(path, 32 << 20)?;
    let word = |at: usize| data.get(at..at.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if data.get(..4)? != b"Xcur" {
        return None;
    }
    let (header, entries) = (word(4)? as usize, word(12)? as usize);
    let pictures: Vec<(u32, usize)> = (0..entries.min(4096))
        .filter_map(|i| {
            let at = header.checked_add(i * 12)?;
            (word(at)? == 0xfffd_0002).then_some((word(at + 4)?, word(at + 8)? as usize))
        })
        .collect();
    let sizes = pictures.iter().map(|p| p.0).filter(|&n| n > 0);
    let nominal = sizes.clone().filter(|&n| f64::from(n) >= want - 0.5).min().or_else(|| sizes.max())?;
    // Pictures that share their pixels are no real theme's: together they are never more than the file.
    let mut left = data.len();
    let frames: Option<Vec<Image>> = pictures
        .iter()
        .filter(|p| p.0 == nominal)
        .take(256)
        .map(|&(_, at)| {
            let field = |n: usize| word(at.checked_add(n * 4)?);
            let (width, height, x, y, delay) = (field(4)?, field(5)?, field(6)?, field(7)?, field(8)?);
            if width == 0 || height == 0 || width > 1024 || height > 1024 {
                return None;
            }
            let from = at.checked_add(36)?;
            let bytes = data.get(from..from.checked_add((width * height * 4) as usize)?)?;
            left = left.checked_sub(bytes.len())?;
            let pixels: Vec<u32> = bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
            let factor = (want / f64::from(nominal)).min(f64::from(max) / f64::from(width.max(height)));
            let size = |side: u32| ((f64::from(side) * factor).round() as u32).clamp(1, max);
            let (to_width, to_height) = (size(width), size(height));
            Some(Image {
                pixels: resample(pixels, (width, height), (to_width, to_height)),
                width: to_width,
                height: to_height,
                hot: spot((f64::from(x), f64::from(y)), factor, (to_width, to_height)),
                delay: delay.min(10_000),
                drawing: None,
            })
        })
        .collect();
    frames.filter(|f| !f.is_empty())
}

// Each new pixel is the mean of the area it covers: right for premultiplied colour, and a copy at the same size.
fn resample(from: Vec<u32>, (sw, sh): (u32, u32), (w, h): (u32, u32)) -> Vec<u32> {
    if (sw, sh) == (w, h) {
        return from;
    }
    // In units where a source pixel is `new` long and a new one `old`: the overlaps of new pixel `i`.
    let cover = |i: u32, old: u32, new: u32| {
        let (start, end) = (u64::from(i) * u64::from(old), u64::from(i + 1) * u64::from(old));
        (start / u64::from(new)..end.div_ceil(u64::from(new)))
            .map(move |s| (s as u32, end.min((s + 1) * u64::from(new)) - start.max(s * u64::from(new))))
    };
    let total = u64::from(sw) * u64::from(sh);
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u64; 4];
            for (row, down) in cover(y, sh, h) {
                for (column, across) in cover(x, sw, w) {
                    let pixel = from[(row * sw + column) as usize].to_le_bytes();
                    for (sum, c) in sum.iter_mut().zip(pixel) {
                        *sum += u64::from(c) * across * down;
                    }
                }
            }
            out.push(u32::from_le_bytes(sum.map(|s| ((s + total / 2) / total) as u8)));
        }
    }
    out
}

// Milliseconds a frame stays whatever its theme says: no more than about sixty cursor commits a second.
const SHORTEST: u32 = 16;

/// The theme of a window: the shapes read so far, at the scale they were read for, and the one on the plane.
pub(crate) struct Pointer {
    theme: Theme,
    loaded: HashMap<u32, Vec<Image>>,
    at: (u64, u32),
    /// The code of the shape on the plane, 0 for none.
    pub shown: u32,
    frame: usize,
    /// When the next frame of an animated shape is due, in the window's seconds.
    pub due: Option<f64>,
    /// A shape was asked for before the first frame was on screen.
    pub waits: bool,
}

impl Pointer {
    pub fn find(name: &str, size: u32, bases: &[PathBuf]) -> Option<Self> {
        let theme = Theme::find(name, size.clamp(8, 256), bases)?;
        Some(Self { theme, loaded: HashMap::new(), at: (0, 0), shown: 0, frame: 0, due: None, waits: false })
    }
    /// The plane was given up or something else is on it.
    pub fn forget(&mut self) {
        (self.shown, self.due) = (0, None);
    }
    /// The picture to put on the plane for `code`: None if it is there already. Err if the theme has nothing for it.
    pub fn show(&mut self, code: u32, scale: f64, max: u32, now: f64) -> Result<Option<&Image>, ()> {
        let at = (scale.to_bits(), max);
        if at != self.at {
            self.loaded.clear();
            self.at = at;
            self.forget();
        }
        let theme = &self.theme;
        let frames = self.loaded.entry(code).or_insert_with(|| theme.load(code, scale, max));
        let first = frames.first().ok_or(())?;
        if self.shown == code {
            return Ok(None);
        }
        (self.shown, self.frame) = (code, 0);
        self.due = (frames.len() > 1 && first.delay > 0).then(|| now + f64::from(first.delay.max(SHORTEST)) / 1000.);
        Ok(Some(first))
    }
    /// The next frame of the shape on the plane, once it is due.
    pub fn advance(&mut self, now: f64) -> Option<&Image> {
        let due = self.due.filter(|&due| due <= now)?;
        let frames = self.loaded.get_mut(&self.shown)?;
        self.frame = (self.frame + 1) % frames.len();
        let image = &mut frames[self.frame];
        let delay = f64::from(image.delay.max(SHORTEST)) / 1000.;
        // Frames missed while something held the loop are not made up.
        self.due = Some(if due + delay > now { due + delay } else { now + delay });
        // The last picture stays where this one cannot be drawn.
        image.draw().then_some(&*image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // An Xcursor file of square pictures: (nominal size, side, hotspot, delay, colour) each.
    fn file(pictures: &[(u32, u32, u32, u32, u32)]) -> Vec<u8> {
        let mut words = vec![u32::from_le_bytes(*b"Xcur"), 16, 0x1_0000, pictures.len() as u32];
        let mut at = 16 + pictures.len() * 12;
        for &(nominal, side, ..) in pictures {
            words.extend([0xfffd_0002, nominal, at as u32]);
            at += 36 + (side * side * 4) as usize;
        }
        for &(nominal, side, hot, delay, colour) in pictures {
            words.extend([36, 0xfffd_0002, nominal, 1, side, side, hot, hot, delay]);
            words.extend(std::iter::repeat_n(colour, (side * side) as usize));
        }
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    #[test]
    fn a_shape_comes_at_the_screens_own_pixels() {
        let base = std::env::temp_dir().join(format!("pxui-cursor-theme-{}", std::process::id()));
        let write = |path: &str, data: &[u8]| {
            let path = base.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, data).unwrap();
        };
        write("child/index.theme", b"[Icon Theme]\nInherits = missing, parent\n");
        write("child/cursors/left_ptr", &file(&[(24, 32, 4, 0, 0xff00_0001), (48, 64, 8, 0, 0xff00_0002)]));
        write("parent/index.theme", b"[Icon Theme]\nInherits=child\n");
        write("parent/cursors/hand2", &file(&[(24, 32, 10, 0, 0xff00_0003)]));
        write("parent/cursors/default", &file(&[(24, 32, 1, 0, 0xff00_0004)]));
        write("parent/cursors/watch", &file(&[(24, 32, 16, 30, 0xff00_0005), (24, 32, 16, 40, 0xff00_0006)]));
        let bases = [base.clone()];
        assert!(Theme::find("missing", 24, &bases).is_none() && Theme::find("../child", 24, &bases).is_none());
        let theme = Theme::find("child", 24, &bases).unwrap();
        // The theme's own arrow under its X11 name comes before an inherited one under the CSS name.
        let arrow = &theme.load(1, 1., 64)[0];
        assert_eq!((arrow.width, arrow.hot, arrow.pixels[0]), (32, (4, 4), 0xff00_0001));
        // At 1.65 the next bitmap up is scaled to exactly 24 x 1.65 points' worth.
        let arrow = &theme.load(1, 1.65, 64)[0];
        assert_eq!((arrow.width, arrow.height, arrow.hot, arrow.pixels[0]), (53, 53, (7, 7), 0xff00_0002));
        let arrow = &theme.load(1, 2., 64)[0];
        assert_eq!((arrow.width, arrow.hot), (64, (8, 8)));
        let hand = &theme.load(4, 1., 64)[0];
        assert_eq!((hand.hot, hand.pixels[0]), ((10, 10), 0xff00_0003));
        // A plane too small for it gets it smaller, hotspot with it.
        let hand = &theme.load(4, 4., 64)[0];
        assert_eq!((hand.width, hand.hot), (64, (20, 20)));
        let wait = theme.load(6, 1., 64);
        assert_eq!(wait.iter().map(|f| f.delay).collect::<Vec<_>>(), [30, 40]);
        assert_eq!(theme.load(34, 1., 64)[0].pixels[0], 0xff00_0001, "a shape no theme has is the arrow");

        let mut pointer = Pointer::find("child", 24, &bases).unwrap();
        assert!(pointer.show(6, 1., 64, 1.).unwrap().is_some() && pointer.show(6, 1., 64, 1.01).unwrap().is_none());
        assert!(pointer.advance(1.02).is_none());
        assert_eq!(pointer.advance(1.031).unwrap().pixels[0], 0xff00_0006);
        assert_eq!(pointer.due, Some(1.07));
        assert!(pointer.show(1, 1., 64, 2.).unwrap().is_some() && pointer.due.is_none());
        assert!(pointer.show(1, 2., 64, 2.).unwrap().is_some(), "another scale is another picture");

        // Broken and hostile files are a missing shape, never a wait, a crash or a long read.
        let whole = file(&[(24, 32, 4, 0, 1)]);
        write("broken/cursors/default", &whole[..whole.len() - 1]);
        write("broken/cursors/watch", b"Xcur");
        // Two pictures, one block of pixels.
        let mut shared = file(&[(24, 32, 4, 30, 1), (24, 32, 4, 30, 1)]);
        shared.copy_within(24..28, 36);
        write("broken/cursors/help", &shared[..40 + 36 + 32 * 32 * 4]);
        write("broken/cursors_scalable/text/metadata.json", b"[{ \"filename\": \"pipe\", \"hotspot_x\": 1");
        write("broken/cursors_scalable/cell/metadata.json",
            br#"[{ "filename": "pipe", "hotspot_x": 1, "hotspot_y": 1, "nominal_size": 24 }]"#);
        let pipe = base.join("broken/cursors_scalable/cell/pipe");
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        std::os::unix::fs::symlink(&pipe, base.join("broken/cursors/plus")).unwrap();
        let broken = Theme::find("broken", 24, &bases).unwrap();
        assert!([1, 3, 6, 7, 9].iter().all(|&code| broken.load(code, 1., 64).is_empty()));
        // A frame that asks for a millisecond stays sixteen.
        write("hasty/cursors/watch", &file(&[(24, 32, 4, 1, 1), (24, 32, 4, 0, 2)]));
        let mut hasty = Pointer::find("hasty", 24, &bases).unwrap();
        assert!(hasty.show(6, 1., 64, 1.).unwrap().is_some() && hasty.advance(1.015).is_none() && hasty.advance(1.017).is_some());
        assert!(hasty.advance(1.031).is_none());

        // Drawings are used where the theme has them and librsvg is installed.
        write("vector/cursors_scalable/default/metadata.json",
            br#"[{ "filename": "a.svg", "hotspot_x": 4, "hotspot_y": 2, "nominal_size": 24 }]"#);
        write("vector/cursors_scalable/default/a.svg",
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect x="4" y="2" width="8" height="8" fill="#f00"/></svg>"##);
        write("vector/cursors/default", &file(&[(24, 32, 4, 0, 0xff00_0009)]));
        let drawn = &Theme::find("vector", 24, &bases).unwrap().load(1, 2., 128)[0];
        assert_eq!(drawn.width, 64);
        if drawn.pixels[0] == 0 {
            assert_eq!(drawn.hot, (8, 4));
            let at = |x: usize, y: usize| drawn.pixels[y * 64 + x];
            assert_eq!((at(8, 4), at(23, 19), at(7, 4), at(24, 4)), (0xffff_0000, 0xffff_0000, 0, 0));
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn scaling_keeps_the_mean() {
        let checks: Vec<u32> = (0..16).map(|i| if (i + i / 4) % 2 == 0 { 0xffff_ffff } else { 0 }).collect();
        assert_eq!(resample(checks.clone(), (4, 4), (4, 4)), checks);
        assert_eq!(resample(checks.clone(), (4, 4), (2, 2)), [0x8080_8080; 4]);
        let two = resample(vec![0xff00_0000, 0xffff_ffff], (2, 1), (3, 1));
        assert_eq!(two, [0xff00_0000, 0xff80_8080, 0xffff_ffff]);
    }
}
