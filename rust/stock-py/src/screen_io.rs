//! `stockcore` bindings of the core screens in the analysis lake (`core_screen.v1` +
//! `core_screen_rows.v1`, `stock_analysis::core_screen`) — what replaced the per-date
//! `core_screen/<M>_<date>.json` files (CLEAN-5). Documents cross as JSON text: the producer's
//! `CoreScreenSnapshot.to_dict()` in, the same document out.

use std::path::PathBuf;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

use stock_analysis::core_screen;

fn analysis_err(err: stock_analysis::error::AnalysisError) -> PyErr {
    PyRuntimeError::new_err(err.to_string())
}

fn wall_ns() -> PyResult<i64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_nanos()).ok())
        .ok_or_else(|| PyRuntimeError::new_err("system clock before 1970"))
}

fn to_text(value: &serde_json::Value) -> PyResult<String> {
    serde_json::to_string(value).map_err(|err| PyRuntimeError::new_err(err.to_string()))
}

/// Stores one `core_screen.v1` document (`document` = its JSON text): the ranked rows replace the
/// session's rows partition, then the head is upserted. Returns `{"market", "trading_date",
/// "document_sha256", "rows", "rows_generation", "head_generation", "unchanged"}`.
#[pyfunction]
fn core_screen_put<'py>(
    py: Python<'py>,
    analysis_root: &str,
    document: &str,
) -> PyResult<Bound<'py, PyDict>> {
    let root = PathBuf::from(analysis_root);
    let text = document.to_string();
    let now = wall_ns()?;
    let outcome = py
        .detach(|| core_screen::put(&root, &text, now))
        .map_err(analysis_err)?;
    let out = PyDict::new(py);
    out.set_item("market", outcome.market)?;
    out.set_item("trading_date", outcome.trading_date)?;
    out.set_item("document_sha256", outcome.document_sha256)?;
    out.set_item("rows", outcome.rows)?;
    out.set_item("rows_generation", outcome.rows_generation)?;
    out.set_item("head_generation", outcome.head_generation)?;
    out.set_item("unchanged", outcome.unchanged)?;
    Ok(out)
}

/// The stored screen of `market` on `trading_date` (`YYYY-MM-DD`) as JSON text, `None` when none is
/// stored. A head whose rows partition holds another document is an error (half-written screen).
#[pyfunction]
fn core_screen_get(
    py: Python<'_>,
    analysis_root: &str,
    market: &str,
    trading_date: &str,
) -> PyResult<Option<String>> {
    let root = PathBuf::from(analysis_root);
    let (market, day) = (market.to_string(), trading_date.to_string());
    let doc = py
        .detach(|| core_screen::get(&root, &market, &day))
        .map_err(analysis_err)?;
    doc.as_ref().map(to_text).transpose()
}

/// The trading dates (`YYYY-MM-DD`, ascending) whose screen of `market` is stored.
#[pyfunction]
fn core_screen_dates(py: Python<'_>, analysis_root: &str, market: &str) -> PyResult<Vec<String>> {
    let root = PathBuf::from(analysis_root);
    let market = market.to_string();
    py.detach(|| core_screen::dates(&root, &market))
        .map_err(analysis_err)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(core_screen_put, m)?)?;
    m.add_function(wrap_pyfunction!(core_screen_get, m)?)?;
    m.add_function(wrap_pyfunction!(core_screen_dates, m)?)?;
    Ok(())
}
