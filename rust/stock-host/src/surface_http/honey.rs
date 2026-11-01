//! The 꿀종목 list — `ui.screener.v1` `markets.<KR|US>.discover` (정민님 2026-10-26: "꿀종목이랑
//! 회사순위 같은 개념", "좋은 셋업 생길 때까지 계속 관찰 — 굳이 일 두 번 하지 말고"): the companies the
//! story run graded S, as the producer wrote them, with the runner's own facts beside each. The
//! desk judges nothing.
//!
//! **Reading** ([`HoneyRead::refresh`]). The `scrin_honey` set of the features lake
//! (`data/lake/features/features/market=<M>/scope=INSTRUMENT/set=scrin_honey/period=YYYY-MM`,
//! [`stock_analysis::honey`] — written by the story run beside `scrin_story`, KR 21:30 · US 10:00
//! KST), its newest committed `period=` partition (`setup_screen::periods`), read again only when
//! that partition's `CURRENT` generation moves (a failed read is tried again after
//! [`RETRY_AFTER`], not every tick). The run shown is the newest session the partition judged
//! (`session`, `YYYYMMDD`), each instrument at its newest `ts_ns` of that session (a rerun of the
//! session replaces the rows of the names it judged again); a name the newest session did not
//! judge is not on the list. Rows of another feature major than
//! [`stock_analysis::honey::FEATURE_VERSION`]'s are left out. The canonical ids name venue codes
//! through the committed symbol master at the run's instant (`setup_screen::symbol_of`), mapped
//! again when the master moves; a name the master does not name stands under its master id
//! (`code`), without a name or a runner status, the gap counting them.
//!
//! **Rows** (`block`) are the listed names only (`listed` = 1 — graded S): the producer's score,
//! grade and coverage, every company item's f or its cause (a story cause,
//! `stock_analysis::story_inputs::STORY_CAUSES`, or the item's own,
//! `stock_analysis::honey::ITEM_CAUSES`), the price states and the three S2 tags (`cheap`,
//! `pullback`, `near_high`), `since` (the listed run's first session, the producer's carry) and
//! `days`: the market's sessions from `since` to the run's session, both counted, on the
//! deployment's trading-day calendar (`days_basis` `SESSIONS`), or calendar days when no calendar
//! is at hand (`CALENDAR_DAYS`, the gap saying why). The sector is the market's core screen row's
//! (`discover::Latest` — the one source the desk reads that states one), else blank with why.
//!
//! **The runner's facts** (`Overlay`, every deployment's, read as the runner keeps them):
//! `status` is `CANDIDATE` when the market's latest session of the runner's day record
//! (`candidate_day`, `analysis::bot::DayCards` — the runner's own restart rule) holds an A or B
//! card of the name (`card_grade`, `strategy`, `setup` from it: the better grade, then the higher
//! card score), else `HELD` when the runner holds it (`open_positions` with a quantity,
//! `runtime::interest_parts`), else `SETUP_BELOW` when that session has a card of it under B (a C/D
//! name of `candidate_day_names`, or an A/B card fallen to C or D — a setup without an entry
//! grade; its letter is not shown, as `bot::card_grade` shows none outside the entry grades), else
//! `WAITING` (no setup or entry point yet). A runner that cannot be read leaves `status` blank
//! with why — never `WAITING` — and each `counts.status` key `null` with why, never 0.
//!
//! **Order**: `CANDIDATE`, `HELD`, `SETUP_BELOW`, `WAITING`, an unknown status last; within one,
//! the score high to low, then the code. `counts` count the whole run (`names`, `scored`,
//! `listed`, `grades` S · A · B · C, and `SHORT` — 근거 부족, scored but left ungraded by the
//! evidence gate — for a run written under `honey.2026-10-27.2`; a `honey.2026-10-26.1` run is
//! read as written, without it) and the listed rows (`status` — every status key —, `tags` —
//! `CHEAP` · `PULLBACK` · `NEAR_HIGH`). An absent set is the block `null` with the reason; an
//! unreadable one says the error.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arrow::array::RecordBatch;
use chrono::NaiveDate;
use serde_json::{Map, Value, json};
use stock_analysis::honey::{
    FEATURE_VERSION, HONEY_RULE_CODE, HONEY_RULE_CODE_V1, ITEM_CAUSES, ITEMS_KR, ITEMS_US,
    SET_HONEY,
};
use stock_analysis::ingest::read_committed;
use stock_analysis::story_inputs::STORY_CAUSES;
use stock_data::calendar::{MarketCalendar, TradingDayVerdict, trading_days_between};
use stock_domain::feature_rows::{FeatureRow, feature_rows};
use stock_domain::lake::{
    FEATURES_DATASET, LAKE_CANONICAL, LAKE_FEATURES, instrument_features_segment,
};
use stock_domain::market::MarketId;
use stock_domain::sqlite::day_records::CANDIDATE_DAY_GRADES;
use stock_strategy::playbook::profile::StockGrade;
use stock_strategy::playbook::story::{HONEY_RULE, HONEY_RULE_V1};
use stock_symbol::SymbolMaster;

use super::analysis::bot::DayCards;
use super::blank;
use super::briefing::View;
use super::discover::Latest;
use super::envelope::SourceFile;
use super::runtime::{self, RuntimeRead};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;

/// Why a market has no `scrin_honey` set (the story run has not written one).
pub const HONEY_MISSING: &str =
    "꿀종목 판정 행 없음 — 장전 종목 판정 작업이 아직 첫 판정을 쓰지 않음 (features/scrin_honey)";
/// A listed name's statuses, in the list's order (module doc).
pub const STATUSES: [&str; 4] = ["CANDIDATE", "HELD", "SETUP_BELOW", "WAITING"];
/// `counts.grades`' key of the scored companies the evidence gate left ungraded (근거 부족,
/// `honey.2026-10-27.2`'s `grade_cause`) — present only for a run written under the gate.
pub const GRADE_SHORT: &str = "SHORT";
/// `days_basis`: the deployment's trading-day calendar.
pub const DAYS_SESSIONS: &str = "SESSIONS";
/// `days_basis`: calendar days (no calendar at hand).
pub const DAYS_CALENDAR: &str = "CALENDAR_DAYS";
/// How long a partition generation that did not read waits before it is read again.
pub const RETRY_AFTER: Duration = Duration::from_secs(60);

/// The tags: the producer's field, the row's key, the count's key.
const TAGS: [(&str, &str, &str); 3] = [
    ("tag_cheap", "cheap", "CHEAP"),
    ("tag_pullback", "pullback", "PULLBACK"),
    ("tag_near_high", "near_high", "NEAR_HIGH"),
];

/// The market's company items, in the card's order (`stock_analysis::honey`).
fn items_of(market: MarketId) -> &'static [&'static str] {
    match market {
        MarketId::Kr => &ITEMS_KR,
        MarketId::Us => &ITEMS_US,
    }
}

/// A cause code's name: a story cause, else an item's own.
fn cause_name(code: i64) -> Option<&'static str> {
    STORY_CAUSES
        .iter()
        .chain(ITEM_CAUSES.iter())
        .find(|(known, _)| *known == code)
        .map(|(_, name)| *name)
}

/// The stock grade of the producer's `grade` code (0 S · 1 A · 2 B · 3 C).
fn grade_of(code: i64) -> Option<&'static str> {
    usize::try_from(code)
        .ok()
        .and_then(|index| StockGrade::ALL.get(index))
        .map(|grade| grade.code())
}

/// A `YYYYMMDD` key as a date.
fn date_of(key: i64) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(
        i32::try_from(key / 10_000).ok()?,
        u32::try_from(key / 100 % 100).ok()?,
        u32::try_from(key % 100).ok()?,
    )
}

fn ppm(value: i64) -> f64 {
    value as f64 / 1_000_000.0
}

fn gap(field: &str, reason: impl Into<String>) -> Value {
    json!({"field": field, "reason": reason.into()})
}

// ── the run ─────────────────────────────────────────────────────────────────

/// One company item of a run.
#[derive(Clone, Debug, Default, PartialEq)]
struct Item {
    /// `f_<item>` ×10⁶; `None` = a `MISSING` row.
    f_ppm: Option<i64>,
    /// `<item>_cause`, written only when f is `MISSING`.
    cause: Option<i64>,
}

/// One instrument's rows of the run (module doc).
#[derive(Clone, Debug, Default, PartialEq)]
struct Judged {
    rule: Option<i64>,
    score_ppm: Option<i64>,
    grade: Option<i64>,
    /// `honey.2026-10-27.2`: a scored company left ungraded by the evidence gate (근거 부족) —
    /// absent under the first rule.
    grade_cause: Option<i64>,
    coverage_ppm: Option<i64>,
    listed: Option<i64>,
    since: Option<i64>,
    items: BTreeMap<&'static str, Item>,
    ext200_pct: Option<f64>,
    off_high_pct: Option<f64>,
    trend_up: Option<i64>,
    price_cause: Option<i64>,
    /// `tag_cheap` · `tag_pullback` · `tag_near_high`: `Some(None)` = a `MISSING` row, `None` = no
    /// row.
    tags: [Option<Option<i64>>; 3],
}

/// One market's newest session as the set holds it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    /// The session judged, `YYYYMMDD`.
    pub session: i64,
    /// The newest producer instant read (`ts_ns`, the run's cutoff).
    pub ts_ns: i64,
    /// The newest receipt of the rows read (`available_at_ns`).
    pub available_at_ns: i64,
    /// Canonical id → its rows.
    names: BTreeMap<String, Judged>,
}

fn missing(row: &FeatureRow<'_>) -> bool {
    matches!(row.quality, "MISSING" | "UNSUPPORTED")
}

/// A `QTY` row's integer (scale 0); `None` for a `MISSING` row.
fn qty(row: &FeatureRow<'_>) -> Option<i64> {
    (!missing(row))
        .then_some(row.value_raw)
        .flatten()
        .filter(|_| row.value_scale.unwrap_or(0) == 0)
}

/// A `STAT` row's finite value; `None` for a `MISSING` row.
fn stat(row: &FeatureRow<'_>) -> Option<f64> {
    (!missing(row))
        .then_some(row.value)
        .flatten()
        .filter(|value| value.is_finite())
}

fn major(version: &str) -> &str {
    version.split('.').next().unwrap_or(version)
}

/// The newest session of one partition's `batches` (module doc): two passes over the rows, the
/// first for each instrument's runs of the newest session, the second for the rows of each one's
/// newest. `None` when the partition holds no `session` row.
fn parse(batches: &[RecordBatch], market: MarketId) -> Result<Option<Run>, String> {
    let prefix = format!("{SET_HONEY}__");
    let session_id = format!("{prefix}session");
    let wanted = major(FEATURE_VERSION);
    let mut sessions: Vec<(String, i64, i64)> = Vec::new();
    for batch in batches {
        for row in feature_rows(std::slice::from_ref(batch)).map_err(|e| e.to_string())? {
            if row.feature_id != session_id || major(row.feature_version) != wanted {
                continue;
            }
            if let Some(session) = qty(&row) {
                sessions.push((row.instrument_id.to_owned(), row.ts_ns, session));
            }
        }
    }
    let Some(session) = sessions.iter().map(|(_, _, s)| *s).max() else {
        return Ok(None);
    };
    let mut chosen: HashMap<String, i64> = HashMap::new();
    for (id, ts_ns, judged) in sessions {
        if judged == session {
            let held = chosen.entry(id).or_insert(ts_ns);
            *held = (*held).max(ts_ns);
        }
    }
    let items = items_of(market);
    let item = |id: &str| items.iter().copied().find(|known| *known == id);
    let mut run = Run {
        session,
        ..Run::default()
    };
    for batch in batches {
        for row in feature_rows(std::slice::from_ref(batch)).map_err(|e| e.to_string())? {
            if chosen.get(row.instrument_id) != Some(&row.ts_ns)
                || major(row.feature_version) != wanted
            {
                continue;
            }
            let Some(field) = row.feature_id.strip_prefix(&prefix) else {
                continue;
            };
            run.ts_ns = run.ts_ns.max(row.ts_ns);
            run.available_at_ns = run.available_at_ns.max(row.available_at_ns);
            let held = run.names.entry(row.instrument_id.to_owned()).or_default();
            match field {
                "rule" => held.rule = qty(&row),
                "score_ppm" => held.score_ppm = qty(&row),
                "grade" => held.grade = qty(&row),
                "grade_cause" => held.grade_cause = qty(&row),
                "coverage_ppm" => held.coverage_ppm = qty(&row),
                "listed" => held.listed = qty(&row),
                "since" => held.since = qty(&row),
                "ext200_pct" => held.ext200_pct = stat(&row),
                "off_high_pct" => held.off_high_pct = stat(&row),
                "trend_up" => held.trend_up = qty(&row),
                "price_cause" => held.price_cause = qty(&row),
                "tag_cheap" => held.tags[0] = Some(qty(&row)),
                "tag_pullback" => held.tags[1] = Some(qty(&row)),
                "tag_near_high" => held.tags[2] = Some(qty(&row)),
                other => {
                    if let Some(id) = other.strip_prefix("f_").and_then(item) {
                        held.items.entry(id).or_default().f_ppm = qty(&row);
                    } else if let Some(id) = other.strip_suffix("_cause").and_then(item) {
                        held.items.entry(id).or_default().cause = qty(&row);
                    }
                }
            }
        }
    }
    Ok(Some(run))
}

/// One market's newest `scrin_honey` session as last read (module doc).
#[derive(Debug, Clone)]
pub struct HoneyRead {
    market: MarketId,
    /// Repository-relative path of the partition read (the set's folder when there is none).
    pub path: String,
    /// `OK|MISSING|UNREADABLE`.
    pub status: SourceStatus,
    /// Why not `OK`.
    pub reason: Option<String>,
    /// The `(partition, generation)` the held run came from.
    key: Option<(String, u64)>,
    /// A generation that did not read, and when it may be read again.
    failed: Option<((String, u64), Instant)>,
    run: Option<Arc<Run>>,
    /// The symbol master the codes were mapped with.
    master: Option<Arc<SymbolMaster>>,
    /// Why the symbol master was not read.
    master_reason: Option<String>,
    /// Canonical id → venue code of the listed names at the run's instant.
    codes: Arc<BTreeMap<String, String>>,
}

impl HoneyRead {
    /// Nothing read yet.
    pub fn new(market: MarketId) -> HoneyRead {
        HoneyRead {
            market,
            path: set_path(market),
            status: SourceStatus::Missing,
            reason: None,
            key: None,
            failed: None,
            run: None,
            master: None,
            master_reason: None,
            codes: Arc::default(),
        }
    }

    /// Re-reads the newest committed partition under `root` when its `CURRENT` generation moved,
    /// and maps the listed names' codes again when the run or the symbol master moved.
    pub fn refresh(&mut self, root: &Path) {
        let features = root.join("data").join(LAKE_FEATURES);
        let market = self.market;
        let newest = match newest_partition(&features, market) {
            Ok(Some(found)) => found,
            Ok(None) => return self.clear(SourceStatus::Missing, None),
            Err(error) => {
                return self.clear(
                    SourceStatus::Unreadable,
                    Some(format!("lake 읽기 실패 — {error}")),
                );
            }
        };
        let fresh = self.key.as_ref() != Some(&newest);
        let waiting = self
            .failed
            .as_ref()
            .is_some_and(|(key, at)| *key == newest && at.elapsed() < RETRY_AFTER);
        if fresh && !waiting {
            let (partition, _) = &newest;
            let read = read_committed(&features, FEATURES_DATASET, partition)
                .map_err(|error| error.to_string())
                .and_then(|found| match found {
                    Some((generation, batches)) => parse(&batches, market)
                        .map(|run| run.map(|run| ((partition.clone(), generation), run))),
                    None => Ok(None),
                });
            match read {
                Ok(Some((key, run))) => {
                    self.path = format!("data/{LAKE_FEATURES}/{FEATURES_DATASET}/{}", key.0);
                    self.key = Some(key);
                    self.failed = None;
                    self.run = Some(Arc::new(run));
                    self.status = SourceStatus::Ok;
                    self.reason = None;
                    // The codes are mapped for this run below.
                    self.master = None;
                }
                Ok(None) => {
                    self.clear(
                        SourceStatus::Missing,
                        Some(format!(
                            "{HONEY_MISSING} — {} 에 판정 세션(session) 행 없음",
                            newest.0
                        )),
                    );
                    self.failed = Some((newest, Instant::now()));
                }
                Err(error) => {
                    self.clear(
                        SourceStatus::Unreadable,
                        Some(format!("lake 읽기 실패 — {}: {error}", newest.0)),
                    );
                    self.failed = Some((newest, Instant::now()));
                }
            }
        }
        let Some(run) = self.run.clone() else {
            return;
        };
        let canonical = root.join("data").join(LAKE_CANONICAL);
        match stock_symbol::arrow_io::load_committed_cached(&canonical, market) {
            Ok(master) => {
                if self
                    .master
                    .as_ref()
                    .is_none_or(|held| !Arc::ptr_eq(held, &master))
                {
                    self.codes = Arc::new(
                        run.names
                            .iter()
                            .filter(|(_, judged)| judged.listed == Some(1))
                            .filter_map(|(id, _)| {
                                super::setup_screen::symbol_of(&master, market, id, run.ts_ns)
                                    .map(|code| (id.clone(), code))
                            })
                            .collect(),
                    );
                    self.master = Some(master);
                    self.master_reason = None;
                }
            }
            Err(error) => {
                self.master = None;
                self.codes = Arc::default();
                self.master_reason = Some(error.to_string());
            }
        }
    }

    fn clear(&mut self, status: SourceStatus, reason: Option<String>) {
        self.path = set_path(self.market);
        self.status = status;
        self.reason = reason;
        self.key = None;
        self.run = None;
        self.master = None;
        self.codes = Arc::default();
    }

    /// `source.files[]` entry.
    pub fn file(&self) -> SourceFile {
        SourceFile {
            name: match self.market {
                MarketId::Kr => "scrin_honey_kr",
                MarketId::Us => "scrin_honey_us",
            },
            path: self.path.clone(),
            mtime: self
                .run
                .as_ref()
                .and_then(|run| rfc3339_micros(run.available_at_ns.div_euclid(1_000))),
            status: self.status,
            blank_reason: match self.status {
                SourceStatus::Ok => None,
                _ => Some(
                    self.reason
                        .clone()
                        .unwrap_or_else(|| HONEY_MISSING.to_string()),
                ),
            },
        }
    }

    /// What was read, as a comparable key (a new generation or master moves the screener).
    pub fn fingerprint(&self) -> String {
        format!(
            "{:?}|{}|{:?}|",
            self.key,
            self.status.code(),
            self.master.as_ref().map(|m| Arc::as_ptr(m) as usize)
        )
    }
}

/// The set's folder, repository-relative.
fn set_path(market: MarketId) -> String {
    format!(
        "data/{LAKE_FEATURES}/{FEATURES_DATASET}/market={}/scope=INSTRUMENT/set={SET_HONEY}",
        market.code()
    )
}

/// The newest `period=` partition of the set with a committed generation, and that generation.
fn newest_partition(features: &Path, market: MarketId) -> Result<Option<(String, u64)>, String> {
    for period in super::setup_screen::periods(features, market, SET_HONEY)? {
        let partition = instrument_features_segment(market, SET_HONEY, &period);
        let dir = stock_lake::layout::partition_dir(features, FEATURES_DATASET, &partition)
            .map_err(|e| format!("{partition}: {e}"))?;
        if let Some(generation) =
            stock_lake::layout::read_current(&dir).map_err(|e| format!("{partition}: {e}"))?
        {
            return Ok(Some((partition, generation)));
        }
    }
    Ok(None)
}

// ── the runner's facts ──────────────────────────────────────────────────────

/// The A/B card a name is a candidate with.
struct Card {
    grade: String,
    strategy: String,
    setup: String,
    score_ppm: u32,
}

/// The runner's facts of one market by venue code (module doc).
#[derive(Default)]
struct Overlay {
    /// Why the runner's facts cannot be stated.
    blank: Option<String>,
    cards: HashMap<String, Card>,
    below: BTreeSet<String>,
    held: BTreeSet<String>,
    /// The newest day-record session read.
    session: Option<String>,
    /// Runner ids of the day records the deployment's instruments do not name.
    unmapped: BTreeSet<String>,
}

fn overlay(read: &RuntimeRead, market: &str) -> Overlay {
    let mut out = Overlay::default();
    if let Some(why) = runtime::candidate_blank(read) {
        out.blank = Some(why);
        return out;
    }
    let mut day = DayCards::default();
    for deployment in &read.deployments {
        match super::discover::read_runtime(&deployment.state_dir) {
            Ok(conn) => day.read(&conn, market, None),
            Err(why) => day.unread(why),
        }
    }
    if !day.errors().is_empty() {
        out.blank = Some(day.errors().join("; "));
        return out;
    }
    let code_of = |id: &str| read.instruments.symbol(id).map(str::to_owned);
    for card in day.cards() {
        let row = &card.row;
        if out.session.as_deref() < Some(row.session.as_str()) {
            out.session = Some(row.session.clone());
        }
        let Some(code) = code_of(&row.symbol) else {
            out.unmapped.insert(row.symbol.clone());
            continue;
        };
        // A card fallen to C or D is no longer an A/B card (`candidate_day.last_grade`).
        let grade = card.last_grade.as_deref().unwrap_or(&row.grade);
        if !CANDIDATE_DAY_GRADES.contains(&grade) {
            out.below.insert(code);
            continue;
        }
        let better = out.cards.get(&code).is_none_or(|held| {
            (grade, Reverse(row.score_ppm), row.strategy.as_str())
                < (
                    held.grade.as_str(),
                    Reverse(held.score_ppm),
                    held.strategy.as_str(),
                )
        });
        if better {
            out.cards.insert(
                code,
                Card {
                    grade: grade.to_owned(),
                    strategy: row.strategy.clone(),
                    setup: row.setup.clone(),
                    score_ppm: row.score_ppm,
                },
            );
        }
    }
    for (session, _, id) in day.low() {
        if out.session.as_deref() < Some(session.as_str()) {
            out.session = Some(session.clone());
        }
        match code_of(id) {
            Some(code) => {
                out.below.insert(code);
            }
            None => {
                out.unmapped.insert(id.clone());
            }
        }
    }
    out.held = runtime::interest_parts(read, market)
        .0
        .into_iter()
        .collect();
    out
}

impl Overlay {
    /// The status of `code` and its card (module doc).
    fn status(&self, code: &str) -> (&'static str, Option<&Card>) {
        if let Some(card) = self.cards.get(code) {
            ("CANDIDATE", Some(card))
        } else if self.held.contains(code) {
            ("HELD", None)
        } else if self.below.contains(code) {
            ("SETUP_BELOW", None)
        } else {
            ("WAITING", None)
        }
    }
}

/// The deployment's trading-day calendar of `market`, or why there is none.
fn calendar_of(
    read: &RuntimeRead,
    market: MarketId,
) -> Result<Arc<dyn MarketCalendar + Send + Sync>, String> {
    let (shadow, _) = super::outlook::shadow(&read.config)?;
    shadow.market_calendar(market).ok_or_else(|| {
        format!(
            "배포 설정에 {} 거래일 달력이 없음 — 이 시장을 거래하는 계좌 없음",
            market.code()
        )
    })
}

/// The sessions from `since` to `session`, both counted, on `calendar` — calendar days without
/// one; why not when the calendar does not know a day of the span.
fn span(
    calendar: Option<&dyn TradingDayVerdict>,
    since: NaiveDate,
    session: NaiveDate,
) -> Result<i64, String> {
    if since > session {
        return Err(format!(
            "편입 첫 세션 {since} 이 판정 세션 {session} 보다 뒤 — 날수를 세지 않음"
        ));
    }
    let Some(calendar) = calendar else {
        return Ok((session - since).num_days() + 1);
    };
    let unknown = || format!("거래일 달력이 {since} ~ {session} 의 날을 다 알지 못함");
    let after = trading_days_between(calendar, since, session)
        .map_err(|error| error.to_string())?
        .ok_or_else(unknown)?;
    let first = calendar.is_open_day(since).ok_or_else(unknown)?;
    Ok(i64::from(after) + i64::from(first))
}

/// The core screen's sector of each code (`discover::Latest`), or why there is none.
fn sectors(core: &Latest) -> Result<HashMap<String, Value>, String> {
    let Some(summary) = &core.summary else {
        return Err(core
            .reason
            .clone()
            .unwrap_or_else(|| super::discover::CORE_MISSING.to_string()));
    };
    Ok(summary["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            row["symbol"]
                .as_str()
                .map(|code| (code.to_owned(), row["sector"].clone()))
        })
        .collect())
}

// ── the block ───────────────────────────────────────────────────────────────

/// A row's place in the list (module doc, "Order"): the status's rank, the score high to low,
/// the code.
type RowOrder = (u8, Reverse<i64>, String);

/// An item's word on the stock grade's ladder (`stock_strategy::playbook::profile`
/// `STOCK_GRADE_CUTS_PPM`: 0.75 · 0.55 · 0.35): 포화 at the item's top anchor, 강함 · 양호 · 보통 ·
/// 약함 below (UI audit 11-02 §5-9 E8 — the screen showed the raw 1.00 · 0.90 · 0.80).
fn item_word(f_ppm: i64) -> &'static str {
    let [s, a, b] = stock_strategy::playbook::profile::STOCK_GRADE_CUTS_PPM;
    if f_ppm >= 1_000_000 {
        "포화"
    } else if f_ppm >= i64::from(s) {
        "강함"
    } else if f_ppm >= i64::from(a) {
        "양호"
    } else if f_ppm >= i64::from(b) {
        "보통"
    } else {
        "약함"
    }
}

/// One company item of a row: `{id, f, word, cause}` with why a blank is blank.
fn item_json(id: &str, item: &Item) -> Value {
    let name = item.cause.and_then(cause_name);
    let mut out = json!({
        "id": id,
        "f": item.f_ppm.map(ppm),
        "word": item.f_ppm.map(item_word),
        "cause": name,
    });
    let unknown = match (item.cause, name) {
        (Some(_), Some(name)) => blank::unjudgeable(
            format!("이 항목 값을 계산하지 못함 — 원인 {name}"),
            "scrin_story",
            name,
        ),
        (Some(code), None) => blank::unjudgeable(
            format!(
                "이 항목 값을 계산하지 못함 — 원인 코드 {code} 가 STORY_CAUSES · ITEM_CAUSES 사전에 없음"
            ),
            "scrin_honey 원인 행",
            "사전에 없는 코드",
        ),
        (None, _) => blank::unjudgeable(
            "이 항목 값이 비었는데 생산자가 원인 행을 쓰지 않음",
            "scrin_honey 원인 행",
            "행 없음",
        ),
    };
    let known = item.f_ppm.is_some();
    blank::reason_nulls(&mut out, |key| match key {
        "cause" if known => blank::not_applicable("값이 있어 원인 없음"),
        _ => unknown.clone(),
    });
    out
}

/// A row's price-state blanks: the producer's cause, else that it wrote none.
fn price_reason(judged: &Judged) -> Value {
    match judged.price_cause {
        Some(code) => {
            let name = cause_name(code).map_or_else(|| format!("코드 {code}"), str::to_owned);
            blank::unjudgeable(
                format!("가격 상태를 계산하지 못함 — 원인 {name}"),
                "완료 일봉(D1) 252개",
                &name,
            )
        }
        None => blank::unjudgeable(
            "생산자가 가격 상태를 MISSING 으로 씀(원인 행 없음)",
            "scrin_honey",
            "MISSING",
        ),
    }
}

/// The three tags of a row, each `true` · `false` · `null` with why.
fn tags_json(judged: &Judged) -> Value {
    let mut out = Map::new();
    for ((_, key, _), tag) in TAGS.iter().zip(judged.tags) {
        out.insert((*key).to_owned(), json!(tag.flatten().map(|v| v == 1)));
    }
    let mut out = Value::Object(out);
    let price = judged.price_cause.and_then(cause_name);
    blank::reason_nulls(&mut out, |key| {
        let index = TAGS.iter().position(|(_, k, _)| *k == key);
        match index.and_then(|i| judged.tags[i]) {
            Some(_) => blank::unjudgeable(
                match price {
                    Some(cause) => format!(
                        "꼬리표에 필요한 값 중 모르는 것이 있음 — 생산자가 MISSING 으로 씀(가격 상태 원인 {cause})"
                    ),
                    None => "꼬리표에 필요한 값 중 모르는 것이 있음 — 생산자가 MISSING 으로 씀"
                        .to_string(),
                },
                "scrin_honey",
                "MISSING",
            ),
            None => blank::unjudgeable("생산자 행에 이 꼬리표 없음", "scrin_honey", "행 없음"),
        }
    });
    out
}

/// `ui.screener.v1` `markets.<M>.discover` — the 꿀종목 block of `honey`'s market (module doc),
/// the core screen `core` giving the sector; `(block, why it is null)`.
pub(super) fn block(
    view: &View<'_>,
    read: &RuntimeRead,
    honey: &HoneyRead,
    core: &Latest,
) -> (Value, Value) {
    let market = honey.market;
    let code_m = market.code();
    let Some(run) = &honey.run else {
        let why = honey
            .reason
            .clone()
            .unwrap_or_else(|| HONEY_MISSING.to_string());
        let reason = match honey.status {
            SourceStatus::Unreadable => blank::error(why.clone(), &honey.path, &why, None),
            _ => blank::not_ready(why, None, None, ""),
        };
        return (Value::Null, reason);
    };
    let overlay = overlay(read, code_m);
    let calendar = calendar_of(read, market);
    let session = date_of(run.session);
    let sectors = sectors(core);
    let mut gaps = Vec::new();

    let mut grades: BTreeMap<&str, u64> = StockGrade::ALL.iter().map(|g| (g.code(), 0)).collect();
    // 근거 부족 (`honey.2026-10-27.2`, the evidence gate): scored, not graded — a key of its own
    // beside S · A · B · C, only for a run written under the gate (a first-rule run had none).
    if run.names.values().any(|j| j.rule == Some(HONEY_RULE_CODE)) {
        grades.insert(GRADE_SHORT, 0);
    }
    let mut scored = 0_u64;
    let mut listed = Vec::new();
    for (id, judged) in &run.names {
        if judged.score_ppm.is_some() {
            scored += 1;
        }
        if let Some(grade) = judged.grade.and_then(grade_of) {
            *grades.entry(grade).or_default() += 1;
        } else if judged.grade_cause.is_some() {
            *grades.entry(GRADE_SHORT).or_default() += 1;
        }
        if judged.listed == Some(1) {
            listed.push((id, judged));
        }
    }
    let rules: BTreeSet<i64> = run.names.values().filter_map(|j| j.rule).collect();

    let mut statuses: BTreeMap<&str, u64> = STATUSES.iter().map(|s| (*s, 0)).collect();
    let mut tag_counts: BTreeMap<&str, u64> = TAGS.iter().map(|(_, _, c)| (*c, 0)).collect();
    let (mut uncoded, mut unsectored, mut unspanned) = (0_usize, 0_usize, 0_usize);
    let mut rows: Vec<(RowOrder, Value)> = Vec::new();
    for (id, judged) in listed {
        let code = honey.codes.get(id.as_str()).cloned();
        if code.is_none() {
            uncoded += 1;
        }
        let (name, name_why) = match &code {
            Some(code) => view.name(Some(code_m), Some(code.as_str()), None),
            None => (
                Value::Null,
                Some(match &honey.master_reason {
                    Some(error) => {
                        format!("심볼 마스터를 읽지 못해 종목 코드 · 이름을 잇지 않음 — {error}")
                    }
                    None => "심볼 마스터가 판정 시점의 상장을 찾지 못해 종목 코드 · 이름 없음"
                        .to_string(),
                }),
            ),
        };
        let (sector, sector_why) = match (&sectors, &code) {
            (Err(why), _) => (Value::Null, why.clone()),
            (Ok(_), None) => (
                Value::Null,
                "종목 코드를 몰라 core 스크린 행을 잇지 않음".to_string(),
            ),
            (Ok(map), Some(code)) => match map.get(code) {
                Some(Value::String(text)) if !text.trim().is_empty() => {
                    (json!(text), String::new())
                }
                Some(_) => (Value::Null, "core 스크린 행에 업종 없음".to_string()),
                None => (
                    Value::Null,
                    "core 스크린 순위 행에 없음(스크린 제외 종목)".to_string(),
                ),
            },
        };
        if sector.is_null() {
            unsectored += 1;
        }
        let state = match (&overlay.blank, &code) {
            (Some(why), _) => Err(blank::unjudgeable(
                why.clone(),
                "러너 상태 DB(runtime.sqlite) 일일 후보 기록 · 보유",
                "읽지 못함",
            )),
            (None, None) => Err(blank::unjudgeable(
                "종목 코드를 몰라 러너 기록과 잇지 않음",
                "심볼 마스터",
                "상장 없음",
            )),
            (None, Some(code)) => Ok(overlay.status(code)),
        };
        let card_why = match &state {
            Err(why) => why.clone(),
            Ok(("HELD", _)) => blank::not_applicable(
                "보유 종목 — 러너 최근 세션 일일 후보 기록에 이 종목의 A/B 카드 없음",
            ),
            Ok(("SETUP_BELOW", _)) => blank::not_applicable(
                "셋업은 있으나 러너 카드 등급이 B 미만(C · D) — 진입 후보 카드가 아니라 등급 · 전략 · 셋업을 싣지 않음",
            ),
            Ok(_) => blank::not_applicable(
                "러너 최근 세션 일일 후보 기록에 이 종목의 셋업 · 카드 없음 — 셋업 대기",
            ),
        };
        let (status, card) = match &state {
            Ok((status, card)) => {
                *statuses.entry(*status).or_default() += 1;
                (Some(*status), *card)
            }
            Err(_) => (None, None),
        };
        let (days, days_why) = match (judged.since.and_then(date_of), session) {
            (Some(since), Some(session)) => {
                let calendar = calendar
                    .as_ref()
                    .ok()
                    .map(|c| &**c as &dyn TradingDayVerdict);
                match span(calendar, since, session) {
                    Ok(days) => (Some(days), String::new()),
                    Err(why) => {
                        unspanned += 1;
                        (None, why)
                    }
                }
            }
            _ => (
                None,
                "편입 첫 세션(since) 또는 판정 세션이 날짜가 아님 — 날수를 세지 않음".to_string(),
            ),
        };
        for ((_, _, count), tag) in TAGS.iter().zip(judged.tags) {
            if tag.flatten() == Some(1) {
                *tag_counts.entry(*count).or_default() += 1;
            }
        }
        let items: Vec<Value> = items_of(market)
            .iter()
            .filter_map(|item| judged.items.get(item).map(|found| item_json(item, found)))
            .collect();
        // A name the master does not name at the run's instant stands under its master id (the
        // gap says how many), as on the setups screen.
        let mut row = json!({
            "code": code.clone().unwrap_or_else(|| id.clone()),
            "instrument_id": id,
            "name": name,
            "sector": sector,
            "score": judged.score_ppm.map(ppm),
            "score_ppm": judged.score_ppm,
            "grade": judged.grade.and_then(grade_of),
            "coverage": judged.coverage_ppm.map(ppm),
            "items": items,
            "tags": tags_json(judged),
            "ext200_pct": judged.ext200_pct,
            "off_high_pct": judged.off_high_pct,
            "trend_up": judged.trend_up.map(|v| v == 1),
            "status": status,
            "card_grade": card.map(|c| c.grade.clone()),
            "strategy": card.map(|c| c.strategy.clone()),
            "setup": card.map(|c| c.setup.clone()),
            "since": judged.since.and_then(date_of).map(|d| d.to_string()),
            "days": days,
        });
        let status_why = state.as_ref().err().cloned();
        let price_why = price_reason(judged);
        blank::reason_nulls(&mut row, |key| match key {
            "name" => blank::unjudgeable(
                name_why
                    .clone()
                    .unwrap_or_else(|| "종목 이름을 찾지 못함".to_string()),
                "종목 사전",
                "이름 없음",
            ),
            "sector" => blank::unjudgeable(sector_why.clone(), "core 스크린 행 sector", "값 없음"),
            "ext200_pct" | "off_high_pct" | "trend_up" => price_why.clone(),
            "status" => status_why.clone().unwrap_or_else(|| {
                blank::unjudgeable("러너 상태를 읽지 못함", "러너", "읽지 못함")
            }),
            "card_grade" | "strategy" | "setup" => card_why.clone(),
            "days" => {
                blank::unjudgeable(days_why.clone(), "편입 첫 세션 · 거래일 달력", "셀 수 없음")
            }
            "since" => blank::unjudgeable(
                "생산자가 편입 첫 세션(since)을 쓰지 않음",
                "scrin_honey since",
                "MISSING",
            ),
            "score" | "score_ppm" | "grade" | "coverage" => blank::unjudgeable(
                "생산자가 회사 점수를 MISSING 으로 씀(알려진 회사 항목 없음)",
                "scrin_honey score_ppm",
                "MISSING",
            ),
            _ => blank::unjudgeable(
                format!("생산자 행에 {key} 값 없음"),
                "scrin_honey",
                "값 없음",
            ),
        });
        let rank = status.map_or(STATUSES.len(), |s| {
            STATUSES
                .iter()
                .position(|known| *known == s)
                .unwrap_or(STATUSES.len())
        });
        let order = (
            u8::try_from(rank).unwrap_or(u8::MAX),
            Reverse(judged.score_ppm.unwrap_or(i64::MIN)),
            code.clone().unwrap_or_else(|| id.clone()),
        );
        rows.push((order, row));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let row_count = rows.len();

    if let Some(error) = &honey.master_reason {
        gaps.push(gap(
            "code",
            format!("심볼 마스터를 읽지 못해 종목 코드를 잇지 않음 — {error}"),
        ));
    } else if uncoded > 0 {
        gaps.push(gap(
            "code",
            format!(
                "심볼 마스터가 판정 시점의 {code_m} 상장을 찾지 못한 행 {uncoded}개 — code 칸에 마스터 id 를 두고 러너 상태를 잇지 않음"
            ),
        ));
    }
    if let Some(why) = &overlay.blank {
        gaps.push(gap(
            "status",
            format!("러너 기록을 읽지 못해 상태를 싣지 않음 — {why}"),
        ));
    } else if !overlay.unmapped.is_empty() {
        gaps.push(gap(
            "status",
            format!(
                "러너 일일 후보 기록의 종목 {}개가 배포 설정(shadow_config instruments)에 없어 잇지 못함",
                overlay.unmapped.len()
            ),
        ));
    }
    let days_basis = match &calendar {
        Ok(_) => DAYS_SESSIONS,
        Err(why) => {
            gaps.push(gap(
                "days",
                format!("거래일 달력이 없어 편입 날수를 달력일로 셈(첫날 · 판정일 포함) — {why}"),
            ));
            DAYS_CALENDAR
        }
    };
    if unspanned > 0 {
        gaps.push(gap(
            "days",
            format!("거래일 달력이 편입 구간을 다 알지 못해 날수가 빈 행 {unspanned}개"),
        ));
    }
    match &sectors {
        Err(why) => gaps.push(gap(
            "sector",
            format!("업종 원천(core 스크린) 없음 — {why}"),
        )),
        Ok(_) if unsectored > 0 => gaps.push(gap(
            "sector",
            format!("업종이 빈 행 {unsectored}개 — core 스크린 순위 행에 없거나 업종 없음"),
        )),
        Ok(_) => {}
    }
    // The run's one rule, if this desk knows it — the gate's or the first one (a run written before
    // the gate is read as written: no 근거 부족 key filled).
    let rule_name = match rules.iter().copied().collect::<Vec<_>>().as_slice() {
        [code] if *code == HONEY_RULE_CODE => Some(HONEY_RULE),
        [code] if *code == HONEY_RULE_CODE_V1 => Some(HONEY_RULE_V1),
        _ => None,
    };
    let rule_known = rule_name.is_some();
    if !rule_known {
        gaps.push(gap(
            "rule",
            format!(
                "판정 행 규칙 {rules:?} — 이 데스크가 아는 {HONEY_RULE}({HONEY_RULE_CODE}) · {HONEY_RULE_V1}({HONEY_RULE_CODE_V1}) 와 다름"
            ),
        ));
    }

    // Every status key stays; a runner that cannot be read counts none of them (null with why),
    // never zero.
    let mut status_counts = json!(statuses);
    if let Some(why) = &overlay.blank {
        if let Value::Object(map) = &mut status_counts {
            for count in map.values_mut() {
                *count = Value::Null;
            }
        }
        blank::reason_nulls(&mut status_counts, |_| {
            blank::unjudgeable(why.clone(), "러너 상태 DB(runtime.sqlite)", "읽지 못함")
        });
    }
    let counts = json!({
        "names": run.names.len(),
        "scored": scored,
        "listed": row_count,
        "grades": grades,
        "status": status_counts,
        "tags": tag_counts,
    });
    let mut block = json!({
        "rule": rule_name,
        "session": session.map(|d| d.to_string()),
        "produced_at": rfc3339_micros(run.available_at_ns.div_euclid(1_000)),
        "file": honey.path,
        "runner_session": overlay.session,
        "days_basis": days_basis,
        "counts": counts,
        "gaps": gaps,
        "rows": rows.into_iter().map(|(_, row)| row).collect::<Vec<_>>(),
    });
    let runner_why = overlay.blank.clone();
    blank::reason_nulls(&mut block, |key| match key {
        "rule" => blank::unjudgeable(
            format!(
                "판정 행 규칙 {rules:?} 이 {HONEY_RULE}({HONEY_RULE_CODE}) · {HONEY_RULE_V1}({HONEY_RULE_CODE_V1}) 가 아님"
            ),
            "scrin_honey rule",
            "다른 규칙",
        ),
        "runner_session" => match &runner_why {
            Some(why) => {
                blank::unjudgeable(why.clone(), "러너 상태 DB(runtime.sqlite)", "읽지 못함")
            }
            None => blank::not_applicable("러너 일일 후보 기록에 이 시장 세션 없음"),
        },
        _ => blank::unjudgeable(
            format!("꿀종목 판정 행에서 {key} 를 정하지 못함"),
            "scrin_honey",
            "값 없음",
        ),
    });
    (block, Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet as Set;
    use stock_data::calendar::TradingDaySet;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("date")
    }

    #[test]
    fn days_count_the_sessions_both_ends_or_calendar_days_without_a_calendar() {
        // 2026-09-17 (Thu) … 2026-09-22 (Tue): four sessions, six calendar days.
        let open: Set<NaiveDate> = ["2026-09-17", "2026-09-18", "2026-09-21", "2026-09-22"]
            .into_iter()
            .map(day)
            .collect();
        let calendar =
            TradingDaySet::kr(open, (day("2026-09-01"), day("2026-09-30")), "t").expect("calendar");
        let cal = Some(&calendar as &dyn TradingDayVerdict);
        assert_eq!(span(cal, day("2026-09-17"), day("2026-09-22")), Ok(4));
        assert_eq!(span(cal, day("2026-09-22"), day("2026-09-22")), Ok(1));
        assert_eq!(span(None, day("2026-09-17"), day("2026-09-22")), Ok(6));
        // A span the calendar does not cover is unknown, never a partial count.
        assert!(span(cal, day("2026-08-28"), day("2026-09-22")).is_err());
        assert!(span(None, day("2026-09-23"), day("2026-09-22")).is_err());
    }

    #[test]
    fn grade_and_cause_codes_read_the_producers_tables() {
        assert_eq!(grade_of(0), Some("S"));
        assert_eq!(grade_of(3), Some("C"));
        assert_eq!(grade_of(4), None);
        assert_eq!(cause_name(11), Some("WINDOW_SHORT"));
        assert_eq!(cause_name(901), Some("ROW_ABSENT"));
        assert_eq!(cause_name(-1), None);
        assert_eq!(date_of(20_261_023), Some(day("2026-10-23")));
        assert_eq!(date_of(20_261_399), None);
    }
}
