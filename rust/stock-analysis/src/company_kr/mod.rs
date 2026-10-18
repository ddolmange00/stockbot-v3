//! `stock-analysis company-kr` — the KR company analysis document (`company_analysis.v1`)
//! assembled from the lakes (lead 6e 2026-10-15, KR contract map
//! `docs/research/2026-10-15-company-analysis-v1-contract-map-kr.md`; lead decisions 2026-10-18)
//! instead of the Python producer (`stockbot/markets/kr/analysis/produce_kr_company_analysis.py`
//! and most of `dart_analysis_loaders.py`, deleted with the switch), which called DART, KIS and
//! Naver on every analysis.
//!
//! * One document = the Python contract (`stockbot/shared/contracts/company_analysis.py`), the
//!   same shapes as [`crate::company_us`] (whose [`Evidence`], [`Draft`], [`Request`] and price
//!   kernels it shares): the KR evidence has the first fourteen sections ([`SECTIONS`] — the
//!   Python's KR producer gave no institutional, earnings-calendar or US-research loader, so
//!   those sections are absent and their payload keys null), `missing_capabilities` counts
//!   `market_cap_krw` (`build_company_analysis.py:386`).
//! * Every source is read as of the cutoff (`available_at ≤ cutoff`); the cutoff's calendar day
//!   is Seoul's ([`kst_day`]).
//! * A batch reads its shared inputs once ([`prepare`]: the D1 view of every ticker, its class
//!   shares and the KOSPI lane, the reference rows, the period rows, the listing history, the
//!   KR calendar, the KOSDAQ closes, the investor flows, the DS005 decisions, the stored news days,
//!   the DART filings lists).
//! * Every one of the fourteen sections is assembled (T4.1-KR, 2026-10-18): `disclosures`
//!   ([`disclosures`]: the DART list, the kept originals, the structured risk) and `news`
//!   ([`news`]: the headline tone counts, no article text) last.
//! * A class share (우선주) reads its issuer's filings and statements ([`issuer`]); without a
//!   link or a corp code the document is not assembled (the Python's
//!   `PreferredShareNotAnalyzed`).
//! * A section a later assembler change leaves unfilled is UNSUPPORTED with [`NOT_ASSEMBLED`];
//!   [`write`] refuses such a document unless asked for a partial one (no half-empty document
//!   replaces a stored one — the analysis job fails with the names instead).

pub mod business;
pub mod calendar;
pub mod consensus;
pub mod credit;
pub mod dart_metrics;
pub mod disclosures;
pub mod flow;
pub mod fundamentals;
pub mod governance;
pub mod identity;
pub mod issuer;
pub mod lake;
pub mod news;
pub mod price;
pub mod short;

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use chrono_tz::Asia::Seoul;

use crate::company_us::price::DailyBook;
pub use crate::company_us::{
    Assembled, Draft, EVIDENCE_SCHEMA, Evidence, Fail, Health, Loaded, NOT_ASSEMBLED, Outcome,
    Request, SCHEMA, Written, compact_sorted, revision, settle,
};
use crate::error::{Result, invalid};
use crate::py_compat::{Dumps, PyDict, PyValue};
use crate::staging::{PeriodRow, ReferenceRow};
use crate::time::{date_label, date32};

/// This assembler's revision; the document's `revision` = `company_analysis:<this>`.
pub const GENERATOR_REVISION: &str = "stock_analysis.company_kr.v1";
/// The writer recorded on the stored rows (`producer:<this>`).
pub const WRITER: &str = "stock_analysis_company_kr";
/// The market.
pub const MARKET: &str = "KR";
/// The `company-kr --json` receipt's schema ([`crate::analysis_receipt`]).
pub const RECEIPT_SCHEMA: &str = "company_kr_receipt.v2";

/// The KR evidence sections, in the document's order (GEN:549-567 without the three US loaders).
pub const SECTIONS: [&str; 14] = [
    "identity",
    "business",
    "fundamentals",
    "disclosures",
    "price_bars",
    "news",
    "ownership",
    "short",
    "consensus",
    "investor_flow",
    "short_flow",
    "derived_metrics",
    "governance",
    "credit_balance",
];

/// The lakes and state roots the assembler reads.
#[derive(Clone, Copy, Debug)]
pub struct Lakes<'a> {
    /// `<data>/lake/canonical` (bars, the symbol master, `investor_flows`, `credit_balance`,
    /// `events`).
    pub canonical: &'a Path,
    /// `<data>/lake/analysis` (the analysis datasets; the document store).
    pub analysis: &'a Path,
    /// `<data>/lake/features` (`kr_ssts`, `kr_loan`, `kr_status`).
    pub features: &'a Path,
    /// `<data>/state` (the listing history, the KOSDAQ closes, the short-balance ledger).
    pub state: &'a Path,
    /// `<data>/observe` (the desk store's XKRX table).
    pub observe: &'a Path,
}

/// The cutoff's Seoul calendar day (`Date32`).
pub fn kst_day(request: &Request) -> i32 {
    crate::time::session_date(Seoul, request.cutoff_ns).map_or(i32::MIN, date32)
}

/// The cutoff's Seoul day, `YYYY-MM-DD`.
pub fn kst_date(request: &Request) -> String {
    date_label(kst_day(request))
}

// ── the batch ───────────────────────────────────────────────────────────────────────────────

/// What every document of a run reads once ([`prepare`]).
#[derive(Clone, Debug)]
pub struct Batch {
    /// The cutoff it was read at (µs-truncated).
    pub cutoff_ns: i64,
    /// The D1 view of the tickers, their class shares and the KOSPI lane.
    pub book: std::result::Result<DailyBook, Fail>,
    /// The KR calendar.
    pub calendar: calendar::KrCalendar,
    /// The KR reference rows of the cutoff's month, by instrument code.
    pub references: std::result::Result<HashMap<String, Vec<ReferenceRow>>, Fail>,
    /// The period rows of the filers, by code.
    pub periods: std::result::Result<HashMap<String, Vec<PeriodRow>>, Fail>,
    /// The KOSDAQ closes by session (`state/kosdaq_index_history.json`), up to the cutoff's day.
    pub kosdaq: BTreeMap<i32, f64>,
    /// The day's class-share links, or why there are none.
    pub links: std::result::Result<issuer::Links, String>,
    /// The market-cap rank population ([`price::peers`]).
    pub peers: price::Peers,
    /// The `investor_flows` window of every ticker of the batch over the union of their sessions
    /// ([`flow::window_sessions`]), or why it could not be read.
    pub flows: std::result::Result<stock_lake::investor_flows::FlowWindow, String>,
    /// The filers' symbol-master ids by code (the DS005 events' key).
    pub filer_ids: HashMap<String, String>,
    /// The filers' DS005 decisions of the governance window by master id, or why they could not
    /// be read ([`governance::read_decisions`]).
    pub decisions: std::result::Result<HashMap<String, Vec<governance::Decision>>, String>,
    /// The filers' insider and 5 % rows by corp code ([`governance::read_histories`]).
    pub histories: HashMap<String, governance::Histories>,
    /// The tickers' kept KIS opinions ([`consensus::read_batch`]), or why the cache could not be
    /// read.
    pub opinions: std::result::Result<HashMap<String, consensus::Kept>, String>,
    /// The filers' stored `scrin_news` days by master id ([`news`]), or why they could not be read.
    pub news_counts: std::result::Result<crate::screen_sources::NewsCounts, String>,
    /// The filers' `dart_filings.v1` lists of the history window ([`disclosures::read_lists`]),
    /// or why they could not be read.
    pub dart: std::result::Result<disclosures::Lists, String>,
}

impl Batch {
    /// The corp code the reference rows state for `code` as of the cutoff.
    pub fn corp_code(&self, code: &str) -> Option<String> {
        identity::resolve(self.reference_rows(code), code, self.cutoff_ns).issuer_code
    }

    /// The reference rows of `code` (none when the rows could not be read).
    pub fn reference_rows(&self, code: &str) -> &[ReferenceRow] {
        self.references
            .as_ref()
            .ok()
            .and_then(|by| by.get(code))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// The filer of `symbol` ([`issuer::filer`]).
    ///
    /// # Errors
    ///
    /// Why the document is not assembled.
    pub fn filer(&self, symbol: &str) -> std::result::Result<issuer::Filer, String> {
        issuer::filer(
            symbol,
            &|code| self.corp_code(code),
            self.links.as_ref().ok(),
        )
    }
}

/// Reads a batch's shared inputs for `symbols` at `cutoff_ns` (module doc).
pub fn prepare(lakes: Lakes<'_>, symbols: &[String], cutoff_ns: i64) -> Batch {
    let cutoff_ns = cutoff_ns - cutoff_ns.rem_euclid(1_000);
    let symbols: Vec<String> = symbols
        .iter()
        .map(|s| crate::py_compat::py_strip(s).to_uppercase())
        .collect();
    let probe = Request::new("KR", cutoff_ns);
    let day = kst_day(&probe);
    let links = issuer::read(lakes.state, &date_label(day));
    let references = crate::compute::read_references(
        lakes.analysis,
        MARKET,
        &crate::compute::reference_months(day, day),
    )
    .map(|rows| {
        let mut by: HashMap<String, Vec<ReferenceRow>> = HashMap::new();
        for row in rows {
            by.entry(row.instrument_id.clone()).or_default().push(row);
        }
        by
    })
    .map_err(Fail::from);
    let peers = match &references {
        Ok(by) => price::peers(by.values().flatten(), cutoff_ns),
        Err(_) => price::Peers::default(),
    };
    let mut batch = Batch {
        cutoff_ns,
        book: Err(Fail::Unavailable("not read".to_string())),
        calendar: calendar::KrCalendar::default(),
        peers,
        flows: Err("not read".to_string()),
        filer_ids: HashMap::new(),
        decisions: Ok(HashMap::new()),
        histories: HashMap::new(),
        opinions: consensus::read_batch(lakes.analysis, &symbols)
            .map_err(|_| "provider_cache kis opinions 읽기 실패(LakeReadError)".to_string()),
        news_counts: crate::screen_sources::read_news_counts(
            lakes.features,
            crate::screen_inputs::Clock {
                as_of: day,
                cutoff_ns,
                now_ns: cutoff_ns,
            },
        )
        .map_err(|_| "features scrin_news 읽기 실패(LakeReadError)".to_string()),
        dart: Ok(disclosures::Lists::default()),
        references,
        periods: Ok(HashMap::new()),
        kosdaq: crate::compute::index_cache_closes(&lakes.state.join("kosdaq_index_history.json"))
            .into_iter()
            .filter(|(d, _)| *d <= day)
            .collect(),
        links,
    };
    // The filers' codes (statements) and the class shares of each common (the preferred spread).
    let mut filers: Vec<String> = Vec::new();
    let mut corps: Vec<String> = Vec::new();
    let mut lanes: Vec<String> = symbols.clone();
    for symbol in &symbols {
        if let Ok(filer) = batch.filer(symbol) {
            if !corps.contains(&filer.corp_code) {
                corps.push(filer.corp_code.clone());
            }
            if !filers.contains(&filer.code) {
                filers.push(filer.code);
            }
        }
        if let Ok(links) = &batch.links {
            for preferred in links.preferreds_of(symbol) {
                if !lanes.contains(&preferred) {
                    lanes.push(preferred);
                }
            }
        }
    }
    // The governance reads of the filers: their insider and 5 % answers (parsed at once, the
    // newest rows kept) and their DS005 decisions of the window, each source read once.
    batch.histories = governance::read_histories(lakes.analysis, &corps, cutoff_ns);
    // The filers' DART lists of the disclosures' history window, the months read once.
    let corp_set: std::collections::BTreeSet<String> = corps.iter().cloned().collect();
    batch.dart = disclosures::read_lists(lakes.analysis, &corp_set, day, cutoff_ns)
        .map_err(|e| format!("dart_filings.v1 읽기 실패(LakeReadError: {e})"));
    let mut master_failed = false;
    for code in &filers {
        match lake::instrument_id(lakes.canonical, code, cutoff_ns) {
            Ok(Some(id)) => {
                batch.filer_ids.insert(code.clone(), id);
            }
            Ok(None) => {}
            Err(_) => master_failed = true,
        }
    }
    batch.decisions = if master_failed {
        Err("KR 심볼 마스터를 읽지 못함 — events dart_ds005 를 연결할 수 없음".to_string())
    } else {
        let ids: std::collections::HashSet<String> = batch.filer_ids.values().cloned().collect();
        governance::read_decisions(
            lakes.canonical,
            &ids,
            cutoff_ns,
            day - governance::WINDOW_DAYS,
            day,
        )
        .map_err(|_| "events dart_ds005 읽기 실패(LakeReadError)".to_string())
    };
    let codes: Vec<&str> = filers.iter().map(String::as_str).collect();
    batch.periods = match crate::read::periods_for(lakes.analysis, MARKET, Some(codes.as_slice())) {
        Ok(Some((_, by))) => Ok(by),
        Ok(None) => Ok(HashMap::new()),
        Err(error) => Err(error.into()),
    };
    batch.book = crate::company_us::price::read_daily_book_in(
        lakes.canonical,
        stock_domain::market::MarketId::Kr,
        &price::KR_VENUE,
        &lanes,
        &[price::KOSPI],
        cutoff_ns,
        price::MAX_BARS,
    )
    .map_err(Fail::from);
    let witness = match &batch.book {
        Ok(book) => book.closes(price::KOSPI).into_keys().collect(),
        Err(_) => Default::default(),
    };
    batch.calendar = calendar::KrCalendar::new(calendar::read_desk_table(lakes.observe), witness);
    // One investor_flows read for the batch: every ticker, the union of their bar days of the
    // window's reach (a halted name's thirty sessions reach further back).
    if let Ok(book) = &batch.book {
        let sessions = flow::window_sessions(
            symbols
                .iter()
                .filter_map(|s| book.lanes.get(s))
                .filter_map(|lane| lane.as_ref().ok())
                .map(Vec::as_slice),
            day,
            flow::WINDOW_DAYS,
        );
        let tickers: Vec<&str> = symbols.iter().map(String::as_str).collect();
        batch.flows = stock_lake::investor_flows::read_window(
            lakes.canonical,
            Some(tickers.as_slice()),
            &sessions,
            cutoff_ns,
            stock_lake::investor_flows::FlowReadMode::Live,
        );
    } else {
        batch.flows = Err("lake D1 보기를 읽지 못해 완료 세션을 정할 수 없음".to_string());
    }
    batch
}

// ── the document ────────────────────────────────────────────────────────────────────────────

fn sha24(text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(text.as_bytes()))[..24].to_string()
}

fn opt(value: Option<PyValue>) -> PyValue {
    value.unwrap_or(PyValue::Null)
}

/// The finished KR document of `request` from `draft` ([`crate::company_us::finish`]'s rules
/// with the KR sections, market and cap field).
///
/// # Errors
///
/// The sections are not [`SECTIONS`] in order.
pub fn finish(request: &Request, draft: Draft) -> Result<Assembled> {
    let names: Vec<&str> = draft.sections.iter().map(|e| e.section).collect();
    if names != SECTIONS {
        return Err(invalid(format!(
            "company-kr: sections {names:?} are not the document's"
        )));
    }
    let sections: Vec<PyValue> = draft.sections.iter().map(Evidence::to_py).collect();
    let mut seed = PyDict::new();
    seed.set("symbol", request.symbol.as_str());
    seed.set("market", MARKET);
    seed.set("pit_cutoff", request.pit_cutoff.as_str());
    seed.set("sections", PyValue::List(sections.clone()));
    let evidence_set_id = format!("evidence_{}", sha24(&compact_sorted(&PyValue::Dict(seed))));
    let mut evidence = PyDict::new();
    evidence.set("schema_version", EVIDENCE_SCHEMA);
    evidence.set("evidence_set_id", evidence_set_id.as_str());
    evidence.set("symbol", request.symbol.as_str());
    evidence.set("market", MARKET);
    evidence.set("pit_cutoff", request.pit_cutoff.as_str());
    evidence.set("sections", PyValue::List(sections));

    // missing_capabilities (build_company_analysis.py:369-410), first-seen order.
    let mut missing: Vec<String> = Vec::new();
    let mut add = |name: &str| {
        if !missing.iter().any(|m| m == name) {
            missing.push(name.to_string());
        }
    };
    for item in &draft.sections {
        if matches!(
            item.health,
            Health::Broken | Health::Offline | Health::Stale | Health::Unsupported
        ) {
            add(item.section);
        }
    }
    if let Some(identity) = draft.identity.as_dict() {
        for name in ["sector", "industry", "market_cap_krw"] {
            if identity.get(name).is_none_or(|v| *v == PyValue::Null) {
                add(name);
            }
        }
    }
    if draft.supply_snapshot.is_none() {
        add("ownership");
    }
    if let Some(code) = &draft.piotroski_blank {
        add(code);
    }

    let revision_text = format!("company_analysis:{GENERATOR_REVISION}");
    let list = |items: &[PyValue]| PyValue::List(items.to_vec());
    let mut content = PyDict::new();
    content.set("revision", revision_text.as_str());
    content.set("pit_cutoff", request.pit_cutoff.as_str());
    content.set("evidence", PyValue::Dict(evidence));
    content.set("identity", draft.identity.clone());
    content.set("business_facts", list(&draft.business_facts));
    content.set("financial_periods", list(&draft.financial_periods));
    content.set("disclosures", list(&draft.disclosures));
    content.set("market_snapshot", opt(draft.market_snapshot.clone()));
    content.set("supply_snapshot", opt(draft.supply_snapshot.clone()));
    content.set("short_interest", opt(draft.short_interest.clone()));
    content.set("news", list(&draft.news));
    if let Some(activity) = &draft.news_activity {
        content.set("news_activity", activity.clone());
    }
    content.set("valuation", PyValue::Null);
    content.set("technicals", opt(draft.technicals.clone()));
    content.set("consensus", opt(draft.consensus.clone()));
    content.set("investor_flow", opt(draft.investor_flow.clone()));
    content.set("short_flow", opt(draft.short_flow.clone()));
    content.set("derived_metrics", opt(draft.derived_metrics.clone()));
    content.set("piotroski", opt(draft.piotroski.clone()));
    content.set("governance", opt(draft.governance.clone()));
    content.set("credit_balance", opt(draft.credit_balance.clone()));
    content.set("institutional_ownership", PyValue::Null);
    content.set("upcoming_earnings", PyValue::Null);
    content.set("us_research", PyValue::Null);
    content.set("missing_capabilities", PyValue::str_list(&missing));
    let analysis_id = format!(
        "analysis_{}",
        sha24(&compact_sorted(&PyValue::Dict(content.clone())))
    );
    let mut doc = PyDict::new();
    doc.set("schema_version", SCHEMA);
    doc.set("analysis_id", analysis_id.as_str());
    for (key, value) in content.entries() {
        doc.set(key.as_str(), value.clone());
    }
    let text = format!("{}\n", Dumps::WRITE_JSON.text(&PyValue::Dict(doc)));
    let not_assembled: Vec<String> = draft
        .sections
        .iter()
        .filter(|e| e.blank_reason.as_deref() == Some(NOT_ASSEMBLED))
        .map(|e| e.section.to_string())
        .collect();
    Ok(Assembled {
        symbol: request.symbol.clone(),
        analysis_id,
        text,
        health: draft
            .sections
            .iter()
            .map(|e| (e.section, e.health))
            .collect(),
        not_assembled,
        missing_capabilities: missing,
        charts: draft.charts,
        chart_latest: draft.chart_latest,
    })
}

/// A draft whose sections are all [`NOT_ASSEMBLED`] (tests and the golden build on it).
pub fn empty_draft(request: &Request) -> Draft {
    Draft {
        sections: SECTIONS
            .iter()
            .map(|s| Evidence::unsupported(s, NOT_ASSEMBLED))
            .collect(),
        identity: identity::fallback(request),
        business_facts: Vec::new(),
        financial_periods: Vec::new(),
        disclosures: Vec::new(),
        market_snapshot: None,
        supply_snapshot: None,
        short_interest: None,
        news: Vec::new(),
        news_activity: None,
        technicals: None,
        consensus: None,
        investor_flow: None,
        short_flow: None,
        derived_metrics: None,
        piotroski: None,
        piotroski_blank: Some(crate::piotroski::BLANK_NEEDS_TWO_ANNUAL.to_string()),
        governance: None,
        credit_balance: None,
        institutional_ownership: None,
        upcoming_earnings: None,
        us_research: None,
        charts: Vec::new(),
        chart_latest: None,
    }
}

/// Assembles `request`'s document from `lakes` and the batch `batch` (every section this
/// assembler fills; the others [`NOT_ASSEMBLED`]).
///
/// # Errors
///
/// The instrument has no filer (a class share without its issuer — module doc), the batch is of
/// another cutoff, or [`finish`]'s.
pub fn assemble_with(lakes: Lakes<'_>, request: &Request, batch: &Batch) -> Result<Assembled> {
    if batch.cutoff_ns != request.cutoff_ns {
        return Err(invalid(format!(
            "company-kr {}: the batch was read at another cutoff",
            request.symbol
        )));
    }
    let filer = batch
        .filer(&request.symbol)
        .map_err(|why| invalid(format!("company-kr {}: {why}", request.symbol)))?;
    let id = identity::load(lakes, request, batch, &filer);
    let funds = fundamentals::load(request, batch, &filer);
    let prices = price::load(lakes, request, batch, &id);
    let sessions = prices.sessions.clone();
    let flows = flow::load(request, &batch.flows, &sessions);
    let (short_flow_evidence, short_flow_payload) = settle(
        short::flow(lakes, request),
        "short_flow",
        short::FLOW_SOURCE,
    );
    let (short_evidence, short_payload) = short::interest_section(lakes, request);
    let (credit_evidence, credit_payload) = settle(
        credit::load(lakes, request, sessions.last().copied()),
        "credit_balance",
        credit::SOURCE,
    );
    let (consensus_evidence, consensus_payload) = settle(
        consensus::load(request, batch),
        "consensus",
        consensus::SOURCE,
    );
    let (governance_evidence, governance_payload) = settle(
        governance::load(request, &filer, batch),
        "governance",
        governance::SOURCE,
    );
    let (business_evidence, business_payload) = settle(
        business::load(lakes, request, &filer),
        "business",
        business::SOURCE,
    );
    let (news_evidence, news_activity) = settle(
        news::load(lakes, request, batch, &filer),
        "news",
        news::SOURCE,
    );
    // The disclosures read with the KIS sector of the identity (the Python's sector focus).
    let sector = id
        .payload
        .as_dict()
        .and_then(|d| d.get("sector"))
        .and_then(PyValue::as_str)
        .map(str::to_string);
    let (disclosures_evidence, disclosures_payload) = settle(
        disclosures::load(lakes, request, batch, &filer, sector.as_deref()),
        "disclosures",
        disclosures::SOURCE,
    );
    let draft = Draft {
        sections: vec![
            id.evidence,
            business_evidence,
            funds.evidence,
            disclosures_evidence,
            prices.price_evidence,
            news_evidence,
            flows.supply_evidence,
            short_evidence,
            consensus_evidence,
            flows.flow_evidence,
            short_flow_evidence,
            prices.derived_evidence,
            governance_evidence,
            credit_evidence,
        ],
        identity: id.payload,
        business_facts: business_payload
            .as_ref()
            .and_then(PyValue::as_list)
            .map(<[PyValue]>::to_vec)
            .unwrap_or_default(),
        financial_periods: funds.periods,
        disclosures: disclosures_payload
            .as_ref()
            .and_then(PyValue::as_list)
            .map(<[PyValue]>::to_vec)
            .unwrap_or_default(),
        market_snapshot: prices.market_snapshot,
        supply_snapshot: flows.supply_payload,
        short_interest: short_payload,
        news: Vec::new(),
        news_activity,
        technicals: prices.technicals,
        consensus: consensus_payload,
        investor_flow: flows.flow_payload,
        short_flow: short_flow_payload,
        derived_metrics: prices.derived_metrics,
        piotroski: funds.piotroski,
        piotroski_blank: funds.piotroski_blank,
        governance: governance_payload,
        credit_balance: credit_payload,
        institutional_ownership: None,
        upcoming_earnings: None,
        us_research: None,
        charts: prices.series,
        chart_latest: prices.latest,
    };
    finish(request, draft)
}

/// The latest pointer is not moved to a set of fewer than half the bars it names now
/// (`ChartSeriesStore._LATEST_DOWNGRADE_RATIO`, as [`crate::company_us::write`]).
const LATEST_DOWNGRADE_RATIO: i64 = 2;

/// Stores `assembled` in the analysis lake `analysis` ([`crate::company_us::write`]'s order and
/// rules, the KR writer and market).
///
/// # Errors
///
/// A chart set or the document refused; the lake refused a commit.
pub fn write(
    analysis: &Path,
    assembled: &Assembled,
    allow_partial: bool,
    now_ns: i64,
) -> Result<Written> {
    if !assembled.not_assembled.is_empty() && !allow_partial {
        return Ok(Written::Partial(assembled.not_assembled.clone()));
    }
    let mut rows = Vec::with_capacity(assembled.charts.len());
    for text in &assembled.charts {
        let row = crate::charts::series_row(
            text.clone(),
            format!("producer:{WRITER}"),
            None,
            None,
            now_ns,
        )
        .map_err(|why| {
            invalid(format!(
                "company-kr {}: a chart set was refused ({why})",
                assembled.symbol
            ))
        })?;
        rows.push(row);
    }
    let latest_row = assembled
        .chart_latest
        .as_ref()
        .and_then(|id| rows.iter().find(|r| &r.bar_set_id == id).cloned());
    if !rows.is_empty() {
        crate::charts::put_series(analysis, rows, now_ns)?;
    }
    if let Some(row) = latest_row {
        let held = crate::charts::latest(analysis)?.into_iter().find(|p| {
            (p.market.as_str(), p.symbol.as_str(), p.interval.as_str())
                == (
                    row.market.as_str(),
                    row.symbol.as_str(),
                    row.interval.as_str(),
                )
        });
        let downgrade = held.as_ref().is_some_and(|p| {
            p.bar_set_id != row.bar_set_id && row.bar_count * LATEST_DOWNGRADE_RATIO < p.bar_count
        });
        let moved = held.as_ref().is_none_or(|p| p.bar_set_id != row.bar_set_id);
        if moved && !downgrade {
            crate::charts::put_latest(
                analysis,
                vec![crate::charts::latest_of(&row, now_ns)],
                now_ns,
            )?;
        }
    }
    let report = crate::deep::put(
        analysis,
        MARKET,
        vec![assembled.text.clone()],
        WRITER,
        now_ns,
    )?;
    if let Some((_, why)) = report.refused.first() {
        return Err(invalid(format!(
            "company-kr {}: the store refused the document ({why})",
            assembled.symbol
        )));
    }
    Ok(if report.added > 0 {
        Written::Added
    } else {
        Written::Unchanged
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kr_document_has_fourteen_sections_and_the_krw_cap_rule() {
        let request = Request::new(" 005930 ", 1_791_000_000_123_456_789);
        let done = finish(&request, empty_draft(&request)).expect("finish");
        assert_eq!(done.not_assembled.len(), 14);
        let doc = crate::py_compat::loads(&done.text).expect("json");
        let doc = doc.as_dict().expect("dict");
        let sections = doc
            .get("evidence")
            .and_then(PyValue::as_dict)
            .and_then(|e| e.get("sections"))
            .and_then(PyValue::as_list)
            .expect("sections");
        assert_eq!(sections.len(), 14);
        assert_eq!(doc.get("us_research"), Some(&PyValue::Null));
        assert!(
            done.missing_capabilities
                .contains(&"market_cap_krw".to_string())
        );
        assert!(
            !done
                .missing_capabilities
                .contains(&"market_cap_usd".to_string())
        );
        let mut wrong = empty_draft(&request);
        wrong
            .sections
            .push(Evidence::unsupported("us_research", NOT_ASSEMBLED));
        assert!(finish(&request, wrong).is_err());
    }
}
