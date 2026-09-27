//! `stockcore` 분석 lake 바인딩 — `stock_analysis::deep`(`analysis_deep.v1`) 노출층.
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

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(analysis_deep_index, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_deep_put, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_deep_get, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_deep_latest, m)?)?;
    Ok(())
}
