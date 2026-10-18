//! The KR regular sessions the price sections read (`completed_daily_series`'s
//! `session_bounds_ns("KR", day)`: the XKRX session table, the measured ad-hoc closures and the
//! cited special sessions).
//!
//! * **Trading day**, first answer that applies: an ad-hoc closure
//!   ([`stock_data::calendar::trading_days::kr_ad_hoc_closures`]) is closed; inside the XKRX
//!   holiday table the desk publishes (`<data>/observe/desk_sections.sqlite` observation
//!   `kr_calendar`, schema `xkrx_holidays.v1`, `OBSERVED` — the same `exchange_calendars` XKRX
//!   table the Python producer read) its verdict; inside the KOSPI lane's D1 days (the exchange's
//!   own record in the lake) whether the lane has a bar that day; else the weekday rule. The
//!   receipt's `calendar_source` names which of them the batch had.
//! * **Bounds**: 09:00–15:30 KST, or the cited special session's regular open and completion
//!   (`python/stockbot_io/normalize/kr_special_sessions.v1.json` — the CSAT days and the years'
//!   first sessions, cited and provisional rows alike, as `calendar_sessions._kr_stated_bounds`
//!   reads them; compiled in).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::OnceLock;

use chrono::{Datelike, NaiveDate, TimeZone, Weekday};
use chrono_tz::Asia::Seoul;
use serde_json::Value;

use crate::company_us::price::SessionCalendar;
use crate::time::{date_of, date32};

/// The cited special sessions (module doc).
const SPECIAL_SESSIONS: &str =
    include_str!("../../../../python/stockbot_io/normalize/kr_special_sessions.v1.json");

/// The regular open, local minutes (09:00).
pub const REGULAR_OPEN_MINUTE: u32 = 9 * 60;
/// The regular completion, local minutes (15:30 — the closing auction's print).
pub const REGULAR_CLOSE_MINUTE: u32 = 15 * 60 + 30;
/// The desk store file and the observation name of the XKRX table.
pub const DESK_STORE: &str = "desk_sections.sqlite";
/// The observation name.
pub const DESK_CALENDAR: &str = "kr_calendar";

/// The cited special sessions: the revision and each date's (regular open, completion) local
/// minutes.
type Special = (String, BTreeMap<NaiveDate, (u32, u32)>);

/// The cited special sessions ([`Special`]).
fn special() -> &'static Special {
    static SPECIAL: OnceLock<Special> = OnceLock::new();
    SPECIAL.get_or_init(|| {
        let Ok(doc) = serde_json::from_str::<Value>(SPECIAL_SESSIONS) else {
            return ("unreadable".to_string(), BTreeMap::new());
        };
        let revision = doc["revision"].as_str().unwrap_or("unknown").to_string();
        let mut out = BTreeMap::new();
        for block in ["sessions", "provisional"] {
            for (day, entry) in doc[block].as_object().into_iter().flatten() {
                let (Ok(date), Some(open), Some(done)) = (
                    NaiveDate::parse_from_str(day, "%Y-%m-%d"),
                    entry["hours"]["regular_open"].as_u64(),
                    entry["hours"]["session_complete"].as_u64(),
                ) else {
                    continue;
                };
                if let (Ok(open), Ok(done)) = (u32::try_from(open), u32::try_from(done))
                    && open < done
                {
                    out.insert(date, (open, done));
                }
            }
        }
        (revision, out)
    })
}

/// The desk's XKRX holiday table (`xkrx_holidays.v1`, `build_kr_calendar`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XkrxTable {
    /// The table's first session.
    pub first: NaiveDate,
    /// Its last session.
    pub last: NaiveDate,
    /// Weekdays without a session.
    pub closed_weekdays: BTreeSet<NaiveDate>,
    /// Weekend days with one.
    pub open_weekend_days: BTreeSet<NaiveDate>,
}

impl XkrxTable {
    /// The table of a stored `kr_calendar` payload (`OBSERVED` only).
    pub fn from_payload(payload: &Value) -> Option<XkrxTable> {
        if payload["schema"].as_str() != Some("xkrx_holidays.v1")
            || payload["status"].as_str() != Some("OBSERVED")
        {
            return None;
        }
        let date = |v: &Value| NaiveDate::parse_from_str(v.as_str()?, "%Y-%m-%d").ok();
        let listed = |key: &str| -> BTreeSet<NaiveDate> {
            payload[key]
                .as_array()
                .map(|days| days.iter().filter_map(date).collect())
                .unwrap_or_default()
        };
        Some(XkrxTable {
            first: date(&payload["first_session"])?,
            last: date(&payload["last_session"])?,
            closed_weekdays: listed("closed_weekdays"),
            open_weekend_days: listed("open_weekend_days"),
        })
    }

    /// The table's verdict on `date` (`None` outside its sessions).
    pub fn verdict(&self, date: NaiveDate) -> Option<bool> {
        if date < self.first || date > self.last {
            return None;
        }
        Some(if is_weekend(date) {
            self.open_weekend_days.contains(&date)
        } else {
            !self.closed_weekdays.contains(&date)
        })
    }
}

/// The desk store's XKRX table under `observe` (module doc); `None` when the store, the row or an
/// `OBSERVED` table is absent, or the store cannot be read (the next source answers).
pub fn read_desk_table(observe: &Path) -> Option<XkrxTable> {
    let path = observe.join(DESK_STORE);
    if !path.is_file() {
        return None;
    }
    let conn = rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    conn.busy_timeout(std::time::Duration::from_secs(5)).ok()?;
    let text: String = conn
        .query_row(
            "SELECT payload FROM observation WHERE name = ?1",
            [DESK_CALENDAR],
            |row| row.get(0),
        )
        .ok()?;
    XkrxTable::from_payload(&serde_json::from_str(&text).ok()?)
}

fn is_weekend(date: NaiveDate) -> bool {
    matches!(date.weekday(), Weekday::Sat | Weekday::Sun)
}

/// The KR calendar of a batch (module doc).
#[derive(Clone, Debug, Default)]
pub struct KrCalendar {
    /// The desk's XKRX table, when the batch found one.
    pub table: Option<XkrxTable>,
    /// The KOSPI lane's D1 days (`Date32`), the lake's own trading record.
    pub witness: BTreeSet<i32>,
    /// The lane's own bar days (`Date32`): a bar proves its day traded, so the KOSPI witness (a
    /// lake lane that can miss a day) never turns a bar into a closed-session exclusion — only the
    /// XKRX table can, as in the Python.
    pub own: BTreeSet<i32>,
    closures: BTreeSet<NaiveDate>,
}

impl KrCalendar {
    /// The calendar of `table` and the KOSPI lane's days `witness`.
    pub fn new(table: Option<XkrxTable>, witness: BTreeSet<i32>) -> KrCalendar {
        KrCalendar {
            table,
            witness,
            own: BTreeSet::new(),
            closures: stock_data::calendar::trading_days::kr_ad_hoc_closures().unwrap_or_default(),
        }
    }

    /// This calendar for a lane whose bars are on `days` (`Date32`).
    pub fn with_own(&self, days: impl IntoIterator<Item = i32>) -> KrCalendar {
        KrCalendar {
            own: days.into_iter().collect(),
            ..self.clone()
        }
    }

    fn witness_covers(&self, day: i32) -> bool {
        match (self.witness.first(), self.witness.last()) {
            (Some(first), Some(last)) => *first <= day && day <= *last,
            _ => false,
        }
    }

    /// The local minutes `(open, completion)` of a trading `date`.
    pub fn hours(date: NaiveDate) -> (u32, u32) {
        special()
            .1
            .get(&date)
            .copied()
            .unwrap_or((REGULAR_OPEN_MINUTE, REGULAR_CLOSE_MINUTE))
    }
}

impl SessionCalendar for KrCalendar {
    fn trading(&mut self, date: NaiveDate) -> bool {
        if self.closures.contains(&date) {
            return false;
        }
        if let Some(verdict) = self.table.as_ref().and_then(|t| t.verdict(date)) {
            return verdict;
        }
        let day = date32(date);
        if self.own.contains(&day) {
            return true;
        }
        if self.witness_covers(day) {
            return self.witness.contains(&day);
        }
        !is_weekend(date)
    }

    fn bounds(&mut self, day: i32) -> Option<(i64, i64)> {
        let date = date_of(day)?;
        if !self.trading(date) {
            return None;
        }
        let (open, close) = KrCalendar::hours(date);
        let at = |minute: u32| {
            Seoul
                .from_local_datetime(&date.and_hms_opt(minute / 60, minute % 60, 0)?)
                .earliest()?
                .timestamp_nanos_opt()
        };
        Some((at(open)?, at(close)?))
    }

    fn source(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(t) = &self.table {
            parts.push(format!("xkrx_holidays(desk:{}..{})", t.first, t.last));
        }
        if let (Some(first), Some(last)) = (self.witness.first(), self.witness.last()) {
            parts.push(format!(
                "lake_d1_kospi_sessions({}..{})",
                crate::time::date_label(*first),
                crate::time::date_label(*last)
            ));
        }
        parts.push("weekday_rule".to_string());
        parts.push("kr_ad_hoc_closures".to_string());
        parts.push(format!("kr_special_sessions:{}", special().0));
        parts.join("+")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> i32 {
        crate::time::parse_date(text).expect("day")
    }

    #[test]
    fn sources_answer_in_order_and_special_hours_apply() {
        let table = XkrxTable::from_payload(&serde_json::json!({
            "schema": "xkrx_holidays.v1", "status": "OBSERVED",
            "first_session": "2026-01-02", "last_session": "2026-12-30",
            "closed_weekdays": ["2026-09-24", "2026-09-25"], "open_weekend_days": [],
        }));
        let mut cal = KrCalendar::new(table, BTreeSet::new());
        let date = |t: &str| NaiveDate::parse_from_str(t, "%Y-%m-%d").expect("date");
        assert!(!cal.trading(date("2026-09-25")), "Chuseok in the table");
        assert!(!cal.trading(date("2026-06-03")), "an ad-hoc closure");
        assert!(cal.trading(date("2026-10-14")));
        let (open, close) = cal.bounds(day("2026-10-14")).expect("session");
        assert_eq!(
            crate::py_compat::isoformat_utc(open),
            "2026-10-14T00:00:00+00:00"
        );
        assert_eq!(
            crate::py_compat::isoformat_utc(close),
            "2026-10-14T06:30:00+00:00"
        );
        // The provisional CSAT day: 10:00–16:30.
        let (open, close) = cal.bounds(day("2026-11-19")).expect("csat");
        assert_eq!(
            crate::py_compat::isoformat_utc(open),
            "2026-11-19T01:00:00+00:00"
        );
        assert_eq!(
            crate::py_compat::isoformat_utc(close),
            "2026-11-19T07:30:00+00:00"
        );
        // Without the table, the KOSPI lane's days answer inside their span.
        let witness: BTreeSet<i32> = [day("2026-09-23"), day("2026-09-29")].into();
        let mut lake = KrCalendar::new(None, witness);
        assert!(!lake.trading(date("2026-09-25")));
        assert!(
            lake.trading(date("2026-10-05")),
            "after the lane: the weekday rule"
        );
        assert!(
            lake.source()
                .starts_with("lake_d1_kospi_sessions(2026-09-23..2026-09-29)")
        );
        assert!(lake.source().is_ascii());
    }
}
