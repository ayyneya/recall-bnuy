//! Bunni's curves (Swift: Ease, GlideStyle) and the window's clock: what moves asks here, so the next frame is drawn
//! only while something does, and never while the window isn't the one in use.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ease {
    Linear,
    OutCubic,
    Spring,
    OutElastic,
    Bezier(f64, f64, f64, f64),
}

impl Ease {
    /// The design's own: quick, then settling.
    pub const OUT: Self = Self::Bezier(0.22, 1.0, 0.36, 1.0);
    /// CSS's `ease`.
    pub const CSS: Self = Self::Bezier(0.25, 0.1, 0.25, 1.0);
    pub const EASE_OUT: Self = Self::Bezier(0.0, 0.0, 0.58, 1.0);
    pub const EASE_IN_OUT: Self = Self::Bezier(0.42, 0.0, 0.58, 1.0);

    pub fn at(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::OutCubic => 1.0 - (1.0 - t).powi(3),
            Self::Spring => {
                if t >= 1.0 {
                    return 1.0;
                }
                let zeta: f64 = 0.55;
                let w = 6.4 / zeta;
                let wd = w * (1.0 - zeta * zeta).sqrt();
                1.0 - (-zeta * w * t).exp() * ((wd * t).cos() + (zeta * w / wd) * (wd * t).sin())
            }
            Self::OutElastic => {
                if t <= 0.0 || t >= 1.0 {
                    return t;
                }
                let p = 0.5;
                let s = p / (2.0 * PI) * 1.0_f64.asin();
                1.0 + 2.0_f64.powf(-10.0 * t) * ((t - s) * 2.0 * PI / p).sin()
            }
            Self::Bezier(x1, y1, x2, y2) => {
                let curve = |a: f64, b: f64, s: f64| {
                    3.0 * a * s * (1.0 - s) * (1.0 - s) + 3.0 * b * s * s * (1.0 - s) + s * s * s
                };
                let (mut low, mut high) = (0.0, 1.0);
                for _ in 0..24 {
                    let middle = (low + high) / 2.0;
                    if curve(x1, x2, middle) < t {
                        low = middle;
                    } else {
                        high = middle;
                    }
                }
                curve(y1, y2, (low + high) / 2.0)
            }
        }
    }
}

pub fn mix(a: f32, b: f32, t: f64) -> f32 {
    a + (b - a) * t as f32
}

/// How highlights glide: the leading edge reaches the new place while the trailing one lags, then it catches up and
/// settles with a spring.
#[derive(Clone, Copy)]
pub struct Glide {
    pub duration: f64,
    turn: f64,
    lead: f32,
    squash: f32,
    at_least: bool,
}

impl Glide {
    pub const WORDS: Self = Self {
        duration: 0.76,
        turn: 0.42,
        lead: 0.18,
        squash: 0.82,
        at_least: false,
    };
    pub const ROWS: Self = Self {
        duration: 0.6,
        turn: 0.4,
        lead: 0.2,
        squash: 1.0,
        at_least: true,
    };

    /// Start, length and how thin, `progress` of the way from `a` to `b` (each a start and a length).
    pub fn span(self, a: (f32, f32), b: (f32, f32), progress: f64) -> (f32, f32, f32) {
        if progress >= 1.0 || a == b || a.1 <= 0.0 {
            return (b.0, b.1, 1.0);
        }
        let ahead = b.0 > a.0;
        let middle = if ahead {
            a.0 + (b.0 - a.0) * self.lead
        } else {
            b.0
        };
        let mut length = if ahead {
            b.0 + b.1 - middle
        } else {
            a.0 + a.1 - (a.0 - b.0) * self.lead - b.0
        };
        if self.at_least {
            length = length.max(b.1);
        }
        if progress < self.turn {
            let e = Ease::Bezier(0.5, 0.0, 0.75, 0.4).at(progress / self.turn);
            return (
                mix(a.0, middle, e),
                mix(a.1, length, e),
                mix(1.0, self.squash, e),
            );
        }
        let e = Ease::Spring.at((progress - self.turn) / (1.0 - self.turn));
        (
            mix(middle, b.0, e),
            mix(length, b.1, e),
            mix(self.squash, 1.0, e),
        )
    }
}

/// A thing that moves, and which one of its kind.
pub type Key = (&'static str, usize);

#[derive(Clone, Copy)]
struct Run {
    from: f32,
    to: f32,
    start: f64,
}

/// What never ends by itself: each keeps still in a picture (`--shot`) at a fixed moment.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Loop {
    Ribbon,
    March,
    Ping,
    Nudge,
    Bob,
}

/// The clock of one frame.
#[derive(Default)]
pub struct Motion {
    now: Cell<f64>,
    /// The window is the one in use and on screen.
    live: Cell<bool>,
    /// Endless motion rests (Bunni: the Mac's Reduce Motion).
    pub still: Cell<bool>,
    /// A picture is being made: everything has settled.
    pub posed: Cell<bool>,
    busy: Cell<bool>,
    /// Only endless motion asked, which looks the same at half the frames.
    calm: Cell<bool>,
    runs: RefCell<HashMap<Key, Run>>,
    starts: RefCell<HashMap<Key, f64>>,
}

impl Motion {
    /// Under a 60 Hz screen's 16.7 ms, so the swap waits for the screen.
    const QUICK: Duration = Duration::from_millis(12);
    const CALM: Duration = Duration::from_millis(33);

    pub fn begin(&self, now: f64, live: bool) {
        self.now.set(now);
        self.live.set(live);
        self.busy.set(false);
        self.calm.set(false);
    }

    /// How long until the next frame, if anything asked for one: what answers a click or the pointer runs smoothly,
    /// what never ends (the ribbon, the marching outline) at half that.
    pub fn next(&self) -> Option<Duration> {
        if self.busy.get() {
            Some(Self::QUICK)
        } else {
            self.calm.get().then_some(Self::CALM)
        }
    }

    fn settled(&self) -> bool {
        !self.live.get() || self.posed.get()
    }

    /// A value on its way to `to`; where it is now. Not live, it's there at once.
    pub fn toward(&self, key: Key, to: f32, duration: f64, ease: Ease) -> f32 {
        self.toward_after(key, to, 0.0, duration, ease)
    }

    pub fn toward_after(&self, key: Key, to: f32, delay: f64, duration: f64, ease: Ease) -> f32 {
        let mut runs = self.runs.borrow_mut();
        let now = self.now.get();
        let run = runs.entry(key).or_insert(Run {
            from: to,
            to,
            start: f64::MIN,
        });
        let value = |run: &Run| mix(run.from, run.to, ease.at((now - run.start) / duration));
        if run.to != to {
            *run = Run {
                from: value(run),
                to,
                start: now + delay,
            };
        }
        if self.settled() {
            run.start = f64::MIN;
            return to;
        }
        if now - run.start < duration {
            self.busy.set(true);
        }
        value(run)
    }

    /// As `toward`, there at once (what isn't to be seen arriving).
    pub fn place(&self, key: Key, to: f32) {
        self.runs.borrow_mut().insert(
            key,
            Run {
                from: to,
                to,
                start: f64::MIN,
            },
        );
    }

    pub fn begin_run(&self, key: Key) {
        self.starts.borrow_mut().insert(key, self.now.get());
    }

    /// Seconds since `begin_run`, while under `length`.
    pub fn running(&self, key: Key, length: f64) -> Option<f64> {
        let since = self.now.get() - *self.starts.borrow().get(&key)?;
        if since >= length || self.settled() {
            self.starts.borrow_mut().remove(&key);
            return None;
        }
        self.busy.set(true);
        Some(since)
    }

    /// The time of a motion that never ends; it holds still while nothing should move.
    pub fn endless(&self, which: Loop) -> f64 {
        if self.posed.get() || self.still.get() {
            return match which {
                Loop::Ribbon => 2.1,
                Loop::March | Loop::Nudge | Loop::Bob => 0.0,
                Loop::Ping => 0.25,
            };
        }
        if self.live.get() {
            self.calm.set(true);
        }
        self.now.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endless_motion_runs_at_half_the_frames_and_stops_unfocused() {
        let motion = Motion::default();
        motion.begin(1.0, true);
        assert_eq!(motion.next(), None);
        motion.endless(Loop::Ribbon);
        assert_eq!(motion.next(), Some(Motion::CALM));
        motion.toward(("word", 0), 0.0, 0.3, Ease::OUT);
        motion.toward(("word", 0), 1.0, 0.3, Ease::OUT);
        assert_eq!(motion.next(), Some(Motion::QUICK));

        motion.begin(1.1, false);
        motion.endless(Loop::Ribbon);
        motion.toward(("word", 0), 0.0, 0.3, Ease::OUT);
        assert_eq!(motion.next(), None);
    }
}
