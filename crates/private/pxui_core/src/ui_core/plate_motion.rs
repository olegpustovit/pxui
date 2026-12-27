//! Opt-in paper and ink poses for the retained modal stage.
use super::{gesture::GlideSettle, *};
use pxui_types::ffi::PxuiPopupPlate;

const ROWS: usize = 16;

#[derive(Clone, Copy)]
pub(crate) enum PlateParts {
    Print { paper: Handle, ink: Handle, rows: [Option<Handle>; ROWS], bounds: Rect, menu: bool },
    Sheet { root: Handle, bounds: Rect },
}

impl PlateParts {
    fn bounds(self) -> Rect {
        match self { Self::Print { bounds, .. } | Self::Sheet { bounds, .. } => bounds }
    }
}

#[derive(Clone, Copy)]
pub(super) struct PlateRun {
    pub(super) opts: PxuiPopupPlate,
    pub(super) parts: PlateParts,
    paper: GlideSettle,
    scrim: Option<GlideSettle>,
    words: [GlideSettle; ROWS],
    ink_exit: GlideSettle,
    closing: bool,
    measured: bool,
}

impl PlateRun {
    pub(super) fn initial(opts: PxuiPopupPlate, parts: PlateParts, now: f64, still: bool) -> Self {
        let b = parts.bounds();
        let measured = b.w > 0.0 && b.h > 0.0;
        let enter = if still { 0.12 } else { opts.enter };
        let launch = if still { 0.0 } else { opts.launch };
        let paper = GlideSettle::timed(0.0, 1.0, None, now, enter, launch);
        let scrim = matches!(parts, PlateParts::Print { menu: false, .. })
            .then(|| GlideSettle::timed(0.0, 1.0, None, now, if still { 0.12 } else { 0.56 }, 0.0));
        let words = if matches!(parts, PlateParts::Sheet { .. }) { [paper; ROWS] } else { std::array::from_fn(|i| {
            let lag = if still {
                0.0
            } else {
                opts.beat * (1 + i.min(9)) as f32
            };
            GlideSettle::timed(0.0, 1.0, None, now + f64::from(lag), enter, launch)
        }) };
        Self {
            opts,
            parts,
            paper,
            scrim,
            words,
            ink_exit: GlideSettle::timed(0.0, 0.0, None, now, 0.0, 0.0),
            closing: false,
            measured,
        }
    }

    pub(super) fn redirect(&mut self, now: f64, still: bool, closing: bool, release: Option<(f64, f64)>) {
        let to = if closing { 0.0 } else { 1.0 };
        let seconds = if still {
            0.12
        } else if closing && release.is_none() {
            self.opts.leave
        } else {
            self.opts.enter
        };
        let steer = |glide: GlideSettle, seconds: f32, launch: f32| {
            let (place, speed) = glide.sample(now);
            let speed = if place <= 0.0 && speed < 0.0 || place >= 1.0 && speed > 0.0 {
                0.0
            } else {
                speed
            };
            let speed = if speed == 0.0 && (place - to).abs() == 1.0 {
                None
            } else {
                Some(speed)
            };
            GlideSettle::timed(place, to, speed, now, seconds, launch)
        };
        if let PlateParts::Sheet { .. } = self.parts {
            self.paper = if let Some((drag, velocity)) = release.filter(|_| !still) {
                let (place, speed) = self.paper.sample(now);
                GlideSettle::timed((place - drag).clamp(0.0, 1.0), to, Some(speed - velocity), now, seconds, self.opts.launch)
            } else {
                steer(self.paper, seconds, self.opts.launch)
            };
            self.closing = closing;
            return;
        }
        // A direction change can interpolate two different print poses. Keep their visible mix on a reversal.
        let ink_target = f64::from(u8::from(closing));
        let (ink, speed) = if self.done(now) {
            (ink_target, 0.0)
        } else {
            self.ink_exit.sample(now)
        };
        self.ink_exit = GlideSettle::timed(ink, ink_target, Some(speed), now, seconds, 0.0);
        self.paper = steer(self.paper, seconds, self.opts.launch);
        self.words = self
            .words
            .map(|glide| steer(glide, seconds, self.opts.launch));
        self.scrim = self.scrim.map(|glide| {
            steer(
                glide,
                if still {
                    0.12
                } else if closing {
                    0.56 * 0.72
                } else {
                    0.56
                },
                0.0,
            )
        });
        self.closing = closing;
    }

    pub(super) fn update(&mut self, parts: PlateParts, now: f64, still: bool) {
        let b = parts.bounds();
        if !self.measured && b.w > 0.0 && b.h > 0.0 {
            *self = Self::initial(self.opts, parts, now, still);
        } else {
            self.parts = parts;
        }
        if self.closing {
            self.redirect(now, still, false, None);
        }
    }

    pub(super) fn done(&self, now: f64) -> bool {
        if !self.paper.at(now).1 || self.scrim.is_some_and(|glide| !glide.at(now).1) { return false; }
        match self.parts {
            PlateParts::Sheet { .. } => true,
            PlateParts::Print { rows, menu, .. } => self.opts.flags & PxuiPopupPlate::PAPER_ONLY != 0
                || self.words.iter().zip(rows).all(|(run, row)| row.is_none() || run.at(now).1)
                    && (menu || self.words[0].at(now).1),
        }
    }

    fn sheet_distance(ui: &Ui, bounds: Rect) -> f64 {
        // Count the bottom safe-area ground as part of the sheet.
        f64::from((ui.view_h - bounds.y).max(bounds.h) + 8.0)
    }

    pub(super) fn take_sheet_release(&self, ui: &mut Ui) -> Option<(f64, f64)> {
        let PlateParts::Sheet { root, bounds } = self.parts else { return None };
        let distance = Self::sheet_distance(ui, bounds);
        let (offset, speed) = ui.take_sheet_dismiss(root.box_slot)?;
        Some((offset / distance, speed / distance))
    }

    pub(super) fn apply(&self, ui: &mut Ui, backdrop: &Handle, stage: &Handle, still: bool) {
        if !self.measured {
            ui.node_mut(backdrop).look.opacity = 0.0;
            ui.view_opacity(stage, 0.0);
            ui.request_frame();
            return;
        }
        let p = self.paper.at(ui.now).0.clamp(0.0, 1.0);
        let (paper, ink, rows, b, menu) = match self.parts {
            PlateParts::Print { paper, ink, rows, bounds, menu } => (paper, ink, rows, bounds, menu),
            PlateParts::Sheet { root, bounds } => {
                let distance = Self::sheet_distance(ui, bounds);
                let offset = if !still && !self.closing { ui.sheet_dismiss_offset(root.box_slot) } else { 0.0 };
                let y = distance * (1.0 - p) + offset;
                ui.view_offset(stage, 0.0, if still { 0.0 } else { y as f32 });
                ui.view_opacity(stage, if still { p as f32 } else { 1.0 });
                ui.node_mut(backdrop).look.opacity = if still { p as f32 } else { (1.0 - y / distance).clamp(0.0, 1.0) as f32 };
                if !self.done(ui.now) { ui.request_frame(); }
                return;
            }
        };
        ui.view_opacity(stage, 1.0);
        let p = p as f32;
        let mut a = if self.opts.flags & PxuiPopupPlate::FROM_REST != 0 {
            Rect::new(b.x + b.w * 0.02, b.y + 24.0, b.w * 0.96, b.h * 0.96)
        } else {
            self.opts.origin
        };
        if menu && a.w > 12.0 {
            if b.y > a.y + a.h - 6.0 {
                (a.y, a.h) = (b.y, 2.0);
            } else if b.y + b.h < a.y + 6.0 {
                (a.y, a.h) = (b.y + b.h - 2.0, 2.0);
            }
        }
        let lerp = |a: f32, b: f32| a + (b - a) * p;
        let window = |p: f32, a: f32, b: f32| ((p - a) / (b - a)).clamp(0.0, 1.0);
        let dim = self.scrim.map_or(p, |glide| glide.at(ui.now).0 as f32);
        ui.node_mut(backdrop).look.opacity = if still {
            dim.clamp(0.0, 1.0)
        } else {
            window(dim, 0.0, 0.6)
        };
        let dx = (a.x - b.x) * (1.0 - p);
        let dy = (a.y - b.y) * (1.0 - p);
        let w = lerp(a.w / b.w, 1.0).max(0.001);
        let h = lerp(a.h / b.h, 1.0).max(0.001);
        let exit = self.ink_exit.at(ui.now).0.clamp(0.0, 1.0) as f32;
        let print = |ui: &mut Ui, view: &Handle, q: f32, rise: f32| {
            let open = w.clamp(0.05, 1.0);
            let shut = w.min(h).clamp(0.05, 1.0);
            let size = open + (shut - open) * exit;
            ui.view_transform_about(view, size, IDENTITY_2X2, (b.x, b.y));
            // Fixed-anchor transforms scale their own translation too.
            ui.view_offset(view, dx / size, (dy + rise * (1.0 - q)) / size);
            let entry = window(q, self.opts.ink_start, self.opts.ink_end);
            ui.view_opacity(view, entry + (window(p, 0.3, 0.8) - entry) * exit);
        };
        let paper = &paper;
        let ink = &ink;
        let own_ink = self.opts.flags & PxuiPopupPlate::PAPER_ONLY != 0;
        let reset = |ui: &mut Ui, view| {
            ui.view_offset(view, 0.0, 0.0);
            ui.view_transform(view, 1.0, IDENTITY_2X2, (0.0, 0.0));
        };
        if still {
            reset(ui, paper);
            reset(ui, ink);
            for row in rows.iter().flatten() {
                reset(ui, row);
                ui.view_opacity(row, 1.0);
            }
            ui.view_opacity(paper, p);
            ui.view_opacity(ink, if own_ink { f32::from(!self.closing) } else { p });
        } else {
            ui.view_offset(paper, dx, dy);
            ui.view_transform(paper, 1.0, [w, 0.0, 0.0, h], (0.0, 0.0));
            ui.view_opacity(paper, 1.0);
            if own_ink {
                ui.view_opacity(ink, f32::from(!self.closing));
            } else if menu {
                ui.view_opacity(ink, 1.0);
                for (i, row) in rows.iter().enumerate() {
                    if let Some(row) = row {
                        print(
                            ui,
                            row,
                            self.words[i].at(ui.now).0.clamp(0.0, 1.0) as f32,
                            self.opts.rise,
                        );
                    }
                }
            } else {
                print(
                    ui,
                    ink,
                    self.words[0].at(ui.now).0.clamp(0.0, 1.0) as f32,
                    self.opts.rise,
                );
            }
        }
        if !self.done(ui.now) {
            ui.request_frame();
        }
    }
}

impl Ui {
    /// Applies to the next popup declaration in this build.
    pub fn popup_plate(&mut self, opts: PxuiPopupPlate) {
        self.popup_plate = Some(opts);
    }

    pub(crate) fn take_popup_plate(&mut self) -> Option<PxuiPopupPlate> {
        self.popup_plate.take()
    }

    pub(crate) fn plate_ink(&mut self, ink: Handle, f: &mut dyn FnMut(&mut Ui)) {
        // The extra view preserves the modal key and its input state.
        let saved = Saved::Depths(self.parents.len(), self.seeds.len());
        self.parents.push(ink.index);
        self.view_in(ink, "plate-ink", self.frame_index(), true, true, f);
        self.leave(saved);
    }

    pub(crate) fn collect_plate_rows(&mut self, menu: bool) -> Option<[Option<Handle>; ROWS]> {
        std::mem::replace(&mut self.plate_rows, menu.then_some([None; ROWS]))
    }

    pub(crate) fn finish_plate_rows(
        &mut self,
        saved: Option<[Option<Handle>; ROWS]>,
    ) -> [Option<Handle>; ROWS] {
        std::mem::replace(&mut self.plate_rows, saved).unwrap_or([None; ROWS])
    }

    pub(crate) fn popup_plate_row(
        &mut self,
        index: usize,
        height: f32,
        f: &mut dyn FnMut(&mut Ui),
    ) {
        if self.plate_rows.is_none() || index >= ROWS {
            f(self);
            return;
        }
        let key = int_key(self.current_seed(), -(0x15000 + index as i64));
        let row = self.node_keyed(key, Node::column().w(Size::Grow).h_px(height));
        self.plate_rows
            .as_mut()
            .expect("plate rows are collected only while building a plate")[index] = Some(row);
        self.view_in(row, "plate-row", self.frame_index(), true, false, f);
    }
}
