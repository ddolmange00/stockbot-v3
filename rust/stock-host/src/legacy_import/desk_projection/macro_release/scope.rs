//! The macro ledger's release scope — which folded rows are release events. The Rust half of
//! `stockbot/shared/contracts/macro_release_scope.py`.
//!
//! One definition, two languages: the Python module states the measurements and why each rule
//! exists; this module carries the same reason codes, exact-title table, release clock and
//! retired schedule sources, and both sides test their constants and their classifier against one
//! case table, `tests/fixtures/macro_release_scope/cases.json`.
//!
//! Two leaks put rows into `macro_releases.sqlite3` that are not the release their `kind` names
//! (read-only, 2026-11-01): the BLS ICS classifier matched the substring "employment situation",
//! so the annual "Employment Situation of Veterans" (10:00 ET) became NFP (`US:BLS:NFP:2025-03-20`,
//! `US:BLS:NFP:2026-04-28`, each with the then-current NFP change as its actual); and the retired
//! FairEconomy weekly export (stopped 2026-10-18) minted a standalone US event whenever no official
//! row matched — the ADP release (08:15 ET) as `US:FAIRECONOMY_WEEKLY_EXPORT:NFP:2026-09-02`. The
//! snapshots stay as they are; a reader leaves such a row out after its fold, with a reason:
//!
//! | code | row |
//! |---|---|
//! | [`EXCLUDED_RETIRED_SCHEDULE`] | US/USD, scheduled by a [`RETIRED_US_SCHEDULE_SOURCES`] source — the official schedules (BLS · BEA · Census · Fed) own which US releases exist; that export's foreign rows have no official counterpart and stay |
//! | [`EXCLUDED_BLS_TITLE`] | BLS, carrying its ICS title (`source_title`), whose exact-title kind ([`bls_release_kind`]) is not its kind |
//! | [`EXCLUDED_BLS_CLOCK`] | BLS, no stored title, NFP/CPI/PPI scheduled off [`BLS_RELEASE_CLOCK_ET`] in America/New_York — the measured fallback for rows written before the parser kept the title (69 of 69 tracked titles are at 08:30 ET; both misfiled rows at 10:00) |
//!
//! The origin of a row is its id first (`<COUNTRY>:<SOURCE>:<KIND>:<DATE>`, minted once by the
//! collector that scheduled it); `schedule_source` is a folded field and the brief's calendar rows
//! do not repeat it. The consensus the export joined to an official event lives in that event's own
//! snapshots (`consensus_source`), so leaving the standalone rows out does not touch the join.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};
use stock_data::calendar::{local_minute, market_tz};
use stock_domain::market::MarketId;

use crate::legacy_import::desk_projection::pyv::{aware_instant, str_or_empty};
use crate::legacy_import::py::{py_str, truthy};

/// `RELEASE_SCOPE_VERSION`.
pub const RELEASE_SCOPE_VERSION: &str = "macro-release-scope.v1";
/// `BLS_RELEASE_TITLE_KINDS`: the BLS ICS title (normalized) of each tracked release, exact only.
pub const BLS_RELEASE_TITLE_KINDS: [(&str, &str); 3] = [
    ("employment situation", "NFP"),
    ("consumer price index", "CPI"),
    ("producer price index", "PPI"),
];
/// `BLS_RELEASE_CLOCK_ET`: (hour, minute) in America/New_York of the tracked BLS releases.
pub const BLS_RELEASE_CLOCK_ET: (u8, u8) = (8, 30);
/// `RETIRED_US_SCHEDULE_SOURCES`.
pub const RETIRED_US_SCHEDULE_SOURCES: [&str; 1] = ["FAIRECONOMY_WEEKLY_EXPORT"];
/// `EXCLUDED_RETIRED_SCHEDULE`.
pub const EXCLUDED_RETIRED_SCHEDULE: &str = "RETIRED_SUPPLEMENTAL_SCHEDULE";
/// `EXCLUDED_BLS_TITLE`.
pub const EXCLUDED_BLS_TITLE: &str = "BLS_TITLE_NOT_THIS_RELEASE";
/// `EXCLUDED_BLS_CLOCK`.
pub const EXCLUDED_BLS_CLOCK: &str = "BLS_UNTITLED_OFF_RELEASE_CLOCK";
/// The month names of the one accepted variation, a reference-period suffix.
const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// `normalized_title`: lower case, whitespace runs as one space, no outer whitespace.
pub fn normalized_title(title: &str) -> String {
    title
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The title without a trailing ` for <month> <YYYY>` (`_REFERENCE_PERIOD_SUFFIX`): it names the
/// data month, never another release.
fn without_reference_period(title: &str) -> &str {
    let Some((head, year)) = title.rsplit_once(' ') else {
        return title;
    };
    if year.len() != 4 || !year.bytes().all(|byte| byte.is_ascii_digit()) {
        return title;
    }
    let Some((head, month)) = head.rsplit_once(' ') else {
        return title;
    };
    if !MONTHS.contains(&month) {
        return title;
    }
    head.strip_suffix(" for").unwrap_or(title)
}

/// `bls_release_kind`: the kind of a BLS ICS title, `None` when it is not a tracked release.
pub fn bls_release_kind(title: &str) -> Option<&'static str> {
    let normalized = normalized_title(title);
    let base = without_reference_period(&normalized);
    BLS_RELEASE_TITLE_KINDS
        .iter()
        .find(|(exact, _)| *exact == base)
        .map(|(_, kind)| *kind)
}

/// `_origin`: `(country, schedule source, kind)`, upper case — the id first (module doc).
fn origin(row: &Map<String, Value>) -> (String, String, String) {
    let id = str_or_empty(row.get("event_id"));
    let parts: Vec<&str> = id.split(':').collect();
    let (country, source, id_kind) =
        if parts.len() >= 4 && parts[..3].iter().all(|part| !part.is_empty()) {
            (
                parts[0].to_owned(),
                parts[1].to_owned(),
                parts[2].to_owned(),
            )
        } else {
            let country = match row.get("country") {
                Some(value) if truthy(value) => py_str(value),
                _ => "US".to_owned(),
            };
            (
                country,
                str_or_empty(row.get("schedule_source")),
                String::new(),
            )
        };
    let kind = [row.get("kind"), row.get("name")]
        .into_iter()
        .flatten()
        .find(|value| truthy(value))
        .map_or(id_kind, py_str);
    let upper = |text: String| text.trim().to_uppercase();
    (upper(country), upper(source), upper(kind))
}

/// `release_scope_exclusion`: why this folded ledger row (or a calendar row projected from it) is
/// not a release event; `None` = a release event, or nothing here can tell otherwise.
pub fn release_scope_exclusion(row: &Map<String, Value>) -> Option<&'static str> {
    let (country, source, kind) = origin(row);
    if matches!(country.as_str(), "US" | "USD")
        && RETIRED_US_SCHEDULE_SOURCES.contains(&source.as_str())
    {
        return Some(EXCLUDED_RETIRED_SCHEDULE);
    }
    if source != "BLS" {
        return None;
    }
    if let Some(title) = row.get("source_title").filter(|title| !title.is_null()) {
        let named = bls_release_kind(&str_or_empty(Some(title)));
        return (named != Some(kind.as_str())).then_some(EXCLUDED_BLS_TITLE);
    }
    if !BLS_RELEASE_TITLE_KINDS
        .iter()
        .any(|(_, tracked)| *tracked == kind)
    {
        return None;
    }
    let scheduled = aware_instant(row.get("scheduled_at_utc").filter(|value| truthy(value)))?;
    let local = local_minute(scheduled.checked_mul(1_000)?, market_tz(MarketId::Us));
    ((local.hour(), local.minute()) != BLS_RELEASE_CLOCK_ET).then_some(EXCLUDED_BLS_CLOCK)
}

/// The rows a read left out, by reason (`empty_exclusions` / `add_exclusion`): each event counted
/// once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exclusions {
    event_ids: BTreeMap<&'static str, BTreeSet<String>>,
}

impl Exclusions {
    /// `add_exclusion`.
    pub fn add(&mut self, reason: &'static str, event_id: String) {
        self.event_ids.entry(reason).or_default().insert(event_id);
    }

    /// Another read's exclusions folded in (an event in both counts once).
    pub fn extend(&mut self, other: Exclusions) {
        for (reason, ids) in other.event_ids {
            self.event_ids.entry(reason).or_default().extend(ids);
        }
    }

    /// Nothing was left out.
    pub fn is_empty(&self) -> bool {
        self.event_ids.is_empty()
    }

    /// `{policy_version, counts, event_ids}` — the Python reader's shape.
    pub fn to_value(&self) -> Value {
        let counts: Map<String, Value> = self
            .event_ids
            .iter()
            .map(|(reason, ids)| ((*reason).to_owned(), json!(ids.len())))
            .collect();
        let event_ids: Map<String, Value> = self
            .event_ids
            .iter()
            .map(|(reason, ids)| ((*reason).to_owned(), json!(ids)))
            .collect();
        json!({
            "policy_version": RELEASE_SCOPE_VERSION,
            "counts": counts,
            "event_ids": event_ids,
        })
    }
}

/// A read's release events, in order, and the rows the release scope left out.
pub type Scoped = (Vec<Map<String, Value>>, Exclusions);

/// The release events of `rows`, in order, and the rest by reason.
pub fn split(rows: Vec<Map<String, Value>>) -> Scoped {
    let mut excluded = Exclusions::default();
    let kept = rows
        .into_iter()
        .filter(|row| match release_scope_exclusion(row) {
            Some(reason) => {
                excluded.add(reason, str_or_empty(row.get("event_id")));
                false
            }
            None => true,
        })
        .collect();
    (kept, excluded)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The case table both languages test against (module doc).
    const CASES: &str = include_str!("../../../../tests/fixtures/macro_release_scope/cases.json");

    fn cases() -> Value {
        serde_json::from_str(CASES).expect("the shared case table")
    }

    #[test]
    fn the_constants_are_the_shared_definition() {
        let definition = &cases()["definition"];
        assert_eq!(definition["policy_version"], RELEASE_SCOPE_VERSION);
        let titles: Map<String, Value> = BLS_RELEASE_TITLE_KINDS
            .iter()
            .map(|(title, kind)| ((*title).to_owned(), json!(kind)))
            .collect();
        assert_eq!(definition["bls_release_title_kinds"], Value::Object(titles));
        let (hour, minute) = BLS_RELEASE_CLOCK_ET;
        assert_eq!(
            definition["bls_release_clock_et"],
            format!("{hour:02}:{minute:02}")
        );
        assert_eq!(
            definition["retired_us_schedule_sources"],
            json!(RETIRED_US_SCHEDULE_SOURCES)
        );
        assert_eq!(
            definition["reasons"],
            json!({
                "retired_schedule": EXCLUDED_RETIRED_SCHEDULE,
                "bls_title": EXCLUDED_BLS_TITLE,
                "bls_clock": EXCLUDED_BLS_CLOCK,
            })
        );
    }

    #[test]
    fn the_titles_of_the_shared_table() {
        let cases = cases();
        let titles = cases["titles"].as_array().expect("titles");
        assert!(!titles.is_empty());
        for case in titles {
            let title = case["title"].as_str().expect("a title");
            assert_eq!(
                bls_release_kind(title),
                case["kind"].as_str(),
                "title {title:?}"
            );
        }
    }

    #[test]
    fn the_rows_of_the_shared_table() {
        let cases = cases();
        let rows = cases["rows"].as_array().expect("rows");
        assert!(!rows.is_empty());
        for case in rows {
            let row = case["row"].as_object().expect("a row");
            assert_eq!(
                release_scope_exclusion(row),
                case["reason"].as_str(),
                "{}",
                case["case"]
            );
        }
    }

    /// Each event is counted once per reason, also across two reads; the shape is the Python one.
    #[test]
    fn exclusions_count_each_event_once_and_keep_the_order_of_the_rest() {
        let cases = cases();
        let rows: Vec<Map<String, Value>> = cases["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|case| case["row"].as_object().expect("a row").clone())
            .collect();
        let (kept, mut excluded) = split(rows.clone());
        let expected_kept: Vec<&Map<String, Value>> = rows
            .iter()
            .filter(|row| release_scope_exclusion(row).is_none())
            .collect();
        assert_eq!(kept.iter().collect::<Vec<_>>(), expected_kept);
        let (_, again) = split(rows);
        excluded.extend(again);
        assert_eq!(
            excluded.to_value(),
            json!({
                "policy_version": "macro-release-scope.v1",
                "counts": {
                    "BLS_TITLE_NOT_THIS_RELEASE": 3,
                    "BLS_UNTITLED_OFF_RELEASE_CLOCK": 3,
                    "RETIRED_SUPPLEMENTAL_SCHEDULE": 4,
                },
                "event_ids": {
                    "BLS_TITLE_NOT_THIS_RELEASE": [
                        "US:BLS:CPI:2026-09-11", "US:BLS:NFP:2027-03-19", "US:BLS:PPI:2026-09-10",
                    ],
                    "BLS_UNTITLED_OFF_RELEASE_CLOCK": [
                        "US:BLS:NFP:2025-03-20", "US:BLS:NFP:2026-04-28", "basis",
                    ],
                    "RETIRED_SUPPLEMENTAL_SCHEDULE": [
                        "US:FAIRECONOMY_WEEKLY_EXPORT:CORE_CPI:2026-10-14",
                        "US:FAIRECONOMY_WEEKLY_EXPORT:NFP:2026-09-02",
                        "USD:FAIRECONOMY_WEEKLY_EXPORT:PPI:2026-07-23", "legacy-1",
                    ],
                },
            })
        );
        assert!(Exclusions::default().is_empty());
    }
}
