//! Compose retained movement with sampled tracks. Times are in seconds.
use crate::{Rect, theme::Curve};

/// A scalar animation sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlideSample {
    /// Value at the sample time.
    pub place: f32,
    /// Signed speed in value units per second.
    pub speed: f32,
}

/// One independent scalar track, such as a translation axis, opacity or scene progress.
#[derive(Clone, Copy, Debug)]
pub struct Glide {
    from: f32,
    to: f32,
    seconds: f32,
    c: f32,
}

impl Glide {
    /// Starts a scalar track between two finite values.
    /// Duration is in seconds. With no supplied speed, the initial speed is
    /// `launch * (to - from) / seconds`, where launch is in 0..=15. A supplied
    /// speed is signed, in value units per second, and overrides launch. A fast
    /// release toward the destination may shorten the duration to keep that speed.
    /// A nonpositive duration or equal endpoints give an immediate arrival.
    /// Allocates: never.
    /// Panics: never.
    /// ```
    /// use pxui::motion::Glide;
    /// let run = Glide::new(0.4, 6.0, 0.0, Some(50.0), 100.0);
    /// assert!((run.at(0.0).speed - 50.0).abs() < 0.001);
    /// ```
    #[inline]
    pub fn new(seconds: f32, launch: f32, from: f32, speed: Option<f32>, to: f32) -> Self {
        let distance = to - from;
        let mut seconds = seconds.max(0.0);
        let mut c = 15.0 - launch;
        if distance == 0.0 {
            seconds = 0.0;
        } else if let Some(speed) = speed {
            c = 15.0 - speed * seconds / distance;
            if c < 0.0 {
                seconds = 15.0 * distance / speed;
                c = 0.0;
            }
        }
        Self {
            from,
            to,
            seconds,
            c,
        }
    }

    /// The actual duration in seconds, including any shortening for release speed.
    /// Allocates: never.
    /// Panics: never.
    /// ```
    /// use pxui::motion::Glide;
    /// let run = Glide::new(0.5, 0.0, 0.0, Some(100.0), 1.0);
    /// assert_eq!(run.duration(), 0.15);
    /// ```
    #[inline]
    pub const fn duration(self) -> f32 {
        self.seconds
    }

    /// Samples value and speed at elapsed seconds since this track started.
    /// Before the start or after arrival the endpoint is at rest.
    /// Allocates: never.
    /// Panics: never.
    /// ```
    /// use pxui::motion::Glide;
    /// let run = Glide::new(0.5, 5.0, 0.0, None, 100.0);
    /// assert_eq!(run.at(0.0).place, 0.0);
    /// assert_eq!(run.at(0.5).place, 100.0);
    /// ```
    #[inline]
    pub fn at(self, elapsed: f32) -> GlideSample {
        if elapsed >= self.seconds {
            return GlideSample {
                place: self.to,
                speed: 0.0,
            };
        }
        if elapsed < 0.0 {
            return GlideSample {
                place: self.from,
                speed: 0.0,
            };
        }
        let s = elapsed / self.seconds;
        let left = 1.0 - s;
        let den = 1.0 + 6.0 * s;
        let tail = 1.0 + self.c * s;
        let distance = self.to - self.from;
        let curve = Curve::Glide {
            duration: self.seconds,
            c: self.c,
        };
        let derivative =
            left * left / (den * den) * (left * self.c - 3.0 * tail - 12.0 * left * tail / den);
        GlideSample {
            place: if s == 0.0 {
                self.from
            } else {
                self.from + distance * curve.at(elapsed)
            },
            speed: -distance * derivative / self.seconds,
        }
    }

    /// Reverse or redirect a moving track at its sampled place and speed.
    /// The new track uses its own clock and duration in seconds. Its initial
    /// speed can point away from the destination during a reversal.
    /// Allocates: never.
    /// Panics: never.
    /// ```
    /// use pxui::motion::Glide;
    /// let run = Glide::new(0.5, 6.0, 0.0, None, 100.0);
    /// let back = run.take_over(0.1, 0.3, 0.0);
    /// assert_eq!(back.at(0.0).place, run.at(0.1).place);
    /// ```
    #[inline]
    pub fn take_over(self, elapsed: f32, seconds: f32, to: f32) -> Self {
        let sample = self.at(elapsed);
        Self::new(seconds, 0.0, sample.place, Some(sample.speed), to)
    }
}

/// Maps a destination-sized copy to the given progress between two rectangles.
/// Both rectangles use the same point coordinate space. The destination width
/// must be positive. Apply the returned ((dx, dy), scale) about the copy's top-left.
/// The scale preserves aspect ratio, uses the width ratio and follows y progress.
/// Progress of 0 is the source and 1 is the destination. Values outside this
/// range extrapolate, so a reversal can carry its original velocity.
/// Allocates: never.
/// Panics: never.
/// ```
/// use pxui::{Rect, motion::rect_travel};
/// let from = Rect::new(0.0, 10.0, 20.0, 20.0);
/// let to = Rect::new(40.0, 30.0, 40.0, 40.0);
/// assert_eq!(rect_travel(from, to, (0.0, 0.5)), ((-40.0, -10.0), 0.75));
/// ```
#[inline]
pub fn rect_travel(from: Rect, to: Rect, (x, y): (f32, f32)) -> ((f32, f32), f32) {
    let ratio = from.w / to.w;
    let scale = ratio + (1.0 - ratio) * y;
    (
        ((from.x - to.x) * (1.0 - x), (from.y - to.y) * (1.0 - y)),
        scale,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_travel_matches_both_ends_without_warm_allocations() {
        let from = Rect::new(10.0, 20.0, 20.0, 10.0);
        let to = Rect::new(50.0, 100.0, 80.0, 40.0);
        assert_eq!(rect_travel(from, to, (0.0, 0.0)), ((-40.0, -80.0), 0.25));
        assert_eq!(rect_travel(from, to, (1.0, 1.0)), ((0.0, 0.0), 1.0));
        assert_eq!(rect_travel(from, to, (1.0, 0.5)), ((0.0, -40.0), 0.625));
        mem_sys::local_reset();
        for step in (0..100).chain((0..100).rev()) {
            let p = step as f32 / 100.0;
            std::hint::black_box(rect_travel(from, to, (p, p)));
        }
        assert_eq!(mem_sys::local_alloc_count(), 0);
    }

    #[test]
    fn retargeting_keeps_place_and_speed_without_warm_allocations() {
        let start = Glide::new(0.56, 6.0, 10.0, None, 120.0);
        let before = start.at(0.13);
        let back = start.take_over(0.13, 0.32, 10.0);
        assert_eq!(back.at(0.0).place, before.place);
        assert!((back.at(0.0).speed - before.speed).abs() < 0.001);
        assert!(back.at(0.001).place > before.place);
        assert_eq!(
            back.at(back.duration()),
            GlideSample {
                place: 10.0,
                speed: 0.0
            }
        );
        mem_sys::local_reset();
        let mut track = start;
        for step in 0..100 {
            let target = if step % 2 == 0 { 10.0 } else { 120.0 };
            track = track.take_over(0.04, 0.32, target);
            std::hint::black_box(track.at(0.02));
        }
        assert_eq!(mem_sys::local_alloc_count(), 0);
    }
}
