//! The 꿀종목 list — `ui.screener.v1` `markets.<KR|US>.discover` (정민님 2026-11-03 03:4x: "매일 장에서
//! 나온 S등급 애들 거따 쌓아가면 … 꿀종목은 종목 자체의 등급으로 판단하는거 … 셋업등급도 표시는
//! 해줘야할듯"; DESK-1101-RUN L-3): every name the day's **stock grade** — the grade the entry gate
//! reads — graded S on some day, accumulated, with its grade now and the runner's own facts beside
//! it. The desk judges nothing. (Until 11-03 the list was the story run's company grade S, the
//! `scrin_honey` set — another grade on another table, which left the stock grade's S names out.)
//!
//! **Reading** ([`HoneyRead::refresh`]). The stock grade's fill records
//! (`stock_analysis::grade_inputs`, `data/state/grade_inputs/<M>-<YYYY-MM-DD>.records.json`, one
//! file a market-day holding each name's newest record of that day): every file of the market,
//! each read again only when its modified time moved. Only the `batch` records count — the
//! scheduled fill of the runner's names, the records the gate reads (R-10); a desk 종목분석
//! request's record is no day's grade. A file that does not read is a gap; the others stand.
//!
//! **Rows**: a name with a batch record graded S on at least one day — the S days counted (`s_days`,
//! the first `s_first` and the last `s_last`), its grade now from its newest batch record (`grade`,
//! `score` = its story score, `coverage`, the record's table `grade_table` — `GRADE`, or `GRADE_US`
//! since `stock-grade.2026-11-03.1` — and its day `grade_day`). A name stays once it was S: its
//! grade now may be lower, and the row says so. The batch grades only the names with an A/B card
//! that day, so a name enters with a setup and stays after it is gone.
//!
//! **The runner's facts** (`Overlay`, every deployment's, read as the runner keeps them):
//! `status` is `CANDIDATE` when the market's latest session of the runner's day record
//! (`candidate_day`, `analysis::bot::DayCards` — the runner's own restart rule) holds an A or B
//! card of the name (`card_grade`, `card_score`, `strategy`, `setup` from it: the better grade,
//! then the higher card score), else `HELD` when the runner holds it (`open_positions` with a
//! quantity, `runtime::interest_parts`), else `SETUP_BELOW` when that session has a card of it
//! under B (a C/D name of `candidate_day_names`, or an A/B card fallen to C or D — its letter in
//! `card_grade`, 정민님 11-03 "셋업등급도 표시" — a held name's too; the day record keeps no C/D
//! score, so `card_score` is blank with why), else `WAITING`. A runner that cannot be read leaves `status` blank with
//! why — never `WAITING` — and each `counts.status` key `null` with why, never 0.
//!
//! **Distance to the entry** (`entry_atr`, `entry_strategy`): the runner's HOT demand document
//! (`hot_demand.v1`, `stock_stream::hot_demand`, every deployment's state directory) — its
//! candidate claims (`ENTRY_NEAR_CANDIDATE`) of the name, the nearest: |the freshest completed
//! close − the entry line| ÷ the daily ATR, as the runner computed it when it last wrote the
//! document (`hot_at`), and that claim's strategy. A claim without a distance says the runner's
//! cause (`NO_LINE` · `NO_CLOSE` · `NO_ATR`); no claim = no live setup of the name; a document
//! missing or older than `HOT_DEMAND_STALE_NS` = blank with why. `live_setup` says whether the
//! name has a setup now — a card of the latest session (A–D) or a candidate claim: `false` only
//! when both sources read and neither holds one (the desk's '셋업 없음'), `null` with why when
//! one did not read and the other holds none.
//!
//! **Order**: `CANDIDATE`, `HELD`, `SETUP_BELOW`, `WAITING`, an unknown status last; within one,
//! the grade now (S first, ungraded last), the last S day newest first, the score high to low,
//! then the code. `counts`: `names` (every name with a batch record), `listed`, `grades` (the
//! listed rows' grade now, S · A · B · C · `UNGRADED`) and `status`. No record file of the market
//! is the block `null` with why.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use stock_analysis::grade_inputs::{
    GradeRecord, RecordDay, TRIGGER_BATCH, grade_table_code, read_records,
};
use stock_domain::market::MarketId;
use stock_domain::sqlite::day_records::CANDIDATE_DAY_GRADES;
use stock_stream::hot_demand::{DemandReason, HOT_DEMAND_STALE_NS, HotDemandDocument};

use super::analysis::bot::DayCards;
use super::blank;
use super::briefing::View;
use super::discover::Latest;
use super::envelope::SourceFile;
use super::runtime::{self, RuntimeRead};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;

/// The record files' folder, repository-relative (`stock_analysis::grade_inputs::records_path`).
pub const RECORDS_DIR: &str = "data/state/grade_inputs";
/// Why a market has no record file (the grade fill has not written one).
pub const HONEY_MISSING: &str = "종목 등급 기록 없음 — 종목 등급 채움 작업(grade_inputs)이 이 시장의 기록 파일을 아직 쓰지 않음 (data/state/grade_inputs)";
/// A listed name's statuses, in the list's order (module doc).
pub const STATUSES: [&str; 4] = ["CANDIDATE", "HELD", "SETUP_BELOW", "WAITING"];
/// The stock grades, strongest first (`grade_inputs::Grade`'s codes).
pub const GRADES: [&str; 4] = ["S", "A", "B", "C"];
/// `counts.grades`' key of a listed name whose newest batch record is ungraded.
pub const GRADE_NONE: &str = "UNGRADED";

fn ppm(value: u32) -> f64 {
    f64::from(value) / 1_000_000.0
}

fn gap(field: &str, reason: impl Into<String>) -> Value {
    json!({"field": field, "reason": reason.into()})
}

/// Microseconds since the epoch of a file time (`None` before it).
fn micros_of(at: SystemTime) -> Option<i64> {
    at.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_micros()).ok())
}

// ── the records ─────────────────────────────────────────────────────────────

/// One market's stock grade record files as last read (module doc, "Reading").
#[derive(Debug, Clone)]
pub struct HoneyRead {
    market: MarketId,
    /// Repository-relative path of the folder read.
    pub path: String,
    /// `OK|MISSING|UNREADABLE`.
    pub status: SourceStatus,
    /// Why not `OK`.
    pub reason: Option<String>,
    /// Each file read: its modified time and its day.
    files: BTreeMap<PathBuf, (SystemTime, Arc<RecordDay>)>,
    /// Each file that did not read, and why.
    unread: BTreeMap<PathBuf, String>,
}

impl HoneyRead {
    /// Nothing read yet.
    pub fn new(market: MarketId) -> HoneyRead {
        HoneyRead {
            market,
            path: RECORDS_DIR.to_string(),
            status: SourceStatus::Missing,
            reason: None,
            files: BTreeMap::new(),
            unread: BTreeMap::new(),
        }
    }

    /// Re-reads each of the market's record files under `root` whose modified time moved; forgets
    /// the files gone.
    pub fn refresh(&mut self, root: &Path) {
        let dir = root.join(RECORDS_DIR);
        let listing = match std::fs::read_dir(&dir) {
            Ok(listing) => listing,
            Err(error) => {
                self.files.clear();
                self.unread.clear();
                (self.status, self.reason) = if error.kind() == std::io::ErrorKind::NotFound {
                    (SourceStatus::Missing, None)
                } else {
                    (
                        SourceStatus::Unreadable,
                        Some(format!("등급 기록 폴더를 읽지 못함 — {error}")),
                    )
                };
                return;
            }
        };
        let prefix = format!("{}-", self.market.code());
        let mut seen = BTreeSet::new();
        for entry in listing.flatten() {
            let file_name = entry.file_name();
            let Some(day) = file_name
                .to_str()
                .and_then(|name| name.strip_prefix(&prefix))
                .and_then(|rest| rest.strip_suffix(".records.json"))
            else {
                continue;
            };
            if chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_err() {
                continue;
            }
            let path = entry.path();
            seen.insert(path.clone());
            let modified = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .unwrap_or(UNIX_EPOCH);
            if self
                .files
                .get(&path)
                .is_some_and(|(held, _)| *held == modified)
            {
                continue;
            }
            match read_records(&path) {
                Ok(Some(records)) if records.market == self.market.code() && records.day == day => {
                    self.unread.remove(&path);
                    self.files.insert(path, (modified, Arc::new(records)));
                }
                Ok(Some(records)) => {
                    self.files.remove(&path);
                    self.unread.insert(
                        path,
                        format!(
                            "파일 이름과 내용이 다름 — 내용은 {} {}",
                            records.market, records.day
                        ),
                    );
                }
                Ok(None) => {
                    self.files.remove(&path);
                }
                Err(error) => {
                    self.files.remove(&path);
                    self.unread.insert(path, error.to_string());
                }
            }
        }
        self.files.retain(|path, _| seen.contains(path));
        self.unread.retain(|path, _| seen.contains(path));
        (self.status, self.reason) = if !self.files.is_empty() {
            (SourceStatus::Ok, None)
        } else if self.unread.is_empty() {
            (SourceStatus::Missing, None)
        } else {
            (
                SourceStatus::Unreadable,
                Some(format!(
                    "등급 기록 파일을 하나도 읽지 못함 — {}",
                    self.unread_text()
                )),
            )
        };
    }

    fn unread_text(&self) -> String {
        self.unread
            .iter()
            .map(|(path, why)| {
                let name = path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                format!("{name}: {why}")
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// The newest modified time of the files read.
    fn newest_modified(&self) -> Option<SystemTime> {
        self.files.values().map(|(modified, _)| *modified).max()
    }

    /// `source.files[]` entry.
    pub fn file(&self) -> SourceFile {
        SourceFile {
            name: match self.market {
                MarketId::Kr => "grade_records_kr",
                MarketId::Us => "grade_records_us",
            },
            path: self.path.clone(),
            mtime: self
                .newest_modified()
                .and_then(micros_of)
                .and_then(rfc3339_micros),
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

    /// What was read, as a comparable key (a file read again or gone moves the screener).
    pub fn fingerprint(&self) -> String {
        let mut out = format!("{}|", self.status.code());
        for (path, (modified, _)) in &self.files {
            out.push_str(&format!("{}:{modified:?}|", path.display()));
        }
        for path in self.unread.keys() {
            out.push_str(&format!("!{}|", path.display()));
        }
        out
    }
}

/// One name's batch records, accumulated (module doc, "Rows").
struct Accum<'a> {
    /// The days its batch record graded it S.
    s_days: BTreeSet<&'a str>,
    /// Its newest batch record and that record's day.
    newest: (&'a str, &'a GradeRecord),
}

/// Every name with a batch record in `files`, by symbol.
fn accumulate(
    files: &BTreeMap<PathBuf, (SystemTime, Arc<RecordDay>)>,
) -> BTreeMap<&str, Accum<'_>> {
    let mut names: BTreeMap<&str, Accum<'_>> = BTreeMap::new();
    for (_, day) in files.values() {
        for (symbol, record) in &day.records {
            if record.trigger != TRIGGER_BATCH {
                continue;
            }
            let held = names.entry(symbol.as_str()).or_insert(Accum {
                s_days: BTreeSet::new(),
                newest: (day.day.as_str(), record),
            });
            if record.grade.as_deref() == Some("S") {
                held.s_days.insert(day.day.as_str());
            }
            if (record.as_of_ns, day.day.as_str()) > (held.newest.1.as_of_ns, held.newest.0) {
                held.newest = (day.day.as_str(), record);
            }
        }
    }
    names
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
    /// A C/D card's letter by code (the better of two).
    below: BTreeMap<String, String>,
    held: BTreeSet<String>,
    /// The newest day-record session read.
    session: Option<String>,
    /// Runner ids of the day records the deployment's instruments do not name.
    unmapped: BTreeSet<String>,
}

impl Overlay {
    fn below(&mut self, code: String, letter: &str) {
        let held = self.below.entry(code).or_insert_with(|| letter.to_owned());
        if letter < held.as_str() {
            *held = letter.to_owned();
        }
    }

    /// The status of `code` and its card (module doc).
    fn status(&self, code: &str) -> (&'static str, Option<&Card>) {
        if let Some(card) = self.cards.get(code) {
            ("CANDIDATE", Some(card))
        } else if self.held.contains(code) {
            ("HELD", None)
        } else if self.below.contains_key(code) {
            ("SETUP_BELOW", None)
        } else {
            ("WAITING", None)
        }
    }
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
            out.below(code, grade);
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
    for (session, grade, id) in day.low() {
        if out.session.as_deref() < Some(session.as_str()) {
            out.session = Some(session.clone());
        }
        match code_of(id) {
            Some(code) => out.below(code, grade),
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

/// One name's nearest candidate claim in the HOT demand document (module doc).
struct Reach {
    /// The distance in thousandths of the daily ATR; `None` = the runner states none.
    milli: Option<u32>,
    strategy: Option<String>,
    /// The runner's cause when it states no distance.
    cause: Option<String>,
}

/// The runner's candidate claims of one market by venue code, or why there are none.
struct Hot {
    /// The newest document's instant.
    at_ns: Option<i64>,
    blank: Option<String>,
    reach: HashMap<String, Reach>,
}

fn hot(read: &RuntimeRead, market: MarketId) -> Hot {
    let mut documents = Vec::new();
    let mut problems = Vec::new();
    for deployment in &read.deployments {
        match HotDemandDocument::read(&deployment.state_dir) {
            Ok(Some(document)) => documents.push(document),
            Ok(None) => problems.push("러너가 아직 쓰지 않음(파일 없음)".to_string()),
            Err(error) => problems.push(error.to_string()),
        }
    }
    let at_ns = documents.iter().map(|d| d.produced_at_ns).max();
    let now_ns = read.now_us.saturating_mul(1_000);
    let blank = match at_ns {
        None if problems.is_empty() => {
            Some("러너 배포가 설정되지 않아 HOT 수요 문서(hot_demand.v1)를 읽지 않음".to_string())
        }
        None => Some(format!(
            "러너 HOT 수요 문서(hot_demand.v1)를 읽지 못함 — {}",
            problems.join("; ")
        )),
        Some(at) if now_ns.saturating_sub(at) > HOT_DEMAND_STALE_NS => Some(format!(
            "러너 HOT 수요 문서가 {}초 전 것(기준 {}초) — 진입선 거리를 싣지 않음",
            now_ns.saturating_sub(at) / 1_000_000_000,
            HOT_DEMAND_STALE_NS / 1_000_000_000
        )),
        Some(_) => None,
    };
    let mut reach: HashMap<String, Reach> = HashMap::new();
    if blank.is_none() {
        for entry in documents.iter().flat_map(|d| d.entries.iter()) {
            if entry.market != market || entry.reason != DemandReason::EntryNearCandidate {
                continue;
            }
            // The runtime's ids are its venue codes where the deployment names none.
            let code = read
                .instruments
                .symbol(&entry.instrument_id)
                .unwrap_or(entry.instrument_id.as_str())
                .to_owned();
            let claim = Reach {
                milli: entry.distance_atr_milli,
                strategy: entry.strategy_id.clone(),
                cause: entry.proximity_cause.clone(),
            };
            let nearer = reach
                .get(&code)
                .is_none_or(|held| match (claim.milli, held.milli) {
                    (Some(new), Some(old)) => new < old,
                    (Some(_), None) => true,
                    _ => false,
                });
            if nearer {
                reach.insert(code, claim);
            }
        }
    }
    Hot {
        at_ns,
        blank,
        reach,
    }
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

/// A row's place in the list (module doc, "Order"): the status's rank, the grade's rank, the last
/// S day newest first, the score high to low, the code.
type RowOrder = (u8, u8, Reverse<String>, Reverse<i64>, String);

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
    if honey.files.is_empty() {
        let why = honey
            .reason
            .clone()
            .unwrap_or_else(|| HONEY_MISSING.to_string());
        let reason = match honey.status {
            SourceStatus::Unreadable => blank::error(why.clone(), &honey.path, &why, None),
            _ => blank::not_ready(why, None, None, ""),
        };
        return (Value::Null, reason);
    }
    let names = accumulate(&honey.files);
    let overlay = overlay(read, code_m);
    let hot = hot(read, market);
    let sectors = sectors(core);
    let current_table = grade_table_code(market);
    let mut gaps = Vec::new();

    let mut grades: BTreeMap<&str, u64> = GRADES.iter().map(|g| (*g, 0)).collect();
    grades.insert(GRADE_NONE, 0);
    let mut statuses: BTreeMap<&str, u64> = STATUSES.iter().map(|s| (*s, 0)).collect();
    let (mut unsectored, mut old_table) = (0_usize, 0_usize);
    let mut rows: Vec<(RowOrder, Value)> = Vec::new();
    for (code, accum) in names.iter().filter(|(_, a)| !a.s_days.is_empty()) {
        let code = *code;
        let (grade_day, record) = accum.newest;
        let grade: Option<&'static str> = record
            .grade
            .as_deref()
            .and_then(|g| GRADES.iter().find(|known| **known == g).copied());
        *grades.entry(grade.unwrap_or(GRADE_NONE)).or_default() += 1;
        if record.grade_table != current_table {
            old_table += 1;
        }
        let (name, name_why) = view.name(Some(code_m), Some(code), None);
        let (sector, sector_why) = match &sectors {
            Err(why) => (Value::Null, why.clone()),
            Ok(map) => match map.get(code) {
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
        let state = match &overlay.blank {
            Some(why) => Err(blank::unjudgeable(
                why.clone(),
                "러너 상태 DB(runtime.sqlite) 일일 후보 기록 · 보유",
                "읽지 못함",
            )),
            None => Ok(overlay.status(code)),
        };
        let (status, card) = match &state {
            Ok((status, card)) => {
                *statuses.entry(*status).or_default() += 1;
                (Some(*status), *card)
            }
            Err(_) => (None, None),
        };
        // The A/B card, else a C/D card's letter — a held name's too.
        let card_grade = card
            .map(|c| c.grade.clone())
            .or_else(|| overlay.below.get(code).cloned());
        let lettered = card.is_none() && card_grade.is_some();
        let card_why = match &state {
            Err(why) => why.clone(),
            Ok(("HELD", _)) => blank::not_applicable(
                "보유 종목 — 러너 최근 세션 일일 후보 기록에 이 종목의 A/B 카드 없음",
            ),
            Ok(_) => blank::not_applicable(
                "러너 최근 세션 일일 후보 기록에 이 종목의 셋업 · 카드 없음 — 셋업 없음",
            ),
        };
        let below_why = blank::not_applicable(
            "C · D 카드 — 러너 일일 기록은 이름 · 등급만 남김(점수 · 셋업 · 전략 행 없음)",
        );
        let reach = hot.reach.get(code);
        let entry_why = match (&hot.blank, reach) {
            (Some(why), _) => blank::unjudgeable(
                why.clone(),
                "러너 HOT 수요 문서(hot_demand.v1)",
                "읽지 못함",
            ),
            (None, None) => {
                blank::not_applicable("러너 HOT 수요 문서에 이 종목의 후보 줄 없음 — 거리를 쓰지 않음")
            }
            (None, Some(claim)) => {
                let cause = claim.cause.as_deref().unwrap_or("원인 미기재");
                let text = match cause {
                    "NO_LINE" => "진입선이 아직 없음(시나리오 전)".to_string(),
                    "NO_CLOSE" => "완료된 종가 없음".to_string(),
                    "NO_ATR" => "일봉 ATR 없음".to_string(),
                    other => format!("러너가 거리를 쓰지 않음 — {other}"),
                };
                blank::unjudgeable(text, "러너 HOT 수요 문서(hot_demand.v1)", cause)
            }
        };
        // A live setup: a card of the runner's latest session (A–D) or a candidate claim of the
        // HOT document; unknown when either source did not read and the other says none.
        let live_setup = match (&state, &hot.blank) {
            (Err(_), _) => None,
            (Ok(_), _) if card_grade.is_some() || reach.is_some() => Some(true),
            (Ok(_), Some(_)) => None,
            (Ok(_), None) => Some(false),
        };
        let live_why = blank::unjudgeable(
            match (&overlay.blank, &hot.blank) {
                (Some(why), _) | (None, Some(why)) => why.clone(),
                (None, None) => "러너 사실을 읽지 못함".to_string(),
            },
            "러너 일일 후보 기록 · HOT 수요 문서",
            "읽지 못함",
        );
        let s_first = accum.s_days.first().copied();
        let s_last = accum.s_days.last().copied();
        let mut row = json!({
            "code": code,
            "instrument_id": record.instrument_id,
            "name": name,
            "sector": sector,
            "grade": grade,
            "score": record.story_ppm.map(ppm),
            "score_ppm": record.story_ppm,
            "coverage": record.coverage_ppm.map(ppm),
            "grade_table": record.grade_table,
            "grade_day": grade_day,
            "s_first": s_first,
            "s_last": s_last,
            "s_days": accum.s_days.len(),
            "status": status,
            "card_grade": card_grade,
            "card_score": card.map(|c| ppm(c.score_ppm)),
            "strategy": card.map(|c| c.strategy.clone()),
            "setup": card.map(|c| c.setup.clone()),
            "entry_atr": reach.and_then(|r| r.milli).map(|m| f64::from(m) / 1_000.0),
            "entry_strategy": reach.and_then(|r| r.strategy.clone()),
            "live_setup": live_setup,
        });
        let status_why = state.as_ref().err().cloned();
        let ungraded = record.ungraded.clone().unwrap_or_else(|| {
            format!(
                "등급 코드 {:?} 가 S · A · B · C 가 아님",
                record.grade.as_deref().unwrap_or("")
            )
        });
        blank::reason_nulls(&mut row, |key| match key {
            "name" => blank::unjudgeable(
                name_why
                    .clone()
                    .unwrap_or_else(|| "종목 이름을 찾지 못함".to_string()),
                "종목 사전",
                "이름 없음",
            ),
            "instrument_id" => blank::not_applicable(
                "등급 기록에 정본 id 없음 — 심볼 마스터가 판정 때 이 종목을 잇지 못함",
            ),
            "sector" => blank::unjudgeable(sector_why.clone(), "core 스크린 행 sector", "값 없음"),
            "grade" | "score" | "score_ppm" | "coverage" => blank::unjudgeable(
                format!("최신 배치 기록({grade_day})이 등급을 매기지 않음 — {ungraded}"),
                "종목 등급 기록(grade_inputs)",
                "등급 없음",
            ),
            "status" => status_why.clone().unwrap_or_else(|| {
                blank::unjudgeable("러너 상태를 읽지 못함", "러너", "읽지 못함")
            }),
            "card_score" | "strategy" | "setup" if lettered => below_why.clone(),
            "card_grade" | "card_score" | "strategy" | "setup" => card_why.clone(),
            "entry_atr" | "entry_strategy" => entry_why.clone(),
            "live_setup" => live_why.clone(),
            _ => blank::unjudgeable(
                format!("등급 기록에 {key} 값 없음"),
                "종목 등급 기록(grade_inputs)",
                "값 없음",
            ),
        });
        let rank = status.map_or(STATUSES.len(), |s| {
            STATUSES
                .iter()
                .position(|known| *known == s)
                .unwrap_or(STATUSES.len())
        });
        let grade_rank = grade
            .and_then(|g| GRADES.iter().position(|known| *known == g))
            .unwrap_or(GRADES.len());
        let order = (
            u8::try_from(rank).unwrap_or(u8::MAX),
            u8::try_from(grade_rank).unwrap_or(u8::MAX),
            Reverse(s_last.unwrap_or_default().to_owned()),
            Reverse(record.story_ppm.map_or(i64::MIN, i64::from)),
            code.to_owned(),
        );
        rows.push((order, row));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let row_count = rows.len();

    if !honey.unread.is_empty() {
        gaps.push(gap(
            "file",
            format!(
                "읽지 못한 등급 기록 파일 {}개 — {}",
                honey.unread.len(),
                honey.unread_text()
            ),
        ));
    }
    if old_table > 0 {
        gaps.push(gap(
            "grade_table",
            format!(
                "지금 등급이 옛 표 기록인 행 {old_table}개 — 지금 표 {current_table} 기록이 아직 없음(관문은 지금 표 기록만 읽음)"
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
    if let Some(why) = &hot.blank {
        gaps.push(gap("entry_atr", format!("진입선 거리를 싣지 않음 — {why}")));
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
    let days: BTreeSet<&str> = honey.files.values().map(|(_, d)| d.day.as_str()).collect();
    let produced_ns = names.values().map(|a| a.newest.1.as_of_ns).max();
    let counts = json!({
        "names": names.len(),
        "listed": row_count,
        "grades": grades,
        "status": status_counts,
    });
    let mut block = json!({
        "first_day": days.first(),
        "last_day": days.last(),
        "produced_at": produced_ns.and_then(|ns| rfc3339_micros(ns.div_euclid(1_000))),
        "grade_table": current_table,
        "file": honey.path,
        "runner_session": overlay.session,
        "hot_at": hot.at_ns.and_then(|ns| rfc3339_micros(ns.div_euclid(1_000))),
        "counts": counts,
        "gaps": gaps,
        "rows": rows.into_iter().map(|(_, row)| row).collect::<Vec<_>>(),
    });
    let runner_why = overlay.blank.clone();
    let hot_why = hot.blank.clone();
    blank::reason_nulls(&mut block, |key| match key {
        "runner_session" => match &runner_why {
            Some(why) => {
                blank::unjudgeable(why.clone(), "러너 상태 DB(runtime.sqlite)", "읽지 못함")
            }
            None => blank::not_applicable("러너 일일 후보 기록에 이 시장 세션 없음"),
        },
        "hot_at" => blank::unjudgeable(
            hot_why
                .clone()
                .unwrap_or_else(|| "러너 HOT 수요 문서 없음".to_string()),
            "러너 HOT 수요 문서(hot_demand.v1)",
            "읽지 못함",
        ),
        "produced_at" => blank::not_applicable("배치 기록 없음 — 사람이 요청한 기록뿐"),
        _ => blank::unjudgeable(
            format!("종목 등급 기록에서 {key} 를 정하지 못함"),
            "종목 등급 기록(grade_inputs)",
            "값 없음",
        ),
    });
    (block, Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_analysis::grade_inputs::{GRADE_INPUTS_RULE, RECORD_SCHEMA};

    fn record(symbol: &str, as_of_ns: i64, grade: Option<&str>, trigger: &str) -> GradeRecord {
        GradeRecord {
            market: "KR".into(),
            symbol: symbol.into(),
            instrument_id: None,
            as_of_ns,
            story_session: None,
            rule: GRADE_INPUTS_RULE.into(),
            grade_table: "GRADE".into(),
            sources: vec!["CANDIDATE_DAY".into()],
            trigger: trigger.into(),
            grade: grade.map(str::to_owned),
            story_ppm: grade.map(|_| 760_000),
            ungraded: grade.is_none().then(|| "NO_ITEM_KNOWN".to_owned()),
            coverage_ppm: Some(800_000),
            items: Vec::new(),
        }
    }

    fn day(day: &str, records: Vec<GradeRecord>) -> (PathBuf, (SystemTime, Arc<RecordDay>)) {
        (
            PathBuf::from(format!("KR-{day}.records.json")),
            (
                UNIX_EPOCH,
                Arc::new(RecordDay {
                    schema: RECORD_SCHEMA.into(),
                    market: "KR".into(),
                    day: day.into(),
                    records: records.into_iter().map(|r| (r.symbol.clone(), r)).collect(),
                }),
            ),
        )
    }

    /// A name S on any batch day is listed with its S days; its grade now is its newest batch
    /// record's; a desk request's record counts for nothing.
    #[test]
    fn batch_s_days_accumulate_and_the_newest_batch_record_is_the_grade_now() {
        let files: BTreeMap<_, _> = [
            day(
                "2026-10-29",
                vec![
                    record("017890", 10, Some("S"), TRIGGER_BATCH),
                    record("000020", 10, Some("A"), TRIGGER_BATCH),
                    record("259960", 10, Some("S"), "request"),
                ],
            ),
            day(
                "2026-10-30",
                vec![
                    record("017890", 20, Some("S"), TRIGGER_BATCH),
                    record("259960", 20, Some("B"), TRIGGER_BATCH),
                ],
            ),
            day(
                "2026-11-02",
                vec![record("017890", 30, Some("A"), TRIGGER_BATCH)],
            ),
        ]
        .into_iter()
        .collect();
        let names = accumulate(&files);
        assert_eq!(names.len(), 3);
        let s = &names["017890"];
        assert_eq!(
            s.s_days.iter().copied().collect::<Vec<_>>(),
            ["2026-10-29", "2026-10-30"]
        );
        assert_eq!(s.newest.0, "2026-11-02");
        assert_eq!(s.newest.1.grade.as_deref(), Some("A"));
        // The request's S is no day's grade.
        assert!(names["259960"].s_days.is_empty());
        assert!(names["000020"].s_days.is_empty());
    }

    #[test]
    fn a_c_letter_is_kept_over_a_d() {
        let mut overlay = Overlay::default();
        overlay.below("111111".into(), "D");
        overlay.below("111111".into(), "C");
        overlay.below("111111".into(), "D");
        assert_eq!(overlay.below["111111"], "C");
        assert_eq!(overlay.status("111111").0, "SETUP_BELOW");
    }
}
