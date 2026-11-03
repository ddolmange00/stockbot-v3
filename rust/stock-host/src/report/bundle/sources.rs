//! What one bundle reads (`plan/impl/COMPANY-REPORT.md` §2): every reader is called once per
//! build, and every read that fails is kept as its cause, never as an empty value.
//!
//! The report worker ([`Sources::read`]) keeps nothing between requests: it decodes the market's
//! stage-1 snapshot itself. The desk ([`Sources::read_shared`], `ui.company_report_data.v1`) takes
//! the snapshot from the process-wide `stock_analysis::read::UniverseCache` — the same one the
//! overview already holds, keyed by the snapshot's date and committed generations — instead of
//! decoding the whole market (every `fundamental_periods` row checked: US 36 MB of parquet) on
//! every request (desk saturation 2026-10-19: one US `valuation` read 22 s idle, 17–27 s under
//! load, and a concurrent herd of those decodes is what reached 4.3 GB).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{Datelike, Duration, NaiveDate};
use serde_json::{Map, Value, json};
use stock_analysis::consensus::ConsensusRow;
use stock_analysis::daily_view::{ViewSeries, read_daily_lanes, view_series};
use stock_analysis::dilution::DilutionRow;
use stock_analysis::ownership::OwnershipRow;
use stock_analysis::report::contract::Cause;
use stock_analysis::risk_factors::RiskRow;
use stock_analysis::staging::{PeriodRow, ReferenceRow, reference_rows};
use stock_analysis::statements::StatementRow;
use stock_domain::market::MarketId;
use stock_lake::analysis_schema::INSTRUMENT_REFERENCE_DATASET;
use stock_lake::{LakeError, StringEq, Verify, read_partition_where};
use stock_symbol::{ResolveQuery, Resolver};

use super::cause;
use crate::composition::derive_reference::ReferenceBook;
use crate::composition::regime_basis::{REGIME_BASIS_FILE, RegimeBasisTable, SectorIndexPick};
use crate::surface_http::runtime::RuntimeConfig;

mod business;
pub use business::{RelationEdge, SAMPOQ, SegmentFigure, relation_sources, segment_source};

/// Days of D1 history the bundle reads (five years of bands, two of weekly beta).
pub const HISTORY_DAYS: i64 = 5 * 366 + 31;
/// Peers at most.
pub const PEERS_MAX: usize = 8;

/// A peer's current figures from stage 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    /// Ticker.
    pub symbol: String,
    /// Name.
    pub name: String,
    /// PER.
    pub per: Option<f64>,
    /// PBR.
    pub pbr: Option<f64>,
    /// Market cap.
    pub market_cap: Option<f64>,
    /// PSR (market cap / the latest annual revenue).
    pub psr: Option<f64>,
    /// ROE % (the latest annual net income / equity).
    pub roe: Option<f64>,
    /// Operating margin % (the latest annual).
    pub operating_margin: Option<f64>,
    /// Revenue YoY % (the latest annual, as filed).
    pub revenue_yoy: Option<f64>,
}

/// The latest annual period of a stage-1 document's `financial_periods`: `(revenue, operating
/// profit, net income, equity, revenue YoY %)`, amounts in base units.
fn latest_annual(doc: &Map<String, Value>) -> Option<[Option<f64>; 5]> {
    let periods = doc.get("financial_periods")?.as_array()?;
    let latest = periods
        .iter()
        .filter(|p| p.get("period_type").and_then(Value::as_str) == Some("ANNUAL"))
        .max_by_key(|p| {
            p.get("fiscal_year")
                .and_then(Value::as_i64)
                .unwrap_or(i64::MIN)
        })?;
    let unit = latest.get("unit").and_then(Value::as_f64).unwrap_or(1.0);
    let field = |key: &str| {
        latest
            .get(key)
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
    };
    Some([
        field("revenue").map(|v| v * unit),
        field("operating_profit").map(|v| v * unit),
        field("net_income").map(|v| v * unit),
        field("total_equity").map(|v| v * unit),
        field("revenue_yoy_pct"),
    ])
}

/// Everything a bundle reads, or why not.
pub struct Sources {
    /// `KR` | `US`.
    pub market: MarketId,
    /// The ticker.
    pub symbol: String,
    /// The bundle's instant.
    pub as_of_ns: i64,
    /// The stored deep analysis laid over stage 1 (`merge_deep`), or stage 1 alone.
    pub doc: Result<Map<String, Value>, Cause>,
    /// When the deep document was cut (its `pit_cutoff`).
    pub doc_cutoff_ns: Option<i64>,
    /// What the read did to assemble a US document the lake does not store
    /// ([`Sources::read_assembling`]); [`Assembly::NotAsked`] for every other read.
    pub assembly: Assembly,
    /// The filed periods (stage 1, with filing dates).
    pub periods: Vec<PeriodRow>,
    /// The instrument's sector key (KR the KIS 업종 code, US the sector).
    pub sector_key: Option<String>,
    /// The sector index the regime table names, or why none.
    pub sector_index: Result<String, Cause>,
    /// The market index lane (`KOSPI` / `KOSDAQ` / `SPY`).
    pub market_index: String,
    /// The D1 view of the instrument, its market index and its sector index.
    pub series: Result<BTreeMap<String, ViewSeries>, Cause>,
    /// The instrument's raw (as traded) D1 closes by session — what a historical multiple pairs
    /// with that day's share count and filed figures (the view series is split-adjusted); empty
    /// when the bars are unreadable.
    pub raw_close: BTreeMap<NaiveDate, f64>,
    /// The instrument's listed shares by as-of date (`instrument_reference.listed_shares`, PIT),
    /// or why none.
    pub shares: Result<Vec<(NaiveDate, f64)>, Cause>,
    /// The risk-free rate: (percent, its date label ns, available ns).
    pub risk_free: Result<(f64, i64, i64), Cause>,
    /// The peers (same sector key), nearest market cap first.
    pub peers: Result<Vec<Peer>, Cause>,
    /// The stage-1 snapshot's date the peers' figures are from (their current values — no peer
    /// band is drawn).
    pub peers_as_of: Option<String>,
    /// The cash dividends known at the instant, and the ones read but left out.
    pub dividends: Result<Dividends, Cause>,
    /// The desk pattern's facts on the last completed D1 bar ([`super::chart::desk_pattern`]),
    /// or why none (`DESK_PATTERN_NOT_CONFIGURED`: the worker was given no deployment).
    pub pattern: Result<Value, Cause>,
    /// The disclosure digest producer's state (G11).
    pub digests: DigestProducer,
    /// The instrument's KSD corporate schedule known at the instant (KR; empty for US — the
    /// depository is Korea's), or why none.
    pub ksd: Result<Vec<KsdEvent>, Cause>,
    /// The instrument's KR earnings filings known at the instant (G7 L1/L2: its IR notices and
    /// its preliminary results; empty for US), or why none.
    pub kr_earnings: Result<KrEarnings, Cause>,
    /// The instrument's full statements (`statements.v1`, RPT-N1), every revision — a section
    /// reads them as of the bundle's instant ([`statements_cutoff_day`],
    /// `stock_analysis::statements::as_of`) — or why none.
    pub statements: Result<Vec<StatementRow>, Cause>,
    /// The instrument's analysts' consensus (`consensus.v1`, RPT-N3), every observation — a
    /// section reads it as of the bundle's instant (`stock_analysis::consensus::as_of`) — or why
    /// none.
    pub consensus: Result<Vec<ConsensusRow>, Cause>,
    /// KR: the foreign fields of KIS's current-price answer as last observed (RPT-N7), or why
    /// none.
    pub foreign: Result<Foreign, Cause>,
    /// Who holds and trades the shares (`ownership.v1`, RPT-N5 — the instruments in the
    /// fetchers' scope), or why none; the section reads what is available at the bundle's
    /// instant.
    pub ownership: Result<Vec<OwnershipRow>, Cause>,
    /// KR: the bonds' dilution ledger (`dilution.v1`, RPT-N4 — the instruments in the fetchers'
    /// scope), or why none.
    pub dilution: Result<Vec<DilutionRow>, Cause>,
    /// What the company's own filings say could go wrong (`risk_factors.v1`, RPT-N6 — the
    /// instruments in the fetchers' scope), or why none; the section reads what is available at
    /// the bundle's instant.
    pub risk_factors: Result<Vec<RiskRow>, Cause>,
    /// The instrument's segment figures known at the instant (`segments.v1`, RPT-N8 — KR the
    /// 사업보고서's tagged 영업부문 note, every listed company; US the 10-K's segment facts, the
    /// instruments in the fetchers' scope), or exactly why none ([`business`]).
    pub segments: Result<Vec<SegmentFigure>, Cause>,
    /// The customers and suppliers the instrument's latest filing names, known at the instant
    /// (`relations.v1`, RPT-N8 — KR the 사업보고서's tables, US Sampoq's third-party extraction),
    /// or exactly why none ([`business`]).
    pub relations: Result<Vec<RelationEdge>, Cause>,
    /// US: the registered funds holding it (N-PORT, `stock_analysis::nport_models`).
    pub nport: Result<stock_analysis::nport_models::StockHolders, Cause>,
}

/// The foreign fields of KIS's current-price answer (`FHKST01010100`) the open-data job keeps
/// (`features.v1` `kr_status`, RPT-N7) — raw, their meaning by name (not yet checked against a
/// real answer).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Foreign {
    /// `hts_frgn_ehrt` — by its name the HTS foreign exhaustion rate (%).
    pub exhaustion_pct: Option<f64>,
    /// `frgn_hldn_qty` — by its name the shares foreign holders hold.
    pub held_shares: Option<f64>,
    /// The observation's KST day.
    pub day: NaiveDate,
    /// When it became available.
    pub available_ns: i64,
}

/// One KR IR notice as read from its document (`events.v1` `market=KR/source=dart_ir`,
/// `IR_SCHEDULED` — `stock-filings ir-notices`).
#[derive(Clone, Debug, PartialEq)]
pub struct IrNotice {
    /// DART's receipt number.
    pub rcept_no: String,
    /// The filing's day (`rcept_dt`).
    pub filed: NaiveDate,
    /// The IR's day.
    pub day: NaiveDate,
    /// Its time (KST `HH:MM`), when stated.
    pub time: Option<String>,
    /// Its purpose, as filed.
    pub purpose: Option<String>,
    /// The purpose is the period's results.
    pub earnings: bool,
    /// The filing corrects an earlier one.
    pub corrected: bool,
    /// The corrected filing's day, when stated.
    pub corrects: Option<NaiveDate>,
}

/// One KR preliminary-results filing the DART poll saw (`영업(잠정)실적(공정공시)` …): the
/// period's results, released.
#[derive(Clone, Debug, PartialEq)]
pub struct Preliminary {
    /// DART's receipt number.
    pub rcept_no: String,
    /// The filing's day.
    pub filed: NaiveDate,
    /// The filing name.
    pub report_nm: String,
}

/// An instrument's KR earnings filings known at the instant.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KrEarnings {
    /// Its IR notices read.
    pub ir: Vec<IrNotice>,
    /// Its IR notices whose document could not be read (no day).
    pub unread: usize,
    /// Its preliminary results.
    pub preliminary: Vec<Preliminary>,
    /// The IR producer committed a partition of the years read.
    pub ir_committed: bool,
    /// The poll committed a partition of the years read.
    pub poll_committed: bool,
}

/// Whether a DART filing name is a preliminary-results disclosure (`영업(잠정)실적(공정공시)`,
/// `연결재무제표기준영업(잠정)실적(공정공시)`, a correction included).
pub fn is_preliminary_results(report_nm: &str) -> bool {
    let key: String = report_nm.chars().filter(|c| !c.is_whitespace()).collect();
    key.contains("(잠정)실적") || key.contains("잠정실적")
}

/// `symbol`'s KR earnings filings as known at `as_of_ns` ([`KrEarnings`]) over the KSD window's
/// years: the IR notices `dart_ir` read, and the poll's preliminary-results filings. A row is the
/// symbol's by its payload's `stock_code` (DART's row verbatim; the producer copies it), matched on
/// the text before the JSON is parsed — the poll holds every listed company's filings.
fn read_kr_earnings(canonical: &Path, symbol: &str, as_of_ns: i64) -> Result<KrEarnings, Cause> {
    use arrow::array::{Array, Int64Array, StringArray};
    let unreadable = |what: String| cause("REPORT_KR_EARNINGS_FILINGS_UNREADABLE", what);
    let marker = format!("\"stock_code\":\"{symbol}\"");
    let day = |text: &str, format: &str| NaiveDate::parse_from_str(text.trim(), format).ok();
    let mut out = KrEarnings::default();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for year in ksd_years(as_of_ns) {
        for source in ["dart_ir", "dart_list_poll"] {
            let partition = format!("market=KR/source={source}/period={year:04}");
            let batches =
                match stock_analysis::ingest::read_committed(canonical, "events", &partition) {
                    Ok(Some((_, batches))) => batches,
                    Ok(None) => continue,
                    Err(e) => return Err(unreadable(format!("{partition}: {e}"))),
                };
            if source == "dart_ir" {
                out.ir_committed = true;
            } else {
                out.poll_committed = true;
            }
            for batch in &batches {
                let text = |name: &str| {
                    batch
                        .column_by_name(name)
                        .and_then(|c| c.as_any().downcast_ref::<StringArray>())
                        .ok_or_else(|| unreadable(format!("{partition}: no text column {name}")))
                };
                let payloads = text("payload_json")?;
                let kinds = text("event_kind")?;
                let quality = text("quality")?;
                let available = batch
                    .column_by_name("available_at_ns")
                    .and_then(|c| c.as_any().downcast_ref::<Int64Array>())
                    .ok_or_else(|| unreadable(format!("{partition}: no available_at_ns")))?;
                for i in 0..batch.num_rows() {
                    if available.is_null(i)
                        || available.value(i) > as_of_ns
                        || !payloads.value(i).contains(&marker)
                    {
                        continue;
                    }
                    let payload: Value = serde_json::from_str(payloads.value(i))
                        .map_err(|e| unreadable(format!("{partition}: payload: {e}")))?;
                    let field = |name: &str| payload[name].as_str().unwrap_or("").trim().to_owned();
                    let rcept_no = field("rcept_no");
                    let filed = day(&field("rcept_dt"), "%Y%m%d");
                    if !seen.insert(format!("{source}:{rcept_no}")) {
                        continue;
                    }
                    if source == "dart_ir" {
                        let read = (quality.value(i) == "HEALTHY")
                            .then(|| (filed, day(&field("ir_day"), "%Y-%m-%d")));
                        let Some((Some(filed), Some(ir_day))) = read else {
                            out.unread += 1;
                            continue;
                        };
                        out.ir.push(IrNotice {
                            rcept_no,
                            filed,
                            day: ir_day,
                            time: payload["ir_time"].as_str().map(str::to_owned),
                            purpose: payload["purpose"].as_str().map(str::to_owned),
                            earnings: payload["earnings"].as_bool().unwrap_or(false),
                            corrected: payload["corrected"].as_bool().unwrap_or(false),
                            corrects: payload["corrects"]
                                .as_str()
                                .and_then(|text| day(text, "%Y-%m-%d")),
                        });
                    } else if kinds.value(i) == "DISCLOSURE_FILED"
                        && is_preliminary_results(&field("report_nm"))
                        && let Some(filed) = filed
                    {
                        out.preliminary.push(Preliminary {
                            rcept_no,
                            filed,
                            report_nm: field("report_nm"),
                        });
                    }
                }
            }
        }
    }
    Ok(out)
}

/// One KSD corporate schedule event (`events.v1` `source=kis_ksd`, `CORPORATE_SCHEDULE`): its
/// latest revision known at the instant.
#[derive(Clone, Debug, PartialEq)]
pub struct KsdEvent {
    /// The event's key (its kind and the source's hash, stable across revisions).
    pub key: String,
    /// The KSD schedule kind (`dividend`, `sharehld-meet`, `mand-deposit` …).
    pub kind: String,
    /// The kind in the source's words (`배당`, `주주총회`, `의무예치` …).
    pub kind_ko: String,
    /// The source row as published.
    pub row: Map<String, Value>,
    /// When this system knew it, UTC ns.
    pub available_ns: i64,
}

/// The years of KSD partitions a schedule as of `as_of_ns` reads: the instant's and the one
/// before (a release announced last year).
fn ksd_years(as_of_ns: i64) -> [i32; 2] {
    let year = date_of_ns(as_of_ns).year();
    [year - 1, year]
}

/// `symbol`'s KSD corporate schedule as known at `as_of_ns` (module doc of [`KsdEvent`]): the
/// depository's rows whose short code is the symbol, each at its latest revision. A partition with
/// quarantined files refuses (a schedule read short would hide an event).
fn read_ksd(canonical: &Path, symbol: &str, as_of_ns: i64) -> Result<Vec<KsdEvent>, Cause> {
    use arrow::array::{Array, Int64Array, StringArray, UInt32Array};
    let unreadable = |what: String| cause("KSD_SCHEDULE_UNREADABLE", what);
    let mut latest: BTreeMap<String, (u32, KsdEvent)> = BTreeMap::new();
    let mut read_any = false;
    for year in ksd_years(as_of_ns) {
        let partition = format!("market=KR/source=kis_ksd/period={year:04}");
        let batches = match stock_analysis::ingest::read_committed(canonical, "events", &partition)
        {
            Ok(Some((_, batches))) => batches,
            Ok(None) => continue,
            Err(e) => return Err(unreadable(format!("{partition}: {e}"))),
        };
        read_any = true;
        for batch in &batches {
            let column = |name: &str| {
                batch
                    .column_by_name(name)
                    .ok_or_else(|| unreadable(format!("{partition}: no column {name}")))
            };
            let ids = column("source_event_id")?;
            let ids = ids
                .as_any()
                .downcast_ref::<StringArray>()
                .ok_or_else(|| unreadable("source_event_id is not Utf8".into()))?;
            let available = column("available_at_ns")?;
            let available = available
                .as_any()
                .downcast_ref::<Int64Array>()
                .ok_or_else(|| unreadable("available_at_ns is not Int64".into()))?;
            let revisions = column("revision")?;
            let revisions = revisions
                .as_any()
                .downcast_ref::<UInt32Array>()
                .ok_or_else(|| unreadable("revision is not UInt32".into()))?;
            let payloads = column("payload_json")?;
            let payloads = payloads
                .as_any()
                .downcast_ref::<StringArray>()
                .ok_or_else(|| unreadable("payload_json is not Utf8".into()))?;
            for i in 0..batch.num_rows() {
                if available.is_null(i) || available.value(i) > as_of_ns {
                    continue;
                }
                let payload: Value = serde_json::from_str(payloads.value(i))
                    .map_err(|e| unreadable(format!("{partition}: payload: {e}")))?;
                let Some(row) = payload["row"].as_object() else {
                    continue;
                };
                if row.get("sht_cd").and_then(Value::as_str).map(str::trim) != Some(symbol) {
                    continue;
                }
                let id = ids.value(i);
                let revision = revisions.value(i);
                if latest.get(id).is_some_and(|(held, _)| *held >= revision) {
                    continue;
                }
                let kind = payload["type"].as_str().unwrap_or("").to_owned();
                let hash = id.rsplit(':').next().unwrap_or(id);
                latest.insert(
                    id.to_owned(),
                    (
                        revision,
                        KsdEvent {
                            key: format!("{kind}-{}", hash.chars().take(12).collect::<String>()),
                            kind,
                            kind_ko: payload["type_ko"].as_str().unwrap_or("").to_owned(),
                            row: row.clone(),
                            available_ns: available.value(i),
                        },
                    ),
                );
            }
        }
    }
    if !read_any {
        return Err(cause(
            "KSD_SCHEDULE_NOT_COMMITTED",
            "예탁원 일정(events.v1 kis_ksd)이 이 기간에 커밋되지 않음",
        ));
    }
    Ok(latest.into_values().map(|(_, event)| event).collect())
}

/// The disclosure digest producer's output, below the repository root
/// (`stockbot.analysis.semantic.disclosures`).
pub const DIGEST_OUTPUT: &str = "data/observe/semantic/disclosure_semantic.json";
/// The operator's pause of the local-model jobs (`scripts/ops/llm_jobs.ps1`): `{since, why}`.
pub const DIGEST_PAUSE_MARKER: &str = "data/state/semantic/llm_paused.json";

/// The disclosure digest producer's state (G11): its last output, its model then, the operator's
/// pause.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DigestProducer {
    /// The last output's instant, UTC ns.
    pub last_run_ns: Option<i64>,
    /// The local model's state in that run (`AVAILABLE`, `UNAVAILABLE` …).
    pub llm_status: Option<String>,
    /// The operator's pause: (since, why).
    pub paused: Option<(String, String)>,
}

/// [`DigestProducer`] below `root`: what the files say (an unreadable file states nothing).
fn read_digest_producer(root: &Path) -> DigestProducer {
    #[derive(serde::Deserialize)]
    struct Output {
        generated_at_utc: Option<String>,
        llm: Option<Llm>,
    }
    #[derive(serde::Deserialize)]
    struct Llm {
        status: Option<String>,
    }
    #[derive(serde::Deserialize)]
    struct Pause {
        since: String,
        why: String,
    }
    fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
        let file = std::fs::File::open(path).ok()?;
        serde_json::from_reader(std::io::BufReader::new(file)).ok()
    }
    let output: Option<Output> = read(&root.join(DIGEST_OUTPUT));
    let paused: Option<Pause> = read(&root.join(DIGEST_PAUSE_MARKER));
    DigestProducer {
        last_run_ns: output
            .as_ref()
            .and_then(|o| o.generated_at_utc.as_deref())
            .and_then(filed_instant_ns),
        llm_status: output.and_then(|o| o.llm).and_then(|l| l.status),
        paused: paused.map(|p| (p.since, p.why)),
    }
}

/// What a build reads beyond the stored analysis and its filed periods (always read): every
/// source for the report's bundle, only the requested sections' for the desk's report data
/// ([`super::build_sections`], G15). A source left unread is a gap that says so
/// (`NOT_REQUESTED`), in a table the answer then leaves out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needs {
    /// The D1 views (the quote, the returns, the bands, the beta) and the raw closes.
    pub series: bool,
    /// The listed shares' history.
    pub shares: bool,
    /// The risk-free rate.
    pub risk_free: bool,
    /// The sector peers.
    pub peers: bool,
    /// The cash dividends.
    pub dividends: bool,
    /// The desk pattern (the chart facts).
    pub pattern: bool,
    /// The KSD corporate schedule (`events.v1` `kis_ksd`: dividends, meetings, lockups …).
    pub ksd: bool,
    /// The KR earnings filings (`events.v1` `dart_ir` IR notices, the poll's preliminary results).
    pub kr_earnings: bool,
    /// The full statements (`statements.v1`).
    pub statements: bool,
    /// The analysts' consensus (`consensus.v1`).
    pub consensus: bool,
    /// KR: the foreign fields of the current-price answer (`features.v1` `kr_status`).
    pub foreign: bool,
    /// Who holds and trades the shares (`ownership.v1`).
    pub ownership: bool,
    /// KR: the bonds' dilution ledger (`dilution.v1`).
    pub dilution: bool,
    /// The filings' risk sections (`risk_factors.v1`).
    pub risk_factors: bool,
    /// The segment figures (`segments.v1`).
    pub segments: bool,
    /// The customers and suppliers (`relations.v1`).
    pub relations: bool,
    /// US: the registered funds' holdings (N-PORT, `nport_contributions.v1`).
    pub nport: bool,
}

impl Needs {
    /// Every source (the report's bundle).
    pub const ALL: Needs = Needs {
        series: true,
        shares: true,
        risk_free: true,
        peers: true,
        dividends: true,
        pattern: true,
        ksd: true,
        kr_earnings: true,
        statements: true,
        consensus: true,
        foreign: true,
        ownership: true,
        dilution: true,
        risk_factors: true,
        segments: true,
        relations: true,
        nport: true,
    };

    /// What `sections` read — each one's own sources and those of the facts it cites (the cover
    /// cites the quote, the valuation and the dividend yield; the peers' first row the quote).
    pub fn of(sections: &[&str]) -> Needs {
        let mut needs = Needs {
            series: false,
            shares: false,
            risk_free: false,
            peers: false,
            dividends: false,
            pattern: false,
            ksd: false,
            kr_earnings: false,
            statements: false,
            consensus: false,
            foreign: false,
            ownership: false,
            dilution: false,
            risk_factors: false,
            segments: false,
            relations: false,
            nport: false,
        };
        for section in sections {
            match *section {
                "cover" => {
                    needs.series = true;
                    needs.shares = true;
                    needs.risk_free = true;
                    needs.dividends = true;
                    needs.statements = true;
                    needs.foreign = true;
                }
                "valuation" => {
                    needs.series = true;
                    needs.shares = true;
                    needs.risk_free = true;
                    needs.peers = true;
                    needs.statements = true;
                }
                "statements" => needs.statements = true,
                "earnings" => {
                    needs.statements = true;
                    needs.consensus = true;
                }
                "shareholder" => {
                    needs.series = true;
                    needs.shares = true;
                    needs.dividends = true;
                    needs.ownership = true;
                    needs.statements = true;
                    needs.nport = true;
                }
                "market" => {
                    needs.series = true;
                    needs.pattern = true;
                    needs.foreign = true;
                }
                "calendar" => {
                    needs.dividends = true;
                    needs.ksd = true;
                    needs.kr_earnings = true;
                }
                "dilution" => {
                    needs.ksd = true;
                    needs.shares = true;
                    needs.dilution = true;
                }
                "risks" => needs.risk_factors = true,
                "business" => {
                    needs.segments = true;
                    needs.relations = true;
                }
                _ => {}
            }
        }
        needs
    }

    /// The flags, field by field.
    fn fields(self) -> [bool; 17] {
        [
            self.series,
            self.shares,
            self.risk_free,
            self.peers,
            self.dividends,
            self.pattern,
            self.ksd,
            self.kr_earnings,
            self.statements,
            self.consensus,
            self.foreign,
            self.ownership,
            self.dilution,
            self.risk_factors,
            self.segments,
            self.relations,
            self.nport,
        ]
    }

    /// Whether a read of `self` read every source `other` needs.
    pub fn covers(self, other: Needs) -> bool {
        self.fields()
            .iter()
            .zip(other.fields())
            .all(|(have, want)| *have || !want)
    }

    /// Every source either reads.
    pub fn union(self, other: Needs) -> Needs {
        Needs {
            series: self.series || other.series,
            shares: self.shares || other.shares,
            risk_free: self.risk_free || other.risk_free,
            peers: self.peers || other.peers,
            dividends: self.dividends || other.dividends,
            pattern: self.pattern || other.pattern,
            ksd: self.ksd || other.ksd,
            kr_earnings: self.kr_earnings || other.kr_earnings,
            statements: self.statements || other.statements,
            consensus: self.consensus || other.consensus,
            foreign: self.foreign || other.foreign,
            ownership: self.ownership || other.ownership,
            dilution: self.dilution || other.dilution,
            risk_factors: self.risk_factors || other.risk_factors,
            segments: self.segments || other.segments,
            relations: self.relations || other.relations,
            nport: self.nport || other.nport,
        }
    }
}

/// A source this build does not read ([`Needs`]).
fn not_requested<T>(what: &str) -> Result<T, Cause> {
    Err(cause(
        "NOT_REQUESTED",
        format!("{what} — 이 조회가 요청한 절이 쓰지 않아 읽지 않음"),
    ))
}

/// The date a market's dividends are keyed by — the key `stock_data::adjust::dividend_events`
/// groups on, so every grouped event has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DividendDate {
    /// KR: the record date (기준일).
    Record,
    /// US: the ex-date (배당락일); a US row states no record date it is keyed by.
    Ex,
}

impl DividendDate {
    /// The desk's word for the date.
    pub fn label(self) -> &'static str {
        match self {
            DividendDate::Record => "기준일",
            DividendDate::Ex => "배당락일",
        }
    }
}

/// One cash dividend with a stated per-share amount.
#[derive(Clone, Debug, PartialEq)]
pub struct Dividend {
    /// The key date ([`Dividends::basis`]).
    pub date: NaiveDate,
    /// Cash per share.
    pub cash: f64,
    /// The cash's currency.
    pub currency: String,
}

/// The cash dividends known at the instant.
#[derive(Clone, Debug, PartialEq)]
pub struct Dividends {
    /// Which date [`Dividends::events`] are keyed by.
    pub basis: DividendDate,
    /// The usable events, by date.
    pub events: Vec<Dividend>,
    /// The events (and rows) read but left out, by cause: `AMOUNT_NOT_STATED` (the per-share
    /// amount is not announced yet), `SOURCES_CONFLICT`, `KEY_DATE_NOT_STATED` (a row without
    /// its key date), `DATE_OUT_OF_RANGE`.
    pub left_out: BTreeMap<&'static str, usize>,
}

impl Dividends {
    /// The left-out counts in the desk's words (`주당 금액 미공시 2건 · 출처 간 불일치 1건`), or
    /// `None` when nothing was left out.
    pub fn left_out_text(&self) -> Option<String> {
        if self.left_out.is_empty() {
            return None;
        }
        let words: Vec<String> = self
            .left_out
            .iter()
            .map(|(code, n)| {
                let what = match *code {
                    "AMOUNT_NOT_STATED" => "주당 금액 미공시".to_owned(),
                    "SOURCES_CONFLICT" => "출처 간 불일치".to_owned(),
                    "KEY_DATE_NOT_STATED" => format!("{} 없음", self.basis.label()),
                    other => other.to_owned(),
                };
                format!("{what} {n}건")
            })
            .collect();
        Some(words.join(" · "))
    }
}

fn analysis_lake(root: &Path) -> PathBuf {
    root.join("data").join(stock_analysis::ANALYSIS_LAKE)
}

fn canonical_lake(root: &Path) -> PathBuf {
    root.join("data").join(stock_analysis::CANONICAL_LAKE)
}

/// The UTC midnight after `days` since the epoch, ns (a filing date's conservative availability).
pub fn day_after_ns(days: i32) -> i64 {
    (i64::from(days) + 1) * 86_400_000_000_000
}

/// The latest filing day (Date32) whose values are available at `as_of_ns` ([`day_after_ns`]):
/// a statements reader's day (`stock_analysis::statements::as_of`).
pub fn statements_cutoff_day(as_of_ns: i64) -> i32 {
    i32::try_from(as_of_ns.div_euclid(86_400_000_000_000) - 1).unwrap_or(i32::MIN)
}

/// The instrument's full statements, every revision, or why none.
fn read_statements(
    lake: &Path,
    market: MarketId,
    symbol: &str,
) -> Result<Vec<StatementRow>, Cause> {
    let not_produced = || match market {
        MarketId::Us => cause(
            "STATEMENTS_NOT_FETCHED",
            "미장 재무 전 계정 없음 — SEC companyfacts 받기(stock-filings sec-facts)·생산(stock-analysis statements --market US) 전",
        ),
        MarketId::Kr => cause(
            "STATEMENTS_NOT_PRODUCED",
            "이 종목의 재무 전 계정(statements.v1) 행 없음 — 생산(stock-analysis statements) 전, 또는 DART 캐시에 이 회사 보고서가 없거나 결산월 기록 없음",
        ),
    };
    match stock_analysis::statements::read(lake, market.code(), &[symbol]) {
        Err(e) => Err(cause(
            "STATEMENTS_UNREADABLE",
            format!("statements.v1 을 읽지 못함 — {e}"),
        )),
        Ok(None) => Err(not_produced()),
        Ok(Some(mut by)) => match by.remove(symbol) {
            Some(rows) if !rows.is_empty() => Ok(rows),
            _ => Err(not_produced()),
        },
    }
}

/// The instrument's analysts' consensus, every observation, or why none.
fn read_consensus(lake: &Path, market: MarketId, symbol: &str) -> Result<Vec<ConsensusRow>, Cause> {
    let not_produced = || match market {
        MarketId::Us => cause(
            "CONSENSUS_ESTIMATES_NOT_PRODUCED",
            "이 종목의 컨센서스 행 없음 — Alpha Vantage 추정치 수집(보유·후보·관심 순 7일 순환)에 아직 없거나 생산(stock-analysis consensus --market US) 전",
        ),
        MarketId::Kr => cause(
            "CONSENSUS_ESTIMATES_NOT_PRODUCED",
            "국장 연도별 전망(KIS 추정실적, consensus.v1) 생산 전",
        ),
    };
    match stock_analysis::consensus::read(lake, market.code(), symbol) {
        Err(e) => Err(cause(
            "CONSENSUS_UNREADABLE",
            format!("consensus.v1 을 읽지 못함 — {e}"),
        )),
        Ok(Some(rows)) if !rows.is_empty() => Ok(rows),
        Ok(_) => Err(not_produced()),
    }
}

fn date_of_ns(ns: i64) -> NaiveDate {
    chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ns).date_naive()
}

impl Sources {
    /// Reads every source of `market:symbol` as of `as_of_ns`; `runtime` = the deployment the desk
    /// pattern reads its packages, calendar and bands from. The stage-1 snapshot is decoded for
    /// this read alone (the report worker keeps nothing between requests).
    pub fn read(
        root: &Path,
        market: &str,
        symbol: &str,
        as_of_ns: i64,
        runtime: Option<&RuntimeConfig>,
        needs: Needs,
    ) -> Result<Sources, String> {
        Sources::read_with(root, market, symbol, as_of_ns, runtime, needs, DocMode::Own)
    }

    /// [`Sources::read`] with the stage-1 snapshot from the process-wide
    /// `stock_analysis::read::UniverseCache` (the desk: the overview holds the same one).
    pub fn read_shared(
        root: &Path,
        market: &str,
        symbol: &str,
        as_of_ns: i64,
        runtime: Option<&RuntimeConfig>,
        needs: Needs,
    ) -> Result<Sources, String> {
        Sources::read_with(
            root,
            market,
            symbol,
            as_of_ns,
            runtime,
            needs,
            DocMode::Shared,
        )
    }

    /// [`Sources::read`] that, for a US name the analysis lake holds no stored deep document of,
    /// assembles one from the lakes at `as_of_ns` — the same producer `stock-analysis company-us`
    /// stores (`stock_analysis::company_us::assemble`), nothing written. The AI selection's facts
    /// read this (DESK-1101-RUN L-7: of the 56 US reviews of 11-02, 11 had no short interest and 9
    /// no filings for want of a stored document); the desk and the report worker do not. The
    /// assembly is held to `budget` ([`AssembleBudget`]); over it the name reads as with no
    /// document, [`Sources::assembly`] saying why. The stage-1 snapshot is the process-wide
    /// cache's, as [`Sources::read_shared`] reads it (OVERHAUL-1103 O-19: the batch decoded the whole
    /// snapshot again for every name — 11-03 US 48 s a name three at once, the decode's share not
    /// measured apart).
    pub fn read_assembling(
        root: &Path,
        market: &str,
        symbol: &str,
        as_of_ns: i64,
        runtime: Option<&RuntimeConfig>,
        needs: Needs,
        budget: &AssembleBudget,
    ) -> Result<Sources, String> {
        Sources::read_with(
            root,
            market,
            symbol,
            as_of_ns,
            runtime,
            needs,
            DocMode::Assembling(budget),
        )
    }

    fn read_with(
        root: &Path,
        market: &str,
        symbol: &str,
        as_of_ns: i64,
        runtime: Option<&RuntimeConfig>,
        needs: Needs,
        mode: DocMode<'_>,
    ) -> Result<Sources, String> {
        let market_id = MarketId::from_code(market).map_err(|e| e.to_string())?;
        let lake = analysis_lake(root);
        let (doc, doc_cutoff_ns, periods, snapshot, assembly) = read_document(
            &lake,
            market,
            symbol,
            mode.shares_snapshot(),
            match mode {
                DocMode::Assembling(budget) => Some((root, as_of_ns, budget)),
                DocMode::Own | DocMode::Shared => None,
            },
        );
        // The sector and the board: what the lanes and the peers are chosen by.
        let (sector_key, board) = if needs.series || needs.peers {
            let mut refs = ReferenceBook::from_lake(lake.clone());
            let _ = refs.refresh(&[market_id], as_of_ns);
            let sector_key = match market_id {
                MarketId::Kr => crate::composition::derive_grade::sector_code_of(
                    &refs, market_id, symbol, as_of_ns,
                ),
                MarketId::Us => {
                    crate::composition::derive_grade::sector_of(&refs, market_id, symbol, as_of_ns)
                }
            };
            let board =
                crate::composition::derive_grade::board_of(&refs, market_id, symbol, as_of_ns);
            (sector_key, board)
        } else {
            (None, None)
        };
        let market_index = match (market_id, board.as_deref()) {
            (MarketId::Kr, Some(b)) if b.eq_ignore_ascii_case("KOSDAQ") => "KOSDAQ",
            (MarketId::Kr, _) => "KOSPI",
            (MarketId::Us, _) => "SPY",
        }
        .to_owned();
        let sector_index = if needs.series {
            pick_sector_index(root, market_id, sector_key.as_deref())
        } else {
            not_requested("업종 지수")
        };
        let mut wanted: HashSet<String> = [symbol.to_owned(), market_index.clone()].into();
        if let Ok(index) = &sector_index {
            wanted.insert(index.clone());
        }
        let (series, raw_close) = if needs.series {
            match read_series(&canonical_lake(root), market_id, wanted, as_of_ns, symbol) {
                Ok((series, raw_close)) => (Ok(series), raw_close),
                Err(c) => (Err(c), BTreeMap::new()),
            }
        } else {
            (not_requested("일봉"), BTreeMap::new())
        };
        let shares = if needs.shares {
            read_shares(&lake, market, symbol, as_of_ns)
        } else {
            not_requested("상장주식수 이력")
        };
        let risk_free = if needs.risk_free {
            read_risk_free(root, market_id, as_of_ns)
        } else {
            not_requested("무위험금리")
        };
        let peers_as_of = snapshot.as_ref().map(|snapshot| snapshot.date.clone());
        let peers = match (needs.peers, &snapshot, &sector_key) {
            (false, _, _) => not_requested("피어"),
            (true, Some(snapshot), Some(key)) => {
                read_peers(&lake, market, symbol, key, snapshot, as_of_ns)
            }
            (true, None, _) => Err(cause("PEER_UNIVERSE_MISSING", "1단 분석 스냅샷이 없음")),
            (true, _, None) => Err(cause(
                "PEER_SECTOR_UNKNOWN",
                "이 종목의 업종 분류가 기준 정보에 없음",
            )),
        };
        let dividends = if needs.dividends {
            read_dividends(&canonical_lake(root), market_id, symbol, as_of_ns)
        } else {
            not_requested("현금배당")
        };
        let pattern = match runtime {
            _ if !needs.pattern => not_requested("데스크 패턴"),
            Some(config) if config.configured() => {
                super::chart::desk_pattern(root, config, market_id, symbol, as_of_ns)
            }
            _ => Err(cause(
                "DESK_PATTERN_NOT_CONFIGURED",
                "러너 배포(--runtime-state)·배포 설정(--shadow-config) 경로가 없음",
            )),
        };
        Ok(Sources {
            market: market_id,
            symbol: symbol.to_owned(),
            as_of_ns,
            doc,
            doc_cutoff_ns,
            assembly,
            periods,
            sector_key,
            sector_index,
            market_index,
            series,
            raw_close,
            shares,
            risk_free,
            peers,
            peers_as_of,
            dividends,
            pattern,
            digests: read_digest_producer(root),
            ksd: match (needs.ksd, market_id) {
                (false, _) => not_requested("예탁원 일정"),
                (true, MarketId::Us) => Ok(Vec::new()),
                (true, MarketId::Kr) => read_ksd(&canonical_lake(root), symbol, as_of_ns),
            },
            kr_earnings: match (needs.kr_earnings, market_id) {
                (false, _) => not_requested("IR·잠정실적 공시"),
                (true, MarketId::Us) => Ok(KrEarnings::default()),
                (true, MarketId::Kr) => read_kr_earnings(&canonical_lake(root), symbol, as_of_ns),
            },
            statements: if needs.statements {
                read_statements(&lake, market_id, symbol)
            } else {
                not_requested("재무 전 계정")
            },
            consensus: if needs.consensus {
                read_consensus(&lake, market_id, symbol)
            } else {
                not_requested("컨센서스")
            },
            foreign: match (needs.foreign, market_id) {
                (false, _) => not_requested("외국인 보유·소진율"),
                (true, MarketId::Us) => {
                    Err(cause("NOT_APPLICABLE", "미장 종목은 외국인 한도가 없음"))
                }
                (true, MarketId::Kr) => read_foreign(root, symbol, as_of_ns),
            },
            ownership: if needs.ownership {
                read_ownership(&lake, market_id, symbol)
            } else {
                not_requested("지분 공시")
            },
            dilution: match (needs.dilution, market_id) {
                (false, _) => not_requested("희석 원장"),
                (true, MarketId::Us) => Err(cause(
                    "NOT_APPLICABLE",
                    "미장은 KR 사채 희석 원장(dilution.v1) 대상이 아님",
                )),
                (true, MarketId::Kr) => read_dilution(&lake, symbol),
            },
            risk_factors: if needs.risk_factors {
                read_risk_factors(&lake, market_id, symbol)
            } else {
                not_requested("위험 요인")
            },
            segments: if needs.segments {
                business::read_segments(root, &lake, market_id, symbol, as_of_ns)
            } else {
                not_requested("부문별 실적")
            },
            relations: if needs.relations {
                business::read_relations(root, &lake, market_id, symbol, as_of_ns)
            } else {
                not_requested("주요 고객 · 공급사")
            },
            nport: match (needs.nport, market_id) {
                (false, _) => not_requested("펀드 보유 (N-PORT)"),
                (true, MarketId::Kr) => Err(cause(
                    "NOT_AVAILABLE_KR",
                    "국장에는 공모펀드 종목별 보유의 1차 공시가 없음 — ETF 구성종목은 kr_etf_holdings",
                )),
                (true, MarketId::Us) => business::read_fund_holders(root, &lake, symbol, as_of_ns),
            },
        })
    }
}

/// How [`Sources::read_with`] reads the document ([`read_document`]).
#[derive(Clone, Copy, Debug)]
enum DocMode<'a> {
    /// The stage-1 snapshot decoded for this read ([`Sources::read`]).
    Own,
    /// The stage-1 snapshot from the process-wide cache ([`Sources::read_shared`]).
    Shared,
    /// As [`DocMode::Shared`], and a US document the lake does not store assembled within the
    /// budget ([`Sources::read_assembling`]).
    Assembling(&'a AssembleBudget),
}

impl DocMode<'_> {
    /// Whether the read takes the stage-1 snapshot from the process-wide cache
    /// (`stock_analysis::read::UniverseCache`: one decode a lake and market while its generations
    /// stand, the newest one read as [`DocMode::Own`] reads it). The AI selection batch reads every
    /// candidate's document so (OVERHAUL-1103 O-19 — a US decode is the 570 MB the desk measured
    /// 10-11, once a name before); the report worker's own read keeps no cache.
    const fn shares_snapshot(&self) -> bool {
        matches!(self, DocMode::Shared | DocMode::Assembling(_))
    }
}

/// Why a name's assembly is not read ([`Assembly::TimedOut`], [`Assembly::BudgetSpent`]): the
/// name's or the run's assembly budget ran out — read as with no document, the facts saying so.
pub const AI_FACTS_ASSEMBLE_TIMEOUT: &str = "AI_FACTS_ASSEMBLE_TIMEOUT";

/// Why a name's assembly is not read ([`Assembly::Failed`]): the assembler refused.
pub const AI_FACTS_ASSEMBLE_FAILED: &str = "AI_FACTS_ASSEMBLE_FAILED";

/// What one read did to assemble a US document ([`Sources::read_assembling`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Assembly {
    /// Not a read that assembles, or none needed (the lake stores the document, a KR name).
    NotAsked,
    /// Assembled in `ms`.
    Assembled {
        /// Wall clock, ms.
        ms: u64,
    },
    /// The name's budget ran out after `ms` (the assembler stopped at its next section): read as
    /// with no document ([`AI_FACTS_ASSEMBLE_TIMEOUT`]).
    TimedOut {
        /// Wall clock, ms.
        ms: u64,
    },
    /// The run's assembly budget is spent: not tried ([`AI_FACTS_ASSEMBLE_TIMEOUT`]).
    BudgetSpent,
    /// The assembler refused after `ms`: read as with no document
    /// ([`AI_FACTS_ASSEMBLE_FAILED`]).
    Failed {
        /// Wall clock, ms.
        ms: u64,
        /// Its error.
        why: String,
    },
}

impl Assembly {
    /// The reason code of a name read without the document it could have had, and why in words;
    /// `None` when nothing was left out ([`Assembly::NotAsked`], [`Assembly::Assembled`]).
    #[must_use]
    pub fn missing(&self) -> Option<(&'static str, String)> {
        match self {
            Assembly::NotAsked | Assembly::Assembled { .. } => None,
            Assembly::TimedOut { ms } => Some((
                AI_FACTS_ASSEMBLE_TIMEOUT,
                format!(
                    "미장 종목분석 문서를 이 종목 예산 안에 조립하지 못함({ms} ms) — 저장 분석 없이 읽음"
                ),
            )),
            Assembly::BudgetSpent => Some((
                AI_FACTS_ASSEMBLE_TIMEOUT,
                "이번 실행의 조립 예산을 다 써 미장 종목분석 문서를 조립하지 않음 — 저장 분석 없이 읽음"
                    .to_owned(),
            )),
            Assembly::Failed { why, .. } => Some((
                AI_FACTS_ASSEMBLE_FAILED,
                format!("미장 종목분석 문서를 조립하지 못함 — {why}"),
            )),
        }
    }

    /// The wall clock spent, ms (`None`: not tried).
    #[must_use]
    pub fn ms(&self) -> Option<u64> {
        match self {
            Assembly::Assembled { ms }
            | Assembly::TimedOut { ms }
            | Assembly::Failed { ms, .. } => Some(*ms),
            Assembly::NotAsked | Assembly::BudgetSpent => None,
        }
    }

    /// The outcome's code for a log line.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Assembly::NotAsked => "NOT_ASKED",
            Assembly::Assembled { .. } => "ASSEMBLED",
            Assembly::TimedOut { .. } => "TIMED_OUT",
            Assembly::BudgetSpent => "BUDGET_SPENT",
            Assembly::Failed { .. } => "FAILED",
        }
    }
}

/// The assembly budget of one AI run (lead 11-03: the US batch must end before 08:20 ET, eight
/// reviews at once): each name at most a share of wall clock, every name of the run together at
/// most the total. A name reserves its share before it starts (the least of the share and what is
/// left) and gives back what it did not use, so names running at once never spend past the total;
/// with nothing left a name is not tried ([`Assembly::BudgetSpent`]).
#[derive(Debug)]
pub struct AssembleBudget {
    per_name_ms: u64,
    left_ms: std::sync::atomic::AtomicU64,
}

impl AssembleBudget {
    /// A name's share in an AI selection run, ms.
    pub const PER_NAME_MS: u64 = 3_000;
    /// The run's total, ms.
    pub const RUN_MS: u64 = 120_000;

    /// `per_name_ms` a name, `total_ms` together.
    #[must_use]
    pub fn new(per_name_ms: u64, total_ms: u64) -> AssembleBudget {
        AssembleBudget {
            per_name_ms,
            left_ms: std::sync::atomic::AtomicU64::new(total_ms),
        }
    }

    /// An AI selection run's budget.
    #[must_use]
    pub fn run() -> AssembleBudget {
        AssembleBudget::new(AssembleBudget::PER_NAME_MS, AssembleBudget::RUN_MS)
    }

    /// One name's budget (the desk insight: one name a call).
    #[must_use]
    pub fn one() -> AssembleBudget {
        AssembleBudget::new(AssembleBudget::PER_NAME_MS, AssembleBudget::PER_NAME_MS)
    }

    /// Reserves a name's share; `None` when the run's total is spent.
    fn reserve(&self) -> Option<u64> {
        use std::sync::atomic::Ordering;
        let share = self.per_name_ms;
        self.left_ms
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                (left > 0).then(|| left - left.min(share))
            })
            .ok()
            .map(|left| left.min(share))
    }

    /// Gives back what a reserved share did not use.
    fn give_back(&self, ms: u64) {
        self.left_ms
            .fetch_add(ms, std::sync::atomic::Ordering::AcqRel);
    }

    /// What is left of the run's total, ms.
    #[must_use]
    pub fn left_ms(&self) -> u64 {
        self.left_ms.load(std::sync::atomic::Ordering::Acquire)
    }
}

type DocRead = (
    Result<Map<String, Value>, Cause>,
    Option<i64>,
    Vec<PeriodRow>,
    Option<Arc<stock_analysis::read::Snapshot>>,
    Assembly,
);

/// A US deep document assembled from the lakes under `root` at `as_of_ns` within `budget`
/// (`stock_analysis::company_us::assemble_until` — it stops at the deadline, nothing left
/// running): its text and its cutoff, or why not.
fn assembled_us(
    root: &Path,
    symbol: &str,
    as_of_ns: i64,
    budget: &AssembleBudget,
) -> (Option<(String, i64)>, Assembly) {
    let Some(share_ms) = budget.reserve() else {
        return (None, Assembly::BudgetSpent);
    };
    let started = std::time::Instant::now();
    let deadline = started + std::time::Duration::from_millis(share_ms);
    let outcome = assembled_until(root, symbol, as_of_ns, deadline);
    let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    budget.give_back(share_ms.saturating_sub(ms));
    match outcome {
        Ok(Some(found)) => (Some(found), Assembly::Assembled { ms }),
        Ok(None) => (None, Assembly::TimedOut { ms }),
        Err(why) => (None, Assembly::Failed { ms, why }),
    }
}

/// [`assembled_us`]'s assembler call: `None` when it stopped at `deadline`.
fn assembled_until(
    root: &Path,
    symbol: &str,
    as_of_ns: i64,
    deadline: std::time::Instant,
) -> Result<Option<(String, i64)>, String> {
    let data = root.join("data");
    let canonical = data.join(stock_analysis::CANONICAL_LAKE);
    let analysis = data.join(stock_analysis::ANALYSIS_LAKE);
    let features = data.join(stock_domain::lake::LAKE_FEATURES);
    let lakes = stock_analysis::company_us::Lakes {
        canonical: &canonical,
        analysis: &analysis,
        features: &features,
    };
    let request = stock_analysis::company_us::Request::new(symbol, as_of_ns);
    let assembled = stock_analysis::company_us::assemble_until(lakes, &request, deadline)
        .map_err(|e| e.to_string())?;
    Ok(assembled.map(|a| (a.text, request.cutoff_ns)))
}

/// The deep document over stage 1, the deep cutoff, the stage-1 periods and the snapshot —
/// `shared` = the snapshot from the process-wide cache (module doc), else decoded here;
/// `assemble` = `(root, as_of, budget)` to assemble a US document the lake does not store
/// ([`Sources::read_assembling`]; an assembly over budget or failed reads as no document).
fn read_document(
    lake: &Path,
    market: &str,
    symbol: &str,
    shared: bool,
    assemble: Option<(&Path, i64, &AssembleBudget)>,
) -> DocRead {
    let snapshot = if shared {
        stock_analysis::read::UniverseCache::global()
            .snapshot(lake, market)
            .ok()
            .flatten()
    } else {
        stock_analysis::read::Snapshot::load(lake, market)
            .ok()
            .flatten()
            .map(Arc::new)
    };
    let stage1 = snapshot
        .as_ref()
        .and_then(|s| s.document(symbol).ok().flatten());
    let periods = snapshot
        .as_ref()
        .and_then(|s| s.periods_of(symbol).ok())
        .unwrap_or_default();
    let deep = stock_analysis::deep::get(lake, market, symbol, None)
        .map(|row| row.map(|row| (row.document, row.pit_cutoff_ns)));
    let (deep, assembly) = match (deep, assemble) {
        (Ok(None), Some((root, as_of_ns, budget))) if market == "US" => {
            let (found, assembly) = assembled_us(root, symbol, as_of_ns, budget);
            (Ok(found), assembly)
        }
        (deep, _) => (deep, Assembly::NotAsked),
    };
    let (doc, cutoff) = match (deep, stage1) {
        (Ok(Some((document, cutoff_ns))), stage1) => match stock_analysis::deep::parse(&document) {
            Ok(deep) => {
                let merged = match &stage1 {
                    Some(stage1) => stock_analysis::read::merge_deep(&deep, stage1).0,
                    // No stage 1: no valuation numbers of the deep document (one producer).
                    None => stock_analysis::read::deep_alone(&deep),
                };
                (Ok(merged), Some(cutoff_ns))
            }
            Err(why) => (
                Err(cause(
                    "DEEP_ANALYSIS_UNREADABLE",
                    format!("저장 분석을 읽지 못함 — {why}"),
                )),
                None,
            ),
        },
        (Ok(None), Some(stage1)) => (Ok(stage1), None),
        (Ok(None), None) => (
            Err(cause(
                "DEEP_ANALYSIS_MISSING",
                "이 종목의 저장 분석(종목분석)이 아직 없음 — 종목분석 요청이 먼저",
            )),
            None,
        ),
        (Err(e), _) => (
            Err(cause(
                "DEEP_ANALYSIS_UNREADABLE",
                format!("분석 lake 를 읽지 못함 — {e}"),
            )),
            None,
        ),
    };
    (doc, cutoff, periods, snapshot, assembly)
}

fn pick_sector_index(root: &Path, market: MarketId, key: Option<&str>) -> Result<String, Cause> {
    let Some(key) = key else {
        return Err(cause(
            "SECTOR_UNMAPPED",
            "이 종목의 업종 분류가 기준 정보에 없음",
        ));
    };
    let bytes = std::fs::read(root.join(REGIME_BASIS_FILE)).map_err(|e| {
        cause(
            "SECTOR_BASIS_UNREADABLE",
            format!("{REGIME_BASIS_FILE} — {e}"),
        )
    })?;
    let table = RegimeBasisTable::parse(&bytes).map_err(|e| {
        cause(
            "SECTOR_BASIS_UNREADABLE",
            format!("{REGIME_BASIS_FILE} — {e}"),
        )
    })?;
    match table.sector_index_of(market, key) {
        SectorIndexPick::Index(index) => Ok(index),
        SectorIndexPick::NotDeclared => Err(cause(
            "SECTOR_BASIS_NOT_DECLARED",
            "이 시장의 업종 → 지수 표가 없음",
        )),
        SectorIndexPick::NotApproved => Err(cause(
            "SECTOR_BASIS_NOT_APPROVED",
            "업종 → 지수 표가 아직 승인되지 않음",
        )),
        SectorIndexPick::Unnamed(key) => Err(cause(
            "SECTOR_BASIS_UNNAMED",
            format!("업종 {key} 에 지정된 지수가 없음"),
        )),
    }
}

/// The views of `wanted` and `symbol`'s raw closes by session.
type SeriesRead = (BTreeMap<String, ViewSeries>, BTreeMap<NaiveDate, f64>);

fn read_series(
    canonical: &Path,
    market: MarketId,
    wanted: HashSet<String>,
    as_of_ns: i64,
    symbol: &str,
) -> Result<SeriesRead, Cause> {
    let end = date_of_ns(as_of_ns);
    let start = end - Duration::days(HISTORY_DAYS);
    // Only the wanted lanes go through the session rule and the panel builder: the same bars,
    // sources, coverage and generations as the whole-market `read_daily_panel` (the report reads
    // none of its market-wide counts). 2026-10-20: the whole-market read of a US instrument took
    // 9 s; verifying and decoding a month and keeping its rows takes 10–17 ms of each month's
    // 70–290 ms.
    let read = read_daily_lanes(canonical, market, start, end, &wanted, Some(as_of_ns))
        .map_err(|e| cause("BARS_UNREADABLE", format!("일봉 lake 를 읽지 못함 — {e}")))?;
    let raw_close: BTreeMap<NaiveDate, f64> = read
        .panel
        .bars
        .get(symbol)
        .into_iter()
        .flatten()
        .map(|bar| {
            let close = bar.close as f64 / 10f64.powi(i32::from(bar.price_scale));
            (bar.day, close)
        })
        .filter(|(_, close)| close.is_finite() && *close > 0.0)
        .collect();
    let (series, refused) = view_series(canonical, market, &read, as_of_ns).map_err(|e| {
        cause(
            "BARS_UNREADABLE",
            format!("수정주가 보기를 만들지 못함 — {e}"),
        )
    })?;
    if series.is_empty() {
        let why = refused.values().cloned().collect::<Vec<_>>().join("; ");
        return Err(cause("BARS_MISSING", format!("일봉이 없음 {why}")));
    }
    Ok((series, raw_close))
}

/// `symbol`'s listed shares by as-of date over the bars' window, as known at `as_of_ns`: every
/// `instrument_reference` month partition of the window, only this instrument's rows decoded
/// (`stock_lake::read_partition_where`), per date the latest-taken row stating `listed_shares`.
/// A month never committed is skipped and counted; a partition with quarantined files refuses
/// (a partial history read as whole would be a false fact).
fn read_shares(
    lake: &Path,
    market: &str,
    symbol: &str,
    as_of_ns: i64,
) -> Result<Vec<(NaiveDate, f64)>, Cause> {
    let today = date_of_ns(as_of_ns);
    let mut month = (today - Duration::days(HISTORY_DAYS))
        .with_day(1)
        .ok_or_else(|| cause("SHARES_HISTORY_UNREADABLE", "기간의 첫 달을 셀 수 없음"))?;
    let mut by_day: BTreeMap<NaiveDate, (i64, f64)> = BTreeMap::new();
    let (mut read, mut absent) = (0usize, 0usize);
    while month <= today {
        let partition = format!("market={market}/period={}", month.format("%Y-%m"));
        let only = StringEq {
            column: "instrument_id",
            value: symbol,
        };
        match read_partition_where(
            lake,
            INSTRUMENT_REFERENCE_DATASET,
            &partition,
            Verify::Sha256,
            only,
        ) {
            Ok(outcome) if !outcome.quarantined.is_empty() => {
                return Err(cause(
                    "SHARES_HISTORY_QUARANTINED",
                    format!(
                        "{partition} 세대 {} 에 격리 파일 {}개 — 일부만 읽은 이력은 쓰지 않음",
                        outcome.generation,
                        outcome.quarantined.len()
                    ),
                ));
            }
            Ok(outcome) => {
                read += 1;
                for batch in &outcome.batches {
                    let rows = reference_rows(batch).map_err(|e| {
                        cause("SHARES_HISTORY_UNREADABLE", format!("{partition}: {e}"))
                    })?;
                    for row in rows {
                        if row.available_at_ns.unwrap_or(row.ingested_at_ns) > as_of_ns {
                            continue;
                        }
                        let Some(shares) = row
                            .number("listed_shares")
                            .filter(|v| v.is_finite() && *v > 0.0)
                        else {
                            continue;
                        };
                        let Some(day) =
                            NaiveDate::from_num_days_from_ce_opt(row.as_of_date + 719_163)
                        else {
                            continue;
                        };
                        if by_day
                            .get(&day)
                            .is_none_or(|(taken, _)| row.ingested_at_ns > *taken)
                        {
                            by_day.insert(day, (row.ingested_at_ns, shares));
                        }
                    }
                }
            }
            Err(LakeError::NotCommitted { .. }) => absent += 1,
            Err(e) => {
                return Err(cause(
                    "SHARES_HISTORY_UNREADABLE",
                    format!("{partition}: {e}"),
                ));
            }
        }
        month = match month.checked_add_months(chrono::Months::new(1)) {
            Some(next) => next,
            None => break,
        };
    }
    if by_day.is_empty() {
        return Err(cause(
            "SHARES_HISTORY_MISSING",
            format!(
                "기준 정보에 이 종목의 상장주식수 이력이 없음 (월 파티션 {read}개 읽음, {absent}개 없음)"
            ),
        ));
    }
    Ok(by_day
        .into_iter()
        .map(|(day, (_, shares))| (day, shares))
        .collect())
}

/// The instrument's `ownership.v1` rows, or why none.
fn read_ownership(lake: &Path, market: MarketId, symbol: &str) -> Result<Vec<OwnershipRow>, Cause> {
    match stock_analysis::ownership::read(lake, market.code(), symbol) {
        Err(e) => Err(cause(
            "OWNERSHIP_UNREADABLE",
            format!("ownership.v1 을 읽지 못함 — {e}"),
        )),
        Ok(Some(rows)) if !rows.is_empty() => Ok(rows),
        Ok(_) => Err(cause(
            "OWNERSHIP_NOT_FETCHED",
            "지분 공시 원장(ownership.v1)에 이 종목이 없음 — 러너 관심 종목(보유·열린 후보)과 분석·리포트 요청 종목만 받으며, 요청 뒤 다음 수집에서 채워짐",
        )),
    }
}

/// The KR instrument's `dilution.v1` rows, or why none.
fn read_dilution(lake: &Path, symbol: &str) -> Result<Vec<DilutionRow>, Cause> {
    match stock_analysis::dilution::read(lake, symbol) {
        Err(e) => Err(cause(
            "DILUTION_UNREADABLE",
            format!("dilution.v1 을 읽지 못함 — {e}"),
        )),
        Ok(Some(rows)) if !rows.is_empty() => Ok(rows),
        Ok(_) => Err(cause(
            "DILUTION_NOT_FETCHED",
            "희석 원장(dilution.v1)에 이 종목의 사채 행이 없음 — 러너 관심 종목과 분석·리포트 요청 종목만 받으며(요청 뒤 다음 수집에서 채워짐), 2015년 이후 사채 발행 결정이 없는 종목도 행이 없음",
        )),
    }
}

/// The instrument's `risk_factors.v1` rows, or why none.
fn read_risk_factors(lake: &Path, market: MarketId, symbol: &str) -> Result<Vec<RiskRow>, Cause> {
    match stock_analysis::risk_factors::read(lake, market.code(), symbol) {
        Err(e) => Err(cause(
            "RISK_FACTORS_UNREADABLE",
            format!("risk_factors.v1 을 읽지 못함 — {e}"),
        )),
        Ok(Some(rows)) if !rows.is_empty() => Ok(rows),
        Ok(_) => Err(cause(
            "RISK_FACTORS_NOT_FETCHED",
            match market {
                MarketId::Kr => {
                    "위험 요인 원장(risk_factors.v1)에 이 종목이 없음 — 러너 관심 종목과 분석·리포트 요청 종목만 받으며(요청 뒤 다음 수집에서 채워짐), 1년 안 증권신고서도 1년 3개월 안 사업보고서도 없는 종목은 행이 없음"
                }
                MarketId::Us => {
                    "위험 요인 원장(risk_factors.v1)에 이 종목이 없음 — 러너 관심 종목과 분석·리포트 요청 종목만 받으며(요청 뒤 다음 수집에서 채워짐), 550일 안 10-K 가 없는 종목(20-F·40-F 제출사 포함)은 행이 없음"
                }
            },
        )),
    }
}

/// The `kr_status` feature ids of [`Foreign`].
const FOREIGN_FEATURES: [&str; 2] = ["kr_status__hts_frgn_ehrt", "kr_status__frgn_hldn_qty"];

/// [`Foreign`] of `symbol` (its permanent id in the KR symbol master at `as_of_ns`): of the
/// `kr_status` observations knowable then (this UTC month's partition, else the last one's), the
/// latest one stating either field — both fields of that one instant.
fn read_foreign(root: &Path, symbol: &str, as_of_ns: i64) -> Result<Foreign, Cause> {
    let master = stock_symbol::arrow_io::load_committed_cached(&canonical_lake(root), MarketId::Kr)
        .map_err(|e| cause("SYMBOL_MASTER_UNREADABLE", format!("KR 심볼 마스터 — {e}")))?;
    let Some(id) = master
        .resolve(&ResolveQuery::any_venue(
            crate::composition::runner_inputs::SYMBOL_PROVIDER,
            symbol,
            as_of_ns,
        ))
        .instrument()
        .map(|id| id.as_str().to_owned())
    else {
        return Err(cause(
            "SYMBOL_UNRESOLVED",
            format!("KR 심볼 마스터에 이 시각의 {symbol} 행 없음"),
        ));
    };
    let features = root.join("data").join("lake").join("features");
    let today = date_of_ns(as_of_ns);
    for back in 0..2 {
        let month = today
            .with_day(1)
            .and_then(|d| d.checked_sub_months(chrono::Months::new(back)))
            .map(|d| d.format("%Y-%m").to_string())
            .unwrap_or_default();
        let partition =
            stock_domain::lake::instrument_features_segment(MarketId::Kr, "kr_status", &month);
        let only = StringEq {
            column: "instrument_id",
            value: &id,
        };
        let outcome = match read_partition_where(
            &features,
            stock_domain::lake::FEATURES_DATASET,
            &partition,
            Verify::Sha256,
            only,
        ) {
            Ok(outcome) if !outcome.quarantined.is_empty() => {
                return Err(cause(
                    "FOREIGN_QUARANTINED",
                    format!(
                        "features {partition} 세대 {} 에 격리 파일 {}개 — 최신 관측이 빠졌을 수 있어 쓰지 않음",
                        outcome.generation,
                        outcome.quarantined.len()
                    ),
                ));
            }
            Ok(outcome) => outcome,
            Err(LakeError::NotCommitted { .. }) => continue,
            Err(e) => {
                return Err(cause(
                    "FOREIGN_UNREADABLE",
                    format!("features {partition}: {e}"),
                ));
            }
        };
        let rows = stock_domain::feature_rows::feature_rows(&outcome.batches)
            .map_err(|e| cause("FOREIGN_UNREADABLE", format!("features {partition}: {e}")))?;
        let mut latest: Option<(i64, i64)> = None;
        for row in &rows {
            if FOREIGN_FEATURES.contains(&row.feature_id)
                && row.value.is_some()
                && row.available_at_ns <= as_of_ns
                && latest.is_none_or(|(ts, _)| row.ts_ns > ts)
            {
                latest = Some((row.ts_ns, row.available_at_ns));
            }
        }
        let Some((ts, _)) = latest else {
            continue;
        };
        let at = |feature: &str| {
            rows.iter().find(|row| {
                row.feature_id == feature && row.ts_ns == ts && row.available_at_ns <= as_of_ns
            })
        };
        let (exhaustion, held) = (at(FOREIGN_FEATURES[0]), at(FOREIGN_FEATURES[1]));
        let Some(day) = stock_analysis::time::market_tz("KR")
            .ok()
            .and_then(|tz| stock_analysis::time::session_date(tz, ts))
        else {
            continue;
        };
        return Ok(Foreign {
            exhaustion_pct: exhaustion.and_then(|row| row.value),
            held_shares: held.and_then(|row| row.value),
            day,
            available_ns: [exhaustion, held]
                .into_iter()
                .flatten()
                .map(|row| row.available_at_ns)
                .max()
                .unwrap_or(as_of_ns),
        });
    }
    Err(cause(
        "FOREIGN_NOT_OBSERVED",
        "외국인 소진율·보유 주식 수 관측 없음 — kr_status 일과(20:10 KST)가 두 칸을 싣기 시작한 뒤부터 (이번 달·지난달)",
    ))
}

/// The risk-free series' last value as of `as_of_ns` (`features.v1` market scope, the
/// configured feature id).
fn read_risk_free(root: &Path, market: MarketId, as_of_ns: i64) -> Result<(f64, i64, i64), Cause> {
    let config = super::super::config::ReportConfig::load(root)
        .map_err(|e| cause("RISK_FREE_MISSING", e))?;
    let source = config
        .valuation
        .risk_free
        .get(market.code())
        .ok_or_else(|| {
            cause(
                "RISK_FREE_MISSING",
                "설정에 이 시장의 무위험금리 계열이 없음",
            )
        })?;
    let features = root.join("data").join("lake").join("features");
    let mut best: Option<(f64, i64, i64)> = None;
    let today = date_of_ns(as_of_ns);
    for back in 0..3 {
        let month = today
            .with_day(1)
            .and_then(|d| d.checked_sub_months(chrono::Months::new(back)))
            .map(|d| d.format("%Y-%m").to_string())
            .unwrap_or_default();
        let partition = stock_domain::lake::market_features_segment(market, &month);
        let Ok(Some((_, batches))) = stock_analysis::ingest::read_committed(
            &features,
            stock_domain::lake::FEATURES_DATASET,
            &partition,
        ) else {
            continue;
        };
        let Ok(rows) = stock_domain::feature_rows::feature_rows(&batches) else {
            continue;
        };
        for row in rows {
            if row.feature_id != source.feature || row.available_at_ns > as_of_ns {
                continue;
            }
            let Some(value) = row.value.filter(|v| v.is_finite() && *v > 0.0) else {
                continue;
            };
            if best.is_none_or(|(_, ts, _)| row.ts_ns > ts) {
                best = Some((value, row.ts_ns, row.available_at_ns));
            }
        }
        if best.is_some() {
            break;
        }
    }
    best.ok_or_else(|| {
        cause(
            "RISK_FREE_MISSING",
            format!(
                "{} 값이 아직 lake 에 없음 ({})",
                source.feature, source.source
            ),
        )
    })
}

fn number(doc: &Map<String, Value>, path: &[&str]) -> Option<f64> {
    let mut at = doc.get(path[0])?;
    for key in &path[1..] {
        at = at.get(*key)?;
    }
    at.as_f64().filter(|v| v.is_finite())
}

fn text<'a>(doc: &'a Map<String, Value>, path: &[&str]) -> Option<&'a str> {
    let mut at = doc.get(path[0])?;
    for key in &path[1..] {
        at = at.get(*key)?;
    }
    at.as_str()
}

/// The same-sector instruments' current PER, PBR and market cap from stage 1, nearest market
/// cap first.
fn read_peers(
    lake: &Path,
    market: &str,
    symbol: &str,
    key: &str,
    snapshot: &stock_analysis::read::Snapshot,
    as_of_ns: i64,
) -> Result<Vec<Peer>, Cause> {
    let today = date_of_ns(as_of_ns);
    let months: Vec<String> = [1u32, 0]
        .iter()
        .filter_map(|back| {
            today
                .with_day(1)?
                .checked_sub_months(chrono::Months::new(*back))
                .map(|d| d.format("%Y-%m").to_string())
        })
        .collect();
    let rows: Vec<ReferenceRow> = stock_analysis::compute::read_references(lake, market, &months)
        .map_err(|e| cause("PEER_REFERENCE_UNREADABLE", e.to_string()))?;
    let field = if market == "KR" {
        "sector_code"
    } else {
        "sector"
    };
    let mut latest: BTreeMap<&str, &ReferenceRow> = BTreeMap::new();
    for row in rows
        .iter()
        .filter(|r| r.available_at_ns.unwrap_or(r.ingested_at_ns) <= as_of_ns)
    {
        if latest
            .get(row.instrument_id.as_str())
            .is_none_or(|held| row.as_of_date > held.as_of_date)
        {
            latest.insert(row.instrument_id.as_str(), row);
        }
    }
    let own_cap = latest.get(symbol).and_then(|r| r.number("market_cap"));
    let distance_of = |cap: Option<f64>| match (own_cap, cap) {
        (Some(own), Some(cap)) if own > 0.0 && cap > 0.0 => (cap / own).ln().abs(),
        _ => f64::MAX,
    };
    // The same-sector instruments nearest by market cap first (ties in id order), each one's
    // stage-1 document built until PEERS_MAX are kept: the same peers as building every one's
    // document, then sorting and cutting (until 2026-11-04 every one of a sector's tens to
    // hundreds was built — each now reads its period rows from the lake, `Snapshot::periods_of`).
    let mut sector: Vec<(&str, &ReferenceRow)> = latest
        .iter()
        .filter(|(id, row)| **id != symbol && row.text(field) == Some(key))
        .map(|(id, row)| (*id, *row))
        .collect();
    sector.sort_by(|a, b| {
        distance_of(a.1.number("market_cap")).total_cmp(&distance_of(b.1.number("market_cap")))
    });
    let mut peers: Vec<Peer> = Vec::new();
    for (id, row) in sector {
        if peers.len() >= PEERS_MAX {
            break;
        }
        let Ok(Some(doc)) = snapshot.document(id) else {
            continue;
        };
        let market_cap = row.number("market_cap");
        let [revenue, operating, net_income, equity, revenue_yoy] =
            latest_annual(&doc).unwrap_or([None; 5]);
        let ratio = |num: Option<f64>, den: Option<f64>| match (num, den) {
            (Some(n), Some(d)) if d > 0.0 => Some(n / d),
            _ => None,
        };
        peers.push(Peer {
            symbol: id.to_owned(),
            name: text(&doc, &["identity", "name"]).unwrap_or(id).to_owned(),
            per: number(&doc, &["valuation", "per"]),
            pbr: number(&doc, &["valuation", "pbr"]),
            market_cap,
            psr: ratio(market_cap, revenue),
            roe: ratio(net_income, equity).map(|v| v * 100.0),
            operating_margin: ratio(operating, revenue).map(|v| v * 100.0),
            revenue_yoy,
        });
    }
    if peers.is_empty() {
        return Err(cause(
            "PEER_FINANCIALS_MISSING",
            format!("같은 업종({key})의 1단 분석 종목이 없음"),
        ));
    }
    Ok(peers)
}

fn read_dividends(
    canonical: &Path,
    market: MarketId,
    symbol: &str,
    as_of_ns: i64,
) -> Result<Dividends, Cause> {
    let basis = match market {
        MarketId::Kr => DividendDate::Record,
        MarketId::Us => DividendDate::Ex,
    };
    let ledger = stock_analysis::price_basis::load_ledger(canonical, market).map_err(|e| {
        cause(
            "DIVIDENDS_UNREADABLE",
            format!("기업행동 원장을 읽지 못함 — {e}"),
        )
    })?;
    let mut out = Dividends {
        basis,
        events: Vec::new(),
        left_out: BTreeMap::new(),
    };
    let Some((_, rows)) = ledger.for_ticker(symbol, as_of_ns) else {
        return Ok(out);
    };
    let as_of = stock_analysis::price_basis::as_of(market, as_of_ns);
    // No exchange calendar: each market's events are read by the date they are grouped on (KR
    // record date, US ex-date), so no KR ex-date has to be placed.
    let read =
        stock_data::adjust::dividend_events(rows, market, &as_of, &|_: NaiveDate| None::<bool>);
    if read.without_key_date > 0 {
        out.left_out
            .insert("KEY_DATE_NOT_STATED", read.without_key_date);
    }
    for event in read.events {
        let key = match basis {
            DividendDate::Record => event.record_date,
            DividendDate::Ex => event.ex_date,
        };
        let (Some(day), Some(cash)) = (key, event.cash.as_ref()) else {
            let code = if matches!(
                event.agreement,
                stock_data::adjust::Agreement::Conflicted { .. }
            ) {
                "SOURCES_CONFLICT"
            } else if key.is_none() {
                "KEY_DATE_NOT_STATED"
            } else {
                "AMOUNT_NOT_STATED"
            };
            *out.left_out.entry(code).or_default() += 1;
            continue;
        };
        let Some(date) = stock_data::adjust::dividends::date_of(day) else {
            *out.left_out.entry("DATE_OUT_OF_RANGE").or_default() += 1;
            continue;
        };
        out.events.push(Dividend {
            date,
            cash: cash.raw as f64 / 10f64.powi(i32::from(cash.scale)),
            currency: cash.currency.clone(),
        });
    }
    out.events.sort_by_key(|event| event.date);
    Ok(out)
}

/// The filings in the stored analysis filed after `after_ns` (the report's refresh reasons).
pub fn filings_after(root: &Path, market: &str, symbol: &str, after_ns: i64) -> Vec<Value> {
    let lake = analysis_lake(root);
    let Ok(Some(row)) = stock_analysis::deep::get(&lake, market, symbol, None) else {
        return Vec::new();
    };
    let Ok(doc) = stock_analysis::deep::parse(&row.document) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for filing in doc
        .get("disclosures")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let filed = filing.get("filed_at").and_then(Value::as_str).unwrap_or("");
        let filed_ns = filed_instant_ns(filed);
        if filed_ns.is_some_and(|ns| ns > after_ns) {
            let title = filing.get("title").and_then(Value::as_str).unwrap_or("");
            let kind = if ["실적", "잠정", "10-Q", "10-K", "earnings", "Results"]
                .iter()
                .any(|w| title.contains(w))
            {
                "EARNINGS"
            } else {
                "DISCLOSURE"
            };
            out.push(json!({
                "kind": kind,
                "id": filing.get("receipt_no").cloned().unwrap_or(Value::Null),
                "title": title,
                "available_at": filed,
            }));
        }
    }
    out
}

/// A filing instant: RFC 3339, or a bare date (`2026-10-13`) read as the day after (conservative).
pub fn filed_instant_ns(text: &str) -> Option<i64> {
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(text) {
        return t.timestamp_nanos_opt();
    }
    let date = NaiveDate::parse_from_str(text.get(..10)?, "%Y-%m-%d").ok()?;
    Some(day_after_ns(date.num_days_from_ce() - 719_163))
}

#[cfg(test)]
mod tests {
    use super::{AI_FACTS_ASSEMBLE_TIMEOUT, AssembleBudget, Assembly, is_preliminary_results};

    fn temp_root(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root =
            std::env::temp_dir().join(format!("sh-bundle-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&root).expect("root");
        root
    }

    const AS_OF: i64 = 1_793_700_000_123_456_789;

    /// L-7: a US name the lake stores no deep document of — the AI's read assembles one from the
    /// lakes at the instant (the producer's own sections, here each saying why it is empty: no
    /// lake at all); the plain read does not and says the document is missing; KR never.
    #[test]
    fn the_ai_read_assembles_a_us_document_the_lake_does_not_store() {
        let root = temp_root("assemble");
        let lake = super::analysis_lake(&root);
        let budget = AssembleBudget::run();
        let (own, cutoff, _, _, assembly) = super::read_document(&lake, "US", "VFC", false, None);
        assert_eq!(own.expect_err("no document").code, "DEEP_ANALYSIS_MISSING");
        assert_eq!(cutoff, None);
        assert_eq!(assembly, Assembly::NotAsked);
        let (assembled, cutoff, _, _, assembly) =
            super::read_document(&lake, "US", "VFC", false, Some((&root, AS_OF, &budget)));
        let doc = assembled.expect("assembled from the lakes");
        assert!(
            doc.contains_key("short_interest") && doc.contains_key("disclosures"),
            "{:?}",
            doc.keys().collect::<Vec<_>>()
        );
        assert_eq!(cutoff, Some(AS_OF - AS_OF.rem_euclid(1_000)));
        assert!(
            matches!(assembly, Assembly::Assembled { .. }),
            "{assembly:?}"
        );
        assert!(assembly.missing().is_none());
        // What the name did not use went back to the run.
        let spent = assembly.ms().expect("ms");
        assert_eq!(budget.left_ms(), AssembleBudget::RUN_MS - spent);
        let (kr, _, _, _, assembly) =
            super::read_document(&lake, "KR", "005930", false, Some((&root, AS_OF, &budget)));
        assert_eq!(
            kr.expect_err("KR assembles nothing").code,
            "DEEP_ANALYSIS_MISSING"
        );
        assert_eq!(assembly, Assembly::NotAsked);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Lead 11-03: a name over its share stops at the deadline and reads as with no document, the
    /// reason stated — and the bundle is still built.
    #[test]
    fn a_name_over_its_share_reads_without_the_document_and_the_bundle_is_built() {
        let root = temp_root("over");
        let lake = super::analysis_lake(&root);
        // A share of nothing: the deadline has passed before the first section.
        let budget = AssembleBudget::new(0, 60_000);
        let (doc, cutoff, _, _, assembly) =
            super::read_document(&lake, "US", "VFC", false, Some((&root, AS_OF, &budget)));
        assert_eq!(doc.expect_err("no document").code, "DEEP_ANALYSIS_MISSING");
        assert_eq!(cutoff, None);
        assert!(
            matches!(assembly, Assembly::TimedOut { .. }),
            "{assembly:?}"
        );
        let (code, why) = assembly.missing().expect("why");
        assert_eq!(code, AI_FACTS_ASSEMBLE_TIMEOUT);
        assert!(why.contains("예산"), "{why}");
        let budget = AssembleBudget::new(0, 60_000);
        let (bundle, assembly) = crate::report::bundle::build_assembling(
            &root,
            "US",
            "VFC",
            AS_OF / 1_000,
            None,
            &budget,
        )
        .expect("the bundle is built");
        assert!(
            matches!(assembly, Assembly::TimedOut { .. }),
            "{assembly:?}"
        );
        assert!(!bundle.inputs.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// O-19: the AI's read (assembling) takes the stage-1 snapshot from the process-wide cache as
    /// the desk's read does; the plain read decodes its own.
    #[test]
    fn the_ai_read_shares_the_stage1_snapshot() {
        let budget = AssembleBudget::run();
        assert!(super::DocMode::Assembling(&budget).shares_snapshot());
        assert!(super::DocMode::Shared.shares_snapshot());
        assert!(!super::DocMode::Own.shares_snapshot());
    }

    /// The run's total: a name reserves its share, gives back what it did not use, and once the
    /// total is spent the names after it skip assembling.
    #[test]
    fn a_spent_run_budget_skips_the_remaining_names() {
        let budget = AssembleBudget::new(3_000, 5_000);
        assert_eq!(budget.reserve(), Some(3_000));
        assert_eq!(budget.reserve(), Some(2_000));
        assert_eq!(budget.reserve(), None);
        budget.give_back(2_500);
        assert_eq!(budget.left_ms(), 2_500);
        assert_eq!(budget.reserve(), Some(2_500));
        let root = temp_root("spent");
        let lake = super::analysis_lake(&root);
        let spent = AssembleBudget::new(3_000, 0);
        for symbol in ["VFC", "CLOV"] {
            let (doc, _, _, _, assembly) =
                super::read_document(&lake, "US", symbol, false, Some((&root, AS_OF, &spent)));
            assert!(doc.is_err());
            assert_eq!(assembly, Assembly::BudgetSpent);
            assert_eq!(
                assembly.missing().map(|(code, _)| code),
                Some(AI_FACTS_ASSEMBLE_TIMEOUT)
            );
            assert_eq!(assembly.ms(), None);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The preliminary-results filings, a correction included; not another results filing.
    #[test]
    fn preliminary_results_are_known_by_their_name() {
        assert!(is_preliminary_results("영업(잠정)실적(공정공시)"));
        assert!(is_preliminary_results(
            "연결재무제표기준영업(잠정)실적(공정공시)"
        ));
        assert!(is_preliminary_results(
            "[기재정정]연결재무제표기준영업(잠정)실적(공정공시)"
        ));
        assert!(!is_preliminary_results(
            "매출액또는손익구조30%(대규모법인은15%)이상변동"
        ));
        assert!(!is_preliminary_results("기업설명회(IR)개최(안내공시)"));
    }
}
