//! Customer and supplier edges already in the lake (`plan/UI.md` §21.1 edge
//! kinds `SUPPLY_CHAIN`·`CUSTOMER`, 4f ruling 2026-10-08,
//! `docs/research/2026-10-08-relation-sources.md` §0·§6.3; KR and the filings'
//! own tables joined 2026-10-18, `plan/impl/DESK-1018.md` §3.2).
//!
//! The canonical `relations` dataset, three sources ([`SOURCES`]):
//!
//! | source | market | what | `provenance` |
//! |---|---|---|---|
//! | `sampoq_sc` | US | the Sampoq supply-chain dataset, a third-party language-model extraction of each filer's latest 10-K (quality `DEGRADED`) | `THIRD_PARTY_EXTRACTION` |
//! | `sec_xbrl_concentration` | US | the 10-K's own XBRL concentration-risk facts (`stock_analysis::customers_us`) — mostly unnamed customers, which draw no line | `FILING_DISCLOSURE` |
//! | `dart_business_table` | KR | the 사업보고서's own 매출처·매입처 tables (`stock_analysis::relations_kr`) | `FILING_DISCLOSURE` |
//!
//! Each row's quality and source travel with its edge; for display and observation only: no
//! point-in-time or backtest reader takes it from here. A stated share (`weight_raw` at
//! `weight_scale`, the filing's own percentage — never computed) is carried as `weight`.
//!
//! Direction is one rule for both kinds: `a` sells, `b` buys. A `CUSTOMER`
//! row (`src` sells to `dst`) is the `CUSTOMER` edge `a = src, b = dst`
//! disclosed by `a`; a `SUPPLIER` row (`dst` sells to `src`) is the
//! `SUPPLY_CHAIN` edge `a = dst, b = src` disclosed by `b`. The two names stay
//! (the ruling), and `disclosed_by` says whose filing said it.
//!
//! An edge needs both ends resolved by the symbol master of the source's market
//! (`*_instrument_id`) to a listing of that market; the rest are named counterparties without a
//! listing and draw no line. Each `source_edge_id` counts once, at its latest revision. The
//! partitions and the two masters are read again only when one of their `CURRENT` generations
//! moved, looked at every [`LAKE_POLL_US`] at most.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{Array, Date32Array, Int64Array, StringArray, UInt8Array, UInt32Array};
use serde_json::Value;
use stock_domain::canonical::RELATIONS_DATASET;
use stock_domain::lake::LAKE_CANONICAL;
use stock_domain::market::MarketId;
use stock_lake::reader::{Verify, read_partition};
use stock_symbol::{CanonicalId, SymbolMaster};

use super::lake::LAKE_POLL_US;

/// The third-party relations source (the report bundle names it too).
pub const SUPPLY_SOURCE: &str = "sampoq_sc";
/// A third-party extraction's provenance.
pub const PROVENANCE: &str = "THIRD_PARTY_EXTRACTION";
/// A filing's own table's provenance.
pub const FILING_DISCLOSURE: &str = "FILING_DISCLOSURE";
/// `(source, market, provenance)` of every relations source projected here (module doc).
pub const SOURCES: [(&str, MarketId, &str); 3] = [
    (SUPPLY_SOURCE, MarketId::Us, PROVENANCE),
    (
        stock_analysis::customers_us::SOURCE_ID,
        MarketId::Us,
        FILING_DISCLOSURE,
    ),
    (
        stock_analysis::relations_kr::SOURCE_ID,
        MarketId::Kr,
        FILING_DISCLOSURE,
    ),
];
/// The edge kind of a `SUPPLIER` row.
pub const SUPPLY_CHAIN: &str = "SUPPLY_CHAIN";
/// The edge kind of a `CUSTOMER` row.
pub const CUSTOMER: &str = "CUSTOMER";

/// One relations row, as this projection reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelRow {
    /// `source_edge_id` — one claim, across revisions.
    pub source_edge_id: String,
    /// `CUSTOMER` · `SUPPLIER` (other kinds are skipped).
    pub relation_kind: String,
    /// The source's own token.
    pub source_relation_kind: Option<String>,
    /// Symbol-master id of `src`, when resolved.
    pub src_id: Option<String>,
    /// Symbol-master id of `dst`, when resolved.
    pub dst_id: Option<String>,
    /// Period the claim is about (the filing date for this source).
    pub period: String,
    /// When the row became knowable.
    pub available_at_ns: Option<i64>,
    /// The Seoul day it became knowable when the source states no instant (DART), `YYYY-MM-DD`.
    pub available_date: Option<String>,
    /// The filing's own stated share, a decimal string.
    pub weight: Option<String>,
    /// Correction revision.
    pub revision: u32,
    /// Row quality.
    pub quality: String,
    /// `attrs_json` — filing accession and filer name.
    pub attrs_json: String,
}

/// One projected edge — both ends tickers of its market.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SupplyEdge {
    /// The market both ends list on.
    pub market: MarketId,
    /// The relations source.
    pub source_id: &'static str,
    /// [`PROVENANCE`] · [`FILING_DISCLOSURE`].
    pub provenance: &'static str,
    /// [`SUPPLY_CHAIN`] · [`CUSTOMER`].
    pub kind: &'static str,
    /// The selling side's ticker.
    pub seller: String,
    /// The buying side's ticker.
    pub buyer: String,
    /// `a` (the seller filed it) · `b` (the buyer filed it).
    pub disclosed_by: &'static str,
    /// Filer name as the source wrote it.
    pub discloser_name: Option<String>,
    /// Period of the claim.
    pub period: String,
    /// Filing accession, when the source gave one.
    pub filing_id: Option<String>,
    /// When the row became knowable.
    pub available_at_ns: Option<i64>,
    /// The Seoul day it became knowable when the source states no instant (DART).
    pub available_date: Option<String>,
    /// The filing's own stated share, a decimal string.
    pub weight: Option<String>,
    /// Row quality.
    pub quality: String,
    /// The source's own token.
    pub source_relation_kind: Option<String>,
}

/// What the lake gave: the projected edges and how much of it could not draw a line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SupplySet {
    /// Both ends resolved to a listing of their market, latest revision of each claim.
    pub edges: Vec<SupplyEdge>,
    /// `CUSTOMER`·`SUPPLIER` claims read (latest revisions), every source.
    pub claims: usize,
    /// Claims read per source.
    pub claims_by_source: BTreeMap<&'static str, usize>,
    /// Why a read failed (the dataset's folders, a partition or a master that could not be
    /// read); `None` when every source read — a lake without partitions is no rows, not a failure.
    pub blank: Option<String>,
}

/// Latest revision of each claim, `CUSTOMER`·`SUPPLIER` only.
pub fn latest_claims(rows: Vec<RelRow>) -> Vec<RelRow> {
    let mut latest: BTreeMap<String, RelRow> = BTreeMap::new();
    for row in rows {
        if row.relation_kind != "CUSTOMER" && row.relation_kind != "SUPPLIER" {
            continue;
        }
        match latest.get(&row.source_edge_id) {
            Some(held) if held.revision >= row.revision => {}
            _ => {
                latest.insert(row.source_edge_id.clone(), row);
            }
        }
    }
    latest.into_values().collect()
}

/// Claims of `source` (on `market`, of `provenance`) → edges, ends resolved by `ticker`
/// (symbol-master id → that market's ticker). A claim with an unresolved end draws no line.
pub fn edges_of(
    claims: &[RelRow],
    (source_id, market, provenance): (&'static str, MarketId, &'static str),
    ticker: impl Fn(&str) -> Option<String>,
) -> Vec<SupplyEdge> {
    let mut out = Vec::new();
    for c in claims {
        let (Some(src), Some(dst)) = (
            c.src_id.as_deref().and_then(&ticker),
            c.dst_id.as_deref().and_then(&ticker),
        ) else {
            continue;
        };
        if src == dst {
            continue;
        }
        let attrs: Value = serde_json::from_str(&c.attrs_json).unwrap_or(Value::Null);
        let text = |key: &str| attrs.get(key).and_then(Value::as_str).map(str::to_string);
        let (kind, seller, buyer, disclosed_by) = if c.relation_kind == "CUSTOMER" {
            (CUSTOMER, src, dst, "a")
        } else {
            (SUPPLY_CHAIN, dst, src, "b")
        };
        out.push(SupplyEdge {
            market,
            source_id,
            provenance,
            kind,
            seller,
            buyer,
            disclosed_by,
            discloser_name: text("source_name"),
            period: c.period.clone(),
            filing_id: text("filing_accession"),
            available_at_ns: c.available_at_ns,
            available_date: c.available_date.clone(),
            weight: c.weight.clone(),
            quality: c.quality.clone(),
            source_relation_kind: c.source_relation_kind.clone(),
        });
    }
    out.sort_by(|a, b| {
        (a.kind, &a.seller, &a.buyer, &a.period).cmp(&(b.kind, &b.seller, &b.buyer, &b.period))
    });
    out
}

/// The US ticker of a symbol-master id: its current venue listing (or, when
/// none is current, the one that started last).
pub fn us_ticker(master: &SymbolMaster, id: &str) -> Option<String> {
    ticker_on(master, id, MarketId::Us)
}

/// The `market` ticker of a symbol-master id (as [`us_ticker`]): a KR id is its KRX code.
pub fn ticker_on(master: &SymbolMaster, id: &str, market: MarketId) -> Option<String> {
    let canonical = CanonicalId::parse(id).ok()?;
    let listings: Vec<_> = master
        .listings_of(&canonical)
        .into_iter()
        .filter(|l| l.venue().is_some_and(|v| v.market() == market))
        .collect();
    listings
        .iter()
        .find(|l| l.valid_to_ns().is_none())
        .or_else(|| listings.iter().max_by_key(|l| l.valid_from_ns()))
        .map(|l| l.symbol().to_string())
}

/// `(period partition, generation)` of every committed partition of `dir`'s
/// `period=*` children.
pub(super) fn generations(dir: &Path) -> Result<Vec<(String, u64)>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", dir.display())),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", dir.display()))?;
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("period=") {
            continue;
        }
        if let Some(generation) =
            stock_lake::layout::read_current(&entry.path()).map_err(|e| format!("{name}: {e}"))?
        {
            out.push((name, generation));
        }
    }
    out.sort();
    Ok(out)
}

/// What a read depends on: each source's relations partitions, then the KR and US master
/// partitions.
type Key = (
    Vec<Vec<(String, u64)>>,
    Vec<(String, u64)>,
    Vec<(String, u64)>,
);

/// Reads the projection from the canonical lake, keeping it until a generation moves.
#[derive(Debug)]
pub struct SupplyReader {
    lake: PathBuf,
    key: Option<Result<Key, String>>,
    last_poll_us: Option<i64>,
    /// The current projection.
    pub set: Arc<SupplySet>,
}

impl SupplyReader {
    /// A reader over `<repo>/data/lake/canonical`; nothing is read until [`SupplyReader::poll`].
    pub fn new(repo_root: &Path) -> SupplyReader {
        SupplyReader {
            lake: repo_root.join("data").join(LAKE_CANONICAL),
            key: None,
            last_poll_us: None,
            set: Arc::new(SupplySet::default()),
        }
    }

    fn source_dir(&self, source: &str) -> PathBuf {
        self.lake
            .join(RELATIONS_DATASET)
            .join(format!("source={source}"))
    }

    fn current_key(&self) -> Result<Key, String> {
        let mut relations = Vec::new();
        for (source, ..) in SOURCES {
            relations.push(generations(&self.source_dir(source))?);
        }
        let master = |market: &str| {
            generations(
                &self
                    .lake
                    .join(stock_symbol::arrow_io::DATASET)
                    .join(format!("market={market}")),
            )
        };
        Ok((relations, master("KR")?, master("US")?))
    }

    /// Looks at the lake when due; `true` when the projection changed.
    pub fn poll(&mut self, now_us: i64) -> bool {
        let due = self
            .last_poll_us
            .is_none_or(|last| now_us < last || now_us - last >= LAKE_POLL_US);
        if !due {
            return false;
        }
        self.last_poll_us = Some(now_us);
        let key = self.current_key();
        if self.key.as_ref() == Some(&key) {
            return false;
        }
        let set = match &key {
            Err(error) => SupplySet {
                blank: Some(format!("관계 원천을 읽지 못함 — {error}")),
                ..SupplySet::default()
            },
            // No partition of any source: no rows yet — not a failed read (the edge kinds say,
            // per market, which source has none).
            Ok((relations, ..)) if relations.iter().all(Vec::is_empty) => SupplySet::default(),
            Ok((relations, ..)) => self.read(relations),
        };
        self.key = Some(key);
        let changed = *self.set != set;
        self.set = Arc::new(set);
        changed
    }

    fn read(&self, partitions: &[Vec<(String, u64)>]) -> SupplySet {
        let mut failed = Vec::new();
        let mut set = SupplySet::default();
        let mut masters: BTreeMap<&'static str, Result<SymbolMaster, String>> = BTreeMap::new();
        for ((source, market, provenance), parts) in SOURCES.iter().zip(partitions) {
            let mut rows = Vec::new();
            for (name, _) in parts {
                let partition = format!("source={source}/{name}");
                match read_partition(&self.lake, RELATIONS_DATASET, &partition, Verify::Sha256) {
                    Ok(read) => {
                        if !read.quarantined.is_empty() {
                            failed.push(format!(
                                "{source}/{name}: 검증 실패 파일 {}개",
                                read.quarantined.len()
                            ));
                        }
                        for batch in &read.batches {
                            if let Err(error) = rows_of(batch, &mut rows) {
                                failed.push(format!("{source}/{name}: {error}"));
                            }
                        }
                    }
                    Err(error) => failed.push(format!("{source}/{name}: {error}")),
                }
            }
            let claims = latest_claims(rows);
            set.claims += claims.len();
            set.claims_by_source.insert(*source, claims.len());
            if claims.is_empty() {
                continue;
            }
            let master = masters.entry(market.code()).or_insert_with(|| {
                stock_symbol::arrow_io::load_committed(&self.lake, *market)
                    .map_err(|error| error.to_string())
            });
            match master {
                Ok(master) => {
                    set.edges
                        .extend(edges_of(&claims, (*source, *market, *provenance), |id| {
                            ticker_on(master, id, *market)
                        }))
                }
                Err(error) => failed.push(format!(
                    "{source}: {} 종목 마스터를 읽지 못해 간선 끝을 종목에 잇지 못함 — {error}",
                    market.code()
                )),
            }
        }
        set.edges.sort_by(|a, b| {
            (
                a.market.code(),
                a.source_id,
                a.kind,
                &a.seller,
                &a.buyer,
                &a.period,
            )
                .cmp(&(
                    b.market.code(),
                    b.source_id,
                    b.kind,
                    &b.seller,
                    &b.buyer,
                    &b.period,
                ))
        });
        set.blank =
            (!failed.is_empty()).then(|| format!("일부 원천을 읽지 못함 — {}", failed.join(" · ")));
        set
    }
}

fn rows_of(batch: &arrow::record_batch::RecordBatch, out: &mut Vec<RelRow>) -> Result<(), String> {
    let text = |name: &str| -> Result<&StringArray, String> {
        batch
            .column_by_name(name)
            .and_then(|c| c.as_any().downcast_ref::<StringArray>())
            .ok_or_else(|| format!("relations: column {name} is not text"))
    };
    let opt = |a: &StringArray, i: usize| (!a.is_null(i)).then(|| a.value(i).to_string());
    let edge = text("source_edge_id")?;
    let kind = text("relation_kind")?;
    let source_kind = text("source_relation_kind")?;
    let src = text("src_instrument_id")?;
    let dst = text("dst_instrument_id")?;
    let period = text("period")?;
    let quality = text("quality")?;
    let attrs = text("attrs_json")?;
    let available = batch
        .column_by_name("available_at_ns")
        .and_then(|c| c.as_any().downcast_ref::<Int64Array>())
        .ok_or("relations: column available_at_ns is not i64")?;
    let revision = batch
        .column_by_name("revision")
        .and_then(|c| c.as_any().downcast_ref::<UInt32Array>())
        .ok_or("relations: column revision is not u32")?;
    let available_date = batch
        .column_by_name("available_date")
        .and_then(|c| c.as_any().downcast_ref::<Date32Array>())
        .ok_or("relations: column available_date is not date32")?;
    let weight_raw = batch
        .column_by_name("weight_raw")
        .and_then(|c| c.as_any().downcast_ref::<Int64Array>())
        .ok_or("relations: column weight_raw is not i64")?;
    let weight_scale = batch
        .column_by_name("weight_scale")
        .and_then(|c| c.as_any().downcast_ref::<UInt8Array>())
        .ok_or("relations: column weight_scale is not u8")?;
    for i in 0..batch.num_rows() {
        out.push(RelRow {
            source_edge_id: edge.value(i).to_string(),
            relation_kind: kind.value(i).to_string(),
            source_relation_kind: opt(source_kind, i),
            src_id: opt(src, i),
            dst_id: opt(dst, i),
            period: period.value(i).to_string(),
            available_at_ns: (!available.is_null(i)).then(|| available.value(i)),
            available_date: (!available_date.is_null(i))
                .then(|| available_date.value_as_date(i))
                .flatten()
                .map(|d| d.format("%Y-%m-%d").to_string()),
            weight: (!weight_raw.is_null(i) && !weight_scale.is_null(i))
                .then(|| decimal_text(weight_raw.value(i), weight_scale.value(i))),
            revision: revision.value(i),
            quality: quality.value(i).to_string(),
            attrs_json: attrs.value(i).to_string(),
        });
    }
    Ok(())
}

/// `raw` at `scale` as a decimal string (`1234`, 2 → `12.34`; `-5`, 1 → `-0.5`).
fn decimal_text(raw: i64, scale: u8) -> String {
    if scale == 0 {
        return raw.to_string();
    }
    let digits = raw.unsigned_abs().to_string();
    let scale = usize::from(scale);
    let padded = format!("{digits:0>width$}", width = scale + 1);
    let (whole, frac) = padded.split_at(padded.len() - scale);
    format!("{}{whole}.{frac}", if raw < 0 { "-" } else { "" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim(
        edge: &str,
        kind: &str,
        src: Option<&str>,
        dst: Option<&str>,
        revision: u32,
    ) -> RelRow {
        RelRow {
            source_edge_id: edge.into(),
            relation_kind: kind.into(),
            source_relation_kind: Some(kind.to_lowercase()),
            src_id: src.map(str::to_string),
            dst_id: dst.map(str::to_string),
            period: "2026-02-04".into(),
            available_at_ns: Some(1_791_027_013_613_115_000),
            available_date: None,
            weight: None,
            revision,
            quality: "DEGRADED".into(),
            attrs_json: r#"{"filing_accession":"0000002488-26-000018","source_name":"ADVANCED MICRO DEVICES INC"}"#.into(),
        }
    }

    fn ticker(id: &str) -> Option<String> {
        match id {
            "US-1" => Some("AMD".into()),
            "US-2" => Some("MSFT".into()),
            "US-3" => Some("TSM".into()),
            _ => None,
        }
    }

    #[test]
    fn a_customer_row_is_sold_by_its_filer_and_a_supplier_row_is_bought_by_it() {
        let claims = latest_claims(vec![
            claim("e1", "CUSTOMER", Some("US-1"), Some("US-2"), 0),
            claim("e2", "SUPPLIER", Some("US-1"), Some("US-3"), 0),
        ]);
        let edges = edges_of(&claims, SOURCES[0], ticker);
        assert_eq!(edges.len(), 2);
        assert!(
            edges
                .iter()
                .all(|e| e.market == MarketId::Us && e.provenance == PROVENANCE)
        );
        let customer = edges.iter().find(|e| e.kind == CUSTOMER).unwrap();
        assert_eq!(
            (
                customer.seller.as_str(),
                customer.buyer.as_str(),
                customer.disclosed_by
            ),
            ("AMD", "MSFT", "a")
        );
        let supply = edges.iter().find(|e| e.kind == SUPPLY_CHAIN).unwrap();
        assert_eq!(
            (
                supply.seller.as_str(),
                supply.buyer.as_str(),
                supply.disclosed_by
            ),
            ("TSM", "AMD", "b")
        );
        assert_eq!(supply.quality, "DEGRADED");
        assert_eq!(supply.filing_id.as_deref(), Some("0000002488-26-000018"));
        assert_eq!(
            supply.discloser_name.as_deref(),
            Some("ADVANCED MICRO DEVICES INC")
        );
    }

    #[test]
    fn an_unresolved_end_draws_no_line_and_only_the_latest_revision_counts() {
        let claims = latest_claims(vec![
            claim("e1", "CUSTOMER", Some("US-1"), None, 0),
            claim("e2", "CUSTOMER", Some("US-1"), Some("US-9"), 0),
            claim("e3", "CUSTOMER", Some("US-1"), Some("US-2"), 0),
            claim("e3", "CUSTOMER", Some("US-1"), Some("US-3"), 1),
            claim("e4", "COMPETITOR", Some("US-1"), Some("US-2"), 0),
        ]);
        assert_eq!(claims.len(), 3);
        let edges = edges_of(&claims, SOURCES[0], ticker);
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].buyer, "TSM");
    }

    #[test]
    fn a_kr_filing_table_edge_keeps_its_source_and_stated_share() {
        let mut row = claim("k1", "CUSTOMER", Some("KR-1"), Some("KR-2"), 0);
        row.weight = Some(decimal_text(3125, 2));
        row.available_date = Some("2026-03-18".into());
        let kr = |id: &str| match id {
            "KR-1" => Some("005930".to_string()),
            "KR-2" => Some("000660".to_string()),
            _ => None,
        };
        let edges = edges_of(&latest_claims(vec![row]), SOURCES[2], kr);
        assert_eq!(edges.len(), 1);
        let e = &edges[0];
        assert_eq!(
            (e.market, e.source_id, e.provenance),
            (MarketId::Kr, "dart_business_table", FILING_DISCLOSURE)
        );
        assert_eq!((e.seller.as_str(), e.buyer.as_str()), ("005930", "000660"));
        assert_eq!(e.weight.as_deref(), Some("31.25"));
        assert_eq!(e.available_date.as_deref(), Some("2026-03-18"));
        assert_eq!(decimal_text(-5, 1), "-0.5");
        assert_eq!(decimal_text(7, 0), "7");
    }
}
