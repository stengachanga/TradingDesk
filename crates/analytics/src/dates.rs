//! Calendar helpers (UTC dates as `YYYY-MM-DD`), no time-zone database needed.

use chrono::{Datelike, Duration, NaiveDate};

pub fn parse_date(value: &str) -> Option<NaiveDate> {
    let v = value.trim();
    let head = if v.len() >= 10 { &v[..10] } else { v };
    NaiveDate::parse_from_str(head, "%Y-%m-%d").ok()
}

pub fn fmt_date(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

pub fn days_between(from: NaiveDate, to: NaiveDate) -> i64 {
    (to - from).num_days()
}

pub fn add_days(date: NaiveDate, days: i64) -> NaiveDate {
    date + Duration::days(days)
}

/// Subtract whole months, clamping the day to the end of the target month.
pub fn sub_months(date: NaiveDate, months: u32) -> NaiveDate {
    let total = date.year() * 12 + date.month0() as i32 - months as i32;
    let year = total.div_euclid(12);
    let month0 = total.rem_euclid(12) as u32;
    let mut day = date.day();
    loop {
        if let Some(d) = NaiveDate::from_ymd_opt(year, month0 + 1, day) {
            return d;
        }
        day -= 1;
    }
}

pub fn year_start(date: NaiveDate) -> NaiveDate {
    NaiveDate::from_ymd_opt(date.year(), 1, 1).unwrap_or(date)
}

/// Normalize an ISO timestamp or date to `YYYY-MM-DDTHH:MM:SSZ`-like text.
/// Date-only input becomes midnight UTC.
pub fn normalize_time(value: &str) -> Option<String> {
    let v = value.trim();
    let date = parse_date(v)?;
    if v.len() <= 10 {
        return Some(format!("{}T00:00:00Z", fmt_date(date)));
    }
    Some(v.to_string())
}

/// Current UTC time as `(YYYY-MM-DD, YYYY-MM-DDTHH:MM:SSZ, unix_seconds)`.
pub fn now_utc() -> (String, String, i64) {
    let now = chrono::Utc::now();
    (
        now.format("%Y-%m-%d").to_string(),
        now.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        now.timestamp(),
    )
}
