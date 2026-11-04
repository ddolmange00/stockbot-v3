//! The runner's lake inputs (`plan/DAT.md` DAT-24 read contracts), as of a
//! decision instant: the instrument-scope feature sets the producers commit
//! — `kr_status` (the KRX designation of `STRATEGY.md` §2 종목 상태 / §5-1 A16)
//! and `scrin_fund` · `scrin_flow` · `scrin_short` (the §3-3 screeners' input
//! tags) — and the events — `dart_list_poll` (the §7-1 ⑤ adverse-disclosure
//! poll, every 300 s) and `macro_releases` (the §9 macro schedule).
//!
//! Observe-only producers: what a reading decides is its consumer's
//! (`plan.rs` A16, `runner.rs` the universe gate, `disclosure.rs` A11/⑤, the
//! grade); this module only finds the rows knowable at the instant.
//!
//! # Identity
//!
//! The lake keys these rows by the symbol-master id (`KR-#########`); the
//! runner's instruments are the `D1` lake's tickers. A ticker is resolved
//! through the committed symbol master — provider `kis`, any venue, valid at
//! the decision instant — the way the producers resolved their source codes
//! (`stock_analysis::adjust_check::master_lookup`). A ticker the master does
//! not resolve has no rows: every reading of it is unknown, never clear.
//!
//! # Point in time
//!
//! A row is knowable from its admission instant — `available_at_ns` plus
//! [`FEATURE_ADMISSION_DELAY_NS`] for a feature (the producer stamps its run
//! instant and commits at the run's end: `kr_status` ≈ 7 min for the whole
//! board, `screen-inputs` minutes), `max(available_at_ns, ingested_at_ns)`
//! plus [`EVENT_ADMISSION_DELAY_NS`] for an event (the poll stamps each
//! filing's first receipt and commits at the run's end) — so a running host,
//! which sees a row only once it is committed and the probe
//! ([`super::runner::DAILY_PROBE_NS`]) has read it, and a replay of the same
//! instants read the same rows (`derive_reference.rs` admits its reference
//! rows the same way). Both delays are `[U]`: unmeasured priors, 2× the
//! producers' run time plus the probe.
//!
//! # Reading
//!
//! [`LakeInputs::refresh`], at boot and at every daily probe, reads again the
//! partitions whose committed generation moved: the feature sets of the UTC
//! months covering the last [`FEATURE_HISTORY_DAYS`] days, the poll's years
//! covering [`POLL_HISTORY_DAYS`], the macro schedule's receipt years. Only
//! the features a consumer reads are kept ([`STATUS_FIELDS`],
//! [`SCREEN_TAGS`], [`SELECT_FIELDS`], the KR flow sets' [`FLOW_FEATURES`] —
//! SB-64, `kr_flow.rs`); everything older than the history
//! window is dropped.
//!
//! # Scan setup facts
//!
//! The `scan_setup` set (`plan/impl/IMP-50-DATA.md` §19 A, `stock-analysis
//! setup-facts`, KR and US) is read the same way but folded, row batch by row
//! batch, into one compact run per instrument and producer instant: its
//! `as_of`, its `scanned` and each fired setup's `bucket` · `proximity_ok` ·
//! `observe_only` — the lines and scores are not kept (no consumer here reads
//! them). A partition is applied only once every batch of it was read.
//! [`LakeInputs::scan_setups`] answers from the latest knowable run, whole —
//! never one run's setups beside another's — and only when that run judged the
//! session asked (`as_of`), else unknown (§19: stale = unknown). Observation
//! only: its one consumer is the candidate tag pass (`candidate_tags.rs`).
//!
//! # Selection quality
//!
//! The `scrin_select` set (`STRATEGY.md` §3-2a, PLAN STR-30, `stock-analysis
//! screen-inputs` family `select`, KR only) is read through the feature path
//! above, only its [`SELECT_FIELDS`]: the judged `session`, the two rule
//! verdicts and the D3 filter (`d3f_hit` · `dd756` · `op_profit_pos`, SB-16 — a
//! run without them reads as an undecided filter, never as an error). [`LakeInputs::select_quality`] answers from the latest knowable
//! run, whole — every field of the one producer instant the `session` row is
//! of — and only when that run judged the session asked, else unknown (a stale
//! or missing run is never "no rule"). Weight 0: its one consumer is the
//! candidate tag pass; no gate, grade, rank or size reads it.
//!
//! # The junk filter's run
//!
//! The `scrin_junk` set (`plan/impl/FLOW-1018.md` §1-1, `stock-analysis screen-inputs` family
//! `junk`, KR and US) is read the same way, all its `JUNK_FIELDS`: [`LakeInputs::junk_run`]
//! answers the latest run knowable at the instant, whole — every row of the producer instant its
//! `session` row is of — each rule's verdict, cause and as-of. Whether the run judges the session
//! a discovery asks about is the filter's (`junk_filter.rs`), which the §2 gates' callers apply.
//!
//! # KR story news
//!
//! The KR story run carries no `ns_*` row (lead 2026-10-19 (b), Naver Search API terms K1 2.3: a
//! count or tone derived from a Naver item may not outlive its 21 days — a features row is
//! append-only and the trials that read it pin it). [`LakeInputs::story_run`] counts them at the
//! decision instead: the held `company_news.v1` KR rows of the analysis lake named
//! ([`LakeInputs::with_analysis_lake`], the runner's `derivations.analysis_lake`), read when a
//! partition's generation moves (`stock_analysis::story_inputs::held_news` — the reads and the items
//! about the company searched, the KR listed names of `instrument_reference` read once a Seoul
//! day), each decision's recent window by `stock_analysis::story_inputs::kr_news_tone` — the
//! screen's and `news_activity`'s rule. A replay before the days the store held whole is
//! `NEWS_ITEMS_PAST_TERMS_WINDOW`; no analysis lake is `SOURCE_NOT_ACTIVE`.
//!
//! # AI selection
//!
//! The AI selection batch's verdicts (`ai_selection.v1`, `plan/impl/DESK-1101-RUN.md` I-4,
//! `stock_strategy::playbook::ai_selection`): one file a market-session under the data root's
//! `state` (the grade records' root, [`LakeInputs::grade_record`]), named by the session the
//! candidates are of — the runner's session rule (`runner.rs` `session_of`: today's until it is
//! over, then the next trading day's), which is the market-local date only until the session is
//! over. [`LakeInputs::refresh`] stats the files of `market`'s local dates from today through
//! the furthest day that rule looks ahead (`runner.rs` `SESSION_SEARCH_DAYS`), so the
//! session asked is always among them, and reads a file again only when its modified time moved.
//! A file that does not parse, or names another market or session than its path, keeps what was
//! read of it before and says so (`AI_SELECTION_UNREADABLE`) once for its modified time — it is
//! not read or said again until that time moves; no file is no reading.
//! [`LakeInputs::ai_reading`] answers what the session's file says of a name at an instant — the
//! rows decided at or before it — and the planner admits a new entry by it (`plan.rs`,
//! `GATE_AI_NOT_FINAL`). Nothing else reads it: no exit, no stop, no held lot's add.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use arrow::array::{Array, Int64Array, RecordBatch, StringArray, UInt32Array};
use chrono::{Datelike, NaiveDate};
use serde_json::Value;
use stock_analysis::ingest::read_committed;
use stock_analysis::junk::{Cause as JunkCause, JUNK_FIELDS, RULES as JUNK_RULES, SET_JUNK};
use stock_analysis::selection::{D3F_DD_BOUND, SET_SELECT};
use stock_analysis::story_inputs::{SET_STORY, STORY_FIELDS};
use stock_data::calendar::{local_datetime, market_tz};
use stock_data::event_windows::MacroReleaseRow;
use stock_data::kr_status::{Designation, REQUIRED_FIELDS, classify_features};
use stock_data::macro_window::{MAX_LEDGER_AGE_NS, MacroWindow, ScheduleRow, macro_window};
use stock_data::screen::setups::{SETUP_TIMINGS, fact_id};
use stock_domain::feature_rows::feature_rows;
use stock_domain::lake::{FEATURES_DATASET, MARKETWIDE, instrument_features_segment};
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_strategy::candidate_grade::ScreenInputs;
use stock_strategy::candidate_tags::{D3Filter, SelectReading, SetupFired, SetupReading};
use stock_strategy::disclosure::PolledFiling;
use stock_strategy::playbook::ai_selection::{AiReading, AiSelectionFile};
use stock_strategy::playbook::earnings::EarningsFile;
use stock_symbol::{ResolveQuery, Resolver, SymbolMaster};

const NS: i64 = 1_000_000_000;
const DAY_NS: i64 = 86_400 * NS;

/// Feature admission delay (module doc, "Point in time"). `[U]`.
pub const FEATURE_ADMISSION_DELAY_NS: i64 = 15 * 60 * NS;
/// When a feature row committed with `available_at_ns` becomes knowable
/// (module doc, "Point in time") — the one admission rule of every feature
/// reader: the runner's here and the desk's (`surface_http::analysis::selection`,
/// `surface_http::analysis::observed_tags`), so the desk shows what the runner
/// could know at the same instant.
pub const fn feature_knowable_ns(available_at_ns: i64) -> i64 {
    available_at_ns.saturating_add(FEATURE_ADMISSION_DELAY_NS)
}
/// Event admission delay (module doc, "Point in time"). `[U]`.
pub const EVENT_ADMISSION_DELAY_NS: i64 = 2 * 60 * NS;
/// Days of feature observations kept: a reading wants the latest knowable
/// one since its freshness date, and a replay of today's journal the ones
/// before it.
pub const FEATURE_HISTORY_DAYS: i64 = 10;
/// Days of polled filings kept: the A11 window (90 days) and room.
pub const POLL_HISTORY_DAYS: i64 = 100;
/// The symbol-master naming the producers resolve their codes under.
pub const SYMBOL_PROVIDER: &str = "kis";

/// The events dataset below the canonical lake root.
const EVENTS_DATASET: &str = "events";
/// The poll's source family (`stockbot_io.jobs.poll_adverse_disclosures`).
pub const POLL_SOURCE_KR: &str = "dart_list_poll";
/// The SEC filings' source family (`stockbot_io.providers.us.sec_events`: the US 300 s poll
/// and the universe backfill, one normaliser) — read for its 8-Ks (SB-54).
pub const SEC_SOURCE_US: &str = "sec_edgar";
/// The filers' SEC fetch receipts (af `sec_fetch_receipts.v1`, SB-54).
const SEC_RECEIPTS_DATASET: &str = stock_domain::canonical::SEC_FETCH_RECEIPTS_DATASET;
/// US days of receipts read: a window's last closed session is at most a few days back.
pub const RECEIPT_DAYS: u32 = 5;
/// The KR DART day-list receipts (`dart_list_receipts.v1`; the `catalyst_today` coverage,
/// lead 6e 2026-10-14).
const LIST_RECEIPTS_DATASET: &str = stock_domain::canonical::DART_LIST_RECEIPTS_DATASET;
/// The macro schedule's source family (`stockbot_io.jobs.ingest_macro_schedule`).
pub const MACRO_SOURCE: &str = "macro_releases";
/// The `kr_status` feature set.
pub const STATUS_SET: &str = "kr_status";

/// The `kr_status` fields, in [`REQUIRED_FIELDS`] order, as feature ids.
pub fn status_feature(field: &str) -> String {
    format!("{STATUS_SET}__{field}")
}

/// The screener input tags a producer decides: `(set, feature name, tag,
/// markets whose variant is adopted)`. The US short tag is the FINRA variant
/// (`short_cover_finra`, `DEGRADED`), whose adoption is an owner decision
/// (`plan/DAT.md` DAT-24): it is not read, and the US tag stays undecided.
/// The two short-surge tags (DAT-27, KR) are observed only: no screener gate
/// reads them; they reach the candidate tags and tag edge.
pub const SCREEN_TAGS: [(&str, &str, &str, &[MarketId]); 7] = [
    (
        "scrin_fund",
        "fund_quality_strong",
        stock_data::screen::screeners::tags::FUND_QUALITY_STRONG,
        &[MarketId::Kr, MarketId::Us],
    ),
    (
        "scrin_fund",
        "sue_premium",
        stock_data::screen::screeners::tags::SUE_PREMIUM,
        &[MarketId::Kr, MarketId::Us],
    ),
    (
        "scrin_flow",
        "supply_streak",
        stock_data::screen::screeners::tags::SUPPLY_STREAK,
        &[MarketId::Kr],
    ),
    (
        "scrin_flow",
        "supply_accel",
        stock_data::screen::screeners::tags::SUPPLY_ACCEL,
        &[MarketId::Kr],
    ),
    (
        "scrin_short",
        "short_cover",
        stock_data::screen::screeners::tags::SHORT_COVER,
        &[MarketId::Kr],
    ),
    (
        "scrin_short",
        "short_surge",
        stock_data::screen::screeners::tags::SHORT_SURGE_RISK,
        &[MarketId::Kr],
    ),
    (
        "scrin_short",
        "short_surge_proxy",
        stock_data::screen::screeners::tags::SHORT_SURGE_PROXY,
        &[MarketId::Kr],
    ),
];

/// The `scrin_select` fields the runner reads (module doc, "Selection
/// quality"): the judged session (`YYYYMMDD`) and the two rule verdicts (1/0,
/// `MISSING` = undecided).
pub const SELECT_FIELDS: [&str; 6] = [
    "session",
    "rule_a_trend_cash",
    "rule_b_high_value",
    "d3f_hit",
    "dd756",
    "op_profit_pos",
];

/// The KR flow feature sets (SB-64, `kr_flow.rs`): the program trading and the short sales.
pub const FLOW_SETS: [&str; 2] = ["kr_pgm_stk", "kr_ssts"];
/// Their features the runner keeps (`kr_flow.rs`, "The rows").
pub const FLOW_FEATURES: [&str; 4] = [
    super::kr_flow::PROGRAM_NET_VALUE_FEATURE,
    super::kr_flow::PROGRAM_TRADED_VALUE_FEATURE,
    super::kr_flow::SHORT_QTY_FEATURE,
    super::kr_flow::SHORT_VOLUME_FEATURE,
];

/// `scrin_select__<field>`.
fn select_feature(field: &str) -> String {
    format!("{SET_SELECT}__{field}")
}

/// `scrin_story__<field>` (FLOW-1018 §1-3, KR and US).
fn story_feature(field: &str) -> String {
    format!("{SET_STORY}__{field}")
}

/// `scrin_junk__<field>` (FLOW-1018 §1-1, KR and US).
fn junk_feature(field: &str) -> String {
    format!("{SET_JUNK}__{field}")
}

/// A `YYYYMMDD` row value as its date.
fn yyyymmdd_date(value: Option<f64>) -> Option<NaiveDate> {
    value
        .filter(|v| v.fract() == 0.0)
        .and_then(|v| NaiveDate::parse_from_str(&format!("{}", v as i64), "%Y%m%d").ok())
}

/// Where a story run starts ([`LakeInputs::story_run`]).
struct StoryAnchor<'a> {
    /// The instrument's feature rows, by feature.
    fields: &'a BTreeMap<String, Vec<Observation>>,
    /// The run's `session` row.
    anchor: Observation,
    /// The session it states.
    session: NaiveDate,
}

/// The `<component>_cause` row naming why a value field of a story run is `MISSING` — the
/// producer's own table (`stock_analysis::story_inputs::cause_field`, which the grade fill
/// reads too).
fn story_cause_field(field: &str) -> Option<&'static str> {
    stock_analysis::story_inputs::cause_field(field)
}

/// The scan setup facts set (module doc, "Scan setup facts").
pub const SETUP_SET: &str = "scan_setup";
/// The `feature_version` major this reader knows (§19: `1.1.0` since setup
/// rule `.3`, the major unchanged); a row of another major is not read.
const SETUP_MAJOR: &str = "1.";

/// One fired setup's three flags in one run; `None` = no row or `MISSING`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct SetupFlags {
    bucket: Option<f64>,
    proximity_ok: Option<f64>,
    observe_only: Option<f64>,
}

/// What one producer run (one `ts_ns`) said of one instrument.
#[derive(Clone, Debug, Default, PartialEq)]
struct SetupRun {
    /// The latest admission instant of its rows.
    knowable_ns: i64,
    /// `scan_setup__as_of` (`YYYYMMDD`); `None` = no row or `MISSING`.
    as_of: Option<f64>,
    /// `scan_setup__scanned`: `None` = no row, `Some(None)` = `MISSING`.
    scanned: Option<Option<f64>>,
    /// [`SETUP_TIMINGS`] index → flags.
    setups: BTreeMap<usize, SetupFlags>,
    /// Setup ids the vocabulary does not list.
    unlisted: BTreeSet<String>,
}

/// One of [`SetupFlags`].
#[derive(Clone, Copy)]
enum FlagName {
    Bucket,
    ProximityOk,
    ObserveOnly,
}

impl SetupFlags {
    fn slot(&mut self, name: FlagName) -> &mut Option<f64> {
        match name {
            FlagName::Bucket => &mut self.bucket,
            FlagName::ProximityOk => &mut self.proximity_ok,
            FlagName::ObserveOnly => &mut self.observe_only,
        }
    }
}

/// Which part of a run one `scan_setup` row states.
enum SetupField {
    AsOf,
    Scanned,
    Flag(usize, FlagName),
    Unlisted(String),
    /// A line or score: not kept.
    Skipped,
}

fn setup_field(feature_id: &str, pairs: &HashMap<String, usize>) -> Option<SetupField> {
    let rest = feature_id.strip_prefix(SETUP_SET)?.strip_prefix("__")?;
    Some(match rest {
        "as_of" => SetupField::AsOf,
        "scanned" => SetupField::Scanned,
        _ => {
            let (id, field) = rest.split_once("__")?;
            let Some(&pair) = pairs.get(id) else {
                return Some(SetupField::Unlisted(id.to_owned()));
            };
            match field {
                "bucket" => SetupField::Flag(pair, FlagName::Bucket),
                "proximity_ok" => SetupField::Flag(pair, FlagName::ProximityOk),
                "observe_only" => SetupField::Flag(pair, FlagName::ObserveOnly),
                _ => SetupField::Skipped,
            }
        }
    })
}

/// The `scan_setup` runs of one partition's batches: master id → `ts_ns` →
/// run, rows before `oldest` left out.
fn setup_runs(
    batches: &[RecordBatch],
    oldest: i64,
) -> Result<HashMap<String, BTreeMap<i64, SetupRun>>, String> {
    let pairs: HashMap<String, usize> = SETUP_TIMINGS
        .iter()
        .enumerate()
        .map(|(index, (setup, timing))| (fact_id(setup, *timing), index))
        .collect();
    let mut runs: HashMap<String, BTreeMap<i64, SetupRun>> = HashMap::new();
    for batch in batches {
        // One batch at a time: the borrowed rows of a whole month are not held.
        let rows = feature_rows(std::slice::from_ref(batch)).map_err(|e| e.to_string())?;
        for row in rows {
            if row.ts_ns < oldest || !row.feature_version.starts_with(SETUP_MAJOR) {
                continue;
            }
            let Some(field) = setup_field(row.feature_id, &pairs) else {
                continue;
            };
            if matches!(field, SetupField::Skipped) {
                continue;
            }
            let value = match row.quality {
                "MISSING" | "UNSUPPORTED" => None,
                _ => row.value.or_else(|| {
                    row.value_raw.map(|raw| {
                        raw as f64 / 10_f64.powi(i32::from(row.value_scale.unwrap_or(0)))
                    })
                }),
            };
            let run = runs
                .entry(row.instrument_id.to_owned())
                .or_default()
                .entry(row.ts_ns)
                .or_default();
            run.knowable_ns = run
                .knowable_ns
                .max(feature_knowable_ns(row.available_at_ns));
            match field {
                SetupField::AsOf => run.as_of = value,
                SetupField::Scanned => run.scanned = Some(value),
                SetupField::Flag(pair, name) => {
                    *run.setups.entry(pair).or_default().slot(name) = value;
                }
                SetupField::Unlisted(id) => {
                    run.unlisted.insert(id);
                }
                SetupField::Skipped => {}
            }
        }
    }
    Ok(runs)
}

/// A flag of a fired setup: 1 or 0, else `None`.
fn flag(value: Option<f64>) -> Option<bool> {
    match value {
        Some(1.0) => Some(true),
        Some(0.0) => Some(false),
        _ => None,
    }
}

/// One observation of one feature of one instrument.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Observation {
    /// The instant the value describes (`ts_ns`).
    ts_ns: i64,
    /// When the runner may read it (module doc).
    knowable_ns: i64,
    /// The value; `None` = a `MISSING` row (the producer could not decide).
    value: Option<f64>,
}

/// One polled filing, as knowable.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Polled {
    filing: PolledFiling,
    revision: u32,
}

/// Why no designation observation is read (`LakeInputs::designation_fields`).
enum DesignationMiss {
    /// No features lake, or no master id for the instrument.
    NoSource(String),
    /// No knowable observation since the session began.
    NoObservation(String),
}

/// One SEC `submissions` read of a filer (`sec_fetch_receipts.v1`, SB-54): what it covered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecReceipt {
    /// Immutable identity.
    pub receipt_id: String,
    /// When the response was received.
    pub fetched_at_ns: i64,
    /// The oldest acceptance in `filings.recent`; `None` = the list was empty.
    pub recent_from_ns: Option<i64>,
    /// Older filings sit in pages the read did not open.
    pub truncated: bool,
    /// The window start the read asked for (US date): nothing accepted before it reaches the
    /// events (af f8a77857e).
    pub since: NaiveDate,
    /// Our commit of it: usable from then on.
    pub knowable_ns: i64,
}

/// One complete read of a KST day's DART filing list (`dart_list_receipts.v1`): the day and
/// through when it was read whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListReceipt {
    /// Immutable identity.
    pub receipt_id: String,
    /// The KST day whose list was read.
    pub list_date: NaiveDate,
    /// The first page's response: the read covers the list through it.
    pub fetched_at_ns: i64,
    /// Our commit of it: usable from then on.
    pub knowable_ns: i64,
}

/// What one market holds.
#[derive(Default)]
struct MarketInputs {
    /// master id → feature id → observations, by `ts_ns`.
    features: HashMap<String, BTreeMap<String, Vec<Observation>>>,
    /// master id → its polled filings.
    polled: HashMap<String, Vec<Polled>>,
    /// master id → the ticker its DART filings name (`stock_code`, KR).
    tickers: HashMap<String, String>,
    /// master id → its SEC fetch receipts (US, SB-54).
    receipts: HashMap<String, Vec<SecReceipt>>,
    /// The DART day-list receipts (KR, market-wide).
    list_receipts: Vec<ListReceipt>,
    /// master id → `scan_setup` runs by `ts_ns` (module doc, "Scan setup facts").
    setups: HashMap<String, BTreeMap<i64, SetupRun>>,
    /// The market's committed symbol master (module doc, "Identity").
    master: Option<SymbolMaster>,
    /// Local date the resolver was loaded on.
    resolver_day: Option<NaiveDate>,
    /// KR: `company_news.v1` partition → ticker → its held rows (module doc, "KR story news").
    news: BTreeMap<String, HashMap<String, Vec<stock_analysis::story_inputs::HeldNews>>>,
    /// KR: when the news partitions were last read (the store's clock of
    /// `stock_analysis::story_inputs::kr_news_tone`).
    news_read_ns: Option<i64>,
    /// KR: the news relevance dictionary and the Seoul day it was read.
    listed: Option<(NaiveDate, stock_analysis::news_relevance::ListedNames)>,
}

/// The designation of an instrument at an instant (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesignationReading {
    /// The KRX designation decides (blocked or clear), from the observation
    /// at `observed_ns`.
    Decided {
        designation: Designation,
        observed_ns: i64,
    },
    /// Nothing decides: why.
    Unknown(String),
}

/// The runner's lake inputs (module doc). A cache over the lake: every answer
/// is a function of the rows and the instant asked.
#[derive(Default)]
pub struct LakeInputs {
    /// The canonical lake (events, symbol master); `None` reads no event.
    canonical: Option<PathBuf>,
    /// The features lake (`data/lake/features`); `None` reads no feature.
    features: Option<PathBuf>,
    /// The analysis lake (`data/lake/analysis`, KR story news); `None` reads no KR news (module
    /// doc, "KR story news").
    analysis: Option<PathBuf>,
    markets: BTreeMap<&'static str, MarketInputs>,
    /// The macro schedule, every market's.
    schedule: Vec<ScheduleRow>,
    /// `dataset/partition` → the generation read.
    read: BTreeMap<String, u64>,
    /// 2026-10-28: the grade fill's per-symbol records by market ([`LakeInputs::grade_record`]).
    grade_records: BTreeMap<&'static str, GradeRecordBook>,
    /// The AI selection files by market (module doc, "AI selection").
    ai_selection: BTreeMap<&'static str, AiSelectionBook>,
    /// OVERHAUL-1103 O-17: each market's earnings events file (`earnings_events.v1`) with its
    /// modified time, and the modified time that last failed to read.
    earnings: BTreeMap<&'static str, EarningsBook>,
    /// O-30e: the KR DS005 decisions already said unjudged (`KR_CASH_MERGER_UNJUDGED`), by event id.
    kr_unjudged: BTreeSet<String>,
}

/// O-30e: days of KR DS005 merger and share exchange decisions read for the cash-merger mark — a
/// merger takes months to close, past the A11 window ([`POLL_HISTORY_DAYS`]).
pub const KR_DECISION_DAYS: i64 = 400;
/// O-30e: the source of the KR DS005 rows (`events` `source_id`).
pub const DS005_SOURCE_KR: &str = "dart_ds005";

/// One market's earnings events file as last read (OVERHAUL-1103 O-17): read again only when its
/// modified time moved; one that does not parse keeps what was read before and is said once.
#[derive(Default)]
struct EarningsBook {
    file: Option<(std::time::SystemTime, EarningsFile)>,
    failed: Option<std::time::SystemTime>,
}

/// One market's AI selection files as last read (module doc, "AI selection"): each session's
/// file with its modified time, and the modified time of each session's file that last failed
/// to read (not read again, nor said again, until its modified time moves).
#[derive(Default)]
struct AiSelectionBook {
    files: BTreeMap<NaiveDate, (std::time::SystemTime, AiSelectionFile)>,
    failed: BTreeMap<NaiveDate, std::time::SystemTime>,
}

/// One market's grade-fill records as last read (2026-10-28, `stock-analysis grade-inputs`,
/// `<data>/state/grade_inputs/<M>-<day>.records.json`): each file read with its modified time, and
/// the newest record of every symbol over them.
#[derive(Default)]
struct GradeRecordBook {
    files: BTreeMap<
        PathBuf,
        (
            std::time::SystemTime,
            stock_analysis::grade_inputs::RecordDay,
        ),
    >,
}

/// How many market-local days back the grade-fill record files are read (the evening chain writes
/// the day before the session it plans; a weekend and a holiday before it) [U].
const GRADE_RECORD_DAYS: u64 = 4;

/// A grade-fill record as the planner reads it ([`StockGradeRecord`]): the grade with its basis
/// (the items present or fetched, the missing ones with their causes, the coverage), or the record's
/// cause; a grade the strategy does not spell, or one without its story score, is no grade
/// (`GRADE_RECORD_UNREADABLE`).
fn stock_grade_record(
    record: &stock_analysis::grade_inputs::GradeRecord,
) -> stock_strategy::playbook::profile::StockGradeRecord {
    use stock_analysis::grade_inputs::{MISSING, grade_table};
    use stock_strategy::playbook::profile::{GradeBasis, Graded, StockGrade, StockGradeRecord};
    // Both markets' grade tables hold the same items; the record's own market names its table.
    let table = MarketId::from_code(&record.market).map_or(&[][..], grade_table);
    let id_of = |item: &str| table.iter().map(|row| row.id).find(|id| *id == item);
    let mut basis = GradeBasis {
        weight_used_ppm: record.coverage_ppm.unwrap_or(0),
        ..GradeBasis::default()
    };
    for item in &record.items {
        let Some(id) = id_of(&item.item) else {
            continue;
        };
        if item.state == MISSING {
            basis
                .missing
                .push((id, item.cause.clone().unwrap_or_else(|| MISSING.to_owned())));
        } else {
            basis.used.push(id);
        }
    }
    let graded = match (
        record.grade.as_deref().and_then(StockGrade::from_code),
        record.story_ppm,
        &record.ungraded,
    ) {
        (Some(grade), Some(story_ppm), _) => Graded::Grade {
            grade,
            story_ppm,
            basis,
        },
        (None, _, Some(cause)) if record.grade.is_none() => Graded::Ungraded {
            cause: cause.clone(),
        },
        _ => Graded::Ungraded {
            cause: "GRADE_RECORD_UNREADABLE".to_owned(),
        },
    };
    let story_session = record.story_session.and_then(|yyyymmdd| {
        let (year, rest) = (yyyymmdd / 10_000, yyyymmdd % 10_000);
        NaiveDate::from_ymd_opt(
            i32::try_from(year).ok()?,
            u32::try_from(rest / 100).ok()?,
            u32::try_from(rest % 100).ok()?,
        )
    });
    StockGradeRecord {
        graded,
        story_session,
        as_of_ns: record.as_of_ns,
    }
}

impl core::fmt::Debug for LakeInputs {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LakeInputs")
            .field("canonical", &self.canonical)
            .field("features", &self.features)
            .field("partitions", &self.read.len())
            .field("schedule", &self.schedule.len())
            .finish()
    }
}

fn local_date(market: MarketId, at_ns: i64) -> NaiveDate {
    local_datetime(at_ns, market_tz(market)).date_naive()
}

/// `YYYY-MM` of every UTC month from `first_ns` through `last_ns`.
fn utc_months(first_ns: i64, last_ns: i64) -> Vec<String> {
    let day = |at: i64| chrono::DateTime::from_timestamp_nanos(at).date_naive();
    let (first, last) = (day(first_ns), day(last_ns));
    let mut out = Vec::new();
    let (mut year, mut month) = (first.year(), first.month());
    while (year, month) <= (last.year(), last.month()) {
        out.push(format!("{year:04}-{month:02}"));
        (year, month) = if month == 12 {
            (year + 1, 1)
        } else {
            (year, month + 1)
        };
    }
    out
}

/// The UTC years from `first_ns` through `last_ns`.
fn utc_years(first_ns: i64, last_ns: i64) -> Vec<i32> {
    let year = |at: i64| {
        chrono::DateTime::from_timestamp_nanos(at)
            .date_naive()
            .year()
    };
    (year(first_ns)..=year(last_ns)).collect()
}

fn string_column<'b>(batch: &'b RecordBatch, name: &str) -> Result<&'b StringArray, String> {
    batch
        .column_by_name(name)
        .ok_or_else(|| format!("no column {name}"))?
        .as_any()
        .downcast_ref::<StringArray>()
        .ok_or_else(|| format!("{name} is not Utf8"))
}

fn i64_column<'b>(batch: &'b RecordBatch, name: &str) -> Result<&'b Int64Array, String> {
    batch
        .column_by_name(name)
        .ok_or_else(|| format!("no column {name}"))?
        .as_any()
        .downcast_ref::<Int64Array>()
        .ok_or_else(|| format!("{name} is not Int64"))
}

fn u32_column<'b>(batch: &'b RecordBatch, name: &str) -> Result<&'b UInt32Array, String> {
    batch
        .column_by_name(name)
        .ok_or_else(|| format!("no column {name}"))?
        .as_any()
        .downcast_ref::<UInt32Array>()
        .ok_or_else(|| format!("{name} is not UInt32"))
}

/// One event row's admission instant (module doc).
fn admitted(available: &Int64Array, ingested: &Int64Array, row: usize) -> Option<i64> {
    let ingested = ingested.value(row);
    let available = (!available.is_null(row)).then(|| available.value(row))?;
    Some(
        available
            .max(ingested)
            .saturating_add(EVENT_ADMISSION_DELAY_NS),
    )
}

/// The generation of `dataset/partition` below `root` when it moved since `read` (the
/// generations read, by `dataset/partition`) holds it; `None` when it did not, or nothing is
/// committed.
fn moved_in(
    read: &BTreeMap<String, u64>,
    root: &Path,
    dataset: &str,
    partition: &str,
) -> Result<Option<u64>, String> {
    let dir = layout::partition_dir(root, dataset, partition)
        .map_err(|error| format!("{dataset}/{partition}: {error}"))?;
    let Some(current) =
        layout::read_current(&dir).map_err(|error| format!("{dataset}/{partition}: {error}"))?
    else {
        return Ok(None);
    };
    let key = format!("{dataset}/{partition}");
    Ok((read.get(&key) != Some(&current)).then_some(current))
}

/// Feature partitions read at once, at most ([`LakeInputs::refresh_features`]): each holds its
/// partition's batches and rows (a 2 M-row set month ~0.3 GB) until it is cut to the kept rows.
const FEATURE_READ_THREADS: usize = 3;

/// One row of a feature partition kept by [`feature_partition`].
struct KeptFeature {
    instrument: String,
    feature: String,
    observation: Observation,
}

/// The rows of the features partition `partition` under `root` whose feature is `wanted` and
/// that describe an instant at or after `oldest`, in the read's order, each as the observation
/// [`LakeInputs::refresh_features`] holds; `None` when nothing is committed; `Err` the problem
/// it says.
fn feature_partition(
    root: &Path,
    partition: &str,
    wanted: &BTreeSet<String>,
    oldest: i64,
) -> Result<Option<Vec<KeptFeature>>, String> {
    let batches = match read_committed(root, FEATURES_DATASET, partition) {
        Ok(Some((_, batches))) => batches,
        Ok(None) => return Ok(None),
        Err(error) => return Err(format!("{FEATURES_DATASET}/{partition}: {error}")),
    };
    let rows = feature_rows(&batches)
        .map_err(|error| format!("{FEATURES_DATASET}/{partition}: {error}"))?;
    let kept = rows
        .into_iter()
        .filter(|row| wanted.contains(row.feature_id) && row.ts_ns >= oldest)
        .map(|row| {
            let value = match row.quality {
                "MISSING" | "UNSUPPORTED" => None,
                _ => row.value.or_else(|| {
                    row.value_raw.map(|raw| {
                        raw as f64 / 10_f64.powi(i32::from(row.value_scale.unwrap_or(0)))
                    })
                }),
            };
            KeptFeature {
                instrument: row.instrument_id.to_owned(),
                feature: row.feature_id.to_owned(),
                observation: Observation {
                    ts_ns: row.ts_ns,
                    knowable_ns: feature_knowable_ns(row.available_at_ns),
                    value,
                },
            }
        })
        .collect();
    Ok(Some(kept))
}

impl LakeInputs {
    /// What is held per market (the desk's `OPEN_CENSUS`, DESK-1101-RUN P3-3: the desk's
    /// observed-tags block holds one of these): instruments with features, feature series and
    /// their observations (with `size_of` of an observation), setup runs, polled filings, SEC
    /// receipts, news rows. Counts only — the inner maps' lengths, no row is read.
    pub fn census(&self) -> serde_json::Value {
        let markets: serde_json::Map<String, serde_json::Value> = self
            .markets
            .iter()
            .map(|(market, inputs)| {
                let (mut series, mut observations) = (0_usize, 0_usize);
                for by_feature in inputs.features.values() {
                    series += by_feature.len();
                    observations += by_feature.values().map(Vec::len).sum::<usize>();
                }
                let news: usize = inputs
                    .news
                    .values()
                    .flat_map(HashMap::values)
                    .map(Vec::len)
                    .sum();
                (
                    (*market).to_string(),
                    serde_json::json!({
                        "instruments": inputs.features.len(),
                        "feature_series": series,
                        "observations": observations,
                        "observation_bytes": observations * size_of::<Observation>(),
                        "setup_runs": inputs.setups.values().map(BTreeMap::len).sum::<usize>(),
                        "polled": inputs.polled.values().map(Vec::len).sum::<usize>(),
                        "receipts": inputs.receipts.values().map(Vec::len).sum::<usize>(),
                        "list_receipts": inputs.list_receipts.len(),
                        "news_rows": news,
                    }),
                )
            })
            .collect();
        serde_json::Value::Object(markets)
    }

    /// Inputs read from the canonical lake `canonical` (events, symbol
    /// master) and the features lake `features`; nothing is read until
    /// [`LakeInputs::refresh`].
    pub fn from_lake(canonical: Option<PathBuf>, features: Option<PathBuf>) -> LakeInputs {
        LakeInputs {
            canonical,
            features,
            ..LakeInputs::default()
        }
    }

    /// The analysis lake the KR story news is read from (module doc, "KR story news").
    pub fn with_analysis_lake(mut self, analysis: Option<PathBuf>) -> LakeInputs {
        self.analysis = analysis;
        self
    }

    /// The analysis lake read: the one named, never a guess beside another lake.
    fn analysis_root(&self) -> Option<PathBuf> {
        self.analysis.clone()
    }

    /// Whether a features lake is named.
    pub fn reads_features(&self) -> bool {
        self.features.is_some()
    }

    /// Reads again every partition of the windows ending at `now_ns` whose
    /// committed generation moved (module doc, "Reading"), and reloads a
    /// market's symbol master once per local day. `Err` names what could not
    /// be read; what was read stays.
    pub fn refresh(&mut self, markets: &[MarketId], now_ns: i64) -> Result<(), String> {
        let mut problems: Vec<String> = Vec::new();
        if let Err(problem) = self.refresh_screen(markets, now_ns) {
            problems.push(problem);
        }
        for &market in markets {
            if market == MarketId::Kr
                && let Err(problem) = self.refresh_polled(now_ns)
            {
                problems.push(problem);
            }
            if market == MarketId::Kr
                && let Err(problem) = self.refresh_list_receipts(now_ns)
            {
                problems.push(problem);
            }
            if market == MarketId::Kr
                && let Err(problem) = self.refresh_kr_decisions(now_ns)
            {
                problems.push(problem);
            }
            if market == MarketId::Us
                && let Err(problem) = self.refresh_us_filings(now_ns)
            {
                problems.push(problem);
            }
        }
        if let Err(problem) = self.refresh_schedule(now_ns) {
            problems.push(problem);
        }
        for &market in markets {
            if let Err(problem) = self.refresh_grade_records(market, now_ns) {
                problems.push(problem);
            }
            if let Err(problem) = self.refresh_ai_selection(market, now_ns) {
                problems.push(problem);
            }
            if let Err(problem) = self.refresh_earnings(market) {
                problems.push(problem);
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }

    /// The repo data root's `state` (the features lake's `<data>/lake/features` two levels up —
    /// the data jobs write there, never under the install's state); `None` without a features
    /// lake.
    fn data_state(&self) -> Option<PathBuf> {
        self.features
            .as_deref()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .map(|data| data.join("state"))
    }

    /// The grade-fill record files of `market`'s last [`GRADE_RECORD_DAYS`] local days under the
    /// repo data root's `state/grade_inputs` ([`LakeInputs::data_state`]), each read again only
    /// when its modified time moved; a file that does not read keeps what was read before and says
    /// so.
    fn refresh_grade_records(&mut self, market: MarketId, now_ns: i64) -> Result<(), String> {
        let Some(state) = self.data_state() else {
            return Ok(());
        };
        let today = local_date(market, now_ns);
        let book = self.grade_records.entry(market.code()).or_default();
        let mut problems = Vec::new();
        let mut wanted = BTreeSet::new();
        for back in 0..=GRADE_RECORD_DAYS {
            let Some(day) = today.checked_sub_days(chrono::Days::new(back)) else {
                continue;
            };
            let path = stock_analysis::grade_inputs::records_path(
                &state,
                market,
                &day.format("%Y-%m-%d").to_string(),
            );
            wanted.insert(path.clone());
            let Ok(modified) = std::fs::metadata(&path).and_then(|meta| meta.modified()) else {
                book.files.remove(&path);
                continue;
            };
            if book
                .files
                .get(&path)
                .is_some_and(|(held, _)| *held == modified)
            {
                continue;
            }
            match stock_analysis::grade_inputs::read_records(&path) {
                Ok(Some(records)) => {
                    book.files.insert(path, (modified, records));
                }
                Ok(None) => {
                    book.files.remove(&path);
                }
                Err(error) => problems.push(format!("GRADE_RECORDS_UNREADABLE {error}")),
            }
        }
        book.files.retain(|path, _| wanted.contains(path));
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }

    /// `ticker`'s newest batch grade-fill record of `market` (a desk request's never — 11-03) judged at or
    /// before `at_ns` (2026-10-28 — the
    /// planner prefers it to the story run's grade when it judges a session no older,
    /// `StockGradeRecord::supersedes`); `None` when no file read holds one.
    pub fn grade_record(
        &self,
        market: MarketId,
        ticker: &str,
        at_ns: i64,
    ) -> Option<stock_strategy::playbook::profile::StockGradeRecord> {
        self.grade_records
            .get(market.code())?
            .files
            .values()
            .filter_map(|(_, day)| day.records.get(ticker))
            // A desk request's record never moves an admission (정민님 2026-11-03).
            .filter(|record| record.trigger == stock_analysis::grade_inputs::TRIGGER_BATCH)
            // A record cut on another table than the market's current one (a US record before
            // `stock-grade.2026-11-03.1`) decides nothing: the run's own card does.
            .filter(|record| stock_analysis::grade_inputs::record_is_current(record, market))
            .filter(|record| record.as_of_ns <= at_ns)
            .max_by_key(|record| record.as_of_ns)
            .map(stock_grade_record)
    }

    /// The AI selection files of `market` (module doc, "AI selection"): its local dates from
    /// `now_ns`'s through `runner.rs` `SESSION_SEARCH_DAYS` on, under the data root's
    /// `state/ai_selection`, each read again only when its modified time moved. A file gone is no
    /// reading; one that does not read, or that names another market or session than its path,
    /// keeps what was read of it before and says so (`AI_SELECTION_UNREADABLE`) — once for that
    /// modified time: the failed time is held and the file is not read or said again until it
    /// moves (2026-11-02 audit: an unreadable file was read and logged at every refresh).
    fn refresh_ai_selection(&mut self, market: MarketId, now_ns: i64) -> Result<(), String> {
        use stock_strategy::playbook::ai_selection::file_path;
        let Some(state) = self.data_state() else {
            return Ok(());
        };
        let today = local_date(market, now_ns);
        let book = self.ai_selection.entry(market.code()).or_default();
        let mut problems = Vec::new();
        let mut wanted = BTreeSet::new();
        for ahead in 0..=super::runner::SESSION_SEARCH_DAYS {
            let Some(day) = today.checked_add_days(chrono::Days::new(ahead)) else {
                continue;
            };
            wanted.insert(day);
            let session = day.format("%Y-%m-%d").to_string();
            let path = file_path(&state, market.code(), &session);
            let Ok(modified) = std::fs::metadata(&path).and_then(|meta| meta.modified()) else {
                book.files.remove(&day);
                book.failed.remove(&day);
                continue;
            };
            if book
                .files
                .get(&day)
                .is_some_and(|(held, _)| *held == modified)
                || book.failed.get(&day) == Some(&modified)
            {
                continue;
            }
            let read = std::fs::read_to_string(&path)
                .map_err(|error| error.to_string())
                .and_then(|text| AiSelectionFile::parse(&text))
                .and_then(|file| {
                    if file.market != market.code() || file.session != session {
                        Err(format!(
                            "the file names {} {}, its path {} {session}",
                            file.market,
                            file.session,
                            market.code()
                        ))
                    } else {
                        Ok(file)
                    }
                });
            match read {
                Ok(file) => {
                    book.failed.remove(&day);
                    book.files.insert(day, (modified, file));
                }
                Err(error) => {
                    book.failed.insert(day, modified);
                    problems.push(format!(
                        "AI_SELECTION_UNREADABLE {}: {error}",
                        path.display()
                    ));
                }
            }
        }
        book.files.retain(|day, _| wanted.contains(day));
        book.failed.retain(|day, _| wanted.contains(day));
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }

    /// What `market`'s AI selection file of `session` (the runner's session of the decision,
    /// `runner.rs` `session_of`) says of `ticker` at `at_ns` — the rows decided at or before it
    /// (`AiSelectionFile::reading`); `None` when no file of that session was read.
    pub fn ai_reading(
        &self,
        market: MarketId,
        session: NaiveDate,
        ticker: &str,
        at_ns: i64,
    ) -> Option<AiReading> {
        let (_, file) = self.ai_selection.get(market.code())?.files.get(&session)?;
        Some(file.reading(ticker, at_ns))
    }

    /// OVERHAUL-1103 O-17: `market`'s earnings events file (`<state>/earnings_events/<M>.json`,
    /// `stock_strategy::playbook::earnings`), read again only when its modified time moved. A file
    /// gone is no reading (every name then `EARNINGS_FILE_MISSING`); one that does not parse, or
    /// names another market, keeps what was read before and says so once for its modified time
    /// (`EARNINGS_EVENTS_UNREADABLE`).
    fn refresh_earnings(&mut self, market: MarketId) -> Result<(), String> {
        use stock_strategy::playbook::earnings::file_path;
        let Some(state) = self.data_state() else {
            return Ok(());
        };
        let path = file_path(&state, market.code());
        let book = self.earnings.entry(market.code()).or_default();
        let Ok(modified) = std::fs::metadata(&path).and_then(|meta| meta.modified()) else {
            book.file = None;
            book.failed = None;
            return Ok(());
        };
        if book
            .file
            .as_ref()
            .is_some_and(|(held, _)| *held == modified)
            || book.failed == Some(modified)
        {
            return Ok(());
        }
        let read = std::fs::read_to_string(&path)
            .map_err(|error| error.to_string())
            .and_then(|text| EarningsFile::parse(&text))
            .and_then(|file| {
                if file.market == market.code() {
                    Ok(file)
                } else {
                    Err(format!(
                        "the file names {}, its path {}",
                        file.market,
                        market.code()
                    ))
                }
            });
        match read {
            Ok(file) => {
                book.failed = None;
                book.file = Some((modified, file));
                Ok(())
            }
            Err(error) => {
                book.failed = Some(modified);
                Err(format!(
                    "EARNINGS_EVENTS_UNREADABLE {}: {error}",
                    path.display()
                ))
            }
        }
    }

    /// `market`'s earnings events file as last read (OVERHAUL-1103 O-17); `None` = none read.
    #[must_use]
    pub fn earnings_file(&self, market: MarketId) -> Option<&EarningsFile> {
        self.earnings
            .get(market.code())?
            .file
            .as_ref()
            .map(|(_, file)| file)
    }

    /// [`LakeInputs::refresh`] of what the candidate tags read — the symbol
    /// master, the feature sets and the scan setup facts — without the events
    /// and the macro schedule: the desk's observed tags read the instrument
    /// through it with the runner's own readers.
    pub fn refresh_screen(&mut self, markets: &[MarketId], now_ns: i64) -> Result<(), String> {
        let mut problems: Vec<String> = Vec::new();
        for &market in markets {
            if let Err(problem) = self.refresh_master(market, now_ns) {
                problems.push(problem);
            }
            if let Err(problem) = self.refresh_features(market, now_ns) {
                problems.push(problem);
            }
            if let Err(problem) = self.refresh_setups(market, now_ns) {
                problems.push(problem);
            }
            if market == MarketId::Kr
                && let Err(problem) = self.refresh_kr_news(now_ns)
            {
                problems.push(problem);
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }

    fn refresh_master(&mut self, market: MarketId, now_ns: i64) -> Result<(), String> {
        let Some(root) = self.canonical.clone() else {
            return Ok(());
        };
        let today = local_date(market, now_ns);
        let held = self.markets.entry(market.code()).or_default();
        if held.resolver_day == Some(today) {
            return Ok(());
        }
        let master = stock_symbol::arrow_io::load_committed(&root, market)
            .map_err(|error| format!("symbol master {}: {error}", market.code()))?;
        held.master = Some(master);
        held.resolver_day = Some(today);
        Ok(())
    }

    /// The generation of `dataset/partition` below `root` when it moved since
    /// it was read; `None` when it did not, or nothing is committed.
    fn moved(&self, root: &Path, dataset: &str, partition: &str) -> Result<Option<u64>, String> {
        moved_in(&self.read, root, dataset, partition)
    }

    /// KR story news (module doc): the relevance dictionary once a Seoul day (a new one reads every
    /// partition again), each `company_news.v1` KR partition of the window whose generation moved,
    /// a partition gone (retired under the terms, then collected) dropped.
    fn refresh_kr_news(&mut self, now_ns: i64) -> Result<(), String> {
        use stock_analysis::company_news::{KR, partition, read_partition};
        use stock_lake::analysis_schema::COMPANY_NEWS_DATASET;
        let Some(root) = self.analysis_root() else {
            return Ok(());
        };
        if !root.is_dir() {
            return Ok(());
        }
        let today = local_date(MarketId::Kr, now_ns);
        let stale = self
            .markets
            .get(MarketId::Kr.code())
            .and_then(|held| held.listed.as_ref())
            .is_none_or(|(day, _)| *day != today);
        if stale {
            let day = stock_analysis::time::date32(today);
            let rows = stock_analysis::compute::read_references(
                &root,
                "KR",
                &stock_analysis::compute::reference_months(day, day),
            )
            .map_err(|error| format!("instrument_reference KR: {error}"))?;
            let names = stock_analysis::news_relevance::ListedNames::from_references(&rows, now_ns);
            self.read
                .retain(|key, _| !key.starts_with(&format!("{COMPANY_NEWS_DATASET}/")));
            let held = self.markets.entry(MarketId::Kr.code()).or_default();
            held.news.clear();
            held.listed = Some((today, names));
        }
        let names = self
            .markets
            .get(MarketId::Kr.code())
            .and_then(|held| held.listed.as_ref())
            .map(|(_, names)| names.clone())
            .unwrap_or_default();
        let back = i64::from(
            stock_analysis::screen_sources::NAVER_ITEM_DAYS
                + stock_analysis::story_inputs::NEWS_MAX_GAP_DAYS
                + 2,
        );
        let months = utc_months(now_ns - back * DAY_NS, now_ns + DAY_NS);
        let mut problems = Vec::new();
        for month in &months {
            for bucket in 0..stock_analysis::statements::BUCKETS {
                let name = partition(KR, month, bucket);
                let key = format!("{COMPANY_NEWS_DATASET}/{name}");
                let generation = match self.moved(&root, COMPANY_NEWS_DATASET, &name) {
                    Ok(Some(generation)) => generation,
                    Ok(None) => {
                        let gone = layout::partition_dir(&root, COMPANY_NEWS_DATASET, &name)
                            .ok()
                            .is_some_and(|dir| matches!(layout::read_current(&dir), Ok(None)));
                        if gone && self.read.remove(&key).is_some() {
                            self.markets
                                .entry(MarketId::Kr.code())
                                .or_default()
                                .news
                                .remove(&name);
                        }
                        continue;
                    }
                    Err(problem) => {
                        problems.push(problem);
                        continue;
                    }
                };
                match read_partition(&root, KR, month, bucket) {
                    Ok(rows) => {
                        let by_ticker = stock_analysis::story_inputs::held_news(&rows, &names);
                        self.markets
                            .entry(MarketId::Kr.code())
                            .or_default()
                            .news
                            .insert(name, by_ticker);
                        self.read.insert(key, generation);
                    }
                    Err(error) => problems.push(format!("{key}: {error}")),
                }
            }
        }
        let held = self.markets.entry(MarketId::Kr.code()).or_default();
        held.news
            .retain(|name, _| months.iter().any(|m| name.contains(&format!("month={m}/"))));
        held.news_read_ns = Some(now_ns);
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }

    /// The KR story news columns of `ticker` at `at_ns` (module doc, "KR story news"): `ns_as_of`,
    /// `ns_good_3d` · `ns_bad_3d` · `ns_neutral_3d` and `ns_tone_rule`, each value or its cause.
    fn kr_news_columns(&self, ticker: &str, at_ns: i64) -> Vec<(String, Result<f64, String>)> {
        use stock_analysis::story_inputs::{Cause, kr_news_tone};
        let held = self.markets.get(MarketId::Kr.code());
        let read_ns = held.and_then(|held| held.news_read_ns);
        let tone = match (self.analysis_root().filter(|root| root.is_dir()), read_ns) {
            (Some(_), Some(read_ns)) => {
                let bucket = stock_analysis::statements::bucket_of(ticker);
                let suffix = format!("/bucket={bucket:02}");
                let mine: Vec<stock_analysis::story_inputs::HeldNews> = held
                    .into_iter()
                    .flat_map(|held| held.news.iter())
                    .filter(|(name, _)| name.ends_with(&suffix))
                    .filter_map(|(_, by_ticker)| by_ticker.get(ticker))
                    .flatten()
                    .copied()
                    .collect();
                kr_news_tone(&mine, at_ns, read_ns)
            }
            _ => stock_analysis::story_inputs::NewsTone {
                recent: Err(Cause::SourceNotActive),
                base: Err(Cause::SourceNotActive),
                as_of: None,
            },
        };
        stock_analysis::story_inputs::kr_news_columns(&tone)
    }

    fn refresh_features(&mut self, market: MarketId, now_ns: i64) -> Result<(), String> {
        let Some(root) = self.features.clone() else {
            return Ok(());
        };
        let oldest = now_ns.saturating_sub(FEATURE_HISTORY_DAYS * DAY_NS);
        let mut sets: BTreeSet<&str> = SCREEN_TAGS
            .iter()
            .filter(|(_, _, _, adopted)| adopted.contains(&market))
            .map(|(set, _, _, _)| *set)
            .collect();
        if market == MarketId::Kr {
            sets.insert(STATUS_SET);
            sets.insert(SET_SELECT);
            sets.extend(FLOW_SETS);
        }
        // FLOW-1018 §1-3: the story's measured inputs, both markets; §1-1: the junk filter's
        // verdicts, both markets.
        sets.insert(SET_STORY);
        sets.insert(SET_JUNK);
        let wanted: BTreeSet<String> = SCREEN_TAGS
            .iter()
            .filter(|(_, _, _, adopted)| adopted.contains(&market))
            .map(|(set, name, _, _)| format!("{set}__{name}"))
            .chain(
                (market == MarketId::Kr)
                    .then(|| REQUIRED_FIELDS.iter().map(|field| status_feature(field)))
                    .into_iter()
                    .flatten(),
            )
            .chain(
                (market == MarketId::Kr)
                    .then(|| SELECT_FIELDS.iter().map(|field| select_feature(field)))
                    .into_iter()
                    .flatten(),
            )
            .chain(
                (market == MarketId::Kr)
                    .then(|| FLOW_FEATURES.iter().map(|feature| (*feature).to_owned()))
                    .into_iter()
                    .flatten(),
            )
            .chain(STORY_FIELDS.iter().map(|field| story_feature(field)))
            .chain(JUNK_FIELDS.iter().map(|field| junk_feature(field)))
            .collect();
        let mut changed = false;
        let mut problems = Vec::new();
        // Every set's partition of every month of the window, in the order they were read one
        // after another, each with its committed generation when it moved. The moved ones are
        // read a round of `FEATURE_READ_THREADS` at a time, each on a thread of its own
        // (DESK-1101 P3-4: a boot read ~16 M feature rows on one thread), and applied here in
        // that order — what the reads one after another apply, their problems in that order.
        let months = utc_months(oldest, now_ns);
        let steps: Vec<(String, Result<Option<u64>, String>)> = sets
            .iter()
            .flat_map(|set| {
                months
                    .iter()
                    .map(move |month| instrument_features_segment(market, set, month))
            })
            .map(|partition| {
                let moved = moved_in(&self.read, &root, FEATURES_DATASET, &partition);
                (partition, moved)
            })
            .collect();
        for round in steps.chunks(FEATURE_READ_THREADS) {
            let to_read: Vec<&String> = round
                .iter()
                .filter(|(_, moved)| matches!(moved, Ok(Some(_))))
                .map(|(partition, _)| partition)
                .collect();
            let mut reads =
                super::lake_intraday::ordered_map(&to_read, to_read.len(), |partition| {
                    feature_partition(&root, partition, &wanted, oldest)
                })
                .into_iter();
            for (partition, moved) in round {
                let generation = match moved {
                    Ok(Some(generation)) => *generation,
                    Ok(None) => continue,
                    Err(problem) => {
                        problems.push(problem.clone());
                        continue;
                    }
                };
                let kept = match reads.next() {
                    Some(Ok(Some(kept))) => kept,
                    Some(Ok(None)) | None => continue,
                    Some(Err(problem)) => {
                        problems.push(problem);
                        continue;
                    }
                };
                let held = self.markets.entry(market.code()).or_default();
                for row in kept {
                    let observations = held
                        .features
                        .entry(row.instrument)
                        .or_default()
                        .entry(row.feature)
                        .or_default();
                    if !observations.contains(&row.observation) {
                        observations.push(row.observation);
                    }
                }
                self.read
                    .insert(format!("{FEATURES_DATASET}/{partition}"), generation);
                changed = true;
            }
        }
        if changed && let Some(held) = self.markets.get_mut(market.code()) {
            for features in held.features.values_mut() {
                for observations in features.values_mut() {
                    observations.retain(|o| o.ts_ns >= oldest);
                    observations.sort_by_key(|o| (o.ts_ns, o.knowable_ns));
                }
                features.retain(|_, observations| !observations.is_empty());
            }
            held.features.retain(|_, features| !features.is_empty());
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }

    /// Reads again the `scan_setup` partitions of the history window whose
    /// generation moved (module doc, "Scan setup facts"); a partition with a
    /// row it cannot read is not applied, and is read again at the next probe.
    fn refresh_setups(&mut self, market: MarketId, now_ns: i64) -> Result<(), String> {
        let Some(root) = self.features.clone() else {
            return Ok(());
        };
        let oldest = now_ns.saturating_sub(FEATURE_HISTORY_DAYS * DAY_NS);
        let mut changed = false;
        let mut problems = Vec::new();
        for month in utc_months(oldest, now_ns) {
            let partition = instrument_features_segment(market, SETUP_SET, &month);
            let generation = match self.moved(&root, FEATURES_DATASET, &partition) {
                Ok(Some(generation)) => generation,
                Ok(None) => continue,
                Err(problem) => {
                    problems.push(problem);
                    continue;
                }
            };
            let runs = match read_committed(&root, FEATURES_DATASET, &partition) {
                Ok(Some((_, batches))) => setup_runs(&batches, oldest),
                Ok(None) => continue,
                Err(error) => Err(error.to_string()),
            };
            match runs {
                Ok(runs) => {
                    let held = self.markets.entry(market.code()).or_default();
                    for (id, by_ts) in runs {
                        held.setups.entry(id).or_default().extend(by_ts);
                    }
                    self.read
                        .insert(format!("{FEATURES_DATASET}/{partition}"), generation);
                    changed = true;
                }
                Err(problem) => problems.push(format!("{FEATURES_DATASET}/{partition}: {problem}")),
            }
        }
        if changed && let Some(held) = self.markets.get_mut(market.code()) {
            for runs in held.setups.values_mut() {
                runs.retain(|ts, _| *ts >= oldest);
            }
            held.setups.retain(|_, runs| !runs.is_empty());
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }

    fn refresh_polled(&mut self, now_ns: i64) -> Result<(), String> {
        let Some(root) = self.canonical.clone() else {
            return Ok(());
        };
        let oldest = now_ns.saturating_sub(POLL_HISTORY_DAYS * DAY_NS);
        let mut problems = Vec::new();
        for year in utc_years(oldest, now_ns) {
            let partition = format!("market=KR/source={POLL_SOURCE_KR}/period={year:04}");
            let generation = match self.moved(&root, EVENTS_DATASET, &partition) {
                Ok(Some(generation)) => generation,
                Ok(None) => continue,
                Err(problem) => {
                    problems.push(problem);
                    continue;
                }
            };
            match read_committed(&root, EVENTS_DATASET, &partition) {
                Ok(Some((_, batches))) => match polled_rows(&batches) {
                    Ok(rows) => {
                        let held = self.markets.entry(MarketId::Kr.code()).or_default();
                        for (instrument, ticker, polled) in rows {
                            if !ticker.is_empty() {
                                held.tickers.insert(instrument.clone(), ticker);
                            }
                            let list = held.polled.entry(instrument).or_default();
                            if !list.contains(&polled) {
                                list.push(polled);
                            }
                        }
                        self.read
                            .insert(format!("{EVENTS_DATASET}/{partition}"), generation);
                    }
                    Err(problem) => {
                        problems.push(format!("{EVENTS_DATASET}/{partition}: {problem}"))
                    }
                },
                Ok(None) => {}
                Err(error) => problems.push(format!("{EVENTS_DATASET}/{partition}: {error}")),
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }

    /// SB-54: the US SEC 8-Ks over the poll window and the filers' fetch receipts of the last
    /// [`RECEIPT_DAYS`] US days (`sec_fetch_receipts.v1`, af).
    fn refresh_us_filings(&mut self, now_ns: i64) -> Result<(), String> {
        let Some(root) = self.canonical.clone() else {
            return Ok(());
        };
        let oldest = now_ns.saturating_sub(POLL_HISTORY_DAYS * DAY_NS);
        let mut problems = Vec::new();
        for year in utc_years(oldest, now_ns) {
            self.refresh_sec(&root, year, &mut problems);
        }
        let today = local_datetime(now_ns, market_tz(MarketId::Us)).date_naive();
        for back in 0..RECEIPT_DAYS {
            let Some(day) = today.checked_sub_days(chrono::Days::new(u64::from(back))) else {
                continue;
            };
            self.refresh_receipts(&root, day, &mut problems);
        }
        // Receipts older than the window are not read again.
        let floor = now_ns.saturating_sub(i64::from(RECEIPT_DAYS + 1) * DAY_NS);
        if let Some(held) = self.markets.get_mut(MarketId::Us.code()) {
            for list in held.receipts.values_mut() {
                list.retain(|receipt| receipt.fetched_at_ns >= floor);
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }

    /// The KR DART day-list receipts of the last [`RECEIPT_DAYS`] KST days
    /// (`dart_list_receipts.v1`, partition `market=KR/period=<day>`): what `catalyst_today` reads
    /// the day's list as complete by (`disclosure.rs` "Catalyst coverage").
    fn refresh_list_receipts(&mut self, now_ns: i64) -> Result<(), String> {
        let Some(root) = self.canonical.clone() else {
            return Ok(());
        };
        let mut problems = Vec::new();
        let today = local_date(MarketId::Kr, now_ns);
        for back in 0..RECEIPT_DAYS {
            let Some(day) = today.checked_sub_days(chrono::Days::new(u64::from(back))) else {
                continue;
            };
            let partition = format!("market=KR/period={day}");
            let generation = match self.moved(&root, LIST_RECEIPTS_DATASET, &partition) {
                Ok(Some(generation)) => generation,
                Ok(None) => continue,
                Err(problem) => {
                    problems.push(problem);
                    continue;
                }
            };
            match read_committed(&root, LIST_RECEIPTS_DATASET, &partition) {
                Ok(Some((_, batches))) => {
                    let mut rows = Vec::new();
                    let mut refused = None;
                    for batch in &batches {
                        let read =
                            stock_domain::canonical::visit_dart_list_receipt_rows(batch, |row| {
                                // Date32 = days since 1970-01-01; the row rules checked the date.
                                let Some(list_date) = row
                                    .list_date
                                    .checked_add(719_163)
                                    .and_then(NaiveDate::from_num_days_from_ce_opt)
                                else {
                                    return Ok(());
                                };
                                rows.push(ListReceipt {
                                    receipt_id: row.receipt_id.to_owned(),
                                    list_date,
                                    fetched_at_ns: row.fetched_at_ns,
                                    knowable_ns: row.ingested_at_ns,
                                });
                                Ok(())
                            });
                        if let Err(error) = read {
                            refused = Some(error.to_string());
                            break;
                        }
                    }
                    if let Some(error) = refused {
                        problems.push(format!("{LIST_RECEIPTS_DATASET}/{partition}: {error}"));
                        continue;
                    }
                    let held = self.markets.entry(MarketId::Kr.code()).or_default();
                    for receipt in rows {
                        if !held
                            .list_receipts
                            .iter()
                            .any(|kept| kept.receipt_id == receipt.receipt_id)
                        {
                            held.list_receipts.push(receipt);
                        }
                    }
                    self.read
                        .insert(format!("{LIST_RECEIPTS_DATASET}/{partition}"), generation);
                }
                Ok(None) => {}
                Err(error) => {
                    problems.push(format!("{LIST_RECEIPTS_DATASET}/{partition}: {error}"));
                }
            }
        }
        // Receipts of days older than the window are not read again.
        let floor = today
            .checked_sub_days(chrono::Days::new(u64::from(RECEIPT_DAYS)))
            .unwrap_or(today);
        if let Some(held) = self.markets.get_mut(MarketId::Kr.code()) {
            held.list_receipts
                .retain(|receipt| receipt.list_date > floor);
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }

    /// One US day's `sec_fetch_receipts` partition (SB-54).
    fn refresh_receipts(&mut self, root: &Path, day: NaiveDate, problems: &mut Vec<String>) {
        let partition = format!("market=US/period={day}");
        let generation = match self.moved(root, SEC_RECEIPTS_DATASET, &partition) {
            Ok(Some(generation)) => generation,
            Ok(None) => return,
            Err(problem) => {
                problems.push(problem);
                return;
            }
        };
        match read_committed(root, SEC_RECEIPTS_DATASET, &partition) {
            Ok(Some((_, batches))) => {
                let mut rows = Vec::new();
                for batch in &batches {
                    let read =
                        stock_domain::canonical::visit_sec_fetch_receipt_rows(batch, |row| {
                            // Date32 = days since 1970-01-01; the row rules checked it is a date.
                            let Some(since) = row
                                .since_date
                                .checked_add(719_163)
                                .and_then(NaiveDate::from_num_days_from_ce_opt)
                            else {
                                return Ok(());
                            };
                            rows.push((
                                row.instrument_id.to_owned(),
                                SecReceipt {
                                    receipt_id: row.receipt_id.to_owned(),
                                    fetched_at_ns: row.fetched_at_ns,
                                    recent_from_ns: row.recent_from_ns,
                                    truncated: row.recent_truncated,
                                    since,
                                    knowable_ns: row.ingested_at_ns,
                                },
                            ));
                            Ok(())
                        });
                    if let Err(error) = read {
                        problems.push(format!("{SEC_RECEIPTS_DATASET}/{partition}: {error}"));
                        return;
                    }
                }
                let held = self.markets.entry(MarketId::Us.code()).or_default();
                for (instrument, receipt) in rows {
                    let list = held.receipts.entry(instrument).or_default();
                    if !list
                        .iter()
                        .any(|kept| kept.receipt_id == receipt.receipt_id)
                    {
                        list.push(receipt);
                    }
                }
                self.read
                    .insert(format!("{SEC_RECEIPTS_DATASET}/{partition}"), generation);
            }
            Ok(None) => {}
            Err(error) => problems.push(format!("{SEC_RECEIPTS_DATASET}/{partition}: {error}")),
        }
    }

    /// O-30e: the KR DS005 merger and share exchange decisions of the last [`KR_DECISION_DAYS`]
    /// (`events` `market=KR/period=<year>`, `source_id = dart_ds005`) — each one that pays the
    /// filer's shareholders a fixed cash price a share (`stock_analysis::kr_cash_merger`) joins its
    /// instrument's polled filings as a cash mark (` [MERGER:CASH@15000~2026-07-29]`, filing
    /// `DS005:<id>`), usable from its admission instant (as-of kept); one the words do not decide
    /// is said once (`KR_CASH_MERGER_UNJUDGED`) and marks nothing.
    fn refresh_kr_decisions(&mut self, now_ns: i64) -> Result<(), String> {
        let Some(root) = self.canonical.clone() else {
            return Ok(());
        };
        let oldest = now_ns.saturating_sub(KR_DECISION_DAYS * DAY_NS);
        let mut problems = Vec::new();
        for year in utc_years(oldest, now_ns) {
            let partition = format!("market=KR/period={year:04}");
            let generation = match self.moved(&root, EVENTS_DATASET, &partition) {
                Ok(Some(generation)) => generation,
                Ok(None) => continue,
                Err(problem) => {
                    problems.push(problem);
                    continue;
                }
            };
            let batches = match read_committed(&root, EVENTS_DATASET, &partition) {
                Ok(Some((_, batches))) => batches,
                Ok(None) => continue,
                Err(error) => {
                    problems.push(format!("{EVENTS_DATASET}/{partition}: {error}"));
                    continue;
                }
            };
            match kr_decision_marks(&batches, &mut self.kr_unjudged) {
                Ok(marks) => {
                    let held = self.markets.entry(MarketId::Kr.code()).or_default();
                    for (instrument, polled) in marks {
                        let list = held.polled.entry(instrument).or_default();
                        if !list.contains(&polled) {
                            list.push(polled);
                        }
                    }
                    self.read
                        .insert(format!("{EVENTS_DATASET}/{partition}"), generation);
                }
                Err(problem) => problems.push(format!("{EVENTS_DATASET}/{partition}: {problem}")),
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }

    /// The US SEC partition of `year` (SB-54): its 8-K rows into the US market's filings.
    fn refresh_sec(&mut self, root: &Path, year: i32, problems: &mut Vec<String>) {
        let partition = format!("market=US/source={SEC_SOURCE_US}/period={year:04}");
        let generation = match self.moved(root, EVENTS_DATASET, &partition) {
            Ok(Some(generation)) => generation,
            Ok(None) => return,
            Err(problem) => {
                problems.push(problem);
                return;
            }
        };
        match read_committed(root, EVENTS_DATASET, &partition) {
            Ok(Some((_, batches))) => match sec_rows(&batches) {
                Ok(rows) => {
                    let held = self.markets.entry(MarketId::Us.code()).or_default();
                    for (instrument, polled) in rows {
                        let list = held.polled.entry(instrument).or_default();
                        if !list.contains(&polled) {
                            list.push(polled);
                        }
                    }
                    self.read
                        .insert(format!("{EVENTS_DATASET}/{partition}"), generation);
                }
                Err(problem) => problems.push(format!("{EVENTS_DATASET}/{partition}: {problem}")),
            },
            Ok(None) => {}
            Err(error) => problems.push(format!("{EVENTS_DATASET}/{partition}: {error}")),
        }
    }

    fn refresh_schedule(&mut self, now_ns: i64) -> Result<(), String> {
        let Some(root) = self.canonical.clone() else {
            return Ok(());
        };
        let mut problems = Vec::new();
        let mut moved = false;
        let years = utc_years(now_ns.saturating_sub(366 * DAY_NS), now_ns);
        for year in &years {
            let partition = format!("market={MARKETWIDE}/source={MACRO_SOURCE}/period={year:04}");
            match self.moved(&root, EVENTS_DATASET, &partition) {
                Ok(Some(_)) => moved = true,
                Ok(None) => {}
                Err(problem) => problems.push(problem),
            }
        }
        if moved {
            let mut rows = Vec::new();
            for year in &years {
                let partition =
                    format!("market={MARKETWIDE}/source={MACRO_SOURCE}/period={year:04}");
                match read_committed(&root, EVENTS_DATASET, &partition) {
                    Ok(Some((generation, batches))) => match schedule_rows(&batches) {
                        Ok(read) => {
                            rows.extend(read);
                            self.read
                                .insert(format!("{EVENTS_DATASET}/{partition}"), generation);
                        }
                        Err(problem) => {
                            problems.push(format!("{EVENTS_DATASET}/{partition}: {problem}"));
                        }
                    },
                    Ok(None) => {}
                    Err(error) => problems.push(format!("{EVENTS_DATASET}/{partition}: {error}")),
                }
            }
            if problems.is_empty() {
                self.schedule = rows;
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        }
    }

    /// The newest observation of `feature` (one of [`FLOW_FEATURES`]) of the KR `ticker`
    /// knowable at `at_ns` — `(value, ts_ns)` — or why not, `(code, words)`: no features lake
    /// (`FEATURES_NO_LAKE`), a ticker the master does not resolve (`SYMBOL_UNRESOLVED`), no row
    /// knowable in the history window (`FEATURE_NOT_KNOWABLE`), the newest one `MISSING`
    /// (`FEATURE_MISSING`). SB-64, `kr_flow.rs`.
    pub fn kr_feature(
        &self,
        ticker: &str,
        feature: &str,
        at_ns: i64,
    ) -> std::result::Result<(f64, i64), (&'static str, String)> {
        if self.features.is_none() {
            return Err(("FEATURES_NO_LAKE", "no features lake named".to_owned()));
        }
        let Some(id) = self.master_id(MarketId::Kr, ticker, at_ns) else {
            return Err((
                "SYMBOL_UNRESOLVED",
                format!("the KR symbol master does not resolve {ticker}"),
            ));
        };
        let newest = self
            .markets
            .get(MarketId::Kr.code())
            .and_then(|held| held.features.get(&id))
            .and_then(|features| features.get(feature))
            .and_then(|list| {
                list.iter()
                    .filter(|o| o.knowable_ns <= at_ns)
                    .max_by_key(|o| (o.ts_ns, o.knowable_ns))
            });
        let Some(newest) = newest else {
            return Err((
                "FEATURE_NOT_KNOWABLE",
                format!(
                    "no row of {ticker} knowable at {at_ns} in the last {FEATURE_HISTORY_DAYS} days"
                ),
            ));
        };
        newest.value.map(|value| (value, newest.ts_ns)).ok_or((
            "FEATURE_MISSING",
            format!(
                "the row of {ticker} at {} states MISSING (the producer could not decide)",
                newest.ts_ns
            ),
        ))
    }

    /// The master id of `ticker` in `market` at `at_ns` (module doc,
    /// "Identity").
    fn master_id(&self, market: MarketId, ticker: &str, at_ns: i64) -> Option<String> {
        self.markets
            .get(market.code())?
            .master
            .as_ref()?
            .resolve(&ResolveQuery::any_venue(SYMBOL_PROVIDER, ticker, at_ns))
            .instrument()
            .map(|id| id.as_str().to_owned())
    }

    /// The latest knowable observation of `feature` of `id` at `at_ns` whose
    /// `ts_ns` is on or after `fresh_from` (market-local).
    fn latest(
        &self,
        market: MarketId,
        id: &str,
        feature: &str,
        at_ns: i64,
        fresh_from: NaiveDate,
    ) -> Option<Observation> {
        self.markets
            .get(market.code())?
            .features
            .get(id)?
            .get(feature)?
            .iter()
            .filter(|o| o.knowable_ns <= at_ns && local_date(market, o.ts_ns) >= fresh_from)
            .max_by_key(|o| (o.ts_ns, o.knowable_ns))
            .copied()
    }

    /// The KRX designation of `ticker` at `at_ns` from its latest knowable
    /// `kr_status` observation made on or after `fresh_from` (KST): the five
    /// fields of that one observation instant (a field without a row there is
    /// missing — `classify_features` reads it unknown, never normal).
    pub fn designation(
        &self,
        ticker: &str,
        at_ns: i64,
        fresh_from: NaiveDate,
    ) -> DesignationReading {
        match self.designation_fields(ticker, at_ns, fresh_from) {
            Ok((values, observed_ns)) => DesignationReading::Decided {
                designation: classify_features(values),
                observed_ns,
            },
            Err(DesignationMiss::NoSource(why) | DesignationMiss::NoObservation(why)) => {
                DesignationReading::Unknown(why)
            }
        }
    }

    /// [`LakeInputs::designation`]'s observation for the feature layer
    /// (`stock_features::DesignationSource`): the five fields, in `REQUIRED_FIELDS` order;
    /// `NoSource` without a features lake or a master id, `NoObservation` without a knowable
    /// observation since `fresh_from`.
    pub fn designation_source(
        &self,
        ticker: &str,
        at_ns: i64,
        fresh_from: NaiveDate,
    ) -> stock_features::DesignationSource {
        use stock_features::DesignationSource;
        match self.designation_fields(ticker, at_ns, fresh_from) {
            Ok((values, _)) => DesignationSource::Fields(values),
            Err(DesignationMiss::NoSource(_)) => DesignationSource::NoSource,
            Err(DesignationMiss::NoObservation(_)) => DesignationSource::NoObservation,
        }
    }

    /// The five fields of `ticker`'s latest knowable `kr_status` observation made on or after
    /// `fresh_from` and its instant (a field without a row there is missing), or why none.
    fn designation_fields(
        &self,
        ticker: &str,
        at_ns: i64,
        fresh_from: NaiveDate,
    ) -> Result<([Option<f64>; 5], i64), DesignationMiss> {
        if self.features.is_none() {
            return Err(DesignationMiss::NoSource(
                "no features lake is named — kr_status is not read".to_owned(),
            ));
        }
        let Some(id) = self.master_id(MarketId::Kr, ticker, at_ns) else {
            return Err(DesignationMiss::NoSource(format!(
                "the symbol master does not resolve {ticker} at {at_ns}"
            )));
        };
        let latest: Vec<Option<Observation>> = REQUIRED_FIELDS
            .iter()
            .map(|field| self.latest(MarketId::Kr, &id, &status_feature(field), at_ns, fresh_from))
            .collect();
        let Some(observed_ns) = latest.iter().flatten().map(|o| o.ts_ns).max() else {
            return Err(DesignationMiss::NoObservation(format!(
                "no kr_status observation of {ticker} ({id}) knowable at {at_ns} since {fresh_from}"
            )));
        };
        let mut values = [None; 5];
        for (slot, observation) in values.iter_mut().zip(&latest) {
            *slot = observation
                .filter(|o| o.ts_ns == observed_ns)
                .and_then(|o| o.value);
        }
        Ok((values, observed_ns))
    }

    /// The screener input tags of `ticker` in `market` at `at_ns`: each from
    /// its latest knowable row made on or after `fresh_from` (market-local) —
    /// present (1), absent (0), or undecided with why (a `MISSING` row, no
    /// row, a variant not adopted for the market).
    pub fn screen_inputs(
        &self,
        market: MarketId,
        ticker: &str,
        at_ns: i64,
        fresh_from: NaiveDate,
    ) -> ScreenInputs {
        let mut inputs = ScreenInputs::default();
        let id = self.master_id(market, ticker, at_ns);
        for (set, name, tag, adopted) in SCREEN_TAGS {
            let why = if !adopted.contains(&market) {
                Some(format!(
                    "{} 변형 채택 = 대표님 결정 대기(DAT-24)",
                    market.code()
                ))
            } else if self.features.is_none() {
                Some("features lake 미지정".to_owned())
            } else if let Some(id) = &id {
                match self.latest(market, id, &format!("{set}__{name}"), at_ns, fresh_from) {
                    Some(Observation { value: Some(v), .. }) if v == 1.0 || v == 0.0 => {
                        inputs.decided.insert(tag.to_owned(), v == 1.0);
                        None
                    }
                    Some(Observation { value: Some(v), .. }) => Some(format!("값 {v} (1/0 아님)")),
                    Some(Observation { value: None, .. }) => {
                        Some("생산자 판정 불가(MISSING)".to_owned())
                    }
                    None => Some(format!("{fresh_from} 이후 관측 없음")),
                }
            } else {
                Some("심볼 마스터 미해결".to_owned())
            };
            if let Some(why) = why {
                inputs.undecided.insert(tag.to_owned(), why);
            }
        }
        inputs
    }

    /// The scan setup facts of `ticker` in `market` at `at_ns` for the
    /// session `session` (market-local) — the screen's as-of session, the one
    /// before the decision's: the latest run knowable at `at_ns`, whole, when
    /// it judged `session`; unknown with why otherwise (module doc, "Scan
    /// setup facts"). A run without rows for the instrument (under the floor,
    /// unresolved by the producer) is unknown too, never "no setup".
    pub fn scan_setups(
        &self,
        market: MarketId,
        ticker: &str,
        at_ns: i64,
        session: NaiveDate,
    ) -> SetupReading {
        let unknown = |why: String| SetupReading::Unknown(why);
        if self.features.is_none() {
            return unknown("features lake 미지정".to_owned());
        }
        let Some(id) = self.master_id(market, ticker, at_ns) else {
            return unknown(format!("심볼 마스터 미해결 ({ticker})"));
        };
        let Some(run) = self
            .markets
            .get(market.code())
            .and_then(|held| held.setups.get(&id))
            .and_then(|runs| runs.values().rev().find(|run| run.knowable_ns <= at_ns))
        else {
            return unknown(format!(
                "{at_ns} 에 알 수 있는 판정 없음(하한 밖·코드 미해결·미생산)"
            ));
        };
        let as_of = run
            .as_of
            .filter(|v| v.fract() == 0.0)
            .and_then(|v| NaiveDate::parse_from_str(&format!("{}", v as i64), "%Y%m%d").ok());
        let Some(as_of) = as_of else {
            return unknown(format!("as_of 없음·해석 불가 ({:?})", run.as_of));
        };
        if as_of != session {
            return unknown(format!("오래된 판정: as_of {as_of} ≠ 세션 {session}"));
        }
        match run.scanned {
            Some(Some(1.0)) => {}
            Some(Some(v)) => return unknown(format!("scanned 값 {v} (1 아님)")),
            Some(None) => return unknown("생산자 판정 불가(MISSING)".to_owned()),
            None => return unknown("scanned 행 없음".to_owned()),
        }
        if !run.unlisted.is_empty() {
            return unknown(format!(
                "목록에 없는 셋업 {:?} — 기록 어휘 갱신 필요",
                run.unlisted
            ));
        }
        let mut fired = Vec::with_capacity(run.setups.len());
        for (&pair, flags) in &run.setups {
            let (setup, timing) = SETUP_TIMINGS[pair];
            let (Some(ready), Some(proximity_ok), Some(observe_only)) = (
                flag(flags.bucket),
                flag(flags.proximity_ok),
                flag(flags.observe_only),
            ) else {
                return unknown(format!("{setup} {} 플래그 불완전", timing.short()));
            };
            fired.push(SetupFired {
                setup,
                timing,
                ready,
                proximity_ok,
                observe_only,
            });
        }
        SetupReading::Scanned { as_of, fired }
    }

    /// The selection-quality axis of `ticker` in `market` at `at_ns` for the
    /// session `session` (market-local) — the screen's as-of session: the
    /// latest run knowable at `at_ns`, whole (every field of the producer
    /// instant its `session` row is of), when it judged `session`; unknown
    /// with why otherwise (module doc, "Selection quality"). The axis is KR
    /// only: a US instrument is unknown, never "no rule".
    pub fn select_quality(
        &self,
        market: MarketId,
        ticker: &str,
        at_ns: i64,
        session: NaiveDate,
    ) -> SelectReading {
        let unknown = |why: String| SelectReading::Unknown(why);
        if market != MarketId::Kr {
            return unknown(format!(
                "{} 선정 품질 축 미생산(STRATEGY §3-2a — 국장만)",
                market.code()
            ));
        }
        if self.features.is_none() {
            return unknown("features lake 미지정".to_owned());
        }
        let Some(id) = self.master_id(market, ticker, at_ns) else {
            return unknown(format!("심볼 마스터 미해결 ({ticker})"));
        };
        let Some(fields) = self
            .markets
            .get(market.code())
            .and_then(|held| held.features.get(&id))
        else {
            return unknown(format!(
                "{at_ns} 에 알 수 있는 판정 없음(미생산·코드 미해결)"
            ));
        };
        let knowable = |field: &str| -> Vec<Observation> {
            fields
                .get(&select_feature(field))
                .map(|list| {
                    list.iter()
                        .filter(|o| o.knowable_ns <= at_ns)
                        .copied()
                        .collect()
                })
                .unwrap_or_default()
        };
        let Some(anchor) = knowable(SELECT_FIELDS[0])
            .into_iter()
            .max_by_key(|o| (o.ts_ns, o.knowable_ns))
        else {
            return unknown(format!(
                "{at_ns} 에 알 수 있는 판정 없음(미생산·코드 미해결)"
            ));
        };
        let judged = anchor
            .value
            .filter(|v| v.fract() == 0.0)
            .and_then(|v| NaiveDate::parse_from_str(&format!("{}", v as i64), "%Y%m%d").ok());
        let Some(judged) = judged else {
            return unknown(format!("session 없음·해석 불가 ({:?})", anchor.value));
        };
        if judged != session {
            return unknown(format!("오래된 판정: session {judged} ≠ 세션 {session}"));
        }
        // The run's own rows: the same producer instant, admitted with it.
        let rule = |field: &str| -> Result<Option<bool>, String> {
            let Some(row) = knowable(field)
                .into_iter()
                .find(|o| o.ts_ns == anchor.ts_ns && o.knowable_ns == anchor.knowable_ns)
            else {
                return Err(format!("{field} 행 없음(같은 실행)"));
            };
            match row.value {
                None => Ok(None),
                Some(v) => flag(Some(v))
                    .map(Some)
                    .ok_or_else(|| format!("{field} 값 {v} (1/0 아님)")),
            }
        };
        // The D3 filter of the same run: a missing row (a run before the fields) or a value
        // that is not 1/0 is an undecided part, never an error of the whole reading.
        let value = |field: &str| -> Option<f64> {
            knowable(field)
                .into_iter()
                .find(|o| o.ts_ns == anchor.ts_ns && o.knowable_ns == anchor.knowable_ns)
                .and_then(|o| o.value)
        };
        let d3f = D3Filter {
            hit: flag(value(SELECT_FIELDS[3])),
            dd756_deep: value(SELECT_FIELDS[4]).map(|dd| dd <= D3F_DD_BOUND),
            operating_loss: flag(value(SELECT_FIELDS[5])).map(|positive| !positive),
        };
        match (rule(SELECT_FIELDS[1]), rule(SELECT_FIELDS[2])) {
            (Ok(rule_a), Ok(rule_b)) => SelectReading::Judged {
                session,
                rule_a,
                rule_b,
                d3f,
            },
            (Err(why), _) | (_, Err(why)) => unknown(why),
        }
    }

    /// FLOW-1018 §1-3 (T1.3): the story run of `ticker` in `market` knowable at `at_ns` — the
    /// latest run, whole: every [`STORY_FIELDS`] row of the producer instant its `session` row is
    /// of (as [`LakeInputs::select_quality`] reads its run), each value or why it has none
    /// (`stock_analysis::story_inputs::run_value`, the grade fill's same rule) — its
    /// component's `<component>_cause` name whether the field's row is `MISSING` or absent
    /// (`stock_analysis::story_inputs::STORY_CAUSES`; `CAUSE_UNREADABLE` for a code the table
    /// does not know), `CAUSE_NOT_IN_RUN` for a `MISSING` row without one, `ROW_ABSENT` when the
    /// run has neither. No run is `(code, words)`:
    /// `FEATURES_NO_LAKE`, `SYMBOL_UNRESOLVED`, `STORY_NOT_KNOWABLE`, `STORY_SESSION_UNREADABLE`.
    /// Whether the run is fresh enough is the reader's (the feature layer's: older than the last
    /// completed session = stale).
    pub fn story_run(
        &self,
        market: MarketId,
        ticker: &str,
        at_ns: i64,
    ) -> std::result::Result<stock_features::sources::StoryRun, (&'static str, String)> {
        let StoryAnchor {
            fields,
            anchor,
            session,
        } = self.story_anchor(market, ticker, at_ns)?;
        let knowable = |field: &str| -> Vec<Observation> {
            fields
                .get(&story_feature(field))
                .map(|list| {
                    list.iter()
                        .filter(|o| o.knowable_ns <= at_ns)
                        .copied()
                        .collect()
                })
                .unwrap_or_default()
        };
        // The run's own rows: the same producer instant, admitted with it.
        let of_run = |field: &str| -> Option<Option<f64>> {
            knowable(field)
                .into_iter()
                .find(|o| o.ts_ns == anchor.ts_ns && o.knowable_ns == anchor.knowable_ns)
                .map(|o| o.value)
        };
        let mut columns: BTreeMap<String, Result<f64, String>> = STORY_FIELDS
            .iter()
            .filter_map(|field| {
                let cause_field = story_cause_field(field)?;
                let value = stock_analysis::story_inputs::run_value(
                    of_run(field),
                    of_run(cause_field).flatten(),
                );
                Some(((*field).to_owned(), value))
            })
            .collect();
        // KR: the news counted at the decision, never a stored row (module doc, "KR story news").
        if market == MarketId::Kr {
            columns.extend(self.kr_news_columns(ticker, at_ns));
        }
        Ok(stock_features::sources::StoryRun { session, columns })
    }

    /// The session of `ticker`'s story run knowable at `at_ns` — [`LakeInputs::story_run`]'s,
    /// read without gathering the run's rows (what a cache keyed on the run reads); `None` where
    /// `story_run` has no run.
    pub fn story_session(&self, market: MarketId, ticker: &str, at_ns: i64) -> Option<NaiveDate> {
        self.story_anchor(market, ticker, at_ns)
            .ok()
            .map(|anchor| anchor.session)
    }

    /// FLOW-1018 §1-1 (T1.1): the junk filter's run of `ticker` in `market` knowable at `at_ns`
    /// (module doc, "The junk filter's run") — the latest, whole: its session, its rule version
    /// and each rule's verdict (`j<n>`: 1 holds, 0 not, `MISSING` not judged), cause (`j<n>_cause`
    /// by name, `stock_analysis::junk::JUNK_CAUSES`) and as-of. A rule the run has no row of is not
    /// judged with `ROW_ABSENT`; a cause row absent `CAUSE_NOT_IN_RUN`, one the table does not
    /// know `CAUSE_UNREADABLE`; a verdict not 1/0 `VALUE_NOT_A_FLAG`. No run is `(code, words)`:
    /// `FEATURES_NO_LAKE`, `SYMBOL_UNRESOLVED`, `JUNK_NOT_KNOWABLE`, `JUNK_SESSION_UNREADABLE`.
    pub fn junk_run(
        &self,
        market: MarketId,
        ticker: &str,
        at_ns: i64,
    ) -> std::result::Result<super::junk_filter::JunkRun, (&'static str, String)> {
        use super::junk_filter::{JunkRule, JunkRun};
        if self.features.is_none() {
            return Err(("FEATURES_NO_LAKE", "no features lake named".to_owned()));
        }
        let Some(id) = self.master_id(market, ticker, at_ns) else {
            return Err((
                "SYMBOL_UNRESOLVED",
                format!(
                    "the {} symbol master does not resolve {ticker}",
                    market.code()
                ),
            ));
        };
        let not_knowable = || {
            (
                "JUNK_NOT_KNOWABLE",
                format!("no junk run of {ticker} knowable at {at_ns}"),
            )
        };
        let fields = self
            .markets
            .get(market.code())
            .and_then(|held| held.features.get(&id))
            .ok_or_else(not_knowable)?;
        let knowable = |field: &str| -> Vec<Observation> {
            fields
                .get(&junk_feature(field))
                .map(|list| {
                    list.iter()
                        .filter(|o| o.knowable_ns <= at_ns)
                        .copied()
                        .collect()
                })
                .unwrap_or_default()
        };
        let anchor = knowable(JUNK_FIELDS[0])
            .into_iter()
            .max_by_key(|o| (o.ts_ns, o.knowable_ns))
            .ok_or_else(not_knowable)?;
        let session = yyyymmdd_date(anchor.value).ok_or_else(|| {
            (
                "JUNK_SESSION_UNREADABLE",
                format!("the junk run's session {:?} is no YYYYMMDD", anchor.value),
            )
        })?;
        // The run's own rows: the same producer instant, admitted with it.
        let of_run = |field: &str| -> Option<Option<f64>> {
            knowable(field)
                .into_iter()
                .find(|o| o.ts_ns == anchor.ts_ns && o.knowable_ns == anchor.knowable_ns)
                .map(|o| o.value)
        };
        let cause_of = |field: &str| -> String {
            match of_run(&format!("{field}_cause")).flatten() {
                None => "CAUSE_NOT_IN_RUN".to_owned(),
                Some(code) if code.fract() == 0.0 => JunkCause::from_code(code as i64)
                    .map_or_else(|| "CAUSE_UNREADABLE".to_owned(), |c| c.name().to_owned()),
                Some(_) => "CAUSE_UNREADABLE".to_owned(),
            }
        };
        let rules: [JunkRule; 8] = std::array::from_fn(|i| {
            let field = JUNK_RULES[i].0;
            let as_of = yyyymmdd_date(of_run(&format!("{field}_as_of")).flatten());
            let (hit, cause) = match of_run(field) {
                None => (None, "ROW_ABSENT".to_owned()),
                Some(None) => (None, cause_of(field)),
                Some(Some(value)) => match flag(Some(value)) {
                    Some(hit) => (Some(hit), cause_of(field)),
                    None => (None, "VALUE_NOT_A_FLAG".to_owned()),
                },
            };
            JunkRule { hit, cause, as_of }
        });
        let rule = of_run(JUNK_FIELDS[1])
            .flatten()
            .filter(|v| v.fract() == 0.0)
            .map(|v| v as i64);
        Ok(JunkRun {
            session,
            rule,
            rules,
        })
    }

    /// Where `ticker`'s story run knowable at `at_ns` starts ([`LakeInputs::story_run`]): its
    /// instrument's rows and its latest knowable `session` row with the session it states — or
    /// why there is no run.
    fn story_anchor(
        &self,
        market: MarketId,
        ticker: &str,
        at_ns: i64,
    ) -> std::result::Result<StoryAnchor<'_>, (&'static str, String)> {
        if self.features.is_none() {
            return Err(("FEATURES_NO_LAKE", "no features lake named".to_owned()));
        }
        let Some(id) = self.master_id(market, ticker, at_ns) else {
            return Err((
                "SYMBOL_UNRESOLVED",
                format!(
                    "the {} symbol master does not resolve {ticker}",
                    market.code()
                ),
            ));
        };
        let not_knowable = || {
            (
                "STORY_NOT_KNOWABLE",
                format!("no story run of {ticker} knowable at {at_ns}"),
            )
        };
        let fields = self
            .markets
            .get(market.code())
            .and_then(|held| held.features.get(&id))
            .ok_or_else(not_knowable)?;
        let anchor = fields
            .get(&story_feature(STORY_FIELDS[0]))
            .into_iter()
            .flatten()
            .filter(|o| o.knowable_ns <= at_ns)
            .max_by_key(|o| (o.ts_ns, o.knowable_ns))
            .copied()
            .ok_or_else(not_knowable)?;
        let session = anchor
            .value
            .filter(|v| v.fract() == 0.0)
            .and_then(|v| NaiveDate::parse_from_str(&format!("{}", v as i64), "%Y%m%d").ok())
            .ok_or_else(|| {
                (
                    "STORY_SESSION_UNREADABLE",
                    format!("the story run's session {:?} is no YYYYMMDD", anchor.value),
                )
            })?;
        Ok(StoryAnchor {
            fields,
            anchor,
            session,
        })
    }

    /// The polled filings of `ticker` (KR) knowable at `at_ns`, each at its
    /// latest knowable revision, its `available_at_ns` the admission instant.
    pub fn polled_filings(&self, ticker: &str, at_ns: i64) -> Vec<PolledFiling> {
        self.filings_of(MarketId::Kr, ticker, at_ns)
    }

    /// The SEC 8-Ks of `ticker` (US) knowable at `at_ns` (SB-54), as
    /// [`LakeInputs::polled_filings`]: `filing` = the accession number, `title` =
    /// the form and its items (`8-K:2.02,9.01`), `date` = the US local day of the
    /// SEC acceptance.
    pub fn sec_filings(&self, ticker: &str, at_ns: i64) -> Vec<PolledFiling> {
        self.filings_of(MarketId::Us, ticker, at_ns)
    }

    /// The KR DART day-list receipts committed by `at_ns` (`dart_list_receipts.v1`).
    pub fn kr_list_receipts(&self, at_ns: i64) -> Vec<ListReceipt> {
        self.markets
            .get(MarketId::Kr.code())
            .map(|held| {
                held.list_receipts
                    .iter()
                    .filter(|receipt| receipt.knowable_ns <= at_ns)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The SEC fetch receipts of `ticker` (US) committed by `at_ns` (SB-54).
    pub fn sec_receipts(&self, ticker: &str, at_ns: i64) -> Vec<SecReceipt> {
        let Some(id) = self.master_id(MarketId::Us, ticker, at_ns) else {
            return Vec::new();
        };
        self.markets
            .get(MarketId::Us.code())
            .and_then(|held| held.receipts.get(&id))
            .map(|list| {
                list.iter()
                    .filter(|receipt| receipt.knowable_ns <= at_ns)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Every KR polled filing knowable at `at_ns` and first seen after `since_ns` — its earliest
    /// knowable revision's instant, so a later revision of an older filing (a re-read changed
    /// row) is not new — at its latest knowable revision, its `available_at_ns` the first-seen
    /// instant, with the ticker it names: the market-wide read the disclosure seeds take
    /// (`discovery::catalyst_seeds`, 정민님 2026-11-03). A filing whose instrument names no
    /// ticker is left out.
    pub fn kr_filings_since(&self, since_ns: i64, at_ns: i64) -> Vec<(String, PolledFiling)> {
        let Some(held) = self.markets.get(MarketId::Kr.code()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (id, list) in &held.polled {
            let Some(ticker) = held.tickers.get(id) else {
                continue;
            };
            // filing id → (first seen, latest revision).
            let mut latest: BTreeMap<&str, (i64, &Polled)> = BTreeMap::new();
            for polled in list.iter().filter(|p| p.filing.available_at_ns <= at_ns) {
                let (first, kept) = latest
                    .entry(polled.filing.filing.as_str())
                    .or_insert((polled.filing.available_at_ns, polled));
                *first = (*first).min(polled.filing.available_at_ns);
                if polled.revision > kept.revision {
                    *kept = polled;
                }
            }
            out.extend(
                latest
                    .into_values()
                    .filter(|(first, _)| *first > since_ns)
                    .map(|(first, p)| {
                        let mut filing = p.filing.clone();
                        filing.available_at_ns = first;
                        (ticker.clone(), filing)
                    }),
            );
        }
        out.sort_by(|a, b| {
            (a.1.available_at_ns, &a.0, &a.1.filing).cmp(&(b.1.available_at_ns, &b.0, &b.1.filing))
        });
        out
    }

    fn filings_of(&self, market: MarketId, ticker: &str, at_ns: i64) -> Vec<PolledFiling> {
        let Some(id) = self.master_id(market, ticker, at_ns) else {
            return Vec::new();
        };
        let Some(list) = self
            .markets
            .get(market.code())
            .and_then(|held| held.polled.get(&id))
        else {
            return Vec::new();
        };
        let mut latest: BTreeMap<&str, &Polled> = BTreeMap::new();
        for polled in list.iter().filter(|p| p.filing.available_at_ns <= at_ns) {
            let held = latest
                .entry(polled.filing.filing.as_str())
                .or_insert(polled);
            if polled.revision > held.revision {
                *held = polled;
            }
        }
        latest.into_values().map(|p| p.filing.clone()).collect()
    }

    /// The §9 macro window of `market` at `at_ns` over the schedule rows
    /// knowable then (`stock_data::macro_window`).
    pub fn macro_window(&self, market: MarketId, at_ns: i64) -> Result<MacroWindow, String> {
        if self.canonical.is_none() {
            return Ok(MacroWindow::NotReady {
                uncovered: Vec::new(),
                stale: true,
            });
        }
        macro_window(at_ns, market, &self.schedule, MAX_LEDGER_AGE_NS).map_err(|e| e.to_string())
    }
}

/// The poll's rows: `(master id, ticker, polled filing)`, admission instants applied; the ticker
/// is the filing's `stock_code`, empty when it states none.
fn polled_rows(batches: &[RecordBatch]) -> Result<Vec<(String, String, Polled)>, String> {
    let mut out = Vec::new();
    for batch in batches {
        let instruments = string_column(batch, "instrument_id")?;
        let kinds = string_column(batch, "event_kind")?;
        let payloads = string_column(batch, "payload_json")?;
        let available = i64_column(batch, "available_at_ns")?;
        let ingested = i64_column(batch, "ingested_at_ns")?;
        let revisions = u32_column(batch, "revision")?;
        for row in 0..batch.num_rows() {
            if instruments.is_null(row) || kinds.value(row) != "DISCLOSURE_FILED" {
                continue;
            }
            let Some(knowable) = admitted(available, ingested, row) else {
                continue; // a date-only row states no instant; the poll writes none
            };
            let payload: Value = serde_json::from_str(payloads.value(row))
                .map_err(|error| format!("payload: {error}"))?;
            let text = |key: &str| payload[key].as_str().map(str::trim).unwrap_or_default();
            let Ok(date) = NaiveDate::parse_from_str(text("rcept_dt"), "%Y%m%d") else {
                return Err(format!("rcept_dt {:?} is not a date", text("rcept_dt")));
            };
            if text("rcept_no").is_empty() {
                return Err("a polled filing without rcept_no".to_owned());
            }
            out.push((
                instruments.value(row).to_owned(),
                text("stock_code").to_owned(),
                Polled {
                    filing: PolledFiling {
                        date,
                        filing: text("rcept_no").to_owned(),
                        title: kr_title(text("report_nm"), &payload),
                        available_at_ns: knowable,
                    },
                    revision: revisions.value(row),
                },
            ));
        }
    }
    Ok(out)
}

/// O-30e: the cash marks of a KR events partition's DS005 merger and share exchange decisions
/// ([`LakeInputs::refresh_kr_decisions`]): `(master id, polled filing)` of each decision that pays
/// the filer's shareholders a fixed cash price a share; one the words do not decide is said once
/// (its event id kept in `said`) and marks nothing.
fn kr_decision_marks(
    batches: &[RecordBatch],
    said: &mut BTreeSet<String>,
) -> Result<Vec<(String, Polled)>, String> {
    use stock_analysis::kr_cash_merger::{EXCHANGE, MERGER, Reading, read_decision};
    use stock_strategy::disclosure::{KR_MERGER_TAG, kr_cash_suffix};
    let mut out = Vec::new();
    for batch in batches {
        let instruments = string_column(batch, "instrument_id")?;
        let sources = string_column(batch, "source_id")?;
        let ids = string_column(batch, "source_event_id")?;
        let payloads = string_column(batch, "payload_json")?;
        let available = i64_column(batch, "available_at_ns")?;
        let ingested = i64_column(batch, "ingested_at_ns")?;
        let revisions = u32_column(batch, "revision")?;
        for row in 0..batch.num_rows() {
            if instruments.is_null(row) || sources.value(row) != DS005_SOURCE_KR {
                continue;
            }
            let Ok(payload) = serde_json::from_str::<Value>(payloads.value(row)) else {
                continue;
            };
            let kind = payload["type"].as_str().unwrap_or_default();
            if kind != MERGER && kind != EXCHANGE {
                continue;
            }
            let Some(knowable) = admitted(available, ingested, row) else {
                continue;
            };
            let id = ids.value(row).trim().to_owned();
            match read_decision(kind, &payload["detail"]) {
                Reading::Cash { won, date } => {
                    let name = payload["type_ko"].as_str().unwrap_or(kind);
                    out.push((
                        instruments.value(row).to_owned(),
                        Polled {
                            filing: PolledFiling {
                                date: local_datetime(knowable, market_tz(MarketId::Kr))
                                    .date_naive(),
                                filing: format!("DS005:{id}"),
                                title: format!(
                                    "주요사항보고서({name}){}",
                                    kr_cash_suffix(KR_MERGER_TAG, &won, date.as_deref())
                                ),
                                available_at_ns: knowable,
                            },
                            revision: revisions.value(row),
                        },
                    ));
                }
                Reading::NotCash => {}
                Reading::Unjudged(why) => {
                    if said.insert(id.clone()) {
                        eprintln!(
                            "{}",
                            serde_json::json!({
                                "event": "KR_CASH_MERGER_UNJUDGED",
                                "instrument_id": instruments.value(row),
                                "source_event_id": id,
                                "kind": kind,
                                "why": why,
                            })
                        );
                    }
                }
            }
        }
    }
    Ok(out)
}

/// The title the kernel reads for a polled KR filing: its `report_nm`, and for a 공개매수신고서 the
/// poll read with the cash price a share (`payload.tender_offer`, `poll_adverse_disclosures` "KR
/// tender offers", O-30e) its cash mark (` [TENDER:CASH@15000]`). Any other reading adds none.
pub fn kr_title(report_nm: &str, payload: &Value) -> String {
    use stock_strategy::disclosure::{KR_TENDER_TAG, kr_cash_suffix};
    let mut title = report_nm.trim().to_owned();
    let tender = &payload["tender_offer"];
    if tender["class"].as_str() == Some("TENDER_CASH")
        && let Some(won) = tender["price_krw"]
            .as_str()
            .filter(|won| !won.is_empty() && won.bytes().all(|b| b.is_ascii_digit()))
    {
        title.push_str(&kr_cash_suffix(KR_TENDER_TAG, won, None));
    }
    title
}

/// The SEC partition's 8-K rows (`FILING_8K`, its amendments included):
/// `(master id, filing)`, admission instants applied (SB-54).
/// The title the kernel reads for an SEC 8-K event (`stock_strategy::disclosure::classify_8k`):
/// its form and items (`8-K:3.01,9.01`) and, for a 3.01 whose text the poll read
/// (`payload_json`'s `item_301.class`, `poll_adverse_disclosures` "US 3.01 readings"), the
/// reading (` [3.01:DELISTING_DEFICIENCY]`, `_CASH_OUT`, `_CONVERSION`, ` [3.01:DELISTING]`,
/// ` [3.01:TRANSFER]`) — a cash-out with the cash a share is paid the poll read
/// (`item_301.cash_per_share`, ` [3.01:DELISTING_CASH_OUT@61.20]`: the kernel reads a merger's
/// close only from it and Item 2.01, O-30).
/// No reading, or one that decided nothing,
/// adds none: the kernel reads the 3.01 unjudged (lead 6e 2026-10-14).
pub fn sec_title(source_event_kind: &str, payload_json: &str) -> String {
    use stock_strategy::disclosure::{
        ACQUISITION_READING_ACQUIRED, LISTING_READING_CASH_OUT, LISTING_READING_CONVERSION,
        LISTING_READING_DEFICIENCY, LISTING_READING_DELISTING, LISTING_READING_TRANSFER,
        MERGER_READING_CASH, TERMINATION_READING_MERGER, cash_out_suffix, listing_reading_suffix,
        merger_cash_suffix,
    };
    let mut title = source_event_kind.trim().to_owned();
    let names = |wanted: &str| {
        title
            .split_once(':')
            .is_some_and(|(_, items)| items.split(',').any(|item| item.trim() == wanted))
    };
    let (names_301, names_101, names_102, names_201) =
        (names("3.01"), names("1.01"), names("1.02"), names("2.01"));
    if !names_301 && !names_101 && !names_102 && !names_201 {
        return title;
    }
    let payload = serde_json::from_str::<Value>(payload_json).ok();
    let reading_of = |field: &str| {
        payload
            .as_ref()
            .and_then(|payload| payload.get(field))
            .filter(|item| item.is_object())
    };
    let class_of = |field: &str| {
        reading_of(field)
            .and_then(|item| item.get("class")?.as_str())
            .map(str::to_owned)
    };
    let text_of = |field: &str, key: &str| {
        reading_of(field)
            .and_then(|item| item.get(key)?.as_str())
            .filter(|text| {
                text.bytes()
                    .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-')
            })
            .map(str::to_owned)
    };
    // O-30c: a 1.01 the poll read as the company's cash merger — the cash a share, the agreement's
    // date; a 2.01 read as the company acquired; a 1.02 read as a merger agreement terminated.
    if names_101
        && class_of("item_101").as_deref() == Some(MERGER_READING_CASH)
        && let Some(cash) = text_of("item_101", "cash_per_share")
    {
        let dated = text_of("item_101", "agreement_date");
        title.push_str(&merger_cash_suffix(&cash, dated.as_deref()));
    }
    if names_102 && class_of("item_102").as_deref() == Some(TERMINATION_READING_MERGER) {
        match text_of("item_102", "agreement_date") {
            Some(date) => title.push_str(&format!(" [1.02:{TERMINATION_READING_MERGER}~{date}]")),
            None => title.push_str(&format!(" [1.02:{TERMINATION_READING_MERGER}]")),
        }
    }
    if names_201 && class_of("item_201").as_deref() == Some(ACQUISITION_READING_ACQUIRED) {
        title.push_str(&format!(" [2.01:{ACQUISITION_READING_ACQUIRED}]"));
    }
    if !names_301 {
        return title;
    }
    let item_301 = payload.and_then(|payload| payload.get("item_301").cloned());
    let reading = item_301
        .as_ref()
        .and_then(|item| item.get("class")?.as_str().map(str::to_owned));
    let cash = item_301
        .as_ref()
        .and_then(|item| item.get("cash_per_share")?.as_str().map(str::to_owned))
        .filter(|cash| cash.bytes().all(|b| b.is_ascii_digit() || b == b'.'));
    if let Some(reading) = reading
        && [
            LISTING_READING_DEFICIENCY,
            LISTING_READING_CASH_OUT,
            LISTING_READING_CONVERSION,
            LISTING_READING_DELISTING,
            LISTING_READING_TRANSFER,
        ]
        .contains(&reading.as_str())
    {
        match cash {
            Some(cash) if reading == LISTING_READING_CASH_OUT => {
                title.push_str(&cash_out_suffix(&cash));
            }
            _ => title.push_str(&listing_reading_suffix(&reading)),
        }
    }
    title
}

/// One SEC partition's reading titles and its generation ([`sec_reading_titles`]).
pub type SecReadingTitles = (u64, BTreeMap<String, String>);

/// O-30c: the titles of `year`'s SEC 8-Ks that carry a reading of their text (a 3.01 or 1.01
/// tag, [`sec_title`]) by accession, under `canonical` (the lake's canonical root) — what the
/// desk's disclosure line reads beside the analysis' `form:items` (the analysis keeps no
/// payload). The partition's current generation with them; `None` when the partition has none.
pub fn sec_reading_titles(canonical: &Path, year: i32) -> Result<Option<SecReadingTitles>, String> {
    let partition = format!("market=US/source={SEC_SOURCE_US}/period={year:04}");
    let Some((generation, batches)) = read_committed(canonical, EVENTS_DATASET, &partition)
        .map_err(|error| format!("{EVENTS_DATASET}/{partition}: {error}"))?
    else {
        return Ok(None);
    };
    let mut titles = BTreeMap::new();
    for batch in &batches {
        let payloads = string_column(batch, "payload_json")?;
        let kinds = string_column(batch, "event_kind")?;
        let accessions = string_column(batch, "source_event_id")?;
        let forms = string_column(batch, "source_event_kind")?;
        for row in 0..batch.num_rows() {
            if kinds.value(row) != "FILING_8K" {
                continue;
            }
            let title = sec_title(forms.value(row), payloads.value(row));
            if title != forms.value(row).trim() {
                titles.insert(accessions.value(row).trim().to_owned(), title);
            }
        }
    }
    Ok(Some((generation, titles)))
}

fn sec_rows(batches: &[RecordBatch]) -> Result<Vec<(String, Polled)>, String> {
    let tz = market_tz(MarketId::Us);
    let mut out = Vec::new();
    for batch in batches {
        let instruments = string_column(batch, "instrument_id")?;
        let payloads = string_column(batch, "payload_json")?;
        let kinds = string_column(batch, "event_kind")?;
        let accessions = string_column(batch, "source_event_id")?;
        let forms = string_column(batch, "source_event_kind")?;
        let available = i64_column(batch, "available_at_ns")?;
        let ingested = i64_column(batch, "ingested_at_ns")?;
        let revisions = u32_column(batch, "revision")?;
        for row in 0..batch.num_rows() {
            if instruments.is_null(row) || kinds.value(row) != "FILING_8K" {
                continue;
            }
            let Some(knowable) = admitted(available, ingested, row) else {
                continue; // the SEC states its acceptance instant; a date-only row is not one
            };
            let accession = accessions.value(row).trim();
            if accession.is_empty() {
                return Err("an SEC 8-K without its accession number".to_owned());
            }
            out.push((
                instruments.value(row).to_owned(),
                Polled {
                    filing: PolledFiling {
                        date: local_datetime(available.value(row), tz).date_naive(),
                        filing: accession.to_owned(),
                        title: sec_title(forms.value(row), payloads.value(row)),
                        available_at_ns: knowable,
                    },
                    revision: revisions.value(row),
                },
            ));
        }
    }
    Ok(out)
}

/// The macro schedule's rows (`stock_analysis::macro_window_feature`'s
/// payload reading), admission instants applied.
fn schedule_rows(batches: &[RecordBatch]) -> Result<Vec<ScheduleRow>, String> {
    let mut out = Vec::new();
    for batch in batches {
        let payloads = string_column(batch, "payload_json")?;
        let available = i64_column(batch, "available_at_ns")?;
        let ingested = i64_column(batch, "ingested_at_ns")?;
        for row in 0..batch.num_rows() {
            let Some(knowable) = admitted(available, ingested, row) else {
                continue;
            };
            let payload: Value = serde_json::from_str(payloads.value(row))
                .map_err(|error| format!("payload: {error}"))?;
            let text = |key: &str| payload[key].as_str().map(str::to_owned);
            out.push(ScheduleRow {
                known_at_ns: knowable,
                row: MacroReleaseRow {
                    kind: text("kind").unwrap_or_default(),
                    country: text("country"),
                    scheduled_at_utc_ns: payload["scheduled_at_utc_ns"].as_i64(),
                    event_id: text("ledger_event_id"),
                },
            });
        }
    }
    Ok(out)
}
