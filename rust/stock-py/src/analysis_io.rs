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
use stock_analysis::deep;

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
#[pyfunction]
#[pyo3(signature = (lake_root, market, *, all_revisions=false, written_since_ns=None))]
fn analysis_deep_latest(
    py: Python<'_>,
    lake_root: &str,
    market: &str,
    all_revisions: bool,
    written_since_ns: Option<i64>,
) -> PyResult<Vec<(String, String)>> {
    let lake = Path::new(lake_root);
    let rows: Vec<deep::DeepRow> = py
        .detach(|| {
            if all_revisions {
                deep::read_rows(lake, market)
            } else {
                deep::latest(lake, market).map(|m| m.into_values().collect())
            }
        })
        .map_err(analysis_err)?;
    Ok(rows
        .into_iter()
        .filter(|r| written_since_ns.is_none_or(|since| r.written_at_ns() >= since))
        .map(|r| (r.instrument_id, r.document))
        .collect())
}

/// `market` 모든 종목의 현재 분석 식별 정보(문서 없이), 종목 순 — `[{"symbol", "analysis_id",
/// "revision", "pit_cutoff", "pit_cutoff_ns", "written_at_ns", "source_path"}]`.
#[pyfunction]
fn analysis_deep_index(py: Python<'_>, lake_root: &str, market: &str) -> PyResult<Py<PyList>> {
    let lake = Path::new(lake_root);
    let latest = py
        .detach(|| deep::latest(lake, market))
        .map_err(analysis_err)?;
    let out = PyList::empty(py);
    for (symbol, row) in latest {
        let item = PyDict::new(py);
        item.set_item("symbol", symbol)?;
        item.set_item("written_at_ns", row.written_at_ns())?;
        item.set_item("analysis_id", row.analysis_id)?;
        item.set_item("revision", row.revision)?;
        item.set_item("pit_cutoff", row.pit_cutoff)?;
        item.set_item("pit_cutoff_ns", row.pit_cutoff_ns)?;
        item.set_item("source_path", row.source_path)?;
        out.append(item)?;
    }
    Ok(out.unbind())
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

/// `market` 의 저장된 점수 문서 전부 — `{종목: 문서 원문}`.
#[pyfunction]
fn analysis_scores_all(py: Python<'_>, lake_root: &str, market: &str) -> PyResult<Py<PyDict>> {
    let lake = Path::new(lake_root);
    let rows = py
        .detach(|| stock_analysis::scores::all(lake, market))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    for (symbol, row) in rows {
        out.set_item(symbol, row.document)?;
    }
    Ok(out.unbind())
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(analysis_scores_put, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_scores_all, m)?)?;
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
    m.add_function(wrap_pyfunction!(analysis_deep_put, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_deep_get, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_deep_latest, m)?)?;
    Ok(())
}
