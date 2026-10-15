//! `stockcore` 분석 lake 바인딩 — `stock_analysis::{deep, filings, provider_cache}` 노출층.
//!
//! 규칙은 여기 없다. 문서 검증(스키마·신원·`pit_cutoff`)·버킷 파티션·추가 전용 커밋·세대 정리·
//! "현재 분석" 선택은 전부 `stock_analysis::deep` 이 소유하고, 이 모듈은 Python 문자열 ↔ 행 변환과
//! 오류 분류만 한다. 디스크 I/O 는 GIL 밖에서 한다(커밋은 fsync·sha256·read-back 포함).
//!
//! 오류: 인자·문서 계약 위반 = `ValueError`, lake 가 거부하거나 읽지 못함 = `RuntimeError`. 문서
//! 하나가 거부돼도 나머지는 저장되고, 거부는 반환값 `refused` 에 위치와 이유로 남는다 — 호출자가
//! 그것을 무시하지 않게 저장소(`CompanyAnalysisStore.save`)가 예외로 올린다.

use std::path::Path;

use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

use stock_analysis::AnalysisError;
use stock_analysis::{deep, read};

fn analysis_err(err: AnalysisError) -> PyErr {
    match err {
        AnalysisError::Invalid(message) => PyValueError::new_err(message),
        other => PyRuntimeError::new_err(other.to_string()),
    }
}

fn now_ns() -> PyResult<i64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_nanos()).ok())
        .ok_or_else(|| PyRuntimeError::new_err("system clock before 1970"))
}

/// `company_analysis.v1` 문서들을 `market` 의 `analysis_deep` 에 추가한다.
///
/// 같은 종목·같은 `analysis_id` 는 이미 있으면 아무것도 안 한다(재시도 멱등). 버킷마다 커밋 한 번.
/// 반환 = `{"offered", "added", "unchanged", "refused": [(위치, 이유)], "partitions": [{"partition",
/// "added", "unchanged", "rows", "generation", "collected", "gc_error"}]}`.
#[pyfunction]
#[pyo3(signature = (lake_root, market, documents, *, writer, now_ns=None))]
fn analysis_deep_put(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    documents: Vec<String>,
    writer: &str,
    now_ns: Option<i64>,
) -> PyResult<Py<PyDict>> {
    if writer.is_empty() || writer.contains(['/', '\\']) {
        return Err(PyValueError::new_err(format!(
            "writer {writer:?} 는 짧은 이름이어야 한다"
        )));
    }
    let now = match now_ns {
        Some(ns) => ns,
        None => self::now_ns()?,
    };
    let lake = Path::new(lake_root);
    let report = py
        .detach(|| deep::put(lake, market, documents, writer, now))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    out.set_item("offered", report.offered)?;
    out.set_item("added", report.added)?;
    out.set_item("unchanged", report.unchanged)?;
    out.set_item("refused", report.refused)?;
    let partitions = PyList::empty(py);
    for p in &report.partitions {
        let item = PyDict::new(py);
        item.set_item("partition", &p.partition)?;
        item.set_item("added", p.added)?;
        item.set_item("unchanged", p.unchanged)?;
        item.set_item("rows", p.rows)?;
        item.set_item("generation", p.generation)?;
        item.set_item("collected", p.collected.clone())?;
        item.set_item("gc_error", p.gc_error.clone())?;
        partitions.append(item)?;
    }
    out.set_item("partitions", partitions)?;
    Ok(out.unbind())
}

/// Conditional append with an exact immutable parent, checked under the partition commit lock.
#[pyfunction]
#[pyo3(signature = (lake_root, market, document, *, writer, parent_analysis_id, parent_document_sha256))]
fn analysis_deep_put_if_current(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    document: String,
    writer: &str,
    parent_analysis_id: &str,
    parent_document_sha256: &str,
) -> PyResult<Py<PyDict>> {
    if writer.is_empty() || writer.contains(['/', '\\']) {
        return Err(PyValueError::new_err(
            "conditional analysis writer must be a short name",
        ));
    }
    let now = self::now_ns()?;
    let report = py
        .detach(|| {
            deep::put_if_current(
                Path::new(lake_root),
                market,
                document,
                writer,
                &deep::ExpectedParent {
                    analysis_id: parent_analysis_id,
                    document_sha256: parent_document_sha256,
                },
                now,
            )
        })
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    out.set_item("added", report.added)?;
    out.set_item("unchanged", report.unchanged)?;
    Ok(out.unbind())
}

/// `symbol` 의 현재 분석 문서(원문 그대로), `analysis_id` 를 주면 그 revision. 없으면 `None`.
#[pyfunction]
#[pyo3(signature = (lake_root, market, symbol, *, analysis_id=None))]
fn analysis_deep_get(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    symbol: &str,
    analysis_id: Option<&str>,
) -> PyResult<Option<String>> {
    let lake = Path::new(lake_root);
    let row = py
        .detach(|| deep::get(lake, market, symbol, analysis_id))
        .map_err(analysis_err)?;
    Ok(row.map(|r| r.document))
}

/// `market` 모든 종목의 현재 분석 `(종목, 문서 원문)`, 종목 순. `all_revisions=True` 면 저장된
/// 모든 revision 의 `(종목, 문서)`(보존 스윕이 옛 revision 의 pin 까지 보게). `written_since_ns` 를
/// 주면 그 시각 이후에 쓰인 문서만(옛 파일에서 옮긴 문서는 그 파일의 mtime 이 쓰인 시각).
///
/// 한 번에 일부만(메모리 인벤토리 #8): `bucket` = 그 버킷(`0..analysis_deep_buckets()`)에 저장된
/// 종목만 — 시장을 버킷 하나씩 걸으면 한 버킷의 문서만 손에 든다. `symbols` = 그 종목들만(그
/// 종목들의 버킷만 읽음, 현재 분석만). 둘을 함께 주거나 `symbols` 에 `all_revisions` 를 주면
/// `ValueError`.
#[pyfunction]
#[pyo3(signature = (lake_root, market, *, all_revisions=false, written_since_ns=None, bucket=None, symbols=None))]
fn analysis_deep_latest(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    all_revisions: bool,
    written_since_ns: Option<i64>,
    bucket: Option<u32>,
    symbols: Option<Vec<String>>,
) -> PyResult<Vec<(String, String)>> {
    let lake = Path::new(lake_root);
    if bucket.is_some() && symbols.is_some() {
        return Err(PyValueError::new_err(
            "bucket 과 symbols 는 둘 중 하나만 — 행을 두 가지로 고르지 않는다",
        ));
    }
    if all_revisions && symbols.is_some() {
        return Err(PyValueError::new_err(
            "symbols 는 현재 분석만 읽는다 — all_revisions 와 함께 쓰지 않는다",
        ));
    }
    let rows: Vec<deep::DeepRow> = py
        .detach(|| match (all_revisions, bucket, symbols.as_deref()) {
            (true, None, _) => deep::read_rows(lake, market),
            (true, Some(bucket), _) => deep::check_bucket(bucket)
                .and_then(|()| deep::read_bucket(lake, market, bucket))
                .map(|(_, rows)| rows),
            // `written_since` filters a bucket at a time: only the documents that pass are held.
            (false, None, None) => match written_since_ns {
                Some(since) => deep::latest_written_since(lake, market, since),
                None => deep::latest(lake, market),
            }
            .map(|m| m.into_values().collect()),
            (false, Some(bucket), _) => {
                deep::latest_in_bucket(lake, market, bucket).map(|m| m.into_values().collect())
            }
            (false, None, Some(symbols)) => {
                deep::latest_of(lake, market, symbols).map(|m| m.into_values().collect())
            }
        })
        .map_err(analysis_err)?;
    Ok(rows
        .into_iter()
        .filter(|r| written_since_ns.is_none_or(|since| r.written_at_ns() >= since))
        .map(|r| (r.instrument_id, r.document))
        .collect())
}

/// 심층 분석 · 점수 문서의 종목 버킷 수(`deep::DEEP_BUCKETS`) — `bucket` 인자는 `0..` 이 수.
#[pyfunction]
fn analysis_deep_buckets() -> u32 {
    deep::DEEP_BUCKETS
}

/// `market` 의 최신 1단 스냅숏 열쇠(디코드 없이, `read::stage1_key_text`) —
/// `"<date>:<universe 세대>:<evaluations 세대>:<periods 세대>"`. 1단이 아직 없으면 `None`.
#[pyfunction]
fn analysis_stage1_key(py: Python<'_>, lake_root: &str, market: &str) -> PyResult<Option<String>> {
    let lake = Path::new(lake_root);
    let key = py
        .detach(|| read::stage1_key(lake, market))
        .map_err(analysis_err)?;
    Ok(key.map(|(date, generations)| read::stage1_key_text(&date, generations)))
}

/// 저장된 심층 분석 문서들을 1단 위에 겹친다 — 데스크가 보이는 바로 그 문서(`read::merge_deep`:
/// 밸류에이션 수치의 생산자는 1단 하나, 리드 6e 2026-10-14). 1단에 없는 종목은 밸류에이션을 뺀 심층
/// 문서(`read::deep_alone`). `documents` = `[(종목, 문서 원문)]`.
///
/// 반환 = `(1단 열쇠, [(종목, 겹친 문서 원문, 사유)])` — 열쇠는 겹친 스냅숏의 것(1단이 없으면 `None`),
/// 객체 JSON 이 아닌 원문은 그대로(호출자의 계약 검사가 사유를 남긴다), 그 종목의 1단 행을 읽지 못하면
/// 원문 `None` + 사유(밸류에이션 없는 문서로 둔갑시키지 않는다). 1단 lake 를 읽지 못하면 `RuntimeError`.
#[pyfunction]
#[allow(clippy::type_complexity)]
fn analysis_merged(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    documents: Vec<(String, String)>,
) -> PyResult<(
    Option<String>,
    Vec<(String, Option<String>, Option<String>)>,
)> {
    let lake = Path::new(lake_root);
    py.detach(|| {
        let snapshot = read::UniverseCache::global().snapshot(lake, market)?;
        let key = snapshot.as_ref().map(|s| s.key_text());
        let merged = documents
            .into_iter()
            .map(|(symbol, text)| {
                let Ok(doc) = deep::parse(&text) else {
                    return (symbol, Some(text), None);
                };
                let layer = match snapshot.as_ref().map(|s| s.document(&symbol)).transpose() {
                    Ok(layer) => layer.flatten(),
                    Err(error) => {
                        let why = format!("1단 분석 행을 읽지 못함 — {error}");
                        return (symbol, None, Some(why));
                    }
                };
                let shown = match &layer {
                    Some(stage1) => read::merge_deep(&doc, stage1).0,
                    None => read::deep_alone(&doc),
                };
                match serde_json::to_string(&shown) {
                    Ok(out) => (symbol, Some(out), None),
                    Err(error) => (
                        symbol,
                        None,
                        Some(format!("겹친 문서 직렬화 실패 — {error}")),
                    ),
                }
            })
            .collect();
        Ok::<_, AnalysisError>((key, merged))
    })
    .map_err(analysis_err)
}

/// `market` 모든 종목의 현재 분석 식별 정보(문서 없이), 종목 순 — `[{"symbol", "analysis_id",
/// "revision", "pit_cutoff", "pit_cutoff_ns", "written_at_ns", "source_path"}]`.
#[pyfunction]
fn analysis_deep_index(py: Python<'_>, lake_root: &str, market: &str) -> PyResult<Py<PyList>> {
    let lake = Path::new(lake_root);
    // A bucket at a time, the documents dropped with their bucket (deep::latest would hold every
    // current document only to strip them here).
    let index = py
        .detach(|| deep::index(lake, market))
        .map_err(analysis_err)?;
    let out = PyList::empty(py);
    for row in index {
        let item = PyDict::new(py);
        item.set_item("symbol", row.symbol)?;
        item.set_item("written_at_ns", row.written_at_ns)?;
        item.set_item("analysis_id", row.analysis_id)?;
        item.set_item("revision", row.revision)?;
        item.set_item("pit_cutoff", row.pit_cutoff)?;
        item.set_item("pit_cutoff_ns", row.pit_cutoff_ns)?;
        item.set_item("source_path", row.source_path)?;
        out.append(item)?;
    }
    Ok(out.unbind())
}

/// `market` 모든 종목의 현재 분석에서 갱신 계획이 읽는 것만, 종목 순 — `[{"symbol", "analysis_id",
/// "pit_cutoff", "pit_cutoff_ns", "written_at_ns", "sections"}]`, `sections` = `[{"section",
/// "source", "blank_reason"}]`(문서가 그 모양의 객체로 읽히지 않으면 `None`). 문서는 버킷 하나씩
/// Rust 안에서 구획만 읽고 버린다 — 문서 전문이 Python 으로 넘어오지 않는다(메모리 인벤토리 §2
/// #1·#2: US 계획이 현재 문서 564 MB 를 통째로 받았다).
#[pyfunction]
fn analysis_deep_states(py: Python<'_>, lake_root: &str, market: &str) -> PyResult<Py<PyList>> {
    let lake = Path::new(lake_root);
    let states = py
        .detach(|| deep::states(lake, market))
        .map_err(analysis_err)?;
    let out = PyList::empty(py);
    for state in states {
        let item = PyDict::new(py);
        item.set_item("symbol", state.symbol)?;
        item.set_item("analysis_id", state.analysis_id)?;
        item.set_item("pit_cutoff", state.pit_cutoff)?;
        item.set_item("pit_cutoff_ns", state.pit_cutoff_ns)?;
        item.set_item("written_at_ns", state.written_at_ns)?;
        match state.sections {
            Some(sections) => {
                let list = PyList::empty(py);
                for section in sections {
                    let entry = PyDict::new(py);
                    entry.set_item("section", section.section)?;
                    entry.set_item("source", section.source)?;
                    entry.set_item("blank_reason", section.blank_reason)?;
                    list.append(entry)?;
                }
                item.set_item("sections", list)?;
            }
            None => item.set_item("sections", py.None())?,
        }
        out.append(item)?;
    }
    Ok(out.unbind())
}

/// 미장 `ticker` 의 N-PORT 펀드 보유(`stock_analysis::nport_models::load_stock_holders`, 등록 펀드·ETF
/// 마다 자기 직전 보고 대비)를 `as_of_ns` 시점으로 — `ui.nport_stock_holders.v1` JSON 문자열, 앞 `limit`
/// 펀드(요약은 전부). 심볼 마스터가 그 시각의 티커를 모르면 `None`. `canonical_root` = `…/lake/canonical`
/// (nport_contributions · 심볼 마스터), `analysis_root` = 분석 lake(발행주식수).
#[pyfunction]
#[pyo3(signature = (canonical_root, analysis_root, ticker, as_of_ns, limit))]
fn nport_stock_holders(
    py: Python<'_>,
    canonical_root: &str,
    analysis_root: &str,
    ticker: &str,
    as_of_ns: i64,
    limit: usize,
) -> PyResult<Option<String>> {
    use stock_analysis::nport_models::{Lakes, load_stock_holders_by_ticker};

    let (canonical, analysis) = (Path::new(canonical_root), Path::new(analysis_root));
    let holders = py
        .detach(|| {
            load_stock_holders_by_ticker(
                Lakes {
                    canonical,
                    analysis,
                },
                ticker,
                as_of_ns,
                limit,
            )
        })
        .map_err(analysis_err)?;
    holders
        .map(|holders| {
            serde_json::to_string(&holders).map_err(|e| PyRuntimeError::new_err(e.to_string()))
        })
        .transpose()
}

/// CUSIP `cusip` 의 SEC 13F 기관 보유(`stock_analysis::sec_13f::ownership`, 분석 lake 의
/// `sec_13f_filings.v1`·`sec_13f_holdings.v1`)를 `as_of_ns` 시점으로 — JSON 문자열
/// `{"snapshot": InstitutionalOwnershipSnapshot.to_dict() | null, "windows": [...],
/// "uncovered_periods": [...]}`. 9자리 영숫자가 아닌 CUSIP 은 `ValueError`.
#[pyfunction]
#[pyo3(signature = (analysis_root, cusip, as_of_ns))]
fn sec_13f_ownership(
    py: Python<'_>,
    analysis_root: &str,
    cusip: &str,
    as_of_ns: i64,
) -> PyResult<String> {
    let analysis = Path::new(analysis_root);
    let ownership = py
        .detach(|| stock_analysis::sec_13f::ownership(analysis, cusip, as_of_ns))
        .map_err(analysis_err)?;
    serde_json::to_string(&ownership).map_err(|e| PyRuntimeError::new_err(e.to_string()))
}

/// 미장 `symbol` 의 SEC 미결제 인도(FTD) 잔고(`stock_analysis::sec_ftd::symbol_balances`, 분석 lake 의
/// `sec_ftd_balances.v1`)를 `as_of_ns` 시점으로 — JSON 문자열 `{"revision", "as_of_ns", "halves",
/// "latest_half", "cusip": {"cusip", "settlement_date", "earlier_cusips"} | null, "rows": [...]}`
/// (`lookback_days` = CUSIP 연결 구간, `limit` = 최근 잔고 행 수). 그 시각까지 공개된 반월 파일이
/// lake 에 없으면 `None`.
#[pyfunction]
#[pyo3(signature = (analysis_root, symbol, as_of_ns, lookback_days, limit))]
fn sec_ftd_symbol(
    py: Python<'_>,
    analysis_root: &str,
    symbol: &str,
    as_of_ns: i64,
    lookback_days: i32,
    limit: usize,
) -> PyResult<Option<String>> {
    let analysis = Path::new(analysis_root);
    let read = py
        .detach(|| {
            stock_analysis::sec_ftd::symbol_balances(analysis, symbol, as_of_ns, lookback_days, limit)
        })
        .map_err(analysis_err)?;
    read.map(|read| serde_json::to_string(&read).map_err(|e| PyRuntimeError::new_err(e.to_string())))
        .transpose()
}

// ── filing documents · digests (`stock_analysis::filings`) ─────────────────

fn outcome_list<'py>(
    py: Python<'py>,
    partitions: &[stock_analysis::docstore::AppendOutcome],
) -> PyResult<Bound<'py, PyList>> {
    let out = PyList::empty(py);
    for p in partitions {
        let item = PyDict::new(py);
        item.set_item("partition", &p.partition)?;
        item.set_item("added", p.added)?;
        item.set_item("replaced", p.replaced)?;
        item.set_item("unchanged", p.unchanged)?;
        item.set_item("rows", p.rows)?;
        item.set_item("generation", p.generation)?;
        item.set_item("gc_error", p.gc_error.clone())?;
        out.append(item)?;
    }
    Ok(out)
}

fn check_writer(writer: &str) -> PyResult<()> {
    if writer.is_empty() || writer.contains(['/', '\\']) {
        return Err(PyValueError::new_err(format!(
            "writer {writer:?} 는 짧은 이름이어야 한다"
        )));
    }
    Ok(())
}

/// 공시 원문 하나를 `filing_documents` 에 추가한다(같은 접수번호·파서 판본이면 아무것도 안 함).
/// 반환 = `{"added", "unchanged", "partitions": [...]}`.
#[pyfunction]
#[pyo3(signature = (lake_root, market, receipt_no, parser_revision, document, *, source_sha256=None, writer, now_ns=None))]
#[allow(clippy::too_many_arguments)]
fn filing_document_put(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    receipt_no: &str,
    parser_revision: &str,
    document: String,
    source_sha256: Option<String>,
    writer: &str,
    now_ns: Option<i64>,
) -> PyResult<Py<PyDict>> {
    check_writer(writer)?;
    let now = match now_ns {
        Some(ns) => ns,
        None => self::now_ns()?,
    };
    let row = stock_analysis::filings::document_row(
        market,
        receipt_no,
        parser_revision,
        source_sha256,
        document,
        writer,
        now,
    )
    .map_err(analysis_err)?;
    let lake = Path::new(lake_root);
    let report = py
        .detach(|| stock_analysis::filings::put_documents(lake, vec![row], now))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    out.set_item("added", report.added)?;
    out.set_item("unchanged", report.unchanged)?;
    out.set_item("partitions", outcome_list(py, &report.partitions)?)?;
    Ok(out.unbind())
}

/// 접수번호들의 최신 원문(`parser_revision` 을 주면 그 판본만) — `{접수번호: {"parser_revision",
/// "source_sha256", "document"}}`. 없는 접수번호는 빠진다. 파티션마다 한 번 읽는다.
#[pyfunction]
#[pyo3(signature = (lake_root, market, receipts, *, parser_revision=None))]
fn filing_documents_get(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    receipts: Vec<String>,
    parser_revision: Option<&str>,
) -> PyResult<Py<PyDict>> {
    let lake = Path::new(lake_root);
    let found = py
        .detach(|| stock_analysis::filings::get_documents(lake, market, &receipts, parser_revision))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    for (receipt, row) in found {
        let item = PyDict::new(py);
        item.set_item("parser_revision", row.parser_revision)?;
        item.set_item("source_sha256", row.source_sha256)?;
        item.set_item("document", row.document)?;
        out.set_item(receipt, item)?;
    }
    Ok(out.unbind())
}

/// LLM 요지 레코드(JSON 원문) 하나를 `filing_digests` 에 추가한다. 반환 = `{"added", "unchanged",
/// "partitions"}`. 레코드가 `filing_llm_digest` 모양(접수번호)이 아니면 `ValueError`.
#[pyfunction]
#[pyo3(signature = (lake_root, market, record, *, writer, now_ns=None))]
fn filing_digest_put(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    record: String,
    writer: &str,
    now_ns: Option<i64>,
) -> PyResult<Py<PyDict>> {
    check_writer(writer)?;
    let now = match now_ns {
        Some(ns) => ns,
        None => self::now_ns()?,
    };
    let row = stock_analysis::filings::digest_row(
        market,
        record,
        format!("producer:{writer}"),
        None,
        now,
    )
    .map_err(PyValueError::new_err)?;
    let lake = Path::new(lake_root);
    let report = py
        .detach(|| stock_analysis::filings::put_digests(lake, vec![row], now))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    out.set_item("added", report.added)?;
    out.set_item("unchanged", report.unchanged)?;
    out.set_item("partitions", outcome_list(py, &report.partitions)?)?;
    Ok(out.unbind())
}

/// 접수번호들의 가장 나중에 쓰인 요지 레코드(JSON 원문) — `{접수번호: 레코드}`.
#[pyfunction]
fn filing_digests_get(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    receipts: Vec<String>,
) -> PyResult<Py<PyDict>> {
    let lake = Path::new(lake_root);
    let found = py
        .detach(|| stock_analysis::filings::get_digests(lake, market, &receipts))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    for (receipt, row) in found {
        out.set_item(receipt, row.record)?;
    }
    Ok(out.unbind())
}

// ── provider response cache (`stock_analysis::provider_cache`) ──────────────

/// 캐시 항목을 쓴다(같은 키는 교체). 반환 = `{"added", "replaced", "unchanged", "partitions"}`.
#[pyfunction]
#[pyo3(signature = (lake_root, source, key, record, *, writer, now_ns=None))]
fn provider_cache_put(
    py: Python<'_>,
    lake_root: &str,
    source: &str,
    key: &str,
    record: String,
    writer: &str,
    now_ns: Option<i64>,
) -> PyResult<Py<PyDict>> {
    check_writer(writer)?;
    let now = match now_ns {
        Some(ns) => ns,
        None => self::now_ns()?,
    };
    let row = stock_analysis::provider_cache::entry(source, key, record, writer, now)
        .map_err(analysis_err)?;
    let lake = Path::new(lake_root);
    let report = py
        .detach(|| stock_analysis::provider_cache::put(lake, vec![row], now))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    out.set_item("added", report.added)?;
    out.set_item("replaced", report.replaced)?;
    out.set_item("unchanged", report.unchanged)?;
    out.set_item("partitions", outcome_list(py, &report.partitions)?)?;
    Ok(out.unbind())
}

/// 키들의 캐시 레코드(JSON 원문) — `{키: 레코드}`. 없는 키는 빠진다.
#[pyfunction]
fn provider_cache_get(
    py: Python<'_>,
    lake_root: &str,
    source: &str,
    keys: Vec<String>,
) -> PyResult<Py<PyDict>> {
    let lake = Path::new(lake_root);
    let found = py
        .detach(|| stock_analysis::provider_cache::get(lake, source, &keys))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    for (key, row) in found {
        out.set_item(key, row.record)?;
    }
    Ok(out.unbind())
}

/// 캐시 키의 파티션(`source=<S>/kind=<K>/bucket=<NNNN>`) — 여러 키를 읽는 쪽이 파티션별로 묶어
/// 파티션마다 한 번만 읽게 한다.
#[pyfunction]
fn provider_cache_partition(source: &str, key: &str) -> PyResult<String> {
    stock_analysis::provider_cache::cache_partition(source, key).map_err(analysis_err)
}

// ── chart bar sets (`stock_analysis::charts`) ───────────────────────────────

/// `chart_series.v1` 문서들을 bar set 저장소에 추가한다(같은 id 는 아무것도 안 함). 반환 =
/// `{"added", "unchanged", "refused": [(위치, 이유)]}`.
#[pyfunction]
#[pyo3(signature = (lake_root, documents, *, writer, now_ns=None))]
fn chart_series_put(
    py: Python<'_>,
    lake_root: &str,
    documents: Vec<String>,
    writer: &str,
    now_ns: Option<i64>,
) -> PyResult<Py<PyDict>> {
    check_writer(writer)?;
    let now = match now_ns {
        Some(ns) => ns,
        None => self::now_ns()?,
    };
    let mut rows = Vec::new();
    let mut refused = Vec::new();
    for (index, document) in documents.into_iter().enumerate() {
        match stock_analysis::charts::series_row(
            document,
            format!("producer:{writer}"),
            None,
            None,
            now,
        ) {
            Ok(row) => rows.push(row),
            Err(why) => refused.push((format!("documents[{index}]"), why)),
        }
    }
    let lake = Path::new(lake_root);
    let outcomes = py
        .detach(|| stock_analysis::charts::put_series(lake, rows, now))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    out.set_item("added", outcomes.iter().map(|o| o.added).sum::<usize>())?;
    out.set_item(
        "unchanged",
        outcomes.iter().map(|o| o.unchanged).sum::<usize>(),
    )?;
    out.set_item("refused", refused)?;
    Ok(out.unbind())
}

/// id 들의 bar set 문서(원문) — `{id: 문서}`. 없는 id 는 빠진다. 버킷마다 한 번 읽는다.
#[pyfunction]
fn chart_series_get(py: Python<'_>, lake_root: &str, ids: Vec<String>) -> PyResult<Py<PyDict>> {
    let lake = Path::new(lake_root);
    let found = py
        .detach(|| stock_analysis::charts::get_series(lake, &ids))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    for (id, row) in found {
        out.set_item(id, row.document)?;
    }
    Ok(out.unbind())
}

/// 모든 latest 포인터 — `[{"market", "symbol", "interval", "bar_set_id", "bar_count", "source",
/// "as_of", "written_at_ns"}]`.
#[pyfunction]
fn chart_latest_all(py: Python<'_>, lake_root: &str) -> PyResult<Py<PyList>> {
    let lake = Path::new(lake_root);
    let rows = py
        .detach(|| stock_analysis::charts::latest(lake))
        .map_err(analysis_err)?;
    let out = PyList::empty(py);
    for row in rows {
        let item = PyDict::new(py);
        item.set_item("market", row.market)?;
        item.set_item("symbol", row.symbol)?;
        item.set_item("interval", row.interval)?;
        item.set_item("bar_set_id", row.bar_set_id)?;
        item.set_item("bar_count", row.bar_count)?;
        item.set_item("source", row.source)?;
        item.set_item("as_of", row.as_of)?;
        item.set_item("written_at_ns", row.written_at_ns)?;
        out.append(item)?;
    }
    Ok(out.unbind())
}

/// 저장된 bar set 을 그 (시장, 종목, 주기)의 latest 로 가리킨다. 저장되지 않은 id 는 `ValueError`.
#[pyfunction]
#[pyo3(signature = (lake_root, bar_set_id, *, now_ns=None))]
fn chart_latest_point(
    py: Python<'_>,
    lake_root: &str,
    bar_set_id: String,
    now_ns: Option<i64>,
) -> PyResult<Py<PyDict>> {
    let now = match now_ns {
        Some(ns) => ns,
        None => self::now_ns()?,
    };
    let lake = Path::new(lake_root);
    let outcome = py
        .detach(|| {
            let stored =
                stock_analysis::charts::get_series(lake, std::slice::from_ref(&bar_set_id))?;
            let Some(row) = stored.get(&bar_set_id) else {
                return Err(stock_analysis::AnalysisError::Invalid(format!(
                    "bar set {bar_set_id} is not stored — store the set before pointing at it"
                )));
            };
            stock_analysis::charts::put_latest(
                lake,
                vec![stock_analysis::charts::latest_of(row, now)],
                now,
            )
        })
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    out.set_item("replaced", outcome.replaced)?;
    out.set_item("added", outcome.added)?;
    out.set_item("unchanged", outcome.unchanged)?;
    Ok(out.unbind())
}

// ── stored score documents (`stock_analysis::scores`) ──────────────────────

/// `company_analysis_scores.v1` 문서들을 저장한다(같은 종목은 교체). 반환 = `{"added", "replaced",
/// "unchanged", "refused": [(위치, 이유)]}`.
#[pyfunction]
#[pyo3(signature = (lake_root, market, documents, *, writer, now_ns=None))]
fn analysis_scores_put(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    documents: Vec<String>,
    writer: &str,
    now_ns: Option<i64>,
) -> PyResult<Py<PyDict>> {
    check_writer(writer)?;
    let now = match now_ns {
        Some(ns) => ns,
        None => self::now_ns()?,
    };
    let mut rows = Vec::new();
    let mut refused = Vec::new();
    for (index, document) in documents.into_iter().enumerate() {
        match stock_analysis::scores::score_row(document, market, format!("producer:{writer}"), now)
        {
            Ok(row) => rows.push(row),
            Err(why) => refused.push((format!("documents[{index}]"), why)),
        }
    }
    let lake = Path::new(lake_root);
    let outcomes = py
        .detach(|| stock_analysis::scores::put(lake, market, rows, now))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    out.set_item("added", outcomes.iter().map(|o| o.added).sum::<usize>())?;
    out.set_item(
        "replaced",
        outcomes.iter().map(|o| o.replaced).sum::<usize>(),
    )?;
    out.set_item(
        "unchanged",
        outcomes.iter().map(|o| o.unchanged).sum::<usize>(),
    )?;
    out.set_item("refused", refused)?;
    Ok(out.unbind())
}

/// `market` 의 저장된 점수 문서 전부 — `{종목: 문서 원문}`. `bucket` 을 주면 그 버킷
/// (`0..analysis_deep_buckets()`, 종목의 심층 분석과 같은 버킷)의 문서만, `symbols` 를 주면 그
/// 종목들의 문서만(그 버킷들만 읽음). 둘을 함께 주면 `ValueError`.
#[pyfunction]
#[pyo3(signature = (lake_root, market, *, bucket=None, symbols=None))]
fn analysis_scores_all(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    bucket: Option<u32>,
    symbols: Option<Vec<String>>,
) -> PyResult<Py<PyDict>> {
    let lake = Path::new(lake_root);
    if bucket.is_some() && symbols.is_some() {
        return Err(PyValueError::new_err(
            "bucket 과 symbols 는 둘 중 하나만 — 문서를 두 가지로 고르지 않는다",
        ));
    }
    let rows = py
        .detach(|| match (bucket, symbols.as_deref()) {
            (None, None) => stock_analysis::scores::all(lake, market),
            (Some(bucket), _) => stock_analysis::scores::in_bucket(lake, market, bucket),
            (None, Some(symbols)) => stock_analysis::scores::of(lake, market, symbols),
        })
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    for (symbol, row) in rows {
        out.set_item(symbol, row.document)?;
    }
    Ok(out.unbind())
}

/// Immutable score receipts, oldest first. Presence also identifies the archive-safe writer.
#[pyfunction]
fn analysis_scores_history(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    symbol: &str,
) -> PyResult<Vec<String>> {
    let rows = py
        .detach(|| stock_analysis::scores::history(Path::new(lake_root), market, symbol))
        .map_err(analysis_err)?;
    Ok(rows.into_iter().map(|row| row.document).collect())
}

/// Original captured research/packet documents; no publication or source-currentness claim.
#[pyfunction]
#[pyo3(signature = (lake_root, market, symbol, documents, *, writer))]
fn analysis_artifacts_put(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    symbol: &str,
    documents: Vec<(String, String, String)>,
    writer: &str,
) -> PyResult<Py<PyDict>> {
    let now = self::now_ns()?;
    let rows = documents
        .into_iter()
        .map(|(kind, mode, text)| {
            stock_analysis::artifacts::artifact_row(text, market, symbol, &kind, &mode, writer, now)
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(analysis_err)?;
    let hashes: Vec<_> = rows.iter().map(|row| row.document_sha256.clone()).collect();
    let reports = py
        .detach(|| stock_analysis::artifacts::put(Path::new(lake_root), rows, now))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    out.set_item("document_sha256", hashes)?;
    out.set_item("capture_attempt_ns", now)?;
    out.set_item("added", reports.iter().map(|r| r.added).sum::<usize>())?;
    out.set_item(
        "unchanged",
        reports.iter().map(|r| r.unchanged).sum::<usize>(),
    )?;
    Ok(out.unbind())
}

/// Captured bytes by first archiver capture clock; no commit/publication visibility claim.
#[pyfunction]
#[pyo3(signature = (lake_root, market, symbol, *, kind=None, as_of_ns=None))]
fn analysis_artifacts_history(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    symbol: &str,
    kind: Option<&str>,
    as_of_ns: Option<i64>,
) -> PyResult<Py<PyList>> {
    let rows = py
        .detach(|| {
            stock_analysis::artifacts::history(Path::new(lake_root), market, symbol, kind, as_of_ns)
        })
        .map_err(analysis_err)?;
    let out = PyList::empty(py);
    for row in rows {
        let item = PyDict::new(py);
        item.set_item("market", row.market)?;
        item.set_item("symbol", row.instrument_id)?;
        item.set_item("kind", row.kind)?;
        item.set_item("document_sha256", row.document_sha256)?;
        item.set_item("source_analysis_id", row.source_analysis_id)?;
        item.set_item("source_revision", row.source_revision)?;
        item.set_item("source_pit_cutoff", row.source_pit_cutoff)?;
        item.set_item("capture_mode", row.capture_mode)?;
        item.set_item("document", row.document)?;
        item.set_item("archived_at_ns", row.archived_at_ns)?;
        item.set_item("writer", row.writer)?;
        out.append(item)?;
    }
    Ok(out.unbind())
}

/// Exact-source lock around a short Python cache write; model generation is outside this call.
#[pyfunction]
#[pyo3(signature = (lake_root, market, symbol, *, analysis_id, document_sha256, operation))]
fn analysis_deep_with_current(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    symbol: &str,
    analysis_id: &str,
    document_sha256: &str,
    operation: Py<PyAny>,
) -> PyResult<Py<PyAny>> {
    let expected = deep::ExpectedParent {
        analysis_id,
        document_sha256,
    };
    let guard = py
        .detach(|| deep::lock_current_source(Path::new(lake_root), market, symbol, &expected))
        .map_err(analysis_err)?;
    let result = operation.call0(py);
    let release = py
        .detach(|| guard.release())
        .map_err(|error| PyRuntimeError::new_err(error.to_string()));
    match (result, release) {
        (Err(error), Err(release_error)) => {
            release_error.set_cause(py, Some(error));
            Err(release_error)
        }
        (Err(error), Ok(())) => Err(error),
        (Ok(_), Err(error)) => Err(error),
        (Ok(value), Ok(())) => Ok(value),
    }
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(knowledge_events_capture, m)?)?;
    m.add_function(wrap_pyfunction!(knowledge_events_put, m)?)?;
    m.add_function(wrap_pyfunction!(knowledge_events_history, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_deep_with_current, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_artifacts_put, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_artifacts_history, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_scores_put, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_scores_all, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_deep_buckets, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_scores_history, m)?)?;
    m.add_function(wrap_pyfunction!(chart_series_put, m)?)?;
    m.add_function(wrap_pyfunction!(chart_series_get, m)?)?;
    m.add_function(wrap_pyfunction!(chart_latest_all, m)?)?;
    m.add_function(wrap_pyfunction!(chart_latest_point, m)?)?;
    m.add_function(wrap_pyfunction!(provider_cache_partition, m)?)?;
    m.add_function(wrap_pyfunction!(filing_document_put, m)?)?;
    m.add_function(wrap_pyfunction!(filing_documents_get, m)?)?;
    m.add_function(wrap_pyfunction!(filing_digest_put, m)?)?;
    m.add_function(wrap_pyfunction!(filing_digests_get, m)?)?;
    m.add_function(wrap_pyfunction!(provider_cache_put, m)?)?;
    m.add_function(wrap_pyfunction!(provider_cache_get, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_deep_index, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_deep_states, m)?)?;
    m.add_function(wrap_pyfunction!(nport_stock_holders, m)?)?;
    m.add_function(wrap_pyfunction!(sec_13f_ownership, m)?)?;
    m.add_function(wrap_pyfunction!(sec_ftd_symbol, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_stage1_key, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_merged, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_deep_put, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_deep_put_if_current, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_deep_get, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_deep_latest, m)?)?;
    m.add_function(wrap_pyfunction!(acc_inputs_put, m)?)?;
    m.add_function(wrap_pyfunction!(acc_inputs_names, m)?)?;
    m.add_function(wrap_pyfunction!(acc_inputs_document, m)?)?;
    Ok(())
}

// ── HIDDEN_GEM input snapshots (`stock_analysis::acc_inputs`) ───────────────

/// One `acc_inputs.v1` document (its JSON text) → its snapshot partition. 반환 =
/// `{"partition", "rows", "generation", "added"}` (`added` False = 같은 스냅샷이 이미 있다).
/// 다른 내용이 같은 파티션에 있으면 `ValueError`.
#[pyfunction]
fn acc_inputs_put(py: Python<'_>, lake_root: &str, document: String) -> PyResult<Py<PyDict>> {
    let lake = Path::new(lake_root);
    let report = py
        .detach(|| stock_analysis::acc_inputs::put(lake, document.as_bytes()))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    out.set_item("partition", report.partition)?;
    out.set_item("rows", report.rows)?;
    out.set_item("generation", report.generation)?;
    out.set_item("added", report.added)?;
    Ok(out.unbind())
}

/// 한 시장의 스냅샷 — JSON 생산자의 파일 이름(`<as_of>.<ns>.acc_inputs.v1.json`), 오래된 것부터.
#[pyfunction]
fn acc_inputs_names(py: Python<'_>, lake_root: &str, market: &str) -> PyResult<Vec<String>> {
    let lake = Path::new(lake_root);
    py.detach(|| stock_analysis::acc_inputs::snapshot_names(lake, market))
        .map_err(analysis_err)
}

/// 이름 하나의 `acc_inputs.v1` 문서(JSON 텍스트, 키 정렬).
#[pyfunction]
fn acc_inputs_document(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    name: &str,
) -> PyResult<String> {
    let lake = Path::new(lake_root);
    let bytes = py
        .detach(|| stock_analysis::acc_inputs::snapshot_bytes(lake, market, name))
        .map_err(analysis_err)?;
    String::from_utf8(bytes).map_err(|e| PyRuntimeError::new_err(e.to_string()))
}

/// Compact metadata from one verified read per requested knowledge partition.
#[pyfunction]
fn knowledge_events_capture(
    py: Python<'_>,
    lake_root: &str,
    identities: Vec<(String, String)>,
    as_of_ns: i64,
) -> PyResult<String> {
    let captured = py
        .detach(|| {
            stock_analysis::knowledge::reference_capture(
                Path::new(lake_root),
                &identities,
                as_of_ns,
            )
        })
        .map_err(analysis_err)?;
    serde_json::to_string(&captured)
        .map_err(|_| PyRuntimeError::new_err("knowledge capture serialization failed"))
}

/// Original knowledge summary bytes and local publisher phase observations.
#[pyfunction]
#[pyo3(signature = (lake_root, documents, *, writer))]
fn knowledge_events_put(
    py: Python<'_>,
    lake_root: &str,
    documents: Vec<(String, String, String)>,
    writer: &str,
) -> PyResult<Py<PyDict>> {
    let now = self::now_ns()?;
    let rows = documents
        .into_iter()
        .map(|(id, phase, text)| stock_analysis::knowledge::event(text, &id, &phase, writer, now))
        .collect::<Result<Vec<_>, _>>()
        .map_err(analysis_err)?;
    let reports = py
        .detach(|| stock_analysis::knowledge::put(Path::new(lake_root), rows, now))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    out.set_item("observation_attempt_ns", now)?;
    out.set_item("added", reports.iter().map(|r| r.added).sum::<usize>())?;
    out.set_item(
        "unchanged",
        reports.iter().map(|r| r.unchanged).sum::<usize>(),
    )?;
    Ok(out.unbind())
}

/// Observations filtered by measured local clock, not declared registration or upstream time.
#[pyfunction]
#[pyo3(signature = (lake_root, kind, item_id, *, as_of_ns=None))]
fn knowledge_events_history(
    py: Python<'_>,
    lake_root: &str,
    kind: &str,
    item_id: &str,
    as_of_ns: Option<i64>,
) -> PyResult<Py<PyList>> {
    let rows = py
        .detach(|| {
            stock_analysis::knowledge::history(Path::new(lake_root), kind, item_id, as_of_ns)
        })
        .map_err(analysis_err)?;
    let out = PyList::empty(py);
    for row in rows {
        let item = PyDict::new(py);
        item.set_item("item_id", row.item_id)?;
        item.set_item("kind", row.kind)?;
        item.set_item("event_id", row.event_id)?;
        item.set_item("phase", row.phase)?;
        item.set_item("document_sha256", row.document_sha256)?;
        item.set_item("declared_registered_at", row.declared_registered_at)?;
        item.set_item("document", row.document)?;
        item.set_item("writer", row.writer)?;
        item.set_item("observed_at_ns", row.observed_at_ns)?;
        out.append(item)?;
    }
    Ok(out.unbind())
}
