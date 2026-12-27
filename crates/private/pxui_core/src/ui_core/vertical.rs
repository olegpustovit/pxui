//! Signed, catchable travel from a nominated touch region.
use super::{
    Ui, UiBox,
    gesture::{GlideSettle, VERTICAL_TRAVEL},
};

pub const HELD: u32 = 1;
pub const SETTLING: u32 = 2;
pub const RELEASED: u32 = 4;
pub const CANCELLED: u32 = 8;
pub const COMMITTED: u32 = 16;
pub const RETURNED: u32 = 32;
pub const RELEASE_COMMITS: u32 = 64;

pub(super) fn release_flags(place: f64, velocity: f64, threshold: f64, cancelled: bool) -> u32 {
    if cancelled { CANCELLED }
    else if place + 0.16 * velocity > threshold { RELEASED | RELEASE_COMMITS }
    else { RELEASED }
}

#[derive(Clone, Copy, Default)]
pub struct TravelOut {
    pub flags: u32,
    pub offset: f32,
    pub displacement: f32,
    pub velocity: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Travel {
    distance: f32,
    threshold: f32,
    exclude: i64,
    state: TravelOut,
    pulse: i64,
    release_offset: f32,
    settle: Option<(GlideSettle, bool)>,
}

impl Travel {
    pub(super) const REST: Self = Self {
        distance: 0.0,
        threshold: 0.0,
        exclude: 0,
        state: TravelOut {
            flags: 0,
            offset: 0.0,
            displacement: 0.0,
            velocity: 0.0,
        },
        pulse: -1,
        release_offset: 0.0,
        settle: None,
    };

    pub(super) fn tick(&mut self, now: f64, frame: i64) -> bool {
        if let Some((glide, commit)) = self.settle {
            let (place, done) = glide.at(now);
            let d = self.distance;
            self.state.offset = (place as f32 * d).clamp(d.min(0.0) - 14.0, d.max(0.0) + 14.0);
            if done {
                self.settle = None;
                let pulse = if self.pulse == frame {
                    self.state.flags & (RELEASED | CANCELLED | RELEASE_COMMITS)
                } else {
                    0
                };
                self.state.flags = pulse | if commit { COMMITTED } else { RETURNED };
                self.pulse = frame;
            }
        }
        self.settle.is_some()
    }
}

fn rubber(past: f32) -> f32 {
    14.0 - 196.0 / (14.0 + past * 0.3)
}

pub(super) fn points(value: f64) -> f32 {
    value.clamp(-f64::from(f32::MAX), f64::from(f32::MAX)) as f32
}

impl Ui {
    /// Register the dedicated vertical gesture, preserving the node's other gesture kinds.
    pub fn vertical_travel(
        &mut self,
        b: &UiBox,
        distance: f32,
        threshold: f32,
        exclude: i64,
    ) -> TravelOut {
        if !self.live(b) {
            return TravelOut::default();
        }
        let slot = &mut self.gestures[b.box_slot];
        slot.kinds |= VERTICAL_TRAVEL;
        let tr = &mut slot.travel;
        if tr.state.flags & (HELD | SETTLING) == 0 && tr.pulse != self.frame_number {
            tr.state = TravelOut::default();
        }
        // Changing the destination mid-gesture would move a captured page away from the contact.
        if tr.state.flags & (HELD | SETTLING) == 0 {
            (tr.distance, tr.threshold) = (distance, threshold);
        }
        tr.exclude = exclude;
        let mut out = tr.state;
        if tr.pulse != self.frame_number {
            out.flags &= HELD | SETTLING;
        } else if out.flags & (RELEASED | CANCELLED) != 0 {
            out.offset = tr.release_offset;
        }
        out
    }

    pub(super) fn travel_at(&mut self, point: (f32, f32), owner: i64) -> i64 {
        let key = self.gesture_at(point, VERTICAL_TRAVEL);
        let Some(slot) = self.table.find(key) else {
            return 0;
        };
        let blocked = self.gestures[slot].travel.exclude;
        if owner != 0 && !self.hit_within(owner, key) && !self.hit_within(key, owner) {
            return 0;
        }
        if blocked != 0 && self.hit_within(owner, blocked) {
            return 0;
        }
        key
    }

    pub(super) fn travel_accepts(&self, key: i64, dy: f64, scroll: i64, caught: bool) -> bool {
        self.table.find(key).is_some_and(|slot| {
            let d = f64::from(self.gestures[slot].travel.distance);
            dy * d > 0.0
                && if dy < 0.0 {
                    scroll == 0
                } else {
                    self.dismiss_ready(scroll, caught)
                }
        })
    }

    pub(super) fn catch_travel(&mut self, key: i64) -> Option<f64> {
        let slot = self.table.find(key)?;
        let tr = &mut self.gestures[slot].travel;
        tr.settle?;
        if !tr.tick(self.touches.clock, self.frame_number) { return None; }
        tr.settle = None;
        let offset = tr.state.offset;
        // Undo the edge resistance so moving after the catch still follows the finger exactly.
        let d = tr.distance.abs();
        let y = offset * tr.distance.signum();
        let undo = |x: f32| 14.0 * x / (0.3 * (14.0 - x).max(0.01));
        let y = if y < 0.0 {
            -undo(-y)
        } else if y > d {
            d + undo(y - d)
        } else {
            y
        };
        let base = f64::from(y * tr.distance.signum());
        tr.state = TravelOut {
            offset,
            flags: HELD,
            ..TravelOut::default()
        };
        self.mark_key(key);
        Some(base)
    }

    pub(super) fn travel_move(&mut self, key: i64, raw: f64, dy: f64) {
        let Some(slot) = self.table.find(key) else {
            return;
        };
        let tr = &mut self.gestures[slot].travel;
        let d = tr.distance.abs();
        let y = raw as f32 * tr.distance.signum();
        let y = if y < 0.0 {
            -rubber(-y)
        } else if y > d {
            d + rubber(y - d)
        } else {
            y
        };
        tr.state = TravelOut {
            flags: HELD,
            offset: y * tr.distance.signum(),
            displacement: points(dy),
            velocity: 0.0,
        };
        self.mark_key(key);
    }

    pub(super) fn travel_end(&mut self, key: i64, velocity: f64, now: f64, cancelled: bool) {
        let Some(slot) = self.table.find(key) else {
            return;
        };
        let reduced = self.theme().tokens.reduced_motion;
        let tr = &mut self.gestures[slot].travel;
        let d = f64::from(tr.distance);
        let at = f64::from(tr.state.offset) / d;
        let v = if cancelled {
            0.0
        } else {
            f64::from(points(velocity)) / d
        };
        let flags = release_flags(at, v, f64::from(tr.threshold), cancelled);
        let commit = flags & RELEASE_COMMITS != 0;
        // Outside an endpoint the rubber band already removed the outward velocity.
        let v = if at <= 0.0 && v < 0.0 || at >= 1.0 && v > 0.0 {
            0.0
        } else {
            v
        };
        let to = f64::from(u8::from(commit));
        tr.settle = Some((GlideSettle::new(at, to, v, now, reduced), commit));
        tr.release_offset = tr.state.offset;
        tr.state.flags = SETTLING | flags;
        tr.state.velocity = if cancelled { 0.0 } else { points(velocity) };
        tr.pulse = self.frame_number;
        self.gsettle_push(slot);
        self.mark_key(key);
    }
}
