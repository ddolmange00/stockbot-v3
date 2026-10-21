//! The legacy files the atlas reads (`plan/UI.md` §21), each in a watched
//! slot, and their parsers.
//!
//! A slot keeps the importer's rules (`legacy_import`): stat every tick, read
//! a file again only when its `(length, mtime)` moved, read it whole and close
//! it before parsing (§15 D11 correction), and treat a Windows sharing
//! violation as contention — the previous import stays and the read is
//! retried — until it outlives [`TRANSIENT_LIMIT`] ticks. A missing file is
//! `MISSING`, a file that does not parse is `UNREADABLE` with the reason; no
//! file is ever written.
//!
//! The parsers take only the fields the atlas shows and keep the producers'
//! own rules: the KIS sector axis is the middle classification, falling back to
//! the large one (`kis_sector_master._sector_axis`); a screener row missing a
//! required key refuses the whole file (`parse_screener_rows`, fail-loud); an
//! instrument held by two SPDR funds is attributed to neither
//! (`sector_map_from_holdings`); a link row is taken only as the producer
//! published it (`linked_ideas.v1` rows are already `ACTIVE` with a primary
//! source) and an evidence URL that is not `https` is dropped with a reason.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use crate::legacy_import::py::rfc3339_micros;
use crate::legacy_import::py::{py_str, py_strip, truthy};
use crate::legacy_import::{
    FileMeta, Outcome, SourceStatus, TRANSIENT_LIMIT, is_contention, read_whole,
};
use crate::surface_http::envelope::SourceFile;

/// A watched file: where it is, what its last import produced.
#[derive(Debug)]
pub struct Watched<T> {
    /// `source.files[].name`.
    pub name: &'static str,
    /// Repository-relative path, `/`-separated.
    pub rel: &'static str,
    /// The last import.
    pub outcome: Outcome<T>,
    /// Length/mtime of the imported file.
    pub meta: Option<FileMeta>,
    /// Bumped whenever `outcome` is replaced.
    pub generation: u64,
    seen: Option<FileMeta>,
    transient: u32,
}

impl<T> Watched<T> {
    /// A slot nothing has been read into yet.
    pub fn new(name: &'static str, rel: &'static str) -> Watched<T> {
        Watched {
            name,
            rel,
            outcome: Outcome::Missing,
            meta: None,
            generation: 0,
            seen: None,
            transient: 0,
        }
    }

    fn settle(&mut self, outcome: Outcome<T>, meta: Option<FileMeta>) -> bool {
        self.outcome = outcome;
        self.meta = meta;
        self.generation += 1;
        true
    }

    fn missing(&mut self) -> bool {
        self.transient = 0;
        self.seen = None;
        if matches!(self.outcome, Outcome::Missing) && self.generation > 0 {
            return false;
        }
        self.settle(Outcome::Missing, None)
    }

    fn fail(&mut self, reason: String) -> bool {
        self.transient = 0;
        self.seen = None;
        if matches!(&self.outcome, Outcome::Unreadable(known) if *known == reason)
            && self.generation > 0
        {
            return false;
        }
        self.settle(Outcome::Unreadable(reason), None)
    }

    fn contended(&mut self, error: &io::Error) -> bool {
        self.seen = None;
        self.transient = self.transient.saturating_add(1);
        if self.transient < TRANSIENT_LIMIT {
            return false;
        }
        let file = self.rel.rsplit('/').next().unwrap_or(self.rel);
        self.fail(format!(
            "TRANSIENT_ACCESS_DENIED: {file} still denied after {TRANSIENT_LIMIT} attempts ({error})"
        ))
    }

    /// Stats the file and re-imports it when it changed; whether the outcome changed.
    pub fn poll(&mut self, root: &Path, parse: fn(&[u8]) -> Result<T, String>) -> bool {
        let path = root.join(self.rel);
        let file = self.rel.rsplit('/').next().unwrap_or(self.rel);
        let stat = match std::fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {
                return self.fail(format!("{file} is a directory"));
            }
            Ok(metadata) => FileMeta::of(&metadata),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return self.missing(),
            Err(error) if is_contention(&error) => return self.contended(&error),
            Err(error) => return self.fail(format!("{file}: {error}")),
        };
        if self.seen == Some(stat) && self.generation > 0 {
            return false;
        }
        let (meta, bytes) = match read_whole(&path) {
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return self.missing(),
            Err(error) if is_contention(&error) => return self.contended(&error),
            Err(error) => return self.fail(format!("{file}: {error}")),
        };
        let parsed = parse(&bytes);
        drop(bytes);
        self.seen = Some(meta);
        self.transient = 0;
        match parsed {
            Ok(value) => self.settle(Outcome::Loaded(value), Some(meta)),
            Err(reason) => self.settle(Outcome::Unreadable(reason), Some(meta)),
        }
    }

    /// The `source.files[]` entry; `missing` says what an absent file means.
    pub fn file(&self, missing: &str) -> SourceFile {
        let (status, blank_reason) = match &self.outcome {
            Outcome::Missing => (SourceStatus::Missing, Some(missing.to_string())),
            Outcome::Unreadable(reason) => (SourceStatus::Unreadable, Some(reason.clone())),
            Outcome::Loaded(_) => (SourceStatus::Ok, None),
        };
        SourceFile {
            name: self.name,
            path: self.rel.to_string(),
            mtime: self
                .meta
                .and_then(|meta| meta.modified_us)
                .and_then(rfc3339_micros),
            status,
            blank_reason,
        }
    }

    /// Why the slot has no value (`None` when loaded).
    pub fn blank(&self, missing: &str) -> Option<String> {
        match &self.outcome {
            Outcome::Missing => Some(missing.to_string()),
            Outcome::Unreadable(reason) => Some(reason.clone()),
            Outcome::Loaded(_) => None,
        }
    }
}

/// `kis_sector_master.json` / `kis_value_master.json` cache version.
const KIS_CACHE_VERSION: i64 = 1;
/// KIS "no classification".
pub const KR_UNCLASSIFIED: &str = "0000";

/// A cache envelope's `asof` (`YYYYMMDD` → `YYYY-MM-DD`) and `fetched_at_utc`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    /// Trade date the producer names.
    pub as_of: Option<String>,
    /// When the producer fetched it, as written.
    pub fetched_at: Option<String>,
}

fn ymd(text: &str) -> Option<String> {
    let digits = py_strip(text);
    if digits.len() == 8 && digits.bytes().all(|b| b.is_ascii_digit()) {
        let date = format!("{}-{}-{}", &digits[..4], &digits[4..6], &digits[6..]);
        return chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d")
            .ok()
            .map(|_| date);
    }
    chrono::NaiveDate::parse_from_str(digits, "%Y-%m-%d")
        .ok()
        .map(|_| digits.to_string())
}

fn stamp(document: &serde_json::Map<String, Value>, as_of_key: &str) -> Stamp {
    Stamp {
        as_of: document
            .get(as_of_key)
            .and_then(Value::as_str)
            .and_then(ymd),
        fetched_at: document
            .get("fetched_at_utc")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string),
    }
}

/// A JSON object.
type Object = serde_json::Map<String, Value>;

/// A cache envelope (`_load_envelope`): a version-1 object whose `key` is an
/// object — `(document, body)`.
fn kis_envelope<'a>(document: &'a Value, key: &str) -> Result<(&'a Object, &'a Object), String> {
    let object = document
        .as_object()
        .ok_or_else(|| "문서가 객체가 아님".to_string())?;
    if object.get("version").and_then(Value::as_i64) != Some(KIS_CACHE_VERSION) {
        return Err(format!(
            "캐시 버전이 {KIS_CACHE_VERSION} 이 아님(구버전 또는 손상)"
        ));
    }
    let body = object
        .get(key)
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{key} 가 객체가 아님"))?;
    Ok((object, body))
}

/// One KR instrument of the KIS master.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KrMember {
    /// Short code.
    pub code: String,
    /// Name as the master writes it.
    pub name: String,
    /// `KOSPI` / `KOSDAQ` (the master's market key).
    pub board: String,
    /// The sector axis: middle classification, else the large one; `None` = `0000`.
    pub sector: Option<String>,
}

/// `kis_sector_master.json`, reduced to the atlas' fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KrMaster {
    /// Its stamp.
    pub stamp: Stamp,
    /// Members, code order.
    pub members: Vec<KrMember>,
    /// Rows the atlas refused, `(code, reason)`.
    pub defects: Vec<(String, String)>,
}

/// Parses the KIS sector master (`load_master_cache` → `build_taxonomy`).
pub fn parse_kr_master(bytes: &[u8]) -> Result<KrMaster, String> {
    let document: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let (object, markets) = kis_envelope(&document, "markets")?;
    let mut rows: BTreeMap<String, Vec<KrMember>> = BTreeMap::new();
    let mut defects = Vec::new();
    for (board, listing) in markets {
        let Some(listing) = listing.as_object() else {
            defects.push((board.clone(), "시장구분 값이 객체가 아님".to_string()));
            continue;
        };
        for (code, row) in listing {
            // `load_master_cache`: a row that is not a 5-list is omitted.
            let Some(fields) = row.as_array().filter(|fields| fields.len() == 5) else {
                defects.push((code.clone(), "행이 5칸 목록이 아님".to_string()));
                continue;
            };
            let text: Vec<String> = fields.iter().map(py_str).collect();
            let (large, mid) = (&text[2], &text[3]);
            let axis = if !mid.is_empty() && mid != KR_UNCLASSIFIED {
                mid.clone()
            } else {
                large.clone()
            };
            rows.entry(code.clone()).or_default().push(KrMember {
                code: code.clone(),
                name: text[0].clone(),
                board: board.clone(),
                sector: (!axis.is_empty() && axis != KR_UNCLASSIFIED).then_some(axis),
            });
        }
    }
    let mut members = Vec::with_capacity(rows.len());
    for (code, mut found) in rows {
        if found.len() > 1 {
            let boards: Vec<&str> = found.iter().map(|m| m.board.as_str()).collect();
            defects.push((
                code,
                format!("두 시장구분에 모두 있음({}) — 싣지 않음", boards.join(", ")),
            ));
            continue;
        }
        members.extend(found.pop());
    }
    Ok(KrMaster {
        stamp: stamp(object, "asof"),
        members,
        defects,
    })
}

/// `kis_sector_names.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectorNames {
    /// Its stamp.
    pub stamp: Stamp,
    /// Code → name (blank names dropped, `load_sector_names_cache`).
    pub names: BTreeMap<String, String>,
}

/// Parses the KIS sector names.
pub fn parse_sector_names(bytes: &[u8]) -> Result<SectorNames, String> {
    let document: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let (object, body) = kis_envelope(&document, "sector_names")?;
    let names = body
        .iter()
        .map(|(code, name)| (code.clone(), py_str(name)))
        .filter(|(_, name)| !py_strip(name).is_empty())
        .collect();
    Ok(SectorNames {
        stamp: stamp(object, "asof"),
        names,
    })
}

/// `kis_value_master.json`, reduced to market caps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueMaster {
    /// Its stamp.
    pub stamp: Stamp,
    /// Code → market cap, 억원 (`market_cap_100m`; only integer cells).
    pub caps: BTreeMap<String, i64>,
}

/// The fewest `_VALUE_ROW_FIELDS` a row carries: the cap is field 2, and the producer appends
/// fields (`settle_month`, 13th since 7d1d32dce 2026-10-14). An exact-length rule dropped every
/// row from then on and blanked every KR cap on the desk for a week.
const VALUE_ROW_FIELDS: usize = 12;

/// Parses the KIS value master (`load_value_master_cache`: a row shorter than
/// [`VALUE_ROW_FIELDS`] is omitted; a cap that is not an integer is `None`).
pub fn parse_value_master(bytes: &[u8]) -> Result<ValueMaster, String> {
    let document: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let (object, rows) = kis_envelope(&document, "rows")?;
    let caps = rows
        .iter()
        .filter_map(|(code, row)| {
            let fields = row.as_array().filter(|f| f.len() >= VALUE_ROW_FIELDS)?;
            let cap = fields[2].as_i64().filter(|_| !fields[2].is_boolean())?;
            Some((code.clone(), cap))
        })
        .collect();
    Ok(ValueMaster {
        stamp: stamp(object, "asof"),
        caps,
    })
}

/// One US instrument of the universe master.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsMember {
    /// Ticker, upper-case.
    pub code: String,
    /// `name_ko`, else `name`, else the ticker (the symbol dictionary's rule).
    pub name: String,
    /// Exchange (`US` when the master has none).
    pub board: String,
}

/// `us_universe_master.json`, reduced to the atlas' fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsUniverse {
    /// `source_date` as the as-of.
    pub stamp: Stamp,
    /// Members, ticker order (a repeated ticker keeps its first row).
    pub members: Vec<UsMember>,
}

/// `us_universe_master.v1`.
const US_UNIVERSE_SCHEMA: &str = "us_universe_master.v1";

/// Parses the US universe master (`market_map_reader` schema checks).
pub fn parse_us_universe(bytes: &[u8]) -> Result<UsUniverse, String> {
    let document: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let object = document
        .as_object()
        .ok_or_else(|| "문서가 객체가 아님".to_string())?;
    let version = object.get("schema_version").map(py_str).unwrap_or_default();
    if version != US_UNIVERSE_SCHEMA {
        return Err(format!(
            "schema_version 불일치({} ≠ {US_UNIVERSE_SCHEMA})",
            if version.is_empty() {
                "없음"
            } else {
                &version
            }
        ));
    }
    let symbols = object
        .get("symbols")
        .and_then(Value::as_array)
        .ok_or_else(|| "symbols 가 배열이 아님".to_string())?;
    let mut seen = BTreeSet::new();
    let mut members = Vec::new();
    for row in symbols {
        let Some(row) = row.as_object() else { continue };
        let text = |key: &str| -> String {
            row.get(key)
                .filter(|value| truthy(value))
                .map(|value| py_strip(&py_str(value)).to_string())
                .unwrap_or_default()
        };
        let code = text("symbol").to_uppercase();
        if code.is_empty() || !seen.insert(code.clone()) {
            continue;
        }
        let name = [text("name_ko"), text("name"), code.clone()]
            .into_iter()
            .find(|value| !value.is_empty())
            .unwrap_or_default();
        let board = Some(text("exchange"))
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "US".to_string());
        members.push(UsMember { code, name, board });
    }
    members.sort_by(|a, b| a.code.cmp(&b.code));
    Ok(UsUniverse {
        stamp: Stamp {
            as_of: object
                .get("source_date")
                .and_then(Value::as_str)
                .and_then(ymd),
            fetched_at: object
                .get("fetched_at_utc")
                .and_then(Value::as_str)
                .map(str::to_string),
        },
        members,
    })
}

/// One NASDAQ screener row, as the sector provider keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenerRow {
    /// NASDAQ sector label verbatim (`None` = blank).
    pub sector: Option<String>,
    /// NASDAQ industry label verbatim (`None` = blank).
    pub industry: Option<String>,
    /// Market cap, whole USD (`None` = empty, zero or unparseable).
    pub market_cap_usd: Option<i64>,
}

/// `data/us/observe/universe/nasdaq_screener.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct Screener {
    /// `fetched_date` as the as-of.
    pub stamp: Stamp,
    /// Normalised ticker → row (the first row of a ticker wins).
    pub rows: BTreeMap<String, ScreenerRow>,
}

#[derive(Deserialize)]
struct ScreenerDocument {
    fetched_date: Option<String>,
    rows: Vec<serde_json::Map<String, Value>>,
}

/// `_REQUIRED_KEYS`.
const SCREENER_KEYS: [&str; 4] = ["symbol", "sector", "industry", "marketCap"];

/// `_parse_market_cap`: empty, zero, non-positive or unparseable → `None`.
fn screener_cap(raw: &Value) -> Option<i64> {
    let text = match raw {
        Value::Null => return None,
        Value::String(text) => text.clone(),
        other => py_str(other),
    };
    let cleaned = py_strip(&text).replace([',', '$'], "");
    let value: f64 = cleaned.parse().ok()?;
    (value.is_finite() && value > 0.0).then(|| value.round() as i64)
}

/// Parses the screener cache (`parse_screener_rows`: a row missing a required
/// key refuses the whole file).
pub fn parse_screener(bytes: &[u8]) -> Result<Screener, String> {
    let document: ScreenerDocument = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut rows = BTreeMap::new();
    for (index, row) in document.rows.iter().enumerate() {
        if let Some(missing) = SCREENER_KEYS.iter().find(|key| !row.contains_key(**key)) {
            return Err(format!(
                "스크리너 행 {index} 에 {missing} 키 없음(형식 변경)"
            ));
        }
        let symbol = py_strip(&py_str(&row["symbol"]))
            .to_uppercase()
            .replace('/', ".");
        if symbol.is_empty() || rows.contains_key(&symbol) {
            continue;
        }
        let label =
            |key: &str| Some(py_strip(&py_str(&row[key])).to_string()).filter(|t| !t.is_empty());
        rows.insert(
            symbol,
            ScreenerRow {
                sector: label("sector"),
                industry: label("industry"),
                market_cap_usd: screener_cap(&row["marketCap"]),
            },
        );
    }
    Ok(Screener {
        stamp: Stamp {
            as_of: document.fetched_date.as_deref().and_then(ymd),
            fetched_at: None,
        },
        rows,
    })
}

/// One SPDR Select Sector fund.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fund {
    /// `XLK` …
    pub ticker: String,
    /// Fund name as published.
    pub name: String,
    /// The file's own `As of` date.
    pub as_of: Option<String>,
}

/// `us_sector_etf_holdings.json` (observation only, decision weight 0) — a stored file: its
/// collector (`spdr_sector_holdings`, the SPDR funds' daily holdings from ssga.com) was removed on
/// 2026-10-18 (lead decision, source-terms addendum C10: the publisher's terms do not explicitly
/// permit our automated use); the file stays (owner decision) and is read as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holdings {
    /// `generated_at_utc`.
    pub stamp: Stamp,
    /// Funds, ticker order.
    pub funds: Vec<Fund>,
    /// Ticker → fund index (a ticker in two funds is left out).
    pub member_of: BTreeMap<String, usize>,
    /// Tickers held by more than one fund.
    pub ambiguous: Vec<String>,
}

/// `us_sector_etf_holdings.v1`.
const HOLDINGS_SCHEMA: &str = "us_sector_etf_holdings.v1";

/// `kr_sector_etf_holdings.v1` — the KR mirror (`scripts/ops/data_jobs/sector_etf_holdings.py`).
const KR_HOLDINGS_SCHEMA: &str = "kr_sector_etf_holdings.v1";

/// Parses the SPDR holdings observation.
pub fn parse_holdings(bytes: &[u8]) -> Result<Holdings, String> {
    parse_holdings_of(bytes, HOLDINGS_SCHEMA, "utc_date")
}

/// Parses the KR sector-ETF holdings observation (same shape; its date is
/// the KST day it was read, `kst_date`).
pub fn parse_kr_holdings(bytes: &[u8]) -> Result<Holdings, String> {
    parse_holdings_of(bytes, KR_HOLDINGS_SCHEMA, "kst_date")
}

fn parse_holdings_of(bytes: &[u8], schema: &str, date_key: &str) -> Result<Holdings, String> {
    let document: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let object = document
        .as_object()
        .ok_or_else(|| "문서가 객체가 아님".to_string())?;
    if object.get("schema").and_then(Value::as_str) != Some(schema) {
        return Err(format!("schema 가 {schema} 이 아님"));
    }
    let raw_funds = object
        .get("funds")
        .and_then(Value::as_array)
        .ok_or_else(|| "funds 가 배열이 아님".to_string())?;
    let mut funds: Vec<(Fund, Vec<String>)> = Vec::new();
    for fund in raw_funds {
        let Some(fund) = fund.as_object() else {
            continue;
        };
        let Some(ticker) = fund
            .get("fund_ticker")
            .and_then(Value::as_str)
            .map(|t| py_strip(t).to_uppercase())
            .filter(|t| !t.is_empty())
        else {
            continue;
        };
        let holdings = fund
            .get("holdings")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| row.get("symbol").and_then(Value::as_str))
                    .map(|symbol| py_strip(symbol).to_uppercase().replace('/', "."))
                    .filter(|symbol| !symbol.is_empty())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect()
            })
            .unwrap_or_default();
        funds.push((
            Fund {
                ticker,
                name: fund
                    .get("fund_name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_default(),
                as_of: fund.get("as_of").and_then(Value::as_str).and_then(ymd),
            },
            holdings,
        ));
    }
    funds.sort_by(|a, b| a.0.ticker.cmp(&b.0.ticker));
    funds.dedup_by(|a, b| a.0.ticker == b.0.ticker);
    let mut owners: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, (_, holdings)) in funds.iter().enumerate() {
        for symbol in holdings {
            owners.entry(symbol.clone()).or_default().push(index);
        }
    }
    let mut member_of = BTreeMap::new();
    let mut ambiguous = Vec::new();
    for (symbol, list) in owners {
        match list.as_slice() {
            [one] => {
                member_of.insert(symbol, *one);
            }
            _ => ambiguous.push(symbol),
        }
    }
    Ok(Holdings {
        stamp: Stamp {
            as_of: object.get(date_key).and_then(Value::as_str).and_then(ymd),
            fetched_at: object
                .get("generated_at_utc")
                .and_then(Value::as_str)
                .map(str::to_string),
        },
        funds: funds.into_iter().map(|(fund, _)| fund).collect(),
        member_of,
        ambiguous,
    })
}

/// One published link between two instruments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// `relation_id`.
    pub relation_id: String,
    /// The KR side (`kr_symbol`).
    pub kr_symbol: String,
    /// The other side (`linked_symbol`) — its market is not in the row.
    pub linked_symbol: String,
    /// `relation_type` code.
    pub relation_type: Option<String>,
    /// Producer label.
    pub label: Option<String>,
    /// `verified_at` as written.
    pub verified_at: Option<String>,
    /// `https` evidence, else `None`.
    pub evidence_url: Option<String>,
}

/// `linked_ideas.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Links {
    /// `status` (`OBSERVED` · `EMPTY`).
    pub status: Option<String>,
    /// The producer's reason when there is no link.
    pub blank_reason: Option<String>,
    /// `as_of` as written.
    pub as_of: Option<String>,
    /// Active rows.
    pub rows: Vec<Link>,
    /// Rows left out, `(relation_id, reason)`.
    pub defects: Vec<(String, String)>,
}

/// Parses the producer's linked ideas (`linked_ideas.v1`).
pub fn parse_links(bytes: &[u8]) -> Result<Links, String> {
    let document: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let object = document
        .as_object()
        .ok_or_else(|| "문서가 객체가 아님".to_string())?;
    let schema = crate::desk_collect::market_data::LINKED_IDEAS_SCHEMA;
    if object.get("schema").and_then(Value::as_str) != Some(schema) {
        return Err(format!("schema 가 {schema} 이 아님"));
    }
    let text = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .map(|t| py_strip(t).to_string())
            .filter(|t| !t.is_empty())
    };
    let mut rows = Vec::new();
    let mut defects = Vec::new();
    for row in object
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = text(row.get("relation_id")).unwrap_or_else(|| "(id 없음)".to_string());
        if row.get("status").and_then(Value::as_str) != Some("ACTIVE") {
            defects.push((id, "활성 관계가 아님".to_string()));
            continue;
        }
        let (Some(kr), Some(linked)) = (text(row.get("kr_symbol")), text(row.get("linked_symbol")))
        else {
            defects.push((id, "양끝 종목 코드 없음".to_string()));
            continue;
        };
        rows.push(Link {
            relation_id: id,
            kr_symbol: kr,
            linked_symbol: linked.to_uppercase(),
            relation_type: text(row.get("relation_type")),
            label: text(row.get("label")),
            verified_at: text(row.get("verified_at")),
            evidence_url: text(row.get("evidence_url")).filter(|url| url.starts_with("https://")),
        });
    }
    Ok(Links {
        status: text(object.get("status")),
        blank_reason: text(object.get("blank_reason")),
        as_of: text(object.get("as_of")),
        rows,
        defects,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The producer appends fields (13 since `settle_month`, 2026-10-14); the cap stays field 2.
    #[test]
    fn a_value_row_with_appended_fields_keeps_its_cap() {
        let bytes = br#"{"version":1,"asof":"20261021","fetched_at_utc":"x","rows":{
            "000020":["A","KOSPI",1527,"20260630",6,0.2,3.5,0.28,4.49,4.69,6865.7,[],12],
            "000040":["B","KOSPI",900,"20260630",6,0.2,3.5,0.28,4.49,4.69,6865.7,[]],
            "000050":["C","KOSPI",800]}}"#;
        let master = parse_value_master(bytes).unwrap();
        assert_eq!(master.caps.get("000020"), Some(&1527));
        assert_eq!(master.caps.get("000040"), Some(&900));
        assert_eq!(master.caps.get("000050"), None, "a short row is omitted");
    }

    #[test]
    fn the_kr_axis_is_the_middle_classification_else_the_large_one() {
        let bytes = br#"{"version":1,"asof":"20260925","fetched_at_utc":"x","markets":{
            "KOSPI":{"005930":["A","ST","0027","0013","0000"],"000100":["B","ST","0021","0000","0000"],
                     "088000":["C","ST","0000","0000","0000"],"111111":["bad"]},
            "KOSDAQ":{"005930":["dup","ST","1009","1027","0000"]}}}"#;
        let master = parse_kr_master(bytes).unwrap();
        let axis: Vec<(&str, Option<&str>)> = master
            .members
            .iter()
            .map(|m| (m.code.as_str(), m.sector.as_deref()))
            .collect();
        assert_eq!(axis, vec![("000100", Some("0021")), ("088000", None)]);
        assert_eq!(master.stamp.as_of.as_deref(), Some("2026-09-25"));
        assert_eq!(master.defects.len(), 2, "{:?}", master.defects);
    }

    #[test]
    fn a_screener_row_without_a_required_key_refuses_the_file() {
        let ok = br#"{"fetched_date":"20260925","rows":[
            {"symbol":"BRK/B","sector":"Finance","industry":"Insurance","marketCap":"1,000.4"},
            {"symbol":"BRK/B","sector":"x","industry":"y","marketCap":"5"},
            {"symbol":"SPAC","sector":"","industry":"","marketCap":"0.00"}]}"#;
        let screener = parse_screener(ok).unwrap();
        assert_eq!(screener.rows["BRK.B"].market_cap_usd, Some(1000));
        assert_eq!(screener.rows["BRK.B"].sector.as_deref(), Some("Finance"));
        assert_eq!(screener.rows["SPAC"].market_cap_usd, None);
        assert_eq!(screener.rows["SPAC"].sector, None);
        let broken = br#"{"rows":[{"symbol":"A","sector":"x","industry":"y"}]}"#;
        assert!(parse_screener(broken).unwrap_err().contains("marketCap"));
    }

    #[test]
    fn a_ticker_in_two_funds_is_attributed_to_neither() {
        let bytes = br#"{"schema":"us_sector_etf_holdings.v1","funds":[
            {"fund_ticker":"XLK","fund_name":"Tech","as_of":"2026-09-24","holdings":[{"symbol":"AAPL"},{"symbol":"DUAL"}]},
            {"fund_ticker":"XLC","fund_name":"Comm","as_of":"2026-09-24","holdings":[{"symbol":"META"},{"symbol":"DUAL"}]}]}"#;
        let holdings = parse_holdings(bytes).unwrap();
        assert_eq!(holdings.funds[holdings.member_of["AAPL"]].ticker, "XLK");
        assert_eq!(holdings.funds[holdings.member_of["META"]].ticker, "XLC");
        assert!(!holdings.member_of.contains_key("DUAL"));
        assert_eq!(holdings.ambiguous, vec!["DUAL".to_string()]);
    }
}
