//! `stockcore` daily-panel bindings — the lake readers that replaced the per-date JSON ledgers
//! (`data/us/state/us_market_ohlcv_history/US_<date>.json`, `us_breadth_daily.json`).
//!
//! * [`bars_daily_panel`] — the `D1` bars of a session range for the wanted instruments, one value
//!   per bar (`stock_data::bars_ingest::panel`: the highest revision known at an instant), with the
//!   per-session instrument counts and the sessions the lineage says were collected.
//! * [`bars_breadth_internals`] — the same panel folded into the market-breadth kernel
//!   (`stock_data::breadth`, the port of `stockbot/market_data/breadth_internals.py`), the US
//!   corporate-action guard injected with the caller's limit.
//! * [`bars_view_panel`] — the panel read through each lane's corporate-action view
//!   (`stock_analysis::market_breadth::view_lane`, DAT-13 back-adjusted, cut where nothing
//!   explains a break) — the KR daily-bar reader that replaced `market_ohlcv_history/KR_*.json`.
//! * [`bars_kr_breadth`] — the KR market internals per board, the KR-wide one-session snapshot
//!   and the cap concentration (`stock_analysis::market_breadth::kr_breadth`).
//!
//! The month partitions are read here, in Rust, so a market's ~6,000 instruments × hundreds of
//! sessions never cross into Python as row dicts — only the columns a reader asked for do. No
//! rule lives here; the crate owns the choice of revision and the breadth arithmetic.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use arrow::array::{Array, Int64Array, StringArray, UInt8Array, UInt32Array};
use chrono::NaiveDate;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString};

use stock_analysis::compute::{read_references, reference_months};
use stock_analysis::market_breadth::{
    KR_BREADTH_RULE, KrBreadthParams, PanelBasis, kr_breadth, kr_membership, view_lane,
};
use stock_analysis::time::date32;
use stock_data::bar::Bar;
use stock_data::bars_ingest::panel::{
    DailyPanel, DailyPanelBuilder, PanelRow, rescale, ticks_to_f64,
};
use stock_data::breadth::{
    BreadthField, BreadthInternalsAccumulator, BreadthInternalsParams, CaJump, log_return_jump,
};
use stock_data::calendar::market_tz;
use stock_data::market_breadth::{MarketBreadthParams, MarketBreadthSnapshot};
use stock_data::official_value::with_official_value;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_lake::d1_session::SessionReport;
use stock_lake::daily_values::DailyValueBook;
use stock_lake::layout;

use crate::bars_io::{
    DATASET, bars_partition_of, kernel_err, lake_err, read_d1_view, sessions_dict, typed,
};

fn date_of(text: &str, what: &str) -> PyResult<NaiveDate> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(text, "%Y%m%d"))
        .map_err(|_| {
            PyValueError::new_err(format!("{what} 는 YYYY-MM-DD 또는 YYYYMMDD 다: {text:?}"))
        })
}

fn key_of(day: NaiveDate) -> String {
    day.format("%Y%m%d").to_string()
}

/// A panel, the `(partition, generation)` pairs it read, and what the one-bar-per-session rule
/// dropped from them.
type PanelRead = (DailyPanel, Vec<(String, u64)>, SessionReport);

/// Reads the `D1` month partitions `start..=end` touches into a panel. A partition with
/// quarantined files is refused (a short history read as whole would be a false fact). Each
/// partition is read one bar per instrument and session as of `known_at_ns`
/// ([`read_d1_view`]); what that dropped comes back third.
fn read_panel(
    py: Python<'_>,
    root: &str,
    market: &str,
    start: NaiveDate,
    end: NaiveDate,
    wanted: Option<HashSet<String>>,
    known_at_ns: Option<i64>,
) -> PyResult<PanelRead> {
    if end < start {
        return Err(PyValueError::new_err(format!(
            "끝 {end} 가 시작 {start} 보다 앞이다"
        )));
    }
    let market_id =
        MarketId::from_code(market).map_err(|err| PyValueError::new_err(err.to_string()))?;
    let mut builder = DailyPanelBuilder::new(market_tz(market_id), start, end, wanted, known_at_ns);
    let root_path = Path::new(root);
    let mut generations = Vec::new();
    let mut sessions = SessionReport::default();
    for month in DailyPanelBuilder::month_starts(start, end) {
        let partition = bars_partition_of(market_id, Timeframe::D1, &month.to_string())?;
        let dir = layout::partition_dir(root_path, DATASET, &partition).map_err(lake_err)?;
        if py
            .detach(|| layout::read_current(&dir))
            .map_err(lake_err)?
            .is_none()
        {
            continue;
        }
        let (read, split) = read_d1_view(py, root_path, &partition, known_at_ns)?;
        if !read.quarantined.is_empty() {
            return Err(PyRuntimeError::new_err(format!(
                "bars {partition} generation {} 에 격리된 파일이 있다 — 짧아진 이력을 온전한 것으로 읽지 않는다",
                read.generation
            )));
        }
        sessions.absorb(split);
        builder
            .add_lineage(&read.source_revisions)
            .map_err(kernel_err)?;
        for batch in &read.batches {
            let instrument = typed::<StringArray>(batch, "instrument_id")?;
            let ts = typed::<Int64Array>(batch, "ts_ns")?;
            let open = typed::<Int64Array>(batch, "open")?;
            let high = typed::<Int64Array>(batch, "high")?;
            let low = typed::<Int64Array>(batch, "low")?;
            let close = typed::<Int64Array>(batch, "close")?;
            let scale = typed::<UInt8Array>(batch, "price_scale")?;
            let volume = typed::<Int64Array>(batch, "volume")?;
            let turnover = typed::<Int64Array>(batch, "turnover")?;
            let pit = typed::<Int64Array>(batch, "pit_available_at_ns")?;
            let source = typed::<StringArray>(batch, "source_id")?;
            let revision = typed::<UInt32Array>(batch, "revision")?;
            for i in 0..batch.num_rows() {
                builder.add_row(PanelRow {
                    instrument_id: instrument.value(i),
                    ts_ns: ts.value(i),
                    open: open.value(i),
                    high: high.value(i),
                    low: low.value(i),
                    close: close.value(i),
                    price_scale: scale.value(i),
                    volume: volume.value(i),
                    turnover: (!turnover.is_null(i)).then(|| turnover.value(i)),
                    pit_available_at_ns: pit.value(i),
                    source_id: source.value(i),
                    revision: i64::from(revision.value(i)),
                });
            }
        }
        generations.push((partition, read.generation));
    }
    Ok((builder.finish(), generations, sessions))
}

fn common_dict<'py>(
    py: Python<'py>,
    panel: &DailyPanel,
    generations: Vec<(String, u64)>,
    sessions: &SessionReport,
) -> PyResult<Bound<'py, PyDict>> {
    let out = PyDict::new(py);
    let rows = PyDict::new(py);
    for (day, count) in &panel.session_rows {
        rows.set_item(key_of(*day), count)?;
    }
    out.set_item("session_rows", rows)?;
    out.set_item(
        "covered",
        panel.covered.iter().map(|d| key_of(*d)).collect::<Vec<_>>(),
    )?;
    out.set_item("generations", generations)?;
    out.set_item("unknown_yet", panel.unknown_yet)?;
    out.set_item("d1_sessions", sessions_dict(py, sessions)?)?;
    Ok(out)
}

/// The `D1` bars of sessions `start..=end` (market-local dates) from the lake.
///
/// `symbols` = the instruments to return (all when `None`); `known_at_ns` = the reading instant —
/// a row received later is not read, and of the rows known then a bar is its highest revision.
///
/// Returns `{"bars": {instrument: {"days": [YYYYMMDD], "open"/"high"/"low"/"close": [float],
/// "volume": [int], "turnover": [float | None], "source": [source_id]}}, "session_rows":
/// {YYYYMMDD: instruments with a bar}, "covered": [YYYYMMDD with a D1 coverage marker],
/// "generations": [(partition, generation)], "unknown_yet": rows not known at the instant}`.
/// Prices are `ticks / 10**price_scale` as Python's true division gives them. A wanted instrument
/// with no bar is absent from `bars`.
#[pyfunction]
#[pyo3(signature = (root, market, start, end, *, symbols=None, known_at_ns=None))]
fn bars_daily_panel<'py>(
    py: Python<'py>,
    root: &str,
    market: &str,
    start: &str,
    end: &str,
    symbols: Option<Vec<String>>,
    known_at_ns: Option<i64>,
) -> PyResult<Bound<'py, PyDict>> {
    let start = date_of(start, "start")?;
    let end = date_of(end, "end")?;
    let wanted = symbols.map(|list| list.into_iter().collect::<HashSet<String>>());
    let (panel, generations, sessions) =
        read_panel(py, root, market, start, end, wanted, known_at_ns)?;
    let sources: Vec<Bound<'py, PyString>> =
        panel.sources.iter().map(|s| PyString::new(py, s)).collect();
    let bars = PyDict::new(py);
    for (instrument, list) in &panel.bars {
        let entry = PyDict::new(py);
        let days = PyList::empty(py);
        let open = PyList::empty(py);
        let high = PyList::empty(py);
        let low = PyList::empty(py);
        let close = PyList::empty(py);
        let volume = PyList::empty(py);
        let turnover = PyList::empty(py);
        let source = PyList::empty(py);
        for bar in list {
            let scale = i64::from(bar.price_scale);
            days.append(key_of(bar.day))?;
            open.append(ticks_to_f64(bar.open, scale))?;
            high.append(ticks_to_f64(bar.high, scale))?;
            low.append(ticks_to_f64(bar.low, scale))?;
            close.append(ticks_to_f64(bar.close, scale))?;
            volume.append(bar.volume)?;
            turnover.append(bar.turnover.map(|t| ticks_to_f64(t, scale)))?;
            source.append(&sources[bar.source])?;
        }
        entry.set_item("days", days)?;
        entry.set_item("open", open)?;
        entry.set_item("high", high)?;
        entry.set_item("low", low)?;
        entry.set_item("close", close)?;
        entry.set_item("volume", volume)?;
        entry.set_item("turnover", turnover)?;
        entry.set_item("source", source)?;
        bars.set_item(instrument, entry)?;
    }
    let out = common_dict(py, &panel, generations, &sessions)?;
    out.set_item("bars", bars)?;
    Ok(out)
}

/// Market-breadth internals of the last session of `sessions` (the caller's trading-day axis,
/// ascending, the judged session last) from the lake's `D1` bars.
///
/// `ca_log_return_limit` = the corporate-action guard (`|ln(close/previous)| >= limit` inside a
/// window drops the symbol from that axis — the US screen's `has_corporate_action_jump`); `None` =
/// no guard (the kernel then says `CA_GUARD_NOT_INJECTED`). The other knobs are
/// `BreadthInternalsParams`'.
///
/// Returns `{"snapshot": <the kernel's flat record> | None, "symbols_seen", "invalid_bars",
/// "session_rows", "covered", "generations", "unknown_yet"}` — `snapshot` is `None` when fewer than
/// `min_members` symbols traded on the judged session. A bar the kernel's `Bar` refuses (inverted,
/// negative volume) is counted in `invalid_bars` and not fed.
#[pyfunction]
#[pyo3(signature = (
    root, market, sessions, *, symbols=None, known_at_ns=None, ca_log_return_limit=None,
    ma_windows=vec![20, 50, 200], high_low_window=252, ad_smoothing_sessions=10, min_members=20,
    min_window_coverage=0.9
))]
#[allow(clippy::too_many_arguments)]
fn bars_breadth_internals<'py>(
    py: Python<'py>,
    root: &str,
    market: &str,
    sessions: Vec<String>,
    symbols: Option<Vec<String>>,
    known_at_ns: Option<i64>,
    ca_log_return_limit: Option<f64>,
    ma_windows: Vec<usize>,
    high_low_window: usize,
    ad_smoothing_sessions: usize,
    min_members: usize,
    min_window_coverage: f64,
) -> PyResult<Bound<'py, PyDict>> {
    let axis: Vec<NaiveDate> = sessions
        .iter()
        .map(|s| date_of(s, "sessions"))
        .collect::<PyResult<_>>()?;
    let params = BreadthInternalsParams::new(
        &ma_windows,
        high_low_window,
        ad_smoothing_sessions,
        min_members,
        min_window_coverage,
    )
    .map_err(|err| PyValueError::new_err(err.to_string()))?;
    let (Some(first), Some(last)) = (axis.first().copied(), axis.last().copied()) else {
        return Err(PyValueError::new_err("sessions 가 비었다"));
    };
    let wanted = symbols.map(|list| list.into_iter().collect::<HashSet<String>>());
    let (panel, generations, sessions) =
        read_panel(py, root, market, first, last, wanted, known_at_ns)?;
    let guard = ca_log_return_limit
        .map(|limit| move |series: &[(NaiveDate, f64)]| log_return_jump(series, limit));
    let guard_ref: Option<CaJump<'_>> = guard.as_ref().map(|g| g as CaJump<'_>);
    let mut accumulator = BreadthInternalsAccumulator::new(&axis, params, guard_ref)
        .map_err(|err| PyValueError::new_err(err.to_string()))?;
    let mut invalid = 0usize;
    for (instrument, list) in &panel.bars {
        let scale = list.iter().map(|b| b.price_scale).max().unwrap_or(0);
        let mut bars: Vec<(NaiveDate, Bar)> = Vec::with_capacity(list.len());
        for bar in list {
            let at = |ticks: i64| -> Option<Fixed> {
                Fixed::new(rescale(ticks, bar.price_scale, scale)?, scale).ok()
            };
            let built = match (at(bar.open), at(bar.high), at(bar.low), at(bar.close)) {
                (Some(o), Some(h), Some(l), Some(c)) => Bar::with_turnover(
                    bar.ts_ns,
                    o,
                    h,
                    l,
                    c,
                    bar.volume,
                    bar.turnover
                        .and_then(|t| rescale(t, bar.price_scale, scale)),
                )
                .ok(),
                _ => None,
            };
            match built {
                Some(b) => bars.push((bar.day, b)),
                None => invalid += 1,
            }
        }
        accumulator
            .add(instrument, &bars)
            .map_err(|err| PyValueError::new_err(err.to_string()))?;
    }
    let out = common_dict(py, &panel, generations, &sessions)?;
    out.set_item("symbols_seen", accumulator.symbols_seen())?;
    out.set_item("invalid_bars", invalid)?;
    match accumulator.snapshot() {
        None => out.set_item("snapshot", py.None())?,
        Some(snapshot) => out.set_item("snapshot", breadth_record(py, &snapshot)?)?,
    }
    Ok(out)
}

fn analysis_err(err: stock_analysis::error::AnalysisError) -> PyErr {
    PyRuntimeError::new_err(err.to_string())
}

fn breadth_record<'py>(
    py: Python<'py>,
    snapshot: &stock_data::breadth::BreadthInternalsSnapshot,
) -> PyResult<Bound<'py, PyDict>> {
    let record = PyDict::new(py);
    for (key, field) in snapshot.to_flat_dict() {
        match field {
            BreadthField::Session(s) => record.set_item(key, s)?,
            BreadthField::Count(n) => record.set_item(key, n)?,
            BreadthField::Stat(v) => record.set_item(key, v)?,
            BreadthField::Reasons(lines) => record.set_item(key, lines)?,
        }
    }
    Ok(record)
}

fn market_record<'py>(
    py: Python<'py>,
    snapshot: &MarketBreadthSnapshot,
) -> PyResult<Bound<'py, PyDict>> {
    let record = PyDict::new(py);
    record.set_item("advance_count", snapshot.advance_count)?;
    record.set_item("decline_count", snapshot.decline_count)?;
    record.set_item("unchanged_count", snapshot.unchanged_count)?;
    record.set_item("advance_decline_ratio", snapshot.advance_decline_ratio)?;
    record.set_item("top_n_concentration_pct", snapshot.top_n_concentration_pct)?;
    record.set_item(
        "top_n_concentration_exact",
        snapshot.top_n_concentration_exact,
    )?;
    record.set_item("member_count", snapshot.member_count)?;
    record.set_item("health", snapshot.health.code())?;
    record.set_item("is_bullish", snapshot.is_bullish())?;
    record.set_item("is_bearish", snapshot.is_bearish())?;
    Ok(record)
}

/// The `D1` bars of sessions `start..=end` read through each lane's corporate-action view as of
/// `known_at_ns` (`stock_analysis::market_breadth::view_lane`): back-adjusted where the ledger
/// (`corporate_actions`, canonical lake `root`) holds a factor knowable then, raw otherwise, and
/// cut where nothing explains a break (a KR close no session on that date can produce — the dated
/// price limit — an action without a factor, a basis nobody can tell).
///
/// Returns the [`bars_daily_panel`] shape plus, per instrument, `"cuts"` (`YYYYMMDD` of each bar
/// that follows a cut — the series is discontinuous right before it) and `"factor_revision"`
/// (`None` when the view applied no factor), and `"lanes_adjusted"` / `"invalid_bars"` /
/// `"ledger_rows"` overall. Volumes are divided by the factor (turnover-preserving); `turnover` is
/// the stored traded value.
///
/// `daily_values = True` (`plan/DAT.md` DAT-28, option A of 2026-10-06): a bar of a trade that
/// states no traded value takes the session's official value from `daily_values.v1` beside it, as
/// known at `known_at_ns` (`stock_lake::daily_values::DailyValueBook` — the runner's reader, the
/// highest revision ingested 15 min before the instant) through the runner's fill rule
/// (`stock_data::official_value::with_official_value`: the bar's own value wins). Each instrument
/// then carries `"turnover_source"` per bar — `"BAR"` (the bar's own positive value),
/// `"DAILY_VALUES"` (filled), `None` (no value: a bar of no trade, or nothing filled it) — and the
/// result `"daily_values"` = `{"partitions": [[name, generation]], "filled": n}`. Off (the
/// default) the panel is exactly what it was; `bars_daily_panel` is always the raw bars.
#[pyfunction]
#[pyo3(signature = (root, market, start, end, *, known_at_ns, symbols=None, daily_values=false))]
#[allow(clippy::too_many_arguments)]
fn bars_view_panel<'py>(
    py: Python<'py>,
    root: &str,
    market: &str,
    start: &str,
    end: &str,
    known_at_ns: i64,
    symbols: Option<Vec<String>>,
    daily_values: bool,
) -> PyResult<Bound<'py, PyDict>> {
    let start = date_of(start, "start")?;
    let end = date_of(end, "end")?;
    let market_id =
        MarketId::from_code(market).map_err(|err| PyValueError::new_err(err.to_string()))?;
    let tz = market_tz(market_id);
    let wanted = symbols.map(|list| list.into_iter().collect::<HashSet<String>>());
    let (panel, generations, sessions) =
        read_panel(py, root, market, start, end, wanted, Some(known_at_ns))?;
    let basis = py
        .detach(|| {
            PanelBasis::load(
                Path::new(root),
                market_id,
                &generations,
                &panel,
                known_at_ns,
            )
        })
        .map_err(analysis_err)?;
    let book = if daily_values {
        let mut book = DailyValueBook::from_lake(Some(PathBuf::from(root)));
        py.detach(|| book.refresh(&[market_id]))
            .map_err(|err| PyRuntimeError::new_err(format!("daily_values: {err}")))?;
        Some(book)
    } else {
        None
    };
    let mut filled = 0usize;
    let sources: Vec<Bound<'py, PyString>> =
        panel.sources.iter().map(|s| PyString::new(py, s)).collect();
    let bars = PyDict::new(py);
    let mut adjusted = 0usize;
    let mut invalid = 0usize;
    for (instrument, lane) in &panel.bars {
        let view = view_lane(instrument, lane, &panel.sources, &basis, tz).map_err(analysis_err)?;
        invalid += view.invalid;
        if view.factor_revision.is_some() {
            adjusted += 1;
        }
        if view.bars.is_empty() {
            continue;
        }
        let entry = PyDict::new(py);
        let days = PyList::empty(py);
        let open = PyList::empty(py);
        let high = PyList::empty(py);
        let low = PyList::empty(py);
        let close = PyList::empty(py);
        let volume = PyList::empty(py);
        let turnover = PyList::empty(py);
        let source = PyList::empty(py);
        let turnover_source = PyList::empty(py);
        for ((day, stored), source_at) in view.bars.iter().zip(&view.sources) {
            let official = book.as_ref().and_then(|book| {
                let value = book.value(market_id, instrument, *day, known_at_ns)?;
                with_official_value(stored, value.value_raw, value.value_scale)
            });
            let bar = official.as_ref().unwrap_or(stored);
            if book.is_some() {
                turnover_source.append(if official.is_some() {
                    filled += 1;
                    Some("DAILY_VALUES")
                } else if stored.turnover().is_some_and(|t| t > 0) {
                    Some("BAR")
                } else {
                    None
                })?;
            }
            let scale = i64::from(bar.price_scale());
            days.append(key_of(*day))?;
            open.append(ticks_to_f64(bar.open().raw(), scale))?;
            high.append(ticks_to_f64(bar.high().raw(), scale))?;
            low.append(ticks_to_f64(bar.low().raw(), scale))?;
            close.append(ticks_to_f64(bar.close().raw(), scale))?;
            volume.append(bar.volume())?;
            turnover.append(bar.turnover().map(|t| ticks_to_f64(t, scale)))?;
            source.append(&sources[*source_at])?;
        }
        entry.set_item("days", days)?;
        entry.set_item("open", open)?;
        entry.set_item("high", high)?;
        entry.set_item("low", low)?;
        entry.set_item("close", close)?;
        entry.set_item("volume", volume)?;
        entry.set_item("turnover", turnover)?;
        entry.set_item("source", source)?;
        if book.is_some() {
            entry.set_item("turnover_source", turnover_source)?;
        }
        entry.set_item(
            "cuts",
            view.cuts.iter().map(|d| key_of(*d)).collect::<Vec<_>>(),
        )?;
        entry.set_item("factor_revision", view.factor_revision)?;
        bars.set_item(instrument, entry)?;
    }
    let out = common_dict(py, &panel, generations, &sessions)?;
    out.set_item("bars", bars)?;
    out.set_item("lanes_adjusted", adjusted)?;
    out.set_item("invalid_bars", invalid)?;
    out.set_item("ledger_rows", basis.ledger.row_count())?;
    if let Some(book) = &book {
        let read = PyDict::new(py);
        read.set_item("partitions", book.read())?;
        read.set_item("filled", filled)?;
        out.set_item("daily_values", read)?;
    }
    Ok(out)
}

/// KR market breadth of the last session of `sessions` (the caller's trading-day axis, ascending,
/// the judged session last), read as known at `known_at_ns`.
///
/// `root` = the canonical lake (KR `D1`, corporate actions, symbol master); `analysis_root` = the
/// analysis lake (`instrument_reference`: the board from `kis_sector_master`, the cap from
/// `krx_openapi_daily` then `kis_value_master`, each the latest row as of the session).
/// `membership_date` = read the board as of this date instead of the session (`YYYY-MM-DD`; a
/// measurement against a reader that used today's membership — not point in time).
///
/// Returns `{"rule", "session", "boards": {board: <the kernel's flat record> | None},
/// "market": {advance_count, decline_count, unchanged_count, advance_decline_ratio,
/// top_n_concentration_pct, top_n_concentration_exact (unrounded), member_count, health,
/// is_bullish, is_bearish} | None,
/// "hhi": {board: float | None}, "symbols_scanned", "symbols_with_anchor_bar", "caps_used",
/// "caps_used_by_board",
/// "lanes_cut", "lanes_adjusted", "invalid_bars", "ledger_rows", "membership": {"rows_read",
/// "members", "board_texts", "board_as_of", "caps_by_source"}, "session_rows", "covered",
/// "generations", "unknown_yet"}`.
#[pyfunction]
#[pyo3(signature = (
    root, analysis_root, sessions, *, known_at_ns, membership_date=None,
    ma_windows=vec![20, 50, 200], high_low_window=252, ad_smoothing_sessions=10, min_members=20,
    min_window_coverage=0.9
))]
#[allow(clippy::too_many_arguments)]
fn bars_kr_breadth<'py>(
    py: Python<'py>,
    root: &str,
    analysis_root: &str,
    sessions: Vec<String>,
    known_at_ns: i64,
    membership_date: Option<String>,
    ma_windows: Vec<usize>,
    high_low_window: usize,
    ad_smoothing_sessions: usize,
    min_members: usize,
    min_window_coverage: f64,
) -> PyResult<Bound<'py, PyDict>> {
    let axis: Vec<NaiveDate> = sessions
        .iter()
        .map(|s| date_of(s, "sessions"))
        .collect::<PyResult<_>>()?;
    let (Some(first), Some(last)) = (axis.first().copied(), axis.last().copied()) else {
        return Err(PyValueError::new_err("sessions 가 비었다"));
    };
    let internals = BreadthInternalsParams::new(
        &ma_windows,
        high_low_window,
        ad_smoothing_sessions,
        min_members,
        min_window_coverage,
    )
    .map_err(|err| PyValueError::new_err(err.to_string()))?;
    let params = KrBreadthParams {
        internals,
        market: MarketBreadthParams::default(),
    };
    let membership_at = match membership_date {
        Some(text) => date_of(&text, "membership_date")?,
        None => last,
    };
    let known_day = stock_analysis::price_basis::bar_date(MarketId::Kr, known_at_ns);
    let earliest = date32(membership_at.min(last));
    let months = reference_months(earliest, known_day.max(date32(membership_at)));
    let analysis = Path::new(analysis_root).to_path_buf();
    let rows = py
        .detach(|| read_references(&analysis, "KR", &months))
        .map_err(analysis_err)?;
    let membership = kr_membership(&rows, date32(membership_at), date32(last));
    let wanted: HashSet<String> = membership
        .members()
        .into_iter()
        .map(str::to_string)
        .collect();
    let (panel, generations, sessions) =
        read_panel(py, root, "KR", first, last, Some(wanted), Some(known_at_ns))?;
    let basis = py
        .detach(|| {
            PanelBasis::load(
                Path::new(root),
                MarketId::Kr,
                &generations,
                &panel,
                known_at_ns,
            )
        })
        .map_err(analysis_err)?;
    let reading = py
        .detach(|| kr_breadth(&panel, &basis, &axis, &membership, &params))
        .map_err(analysis_err)?;
    let out = common_dict(py, &panel, generations, &sessions)?;
    out.set_item("rule", KR_BREADTH_RULE)?;
    out.set_item("session", key_of(reading.session))?;
    let boards = PyDict::new(py);
    for (board, snapshot) in &reading.boards {
        match snapshot {
            Some(snapshot) => boards.set_item(board, breadth_record(py, snapshot)?)?,
            None => boards.set_item(board, py.None())?,
        }
    }
    out.set_item("boards", boards)?;
    match &reading.market {
        Some(snapshot) => out.set_item("market", market_record(py, snapshot)?)?,
        None => out.set_item("market", py.None())?,
    }
    let hhi = PyDict::new(py);
    for (board, value) in &reading.hhi {
        hhi.set_item(board, value)?;
    }
    out.set_item("hhi", hhi)?;
    out.set_item("symbols_scanned", reading.symbols_scanned)?;
    out.set_item("symbols_with_anchor_bar", reading.symbols_with_anchor_bar)?;
    out.set_item("caps_used", reading.caps_used)?;
    let by_board = PyDict::new(py);
    for (board, count) in &reading.caps_used_by_board {
        by_board.set_item(board, count)?;
    }
    out.set_item("caps_used_by_board", by_board)?;
    out.set_item("lanes_cut", reading.lanes_cut)?;
    out.set_item("lanes_adjusted", reading.lanes_adjusted)?;
    out.set_item("invalid_bars", reading.invalid_bars)?;
    out.set_item("ledger_rows", basis.ledger.row_count())?;
    let info = PyDict::new(py);
    info.set_item("rows_read", membership.rows_read)?;
    info.set_item("members", membership.members().len())?;
    let texts = PyDict::new(py);
    for (text, count) in &membership.board_texts {
        texts.set_item(text, count)?;
    }
    info.set_item("board_texts", texts)?;
    info.set_item(
        "board_as_of",
        membership.board_as_of.map(|(lo, hi)| {
            (
                stock_analysis::time::date_label(lo).replace('-', ""),
                stock_analysis::time::date_label(hi).replace('-', ""),
            )
        }),
    )?;
    let mut by_source: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for (_, source, _) in membership.caps.values() {
        *by_source.entry(source.as_str()).or_insert(0) += 1;
    }
    let caps = PyDict::new(py);
    for (source, count) in by_source {
        caps.set_item(source, count)?;
    }
    info.set_item("caps_by_source", caps)?;
    out.set_item("membership", info)?;
    Ok(out)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(bars_daily_panel, m)?)?;
    m.add_function(wrap_pyfunction!(bars_breadth_internals, m)?)?;
    m.add_function(wrap_pyfunction!(bars_view_panel, m)?)?;
    m.add_function(wrap_pyfunction!(bars_kr_breadth, m)?)?;
    Ok(())
}
