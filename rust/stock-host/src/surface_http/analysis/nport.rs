//! The N-PORT fund positioning read models (`docs/research/2026-10-15-nport-analysis-models.md`
//! §5, lead 6e 2026-10-15; the models are `stock_analysis::nport_models` and
//! `stock_analysis::nport_sector`, this file only resolves the request and serves them):
//!
//! | route | model |
//! |---|---|
//! | `GET /api/v1/instrument/fund-holders?market=US&symbol=[&limit=100]` | `ui.nport_stock_holders.v1` |
//! | `GET /api/v1/instrument/fund?market=US&symbol=[&top=25]` | `ui.nport_fund.v1` |
//! | `GET /api/v1/instrument/fund-overlap?market=US&a=&b=[&top=25]` | `ui.nport_fund_overlap.v1` |
//! | `GET /api/v1/atlas/fund-positioning?market=US` | `ui.nport_sector_flow.v1` |
//!
//! * As of the request's instant: every model reads only what was knowable then.
//! * `market` is `US` (the KR models read `kr_etf_holdings.v1` once its units are confirmed;
//!   until then `KR` is `422 NPORT_MARKET_NOT_READY`). A symbol the US symbol master does not know
//!   at the instant is `404`.
//! * A fund request for an instrument whose master class is stated and is neither `ETF` nor
//!   `ETP` answers `NOT_A_FUND` without reading; an unstated class is read (no edges =
//!   `NO_EDGES_FOR_FUND`, its detail naming the unstated class).

use std::path::{Path, PathBuf};

use serde_json::Value;
use stock_analysis::nport_models::{
    self, BlankReason, FUNDS_LIMIT, FundView, Lakes, Measured, Missing, NportIndex, TOP_N,
    fund_overlap, load_fund_edges, load_fund_view, load_stock_holders,
};
use stock_analysis::nport_sector::load_sector_flow;
use stock_domain::market::MarketId;
use stock_symbol::{CanonicalId, InstrumentClass, ResolveQuery, Resolver, SymbolMaster};

use super::{instrument, last};
use crate::legacy_import::SourceStatus;
use crate::surface_http::atlas::supply::us_ticker;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::materializer::Store;
use crate::surface_http::runtime::{Answer, Refused};

/// `ui.nport_stock_holders.v1`.
pub const STOCK_HOLDERS: &str = nport_models::STOCK_SCHEMA;
/// `ui.nport_fund.v1`.
pub const FUND: &str = nport_models::FUND_SCHEMA;
/// `ui.nport_fund_overlap.v1`.
pub const FUND_OVERLAP: &str = nport_models::OVERLAP_SCHEMA;
/// `ui.nport_sector_flow.v1`.
pub const FUND_POSITIONING: &str = stock_analysis::nport_sector::SECTOR_SCHEMA;
/// The symbol master's provider.
const PROVIDER: &str = crate::composition::runner_inputs::SYMBOL_PROVIDER;
/// The largest `limit` / `top` a request may ask.
const LIST_MAX: usize = 500;

fn canonical(root: &Path) -> PathBuf {
    root.join("data").join(stock_analysis::CANONICAL_LAKE)
}

fn analysis(root: &Path) -> PathBuf {
    root.join("data").join(stock_analysis::ANALYSIS_LAKE)
}

fn file(name: &'static str, path: PathBuf) -> SourceFile {
    SourceFile {
        name,
        path: path.display().to_string(),
        mtime: None,
        status: SourceStatus::Ok,
        blank_reason: None,
    }
}

/// The request's instant (the reader's clock is microseconds).
fn as_of_ns(now_us: i64) -> i64 {
    now_us.saturating_mul(1_000)
}

/// `market` must be `US` (module doc).
fn us_only(market: Option<&str>) -> Result<(), Refused> {
    match market {
        Some("US") => Ok(()),
        Some("KR") => Err(Refused::Invalid(
            "NPORT_MARKET_NOT_READY",
            "국장 펀드 보유는 KIS ETF 구성종목(kr_etf_holdings) 단위 확인 뒤 — 미장만".into(),
        )),
        _ => Err(Refused::Invalid(
            "INVALID_MARKET",
            "market 은 KR 또는 US".into(),
        )),
    }
}

/// `name`'s count in `1..=LIST_MAX`, else `default`.
fn count(pairs: &[(String, String)], name: &str, default: usize) -> Result<usize, Refused> {
    match last(pairs, name) {
        None => Ok(default),
        Some(text) => text
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=LIST_MAX).contains(n))
            .ok_or_else(|| {
                Refused::Invalid("INVALID_COUNT", format!("{name} 은 1–{LIST_MAX} 의 정수"))
            }),
    }
}

fn master(root: &Path) -> Result<std::sync::Arc<SymbolMaster>, Refused> {
    stock_symbol::arrow_io::load_committed_cached(&canonical(root), MarketId::Us)
        .map_err(|e| Refused::Unavailable(format!("미장 심볼 마스터를 읽지 못함 — {e}")))
}

/// `symbol`'s id at `at_ns`, or `404`.
fn resolve(master: &SymbolMaster, symbol: &str, at_ns: i64) -> Result<String, Refused> {
    master
        .resolve(&ResolveQuery::any_venue(PROVIDER, symbol, at_ns))
        .instrument()
        .map(|id| id.as_str().to_string())
        .ok_or_else(|| Refused::NotFound(format!("미장 심볼 마스터에 이 시각의 {symbol} 행 없음")))
}

/// The classes the master states for `id` at `at_ns` (empty = unstated).
fn classes(master: &SymbolMaster, id: &str, at_ns: i64) -> Vec<InstrumentClass> {
    CanonicalId::parse(id).map_or_else(
        |_| Vec::new(),
        |id| master.instrument_classes(PROVIDER, &id, at_ns),
    )
}

/// `Some(class)` when the master states a class that is not a fund.
fn not_a_fund(classes: &[InstrumentClass]) -> Option<&'static str> {
    let fund = |c: &InstrumentClass| matches!(c, InstrumentClass::Etf | InstrumentClass::Etp);
    match classes.first() {
        Some(class) if !classes.iter().any(fund) => Some(class.code()),
        _ => None,
    }
}

fn unreadable(e: impl std::fmt::Display) -> Refused {
    Refused::Unavailable(format!("N-PORT lake 를 읽지 못함 — {e}"))
}

fn to_value(model: &impl serde::Serialize) -> Result<Value, Refused> {
    serde_json::to_value(model).map_err(|e| Refused::Unavailable(e.to_string()))
}

/// `GET /api/v1/instrument/fund-holders` (module doc).
pub fn read_holders(store: &Store, pairs: &[(String, String)], now_us: i64) -> Answer {
    us_only(last(pairs, "market"))?;
    let inst = instrument(last(pairs, "market"), last(pairs, "symbol"))?;
    let limit = count(pairs, "limit", FUNDS_LIMIT)?;
    let at = as_of_ns(now_us);
    let root = store.instrument().root();
    let master = master(root)?;
    let id = resolve(&master, &inst.symbol, at)?;
    let tickers = |id: &str| us_ticker(&master, id);
    let (canonical, analysis) = (canonical(root), analysis(root));
    let holders = load_stock_holders(
        Lakes {
            canonical: &canonical,
            analysis: &analysis,
        },
        &id,
        Some(inst.symbol.as_str()),
        &tickers,
        at,
        limit,
    )
    .map_err(unreadable)?;
    Ok((
        to_value(&holders)?,
        vec![
            file("nport_contributions", canonical.join("nport_contributions")),
            file(
                "instrument_reference",
                analysis.join("instrument_reference").join("market=US"),
            ),
        ],
    ))
}

/// The fund view of `id` (module doc: a stated non-fund class answers without reading).
fn fund_view_of(
    root: &Path,
    master: &SymbolMaster,
    id: &str,
    at: i64,
    top: usize,
) -> Result<FundView, Refused> {
    let tickers = |id: &str| us_ticker(master, id);
    let stated = classes(master, id, at);
    if let Some(class) = not_a_fund(&stated) {
        return Ok(FundView::not_a_fund(id, tickers(id), class, at));
    }
    let mut view = load_fund_view(&canonical(root), id, &tickers, at, top).map_err(unreadable)?;
    if stated.is_empty()
        && let Some(missing) = view.missing.as_mut()
        && missing.missing == "NO_EDGES_FOR_FUND"
    {
        missing
            .detail
            .push_str(" — 심볼 마스터가 이 종목의 분류를 밝히지 않음");
    }
    Ok(view)
}

/// `GET /api/v1/instrument/fund` (module doc).
pub fn read_fund(store: &Store, pairs: &[(String, String)], now_us: i64) -> Answer {
    us_only(last(pairs, "market"))?;
    let inst = instrument(last(pairs, "market"), last(pairs, "symbol"))?;
    let top = count(pairs, "top", TOP_N)?;
    let at = as_of_ns(now_us);
    let root = store.instrument().root();
    let master = master(root)?;
    let id = resolve(&master, &inst.symbol, at)?;
    let view = fund_view_of(root, &master, &id, at, top)?;
    Ok((
        to_value(&view)?,
        vec![
            file(
                "relations_sec_nport",
                canonical(root).join("relations").join("source=sec_nport"),
            ),
            file(
                "nport_contributions",
                canonical(root).join("nport_contributions"),
            ),
        ],
    ))
}

/// `GET /api/v1/instrument/fund-overlap` (module doc).
pub fn read_overlap(store: &Store, pairs: &[(String, String)], now_us: i64) -> Answer {
    us_only(last(pairs, "market"))?;
    let a = instrument(last(pairs, "market"), last(pairs, "a"))?;
    let b = instrument(last(pairs, "market"), last(pairs, "b"))?;
    let top = count(pairs, "top", TOP_N)?;
    let at = as_of_ns(now_us);
    let root = store.instrument().root();
    let master = master(root)?;
    let (a_id, b_id) = (
        resolve(&master, &a.symbol, at)?,
        resolve(&master, &b.symbol, at)?,
    );
    let canonical = canonical(root);
    let index =
        NportIndex::for_funds(&canonical, &[a_id.as_str(), b_id.as_str()]).map_err(unreadable)?;
    let mut refused: Vec<String> = Vec::new();
    let mut edges_of = |id: &str, symbol: &str| -> Result<(Vec<_>, bool), Refused> {
        if let Some(class) = not_a_fund(&classes(&master, id, at)) {
            refused.push(format!("{symbol}: 심볼 마스터 분류 {class}, 펀드 아님"));
            return Ok((Vec::new(), true));
        }
        Ok((
            load_fund_edges(&canonical, &index, id, at).map_err(unreadable)?,
            false,
        ))
    };
    let (a_edges, a_refused) = edges_of(&a_id, &a.symbol)?;
    let (b_edges, b_refused) = edges_of(&b_id, &b.symbol)?;
    let tickers = |id: &str| us_ticker(&master, id);
    let mut overlap = fund_overlap(
        &index,
        (a_id.as_str(), &a_edges),
        (b_id.as_str(), &b_edges),
        &tickers,
        at,
        top,
    );
    if !refused.is_empty() {
        let missing = Missing {
            missing: "NOT_A_FUND",
            detail: refused.join(" · "),
        };
        // A side not read has no report or name because it is not a fund, not for want of one.
        let why = BlankReason::of_missing(&missing);
        for (side, not_read) in [(&mut overlap.a, a_refused), (&mut overlap.b, b_refused)] {
            if not_read {
                side.report_blank_reason = side.report.is_none().then(|| why.clone());
                side.holder_name_blank_reason = side.holder_name.is_none().then(|| why.clone());
            }
        }
        overlap.weighted_overlap_pct = Measured::Missing(missing.clone());
        overlap.count_overlap = Measured::Missing(missing);
    }
    Ok((
        to_value(&overlap)?,
        vec![
            file(
                "relations_sec_nport",
                canonical.join("relations").join("source=sec_nport"),
            ),
            file("nport_contributions", canonical.join("nport_contributions")),
        ],
    ))
}

/// `GET /api/v1/atlas/fund-positioning` (module doc).
pub fn read_positioning(store: &Store, pairs: &[(String, String)], now_us: i64) -> Answer {
    us_only(last(pairs, "market"))?;
    let root = store.instrument().root();
    let analysis = analysis(root);
    let flow = load_sector_flow(&analysis, as_of_ns(now_us)).map_err(unreadable)?;
    Ok((
        to_value(&flow)?,
        vec![file(
            "nport_sector_flow",
            analysis.join("nport_sector_flow").join("market=US"),
        )],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_us_is_served_and_counts_are_bounded() {
        assert!(us_only(Some("US")).is_ok());
        assert!(matches!(
            us_only(Some("KR")),
            Err(Refused::Invalid("NPORT_MARKET_NOT_READY", _))
        ));
        assert!(matches!(
            us_only(None),
            Err(Refused::Invalid("INVALID_MARKET", _))
        ));
        let pairs = |v: &str| vec![("top".to_string(), v.to_string())];
        assert_eq!(count(&[], "top", 25).ok(), Some(25));
        assert_eq!(count(&pairs("7"), "top", 25).ok(), Some(7));
        for bad in ["0", "501", "x", "-1"] {
            assert!(count(&pairs(bad), "top", 25).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_stated_non_fund_class_is_not_a_fund_and_an_unstated_one_is_read() {
        assert_eq!(not_a_fund(&[InstrumentClass::Stock]), Some("STOCK"));
        assert_eq!(not_a_fund(&[InstrumentClass::Etn]), Some("ETN"));
        assert_eq!(not_a_fund(&[InstrumentClass::Etf]), None);
        assert_eq!(not_a_fund(&[InstrumentClass::Etp]), None);
        assert_eq!(not_a_fund(&[]), None, "unstated: read it");
    }
}
