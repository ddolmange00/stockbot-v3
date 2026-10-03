//! `stockcore` bindings of the analysis lake's `instrument_reference` the KR daily readers need
//! (CLEAN-5): the board and cap of every KR instrument as of a date (the membership and caps the
//! per-date JSON ledger's readers took from the value-master file and each day's official
//! `MKTCAP`), and the staged-reference ingest the collector's binary runs (so a test or a tool
//! commits reference rows through the same code). The rule is `stock_analysis::market_breadth`'s
//! (`kr_membership`); this file converts.

use std::path::Path;

use chrono::NaiveDate;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};

use stock_analysis::compute::{read_references, reference_months};
use stock_analysis::ingest::ingest_reference;
use stock_analysis::market_breadth::kr_membership;
use stock_analysis::price_basis::bar_date;
use stock_analysis::staging::read_staging;
use stock_analysis::time::{date_label, date32};
use stock_domain::market::MarketId;

/// `(partition, staged, added, generation)` of one partition an ingest touched.
type IngestLine = (String, usize, usize, Option<u64>);

fn analysis_err(err: stock_analysis::error::AnalysisError) -> PyErr {
    PyRuntimeError::new_err(err.to_string())
}

/// The KR reference as of `date` (`YYYY-MM-DD`), read as of `known_at_ns`: `{"boards": {board:
/// [symbol]}, "caps": {symbol: (cap, source, as_of YYYYMMDD)}, "rows_read", "board_as_of"}` —
/// board = the latest `kis_sector_master` row as of `date` (`KOSPI`/`KOSDAQ` only), cap = the latest
/// `krx_openapi_daily` row, else `kis_value_master`, as of `date`. The partitions read are the
/// month before `date` through the month of `known_at_ns`.
#[pyfunction]
#[pyo3(signature = (analysis_root, date, *, known_at_ns))]
fn analysis_kr_reference<'py>(
    py: Python<'py>,
    analysis_root: &str,
    date: &str,
    known_at_ns: i64,
) -> PyResult<Bound<'py, PyDict>> {
    let day = NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_err(|_| PyValueError::new_err(format!("date 는 YYYY-MM-DD 다: {date:?}")))?;
    let at = date32(day);
    let known_day = bar_date(MarketId::Kr, known_at_ns).max(at);
    let months = reference_months(at, known_day);
    let root = Path::new(analysis_root).to_path_buf();
    let rows = py
        .detach(|| read_references(&root, "KR", &months))
        .map_err(analysis_err)?;
    let membership = kr_membership(&rows, at, at);
    let out = PyDict::new(py);
    let boards = PyDict::new(py);
    for (board, members) in &membership.boards {
        boards.set_item(board, PyList::new(py, members)?)?;
    }
    out.set_item("boards", boards)?;
    let caps = PyDict::new(py);
    for (symbol, (cap, source, as_of)) in &membership.caps {
        caps.set_item(
            symbol,
            (*cap, source.as_str(), date_label(*as_of).replace('-', "")),
        )?;
    }
    out.set_item("caps", caps)?;
    out.set_item("rows_read", membership.rows_read)?;
    out.set_item(
        "board_as_of",
        membership.board_as_of.map(|(lo, hi)| {
            (
                date_label(lo).replace('-', ""),
                date_label(hi).replace('-', ""),
            )
        }),
    )?;
    Ok(out)
}

/// Commits the reference rows of `market` staged in the collector's SQLite file `staging` to the
/// analysis lake `analysis_root` (`stock-analysis ingest`'s reference half): one generation per
/// as-of month partition that changed. Returns `[(partition, staged, added, generation)]`.
#[pyfunction]
fn analysis_reference_ingest(
    py: Python<'_>,
    analysis_root: &str,
    staging: &str,
    market: &str,
) -> PyResult<Vec<IngestLine>> {
    let root = Path::new(analysis_root).to_path_buf();
    let staging = Path::new(staging).to_path_buf();
    let market = market.to_string();
    let reports = py
        .detach(|| {
            let (references, _periods) = read_staging(&staging, &market)?;
            ingest_reference(&root, &market, &references)
        })
        .map_err(analysis_err)?;
    Ok(reports
        .into_iter()
        .map(|r| (r.partition, r.staged, r.added, r.generation))
        .collect())
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(analysis_kr_reference, m)?)?;
    m.add_function(wrap_pyfunction!(analysis_reference_ingest, m)?)?;
    Ok(())
}
