//! `stockcore` lake 바인딩 — `stock-lake`(S8 E-1) 노출층.
//!
//! 이 모듈은 규칙을 갖지 않는다. 파티션 경로는 `stock_domain::lake`, 커밋 절차·원자성·CAS 는
//! `stock_lake`, 봉 기하·가격 scale 은 `stock_data::bar::Bar` 와 `stock_domain::numeric::Fixed`
//! 가 소유하고 여기서는 Python 값 ↔ Arrow 변환만 한다. Python 쪽에 pyarrow 를 요구하지 않기
//! 위해(`ARCHITECTURE.md`:57 thin adapter) 정규화된 행 dict 목록을 받아 RecordBatch 는 Rust 가
//! 만든다.
//!
//! 오류는 두 종류로 갈라진다 — 호출자가 "내 행이 틀렸다"와 "lake 가 거부했다"를 구분해야
//! 재시도 판단이 갈리기 때문이다:
//!
//! * 행·인자 계약 위반 = `ValueError`, 메시지에 **리스트 위치**(`rows[7]: …`)를 넣는다.
//!   누락·타입 불일치·미지 키에 기본값을 채우지 않는다.
//! * `stock_lake::LakeError` = `RuntimeError`, 메시지는 `Display` 전문(CAS 패배·quarantine
//!   경로까지 그대로 올라간다).
//!
//! 디스크 I/O 는 `py.allow_threads` 안에서 한다 — 커밋은 fsync·sha256·read-back 을 포함해
//! 수백 ms 가 걸리고, 그동안 GIL 을 쥐고 있으면 같은 프로세스의 다른 스레드가 멈춘다.

use std::path::Path;
use std::sync::Arc;

use arrow::array::{
    Array, ArrayRef, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array,
};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyList};

use stock_data::bar::Bar;
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_domain::instrument::InstrumentId;
use stock_domain::lake as domain_lake;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, MAX_SCALE};
use stock_domain::quality::Quality;
use stock_lake::error::LakeError;
use stock_lake::manifest::GenerationManifest;
use stock_lake::reader::{ReadOutcome, Verify};
use stock_lake::recover::RecoveryReport;
use stock_lake::{CommitRequest, layout, schema as lake_schema};
use stock_symbol::resolver::{Resolution, ResolveQuery, Resolver};

/// bars 데이터셋 이름. `stock_lake::schema::KNOWN` 의 항목과 같아야 `bars.v1` 이 해석된다.
const DATASET: &str = "bars";

/// `bars_schema` 14 열. 행 dict 의 키 집합은 이것과 **정확히** 같아야 한다.
const BARS_COLUMNS: [&str; 14] = [
    "instrument_id",
    "market",
    "ts_ns",
    "open",
    "high",
    "low",
    "close",
    "price_scale",
    "volume",
    "turnover",
    "pit_available_at_ns",
    "quality",
    "source_id",
    "revision",
];

/// 파티션 안에서 유일해야 하는 조합.
///
/// 봉 신원은 instrument/market/tf/interval/revision(`IMP-50-DATA.md` §8)이고 market·tf·거래일은
/// 파티션 경로가 담당하므로, 파티션 안에 남는 축은 이 셋이다. 늦은 틱은 같은 `ts_ns` 를
/// revision+1 로 다시 실어야 하므로 `ts_ns` 단독 키는 정정을 덮어쓴다.
const BARS_KEY_COLUMNS: [&str; 3] = ["instrument_id", "ts_ns", "revision"];

fn lake_err(err: LakeError) -> PyErr {
    PyRuntimeError::new_err(err.to_string())
}

fn arg_err<E: std::fmt::Display>(err: E) -> PyErr {
    PyValueError::new_err(err.to_string())
}

fn row_err(index: usize, detail: impl std::fmt::Display) -> PyErr {
    PyValueError::new_err(format!("rows[{index}]: {detail}"))
}

fn type_name(value: &Bound<'_, PyAny>) -> String {
    match value.get_type().name() {
        Ok(name) => name.to_string(),
        Err(_) => "<unknown>".to_string(),
    }
}

// ── 행 계약 ────────────────────────────────────────────────────────────────

/// 검증을 통과한 bars 한 행. 이 구조체가 존재하면 14 열이 전부 계약 안에 있다.
struct BarRow {
    instrument_id: String,
    market: String,
    ts_ns: i64,
    open: i64,
    high: i64,
    low: i64,
    close: i64,
    price_scale: u8,
    volume: i64,
    turnover: Option<i64>,
    pit_available_at_ns: i64,
    quality: String,
    source_id: String,
    revision: u32,
}

fn item<'py>(row: &Bound<'py, PyDict>, index: usize, key: &str) -> PyResult<Bound<'py, PyAny>> {
    row.get_item(key)?
        .ok_or_else(|| row_err(index, format!("{key} 키 누락")))
}

/// Python 정수만 받는다. `bool` 은 CPython 에서 `int` 의 하위형이라 그냥 두면 `True` 가 `1` 로
/// 조용히 커밋된다.
fn int_value(value: &Bound<'_, PyAny>, index: usize, key: &str) -> PyResult<i64> {
    if value.is_instance_of::<PyBool>() {
        return Err(row_err(
            index,
            format!("{key} 가 bool 이다 — 정수여야 한다"),
        ));
    }
    value.extract::<i64>().map_err(|_| {
        row_err(
            index,
            format!("{key} 가 정수가 아니다: {}", type_name(value)),
        )
    })
}

fn need_int(row: &Bound<'_, PyDict>, index: usize, key: &str) -> PyResult<i64> {
    let value = item(row, index, key)?;
    int_value(&value, index, key)
}

fn need_text(row: &Bound<'_, PyDict>, index: usize, key: &str) -> PyResult<String> {
    let value = item(row, index, key)?;
    value.extract::<String>().map_err(|_| {
        row_err(
            index,
            format!("{key} 가 문자열이 아니다: {}", type_name(&value)),
        )
    })
}

/// 행 dict 하나 → 검증된 [`BarRow`].
///
/// `market` 은 파티션 인자와 일치해야 한다. 다르면 그 행은 자기 파티션이 아닌 곳에 묻히고,
/// 나중에 market 열로 거르는 소비자만 그 사실을 알게 된다.
fn parse_row(value: &Bound<'_, PyAny>, index: usize, market: MarketId) -> PyResult<BarRow> {
    let row = value
        .cast::<PyDict>()
        .map_err(|_| row_err(index, format!("dict 가 아니다: {}", type_name(value))))?;

    for key in row.keys() {
        let name = key
            .extract::<String>()
            .map_err(|_| row_err(index, format!("키가 문자열이 아니다: {}", type_name(&key))))?;
        if !BARS_COLUMNS.contains(&name.as_str()) {
            return Err(row_err(
                index,
                format!("bars 스키마에 없는 키: {name} (14 열 = {BARS_COLUMNS:?})"),
            ));
        }
    }

    let instrument_id = need_text(row, index, "instrument_id")?;
    InstrumentId::new(instrument_id.clone())
        .map_err(|err| row_err(index, format!("instrument_id: {err}")))?;

    let market_code = need_text(row, index, "market")?;
    let row_market = MarketId::from_code(&market_code)
        .map_err(|err| row_err(index, format!("market: {err}")))?;
    if row_market != market {
        return Err(row_err(
            index,
            format!(
                "market {} 는 파티션 market {} 와 다르다",
                row_market.code(),
                market.code()
            ),
        ));
    }

    let raw_scale = need_int(row, index, "price_scale")?;
    let price_scale = u8::try_from(raw_scale)
        .ok()
        .filter(|scale| *scale <= MAX_SCALE)
        .ok_or_else(|| {
            row_err(
                index,
                format!("price_scale 범위 밖(0..={MAX_SCALE}): {raw_scale}"),
            )
        })?;

    let ts_ns = need_int(row, index, "ts_ns")?;
    let open = need_int(row, index, "open")?;
    let high = need_int(row, index, "high")?;
    let low = need_int(row, index, "low")?;
    let close = need_int(row, index, "close")?;
    let volume = need_int(row, index, "volume")?;
    let turnover = match row.get_item("turnover")? {
        Some(value) if value.is_none() => None,
        Some(value) => Some(int_value(&value, index, "turnover")?),
        None => {
            return Err(row_err(
                index,
                "turnover 키 누락 — 없는 값은 None 으로 명시한다",
            ));
        }
    };

    // 가격 기하(low <= min(open, close), high >= max(open, close), volume/turnover >= 0)와
    // scale 상한은 커널이 소유한다. 여기서 다시 쓰면 두 구현이 갈라진다.
    let price = |raw: i64| Fixed::new(raw, price_scale);
    let bar = (|| -> Result<Bar, String> {
        let open = price(open).map_err(|err| err.to_string())?;
        let high = price(high).map_err(|err| err.to_string())?;
        let low = price(low).map_err(|err| err.to_string())?;
        let close = price(close).map_err(|err| err.to_string())?;
        Bar::with_turnover(ts_ns, open, high, low, close, volume, turnover)
            .map_err(|err| err.to_string())
    })()
    .map_err(|detail| row_err(index, detail))?;
    let _ = bar;

    let pit_available_at_ns = need_int(row, index, "pit_available_at_ns")?;
    let quality = need_text(row, index, "quality")?;
    Quality::from_code(&quality).map_err(|err| row_err(index, format!("quality: {err}")))?;

    let source_id = need_text(row, index, "source_id")?;
    if source_id.trim().is_empty() {
        return Err(row_err(
            index,
            "source_id 가 비어 있다 — 계보 없는 행은 없다",
        ));
    }

    let raw_revision = need_int(row, index, "revision")?;
    let revision = u32::try_from(raw_revision)
        .map_err(|_| row_err(index, format!("revision 범위 밖(0..=u32): {raw_revision}")))?;

    Ok(BarRow {
        instrument_id,
        market: market_code,
        ts_ns,
        open,
        high,
        low,
        close,
        price_scale,
        volume,
        turnover,
        pit_available_at_ns,
        quality,
        source_id,
        revision,
    })
}

fn parse_rows(rows: &Bound<'_, PyAny>, market: MarketId) -> PyResult<Vec<BarRow>> {
    let mut out = Vec::new();
    for (index, value) in rows.try_iter()?.enumerate() {
        out.push(parse_row(&value?, index, market)?);
    }
    Ok(out)
}

fn bars_batch(tf: Timeframe, rows: &[BarRow]) -> PyResult<RecordBatch> {
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|row| row.instrument_id.as_str()),
        )),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|row| row.market.as_str()),
        )),
        Arc::new(rows.iter().map(|row| row.ts_ns).collect::<Int64Array>()),
        Arc::new(rows.iter().map(|row| row.open).collect::<Int64Array>()),
        Arc::new(rows.iter().map(|row| row.high).collect::<Int64Array>()),
        Arc::new(rows.iter().map(|row| row.low).collect::<Int64Array>()),
        Arc::new(rows.iter().map(|row| row.close).collect::<Int64Array>()),
        Arc::new(
            rows.iter()
                .map(|row| row.price_scale)
                .collect::<UInt8Array>(),
        ),
        Arc::new(rows.iter().map(|row| row.volume).collect::<Int64Array>()),
        Arc::new(rows.iter().map(|row| row.turnover).collect::<Int64Array>()),
        Arc::new(
            rows.iter()
                .map(|row| row.pit_available_at_ns)
                .collect::<Int64Array>(),
        ),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|row| row.quality.as_str()),
        )),
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|row| row.source_id.as_str()),
        )),
        Arc::new(rows.iter().map(|row| row.revision).collect::<UInt32Array>()),
    ];
    RecordBatch::try_new(Arc::new(bars_schema(tf)), columns)
        .map_err(|err| PyRuntimeError::new_err(format!("bars RecordBatch 생성 실패: {err}")))
}

// ── 파티션 ─────────────────────────────────────────────────────────────────

/// `instrument_id` 가 속하는 bars 파티션(dataset 아래 상대 경로).
///
/// 경로 문자열을 여기서 조립하지 않는다 — `bucket=07` 같은 표기까지 포함해 규칙은 전부
/// `stock_domain::lake` 소유이고, 이 함수는 domain 경로에서 `lake/canonical/bars/` 접두만
/// 떼어낸다(`stock_lake::layout::from_domain_partition`).
fn partition_of(
    market: MarketId,
    tf: Timeframe,
    date_iso: &str,
    buckets: Option<u16>,
    instrument_id: &str,
) -> PyResult<String> {
    let domain_path = match buckets {
        None => domain_lake::bars_partition(market, tf, date_iso).map_err(arg_err)?,
        Some(buckets) => {
            domain_lake::bars_partition_bucketed(market, tf, date_iso, instrument_id, buckets)
                .map_err(arg_err)?
        }
    };
    layout::from_domain_partition(DATASET, &domain_path).map_err(lake_err)
}

// ── 반환 변환 ──────────────────────────────────────────────────────────────

fn manifest_summary(py: Python<'_>, manifest: &GenerationManifest) -> PyResult<Py<PyDict>> {
    let out = PyDict::new(py);
    out.set_item("dataset", manifest.dataset())?;
    out.set_item("partition", manifest.partition())?;
    out.set_item("generation", manifest.generation())?;
    out.set_item("schema_version", manifest.schema_version())?;
    out.set_item("writer_id", manifest.writer_id())?;
    out.set_item("rows", manifest.total_rows())?;
    out.set_item("bytes", manifest.total_bytes())?;
    out.set_item("committed_at_ns", manifest.committed_at_ns())?;
    out.set_item("manifest_sha256", manifest.manifest_sha256())?;
    let files = PyList::empty(py);
    for entry in manifest.files() {
        let file = PyDict::new(py);
        file.set_item("path", entry.path())?;
        file.set_item("sha256", entry.sha256())?;
        file.set_item("rows", entry.rows())?;
        file.set_item("bytes", entry.bytes())?;
        files.append(file)?;
    }
    out.set_item("files", files)?;
    out.set_item("source_revisions", manifest.source_revisions().to_vec())?;
    Ok(out.unbind())
}

fn utf8_column<'a>(batch: &'a RecordBatch, name: &str) -> PyResult<&'a StringArray> {
    column(batch, name)?
        .as_any()
        .downcast_ref::<StringArray>()
        .ok_or_else(|| PyRuntimeError::new_err(format!("{name} 열이 Utf8 이 아니다")))
}

fn i64_column<'a>(batch: &'a RecordBatch, name: &str) -> PyResult<&'a Int64Array> {
    column(batch, name)?
        .as_any()
        .downcast_ref::<Int64Array>()
        .ok_or_else(|| PyRuntimeError::new_err(format!("{name} 열이 Int64 가 아니다")))
}

fn column<'a>(batch: &'a RecordBatch, name: &str) -> PyResult<&'a ArrayRef> {
    batch
        .column_by_name(name)
        .ok_or_else(|| PyRuntimeError::new_err(format!("bars 배치에 {name} 열이 없다")))
}

/// 비-nullable 열의 null 은 스키마 위반이다. `0`·빈 문자열로 강등하지 않는다.
fn not_null(array: &dyn Array, name: &str, index: usize) -> PyResult<()> {
    if array.is_null(index) {
        return Err(PyRuntimeError::new_err(format!(
            "{name}[{index}] 가 null 이다 — bars 스키마에서 비-nullable 열이다"
        )));
    }
    Ok(())
}

fn rows_of_batch(py: Python<'_>, batch: &RecordBatch, out: &Bound<'_, PyList>) -> PyResult<()> {
    let instrument_id = utf8_column(batch, "instrument_id")?;
    let market = utf8_column(batch, "market")?;
    let quality = utf8_column(batch, "quality")?;
    let source_id = utf8_column(batch, "source_id")?;
    let ts_ns = i64_column(batch, "ts_ns")?;
    let open = i64_column(batch, "open")?;
    let high = i64_column(batch, "high")?;
    let low = i64_column(batch, "low")?;
    let close = i64_column(batch, "close")?;
    let volume = i64_column(batch, "volume")?;
    let turnover = i64_column(batch, "turnover")?;
    let pit = i64_column(batch, "pit_available_at_ns")?;
    let price_scale = column(batch, "price_scale")?
        .as_any()
        .downcast_ref::<UInt8Array>()
        .ok_or_else(|| PyRuntimeError::new_err("price_scale 열이 UInt8 이 아니다"))?;
    let revision = column(batch, "revision")?
        .as_any()
        .downcast_ref::<UInt32Array>()
        .ok_or_else(|| PyRuntimeError::new_err("revision 열이 UInt32 가 아니다"))?;

    for index in 0..batch.num_rows() {
        let row = PyDict::new(py);
        for (name, array) in [
            ("instrument_id", instrument_id as &dyn Array),
            ("market", market),
            ("quality", quality),
            ("source_id", source_id),
            ("ts_ns", ts_ns),
            ("open", open),
            ("high", high),
            ("low", low),
            ("close", close),
            ("volume", volume),
            ("pit_available_at_ns", pit),
            ("price_scale", price_scale),
            ("revision", revision),
        ] {
            not_null(array, name, index)?;
        }
        row.set_item("instrument_id", instrument_id.value(index))?;
        row.set_item("market", market.value(index))?;
        row.set_item("ts_ns", ts_ns.value(index))?;
        row.set_item("open", open.value(index))?;
        row.set_item("high", high.value(index))?;
        row.set_item("low", low.value(index))?;
        row.set_item("close", close.value(index))?;
        row.set_item("price_scale", price_scale.value(index))?;
        row.set_item("volume", volume.value(index))?;
        row.set_item(
            "turnover",
            if turnover.is_null(index) {
                None
            } else {
                Some(turnover.value(index))
            },
        )?;
        row.set_item("pit_available_at_ns", pit.value(index))?;
        row.set_item("quality", quality.value(index))?;
        row.set_item("source_id", source_id.value(index))?;
        row.set_item("revision", revision.value(index))?;
        out.append(row)?;
    }
    Ok(())
}

fn read_outcome_dict(
    py: Python<'_>,
    outcome: &ReadOutcome,
    source_revisions: &[String],
) -> PyResult<Py<PyDict>> {
    let rows = PyList::empty(py);
    for batch in &outcome.batches {
        rows_of_batch(py, batch, &rows)?;
    }
    let quarantined = PyList::empty(py);
    for entry in &outcome.quarantined {
        let item = PyDict::new(py);
        item.set_item("path", entry.path.as_str())?;
        item.set_item("reason", entry.reason.to_string())?;
        quarantined.append(item)?;
    }
    let out = PyDict::new(py);
    out.set_item("generation", outcome.generation)?;
    out.set_item("rows", rows)?;
    out.set_item("quarantined", quarantined)?;
    out.set_item("source_revisions", source_revisions.to_vec())?;
    Ok(out.unbind())
}

fn recovery_dict(py: Python<'_>, report: &RecoveryReport) -> PyResult<Py<PyDict>> {
    let out = PyDict::new(py);
    out.set_item("current", report.current)?;
    out.set_item("removed_temp_dirs", report.removed_temp_dirs.clone())?;
    out.set_item(
        "removed_partial_files",
        report.removed_partial_files.clone(),
    )?;
    out.set_item(
        "removed_orphan_generations",
        report.removed_orphan_generations.clone(),
    )?;
    out.set_item(
        "removed_uncommitted_generations",
        report.removed_uncommitted_generations.clone(),
    )?;
    out.set_item(
        "removed_tombstoned_generations",
        report.removed_tombstoned_generations.clone(),
    )?;
    out.set_item("quarantine_entries", report.quarantine_entries.clone())?;
    out.set_item("broken_lock", report.broken_lock.clone())?;
    out.set_item("unknown_entries", report.unknown_entries.clone())?;
    out.set_item("is_clean", report.is_clean())?;
    Ok(out.unbind())
}

fn verify_of(code: &str) -> PyResult<Verify> {
    match code.to_ascii_lowercase().as_str() {
        "sha256" => Ok(Verify::Sha256),
        "none" => Ok(Verify::None),
        other => Err(PyValueError::new_err(format!(
            "알 수 없는 verify: {other} (sha256|none)"
        ))),
    }
}

// ── 바인딩 ─────────────────────────────────────────────────────────────────

/// 정규화된 bars 행을 한 파티션의 다음 generation 으로 커밋한다.
///
/// `rows` 의 각 dict 는 `bars_schema` 14 열과 **정확히** 같은 키를 갖는다. 누락·타입 불일치·
/// 미지 키·계약 밖 값(`quality` 코드, `price_scale` 상한, 봉 기하)은 전부 `ValueError` 이고
/// 메시지에 리스트 위치가 들어간다.
///
/// `expected_prev` 는 호출자가 믿는 현재 generation 이다(0 = 아직 커밋 없음). 어긋나면
/// `stock_lake` 가 CAS 로 거부하고 `RuntimeError` 가 된다 — blind append 는 두 writer 가 서로를
/// 덮어쓰는 경로다. 같은 행·같은 `source_revisions` 로 다시 부르면 같은 generation 이 멱등
/// 반환된다(lost-ack 재시도).
///
/// `buckets` 는 intraday 버킷 **개수**다. 주면 파티션은
/// `stock_domain::lake::bars_partition_bucketed` 규칙(`fnv1a64(instrument_id) % buckets`)으로
/// 정해지고, 한 번의 커밋은 파티션 하나이므로 **모든 행이 같은 버킷**이어야 한다(아니면 첫
/// 다른 행의 위치를 담은 `ValueError`). 호출자가 버킷 번호를 계산할 필요는 없다.
#[pyfunction]
#[pyo3(signature = (
    root,
    market,
    tf,
    date_iso,
    rows,
    *,
    writer_id,
    source_revisions,
    expected_prev,
    buckets=None,
))]
#[allow(clippy::too_many_arguments)]
fn lake_commit_bars(
    py: Python<'_>,
    root: &str,
    market: &str,
    tf: &str,
    date_iso: &str,
    rows: &Bound<'_, PyAny>,
    writer_id: &str,
    source_revisions: Vec<String>,
    expected_prev: u64,
    buckets: Option<u16>,
) -> PyResult<Py<PyDict>> {
    let market = MarketId::from_code(market).map_err(arg_err)?;
    let timeframe = Timeframe::from_code(tf).map_err(arg_err)?;
    let parsed = parse_rows(rows, market)?;
    if parsed.is_empty() {
        return Err(PyValueError::new_err(
            "rows 가 비어 있다 — 빈 커밋은 generation 을 올리지 않는다(호출자가 판단한다)",
        ));
    }

    let partition = partition_of(
        market,
        timeframe,
        date_iso,
        buckets,
        parsed[0].instrument_id.as_str(),
    )?;
    if buckets.is_some() {
        for (index, row) in parsed.iter().enumerate().skip(1) {
            let other = partition_of(
                market,
                timeframe,
                date_iso,
                buckets,
                row.instrument_id.as_str(),
            )?;
            if other != partition {
                return Err(row_err(
                    index,
                    format!(
                        "instrument {} 는 파티션 {other} 에 속한다 — 커밋 하나는 파티션 하나\
                         (rows[0] = {partition})",
                        row.instrument_id
                    ),
                ));
            }
        }
    }

    let batch = bars_batch(timeframe, &parsed)?;
    let batches = [batch];
    let root = Path::new(root);
    let request = CommitRequest {
        root,
        dataset: DATASET,
        partition: &partition,
        batches: &batches,
        schema_version: lake_schema::BARS_V1,
        key_columns: &BARS_KEY_COLUMNS,
        expected_prev,
        writer_id,
        source_revisions: &source_revisions,
        // Default row-group cadence: one heartbeat per HEARTBEAT_ROWS rows.
        heartbeat_rows: None,
    };
    let manifest = py
        .detach(|| stock_lake::commit_partition(&request))
        .map_err(lake_err)?;
    manifest_summary(py, &manifest)
}

/// 커밋된 generation 의 bars 행을 읽는다.
///
/// 반환 = `{"generation", "rows", "quarantined", "source_revisions"}`. 신뢰할 수 없는 파일은
/// **건너뛰는 것이 아니라** `quarantined` 에 경로·사유로 올라온다 — 짧아진 파티션을 온전한 것으로
/// 읽으면 안 된다.
///
/// `source_revisions` = 그 generation 의 manifest 가 기록한 상류 계보다. 기간 파티션(D1 = 월)은
/// 여러 날의 수집을 한 세대에 누적하므로, 다음 커밋이 이 계보를 **합집합**으로 이어받지 않으면
/// 세대 안의 행 일부가 출처 없는 행이 되고 lake 의 재시도 검증도 `RetryProvenanceMismatch` 로
/// 갈라진다.
///
/// `buckets` 를 주면 `bucket_of`(instrument_id)도 줘야 한다: "이 종목이 들어 있는 버킷 파티션"이
/// 읽기의 좌표다. 버킷 번호 표기를 호출자가 조립하면 layout 규칙이 두 곳으로 갈라진다.
#[pyfunction]
#[pyo3(signature = (root, market, tf, date_iso, *, buckets=None, bucket_of=None, verify="sha256"))]
// 인자 8개 = Python 쪽 키워드 인자 계약이다. 구조체로 묶으면 Python 호출자가 dict 를 만들어야
// 하고, 그 dict 는 다시 검증 대상이 된다.
#[allow(clippy::too_many_arguments)]
fn lake_read_bars(
    py: Python<'_>,
    root: &str,
    market: &str,
    tf: &str,
    date_iso: &str,
    buckets: Option<u16>,
    bucket_of: Option<&str>,
    verify: &str,
) -> PyResult<Py<PyDict>> {
    let market_id = MarketId::from_code(market).map_err(arg_err)?;
    let timeframe = Timeframe::from_code(tf).map_err(arg_err)?;
    let verify = verify_of(verify)?;
    let instrument_id = match (buckets, bucket_of) {
        (None, _) => "",
        (Some(_), Some(instrument_id)) => instrument_id,
        (Some(_), None) => {
            return Err(PyValueError::new_err(
                "buckets 를 주면 bucket_of(instrument_id)도 줘야 한다 — 버킷 파티션은 종목으로 찾는다",
            ));
        }
    };
    let partition = partition_of(market_id, timeframe, date_iso, buckets, instrument_id)?;
    let root = Path::new(root);
    let (outcome, revisions) = py
        .detach(|| {
            let outcome = stock_lake::read_partition(root, DATASET, &partition, verify)?;
            let manifest = stock_lake::reader::read_manifest_at(
                root,
                DATASET,
                &partition,
                outcome.generation,
            )?;
            let revisions = manifest.source_revisions().to_vec();
            Ok::<_, LakeError>((outcome, revisions))
        })
        .map_err(lake_err)?;
    read_outcome_dict(py, &outcome, &revisions)
}

/// 파티션에 커밋된 generation. 아직 아무것도 커밋되지 않았으면 `None`.
///
/// `partition` 은 dataset 아래 상대 경로(`market=KR/tf=D1/period=2026-09`)다 —
/// `bars_partition()` 이 주는 domain 경로가 아니다.
#[pyfunction]
fn lake_current_generation(
    py: Python<'_>,
    root: &str,
    dataset: &str,
    partition: &str,
) -> PyResult<Option<u64>> {
    let dir = layout::partition_dir(Path::new(root), dataset, partition).map_err(lake_err)?;
    py.detach(|| layout::read_current(&dir)).map_err(lake_err)
}

/// 재기동 후 `CURRENT` 가 도달할 수 없게 된 것을 지운다.
///
/// `stale_lock_after_ns` 보다 젊은 `_lock` 이 살아 있으면 지우지 않고 `RuntimeError`
/// (`PartitionLocked`)다 — 쓰고 있는 writer 의 디렉터리를 복구가 치우면 crash 가 데이터 손실이
/// 된다.
#[pyfunction]
fn lake_recover(
    py: Python<'_>,
    root: &str,
    dataset: &str,
    partition: &str,
    stale_lock_after_ns: i64,
) -> PyResult<Py<PyDict>> {
    let root = Path::new(root);
    let report = py
        .detach(|| stock_lake::recover(root, dataset, partition, stale_lock_after_ns))
        .map_err(lake_err)?;
    recovery_dict(py, &report)
}

/// provider 심볼 목록을 커밋된 symbol master 로 판정한다 (S8 E-5b).
///
/// 반환 = 입력 **순서 그대로**의 리스트, 각 항목 =
/// `{"symbol", "status", "instrument_id", "candidates", "reason"}`.
///
/// * `status = "RESOLVED"` → `instrument_id` 는 불투명 영구 id, `candidates` 는 빈 리스트.
/// * `status = "AMBIGUOUS"` → `instrument_id` 는 `None`, `candidates` 에 후보 id 전부.
/// * `status = "UNKNOWN"` → 둘 다 비어 있다.
///
/// **UNKNOWN·AMBIGUOUS 는 오류가 아니라 판정이다.** 호출자가 그 행을 SKIP 으로 접는다 —
/// 발급은 마스터 소유자만 하고, 파서가 새 id 를 지어내면 한 종목이 영구 id 두 개를 갖는다
/// (GPT-PROPOSAL-0003 §1). 그래서 예외가 아니라 값으로 돌려준다.
///
/// `at_ns` 는 **사건 시각**이다(봉의 `ts_ns`). 지금 시각으로 물으면 이름이 바뀐 종목의 과거
/// 봉이 오늘의 주인에게 붙는다.
///
/// `venue` 를 주면 그 거래소만, 생략하면 그 provider 의 모든 거래소를 본다 — 한 티커를 두
/// 거래소가 다른 종목에 쓰면 `AMBIGUOUS` 다.
///
/// 원장은 `market` 의 **커밋된 기간 전부**를 읽어 재생한다. 격리된 파일이 있으면 짧아진 원장
/// 위에서 판정하는 셈이라 `RuntimeError` 다.
#[pyfunction]
#[pyo3(signature = (root, market, symbols, *, provider, at_ns, venue=None))]
fn symbol_resolve(
    py: Python<'_>,
    root: &str,
    market: &str,
    symbols: Vec<String>,
    provider: &str,
    at_ns: i64,
    venue: Option<&str>,
) -> PyResult<Py<PyList>> {
    let market = MarketId::from_code(market).map_err(arg_err)?;
    let venue = match venue {
        None => None,
        Some(code) => Some(stock_symbol::Venue::from_code(code).map_err(arg_err)?),
    };
    if let Some(venue) = venue
        && venue.market() != market
    {
        return Err(PyValueError::new_err(format!(
            "venue {} 는 {} 시장이 아니다",
            venue.code(),
            market.code()
        )));
    }
    let root_path = Path::new(root);
    let master = py
        .detach(|| stock_symbol::arrow_io::load_committed(root_path, market))
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
    if master.events().is_empty() {
        return Err(PyRuntimeError::new_err(format!(
            "{root} 에 {} symbol master 가 커밋돼 있지 않다 — \
             `stock-migrate symbols bootstrap --apply` 먼저",
            market.code()
        )));
    }

    let out = PyList::empty(py);
    for symbol in &symbols {
        let query = ResolveQuery {
            provider_id: provider,
            venue,
            symbol,
            at_ns,
        };
        let verdict = master.resolve(&query);
        let item = PyDict::new(py);
        item.set_item("symbol", symbol.as_str())?;
        item.set_item("status", verdict.code())?;
        item.set_item(
            "instrument_id",
            verdict.instrument().map(stock_symbol::CanonicalId::as_str),
        )?;
        let candidates = PyList::empty(py);
        if let Resolution::Ambiguous(ids) = &verdict {
            for id in ids {
                candidates.append(id.as_str())?;
            }
        }
        item.set_item("candidates", candidates)?;
        item.set_item("reason", verdict.reason(&query))?;
        out.append(item)?;
    }
    Ok(out.unbind())
}

/// lake 함수를 `stockcore` 모듈에 등록한다.
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(lake_commit_bars, m)?)?;
    m.add_function(wrap_pyfunction!(lake_read_bars, m)?)?;
    m.add_function(wrap_pyfunction!(lake_current_generation, m)?)?;
    m.add_function(wrap_pyfunction!(lake_recover, m)?)?;
    m.add_function(wrap_pyfunction!(symbol_resolve, m)?)?;
    Ok(())
}
