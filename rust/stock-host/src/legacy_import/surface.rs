//! Typed digest of `data/observe/surface_snapshot.json` (`surface_snapshot.v1`).
//!
//! The file is the Python producer's one export (measured 87–150 MB). The
//! importer reads it whole and closes it before [`parse`] runs over the bytes
//! (a handle held through the parse blocks the producer's replace on Windows —
//! plan/UI.md §15 D11 correction). It is never materialised as a
//! `serde_json::Value`: the top level is walked key by key, every section
//! keeps only what a §14/§15 read model projects, and everything else is
//! skipped with [`IgnoredAny`] — which still validates the JSON, so a
//! truncated file is refused, not half-read. The large lists are read by
//! visitors that count or reduce each element as it passes.
//!
//! What each section keeps:
//!
//! * every object section — its `error`, `blank_reason`, `error_code`,
//!   `status`, `health`, `as_of` and an `errors[]` summary (count of object
//!   rows + the first one's `symbol`/`code`/`detail`). `section_health` names
//!   BROKEN sections only at the end of the file, so the heads of all of them
//!   are kept (`derive_alerts` reads the head of every BROKEN one).
//! * whole (small, read by a §15 model as-is): `section_health`,
//!   `briefing_session`, `open_gap_forecast`, `interpretation`, `market_flows`,
//!   `market_flow_analysis`, `kr_macro_calendar`, `kr_market_news`,
//!   `macro_release_analysis`, `intake_funnel`, `sector_rs`, `sector_flow`,
//!   `public_figure_posts`, `watchlist_disclosures`.
//! * `system` — `kill_switch_*`, `entry_pause*`, `mode`, `env`, `order_capability`.
//! * `producer_roots` — `state_layer_anomaly`, `state_dir_resolved`.
//! * `kr_index_live` — the `index` and `kosdaq` blocks.
//! * `kr_night_live` — `night_futures`, `index_perp`, `fear_greed`, `usdkrw`,
//!   `usdkrw_blank_reason`, `tokenized`, `gdr`, its five time keys and `source`.
//! * `us_market` — `index_live`, `futures_live`, `quotes`, `sectors`,
//!   `sectors_live`, `econ_calendar`, `earnings`, `news`, `kst_date` and its
//!   timestamps.
//! * `kr_earnings.by_symbol` (the calendar columns per symbol) with the non-statutory count,
//!   `benchmark_race.series[].{basis,name,key}`,
//!   `watchlist.rows[].current_price_stale` — the three inputs of
//!   `surface_reader._fallbacks_in_use` (the watchlist rows are also kept,
//!   reduced to [`WATCHLIST_ROW_KEYS`], for `ui.watchlist.v1`).
//! * `watchlist_news` — its rows whole (≈120 KB) and its head, for
//!   `ui.watchlist.v1`.
//! * `tokenized_markets.rows` — only KR-underlying and backed-spot rows, with
//!   the total count; `external_position_consensus.rows` without
//!   `top_positions`/`recent_trades`, and the symbol lists as counts;
//!   `external_context_features.rows` reduced to the score columns;
//!   `candidates.items` reduced to the row columns, with the scan head;
//!   `auto.lanes` as per-lane item counts (the 13 MB `details` is skipped);
//!   `positions.rows` as a count of object rows; `market_briefs.kinds` as
//!   per-kind item counts and last-success stamps (the brief bodies are
//!   skipped); `stock_ownership_radar.rows` as a filing-date histogram plus the
//!   events of the latest filing date (dates normalized by the producers'
//!   `YYYYMMDD`/`YYYY-MM-DD` rule; an event with another spelling is counted
//!   in `events` but under no date).
//!
//! Duplicate keys keep the last value, as Python's `json.loads` does.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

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

    /// `snapshot.get(section).get(key)` with both levels narrowed to dicts,
    /// for the section-specific fields.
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
    /// `section.get("status")`.
    pub status: Option<Value>,
    /// `section.get("health")` (the export envelope's `_section_health`).
    pub health: Option<Value>,
    /// `section.get("as_of")` (the export envelope's `_section_as_of`).
    pub as_of: Option<Value>,
    /// `section.get("errors")` as `derive_alerts` reads it.
    pub errors: ErrorsSummary,
    /// The section-specific fields listed in the module documentation.
    pub fields: BTreeMap<String, Value>,
    /// Element counts of the counted lists (`registered_symbols`, `rows`, …).
    pub counts: BTreeMap<String, usize>,
    /// The section-specific row summary, when the section has one.
    pub rows: RowsDigest,
    /// `stock_ownership_radar` only.
    pub ownership: Option<OwnershipDigest>,
}

impl Section {
    /// A head field (`error`, `blank_reason`, `error_code`, `status`,
    /// `health`, `as_of`) or a kept field.
    pub fn get(&self, key: &str) -> Option<&Value> {
        let head = match key {
            "error" => self.error.as_ref(),
            "blank_reason" => self.blank_reason.as_ref(),
            "error_code" => self.error_code.as_ref(),
            "status" => self.status.as_ref(),
            "health" => self.health.as_ref(),
            "as_of" => self.as_of.as_ref(),
            _ => None,
        };
        head.or_else(|| self.fields.get(key))
    }

    fn capture_head(&mut self, key: &str, value: &Value) {
        let slot = match key {
            "error" => &mut self.error,
            "blank_reason" => &mut self.blank_reason,
            "error_code" => &mut self.error_code,
            "status" => &mut self.status,
            "health" => &mut self.health,
            "as_of" => &mut self.as_of,
            _ => return,
        };
        *slot = Some(value.clone());
    }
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

impl ErrorsSummary {
    fn of_value(value: &Value) -> ErrorsSummary {
        let mut summary = ErrorsSummary::default();
        for row in value.as_array().into_iter().flatten() {
            let Some(row) = row.as_object() else { continue };
            if summary.first.is_none() {
                summary.first = Some(ErrorHead {
                    symbol: row.get("symbol").cloned(),
                    code: row.get("code").cloned(),
                    detail: row.get("detail").cloned(),
                });
            }
            summary.object_rows += 1;
        }
        summary
    }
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
    /// `kr_earnings.by_symbol`: object rows whose `basis` is not `"statutory"`.
    EstimatedEarnings(usize),
    /// `benchmark_race.series`: `str(name or key or "")` of every object
    /// series whose `basis` is `"US_CLOSE_USD_UNCONVERTED"`, empty names included.
    UnconvertedSeries(Vec<String>),
    /// `watchlist.rows`: object rows whose `current_price_stale` is truthy.
    StalePrices(usize),
}

/// `stock_ownership_radar.rows` reduced to what `ui.event_radar.v1` shows:
/// how many underlying events were filed on each date, and the events of
/// the latest filing date (the only date that can be "today").
#[derive(Debug, Default, Clone, PartialEq)]
pub struct OwnershipDigest {
    /// Registered rows.
    pub rows: usize,
    /// Underlying (DART/SEC) events across all rows.
    pub events: usize,
    /// Events per filing date (`filing_date`, else `filed_date`, as `YYYY-MM-DD`).
    pub by_filed_date: BTreeMap<String, usize>,
    /// The latest filing date.
    pub latest_filed_date: Option<String>,
    /// The events filed on `latest_filed_date`, in file order.
    pub latest: Vec<OwnershipEvent>,
}

/// One underlying ownership event with its row's identity.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct OwnershipEvent {
    /// The row's `symbol`.
    pub symbol: Option<Value>,
    /// The row's `name`.
    pub name: Option<Value>,
    /// The row's `market`.
    pub market: Option<Value>,
    /// The event's fact columns ([`OWNERSHIP_EVENT_KEYS`]).
    pub fact: BTreeMap<&'static str, Value>,
}

/// The ownership-event columns kept.
pub const OWNERSHIP_EVENT_KEYS: &[&str] = &[
    "event_type",
    "filed_date",
    "filing_date",
    "receipt_no",
    "reporter",
    "officer_role",
    "registration",
    "major_shareholder",
    "report_type",
    "reason",
    "security_title",
    "shares_after",
    "shares_change",
    "ownership_pct",
    "ownership_change_pct",
    "reported_shares",
    "reported_ratio",
    "delta_shares",
    "delta_ratio_pp",
    "holding_pct",
    "holding_pct_change",
    "transaction_date",
    "transaction_code",
    "transaction_price",
    "trade_date",
    "effective_date",
    "event_date",
    "lag_days",
    "ownership_rights",
    "derivative",
    "ownership_nature",
];

/// The candidate-row columns kept (`ui.candidate_row.v1`, and the stage-4
/// rows of `ui.discover.v1` — plan/UI.md §17).
pub const CANDIDATE_ROW_KEYS: &[&str] = &[
    "display_rank",
    "rank",
    "symbol",
    "context_score",
    "scan_strategy",
    "entry_strategy",
    "style",
    "board",
    "sector_rs_flag",
    "scenario_match_status",
    "current_price",
    "current_price_asof",
    "current_price_stale",
    "candidate_grade",
    // §17: why the scan holds the name and what it waits for.
    "selection_rank",
    "candidate_origin",
    "intraday_potential_score",
    "swing_context_score",
    "scan_strategies",
    "candidate_types",
    "key_levels",
    "approach_facts",
    "thesis_state",
    "thesis_days_tracked",
    "invalidation",
    "do_not_chase_above",
    "candidate_id",
    "scan_run_id",
    "missing_capabilities",
    "scenario_match_set",
    "scan_price",
    "scan_price_as_of",
];

/// The watchlist-row columns kept (`ui.watchlist.v1`, plan/UI.md §17).
pub const WATCHLIST_ROW_KEYS: &[&str] = &[
    "symbol",
    "registered_at",
    "registration_source",
    "registration_reason",
    "last_seen",
    "active",
    "scan_strategy",
    "classification",
    "action_state",
    "registration_provenance",
    "price_basis",
    "current_price",
    "current_price_asof",
    "current_price_stale",
    "change_pct",
];

/// The tokenized-product columns kept (`ui.briefing.v1.external`).
pub const TOKENIZED_ROW_KEYS: &[&str] = &[
    "source_type",
    "symbol",
    "display_name",
    "product_kind",
    "shareholder_rights",
    "underlying_market",
    "last_price",
    "mark_price",
    "underlying_equivalent_price",
    "change_24h_pct",
    "quote_coin",
    "status",
    "fetched_at_utc",
    "disclaimer",
];

/// The external-context columns kept (`ui.briefing.v1.external.context_signals`).
pub const CONTEXT_ROW_KEYS: &[&str] = &[
    "symbol",
    "market",
    "aggregate_score",
    "coverage",
    "quality_status",
    "judgment_status",
    "judged_delta",
    "judgment_reason",
];

/// How one listed field of a section is read.
#[derive(Clone, Copy)]
enum Take {
    /// The whole value.
    Value,
    /// The number of array elements (a non-array is not counted).
    Count,
    /// The number of object elements of an array (`[r for r in rows if isinstance(r, dict)]`).
    CountObjects,
    /// An array of objects, each reduced to the listed keys; the element
    /// count goes to `counts`.
    Pick(&'static [&'static str]),
    /// An array of objects without the listed keys.
    Without(&'static [&'static str]),
    /// `tokenized_markets.rows`: only `underlying_market == "KR"` or
    /// `source_type == "BYBIT_XSTOCK_SPOT"` rows, picked; all rows counted.
    TokenizedRows,
    /// `auto.lanes`: `{lane: {count, status}}`.
    LaneCounts,
    /// `market_briefs.kinds`: `{kind: {status, item_count, last_successful_at, last_successful_session_date}}`.
    BriefKinds,
    /// `stock_ownership_radar.rows` → [`OwnershipDigest`].
    Ownership,
}

/// Which fields a section keeps.
struct Spec {
    /// Every key goes to `fields`.
    all_fields: bool,
    fields: &'static [(&'static str, Take)],
    rows: Option<(&'static str, RowKind)>,
}

impl Spec {
    fn take(&self, key: &str) -> Option<Take> {
        self.fields
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, take)| *take)
    }
}

#[derive(Clone, Copy)]
enum RowKind {
    Earnings,
    Series,
    Watchlist,
}

use Take::{
    BriefKinds, Count, CountObjects, LaneCounts, Ownership, Pick, TokenizedRows, Value as Whole,
    Without,
};

fn spec(name: &str) -> Spec {
    let (all_fields, fields, rows): (bool, &'static [(&'static str, Take)], _) = match name {
        "section_health"
        | "briefing_session"
        | "open_gap_forecast"
        | "interpretation"
        | "market_flows"
        | "market_flow_analysis"
        | "kr_macro_calendar"
        | "kr_market_news"
        | "macro_release_analysis"
        | "intake_funnel"
        | "sector_rs"
        | "sector_flow"
        | "public_figure_posts"
        | "watchlist_disclosures" => (true, &[], None),
        "system" => (
            false,
            &[
                ("kill_switch_active", Whole),
                ("kill_switch_reason", Whole),
                ("entry_paused", Whole),
                ("entry_pause_reason", Whole),
                ("mode", Whole),
                ("env", Whole),
                ("order_capability", Whole),
                // Why the section has no time of its own (the desk store's projection only).
                ("fetched_at_utc_blank_reason", Whole),
            ],
            None,
        ),
        "producer_roots" => (
            false,
            &[
                ("state_layer_anomaly", Whole),
                ("state_dir_resolved", Whole),
            ],
            None,
        ),
        "kr_index_live" => (false, &[("index", Whole), ("kosdaq", Whole)], None),
        "kr_night_live" => (
            false,
            &[
                ("schema", Whole),
                ("night_futures", Whole),
                ("index_perp", Whole),
                ("fear_greed", Whole),
                ("usdkrw", Whole),
                ("usdkrw_blank_reason", Whole),
                ("tokenized", Whole),
                ("gdr", Whole),
                ("market_data_at_utc", Whole),
                ("observed_at_utc", Whole),
                ("fetched_at_utc", Whole),
                ("as_of", Whole),
                ("asof", Whole),
                ("source", Whole),
            ],
            None,
        ),
        "fx_live" => (
            false,
            &[
                ("schema", Whole),
                ("symbol", Whole),
                ("usdkrw", Whole),
                ("prev_close", Whole),
                ("change", Whole),
                ("change_pct", Whole),
                ("market_time_utc", Whole),
                ("fetched_at_utc", Whole),
                ("source", Whole),
            ],
            None,
        ),
        "us_market" => (
            false,
            &[
                ("schema_version", Whole),
                ("index_live", Whole),
                ("futures_live", Whole),
                ("quotes", Whole),
                ("sectors", Whole),
                ("sectors_live", Whole),
                ("econ_calendar", Whole),
                ("earnings", Whole),
                ("news", Whole),
                ("kst_date", Whole),
                ("market_data_at_utc", Whole),
                ("observed_at_utc", Whole),
                ("fetched_at_utc", Whole),
                ("as_of", Whole),
                ("asof", Whole),
            ],
            None,
        ),
        "kr_earnings" => (
            false,
            &[("kst_date", Whole), ("source", Whole)],
            Some(("by_symbol", RowKind::Earnings)),
        ),
        "benchmark_race" => (false, &[], Some(("series", RowKind::Series))),
        "watchlist" => (false, &[], Some(("rows", RowKind::Watchlist))),
        "watchlist_news" => (
            false,
            &[
                ("schema", Whole),
                ("generated_at_utc", Whole),
                ("source", Whole),
                ("symbol_count", Whole),
                ("failed_symbols", Count),
                ("rows", Whole),
            ],
            None,
        ),
        "tokenized_markets" => (
            false,
            &[
                ("schema", Whole),
                ("source", Whole),
                ("counts", Whole),
                ("rows", TokenizedRows),
            ],
            None,
        ),
        "external_position_consensus" => (
            false,
            &[
                ("schema", Whole),
                ("source", Whole),
                ("source_type", Whole),
                ("disclaimer", Whole),
                ("attempted_wallets", Whole),
                ("successful_wallets", Whole),
                ("registered_symbols", Count),
                ("unmapped_symbols", Count),
                ("rows", Without(&["top_positions", "recent_trades"])),
            ],
            None,
        ),
        "external_context_features" => (
            false,
            &[
                ("schema", Whole),
                ("policy_version", Whole),
                ("authority", Whole),
                ("durable_status", Whole),
                ("rows", Pick(CONTEXT_ROW_KEYS)),
            ],
            None,
        ),
        "stock_ownership_radar" => (
            false,
            &[
                ("schema", Whole),
                ("registration_error", Whole),
                ("registered_symbols", Count),
                ("rows", Ownership),
            ],
            None,
        ),
        "candidates" => (
            false,
            &[
                ("latest_file", Whole),
                ("created_at_utc", Whole),
                ("count", Whole),
                ("trading_date", Whole),
                ("scan_mode", Whole),
                ("expires_at", Whole),
                ("freshness", Whole),
                ("scan_run_evidence", Whole),
                ("screener_receipts", Whole),
                ("grade_note", Whole),
                ("items", Pick(CANDIDATE_ROW_KEYS)),
            ],
            None,
        ),
        "auto" => (false, &[("count", Whole), ("lanes", LaneCounts)], None),
        "positions" => (
            false,
            &[("rows", CountObjects), ("book_source", Whole)],
            None,
        ),
        "market_briefs" => (
            false,
            &[
                ("session_date", Whole),
                ("kinds", BriefKinds),
                ("available_dates", Whole),
                ("non_trading_session", Whole),
                ("non_trading_dates", Whole),
                ("history_delivery", Whole),
            ],
            None,
        ),
        _ => (false, &[], None),
    };
    Spec {
        all_fields,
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

/// Implements every non-sequence `visit_*` as "consume, then `$other`".
macro_rules! non_seq_values {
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
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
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
                let value: Value = map.next_value()?;
                section.capture_head(&key, &value);
                if key == "errors" {
                    section.errors = ErrorsSummary::of_value(&value);
                }
                section.fields.insert(key, value);
                continue;
            }
            match key.as_str() {
                "errors" => section.errors = map.next_value_seed(ErrorsSeed)?,
                "error" | "blank_reason" | "error_code" | "status" | "health" | "as_of" => {
                    let value: Value = map.next_value()?;
                    section.capture_head(&key, &value);
                    if matches!(spec.take(&key), Some(Whole)) {
                        section.fields.insert(key, value);
                    }
                }
                other => match (spec.take(other), spec.rows) {
                    (Some(take), _) => match map.next_value_seed(TakeSeed(take))? {
                        Taken::Value(value) => {
                            section.fields.insert(key, value);
                        }
                        Taken::Count(count) => {
                            if let Some(count) = count {
                                section.counts.insert(key, count);
                            }
                        }
                        Taken::Rows { kept, total } => {
                            section.counts.insert(key.clone(), total);
                            section.fields.insert(key, kept);
                        }
                        Taken::Ownership(digest) => {
                            section.counts.insert(key, digest.rows);
                            section.ownership = Some(digest);
                        }
                        Taken::Absent => {}
                    },
                    (None, Some((field, kind))) if field == other => {
                        let (digest, kept) = map.next_value_seed(RowsSeed(kind))?;
                        section.rows = digest;
                        if let Some(kept) = kept {
                            section.fields.insert(key, kept);
                        }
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

/// What a [`Take`] produced.
enum Taken {
    Value(Value),
    Count(Option<usize>),
    Rows {
        kept: Value,
        total: usize,
    },
    Ownership(OwnershipDigest),
    /// The value had another shape than the take expects (skipped).
    Absent,
}

struct TakeSeed(Take);

impl<'de> DeserializeSeed<'de> for TakeSeed {
    type Value = Taken;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Taken, D::Error> {
        match self.0 {
            Whole => Value::deserialize(deserializer).map(Taken::Value),
            Count => deserializer.deserialize_any(CountVisitor).map(Taken::Count),
            CountObjects => deserializer
                .deserialize_any(CountObjectsVisitor)
                .map(Taken::Count),
            Pick(keys) => deserializer.deserialize_any(RowListVisitor(RowFilter::Pick(keys))),
            Without(keys) => deserializer.deserialize_any(RowListVisitor(RowFilter::Without(keys))),
            TokenizedRows => deserializer.deserialize_any(RowListVisitor(RowFilter::Tokenized)),
            LaneCounts => deserializer
                .deserialize_any(NamedBlocksVisitor(BlockKind::Lane))
                .map(|value| value.map_or(Taken::Absent, Taken::Value)),
            BriefKinds => deserializer
                .deserialize_any(NamedBlocksVisitor(BlockKind::BriefKind))
                .map(|value| value.map_or(Taken::Absent, Taken::Value)),
            Ownership => deserializer
                .deserialize_any(OwnershipVisitor)
                .map(|digest| digest.map_or(Taken::Absent, Taken::Ownership)),
        }
    }
}

/// Counts array elements without materialising them.
struct CountVisitor;

impl<'de> Visitor<'de> for CountVisitor {
    type Value = Option<usize>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a list")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Option<usize>, A::Error> {
        let mut count = 0;
        while seq.next_element::<IgnoredAny>()?.is_some() {
            count += 1;
        }
        Ok(Some(count))
    }

    non_seq_values!(None);
}

/// Counts the object elements of an array without materialising them.
struct CountObjectsVisitor;

impl<'de> Visitor<'de> for CountObjectsVisitor {
    type Value = Option<usize>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a list")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Option<usize>, A::Error> {
        let mut count = 0;
        while let Some(element) = seq.next_element_seed(ObjectSeed::Pick(&[]))? {
            if element.is_some() {
                count += 1;
            }
        }
        Ok(Some(count))
    }

    non_seq_values!(None);
}

#[derive(Clone, Copy)]
enum RowFilter {
    Pick(&'static [&'static str]),
    Without(&'static [&'static str]),
    Tokenized,
}

/// An array of rows reduced by a [`RowFilter`]; non-object elements are dropped
/// from `kept` but counted in `total`.
struct RowListVisitor(RowFilter);

impl<'de> Visitor<'de> for RowListVisitor {
    type Value = Taken;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a row list")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Taken, A::Error> {
        let mut kept = Vec::new();
        let mut total = 0;
        loop {
            let row = match self.0 {
                RowFilter::Pick(keys) => seq.next_element_seed(ObjectSeed::Pick(keys))?,
                RowFilter::Without(keys) => seq.next_element_seed(ObjectSeed::Without(keys))?,
                RowFilter::Tokenized => {
                    seq.next_element_seed(ObjectSeed::Pick(TOKENIZED_ROW_KEYS))?
                }
            };
            let Some(row) = row else { break };
            total += 1;
            let Some(row) = row else { continue };
            if matches!(self.0, RowFilter::Tokenized) {
                let kr = row.get("underlying_market").and_then(Value::as_str) == Some("KR");
                let spot =
                    row.get("source_type").and_then(Value::as_str) == Some("BYBIT_XSTOCK_SPOT");
                if !(kr || spot) {
                    continue;
                }
            }
            kept.push(Value::Object(row));
        }
        Ok(Taken::Rows {
            kept: Value::Array(kept),
            total,
        })
    }

    non_seq_values!(Taken::Absent);
}

/// One object reduced to (or stripped of) listed keys; `None` for a non-object.
#[derive(Clone, Copy)]
enum ObjectSeed {
    Pick(&'static [&'static str]),
    Without(&'static [&'static str]),
}

impl<'de> DeserializeSeed<'de> for ObjectSeed {
    type Value = Option<Map<String, Value>>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(ObjectVisitor(self))
    }
}

struct ObjectVisitor(ObjectSeed);

impl<'de> Visitor<'de> for ObjectVisitor {
    type Value = Option<Map<String, Value>>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a row")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut kept = Map::new();
        while let Some(Key(key)) = map.next_key()? {
            let keep = match self.0 {
                ObjectSeed::Pick(keys) => keys.contains(&key.as_str()),
                ObjectSeed::Without(keys) => !keys.contains(&key.as_str()),
            };
            if keep {
                kept.insert(key, map.next_value()?);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(Some(kept))
    }

    non_map_values!(None);
}

#[derive(Clone, Copy)]
enum BlockKind {
    /// `auto.lanes.<lane>` → `{count, status}` (`items` counted).
    Lane,
    /// `market_briefs.kinds.<kind>` → `{status, item_count, last_successful_at, last_successful_session_date}`.
    BriefKind,
}

/// An object of named blocks, each reduced by a [`BlockKind`]; `None` when not an object.
struct NamedBlocksVisitor(BlockKind);

impl<'de> Visitor<'de> for NamedBlocksVisitor {
    type Value = Option<Value>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an object of blocks")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Option<Value>, A::Error> {
        let mut blocks = Map::new();
        while let Some(Key(name)) = map.next_key()? {
            let block = map.next_value_seed(BlockSeed(self.0))?;
            blocks.insert(name, block);
        }
        Ok(Some(Value::Object(blocks)))
    }

    non_map_values!(None);
}

struct BlockSeed(BlockKind);

impl<'de> DeserializeSeed<'de> for BlockSeed {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(BlockVisitor(self.0))
    }
}

struct BlockVisitor(BlockKind);

impl<'de> Visitor<'de> for BlockVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a block")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        const LANE_KEPT: &[&str] = &["status", "missing_capability"];
        const BRIEF_KIND_KEPT: &[&str] = &[
            "status",
            "last_successful_at",
            "last_successful_session_date",
        ];
        let mut out = Map::new();
        let (kept, count_key) = match self.0 {
            BlockKind::Lane => (LANE_KEPT, "count"),
            BlockKind::BriefKind => (BRIEF_KIND_KEPT, "item_count"),
        };
        while let Some(Key(key)) = map.next_key()? {
            if key == "items" {
                let count = map.next_value_seed(CountSeed)?;
                out.insert(
                    count_key.to_string(),
                    count.map_or(Value::Null, Value::from),
                );
            } else if kept.contains(&key.as_str()) {
                out.insert(key, map.next_value()?);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        out.entry(count_key.to_string()).or_insert(Value::Null);
        Ok(Value::Object(out))
    }

    non_map_values!(Value::Null);
}

struct CountSeed;

impl<'de> DeserializeSeed<'de> for CountSeed {
    type Value = Option<usize>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Option<usize>, D::Error> {
        deserializer.deserialize_any(CountVisitor)
    }
}

/// `stock_ownership_radar.rows` → [`OwnershipDigest`]; `None` when not a list.
struct OwnershipVisitor;

impl<'de> Visitor<'de> for OwnershipVisitor {
    type Value = Option<OwnershipDigest>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ownership rows")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut digest = OwnershipDigest::default();
        while let Some(row) = seq.next_element_seed(OwnershipRowSeed)? {
            digest.rows += 1;
            let Some(row) = row else { continue };
            for fact in row.events {
                // `_underlying` stores `filing_date or filed_date` as `filing_date`.
                let date = super::py::normalized_date(
                    fact.get("filing_date").or_else(|| fact.get("filed_date")),
                );
                digest.events += 1;
                let Some(date) = date else { continue };
                *digest.by_filed_date.entry(date.clone()).or_insert(0) += 1;
                let newer = digest
                    .latest_filed_date
                    .as_ref()
                    .is_none_or(|latest| date > *latest);
                if newer {
                    digest.latest_filed_date = Some(date.clone());
                    digest.latest.clear();
                }
                if digest.latest_filed_date.as_deref() == Some(date.as_str()) {
                    digest.latest.push(OwnershipEvent {
                        symbol: row.symbol.clone(),
                        name: row.name.clone(),
                        market: row.market.clone(),
                        fact,
                    });
                }
            }
        }
        Ok(Some(digest))
    }

    non_seq_values!(None);
}

/// One radar row: identity and its picked underlying events.
struct OwnershipRow {
    symbol: Option<Value>,
    name: Option<Value>,
    market: Option<Value>,
    events: Vec<BTreeMap<&'static str, Value>>,
}

struct OwnershipRowSeed;

impl<'de> DeserializeSeed<'de> for OwnershipRowSeed {
    type Value = Option<OwnershipRow>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(OwnershipRowVisitor)
    }
}

struct OwnershipRowVisitor;

impl<'de> Visitor<'de> for OwnershipRowVisitor {
    type Value = Option<OwnershipRow>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an ownership row")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut row = OwnershipRow {
            symbol: None,
            name: None,
            market: None,
            events: Vec::new(),
        };
        while let Some(Key(key)) = map.next_key()? {
            match key.as_str() {
                "symbol" => row.symbol = Some(map.next_value()?),
                "name" => row.name = Some(map.next_value()?),
                "market" => row.market = Some(map.next_value()?),
                "underlying_events" => row.events = map.next_value_seed(EventListSeed)?,
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(Some(row))
    }

    non_map_values!(None);
}

struct EventListSeed;

impl<'de> DeserializeSeed<'de> for EventListSeed {
    type Value = Vec<BTreeMap<&'static str, Value>>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(EventListVisitor)
    }
}

struct EventListVisitor;

impl<'de> Visitor<'de> for EventListVisitor {
    type Value = Vec<BTreeMap<&'static str, Value>>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ownership events")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut events = Vec::new();
        while let Some(event) = seq.next_element_seed(PickSeed(OWNERSHIP_EVENT_KEYS))? {
            if let Some(event) = event {
                events.push(event);
            }
        }
        Ok(events)
    }

    non_seq_values!(Vec::new());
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

    non_seq_values!(ErrorsSummary::default());
}

/// The kr_earnings calendar columns kept beside the estimated count.
const EARNINGS_ROW_KEYS: &[&str] = &[
    "symbol",
    "date",
    "basis",
    "estimated",
    "n_samples",
    "deadline",
];

struct RowsSeed(RowKind);

impl<'de> DeserializeSeed<'de> for RowsSeed {
    type Value = (RowsDigest, Option<Value>);

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        match self.0 {
            RowKind::Earnings => deserializer.deserialize_any(EarningsVisitor),
            kind => deserializer.deserialize_any(RowsVisitor(kind)),
        }
    }
}

struct RowsVisitor(RowKind);

impl<'de> Visitor<'de> for RowsVisitor {
    type Value = (RowsDigest, Option<Value>);

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a row list")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        use super::py::{or, py_str, truthy, truthy_opt};
        match self.0 {
            // [`RowsSeed`] hands the earnings map to [`EarningsVisitor`]; never dispatched here.
            RowKind::Earnings => {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok((RowsDigest::None, None))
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
                Ok((RowsDigest::UnconvertedSeries(names), None))
            }
            RowKind::Watchlist => {
                // The stale count feeds `_fallbacks_in_use`; the picked rows
                // feed `ui.watchlist.v1` (a non-object row is dropped).
                let mut stale = 0;
                let mut kept = Vec::new();
                while let Some(row) = seq.next_element_seed(PickSeed(WATCHLIST_ROW_KEYS))? {
                    let Some(row) = row else { continue };
                    if truthy_opt(row.get("current_price_stale")) {
                        stale += 1;
                    }
                    kept.push(Value::Object(
                        row.into_iter()
                            .map(|(key, value)| (key.to_string(), value))
                            .collect(),
                    ));
                }
                Ok((RowsDigest::StalePrices(stale), Some(Value::Array(kept))))
            }
        }
    }

    non_seq_values!((RowsDigest::None, None));
}

/// `kr_earnings.by_symbol` (`kr_earnings_calendar.v2`: every KR instrument by symbol): each row
/// reduced to [`EARNINGS_ROW_KEYS`] under its symbol (a non-object row is dropped), and the
/// non-statutory count.
struct EarningsVisitor;

impl<'de> Visitor<'de> for EarningsVisitor {
    type Value = (RowsDigest, Option<Value>);

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("rows by symbol")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut estimated = 0;
        let mut kept = Map::new();
        while let Some(Key(symbol)) = map.next_key()? {
            let Some(row) = map.next_value_seed(PickSeed(EARNINGS_ROW_KEYS))? else {
                continue;
            };
            if row.get("basis").and_then(Value::as_str) != Some("statutory") {
                estimated += 1;
            }
            kept.insert(
                symbol,
                Value::Object(
                    row.into_iter()
                        .map(|(key, value)| (key.to_string(), value))
                        .collect(),
                ),
            );
        }
        Ok((
            RowsDigest::EstimatedEarnings(estimated),
            Some(Value::Object(kept)),
        ))
    }

    non_map_values!((RowsDigest::None, None));
}

/// Parses one export held in memory (read whole and closed first). A
/// document that is not JSON is an error; a JSON value that is not an object
/// is a digest with `is_object == false`.
pub fn parse(bytes: &[u8]) -> Result<SurfaceDigest, String> {
    serde_json::from_slice(bytes).map_err(|error| error.to_string())
}

/// Parses one section's JSON (a row of the desk section store, `desk_sections.v1`) with the
/// same per-section rules as the same key of a whole export, so a store-fed digest equals the
/// export-fed one section for section.
pub fn parse_section(name: &str, bytes: &[u8]) -> Result<Section, String> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let section = SectionSeed(spec(name))
        .deserialize(&mut deserializer)
        .map_err(|error| error.to_string())?;
    deserializer.end().map_err(|error| error.to_string())?;
    Ok(section)
}

/// Reduces one section already held as a JSON value (a section the Rust desk projected,
/// `desk_projection`) with the same per-section rules as [`parse_section`].
pub fn section_from_value(name: &str, value: &Value) -> Result<Section, String> {
    SectionSeed(spec(name))
        .deserialize(value)
        .map_err(|error| error.to_string())
}

/// Sets a section's `as_of` where the export's envelope would have: the head field, and the
/// kept field when the section keeps `as_of` (`_section_as_of`'s cutoff fallback — the desk
/// section store leaves it out and the reader dates the section by the store's
/// `generated_at_utc`).
pub fn fill_as_of(name: &str, section: &mut Section, value: Value) {
    let spec = spec(name);
    if spec.all_fields || matches!(spec.take("as_of"), Some(Whole)) {
        section.fields.insert("as_of".to_string(), value.clone());
    }
    section.as_of = Some(value);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
            "kr_earnings": {"by_symbol": {"a": {"basis": "statutory"}, "b": {"basis": "pattern"}, "c": {}, "d": 7}},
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
        // Trailing bytes after the document are refused.
        assert!(parse(b"{} x").is_err());
    }

    /// The large sections are reduced as they pass: counts, filtered rows,
    /// per-lane counts, the latest filing day.
    #[test]
    fn large_sections_are_reduced_as_they_pass() {
        let document = json!({
            "auto": {"count": 4, "details": {"x": {"big": [1, 2, 3]}},
                     "lanes": {"WATCHING": {"items": [{}, {}], "status": "SUPPORTED"},
                               "EXPIRED": {"items": [{}, {}, {}], "status": "SUPPORTED"},
                               "ODD": "not a block"}},
            "positions": {"rows": [{"trade_id": "a"}, "junk", {"trade_id": "b"}], "book_source": "shadow_book"},
            "market_briefs": {"status": "VALID", "session_date": "2026-09-23",
                              "kinds": {"INTRADAY": {"status": "PRODUCED", "items": [{"big": 1}],
                                                     "last_successful_at": "2026-09-23T06:30:00+00:00",
                                                     "last_successful_session_date": "2026-09-23"}},
                              "errors": [{"file": "x", "error": "bad"}]},
            "tokenized_markets": {"status": "OBSERVED", "rows": [
                {"source_type": "BYBIT_TRADFI_PERP", "underlying_market": "KR", "symbol": "A", "extra": 1},
                {"source_type": "BYBIT_TRADFI_PERP", "underlying_market": "US", "symbol": "B"},
                {"source_type": "BYBIT_XSTOCK_SPOT", "underlying_market": null, "symbol": "C"},
                "junk"]},
            "external_position_consensus": {"registered_symbols": ["a", "b", "c"], "unmapped_symbols": ["a"],
                "unmapped_reasons": {"a": "NO"}, "rows": [{"symbol": "x", "top_positions": [1], "recent_trades": [2], "wallet_count": 2}]},
            "stock_ownership_radar": {"status": "OBSERVED", "as_of": "2026-09-22", "registered_symbols": ["005930", "000660"],
                "rows": [
                    {"symbol": "005930", "name": null, "market": "KR", "derivative_proxy": {"huge": [1, 2]},
                     "underlying_events": [
                        {"event_type": "DART_INSIDER", "filed_date": "2026-09-21", "filing_date": "2026-09-21", "extra": 1},
                        {"event_type": "DART_5PCT", "filed_date": "20260922", "filing_date": "20260922", "delta_shares": 10}]},
                    {"underlying_events": [
                        {"event_type": "DART_TREASURY", "filed_date": "2026-09-22"},
                        {"event_type": "DART_INSIDER"}], "symbol": "000660", "name": "하이닉스", "market": "KR"}]},
            "candidates": {"count": 2, "items": [{"symbol": "A", "display_rank": 2, "key_levels": {"x": 1}},
                                                 {"symbol": "B", "display_rank": 1}], "top": [{"symbol": "A"}]},
            "external_context_features": {"rows": [{"symbol": "A", "aggregate_score": 60.0, "groups": {"x": 1}}]},
            "kr_earnings": {"kst_date": "2026-09-23", "by_symbol": {"1": {"symbol": "1", "date": "2026-11-10", "basis": "pattern", "junk": 1}}},
            "sector_flow": {"status": "PARTIAL", "error": null, "errors": [{"code": "E"}], "sectors": []}
        });
        let digest = parse(document.to_string().as_bytes()).unwrap();
        assert_eq!(
            digest.field("auto", "lanes"),
            Some(&json!({"WATCHING": {"count": 2, "status": "SUPPORTED"},
                         "EXPIRED": {"count": 3, "status": "SUPPORTED"}, "ODD": null}))
        );
        assert_eq!(digest.section("positions").unwrap().counts["rows"], 2);
        let briefs = digest.section("market_briefs").unwrap();
        assert_eq!(
            briefs.fields["kinds"],
            json!({"INTRADAY": {"status": "PRODUCED", "item_count": 1,
                                "last_successful_at": "2026-09-23T06:30:00+00:00",
                                "last_successful_session_date": "2026-09-23"}})
        );
        assert_eq!(briefs.errors.object_rows, 1);
        assert_eq!(briefs.get("status"), Some(&json!("VALID")));
        let tokenized = digest.section("tokenized_markets").unwrap();
        assert_eq!(tokenized.counts["rows"], 4);
        assert_eq!(
            tokenized.fields["rows"],
            json!([{"source_type": "BYBIT_TRADFI_PERP", "underlying_market": "KR", "symbol": "A"},
                   {"source_type": "BYBIT_XSTOCK_SPOT", "underlying_market": null, "symbol": "C"}])
        );
        let consensus = digest.section("external_position_consensus").unwrap();
        assert_eq!(consensus.counts["registered_symbols"], 3);
        assert_eq!(consensus.counts["unmapped_symbols"], 1);
        assert_eq!(
            consensus.fields["rows"],
            json!([{"symbol": "x", "wallet_count": 2}])
        );
        let radar = digest.section("stock_ownership_radar").unwrap();
        let ownership = radar.ownership.as_ref().unwrap();
        assert_eq!(ownership.rows, 2);
        assert_eq!(ownership.events, 4);
        assert_eq!(
            ownership.by_filed_date,
            BTreeMap::from([("2026-09-21".into(), 1), ("2026-09-22".into(), 2)])
        );
        assert_eq!(ownership.latest_filed_date.as_deref(), Some("2026-09-22"));
        assert_eq!(ownership.latest.len(), 2);
        assert_eq!(ownership.latest[0].fact["delta_shares"], json!(10));
        assert_eq!(ownership.latest[1].symbol, Some(json!("000660")));
        assert_eq!(radar.counts["registered_symbols"], 2);
        assert_eq!(radar.get("as_of"), Some(&json!("2026-09-22")));
        let candidates = digest.section("candidates").unwrap();
        assert_eq!(candidates.counts["items"], 2);
        assert_eq!(
            candidates.fields["items"],
            json!([{"symbol": "A", "display_rank": 2, "key_levels": {"x": 1}}, {"symbol": "B", "display_rank": 1}])
        );
        assert_eq!(
            digest.field("external_context_features", "rows"),
            Some(&json!([{"symbol": "A", "aggregate_score": 60.0}]))
        );
        let earnings = digest.section("kr_earnings").unwrap();
        assert_eq!(earnings.rows, RowsDigest::EstimatedEarnings(1));
        assert_eq!(
            earnings.fields["by_symbol"],
            json!({"1": {"symbol": "1", "date": "2026-11-10", "basis": "pattern"}})
        );
        // A whole-kept section still exposes its head fields and errors summary.
        let flow = digest.section("sector_flow").unwrap();
        assert_eq!(flow.status, Some(json!("PARTIAL")));
        assert_eq!(flow.errors.object_rows, 1);
        assert_eq!(flow.fields["sectors"], json!([]));
    }
}
