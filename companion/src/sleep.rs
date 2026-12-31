//! Notices the computer slept with the game open: that is not play.
//!
//! Swift: Recall is told by macOS (NSWorkspace's willSleep and didWake, DiscordFeature.sleepWatch). No one tells a
//! program like this one on all three systems, so the main loop tells the wall clock on every pass instead, and two
//! passes much further apart than the loop ever waits mean the computer slept (or the program was held).

use crate::Millis;

/// Time the computer spent asleep, as near as the loop's passes tell: from the last pass before to the first after.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    pub from: Millis,
    pub to: Millis,
}

impl Gap {
    pub fn length(&self) -> Millis {
        self.to.saturating_sub(self.from)
    }

    /// Over a minute and a half asleep ends the match (Swift: DiscordPresence.slept). Shorter only isn't play.
    pub fn ends_match(&self) -> bool {
        self.length() > MATCH_ENDS_AFTER
    }
}

pub const MATCH_ENDS_AFTER: Millis = 90_000;

pub struct SleepWatch {
    last: Option<Millis>,
    limit: Millis,
}

impl SleepWatch {
    /// The loop waits three seconds at most (main's SCAN). Five times that is no slow pass any more.
    /// Swift: macOS tells of every sleep, however short; here one shorter than this passes for play.
    pub const LIMIT: Millis = 15_000;

    pub fn new() -> Self {
        Self::with_limit(Self::LIMIT)
    }

    /// For a loop with another pace: `limit` is the longest two passes may be apart while awake.
    pub fn with_limit(limit: Millis) -> Self {
        Self { last: None, limit }
    }

    /// Told the wall clock on every pass of the loop. The gap, when this pass comes that long after the last one.
    /// A clock set back says nothing; one set far forward reads as sleep, which a wall clock alone can't tell apart.
    pub fn pass(&mut self, now: Millis) -> Option<Gap> {
        let last = self.last.replace(now)?;
        (now.saturating_sub(last) > self.limit).then_some(Gap {
            from: last,
            to: now,
        })
    }

    /// The loop was held up by its own work (a slow disk, a lookup): the time since the last pass isn't sleep.
    /// `worked` is how long that work took by a clock that stands still while the computer sleeps (the steady one,
    /// on a Mac and on Linux). When the wall clock moved further than that, the computer slept during the work:
    /// only the work is forgiven, and the next pass tells the rest as the sleep it was.
    // Swift: macOS tells of every sleep, whenever it begins. On Windows the steady clock runs through sleep, so
    // one that begins during the loop's own work (a few milliseconds of each pass) still passes for work there.
    pub fn held(&mut self, now: Millis, worked: Millis) {
        self.last = Some(match self.last {
            Some(last) if now.saturating_sub(last) > worked.max(0).saturating_add(self.limit) => {
                last.saturating_add(worked.max(0))
            }
            _ => now,
        });
    }
}

impl Default for SleepWatch {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: Millis = 1_792_000_000_000;

    #[test]
    fn steady_passes_are_no_sleep() {
        let mut watch = SleepWatch::new();
        assert_eq!(watch.pass(START), None, "the first pass has none before it");
        let mut now = START;
        for step in [1_000, 3_000, 50, 2_999, 15_000] {
            now += step;
            assert_eq!(watch.pass(now), None, "{step} ms");
        }
    }

    #[test]
    fn a_long_gap_is_told_once() {
        let mut watch = SleepWatch::new();
        watch.pass(START);
        watch.pass(START + 1_000);
        let woke = START + 1_000 + 15_001;
        let gap = watch.pass(woke).unwrap();
        assert_eq!(
            gap,
            Gap {
                from: START + 1_000,
                to: woke
            }
        );
        assert_eq!(gap.length(), 15_001);
        assert!(!gap.ends_match());
        // Counted from the waking pass on.
        assert_eq!(watch.pass(woke + 1_000), None);
        let night = watch.pass(woke + 1_000 + 8 * 3_600_000).unwrap();
        assert_eq!(night.length(), 8 * 3_600_000);
        assert!(night.ends_match());
    }

    /// Swift: `if to.timeIntervalSince(from) > 90`.
    #[test]
    fn a_minute_and_a_half_ends_the_match() {
        let gap = |length| Gap {
            from: START,
            to: START + length,
        };
        assert!(!gap(89_999).ends_match());
        assert!(!gap(90_000).ends_match());
        assert!(gap(90_001).ends_match());
    }

    #[test]
    fn a_clock_set_back_or_work_of_its_own_says_nothing() {
        let mut watch = SleepWatch::new();
        watch.pass(START);
        assert_eq!(watch.pass(START - 3_600_000), None);
        // From the new time on.
        assert_eq!(watch.pass(START - 3_600_000 + 2_000), None);
        assert!(watch.pass(START).is_some());
        // A lookup took a minute.
        watch.held(START + 60_000, 60_000);
        assert_eq!(watch.pass(START + 61_000), None);
        // Times no clock gives don't break it.
        assert_eq!(watch.pass(Millis::MIN), None);
        assert_eq!(
            watch.pass(Millis::MAX).map(|gap| gap.length()),
            Some(Millis::MAX)
        );
    }

    /// The computer went to sleep while the loop was at work: the steady clock tells the work from the sleep.
    #[test]
    fn a_sleep_during_the_loops_own_work_is_still_told() {
        let night = 8 * 3_600_000;
        let mut watch = SleepWatch::new();
        watch.pass(START);
        // Five milliseconds of work, and the wall clock eight hours on.
        watch.held(START + night, 5);
        let gap = watch.pass(START + night + 1_000).unwrap();
        assert_eq!(
            gap,
            Gap {
                from: START + 5,
                to: START + night + 1_000
            }
        );
        assert!(gap.ends_match());
        // Told once.
        watch.held(START + night + 1_002, 2);
        assert_eq!(watch.pass(START + night + 2_000), None);
        // Work the wall clock agrees with, however long, is work; so is anything within the limit beyond it.
        watch.held(START + night + 302_000, 300_000);
        assert_eq!(watch.pass(START + night + 303_000), None);
        watch.held(START + night + 303_000 + SleepWatch::LIMIT, 0);
        assert_eq!(
            watch.pass(START + night + 304_000 + SleepWatch::LIMIT),
            None
        );
        // Before any pass, and with a clock that ran backwards, nothing is told.
        let mut watch = SleepWatch::new();
        watch.held(START, 0);
        assert_eq!(watch.pass(START + 1_000), None);
        watch.held(START - 5_000, -3);
        assert_eq!(watch.pass(START - 4_000), None);
    }

    #[test]
    fn a_pace_of_its_own() {
        let mut watch = SleepWatch::with_limit(60_000);
        watch.pass(START);
        assert_eq!(watch.pass(START + 60_000), None);
        assert!(watch.pass(START + 120_001).is_some());
    }
}
