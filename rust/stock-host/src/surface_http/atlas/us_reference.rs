//! The US sector, industry and market cap the atlas reads (`plan/UI.md` §21) — the runner's own
//! sources, chosen by `composition::derive_reference::{US_SECTOR_SOURCE, US_CAP_SOURCE}` (T4.12,
//! [`UsSources::RUNNER`]). The map's sector and industry groups, the tree's US fields and weights
//! and the rotation's weight basis all read [`UsReference`] and word their sources through the
//! helpers here, so a switch of the constants changes every reading and every sentence at once.
//!
//! | source | read from | sector · industry | market cap |
//! |---|---|---|---|
//! | `nasdaq_screener` | `data/us/observe/universe/nasdaq_screener.json` ([`sources::parse_screener`]) | the screener's labels | `marketCap` |
//! | `sec_sic_sector` | the analysis lake `instrument_reference` `market=US` | the atlas sector's `us_sector` label (SEC SIC × `config/us_sic_sector.v1.json`) · SEC `sicDescription` verbatim | — |
//! | `sec_shares_kis_close` | the same dataset | — | SEC share count × the KIS close of the row's session |
//!
//! **The runner's window, both ways.** A lake source is read as the runner reads it
//! (`derive_reference` module doc, through `ReferenceBook` itself): a row is knowable from its
//! `ingested_at_ns +` `REFERENCE_ADMISSION_DELAY_NS`, the source is **one snapshot** — its newest
//! knowable as-of within `REFERENCE_WINDOW_DAYS` of today's US date, of each instrument the highest
//! knowable revision — and an instrument the snapshot does not list has no value (a
//! `sec_shares_kis_close` snapshot lists only the instruments with a cap on its session). The
//! screener file is refused by the same window: a file whose `fetched_date` is older is
//! `US_REFERENCE_STALE:<date>`, one without it `US_REFERENCE_UNDATED` — the values are not read,
//! never a stale world shown as today's. A lake source without a snapshot is
//! `US_REFERENCE_NO_SNAPSHOT:<source>`, an unreadable partition `US_REFERENCE_UNREADABLE:<source>`.
//!
//! Industry labels: the screener's are the ones `atlas_taxonomy` names in Korean; SEC's
//! `sicDescription` is shown verbatim (the declaration names no SIC description, by design).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{Duration, NaiveDate};
use serde_json::Value;
use stock_analysis::staging::ReferenceRow;
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_lake::analysis_schema::INSTRUMENT_REFERENCE_DATASET;

use super::lake::LAKE_POLL_US;
use super::sources::{self, Screener, Stamp, Watched};
use super::supply::generations;
use crate::composition::derive_reference::{
    REFERENCE_ADMISSION_DELAY_NS, REFERENCE_WINDOW_DAYS, ReferenceBook, ReferenceFact,
    ReferenceSource, US_CAP_SOURCE, US_SECTOR_SOURCE,
};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
use crate::surface_http::blank;
use crate::surface_http::envelope::SourceFile;

/// The screener file's `source.files[]` name.
pub const SCREENER_NAME: &str = "nasdaq_screener";
/// The screener file, repository-relative.
pub const SCREENER_REL: &str = "data/us/observe/universe/nasdaq_screener.json";
/// What an absent screener file means.
pub const SCREENER_MISSING: &str =
    "NASDAQ 스크리너 캐시 없음(nasdaq_screener.json — 미장 스캔이 만듦) — 미장 섹터·시총 비어 있음";
/// The lake partitions a lake source is read from, repository-relative.
pub const LAKE_REL: &str = "data/lake/analysis/instrument_reference/market=US";

/// Cause: the screener file's date is older than the runner's window.
pub const STALE: &str = "US_REFERENCE_STALE";
/// Cause: the screener file states no date, so the window cannot be applied.
pub const UNDATED: &str = "US_REFERENCE_UNDATED";
/// Cause: no knowable row of a lake source within the window.
pub const NO_SNAPSHOT: &str = "US_REFERENCE_NO_SNAPSHOT";
/// Cause: a lake partition could not be read.
pub const UNREADABLE: &str = "US_REFERENCE_UNREADABLE";

/// The two US sources the atlas reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsSources {
    /// Sector and industry.
    pub sector: ReferenceSource,
    /// Market cap.
    pub cap: ReferenceSource,
}

impl UsSources {
    /// The runner's (`US_SECTOR_SOURCE`, `US_CAP_SOURCE`).
    pub const RUNNER: UsSources = UsSources {
        sector: US_SECTOR_SOURCE,
        cap: US_CAP_SOURCE,
    };

    /// The distinct sources, sector first (one when both are the same).
    pub fn distinct(self) -> Vec<ReferenceSource> {
        if self.sector == self.cap {
            vec![self.sector]
        } else {
            vec![self.sector, self.cap]
        }
    }
}

// ── wording (every sentence that names a US source) ─────────────────────────────

/// The source's name in a sentence.
pub fn label(source: ReferenceSource) -> &'static str {
    match source {
        ReferenceSource::NasdaqScreener => "NASDAQ 스크리너",
        ReferenceSource::SecSicSector => "SEC SIC",
        ReferenceSource::SecSharesKisClose => "SEC 주식 수 × KIS 종가",
        other => other.id(),
    }
}

/// The source's short name (`스크리너 섹터`, `SEC SIC 섹터` read `<short> 섹터`).
pub fn short(source: ReferenceSource) -> &'static str {
    match source {
        ReferenceSource::NasdaqScreener => "스크리너",
        other => label(other),
    }
}

/// `ui.sector_tree.v1` `fields[].source.kind` of a US field.
pub fn kind_code(sector: ReferenceSource) -> &'static str {
    match sector {
        ReferenceSource::NasdaqScreener => "NASDAQ",
        _ => "SEC_SIC",
    }
}

/// The column a source states the industry in.
pub fn industry_column(sector: ReferenceSource) -> &'static str {
    match sector {
        ReferenceSource::NasdaqScreener => "industry",
        _ => "sicDescription",
    }
}

/// The column a source states the market cap in.
pub fn cap_column(cap: ReferenceSource) -> &'static str {
    match cap {
        ReferenceSource::NasdaqScreener => "marketCap",
        _ => "market_cap",
    }
}

/// The map's `SECTOR` link basis.
pub fn sector_basis(sector: ReferenceSource) -> &'static str {
    match sector {
        ReferenceSource::NasdaqScreener => {
            "NASDAQ 스크리너 섹터(12분류, 미장 섹터 정본) — 섹터가 없는 종목은 잇지 않음"
        }
        _ => {
            "SEC SIC 섹터(제출 sic × 선언표 us_sic_sector → 아틀라스 12분류, 미장 섹터 정본) — 섹터가 없는 종목은 잇지 않음"
        }
    }
}

/// The map's `INDUSTRY` link basis.
pub fn industry_basis(sector: ReferenceSource) -> &'static str {
    match sector {
        ReferenceSource::NasdaqScreener => "NASDAQ 스크리너 세부 업종",
        _ => "SEC sicDescription(제출 업종 설명 그대로)",
    }
}

/// The legacy sector axis of `SECTOR_RS.MAP` (US).
pub fn sector_axis(sector: ReferenceSource) -> &'static str {
    match sector {
        ReferenceSource::NasdaqScreener => "NASDAQ 스크리너 섹터",
        _ => "SEC SIC 섹터(아틀라스 12분류)",
    }
}

/// Why the rotation has no US point-in-time cap series.
pub fn no_pit_note(cap: ReferenceSource) -> &'static str {
    match cap {
        ReferenceSource::NasdaqScreener => {
            "미장 일별 시총(PIT) 원천 없음 — 나스닥 스크리너는 지금 시총만 줌"
        }
        _ => {
            "미장 일별 시총(PIT)을 축 가중으로 읽지 않음 — SEC 주식 수 × KIS 종가는 러너처럼 스냅샷 하나만 읽음"
        }
    }
}

// ── readings ────────────────────────────────────────────────────────────────────

/// One instrument's sector-source row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectorRow {
    /// Sector label (`None` = the source classifies it nowhere).
    pub sector: Option<String>,
    /// Industry label (`None` = blank).
    pub industry: Option<String>,
}

/// What one source gave the atlas.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// The source.
    pub source: ReferenceSource,
    /// Ticker → its sector row (a source that states sectors, when read).
    pub sectors: BTreeMap<String, SectorRow>,
    /// Ticker → its cap, whole USD (`None` = a row without a positive cap; a source that states
    /// caps, when read).
    pub caps: BTreeMap<String, Option<i64>>,
    /// The as-of date and the fetch instant, when the source has a date.
    pub stamp: Option<Stamp>,
    /// `Ok`, or why the values are not read.
    pub status: SourceStatus,
    /// Why the values are not read (`None` = read).
    pub blank: Option<String>,
    /// The `source.files[]` entry.
    pub file: SourceFile,
}

impl Reading {
    /// Whether the values were read.
    pub fn ok(&self) -> bool {
        self.status == SourceStatus::Ok
    }

    /// Why a cell this source would state is blank: the source not read (its cause), else the
    /// instrument's row absent (`row_missing`).
    pub fn cell_blank(&self, row_missing: String) -> Value {
        let path = self.file.path.as_str();
        let why = self.blank.clone().unwrap_or_default();
        match self.status {
            SourceStatus::Ok => blank::unjudgeable(row_missing, path, "값 없음"),
            SourceStatus::Missing => blank::not_ready(why, None, None, ""),
            SourceStatus::Unreadable => {
                blank::error(format!("{path} 을 읽지 못함 — {why}"), path, &why, None)
            }
            SourceStatus::Stale => blank::stale(
                why,
                self.stamp.as_ref().and_then(|stamp| stamp.as_of.as_deref()),
            ),
        }
    }

    /// The sentence for an instrument this read source lists no row of.
    pub fn row_missing(&self, code: &str) -> String {
        match self.source {
            ReferenceSource::NasdaqScreener => {
                format!("NASDAQ 스크리너(nasdaq_screener.json)에 {code} 행이 없음")
            }
            source => format!(
                "{} 스냅샷({} {})에 {code} 행이 없음 — us_open_reference 가 이 종목 값을 확보하지 못함(원인은 그 산출 기록)",
                label(source),
                source.id(),
                self.stamp
                    .as_ref()
                    .and_then(|stamp| stamp.as_of.as_deref())
                    .unwrap_or("—"),
            ),
        }
    }

    /// Why a listed instrument's cap is blank: its row states none.
    pub fn cap_empty(&self, code: &str) -> Value {
        let column = cap_column(self.source);
        blank::unjudgeable(
            format!(
                "{} 행의 {code} 시가총액({column})이 비었거나 0 이하",
                label(self.source)
            ),
            &format!("{} {column}", label(self.source)),
            "값 없음",
        )
    }
}

/// The US readings of one build ([`UsReferenceReader::current`]).
#[derive(Clone, Debug, PartialEq)]
pub struct UsReference {
    /// The sources asked.
    pub sources: UsSources,
    /// One reading per distinct source, sector first.
    pub readings: Vec<Reading>,
}

impl UsReference {
    fn of(&self, source: ReferenceSource) -> &Reading {
        self.readings
            .iter()
            .find(|reading| reading.source == source)
            .expect("a reading per asked source")
    }

    /// The sector source's reading.
    pub fn sector(&self) -> &Reading {
        self.of(self.sources.sector)
    }

    /// The cap source's reading.
    pub fn cap(&self) -> &Reading {
        self.of(self.sources.cap)
    }
}

/// Today's US market date at `now_ns` and the oldest as-of the runner's window keeps.
fn window(now_ns: i64) -> (NaiveDate, NaiveDate) {
    let today = local_datetime(now_ns, market_tz(MarketId::Us)).date_naive();
    (today, today - Duration::days(REFERENCE_WINDOW_DAYS))
}

fn date_text(day: NaiveDate) -> String {
    day.format("%Y-%m-%d").to_string()
}

/// The screener file's reading as `source` at `now_ns`: its rows when it is loaded and dated
/// within the runner's window, else why not (module doc).
pub fn screener_reading(
    watched: &Watched<Screener>,
    source: ReferenceSource,
    now_ns: i64,
) -> Reading {
    let file = watched.file(SCREENER_MISSING);
    let Some(screener) = watched.outcome.loaded() else {
        return Reading {
            source,
            sectors: BTreeMap::new(),
            caps: BTreeMap::new(),
            stamp: None,
            status: file.status,
            blank: watched.blank(SCREENER_MISSING),
            file,
        };
    };
    let (_, floor) = window(now_ns);
    let as_of = screener
        .stamp
        .as_of
        .as_deref()
        .and_then(|day| NaiveDate::parse_from_str(day, "%Y-%m-%d").ok());
    let refused = match as_of {
        None => Some(format!(
            "{UNDATED} — NASDAQ 스크리너 파일에 기준일(fetched_date)이 없어 러너의 {REFERENCE_WINDOW_DAYS}일 창을 적용할 수 없음 — 미장 섹터·시총을 읽지 않음"
        )),
        Some(day) if day < floor => Some(format!(
            "{STALE}:{} — NASDAQ 스크리너 파일 기준일 {} 이 러너의 {REFERENCE_WINDOW_DAYS}일 창({} 이후) 밖 — 미장 섹터·시총을 읽지 않음(지난 값을 오늘 값으로 보이지 않음)",
            date_text(day),
            date_text(day),
            date_text(floor)
        )),
        Some(_) => None,
    };
    if let Some(why) = refused {
        return Reading {
            source,
            sectors: BTreeMap::new(),
            caps: BTreeMap::new(),
            stamp: Some(screener.stamp.clone()),
            status: SourceStatus::Stale,
            blank: Some(why.clone()),
            file: SourceFile {
                status: SourceStatus::Stale,
                blank_reason: Some(why),
                ..file
            },
        };
    }
    Reading {
        source,
        sectors: screener
            .rows
            .iter()
            .map(|(code, row)| {
                (
                    code.clone(),
                    SectorRow {
                        sector: row.sector.clone(),
                        industry: row.industry.clone(),
                    },
                )
            })
            .collect(),
        caps: screener
            .rows
            .iter()
            .map(|(code, row)| (code.clone(), row.market_cap_usd))
            .collect(),
        stamp: Some(screener.stamp.clone()),
        status: SourceStatus::Ok,
        blank: None,
        file,
    }
}

/// A lake source's reading at `now_ns` from the `instrument_reference` rows of the window's
/// partitions (other sources and markets skipped): the runner's snapshot of it (module doc), or
/// `US_REFERENCE_NO_SNAPSHOT` without one.
pub fn lake_reading(rows: &[ReferenceRow], source: ReferenceSource, now_ns: i64) -> Reading {
    let (_, floor) = window(now_ns);
    // `ReferenceBook::refresh`'s admission of a row, so the snapshot rule is the runner's own.
    let mut facts = Vec::new();
    let mut extra: BTreeMap<(String, NaiveDate, u32), (Option<String>, i64)> = BTreeMap::new();
    for row in rows {
        if row.source_id != source.id()
            || row.market != MarketId::Us.code()
            || !matches!(row.quality.as_str(), "HEALTHY" | "DEGRADED")
        {
            continue;
        }
        let Some(as_of) = stock_analysis::time::date_of(row.as_of_date) else {
            continue;
        };
        if as_of < floor - Duration::days(2) {
            continue;
        }
        let text = |name: &str| {
            row.text(name)
                .map(str::trim)
                .filter(|text| !text.is_empty())
        };
        let sector = match source {
            ReferenceSource::NasdaqScreener | ReferenceSource::SecSicSector => {
                text("sector").map(Arc::from)
            }
            _ => None,
        };
        let market_cap = match source {
            ReferenceSource::SecSicSector => None,
            _ => row
                .number("market_cap")
                .filter(|cap| cap.is_finite() && *cap > 0.0),
        };
        extra.insert(
            (row.instrument_id.clone(), as_of, row.revision),
            (text("industry").map(str::to_string), row.ingested_at_ns),
        );
        facts.push((
            MarketId::Us,
            row.instrument_id.clone(),
            ReferenceFact {
                source,
                as_of,
                revision: row.revision,
                knowable_ns: row
                    .ingested_at_ns
                    .saturating_add(REFERENCE_ADMISSION_DELAY_NS),
                sector,
                sector_code: None,
                market_cap,
                board: None,
            },
        ));
    }
    let instruments: BTreeSet<String> = facts.iter().map(|(_, id, _)| id.clone()).collect();
    let book = ReferenceBook::from_rows(facts);
    let file = SourceFile {
        name: source.id(),
        path: LAKE_REL.to_string(),
        mtime: None,
        status: SourceStatus::Ok,
        blank_reason: None,
    };
    let Some(as_of) = book.snapshot(source, now_ns) else {
        let what = if source == ReferenceSource::SecSicSector {
            "섹터·세부 업종"
        } else {
            "시총"
        };
        let why = format!(
            "{NO_SNAPSHOT}:{} — 분석 lake instrument_reference(market=US)에 러너의 {REFERENCE_WINDOW_DAYS}일 창({} 이후) 안에서 알 수 있는 {} 행이 없음(us_open_reference 가 만듦) — 미장 {what} 비어 있음",
            source.id(),
            date_text(floor),
            source.id()
        );
        return Reading {
            source,
            sectors: BTreeMap::new(),
            caps: BTreeMap::new(),
            stamp: None,
            status: SourceStatus::Missing,
            blank: Some(why.clone()),
            file: SourceFile {
                status: SourceStatus::Missing,
                blank_reason: Some(why),
                ..file
            },
        };
    };
    let mut sectors = BTreeMap::new();
    let mut caps = BTreeMap::new();
    let mut fetched_ns: Option<i64> = None;
    for id in instruments {
        let Some(fact) = book.on(source, &id, as_of, now_ns) else {
            continue;
        };
        let (industry, ingested_ns) = extra
            .get(&(id.clone(), as_of, fact.revision))
            .cloned()
            .unwrap_or((None, 0));
        fetched_ns = fetched_ns.max(Some(ingested_ns));
        if matches!(
            source,
            ReferenceSource::SecSicSector | ReferenceSource::NasdaqScreener
        ) {
            sectors.insert(
                id.clone(),
                SectorRow {
                    sector: fact.sector.as_deref().map(str::to_string),
                    industry,
                },
            );
        }
        if source != ReferenceSource::SecSicSector {
            caps.insert(id, fact.market_cap.map(|cap| cap.round() as i64));
        }
    }
    Reading {
        source,
        sectors,
        caps,
        stamp: Some(Stamp {
            as_of: Some(date_text(as_of)),
            fetched_at: fetched_ns.and_then(|ns| rfc3339_micros(ns / 1_000)),
        }),
        status: SourceStatus::Ok,
        blank: None,
        file,
    }
}

/// A lake reading that could not be made: the partitions unreadable.
fn unreadable(source: ReferenceSource, error: &str) -> Reading {
    let why = format!(
        "{UNREADABLE}:{} — 분석 lake instrument_reference(market=US)를 읽지 못함 — {error}",
        source.id()
    );
    Reading {
        source,
        sectors: BTreeMap::new(),
        caps: BTreeMap::new(),
        stamp: None,
        status: SourceStatus::Unreadable,
        blank: Some(why.clone()),
        file: SourceFile {
            name: source.id(),
            path: LAKE_REL.to_string(),
            mtime: None,
            status: SourceStatus::Unreadable,
            blank_reason: Some(why),
        },
    }
}

// ── the reader ──────────────────────────────────────────────────────────────────

/// The partitions of the window and their generations, with the lake sources they were read for.
type LakeKey = (Vec<ReferenceSource>, Result<Vec<(String, u64)>, String>);

/// Reads the US sources the atlas asks for: the screener file every tick (a watched slot), the
/// lake partitions every [`LAKE_POLL_US`] at most and again only when a generation of the window
/// moved. A reading is re-made only when its input or the window moved — the screener's when the
/// file was re-imported or the window's first day changed, a lake source's on each lake poll (a
/// row's admission passes with the instant).
#[derive(Debug)]
pub struct UsReferenceReader {
    lake: PathBuf,
    screener: Watched<Screener>,
    /// `(file generation, the window's first day)` the screener reading was made at.
    screener_made: Option<(u64, NaiveDate)>,
    lake_key: Option<LakeKey>,
    lake_rows: Arc<Result<Vec<ReferenceRow>, String>>,
    last_lake_poll_us: Option<i64>,
    readings: BTreeMap<ReferenceSource, Reading>,
    current: Option<Arc<UsReference>>,
}

impl UsReferenceReader {
    /// A reader over the repository at `root`; nothing is read until [`UsReferenceReader::poll`].
    pub fn new(root: &Path) -> UsReferenceReader {
        UsReferenceReader {
            lake: root.join("data").join(stock_analysis::ANALYSIS_LAKE),
            screener: Watched::new(SCREENER_NAME, SCREENER_REL),
            screener_made: None,
            lake_key: None,
            lake_rows: Arc::new(Ok(Vec::new())),
            last_lake_poll_us: None,
            readings: BTreeMap::new(),
            current: None,
        }
    }

    /// The readings of the last poll (not-yet-read ones before the first).
    pub fn current(&self) -> Arc<UsReference> {
        self.current.clone().unwrap_or_else(|| {
            Arc::new(UsReference {
                sources: UsSources::RUNNER,
                readings: UsSources::RUNNER
                    .distinct()
                    .into_iter()
                    .map(|source| unreadable(source, "아직 읽지 않음"))
                    .collect(),
            })
        })
    }

    /// The window's partitions of `market=US` and their generations.
    fn key(&self, now_ns: i64) -> Result<Vec<(String, u64)>, String> {
        let (today, floor) = window(now_ns);
        let (from, to) = (
            format!("period={}", floor.format("%Y-%m")),
            format!("period={}", today.format("%Y-%m")),
        );
        let dir = self
            .lake
            .join(INSTRUMENT_REFERENCE_DATASET)
            .join("market=US");
        Ok(generations(&dir)?
            .into_iter()
            .filter(|(name, _)| *name >= from && *name <= to)
            .collect())
    }

    /// The rows of `sources` in the window's partitions `key`.
    fn read_rows(
        &self,
        key: &Result<Vec<(String, u64)>, String>,
        sources: &[ReferenceSource],
    ) -> Result<Vec<ReferenceRow>, String> {
        let partitions = key.as_ref().map_err(String::clone)?;
        let months: Vec<String> = partitions
            .iter()
            .filter_map(|(name, _)| name.strip_prefix("period=").map(str::to_string))
            .collect();
        let rows = stock_analysis::compute::read_references(&self.lake, "US", &months)
            .map_err(|error| error.to_string())?;
        // The US partitions also hold the staged screener rows: only the asked sources are kept.
        Ok(rows
            .into_iter()
            .filter(|row| sources.iter().any(|source| row.source_id == source.id()))
            .collect())
    }

    /// Re-reads what moved and re-makes the readings of `wanted` at `now_us`; whether they
    /// changed.
    pub fn poll(&mut self, root: &Path, now_us: i64, wanted: UsSources) -> bool {
        let now_ns = now_us.saturating_mul(1_000);
        let asked = wanted.distinct();
        let mut remade = self
            .current
            .as_deref()
            .is_none_or(|held| held.sources != wanted);
        if asked.contains(&ReferenceSource::NasdaqScreener) {
            self.screener.poll(root, sources::parse_screener);
            let made = (self.screener.generation, window(now_ns).1);
            if self.screener_made != Some(made) {
                self.screener_made = Some(made);
                let reading =
                    screener_reading(&self.screener, ReferenceSource::NasdaqScreener, now_ns);
                self.readings
                    .insert(ReferenceSource::NasdaqScreener, reading);
                remade = true;
            }
        }
        let lake_sources: Vec<ReferenceSource> = asked
            .iter()
            .copied()
            .filter(|source| *source != ReferenceSource::NasdaqScreener)
            .collect();
        let due = self
            .last_lake_poll_us
            .is_none_or(|last| now_us < last || now_us - last >= LAKE_POLL_US);
        if !lake_sources.is_empty() && (due || remade) {
            self.last_lake_poll_us = Some(now_us);
            let key = (lake_sources.clone(), self.key(now_ns));
            if self.lake_key.as_ref() != Some(&key) {
                self.lake_rows = Arc::new(self.read_rows(&key.1, &lake_sources));
                self.lake_key = Some(key);
            }
            for source in lake_sources {
                let reading = match self.lake_rows.as_ref() {
                    Ok(rows) => lake_reading(rows, source, now_ns),
                    Err(error) => unreadable(source, error),
                };
                self.readings.insert(source, reading);
            }
            remade = true;
        }
        if !remade {
            return false;
        }
        let fresh = UsReference {
            sources: wanted,
            readings: asked
                .into_iter()
                .map(|source| {
                    self.readings
                        .get(&source)
                        .cloned()
                        .unwrap_or_else(|| unreadable(source, "아직 읽지 않음"))
                })
                .collect(),
        };
        if self.current.as_deref() == Some(&fresh) {
            return false;
        }
        self.current = Some(Arc::new(fresh));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_lake::analysis_schema::{REFERENCE_NUMBER_COLUMNS, REFERENCE_TEXT_COLUMNS};

    const MIN_NS: i64 = 60_000_000_000;
    /// 2026-10-20T16:00:00Z (12:00 New York, 2026-10-20).
    const NOW_NS: i64 = 1_792_512_000_000_000_000;

    fn day(text: &str) -> i32 {
        stock_analysis::time::parse_date(text).unwrap()
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        code: &str,
        as_of: &str,
        source: ReferenceSource,
        sector: Option<&str>,
        industry: Option<&str>,
        cap: Option<f64>,
        revision: u32,
        ingested_ns: i64,
    ) -> ReferenceRow {
        let mut texts = vec![None; REFERENCE_TEXT_COLUMNS.len()];
        let mut numbers = vec![None; REFERENCE_NUMBER_COLUMNS.len()];
        let text_at = |name: &str| REFERENCE_TEXT_COLUMNS.iter().position(|c| *c == name);
        texts[text_at("sector").unwrap()] = sector.map(str::to_string);
        texts[text_at("industry").unwrap()] = industry.map(str::to_string);
        numbers[REFERENCE_NUMBER_COLUMNS
            .iter()
            .position(|c| *c == "market_cap")
            .unwrap()] = cap;
        ReferenceRow {
            instrument_id: code.into(),
            market: "US".into(),
            as_of_date: day(as_of),
            source_id: source.id().into(),
            source_revision: format!("{}:{as_of}:{revision}", source.id()),
            texts,
            numbers,
            shares_basis: None,
            shares_as_of: None,
            equity_as_of: None,
            fiscal_month: None,
            available_at_ns: Some(ingested_ns),
            ingested_at_ns: ingested_ns,
            quality: "HEALTHY".into(),
            revision,
        }
    }

    /// The SEC sources as the runner reads them: one snapshot (the newest knowable as-of), of
    /// each instrument the highest knowable revision, the sector label the atlas id's `us_sector`
    /// and the industry SEC's `sicDescription` verbatim; a row ingested less than the admission
    /// delay ago is not known yet; an instrument the snapshot does not list has no value.
    #[test]
    fn the_sec_sources_are_the_runners_snapshot() {
        use ReferenceSource::{SecSharesKisClose as Cap, SecSicSector as Sic};
        let old = NOW_NS - 3 * 86_400 * 1_000_000_000;
        let rows = vec![
            row(
                "AAPL",
                "2026-10-16",
                Sic,
                Some("Technology"),
                Some("ELECTRONIC COMPUTERS"),
                None,
                0,
                old,
            ),
            row(
                "NVDA",
                "2026-10-16",
                Sic,
                Some("Technology"),
                Some("SEMICONDUCTORS & RELATED DEVICES"),
                None,
                0,
                old,
            ),
            row(
                "NVDA",
                "2026-10-16",
                Sic,
                Some("Technology"),
                Some("SEMICONDUCTORS"),
                None,
                1,
                old,
            ),
            row(
                "ODD",
                "2026-10-16",
                Sic,
                None,
                Some("BLANK CHECKS"),
                None,
                0,
                old,
            ),
            // A newer as-of ingested a minute ago: not knowable yet (15 minutes' delay).
            row(
                "AAPL",
                "2026-10-20",
                Sic,
                Some("Finance"),
                None,
                None,
                0,
                NOW_NS - MIN_NS,
            ),
            row("AAPL", "2026-10-16", Cap, None, None, Some(3.4e12), 0, old),
            row("NVDA", "2026-10-15", Cap, None, None, Some(4.0e12), 0, old),
        ];
        let sector = lake_reading(&rows, Sic, NOW_NS);
        assert!(sector.ok(), "{sector:?}");
        assert_eq!(
            sector.stamp.as_ref().unwrap().as_of.as_deref(),
            Some("2026-10-16")
        );
        assert_eq!(
            sector.sectors["AAPL"],
            SectorRow {
                sector: Some("Technology".into()),
                industry: Some("ELECTRONIC COMPUTERS".into())
            }
        );
        assert_eq!(
            sector.sectors["NVDA"].industry.as_deref(),
            Some("SEMICONDUCTORS")
        );
        assert_eq!(sector.sectors["ODD"].sector, None);
        assert!(sector.caps.is_empty());
        assert_eq!(sector.file.path, LAKE_REL);
        // The cap snapshot is 2026-10-16: NVDA's 10-15 row is not in it.
        let cap = lake_reading(&rows, Cap, NOW_NS);
        assert_eq!(cap.caps.get("AAPL"), Some(&Some(3_400_000_000_000)));
        assert_eq!(cap.caps.get("NVDA"), None);
        assert!(
            cap.row_missing("NVDA")
                .contains("sec_shares_kis_close 2026-10-16")
        );
        // Once the admission delay passed, the newer as-of is the snapshot.
        let later = lake_reading(&rows, Sic, NOW_NS + 15 * MIN_NS);
        assert_eq!(later.sectors["AAPL"].sector.as_deref(), Some("Finance"));
        assert_eq!(later.sectors.len(), 1);
    }

    /// A lake source with no knowable row inside the runner's window is a cause-coded blank, never
    /// an older snapshot.
    #[test]
    fn a_lake_source_without_a_snapshot_in_the_window_is_a_cause() {
        let rows = vec![row(
            "AAPL",
            "2026-08-01",
            ReferenceSource::SecSicSector,
            Some("Technology"),
            None,
            None,
            0,
            NOW_NS - 80 * 86_400 * 1_000_000_000,
        )];
        let reading = lake_reading(&rows, ReferenceSource::SecSicSector, NOW_NS);
        assert_eq!(reading.status, SourceStatus::Missing);
        assert!(reading.sectors.is_empty());
        let why = reading.blank.clone().unwrap();
        assert!(
            why.starts_with("US_REFERENCE_NO_SNAPSHOT:sec_sic_sector"),
            "{why}"
        );
        assert_eq!(reading.file.blank_reason.as_deref(), Some(why.as_str()));
        let cell = reading.cell_blank(reading.row_missing("AAPL"));
        assert_eq!(cell["code"], "NOT_READY", "{cell}");
    }

    fn screener_file(root: &Path, fetched_date: Option<&str>) -> Watched<Screener> {
        let path = root.join(SCREENER_REL);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let date = fetched_date.map_or(String::new(), |d| format!("\"fetched_date\": \"{d}\", "));
        std::fs::write(
            &path,
            format!(
                "{{{date}\"rows\": [{{\"symbol\": \"AAPL\", \"sector\": \"Technology\", \"industry\": \"Computer Manufacturing\", \"marketCap\": \"3400000000000\"}}]}}"
            ),
        )
        .unwrap();
        let mut watched = Watched::new(SCREENER_NAME, SCREENER_REL);
        watched.poll(root, sources::parse_screener);
        watched
    }

    /// The screener file within the runner's window is read as before; older than it, or undated,
    /// it is refused with its cause and none of its values is read.
    #[test]
    fn a_stale_or_undated_screener_file_is_refused() {
        let root = std::env::temp_dir().join(format!(
            "atlas-us-reference-{}-{}",
            std::process::id(),
            NOW_NS % 1_000_003
        ));
        let source = ReferenceSource::NasdaqScreener;
        let fresh = screener_reading(&screener_file(&root, Some("20261016")), source, NOW_NS);
        assert!(fresh.ok());
        assert_eq!(fresh.caps.get("AAPL"), Some(&Some(3_400_000_000_000)));
        assert_eq!(
            fresh.sectors["AAPL"].industry.as_deref(),
            Some("Computer Manufacturing")
        );
        // 2026-08-01 is before 2026-10-20 − 62 days (2026-08-19).
        let stale = screener_reading(&screener_file(&root, Some("20260801")), source, NOW_NS);
        assert_eq!(stale.status, SourceStatus::Stale);
        assert!(stale.sectors.is_empty() && stale.caps.is_empty());
        let why = stale.blank.clone().unwrap();
        assert!(why.starts_with("US_REFERENCE_STALE:2026-08-01"), "{why}");
        assert_eq!(stale.file.status, SourceStatus::Stale);
        let cell = stale.cell_blank(stale.row_missing("AAPL"));
        assert_eq!(cell["code"], "STALE", "{cell}");
        let undated = screener_reading(&screener_file(&root, None), source, NOW_NS);
        assert_eq!(undated.status, SourceStatus::Stale);
        assert!(undated.blank.unwrap().starts_with("US_REFERENCE_UNDATED"));
        // No file at all keeps the screener's own sentence.
        let _ = std::fs::remove_dir_all(&root);
        let mut gone = Watched::new(SCREENER_NAME, SCREENER_REL);
        gone.poll(&root, sources::parse_screener);
        let missing = screener_reading(&gone, source, NOW_NS);
        assert_eq!(missing.status, SourceStatus::Missing);
        assert_eq!(missing.blank.as_deref(), Some(SCREENER_MISSING));
    }

    /// The reader end to end on a committed lake partition (`ingest_reference`): switched to the
    /// SEC sources it reads their rows (not the screener file beside them), a poll with nothing
    /// moved changes nothing; on the screener the same root's stale file is refused.
    #[test]
    fn the_reader_reads_the_switched_sources_from_the_lake() {
        use ReferenceSource::{NasdaqScreener, SecSharesKisClose as Cap, SecSicSector as Sic};
        let root =
            std::env::temp_dir().join(format!("atlas-us-reference-lake-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let old = NOW_NS - 3 * 86_400 * 1_000_000_000;
        let rows = vec![
            row(
                "AAPL",
                "2026-10-16",
                Sic,
                Some("Technology"),
                Some("ELECTRONIC COMPUTERS"),
                None,
                0,
                old,
            ),
            row("AAPL", "2026-10-16", Cap, None, None, Some(3.4e12), 0, old),
        ];
        let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
        stock_analysis::ingest::ingest_reference(&lake, "US", &rows).expect("reference ingest");
        let _ = screener_file(&root, Some("20260801"));
        let switched = UsSources {
            sector: Sic,
            cap: Cap,
        };
        let now_us = NOW_NS / 1_000;
        let mut reader = UsReferenceReader::new(&root);
        assert!(reader.poll(&root, now_us, switched));
        let current = reader.current();
        assert_eq!(current.readings.len(), 2);
        assert_eq!(
            current.sector().sectors["AAPL"].industry.as_deref(),
            Some("ELECTRONIC COMPUTERS")
        );
        assert_eq!(
            current.cap().caps.get("AAPL"),
            Some(&Some(3_400_000_000_000))
        );
        assert!(current.readings.iter().all(|r| r.file.path == LAKE_REL));
        assert!(!reader.poll(&root, now_us + 1, switched));
        let screener = UsSources {
            sector: NasdaqScreener,
            cap: NasdaqScreener,
        };
        let mut on_screener = UsReferenceReader::new(&root);
        assert!(on_screener.poll(&root, now_us, screener));
        assert_eq!(on_screener.current().readings.len(), 1);
        assert_eq!(on_screener.current().sector().status, SourceStatus::Stale);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The wording follows the source: nothing names the screener once the constants are switched.
    #[test]
    fn the_wording_follows_the_source() {
        use ReferenceSource::{NasdaqScreener, SecSharesKisClose, SecSicSector};
        assert_eq!(kind_code(NasdaqScreener), "NASDAQ");
        assert_eq!(kind_code(SecSicSector), "SEC_SIC");
        for text in [
            label(SecSicSector),
            label(SecSharesKisClose),
            short(SecSicSector),
            sector_basis(SecSicSector),
            industry_basis(SecSicSector),
            sector_axis(SecSicSector),
            no_pit_note(SecSharesKisClose),
        ] {
            assert!(
                !text.contains("스크리너") && !text.contains("NASDAQ"),
                "{text}"
            );
        }
        let switched = UsSources {
            sector: SecSicSector,
            cap: SecSharesKisClose,
        };
        assert_eq!(switched.distinct(), [SecSicSector, SecSharesKisClose]);
    }
}
