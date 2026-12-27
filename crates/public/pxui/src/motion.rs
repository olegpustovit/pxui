//! Compose retained movement with sampled tracks. Times are in seconds.
use crate::theme::Curve;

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

#[cfg(test)]
mod tests {
    use super::*;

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
