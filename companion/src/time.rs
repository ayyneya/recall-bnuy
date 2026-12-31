//! The player's own days (Swift: Calendar). Instants are `Millis`; whatever depends on the local day (tonight, this
//! week, "since Nov 3") takes a `Calendar`, so the tests can pin the zone and the week's first day.

use crate::Millis;
use jiff::civil::Weekday;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

#[derive(Clone, Debug)]
pub struct Calendar {
    pub zone: TimeZone,
    /// The day a week starts on (Swift: Calendar.firstWeekday).
    pub first_weekday: Weekday,
}

impl Calendar {
    pub fn new(zone: TimeZone, first_weekday: Weekday) -> Self {
        Self {
            zone,
            first_weekday,
        }
    }

    /// The computer's zone, weeks from Monday: what a card is built with until the app gives its own, with the
    /// day the system or the settings name (app::first_weekday).
    pub fn system() -> Self {
        Self::new(TimeZone::system(), Weekday::Monday)
    }

    /// UTC, weeks from Monday: the tests' calendar.
    pub fn utc() -> Self {
        Self::new(TimeZone::UTC, Weekday::Monday)
    }

    /// A zone by name ("America/Santiago"); none when the zone database doesn't have it.
    pub fn named(zone: &str, first_weekday: Weekday) -> Option<Self> {
        TimeZone::get(zone)
            .ok()
            .map(|zone| Self::new(zone, first_weekday))
    }

    /// The instant on this calendar's clock. One out of jiff's range (never a real time) reads as its nearest end.
    pub fn at(&self, time: Millis) -> ZonedDateTime {
        let stamp = Timestamp::from_millisecond(time).unwrap_or(if time < 0 {
            Timestamp::MIN
        } else {
            Timestamp::MAX
        });
        stamp.to_zoned_datetime(self.zone.clone())
    }
}

/// The day the system's own calendar starts a week on (Swift: Calendar.current.firstWeekday, which follows the
/// Mac's region and Language & Region's "First day of week").
// Swift: Foundation, on a Mac only. Here CoreFoundation's calendar on a Mac, which is the one Foundation's wraps;
// Windows and Linux are not asked, and their weeks start on Monday unless the settings name a day.
pub fn system_first_weekday() -> Weekday {
    os::first_weekday().map_or(Weekday::Monday, weekday_from_sunday_one)
}

/// A weekday as Apple's calendars count them: 1 is Sunday, 7 Saturday. Anything else is Monday.
fn weekday_from_sunday_one(day: i64) -> Weekday {
    i8::try_from(day)
        .ok()
        .and_then(|day| Weekday::from_sunday_one_offset(day).ok())
        .unwrap_or(Weekday::Monday)
}

#[cfg(target_os = "macos")]
mod os {
    use std::ffi::c_void;

    // CFIndex is a C long, which on a Mac is as wide as a pointer.
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFCalendarCopyCurrent() -> *const c_void;
        fn CFCalendarGetFirstWeekday(calendar: *const c_void) -> isize;
        fn CFRelease(object: *const c_void);
    }

    /// The user's calendar's first weekday, 1 for Sunday; none when the system gives no calendar.
    pub fn first_weekday() -> Option<i64> {
        // SAFETY: the calendar is a copy this function owns: checked for null, read once, and released once before
        // returning. Neither call keeps the pointer.
        unsafe {
            let calendar = CFCalendarCopyCurrent();
            if calendar.is_null() {
                return None;
            }
            let day = CFCalendarGetFirstWeekday(calendar);
            CFRelease(calendar);
            i64::try_from(day).ok()
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod os {
    /// Not asked here.
    pub fn first_weekday() -> Option<i64> {
        None
    }
}

pub fn millis(zoned: &ZonedDateTime) -> Millis {
    zoned.timestamp().as_millisecond()
}

/// Instants kept as text in files, as Swift's `.iso8601` writes them ("2026-11-03T12:00:00Z", whole seconds). Read
/// with or without a fraction.
pub mod iso8601 {
    use crate::Millis;
    use jiff::Timestamp;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn text(time: Millis) -> String {
        let seconds = time.div_euclid(1000);
        Timestamp::from_second(seconds)
            .map(|stamp| stamp.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
            .unwrap_or_default()
    }

    pub fn read(text: &str) -> Option<Millis> {
        text.parse::<Timestamp>()
            .ok()
            .map(|stamp| stamp.as_millisecond())
    }

    pub fn serialize<S: Serializer>(time: &Millis, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&text(*time))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Millis, D::Error> {
        let kept = String::deserialize(deserializer)?;
        read(&kept).ok_or_else(|| serde::de::Error::custom("not a date"))
    }
}

/// The same for a date that may be missing.
pub mod iso8601_opt {
    use super::iso8601;
    use crate::Millis;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        time: &Option<Millis>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match time {
            Some(time) => serializer.serialize_str(&iso8601::text(*time)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Millis>, D::Error> {
        match Option::<String>::deserialize(deserializer)? {
            Some(kept) => iso8601::read(&kept)
                .map(Some)
                .ok_or_else(|| serde::de::Error::custom("not a date")),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_as_text() {
        assert_eq!(iso8601::text(1_792_859_467_933), "2026-10-24T16:31:07Z");
        assert_eq!(
            iso8601::read("2026-10-24T16:31:07Z"),
            Some(1_792_859_467_000)
        );
        assert_eq!(
            iso8601::read("2026-10-24T16:31:07.933Z"),
            Some(1_792_859_467_933)
        );
        assert_eq!(iso8601::read("yesterday"), None);
    }

    /// Swift: Calendar.firstWeekday counts from Sunday as 1.
    #[test]
    fn the_systems_first_weekday() {
        assert_eq!(weekday_from_sunday_one(1), Weekday::Sunday);
        assert_eq!(weekday_from_sunday_one(2), Weekday::Monday);
        assert_eq!(weekday_from_sunday_one(7), Weekday::Saturday);
        for none in [0, 8, -1, 1_000, i64::MAX] {
            assert_eq!(weekday_from_sunday_one(none), Weekday::Monday, "{none}");
        }
        // A Mac says its own; anywhere else it is Monday.
        let day = system_first_weekday();
        assert!(cfg!(target_os = "macos") || day == Weekday::Monday);
    }

    #[test]
    fn a_zone_of_its_own() {
        let santiago = Calendar::named("America/Santiago", Weekday::Monday).unwrap();
        let noon = iso8601::read("2026-01-15T15:00:00Z").unwrap();
        assert_eq!(santiago.at(noon).hour(), 12);
        assert_eq!(Calendar::utc().at(noon).hour(), 15);
        assert_eq!(millis(&santiago.at(noon)), noon);
        assert!(Calendar::named("Mars/Olympus", Weekday::Monday).is_none());
    }
}
