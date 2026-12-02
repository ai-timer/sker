use std::{borrow::Cow, fmt, str::FromStr};

use chrono::{DateTime, NaiveDate, SecondsFormat, TimeDelta, Utc};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

/// Error returned when parsing a [`Timestamp`] or [`CalendarDate`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct TimeParseError(pub String);

/// A UTC instant serialized as RFC 3339 with a trailing `Z`.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
pub struct Timestamp {
    secs: i64,
    subsec_nanos: u32,
}

impl Timestamp {
    /// Returns the current UTC timestamp.
    pub fn now() -> Self {
        Self::from_chrono(Utc::now())
    }

    /// Constructs a [`Timestamp`] from a [`chrono::DateTime<Utc>`].
    pub fn from_chrono(dt: DateTime<Utc>) -> Self {
        Self {
            secs: dt.timestamp(),
            subsec_nanos: dt.timestamp_subsec_nanos(),
        }
    }

    /// Converts this [`Timestamp`] into a [`chrono::DateTime<Utc>`].
    pub fn to_chrono(self) -> DateTime<Utc> {
        DateTime::from_timestamp(self.secs, self.subsec_nanos)
            .expect("Timestamp invariants guarantee a valid DateTime<Utc>")
    }

    /// Constructs a [`Timestamp`] from whole seconds since the Unix epoch.
    pub fn from_unix_secs(secs: i64) -> Option<Self> {
        DateTime::from_timestamp(secs, 0).map(Self::from_chrono)
    }

    /// Returns whole seconds since the Unix epoch.
    pub fn unix_secs(self) -> i64 {
        self.secs
    }

    /// Adds `hours` to this timestamp, returning `None` on overflow.
    pub fn checked_add_hours(self, hours: i64) -> Option<Self> {
        let delta = TimeDelta::try_hours(hours)?;
        self.to_chrono()
            .checked_add_signed(delta)
            .map(Self::from_chrono)
    }

    /// Returns the signed number of whole 24-hour days from `self` to `other`.
    pub fn days_between(self, other: Self) -> i64 {
        (other.to_chrono() - self.to_chrono()).num_days()
    }

    /// Returns the UTC calendar date for this timestamp.
    pub fn date_utc(self) -> CalendarDate {
        CalendarDate::from_naive(self.to_chrono().date_naive())
    }
}

impl From<DateTime<Utc>> for Timestamp {
    fn from(dt: DateTime<Utc>) -> Self {
        Self::from_chrono(dt)
    }
}

impl From<Timestamp> for DateTime<Utc> {
    fn from(ts: Timestamp) -> Self {
        ts.to_chrono()
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            &self
                .to_chrono()
                .to_rfc3339_opts(SecondsFormat::AutoSi, true),
        )
    }
}

impl FromStr for Timestamp {
    type Err = TimeParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let parsed = DateTime::parse_from_rfc3339(s)
            .map_err(|err| TimeParseError(format!("invalid RFC 3339 timestamp '{s}': {err}")))?;
        Ok(Self::from_chrono(parsed.with_timezone(&Utc)))
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        raw.parse().map_err(de::Error::custom)
    }
}

impl JsonSchema for Timestamp {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Timestamp")
    }

    fn schema_id() -> Cow<'static, str> {
        Cow::Borrowed("sker_schema::Timestamp")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "format": "date-time"
        })
    }
}

/// A calendar date (`YYYY-MM-DD`) without timezone or time-of-day.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
pub struct CalendarDate {
    year: i32,
    month: u8,
    day: u8,
}

impl CalendarDate {
    /// Constructs a [`CalendarDate`] from year, month (1..=12), and day (1..=31).
    pub fn from_ymd(year: i32, month: u8, day: u8) -> Result<Self, TimeParseError> {
        let date =
            NaiveDate::from_ymd_opt(year, u32::from(month), u32::from(day)).ok_or_else(|| {
                TimeParseError(format!(
                    "invalid calendar date {year:04}-{month:02}-{day:02}"
                ))
            })?;
        Ok(Self::from_naive(date))
    }

    /// Constructs a [`CalendarDate`] from a [`chrono::NaiveDate`].
    pub fn from_naive(date: NaiveDate) -> Self {
        use chrono::Datelike;
        Self {
            year: date.year(),
            month: date.month() as u8,
            day: date.day() as u8,
        }
    }

    /// Converts this [`CalendarDate`] into a [`chrono::NaiveDate`].
    pub fn to_naive(self) -> NaiveDate {
        NaiveDate::from_ymd_opt(self.year, u32::from(self.month), u32::from(self.day))
            .expect("CalendarDate invariants guarantee a valid NaiveDate")
    }

    /// Converts this [`CalendarDate`] into UTC midnight as a [`chrono::DateTime<Utc>`].
    pub fn to_utc_midnight(self) -> DateTime<Utc> {
        self.to_naive().and_time(chrono::NaiveTime::MIN).and_utc()
    }

    /// Returns `true` if the UTC calendar date at `at` is strictly past `self`.
    pub fn is_overdue_at(self, at: Timestamp) -> bool {
        at.date_utc() > self
    }
}

impl From<NaiveDate> for CalendarDate {
    fn from(date: NaiveDate) -> Self {
        Self::from_naive(date)
    }
}

impl From<CalendarDate> for NaiveDate {
    fn from(date: CalendarDate) -> Self {
        date.to_naive()
    }
}

impl fmt::Display for CalendarDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl FromStr for CalendarDate {
    type Err = TimeParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bytes = s.as_bytes();
        if bytes.len() != 10
            || bytes[4] != b'-'
            || bytes[7] != b'-'
            || !bytes[0..4].iter().all(u8::is_ascii_digit)
            || !bytes[5..7].iter().all(u8::is_ascii_digit)
            || !bytes[8..10].iter().all(u8::is_ascii_digit)
        {
            return Err(TimeParseError(format!(
                "invalid calendar date '{s}': expected YYYY-MM-DD"
            )));
        }
        let date = NaiveDate::parse_from_str(s, "%Y-%m-%d")
            .map_err(|err| TimeParseError(format!("invalid calendar date '{s}': {err}")))?;
        Ok(Self::from_naive(date))
    }
}

impl Serialize for CalendarDate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for CalendarDate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        raw.parse().map_err(de::Error::custom)
    }
}

impl JsonSchema for CalendarDate {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("CalendarDate")
    }

    fn schema_id() -> Cow<'static, str> {
        Cow::Borrowed("sker_schema::CalendarDate")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "format": "date"
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_roundtrip_and_utc_normalization() {
        let ts: Timestamp = "2026-11-26T18:30:00+08:00".parse().unwrap();
        assert_eq!(ts.to_string(), "2026-11-26T10:30:00Z");

        let json = serde_json::to_string(&ts).unwrap();
        assert_eq!(json, "\"2026-11-26T10:30:00Z\"");
        let parsed: Timestamp = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, ts);

        let later = ts.checked_add_hours(24).unwrap();
        assert_eq!(ts.days_between(later), 1);
        assert!(later > ts);
    }

    #[test]
    fn calendar_date_strict_parse_and_overdue() {
        let date: CalendarDate = "2026-12-01".parse().unwrap();
        assert_eq!(date.to_string(), "2026-12-01");
        assert_eq!(
            Timestamp::from_chrono(date.to_utc_midnight()).to_string(),
            "2026-12-01T00:00:00Z"
        );
        assert!("2026-12-1".parse::<CalendarDate>().is_err());
        assert!("2026-12-01T00:00:00Z".parse::<CalendarDate>().is_err());
        assert!("2026-02-30".parse::<CalendarDate>().is_err());

        let same_day: Timestamp = "2026-12-01T23:59:59Z".parse().unwrap();
        let next_day: Timestamp = "2026-12-02T00:00:00Z".parse().unwrap();
        assert!(!date.is_overdue_at(same_day));
        assert!(date.is_overdue_at(next_day));
    }

    #[test]
    fn json_schema_formats() {
        let ts_schema = schemars::schema_for!(Timestamp).to_value();
        assert_eq!(ts_schema["type"], "string");
        assert_eq!(ts_schema["format"], "date-time");

        let date_schema = schemars::schema_for!(CalendarDate).to_value();
        assert_eq!(date_schema["type"], "string");
        assert_eq!(date_schema["format"], "date");
    }
}
