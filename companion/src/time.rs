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

    /// The computer's zone. Weeks start on Monday unless the settings say otherwise.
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
