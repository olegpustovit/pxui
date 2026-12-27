//! Modals and menus that arrive and leave (`ThemeHandle::modal_motion`). A moving modal's sheet is built in a view that fills the window, its
//! stage, over a backdrop that fades (a menu has none). The application only stops declaring the modal: the engine then keeps the stage as last built,
//! out of reach of input, focus and accessibility, until its way out has run. Built again before that, it turns back.
use super::{plate_motion::{MenuStep, PlateParts, PlateRun}, *};
use pxui_types::ffi::PxuiPopupPlate;
use pxui_types::ui::{Keyframe, Keyframes};

/// How a modal enters and leaves: how far below its place it starts and ends (negative: above), and whether it fades on the way. A sheet
/// of an edge comes out of that edge whole.
#[derive(Clone, Copy)]
pub(crate) struct ModalWay { pub(crate) y: f32, pub(crate) fades: bool }

/// A modal on screen: its sheet's key, the frame that declared it last, its place among that frame's overlays, its way, where it rests and
/// what it is at.
#[derive(Clone, Copy)]
pub(super) struct Staged { key: i64, seen: i64, at: usize, role: LayerRole, travel: ModalWay, y: f32, phase: Phase, backdrop: Rgba, plate: Option<PlateRun> }

#[derive(Clone, Copy, PartialEq)]
enum Phase { /// kept out of sight until its first layout gives its height
    Unmeasured, Shown, Leaving }

fn stage_key(modal: i64) -> i64 { key_of(modal, "modal-stage") }

impl Ui {
    /// Replace the paint of the next modal's scrim and safe-area ground in this build.
    pub fn set_modal_surfaces(&mut self, surfaces: [Option<Rgba>; 2]) { self.modal_surfaces = surfaces; }

    /// Enters the stage of the modal `key`; `arrive_modal` moves it once its view is built.
    pub(crate) fn enter_modal_stage(&mut self, key: i64, role: LayerRole, scrim: Option<Rgba>) -> (Handle, Handle) {
        let at = self.overlays.len();
        let backdrop = scrim.or_else(|| self.modal_motion.filter(|_| role == LayerRole::Modal)).unwrap_or_default();
        let nodes = self.modal_nodes(key, role, at, backdrop);
        self.parents.push(nodes.1.index);
        nodes
    }

    fn modal_nodes(&mut self, key: i64, role: LayerRole, at: usize, backdrop: Rgba) -> (Handle, Handle) {
        let window = Node { w: Size::Px(self.view_w), h: Size::Px(self.view_h), at: Some((0.0, 0.0)).into(), ..Node::DEFAULT };
        let behind = self.node_keyed(key_of(key, "modal-backdrop"), Node { look: Look::NONE.fill(backdrop), ..window });
        let stage = self.node_keyed(stage_key(key), window);
        self.overlays.insert(at, (behind.index, role));
        self.overlays.insert(at + 1, (stage.index, role));
        (behind, stage)
    }

    /// `travel` is `None` for a sheet that has not been laid out yet and moves by its own height: it waits, unseen, for the next build.
    pub(crate) fn arrive_modal(&mut self, key: i64, role: LayerRole, y: f32, travel: Option<ModalWay>, (behind, stage): (Handle, Handle), plate: Option<((PxuiPopupPlate, Option<MenuStep>), PlateParts)>) {
        self.popup_passive(stage.index, false);
        let (seen, at) = (self.frame_number, self.overlays.iter().position(|o| o.0 == behind.index).unwrap_or(0));
        let backdrop = self.node_mut(&behind).look.fill;
        let still = self.theme().tokens.reduced_motion;
        let known = self.staged.iter_mut().find(|s| s.key == key);
        let plate = plate.map(|((opts, step), parts)| {
            let mut run = known.as_ref().and_then(|s| s.plate)
                .filter(|run| std::mem::discriminant(&run.parts) == std::mem::discriminant(&parts))
                .unwrap_or_else(|| PlateRun::initial(opts, parts, step, self.now, still));
            run.update(parts, step, self.now, still);
            run
        });
        let (was, rested) = (known.as_ref().map(|s| s.phase), known.as_ref().map_or(y, |s| s.y));
        let phase = if travel.is_none() && was.is_none_or(|p| p == Phase::Unmeasured) { Phase::Unmeasured } else { Phase::Shown };
        let now = Staged { key, seen, at, role, travel: travel.unwrap_or(ModalWay { y: 0.0, fades: true }), y, phase, backdrop, plate };
        match known { Some(s) => *s = now, None => self.staged.push(now) }
        if let Some(plate) = now.plate { plate.apply(self, &behind, &stage, still); return; }
        let (moves, motion) = (self.theme().tokens.moves(), self.theme().tokens.motion);
        let curve = |duration| Curve::Bezier { duration, points: motion.ease };
        if !moves { return; }
        if phase == Phase::Unmeasured {
            for node in [&behind, &stage] { self.animate(node, Target::Opacity(0.0), curve(0.0)); }
            self.request_frame();
            return;
        }
        match was {
            // a sheet that moved far at once (a keyboard came up under it) slides to its new place
            Some(Phase::Shown) => if role == LayerRole::Modal && (rested - y).abs() >= 24.0 {
                let way = curve(motion.normal);
                // its arrival may still be running: this run finishes that too
                self.animate_keys(&stage, &[
                    Keyframe::offset(0.0, 0.0, rested - y), Keyframe::offset(motion.normal, 0.0, 0.0).curve(way), Keyframe::opacity(motion.normal, 1.0).curve(way),
                ], &Keyframes::DEFAULT);
            },
            Some(Phase::Leaving) => {
                self.animate(&behind, Target::Opacity(1.0), curve(motion.normal));
                self.animate(&stage, Target::Opacity(1.0), curve(motion.normal));
                self.animate(&stage, Target::Offset(0.0, 0.0), curve(motion.normal));
            }
            _ => {
                let time = if role == LayerRole::Modal { motion.slow } else { motion.normal };
                let way = curve(time);
                self.animate_keys(&behind, &[Keyframe::opacity(0.0, 0.0), Keyframe::opacity(time, 1.0).curve(way)], &Keyframes::DEFAULT);
                self.animate_keys(&stage, &[
                    Keyframe::opacity(0.0, if now.travel.fades { 0.0 } else { 1.0 }), Keyframe::offset(0.0, 0.0, now.travel.y),
                    Keyframe::opacity(time, 1.0).curve(way), Keyframe::offset(time, 0.0, 0.0).curve(way),
                ], &Keyframes::DEFAULT);
            }
        }
    }

    /// The visible paper and any ink outside it from the previous displayed frame.
    pub(crate) fn menu_plate_contains(&self, key: i64, point: (f32, f32)) -> Option<bool> {
        let modal = self.staged.iter().find(|s| s.key == key && s.phase == Phase::Shown)?;
        let plate = modal.plate.as_ref()?;
        let PlateParts::Print { paper, menu: true, .. } = plate.parts else { return None };
        if !self.live(&paper) { return None; }
        let view = self.views.get(self.slots[paper.box_slot].view as usize)?;
        if view.alpha > 0.0 && view.cover(view.screen).intersect(view.outer).contains(point) {
            return Some(true);
        }
        let target = self.topmost(point);
        let mut ink = false;
        if target != key && let Some(hit) = self.hit_index(target)
            && (plate.step_id.is_some() || self.views[self.hits[hit].view as usize].alpha > 0.0)
        {
            self.hit_ancestors(self.hits[hit].parent, &mut |parent| ink |= parent == key);
        }
        Some(ink)
    }

    pub(crate) fn menu_step_changed(&self, key: i64, id: u64) -> bool {
        !self.staged.iter().any(|s| s.key == key && s.phase != Phase::Leaving && s.plate.is_some_and(|plate| plate.step_id == Some(id)))
    }

    /// Keeps the modals this build no longer declared on screen while they leave.
    pub(super) fn leave_modals(&mut self) {
        let mut i = 0;
        while let Some(&modal) = self.staged.get(i) {
            let mut modal = modal;
            if modal.seen == self.frame_number || self.leave_modal(&mut modal) {
                if modal.seen != self.frame_number { modal.phase = Phase::Leaving; }
                self.staged[i] = modal;
                i += 1;
            } else {
                self.staged.remove(i);
            }
        }
    }

    fn leave_modal(&mut self, modal: &mut Staged) -> bool {
        let tokens = self.theme().tokens;
        if self.modal_motion.is_none() && modal.plate.is_none() { return false; }
        let Some(slot) = self.table.find(stage_key(modal.key)) else { return false };
        let v = self.slots[slot].view;
        if v == NO_VIEW || modal.phase == Phase::Unmeasured { return false; }
        if let Some(plate) = &mut modal.plate {
            if modal.phase != Phase::Leaving {
                let release = plate.take_sheet_release(self);
                plate.redirect(self.now, tokens.reduced_motion, true, release);
            }
            if plate.done(self.now) { return false; }
        } else if !tokens.moves() || modal.phase == Phase::Leaving && self.tween_of(slot).is_none() { return false; }
        // the stage shows what it last built: a press or a focus that changed since is not drawn, anything global ends it at once
        let r = &self.views[v as usize];
        if r.built < 0 || !r.valid || r.escapes || r.reflow || r.epoch != self.epoch || r.theme != self.theme_id { return false; }
        let saved = self.enter_root();
        let (behind, stage) = self.modal_nodes(modal.key, modal.role, modal.at.min(self.overlays.len()), modal.backdrop);
        self.leave(saved);
        let r = &mut self.views[v as usize];
        (r.dirty, r.parent, r.kept) = (false, 0, self.frame_number);
        (self.boxes[stage.index].view, self.boxes[stage.index].kept) = (v, true);
        if let Some(plate) = modal.plate {
            self.popup_passive(stage.index, true);
            plate.apply(self, &behind, &stage, tokens.reduced_motion);
        }
        if modal.phase == Phase::Leaving { return true; }
        if self.focus != 0 && self.hit_within(self.focus, modal.key) { self.unfocus(); }
        if self.active.is_some_and(|active| self.hit_within(active, modal.key)) {
            self.cancelled.insert(0, self.active_button);
            self.active = None;
        }
        self.popup_passive(stage.index, true);
        if modal.plate.is_some() { return true; }
        // the theme's curve run backwards: it lets go slowly and is gone at full speed
        let [x1, y1, x2, y2] = tokens.motion.ease;
        let curve = Curve::Bezier { duration: tokens.motion.normal, points: [1.0 - x2, 1.0 - y2, 1.0 - x1, 1.0 - y1] };
        self.animate(&behind, Target::Opacity(0.0), curve);
        if modal.travel.fades { self.animate(&stage, Target::Opacity(0.0), curve); }
        self.animate(&stage, Target::Offset(0.0, modal.travel.y), curve);
        true
    }
}
