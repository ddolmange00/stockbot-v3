//! Typed digest of `data/observe/surface_snapshot.json` (`surface_snapshot.v1`).
//!
//! The file is the Python runner's one export (measured 87–135 MB). It is
//! never materialised as a `serde_json::Value`: the top level is walked key by
//! key, every section keeps only the handful of fields a §14 read model
//! projects, and everything else is skipped with [`IgnoredAny`] — which still
//! validates the JSON, so a truncated file is refused, not half-read.
//!
//! What each section keeps:
//!
//! * every object section — its `error`, `blank_reason`, `error_code` and an
//!   `errors[]` summary (count of object rows + the first one's
//!   `symbol`/`code`/`detail`). `section_health` names BROKEN sections only at
//!   the end of the file, so the heads of all of them are kept
//!   (`derive_alerts` reads the head of every BROKEN one).
//! * `system` — `kill_switch_*`, `entry_pause*`, `mode`, `env`, `order_capability`.
//! * `section_health` — every entry.
//! * `producer_roots` — `state_layer_anomaly`, `state_dir_resolved`.
//! * `kr_index_live` — the `index` and `kosdaq` blocks.
//! * `kr_night_live` — `night_futures`, `index_perp`, `fear_greed`, `usdkrw`,
//!   `usdkrw_blank_reason`, its five time keys and `source`.
//! * `us_market` — `index_live`, `futures_live`, `quotes` and its timestamps.
//! * `kr_earnings.rows[].basis`, `benchmark_race.series[].{basis,name,key}`,
//!   `watchlist.rows[].current_price_stale` — the three inputs of
//!   `surface_reader._fallbacks_in_use`.
//!
//! Duplicate keys keep the last value, as Python's `json.loads` does.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

/// The digest of one surface export.
#[derive(Debug, Default)]
pub struct SurfaceDigest {
    /// Whether the document is a JSON object at all.
    pub is_object: bool,
    /// Top-level `schema_version`, as written.
    pub schema_version: Option<Value>,
    /// Top-level `generated_at_utc`, as written.
    pub generated_at_utc: Option<Value>,
    /// Every other top-level key.
    pub sections: BTreeMap<String, Section>,
}

impl SurfaceDigest {
    /// Python `snapshot.get(name)` narrowed to a dict (`section if isinstance(section, dict) else {}`).
    pub fn section(&self, name: &str) -> Option<&Section> {
        self.sections.get(name).filter(|section| section.is_object)
    }

    /// `snapshot.get(section).get(key)` with both levels narrowed to dicts.
    pub fn field(&self, section: &str, key: &str) -> Option<&Value> {
        self.section(section)?.fields.get(key)
    }
}

/// What one top-level section keeps.
#[derive(Debug, Default, Clone)]
pub struct Section {
    /// Whether the section is a JSON object (`isinstance(section, dict)`).
    pub is_object: bool,
    /// `section.get("error")`.
    pub error: Option<Value>,
    /// `section.get("blank_reason")`.
    pub blank_reason: Option<Value>,
    /// `section.get("error_code")`.
    pub error_code: Option<Value>,
    /// `section.get("errors")` as `derive_alerts` reads it.
    pub errors: ErrorsSummary,
    /// The section-specific fields listed in the module documentation.
    pub fields: BTreeMap<String, Value>,
    /// The section-specific row summary, when the section has one.
    pub rows: RowsDigest,
}

/// `[row for row in (section.get("errors") or []) if isinstance(row, dict)]`,
/// reduced to what `derive_alerts` prints: how many, and the first one.
#[derive(Debug, Default, Clone)]
pub struct ErrorsSummary {
    /// Object rows in the list (0 when absent or not a list).
    pub object_rows: usize,
    /// The first object row's `symbol`, `code`, `detail`.
    pub first: Option<ErrorHead>,
}

/// The three fields of an error row that reach an alert detail.
#[derive(Debug, Default, Clone)]
pub struct ErrorHead {
    /// `row.get("symbol")`.
    pub symbol: Option<Value>,
    /// `row.get("code")`.
    pub code: Option<Value>,
    /// `row.get("detail")`.
    pub detail: Option<Value>,
}

/// Section-specific row summaries (`_fallbacks_in_use`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum RowsDigest {
    /// The section has no row summary, or the list was absent / not a list.
    #[default]
    None,
    /// `kr_earnings.rows`: object rows whose `basis` is not `"statutory"`.
    EstimatedEarnings(usize),
    /// `benchmark_race.series`: `str(name or key or "")` of every object
    /// series whose `basis` is `"US_CLOSE_USD_UNCONVERTED"`, empty names included.
    UnconvertedSeries(Vec<String>),
    /// `watchlist.rows`: object rows whose `current_price_stale` is truthy.
    StalePrices(usize),
}

/// Which fields a section keeps.
struct Spec {
    /// Every key goes to `fields` (`section_health`).
    all_fields: bool,
    fields: &'static [&'static str],
    rows: Option<(&'static str, RowKind)>,
}

#[derive(Clone, Copy)]
enum RowKind {
    Earnings,
    Series,
    Watchlist,
}

fn spec(name: &str) -> Spec {
    let (fields, rows): (&'static [&'static str], _) = match name {
        "system" => (
            &[
                "kill_switch_active",
                "kill_switch_reason",
                "entry_paused",
                "entry_pause_reason",
                "mode",
                "env",
                "order_capability",
            ],
            None,
        ),
        "producer_roots" => (&["state_layer_anomaly", "state_dir_resolved"], None),
        "kr_index_live" => (&["index", "kosdaq"], None),
        "kr_night_live" => (
            &[
                "night_futures",
                "index_perp",
                "fear_greed",
                "usdkrw",
                "usdkrw_blank_reason",
                "market_data_at_utc",
                "observed_at_utc",
                "fetched_at_utc",
                "as_of",
                "asof",
                "source",
            ],
            None,
        ),
        "us_market" => (
            &[
                "index_live",
                "futures_live",
                "quotes",
                "market_data_at_utc",
                "observed_at_utc",
                "fetched_at_utc",
                "as_of",
                "asof",
            ],
            None,
        ),
        "kr_earnings" => (&[], Some(("rows", RowKind::Earnings))),
        "benchmark_race" => (&[], Some(("series", RowKind::Series))),
        "watchlist" => (&[], Some(("rows", RowKind::Watchlist))),
        _ => (&[], None),
    };
    Spec {
        all_fields: name == "section_health",
        fields,
        rows,
    }
}

impl<'de> Deserialize<'de> for SurfaceDigest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(TopVisitor)
    }
}

/// Implements every non-map `visit_*` of a visitor as "consume, then `$other`".
macro_rules! non_map_values {
    ($other:expr) => {
        fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
            Ok($other)
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
            Ok($other)
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
            Ok($other)
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
            Ok($other)
        }
        fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
            Ok($other)
        }
        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok($other)
        }
        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok($other)
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok($other)
        }
    };
}

/// A map key as an owned `String` (escaped keys included).
struct Key(String);

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Key)
    }
}

struct TopVisitor;

impl<'de> Visitor<'de> for TopVisitor {
    type Value = SurfaceDigest;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON document")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<SurfaceDigest, A::Error> {
        let mut digest = SurfaceDigest {
            is_object: true,
            ..SurfaceDigest::default()
        };
        while let Some(Key(key)) = map.next_key()? {
            match key.as_str() {
                "schema_version" => digest.schema_version = Some(map.next_value()?),
                "generated_at_utc" => digest.generated_at_utc = Some(map.next_value()?),
                _ => {
                    let section = map.next_value_seed(SectionSeed(spec(&key)))?;
                    digest.sections.insert(key, section);
                }
            }
        }
        Ok(digest)
    }

    non_map_values!(SurfaceDigest::default());
}

struct SectionSeed(Spec);

impl<'de> DeserializeSeed<'de> for SectionSeed {
    type Value = Section;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Section, D::Error> {
        deserializer.deserialize_any(SectionVisitor(self.0))
    }
}

struct SectionVisitor(Spec);

impl<'de> Visitor<'de> for SectionVisitor {
    type Value = Section;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a surface section")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Section, A::Error> {
        let spec = self.0;
        let mut section = Section {
            is_object: true,
            ..Section::default()
        };
        while let Some(Key(key)) = map.next_key()? {
            if spec.all_fields {
                let value = map.next_value()?;
                section.fields.insert(key, value);
                continue;
            }
            match key.as_str() {
                "error" => section.error = Some(map.next_value()?),
                "blank_reason" => section.blank_reason = Some(map.next_value()?),
                "error_code" => section.error_code = Some(map.next_value()?),
                "errors" => section.errors = map.next_value_seed(ErrorsSeed)?,
                other if spec.fields.contains(&other) => {
                    let value = map.next_value()?;
                    section.fields.insert(key, value);
                }
                other => match spec.rows {
                    Some((field, kind)) if field == other => {
                        section.rows = map.next_value_seed(RowsSeed(kind))?;
                    }
                    _ => {
                        map.next_value::<IgnoredAny>()?;
                    }
                },
            }
        }
        Ok(section)
    }

    non_map_values!(Section::default());
}

/// Keeps the listed fields of one object; `None` for a non-object element.
struct PickSeed(&'static [&'static str]);

impl<'de> DeserializeSeed<'de> for PickSeed {
    type Value = Option<BTreeMap<&'static str, Value>>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(PickVisitor(self.0))
    }
}

struct PickVisitor(&'static [&'static str]);

impl<'de> Visitor<'de> for PickVisitor {
    type Value = Option<BTreeMap<&'static str, Value>>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a row")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut picked = BTreeMap::new();
        while let Some(Key(key)) = map.next_key()? {
            match self.0.iter().find(|wanted| **wanted == key) {
                Some(wanted) => {
                    picked.insert(*wanted, map.next_value()?);
                }
                None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(Some(picked))
    }

    non_map_values!(None);
}

struct ErrorsSeed;

impl<'de> DeserializeSeed<'de> for ErrorsSeed {
    type Value = ErrorsSummary;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<ErrorsSummary, D::Error> {
        deserializer.deserialize_any(ErrorsVisitor)
    }
}

struct ErrorsVisitor;

impl<'de> Visitor<'de> for ErrorsVisitor {
    type Value = ErrorsSummary;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an errors list")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<ErrorsSummary, A::Error> {
        let mut summary = ErrorsSummary::default();
        while let Some(row) = seq.next_element_seed(PickSeed(&["symbol", "code", "detail"]))? {
            let Some(mut row) = row else { continue };
            if summary.first.is_none() {
                summary.first = Some(ErrorHead {
                    symbol: row.remove("symbol"),
                    code: row.remove("code"),
                    detail: row.remove("detail"),
                });
            }
            summary.object_rows += 1;
        }
        Ok(summary)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<ErrorsSummary, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(ErrorsSummary::default())
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<ErrorsSummary, E> {
        Ok(ErrorsSummary::default())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<ErrorsSummary, E> {
        Ok(ErrorsSummary::default())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<ErrorsSummary, E> {
        Ok(ErrorsSummary::default())
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<ErrorsSummary, E> {
        Ok(ErrorsSummary::default())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<ErrorsSummary, E> {
        Ok(ErrorsSummary::default())
    }
    fn visit_unit<E: de::Error>(self) -> Result<ErrorsSummary, E> {
        Ok(ErrorsSummary::default())
    }
    fn visit_none<E: de::Error>(self) -> Result<ErrorsSummary, E> {
        Ok(ErrorsSummary::default())
    }
}

struct RowsSeed(RowKind);

impl<'de> DeserializeSeed<'de> for RowsSeed {
    type Value = RowsDigest;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<RowsDigest, D::Error> {
        deserializer.deserialize_any(RowsVisitor(self.0))
    }
}

struct RowsVisitor(RowKind);

impl<'de> Visitor<'de> for RowsVisitor {
    type Value = RowsDigest;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a row list")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<RowsDigest, A::Error> {
        use super::py::{or, py_str, truthy, truthy_opt};
        match self.0 {
            RowKind::Earnings => {
                let mut estimated = 0;
                while let Some(row) = seq.next_element_seed(PickSeed(&["basis"]))? {
                    if let Some(row) = row
                        && row.get("basis").and_then(Value::as_str) != Some("statutory")
                    {
                        estimated += 1;
                    }
                }
                Ok(RowsDigest::EstimatedEarnings(estimated))
            }
            RowKind::Series => {
                let mut names = Vec::new();
                while let Some(row) = seq.next_element_seed(PickSeed(&["basis", "name", "key"]))? {
                    let Some(row) = row else { continue };
                    if row.get("basis").and_then(Value::as_str) != Some("US_CLOSE_USD_UNCONVERTED")
                    {
                        continue;
                    }
                    // str(series.get("name") or series.get("key") or "")
                    names.push(match or(row.get("name"), row.get("key")) {
                        Some(value) if truthy(value) => py_str(value),
                        _ => String::new(),
                    });
                }
                Ok(RowsDigest::UnconvertedSeries(names))
            }
            RowKind::Watchlist => {
                let mut stale = 0;
                while let Some(row) = seq.next_element_seed(PickSeed(&["current_price_stale"]))? {
                    if row.is_some_and(|row| truthy_opt(row.get("current_price_stale"))) {
                        stale += 1;
                    }
                }
                Ok(RowsDigest::StalePrices(stale))
            }
        }
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RowsDigest, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(RowsDigest::None)
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<RowsDigest, E> {
        Ok(RowsDigest::None)
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<RowsDigest, E> {
        Ok(RowsDigest::None)
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<RowsDigest, E> {
        Ok(RowsDigest::None)
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<RowsDigest, E> {
        Ok(RowsDigest::None)
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<RowsDigest, E> {
        Ok(RowsDigest::None)
    }
    fn visit_unit<E: de::Error>(self) -> Result<RowsDigest, E> {
        Ok(RowsDigest::None)
    }
    fn visit_none<E: de::Error>(self) -> Result<RowsDigest, E> {
        Ok(RowsDigest::None)
    }
}

/// Parses one export. A document that is not JSON is an error; a JSON value
/// that is not an object is a digest with `is_object == false`.
pub fn parse(bytes: &[u8]) -> Result<SurfaceDigest, String> {
    serde_json::from_slice(bytes).map_err(|error| error.to_string())
}

/// Parses a document keeping only the listed top-level keys (the rest is
/// validated and skipped). `None` when the document is not an object.
pub fn parse_picked(
    bytes: &[u8],
    keys: &'static [&'static str],
) -> Result<Option<BTreeMap<&'static str, Value>>, String> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let picked = PickSeed(keys)
        .deserialize(&mut deserializer)
        .map_err(|error| error.to_string())?;
    deserializer.end().map_err(|error| error.to_string())?;
    Ok(picked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_projected_fields() {
        let document = br#"{
            "schema_version": "surface_snapshot.v1",
            "generated_at_utc": "2026-09-23T03:00:00+00:00",
            "system": {"mode": "shadow", "loops": {"observe": {"alive": true}},
                       "order_capability": {"status": "DISABLED", "reason": "SHADOW_READ_ONLY"}},
            "auto": {"details": {"a": [1, 2, 3]}, "error": null},
            "candidate_transition_events": [1, 2, {"x": 1}],
            "instrument_workspaces": {"errors": [{"symbol": "005930", "detail": "bad", "big": [1]}, "text", {"code": "X"}]},
            "kr_earnings": {"rows": [{"basis": "statutory"}, {"basis": "pattern"}, {}, 7]},
            "benchmark_race": {"series": [{"basis": "US_CLOSE_USD_UNCONVERTED", "name": "S&P"},
                                          {"basis": "US_CLOSE_USD_UNCONVERTED", "key": ""}]},
            "watchlist": {"rows": [{"current_price_stale": true}, {"current_price_stale": 0}]},
            "section_health": {"system": "LIVE", "error": "BROKEN"},
            "producer_roots": {"state_layer_anomaly": null, "cwd": "x"}
        }"#;
        let digest = parse(document).unwrap();
        assert!(digest.is_object);
        assert_eq!(
            digest.field("system", "mode"),
            Some(&Value::String("shadow".into()))
        );
        assert!(digest.field("system", "loops").is_none());
        assert!(digest.section("auto").unwrap().fields.is_empty());
        assert!(!digest.sections["candidate_transition_events"].is_object);
        let errors = &digest.section("instrument_workspaces").unwrap().errors;
        assert_eq!(errors.object_rows, 2);
        assert_eq!(
            errors.first.as_ref().unwrap().detail,
            Some(Value::String("bad".into()))
        );
        assert_eq!(
            digest.section("kr_earnings").unwrap().rows,
            RowsDigest::EstimatedEarnings(2)
        );
        assert_eq!(
            digest.section("benchmark_race").unwrap().rows,
            RowsDigest::UnconvertedSeries(vec!["S&P".into(), String::new()])
        );
        assert_eq!(
            digest.section("watchlist").unwrap().rows,
            RowsDigest::StalePrices(1)
        );
        // section_health keeps every key, including one that is named like a head field.
        assert_eq!(digest.section("section_health").unwrap().fields.len(), 2);
    }

    #[test]
    fn non_object_documents_and_truncation() {
        assert!(!parse(b"[1, 2]").unwrap().is_object);
        assert!(!parse(b"null").unwrap().is_object);
        assert!(parse(br#"{"system": {"mode": "shadow"}"#).is_err());
        assert!(parse(b"").is_err());
        // Duplicate keys: the last value wins, as in Python.
        let digest = parse(br#"{"system": {"mode": "a", "mode": "b"}}"#).unwrap();
        assert_eq!(
            digest.field("system", "mode"),
            Some(&Value::String("b".into()))
        );
    }
}
