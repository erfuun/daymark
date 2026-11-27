//! Clock abstraction and the "app day" (a day that starts at a configurable hour).

use std::sync::Mutex;

use jiff::{civil::Date, tz::TimeZone, Span, Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};

use crate::settings::SettingsError;

/// A source of the current time, injectable for tests.
pub trait Clock: Send + Sync {
    /// The current instant in the local time zone.
    fn now(&self) -> ZonedDateTime;
}

/// The real system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> ZonedDateTime {
        ZonedDateTime::now()
    }
}

/// A clock whose time is set and advanced manually.
#[derive(Debug)]
pub struct FakeClock {
    now: Mutex<ZonedDateTime>,
}

impl FakeClock {
    /// Creates a fake clock reading `now`.
    pub fn new(now: ZonedDateTime) -> Self {
        Self {
            now: Mutex::new(now),
        }
    }

    /// Sets the time the clock reads.
    pub fn set(&self, now: ZonedDateTime) {
        *self.now.lock().unwrap() = now;
    }

    /// Moves the clock by `span` (backwards for a negative span).
    ///
    /// # Panics
    /// Panics if the resulting time is outside jiff's supported range.
    pub fn advance(&self, span: Span) {
        let mut g = self.now.lock().unwrap();
        let next = g.checked_add(span).expect("fake clock advance overflow");
        *g = next;
    }
}

impl Clock for FakeClock {
    fn now(&self) -> ZonedDateTime {
        self.now.lock().unwrap().clone()
    }
}

/// The local hour (0..=23) at which a new app day begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct DayStart(u8);

impl DayStart {
    /// Creates a day start, rejecting hours above 23.
    pub fn new(hour: u8) -> Result<DayStart, SettingsError> {
        if hour > 23 {
            Err(SettingsError::DayStartOutOfRange(hour))
        } else {
            Ok(DayStart(hour))
        }
    }

    /// The start hour, 0..=23.
    pub fn hour(self) -> u8 {
        self.0
    }
}

impl TryFrom<u8> for DayStart {
    type Error = SettingsError;

    fn try_from(hour: u8) -> Result<Self, Self::Error> {
        DayStart::new(hour)
    }
}

impl From<DayStart> for u8 {
    fn from(d: DayStart) -> u8 {
        d.0
    }
}

impl Default for DayStart {
    fn default() -> Self {
        DayStart(4)
    }
}

/// The app day `now` belongs to: times before the day start count as the previous day.
///
/// Uses civil (wall-clock) arithmetic so DST gaps and folds do not matter.
pub fn app_day(now: &ZonedDateTime, start: DayStart) -> Date {
    now.datetime()
        .checked_sub(Span::new().hours(i64::from(start.0)))
        .expect("civil datetime underflow")
        .date()
}

/// The instant the given app day begins in `tz`.
///
/// A start time that falls in a DST gap resolves with jiff's `Compatible` rule.
///
/// # Panics
/// Panics if the result is outside jiff's supported timestamp range.
pub fn day_start_instant(day: Date, start: DayStart, tz: &TimeZone) -> Timestamp {
    day.at(start.0 as i8, 0, 0, 0)
        .to_zoned_datetime(tz.clone())
        .expect("day start out of range")
        .timestamp()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::{civil::date, ToSpan};

    fn at(s: &str) -> ZonedDateTime {
        s.parse().unwrap()
    }

    #[test]
    fn before_day_start_counts_as_previous_day() {
        assert_eq!(
            app_day(&at("2026-11-27T03:59[Asia/Tehran]"), DayStart::default()),
            date(2026, 11, 26)
        );
    }
    #[test]
    fn at_day_start_is_same_day() {
        assert_eq!(
            app_day(&at("2026-11-27T04:00[Asia/Tehran]"), DayStart::default()),
            date(2026, 11, 27)
        );
    }
    #[test]
    fn day_start_zero_is_midnight() {
        assert_eq!(
            app_day(
                &at("2026-11-27T00:00[Asia/Tehran]"),
                DayStart::new(0).unwrap()
            ),
            date(2026, 11, 27)
        );
    }
    #[test]
    fn dst_spring_forward_gap() {
        let s = DayStart::new(2).unwrap();
        assert_eq!(
            app_day(&at("2026-03-29T01:59[Europe/Berlin]"), s),
            date(2026, 3, 28)
        );
        assert_eq!(
            app_day(&at("2026-03-29T03:00[Europe/Berlin]"), s),
            date(2026, 3, 29)
        );
    }
    #[test]
    fn day_start_instant_roundtrip() {
        let tz = TimeZone::get("Asia/Tehran").unwrap();
        let t = day_start_instant(date(2026, 11, 27), DayStart::default(), &tz);
        assert_eq!(
            app_day(&t.to_zoned_datetime(tz.clone()), DayStart::default()),
            date(2026, 11, 27)
        );
        assert_eq!(
            app_day(&(t - 1.second()).to_zoned_datetime(tz), DayStart::default()),
            date(2026, 11, 26)
        );
    }
    #[test]
    fn day_start_out_of_range() {
        assert!(DayStart::new(24).is_err());
    }
    #[test]
    fn fake_clock_set_and_advance() {
        let c = FakeClock::new(at("2026-11-27T10:00[Asia/Tehran]"));
        c.advance(90.minutes());
        assert_eq!(c.now(), at("2026-11-27T11:30[Asia/Tehran]"));
        c.set(at("2026-01-01T00:00[Asia/Tehran]"));
        assert_eq!(c.now(), at("2026-01-01T00:00[Asia/Tehran]"));
    }
    #[test]
    fn civil_arithmetic_not_instant_arithmetic() {
        // 04:00 CEST is only 2h after the 02:00 -> 03:00 jump, but is still day start.
        assert_eq!(
            app_day(&at("2026-03-29T04:00[Europe/Berlin]"), DayStart::default()),
            date(2026, 3, 29)
        );
    }
    #[test]
    fn day_start_instant_in_dst_gap_uses_compatible() {
        let tz = TimeZone::get("Europe/Berlin").unwrap();
        let t = day_start_instant(date(2026, 3, 29), DayStart::new(2).unwrap(), &tz);
        assert_eq!(
            t.to_zoned_datetime(tz.clone()).datetime(),
            date(2026, 3, 29).at(3, 0, 0, 0)
        );
        assert_eq!(t, "2026-03-29T03:00+02:00".parse::<Timestamp>().unwrap());
    }
    #[test]
    fn deserializing_out_of_range_day_start_fails() {
        #[derive(Debug, Deserialize)]
        struct W {
            #[allow(dead_code)]
            h: DayStart,
        }
        assert!(toml::from_str::<W>("h = 24").is_err());
        assert_eq!(
            toml::from_str::<W>("h = 5").unwrap().h,
            DayStart::new(5).unwrap()
        );
    }
}
