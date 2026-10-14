//! The sources of section `business`'s segments and relations (RPT-N8), and — when the instrument
//! has none — exactly why.
//!
//! * Segments: `segments.v1` rows of the instrument (its permanent id in the market's symbol
//!   master at the bundle's instant), KR `source=dart_note_xbrl` (the 사업보고서's XBRL-tagged
//!   영업부문 note), US `source=sec_xbrl_segments` (the 10-K's segment, product and geography
//!   facts), the partitions of this year's fiscal ends and the two before; fiscal-year rows only.
//! * Relations: the `relations.v1` edges the instrument's own filings state
//!   (`src_instrument_id`), KR `source=dart_business_table` (the 사업보고서's 매출·매입처 tables),
//!   US `source=sampoq_sc` (Sampoq's language-model extraction of the 10-K — a third party's,
//!   `DEGRADED`), the partitions of this year and the two before; the latest filing's edges.
//! * Each logical row at its latest revision known at the instant: `EXACT` rows from their
//!   `available_at_ns`, `NEXT_SESSION` rows from the UTC midnight after their date
//!   ([`super::day_after_ns`]).
//! * None: KR reads what stock-filings dart-business kept of the filer's latest 사업보고서
//!   (`stock_analysis::relations_kr::Kept`, the filer by its `opendart_corp_code` reference) —
//!   not reached yet, received after the instant, its sections not found, no tagged segment
//!   table, or no named counterparty; US whether a 10-K of the instrument was read
//!   (`risk_factors.v1` holds its Item 1A, cut from the same download as its segment facts).

use std::collections::BTreeMap;
use std::path::Path;

use arrow::array::RecordBatch;
use chrono::{Datelike, NaiveDate};
use serde_json::Value;
use stock_analysis::relations_kr::Kept;
use stock_analysis::report::contract::Cause;
use stock_analysis::risk_factors::Kind;
use stock_domain::canonical::{
    RELATIONS_DATASET, RelationRow, SEGMENTS_DATASET, visit_relation_rows, visit_segment_rows,
};
use stock_domain::lake::{relations_partition_segment, segments_partition_segment};
use stock_domain::market::MarketId;
use stock_lake::analysis_schema::INSTRUMENT_REFERENCE_DATASET;
use stock_lake::{LakeError, StringEq, Verify, read_partition_where};
use stock_symbol::{ResolveQuery, Resolver};

use super::{canonical_lake, date_of_ns, day_after_ns};
use crate::report::bundle::cause;

/// The fiscal-end (segments) or period (relations) years read: this one and the two before.
const YEARS: i32 = 3;

/// The `segments.v1` source of `market`.
pub fn segment_source(market: MarketId) -> &'static str {
    match market {
        MarketId::Kr => stock_analysis::segments_kr::SOURCE_ID,
        MarketId::Us => stock_analysis::segments_us::SOURCE_ID,
    }
}

/// The `relations.v1` source of `market`.
pub fn relation_source(market: MarketId) -> &'static str {
    match market {
        MarketId::Kr => stock_analysis::relations_kr::SOURCE_ID,
        MarketId::Us => crate::surface_http::atlas::supply::SUPPLY_SOURCE,
    }
}

/// One segment figure as the bundle reads it: a fiscal-year row of `segments.v1` at its latest
/// revision known at the instant.
#[derive(Clone, Debug, PartialEq)]
pub struct SegmentFigure {
    /// The filing (DART receipt number, SEC accession).
    pub filing_id: String,
    /// The form as written (`사업보고서`, `10-K`).
    pub form: String,
    /// Fiscal period start (Date32).
    pub fiscal_start: i32,
    /// Fiscal period end (Date32).
    pub fiscal_end: i32,
    /// `CONSOLIDATED` · `SEPARATE`.
    pub scope: String,
    /// The axis QName.
    pub axis: String,
    /// The member QName.
    pub member: String,
    /// The member's name as written.
    pub name: String,
    /// The metric id (`ifrs-full:Revenue`).
    pub metric: String,
    /// The amount, in the currency's base unit.
    pub value: f64,
    /// Its ISO-4217 code.
    pub currency: Option<String>,
    /// When it became knowable.
    pub available_ns: i64,
}

/// One customer or supplier the instrument's own filing names.
#[derive(Clone, Debug, PartialEq)]
pub struct RelationEdge {
    /// `CUSTOMER` (the instrument sells to the counterparty) · `SUPPLIER` (it buys from it).
    pub kind: String,
    /// The column head (KR) or token (US) the source states the relation by.
    pub source_kind: Option<String>,
    /// The counterparty's node (`dart:<corp>`, `name:<as written>`, `anonymous:<filer>/<as
    /// written>`, Sampoq's).
    pub counterparty: String,
    /// Its name as written.
    pub name: String,
    /// Its ticker, when the source resolved it to a listing.
    pub ticker: Option<String>,
    /// The filing does not name it (`A사`).
    pub anonymous: bool,
    /// The share of sales or purchases the filing states (12.3 = 12.3 %), when one.
    pub share_pct: Option<f64>,
    /// The period the edge is stated for.
    pub period: String,
    /// The filing (DART receipt number, SEC accession).
    pub filing: String,
    /// The day the filing was made public (`YYYY-MM-DD`).
    pub stated_on: String,
    /// When the edge became knowable.
    pub available_ns: i64,
    /// The row's quality (`HEALTHY`, Sampoq's `DEGRADED`).
    pub quality: String,
    /// The source's attribution line, when its licence asks for one (Sampoq, CC BY 4.0).
    pub attribution: Option<String>,
}

/// The years read ([`YEARS`]), newest first.
fn years(as_of_ns: i64) -> impl Iterator<Item = i32> {
    let year = date_of_ns(as_of_ns).year();
    (0..YEARS).map(move |back| year - back)
}

/// When a row became knowable: `EXACT` its instant, `NEXT_SESSION` the UTC midnight after its
/// date.
fn available_ns(at: Option<i64>, date: Option<i32>) -> Option<i64> {
    at.or_else(|| date.map(day_after_ns))
}

/// An exact scaled number as a float.
fn scaled(raw: Option<i64>, scale: Option<u8>) -> Option<f64> {
    Some(raw? as f64 / 10f64.powi(i32::from(scale?)))
}

/// The committed batches of `dataset`'s `partition` whose `column` is `id`, only those rows
/// decoded; none when the partition was never committed. A partition with quarantined files
/// refuses (a partial read taken as whole would be a false absence).
fn rows_of(
    canonical: &Path,
    dataset: &str,
    partition: &str,
    column: &str,
    id: &str,
) -> Result<Vec<RecordBatch>, String> {
    let only = StringEq { column, value: id };
    match read_partition_where(canonical, dataset, partition, Verify::Sha256, only) {
        Ok(outcome) if !outcome.quarantined.is_empty() => Err(format!(
            "{dataset} {partition} 세대 {} 에 격리 파일 {}개 — 일부만 읽은 결과는 쓰지 않음",
            outcome.generation,
            outcome.quarantined.len()
        )),
        Ok(outcome) => Ok(outcome.batches),
        Err(LakeError::NotCommitted { .. }) => Ok(Vec::new()),
        Err(e) => Err(format!("{dataset} {partition}: {e}")),
    }
}

/// `symbol`'s permanent id in `market`'s symbol master at `as_of_ns`.
fn instrument_id(
    root: &Path,
    market: MarketId,
    symbol: &str,
    as_of_ns: i64,
) -> Result<String, Cause> {
    let master = stock_symbol::arrow_io::load_committed_cached(&canonical_lake(root), market)
        .map_err(|e| {
            cause(
                "SYMBOL_MASTER_UNREADABLE",
                format!("{} 심볼 마스터 — {e}", market.code()),
            )
        })?;
    master
        .resolve(&ResolveQuery::any_venue(
            crate::composition::runner_inputs::SYMBOL_PROVIDER,
            symbol,
            as_of_ns,
        ))
        .instrument()
        .map(|id| id.as_str().to_owned())
        .ok_or_else(|| {
            cause(
                "SYMBOL_UNRESOLVED",
                format!("{} 심볼 마스터가 이 시각의 {symbol} 을 모름", market.code()),
            )
        })
}

/// `symbol`'s segment figures known at `as_of_ns` (module doc), or why none; `root` the data
/// root, `lake` its analysis lake.
pub fn read_segments(
    root: &Path,
    lake: &Path,
    market: MarketId,
    symbol: &str,
    as_of_ns: i64,
) -> Result<Vec<SegmentFigure>, Cause> {
    let id = instrument_id(root, market, symbol, as_of_ns)?;
    let canonical = canonical_lake(root);
    let source = segment_source(market);
    let unreadable = |what: String| cause("SEGMENTS_UNREADABLE", what);
    // The logical key's latest revision known at the instant.
    let mut latest: BTreeMap<String, (u32, SegmentFigure)> = BTreeMap::new();
    for year in years(as_of_ns) {
        let partition =
            segments_partition_segment(source, year).map_err(|e| unreadable(e.to_string()))?;
        let batches = rows_of(
            &canonical,
            SEGMENTS_DATASET,
            &partition,
            "instrument_id",
            &id,
        )
        .map_err(unreadable)?;
        for batch in &batches {
            visit_segment_rows(batch, |row| {
                let Some(available) = available_ns(row.available_at_ns, row.available_date) else {
                    return Ok(());
                };
                let Some(value) = scaled(row.value_raw, row.value_scale) else {
                    return Ok(());
                };
                if available > as_of_ns || row.fiscal_kind != "FY" {
                    return Ok(());
                }
                let key = format!(
                    "{}|{}|{}|{}|{}|{}",
                    row.fiscal_start,
                    row.fiscal_end,
                    row.scope,
                    row.axis,
                    row.member_raw,
                    row.metric_id
                );
                if latest.get(&key).is_some_and(|held| held.0 >= row.revision) {
                    return Ok(());
                }
                latest.insert(
                    key,
                    (
                        row.revision,
                        SegmentFigure {
                            filing_id: row.filing_id.to_owned(),
                            form: row.form.to_owned(),
                            fiscal_start: row.fiscal_start,
                            fiscal_end: row.fiscal_end,
                            scope: row.scope.to_owned(),
                            axis: row.axis.to_owned(),
                            member: row.member_raw.to_owned(),
                            name: row.segment_name.to_owned(),
                            metric: row.metric_id.to_owned(),
                            value,
                            currency: row.currency.map(str::to_owned),
                            available_ns: available,
                        },
                    ),
                );
                Ok(())
            })
            .map_err(|e| unreadable(format!("{partition}: {e}")))?;
        }
    }
    if !latest.is_empty() {
        return Ok(latest.into_values().map(|(_, figure)| figure).collect());
    }
    Err(match market {
        MarketId::Kr => match kept_report(lake, symbol, as_of_ns, "SEGMENTS") {
            Err(why) => why,
            Ok(kept) if kept.segment_tables == 0 => cause(
                "SEGMENTS_UNTAGGED",
                format!(
                    "{} — 영업부문 주석에 XBRL 부문 태그가 붙은 표가 없음 (단일 부문이거나 태그 없이 표만 실음)",
                    kept_label(&kept)
                ),
            ),
            Ok(kept) => cause(
                "SEGMENTS_NOT_EXTRACTED",
                format!(
                    "{} — 태그된 부문 표 {}개를 받았으나 이 시점 segments.v1 에 행이 없음 (추적하는 매출·이익 계정이 아니거나, 수집 직후 생산(segments --market KR) 전)",
                    kept_label(&kept),
                    kept.segment_tables
                ),
            ),
        },
        MarketId::Us => match latest_tenk(lake, symbol, as_of_ns) {
            Err(why) => why,
            Ok(Some(tenk)) => cause(
                "SEGMENTS_UNTAGGED",
                format!(
                    "{tenk} — 사업 부문 · 제품 · 지역 축의 매출 · 이익 XBRL 값이 없음 (단일 부문이거나 축을 쓰지 않음)"
                ),
            ),
            Ok(None) => cause(
                "SEGMENTS_NOT_FETCHED",
                "10-K 는 러너 관심 종목과 분석·리포트 요청 종목만 받으며(요청 뒤 다음 수집에서 채워짐), 550일 안 10-K 가 없는 종목(20-F·40-F 제출사 포함)은 행이 없음",
            ),
        },
    })
}

/// `symbol`'s customers and suppliers its latest filing names, known at `as_of_ns` (module
/// doc), or why none; `root` the data root, `lake` its analysis lake.
pub fn read_relations(
    root: &Path,
    lake: &Path,
    market: MarketId,
    symbol: &str,
    as_of_ns: i64,
) -> Result<Vec<RelationEdge>, Cause> {
    let id = instrument_id(root, market, symbol, as_of_ns)?;
    let canonical = canonical_lake(root);
    let source = relation_source(market);
    let unreadable = |what: String| cause("RELATIONS_UNREADABLE", what);
    // Each claim's latest revision known at the instant (`None`: that revision is not one the
    // table can show).
    let mut latest: BTreeMap<String, (u32, Option<RelationEdge>)> = BTreeMap::new();
    for year in years(as_of_ns) {
        let partition =
            relations_partition_segment(source, year).map_err(|e| unreadable(e.to_string()))?;
        let batches = rows_of(
            &canonical,
            RELATIONS_DATASET,
            &partition,
            "src_instrument_id",
            &id,
        )
        .map_err(unreadable)?;
        for batch in &batches {
            visit_relation_rows(batch, |row| {
                let Some(available) = available_ns(row.available_at_ns, row.available_date) else {
                    return Ok(());
                };
                if available > as_of_ns || !matches!(row.relation_kind, "CUSTOMER" | "SUPPLIER") {
                    return Ok(());
                }
                if latest
                    .get(row.source_edge_id)
                    .is_some_and(|held| held.0 >= row.revision)
                {
                    return Ok(());
                }
                let attrs: Value = serde_json::from_str(row.attrs_json).unwrap_or(Value::Null);
                latest.insert(
                    row.source_edge_id.to_owned(),
                    (row.revision, edge_of(market, row, &attrs, available)),
                );
                Ok(())
            })
            .map_err(|e| unreadable(format!("{partition}: {e}")))?;
        }
    }
    let edges: Vec<RelationEdge> = latest.into_values().filter_map(|(_, edge)| edge).collect();
    let Some((day, filing)) = edges
        .iter()
        .map(|e| (e.stated_on.clone(), e.filing.clone()))
        .max()
    else {
        return Err(match market {
            MarketId::Kr => match kept_report(lake, symbol, as_of_ns, "RELATIONS") {
                Err(why) => why,
                Ok(kept) if !kept.business => cause(
                    "RELATIONS_SECTION_NOT_FOUND",
                    format!(
                        "{} 에서 II. 사업의 내용 2–4절(주요 제품 · 원재료 · 매출 및 수주)을 찾지 못함",
                        kept_label(&kept)
                    ),
                ),
                Ok(kept) => cause(
                    "RELATIONS_NONE_STATED",
                    format!(
                        "{} 의 원재료 · 매출 및 수주 절에 이름이 밝혀진 고객 · 공급사 표가 없음 (수집 직후 생산(relations --market KR) 전이면 다음 작업에서 채워짐)",
                        kept_label(&kept)
                    ),
                ),
            },
            MarketId::Us => cause(
                "RELATIONS_NOT_IN_SOURCE",
                "제3자 공급망 데이터셋(Sampoq, 10-K 언어 모델 추출)에 이 회사가 밝힌 고객 · 공급사 행이 없음 — 10-K 를 직접 읽는 1차 공시 경로는 아직 없음",
            ),
        });
    };
    // The latest filing's edges, each counterparty once (its latest period).
    let mut shown: BTreeMap<(String, String), RelationEdge> = BTreeMap::new();
    for edge in edges {
        if edge.stated_on != day || edge.filing != filing {
            continue;
        }
        let key = (edge.kind.clone(), edge.counterparty.clone());
        if shown.get(&key).is_none_or(|held| edge.period > held.period) {
            shown.insert(key, edge);
        }
    }
    Ok(shown.into_values().collect())
}

/// A relation row as the table shows it; `None` when it names no filing or day.
fn edge_of(
    market: MarketId,
    row: &RelationRow<'_>,
    attrs: &Value,
    available: i64,
) -> Option<RelationEdge> {
    let text = |v: &Value| {
        v.as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    let (name, filing, stated_on, ticker, share_pct, attribution) = match market {
        MarketId::Kr => (
            text(&attrs["counterparty_as_written"]),
            text(&attrs["filing"]["rcept_no"]),
            text(&attrs["filing"]["receipt_date"]),
            row.dst_instrument_id
                .and(text(&attrs["resolution"]["stock_code"])),
            if attrs["weight_unit"].as_str() == Some("PERCENT") {
                scaled(row.weight_raw, row.weight_scale)
            } else {
                None
            },
            None,
        ),
        // Sampoq's row: the 10-K's accession, its filing day as the period; no share.
        MarketId::Us => (
            text(&attrs["related_name"]),
            text(&attrs["filing_accession"]),
            Some(row.period.to_owned()),
            row.dst_instrument_id.and(text(&attrs["related_ticker"])),
            None,
            text(&attrs["attribution"]),
        ),
    };
    let as_written = row
        .dst_node
        .split_once(':')
        .map_or(row.dst_node, |(_, rest)| rest);
    Some(RelationEdge {
        kind: row.relation_kind.to_owned(),
        source_kind: row.source_relation_kind.map(str::to_owned),
        counterparty: row.dst_node.to_owned(),
        name: name.unwrap_or_else(|| as_written.to_owned()),
        ticker,
        anonymous: row.dst_node.starts_with("anonymous:"),
        share_pct,
        period: row.period.to_owned(),
        filing: filing?,
        stated_on: stated_on?,
        available_ns: available,
        quality: row.quality.to_owned(),
        attribution,
    })
}

/// `symbol`'s DART corp code as the `opendart_corp_code` reference rows of this month (else the
/// last one) known at `as_of_ns` state it.
fn corp_code(lake: &Path, symbol: &str, as_of_ns: i64) -> Result<Option<String>, String> {
    let today = date_of_ns(as_of_ns);
    let mut best: Option<(i32, u32, String)> = None;
    for back in 0..2 {
        let Some(month) = today
            .with_day(1)
            .and_then(|d| d.checked_sub_months(chrono::Months::new(back)))
        else {
            continue;
        };
        let partition = format!("market=KR/period={}", month.format("%Y-%m"));
        let only = StringEq {
            column: "instrument_id",
            value: symbol,
        };
        let batches = match read_partition_where(
            lake,
            INSTRUMENT_REFERENCE_DATASET,
            &partition,
            Verify::Sha256,
            only,
        ) {
            Ok(outcome) if !outcome.quarantined.is_empty() => {
                return Err(format!(
                    "{partition} 세대 {} 에 격리 파일 {}개",
                    outcome.generation,
                    outcome.quarantined.len()
                ));
            }
            Ok(outcome) => outcome.batches,
            Err(LakeError::NotCommitted { .. }) => continue,
            Err(e) => return Err(format!("{partition}: {e}")),
        };
        for batch in &batches {
            let rows = stock_analysis::staging::reference_rows(batch)
                .map_err(|e| format!("{partition}: {e}"))?;
            for row in rows {
                if row.source_id != "opendart_corp_code"
                    || row.available_at_ns.unwrap_or(row.ingested_at_ns) > as_of_ns
                {
                    continue;
                }
                let Some(code) = row.text("issuer_code") else {
                    continue;
                };
                if best
                    .as_ref()
                    .is_none_or(|held| (row.as_of_date, row.revision) > (held.0, held.1))
                {
                    best = Some((row.as_of_date, row.revision, code.to_owned()));
                }
            }
        }
        if best.is_some() {
            break;
        }
    }
    Ok(best.map(|(_, _, code)| code))
}

/// What dart-business kept of `symbol`'s filer's latest 사업보고서, public at `as_of_ns`, or the
/// blank's cause: `<prefix>_NOT_FETCHED` (no corp code, or not reached), `<prefix>_NOT_AVAILABLE`
/// (received after the instant — the fetcher keeps the latest only), `<prefix>_UNREADABLE`.
fn kept_report(lake: &Path, symbol: &str, as_of_ns: i64, prefix: &str) -> Result<Kept, Cause> {
    let code = |suffix: &str| format!("{prefix}_{suffix}");
    let corp = corp_code(lake, symbol, as_of_ns).map_err(|e| {
        cause(
            &code("UNREADABLE"),
            format!("기준 정보(opendart_corp_code) — {e}"),
        )
    })?;
    let Some(corp) = corp else {
        return Err(cause(
            &code("NOT_FETCHED"),
            "기준 정보에 이 종목의 DART 고유번호(opendart_corp_code)가 없어 사업보고서를 받지 않음",
        ));
    };
    let kept = stock_analysis::relations_kr::kept(lake, &corp).map_err(|e| {
        cause(
            &code("UNREADABLE"),
            format!("사업보고서 수집 기록(bizcorp_{corp}) — {e}"),
        )
    })?;
    let Some(kept) = kept else {
        return Err(cause(
            &code("NOT_FETCHED"),
            "시장 전체 사업보고서 수집(dart-business, 실행마다 호출 · 용량 상한)이 이 회사에 아직 닿지 않았거나, 1년 3개월 안 사업보고서가 없음",
        ));
    };
    let Ok(day) = NaiveDate::parse_from_str(&kept.rcept_dt, "%Y%m%d") else {
        return Err(cause(
            &code("UNREADABLE"),
            format!("bizcorp_{corp}: 접수일 {:?} 을 읽지 못함", kept.rcept_dt),
        ));
    };
    if day_after_ns(stock_analysis::time::date32(day)) > as_of_ns {
        return Err(cause(
            &code("NOT_AVAILABLE"),
            format!(
                "받아 둔 최신 사업보고서({})는 이 시점에 아직 공개 전 — 수집은 회사마다 최신 보고서만 받음",
                kept_label(&kept)
            ),
        ));
    }
    Ok(kept)
}

/// `사업보고서 (2025.12) 2026-03-11 (20260311000100)`.
fn kept_label(kept: &Kept) -> String {
    let day = NaiveDate::parse_from_str(&kept.rcept_dt, "%Y%m%d").map_or_else(
        |_| kept.rcept_dt.clone(),
        |d| d.format("%Y-%m-%d").to_string(),
    );
    format!("{} {day} ({})", kept.report_nm, kept.rcept_no)
}

/// The latest 10-K of `symbol` whose Item 1A `risk_factors.v1` holds at `as_of_ns` (`10-K
/// <filed> (<accession>)`), or none.
fn latest_tenk(lake: &Path, symbol: &str, as_of_ns: i64) -> Result<Option<String>, Cause> {
    let rows = stock_analysis::risk_factors::read(lake, "US", symbol)
        .map_err(|e| cause("SEGMENTS_UNREADABLE", format!("risk_factors.v1 — {e}")))?
        .unwrap_or_default();
    Ok(rows
        .iter()
        .filter(|r| r.kind == Kind::TenKRiskFactor && r.available_at_ns <= as_of_ns)
        .max_by(|x, y| (x.filed_on, &x.receipt_no).cmp(&(y.filed_on, &y.receipt_no)))
        .map(|r| {
            format!(
                "{} {} ({})",
                r.document,
                stock_analysis::time::date_label(r.filed_on),
                r.receipt_no
            )
        }))
}

#[cfg(test)]
mod tests {
    use super::{available_ns, scaled};

    /// A date-only row is knowable from the UTC midnight after its date; an exact one from its
    /// instant; amounts keep their scale.
    #[test]
    fn availability_and_scale() {
        assert_eq!(available_ns(Some(5), Some(1)), Some(5));
        assert_eq!(available_ns(None, Some(0)), Some(86_400_000_000_000));
        assert_eq!(available_ns(None, None), None);
        assert_eq!(scaled(Some(2157), Some(2)), Some(21.57));
        assert_eq!(
            scaled(Some(1_233_042_647_000), Some(0)),
            Some(1_233_042_647_000.0)
        );
        assert_eq!(scaled(None, Some(0)), None);
    }
}
