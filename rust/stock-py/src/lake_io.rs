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
use std::time::Duration;

use arrow::array::{
    Array, ArrayRef, BooleanArray, Date32Array, FixedSizeBinaryArray, Float64Array, Int32Array,
    Int64Array, ListArray, RecordBatch, StringArray, UInt8Array, UInt32Array,
};
use arrow::datatypes::{DataType, Int64Type, Schema};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PySet, PyTuple};

use stock_data::bar::Bar;
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_domain::canonical as domain_canonical;
use stock_domain::instrument::InstrumentId;
use stock_domain::lake as domain_lake;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, MAX_SCALE};
use stock_domain::quality::Quality;
use stock_lake::error::LakeError;
use stock_lake::manifest::GenerationManifest;
use stock_lake::reader::{ReadOutcome, Verify};
use stock_lake::recover::RecoveryReport;
use stock_lake::{
    CommitRequest, DEFAULT_MIN_GRACE_NS, GcReport, GcRequest, layout, schema as lake_schema,
};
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

pub(crate) fn lake_err(err: LakeError) -> PyErr {
    PyRuntimeError::new_err(err.to_string())
}

fn arg_err<E: std::fmt::Display>(err: E) -> PyErr {
    PyValueError::new_err(err.to_string())
}

/// `LakeError::InvalidArgument` 만 호출자 잘못으로 되돌린다.
///
/// 이 모듈의 두 갈래(`ValueError` = 내 인자가 틀렸다 · `RuntimeError` = lake 가 거부했다)를
/// 유지하기 위한 것이다. 인자 검사를 lake 가 하는 함수(`gc` 의 grace 바닥)는 거부가 `LakeError`
/// 로 나오지만 고칠 쪽은 호출자다.
pub(crate) fn lake_arg_err(err: LakeError) -> PyErr {
    match err {
        LakeError::InvalidArgument { field, reason } => {
            PyValueError::new_err(format!("{field}: {reason}"))
        }
        other => lake_err(other),
    }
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
pub(crate) struct BarRow {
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

impl BarRow {
    /// The same row at `revision` (a merge correction, `MergedRow::Corrected`).
    pub(crate) fn at_revision(mut self, revision: i64, index: usize) -> PyResult<Self> {
        self.revision = u32::try_from(revision)
            .map_err(|_| row_err(index, format!("revision 범위 밖(0..=u32): {revision}")))?;
        Ok(self)
    }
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
pub(crate) fn parse_row(
    value: &Bound<'_, PyAny>,
    index: usize,
    market: MarketId,
) -> PyResult<BarRow> {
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

/// A committed generation's row (`stock_data::bars_ingest::merge::BarRecord`, read from the
/// partition's Arrow batches) as a [`BarRow`], with [`parse_row`]'s checks after extraction in the
/// same order — so a row that `bars_snapshot_commit` carries over without a Python dict meets the
/// same contract as one `lake_commit_bars` parses.
pub(crate) fn bar_row_of_record(
    r: &stock_data::bars_ingest::merge::BarRecord,
    index: usize,
    market: MarketId,
) -> PyResult<BarRow> {
    InstrumentId::new(r.instrument_id.clone())
        .map_err(|err| row_err(index, format!("instrument_id: {err}")))?;
    let row_market =
        MarketId::from_code(&r.market).map_err(|err| row_err(index, format!("market: {err}")))?;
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
    let price_scale = u8::try_from(r.price_scale)
        .ok()
        .filter(|scale| *scale <= MAX_SCALE)
        .ok_or_else(|| {
            row_err(
                index,
                format!("price_scale 범위 밖(0..={MAX_SCALE}): {}", r.price_scale),
            )
        })?;
    let price = |raw: i64| Fixed::new(raw, price_scale);
    (|| -> Result<Bar, String> {
        let open = price(r.open).map_err(|err| err.to_string())?;
        let high = price(r.high).map_err(|err| err.to_string())?;
        let low = price(r.low).map_err(|err| err.to_string())?;
        let close = price(r.close).map_err(|err| err.to_string())?;
        Bar::with_turnover(r.ts_ns, open, high, low, close, r.volume, r.turnover)
            .map_err(|err| err.to_string())
    })()
    .map_err(|detail| row_err(index, detail))?;
    Quality::from_code(&r.quality).map_err(|err| row_err(index, format!("quality: {err}")))?;
    if r.source_id.trim().is_empty() {
        return Err(row_err(
            index,
            "source_id 가 비어 있다 — 계보 없는 행은 없다",
        ));
    }
    let revision = u32::try_from(r.revision)
        .map_err(|_| row_err(index, format!("revision 범위 밖(0..=u32): {}", r.revision)))?;
    Ok(BarRow {
        instrument_id: r.instrument_id.clone(),
        market: r.market.clone(),
        ts_ns: r.ts_ns,
        open: r.open,
        high: r.high,
        low: r.low,
        close: r.close,
        price_scale,
        volume: r.volume,
        turnover: r.turnover,
        pit_available_at_ns: r.pit_available_at_ns,
        quality: r.quality.clone(),
        source_id: r.source_id.clone(),
        revision,
    })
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

/// `(dataset, partition)` of the bars a call names: the regular `bars` partition
/// ([`partition_of`]), or with `extended` the extended-session one
/// (`stock_domain::lake::bars_ext_partition` — its own dataset, never bucketed).
fn dataset_partition_of(
    market: MarketId,
    tf: Timeframe,
    date_iso: &str,
    buckets: Option<u16>,
    instrument_id: &str,
    extended: bool,
) -> PyResult<(&'static str, String)> {
    if !extended {
        return Ok((
            DATASET,
            partition_of(market, tf, date_iso, buckets, instrument_id)?,
        ));
    }
    if buckets.is_some() {
        return Err(PyValueError::new_err(
            "extended(bars_ext) 파티션은 버킷이 없다 — buckets 를 주지 않는다",
        ));
    }
    let domain_path = domain_lake::bars_ext_partition(market, tf, date_iso).map_err(arg_err)?;
    let partition = layout::from_domain_partition(lake_schema::BARS_EXT_DATASET, &domain_path)
        .map_err(lake_err)?;
    Ok((lake_schema::BARS_EXT_DATASET, partition))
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
    // `bars.v1` 에는 없는 열이다. 없으면 없는 채로 둔다(0 으로 채우지 않는다).
    let ingested = match batch.column_by_name("ingested_at_ns") {
        None => None,
        Some(_) => Some(i64_column(batch, "ingested_at_ns")?),
    };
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
        // `bars.v2` 만 가진 열. 있으면 그대로 올린다 — 파일에 있는 시각을 반환에서 빼면
        // 호출자는 v1 파티션과 구분할 수 없다.
        if let Some(ingested) = ingested {
            not_null(ingested, "ingested_at_ns", index)?;
            row.set_item("ingested_at_ns", ingested.value(index))?;
        }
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

fn gc_dict(py: Python<'_>, report: &GcReport) -> PyResult<Py<PyDict>> {
    let out = PyDict::new(py);
    out.set_item("current", report.current)?;
    out.set_item("collected", report.collected.clone())?;
    out.set_item("retained_in_grace", report.retained_in_grace.clone())?;
    out.set_item("retained_pinned", report.retained_pinned.clone())?;
    out.set_item("retained_lineage", report.retained_lineage.clone())?;
    out.set_item("skipped_uncommitted", report.skipped_uncommitted.clone())?;
    out.set_item("skipped_corrupt", report.skipped_corrupt.clone())?;
    out.set_item("collected_quarantine", report.collected_quarantine.clone())?;
    out.set_item("retained_quarantine", report.retained_quarantine.clone())?;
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
///
/// `extended=True` 면 정규장 `bars` 가 아니라 연장 시간(장전·장후) 분봉의 `bars_ext` 파티션
/// (`stock_domain::lake::bars_ext_partition`, 버킷 없음)에 커밋한다.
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
    extended=false,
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
    extended: bool,
) -> PyResult<Py<PyDict>> {
    let market = MarketId::from_code(market).map_err(arg_err)?;
    let timeframe = Timeframe::from_code(tf).map_err(arg_err)?;
    let parsed = parse_rows(rows, market)?;
    commit_bar_rows(
        py,
        root,
        market,
        timeframe,
        date_iso,
        &parsed,
        writer_id,
        &source_revisions,
        expected_prev,
        buckets,
        extended,
    )
}

/// [`lake_commit_bars`] after its rows are parsed — also `bars_snapshot_commit`'s write
/// (`bars_io`), whose rows never were Python dicts.
#[allow(clippy::too_many_arguments)]
pub(crate) fn commit_bar_rows(
    py: Python<'_>,
    root: &str,
    market: MarketId,
    timeframe: Timeframe,
    date_iso: &str,
    parsed: &[BarRow],
    writer_id: &str,
    source_revisions: &[String],
    expected_prev: u64,
    buckets: Option<u16>,
    extended: bool,
) -> PyResult<Py<PyDict>> {
    if parsed.is_empty() {
        return Err(PyValueError::new_err(
            "rows 가 비어 있다 — 빈 커밋은 generation 을 올리지 않는다(호출자가 판단한다)",
        ));
    }

    let (dataset, partition) = dataset_partition_of(
        market,
        timeframe,
        date_iso,
        buckets,
        parsed[0].instrument_id.as_str(),
        extended,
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

    let batch = bars_batch(timeframe, parsed)?;
    let batches = [batch];
    let root = Path::new(root);
    let request = CommitRequest {
        root,
        dataset,
        partition: &partition,
        batches: &batches,
        schema_version: lake_schema::BARS_V1,
        key_columns: &BARS_KEY_COLUMNS,
        expected_prev,
        writer_id,
        source_revisions,
        // Default row-group cadence: one heartbeat per HEARTBEAT_ROWS rows.
        heartbeat_rows: None,
    };
    let manifest = py
        .detach(|| stock_lake::commit_partition(&request))
        .map_err(lake_err)?;
    manifest_summary(py, &manifest)
}

/// 커밋된 generation 에서 **한 종목**의 bars 행만 읽는다(`stock_lake::read_partition_where`).
///
/// 반환은 [`lake_read_bars`] 와 같은 꼴(`{"generation", "rows", "quarantined", "source_revisions"}`)이고
/// `rows` 는 `instrument_id == instrument_id` 인 행뿐이다. 파일 검증(sha256·행 수)은 같다. 그 종목을 담을 수
/// 없는 row group 은 풀지 않는다 — KR 분석이 종목 하나의 분봉(약 400행)을 얻으려고 하루 `M1` 파티션 전체
/// (약 60만 행)를 파이썬 dict 로 읽던 경로(리드 46 2026-10-13 메모리 인벤토리 #1)를 대신한다.
#[pyfunction]
#[pyo3(signature = (root, market, tf, date_iso, instrument_id, *, verify="sha256", extended=false))]
#[allow(clippy::too_many_arguments)]
fn lake_read_bars_instrument(
    py: Python<'_>,
    root: &str,
    market: &str,
    tf: &str,
    date_iso: &str,
    instrument_id: &str,
    verify: &str,
    extended: bool,
) -> PyResult<Py<PyDict>> {
    let market_id = MarketId::from_code(market).map_err(arg_err)?;
    let timeframe = Timeframe::from_code(tf).map_err(arg_err)?;
    let verify = verify_of(verify)?;
    InstrumentId::new(instrument_id.to_string())
        .map_err(|err| PyValueError::new_err(format!("instrument_id: {err}")))?;
    let (dataset, partition) = dataset_partition_of(
        market_id,
        timeframe,
        date_iso,
        None,
        instrument_id,
        extended,
    )?;
    let root = Path::new(root);
    let only = stock_lake::StringEq {
        column: "instrument_id",
        value: instrument_id,
    };
    let (outcome, revisions) = py
        .detach(|| {
            let outcome =
                stock_lake::read_partition_where(root, dataset, &partition, verify, only)?;
            let manifest = stock_lake::reader::read_manifest_at(
                root,
                dataset,
                &partition,
                outcome.generation,
            )?;
            let revisions = manifest.source_revisions().to_vec();
            Ok::<_, LakeError>((outcome, revisions))
        })
        .map_err(lake_err)?;
    read_outcome_dict(py, &outcome, &revisions)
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
#[pyo3(signature = (root, market, tf, date_iso, *, buckets=None, bucket_of=None, verify="sha256", extended=false))]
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
    extended: bool,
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
    let (dataset, partition) = dataset_partition_of(
        market_id,
        timeframe,
        date_iso,
        buckets,
        instrument_id,
        extended,
    )?;
    let root = Path::new(root);
    let (outcome, revisions) = py
        .detach(|| {
            let outcome = stock_lake::read_partition(root, dataset, &partition, verify)?;
            let manifest = stock_lake::reader::read_manifest_at(
                root,
                dataset,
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

/// 현재 generation 의 manifest 만 — `{"generation", "rows", "source_revisions", "committed_at_ns"}`,
/// 커밋된 것이 없으면 `None`. 행을 읽지 않는다(DAT-24 대량 원천: 같은 릴리스를 다시 받았는지 계보로 먼저 보고,
/// 바뀐 것이 없으면 수십만 행을 dict 로 읽지 않는다). 검증은 manifest 자기 digest 까지 — 파일 checksum 은
/// 행을 읽는 `lake_read_rows` 가 본다.
#[pyfunction]
fn lake_generation_lineage(
    py: Python<'_>,
    root: &str,
    dataset: &str,
    partition: &str,
) -> PyResult<Option<Py<PyDict>>> {
    let root_path = Path::new(root);
    let dir = layout::partition_dir(root_path, dataset, partition).map_err(lake_err)?;
    let Some(generation) = py.detach(|| layout::read_current(&dir)).map_err(lake_err)? else {
        return Ok(None);
    };
    let manifest = py
        .detach(|| stock_lake::reader::read_manifest_at(root_path, dataset, partition, generation))
        .map_err(lake_err)?;
    let out = PyDict::new(py);
    out.set_item("generation", generation)?;
    out.set_item("rows", manifest.total_rows())?;
    out.set_item("source_revisions", manifest.source_revisions().to_vec())?;
    out.set_item("committed_at_ns", manifest.committed_at_ns())?;
    Ok(Some(out.unbind()))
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

/// Serialize authoritative trial/repro evidence through the Rust pin producer.
/// Returns `(lake_pins.v1 JSON, root-bound evidence SHA-256)`. The authority
/// owner supplies the complete current snapshot and delivers the digest through
/// a trusted channel; this function does not authenticate an arbitrary file.
#[pyfunction]
fn lake_pins(root: &str, evidence_json: &str) -> PyResult<(String, String)> {
    let evidence: stock_runtime::lake_pins::LakePinEvidence =
        serde_json::from_str(evidence_json).map_err(arg_err)?;
    let pins = evidence.produce().map_err(arg_err)?;
    let root = canonical_pin_root(root)?;
    Ok((
        pins.canonical_json().map_err(arg_err)?,
        pins.binding_for_root(&root).map_err(arg_err)?,
    ))
}

/// 권위 데이터베이스(`runtime.sqlite`)를 읽어 **한 호출 안에서** 판정하고 수거한다
/// (IMP-70 §1·§12, IN-0098).
///
/// 이 함수가 하나인 이유가 계약이다. 증거를 읽어 돌려주고 호출자가 다음 줄에서 [`lake_gc`] 를
/// 부르면, 그 사이에 등록된 trial 의 pin 은 스냅샷에 없고 그 trial 이 읽은 세대는 지워질 수
/// 있다. 운영자에게 "GC 동안 등록을 멈추라"고 요구하는 것은 `plan/OPS.md` OPS-17 의 hidden
/// manual step 0 계약에 정면으로 어긋난다. 그래서 **증거 읽기 → pin 생산 → 수거 판정 → 수거
/// 세대 manifest 의 tombstone rename**이 `runtime.sqlite` 의 `BEGIN IMMEDIATE` 하나 안에서
/// 끝난다 (`stock_domain::sqlite::research::with_retention_lock`). 같은 잠금을 필요로 하는
/// `record_trial` 은 `busy_timeout`(5s) 만큼 기다렸다가 판정이 끝난 뒤 커밋한다 — 등록이
/// 먼저면 스냅샷에 들어오고, 판정이 먼저면 등록이 기다린다. 세 번째 순서는 없다. 러너의
/// carry(`runner_journal`)는 더 이상 증거가 아니다(FIX-1025 B5: 러너가 저널을 쓰지 않는다) —
/// 등록된 trial 이 없으면 아무것도 pin 되지 않고, 수집기 데이터셋은 `stock-stream` lake gc 의
/// 유예·보존 창만으로 정리된다.
///
/// **데이터 디렉터리 삭제는 잠금을 푼 뒤다**(`stock_lake::gc_deferred` →
/// `DeferredSweep::finish`, GPT-AUTO-CHECK 0065-A P1-2). tombstone 된 세대는 이미 어떤
/// reader 도 따라가지 않으므로 순서가 안전하고, 느리거나 큰 삭제가 런타임의 쓰기를
/// `SQLITE_BUSY` 로 몰지 않는다. 삭제가 중간에 실패하면 남은 데이터는 `lake_recover` 가 치운다.
///
/// lease 는 잡지 않는다. 보존 job 은 러너가 아니고, lease 를 잡으면 살아 있는 러너 앞에서
/// 거부되거나(`LeaseHeld`) TTL 이 지난 뒤 fencing token 을 올려 느린 writer 를 끊는다. 필요한
/// 것은 소유권이 아니라 판정 한 번 동안의 배타성이고, 그게 위의 잠금이다. 이 경로는
/// 데이터베이스에 쓰지 않는다.
///
/// 반환은 [`lake_gc`] 와 같은 `GcReport` dict + 검증된 `pinned`·`pin_binding_sha256`,
/// 파티션이 권위에 없으면 `{"skipped": "no_pin_entry"}`(보존). 오류는 두 갈래 그대로다 —
/// 증거·인자 문제 = `ValueError`, 파일을 열 수 없거나 잠금을 못 잡거나 lake 가 거부 =
/// `RuntimeError`. 어느 쪽이든 삭제는 일어나지 않는다.
#[pyfunction]
#[pyo3(signature = (
    root,
    dataset,
    partition,
    *,
    runtime_db,
    grace_ns,
    quarantine_grace_ns,
    now_ns,
))]
// `lake_gc` 와 같은 이유의 키워드 인자 계약이다.
#[allow(clippy::too_many_arguments)]
fn lake_gc_from_authority(
    py: Python<'_>,
    root: &str,
    dataset: &str,
    partition: &str,
    runtime_db: &str,
    grace_ns: i64,
    quarantine_grace_ns: i64,
    now_ns: i64,
) -> PyResult<Py<PyDict>> {
    let canonical_root = canonical_pin_root(root)?;
    let db = Path::new(runtime_db).to_owned();
    let decided = py
        .detach(|| {
            stock_domain::sqlite::research::with_retention_lock(
                &db,
                Duration::from_millis(stock_domain::sqlite::BUSY_TIMEOUT_MS),
                |rows| {
                    let evidence = stock_runtime::lake_pins::LakePinEvidence::from_rows(rows)
                        .map_err(RetentionError::Pins)?;
                    let pins = evidence.produce().map_err(RetentionError::Pins)?;
                    let binding = pins
                        .binding_for_root(&canonical_root)
                        .map_err(RetentionError::Pins)?;
                    let Some(pinned) = pins.pinned(dataset, partition) else {
                        return Ok(None);
                    };
                    let request = GcRequest {
                        root: Path::new(&canonical_root),
                        dataset,
                        partition,
                        grace_ns,
                        min_grace_ns: DEFAULT_MIN_GRACE_NS,
                        quarantine_grace_ns,
                        now_ns,
                        pinned,
                    };
                    // Only the manifest renames happen under the lock; the
                    // data deletion runs after it is released (below).
                    let sweep = stock_lake::gc_deferred(&request).map_err(RetentionError::Lake)?;
                    Ok(Some((sweep, pinned.to_vec(), binding)))
                },
            )
        })
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
    match decided {
        Err(RetentionError::Pins(err)) => Err(arg_err(err)),
        Err(RetentionError::Lake(err)) => Err(lake_arg_err(err)),
        Ok(None) => {
            let skipped = PyDict::new(py);
            skipped.set_item("skipped", "no_pin_entry")?;
            Ok(skipped.unbind())
        }
        Ok(Some((sweep, pinned, binding))) => {
            // `runtime.sqlite` is no longer locked: a large or stalled deletion
            // cannot make the runtime's writes wait (GPT-AUTO-CHECK 0065-A
            // P1-2). The tombstoned generations are already unreachable, and a
            // failure here leaves their data for `lake_recover`.
            let report = py.detach(|| sweep.finish()).map_err(lake_arg_err)?;
            let result = gc_dict(py, &report)?;
            result.bind(py).set_item("pinned", pinned)?;
            result.bind(py).set_item("pin_binding_sha256", binding)?;
            Ok(result)
        }
    }
}

/// 보존 판정 한 번이 실패하는 두 가지 이유. 둘 다 "아무것도 지우지 않았다"이고, 파이썬
/// 쪽에서 갈라지는 예외 종류가 달라서 합치지 않는다.
enum RetentionError {
    /// 증거를 pin 으로 만들 수 없다(문서 무효·스키마·빈 권위).
    Pins(stock_runtime::lake_pins::LakePinsError),
    /// lake 가 수거를 거부했다(파티션 잠김·손상·인자 바닥).
    Lake(LakeError),
}

/// 등록된 trial 하나를 권위 데이터베이스에 남긴다 (STRATEGY §11 — 등록되지 않은 실행은
/// 존재하지 않는다).
///
/// `spec_json` 은 `stock_runtime::trial::TrialSpec` 문서 그대로다. 해시·실행 신원·lake 주소는
/// 여기서 지어내지 않고 커널이 그 문서에서 유도한다(`lake_pins::trial_row`).
///
/// **러너가 쥐고 있으면 거부한다.** 파일을 여는 규약은 런타임과 같은
/// `stock_domain::sqlite::open_with_wal` 이고, 살아 있는 다른 프로세스의 lease 가 있으면
/// `LeaseHeld` = `RuntimeError` 다. 연구 루프가 러너 뒤에서 같은 파일에 쓰는 일은 없다.
/// 커밋 뒤에는 lease 를 **명시적으로 반납한다** — 한 번의 등록이 러너의 다음 기동을 TTL(30s)
/// 동안 막으면 안 된다. 반납 실패는 그대로 올라오고, 재등록은 멱등이다.
///
/// 반환 = `"INSERTED"` 또는 `"ALREADY_RECORDED"`(같은 명세 재등록은 행을 늘리지 않는다).
#[pyfunction]
#[pyo3(signature = (runtime_db, spec_json, *, recorded_at_ns))]
fn record_trial(
    py: Python<'_>,
    runtime_db: &str,
    spec_json: &str,
    recorded_at_ns: i64,
) -> PyResult<&'static str> {
    let spec: stock_runtime::TrialSpec = serde_json::from_str(spec_json).map_err(arg_err)?;
    let row = stock_runtime::lake_pins::trial_row(&spec, recorded_at_ns).map_err(arg_err)?;
    let db = Path::new(runtime_db).to_owned();
    let recorded = py
        .detach(|| {
            let mut writer = runtime_writer(&db)?;
            let recorded = writer
                .write_transaction(|tx| stock_domain::sqlite::research::record_trial(tx, &row))?;
            writer.release_lease()?;
            Ok::<_, stock_domain::error::DomainError>(recorded)
        })
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
    Ok(recorded_code(recorded))
}

/// 재현 capsule 하나를 권위 데이터베이스에 남긴다 (IN-0098 · IMP-70 §12).
///
/// `capsule_json` 은 `stock_runtime::replay::ReproCapsule` 문서 그대로다. trial 이 먼저
/// 등록돼 있어야 하고(외래키), `(trial_spec_hash, replay_mode)` 가 같은 다른 capsule 은
/// 거부된다. lease 규약은 [`record_trial`] 과 같다.
///
/// `dataset_restores` 가 들어오는 곳이 여기다 — 아카이브 검증이 끝난 세대만 그 참조를 얻고,
/// 그 세대만 [`lake_gc_from_authority`] 의 pin 에서 빠진다.
#[pyfunction]
#[pyo3(signature = (runtime_db, capsule_json, *, recorded_at_ns))]
fn record_capsule(
    py: Python<'_>,
    runtime_db: &str,
    capsule_json: &str,
    recorded_at_ns: i64,
) -> PyResult<&'static str> {
    let capsule: stock_runtime::ReproCapsule =
        serde_json::from_str(capsule_json).map_err(arg_err)?;
    let row = stock_runtime::lake_pins::capsule_row(&capsule, recorded_at_ns).map_err(arg_err)?;
    let db = Path::new(runtime_db).to_owned();
    let recorded = py
        .detach(|| {
            let mut writer = runtime_writer(&db)?;
            let recorded = writer
                .write_transaction(|tx| stock_domain::sqlite::research::record_capsule(tx, &row))?;
            writer.release_lease()?;
            Ok::<_, stock_domain::error::DomainError>(recorded)
        })
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
    Ok(recorded_code(recorded))
}

/// `runtime.sqlite` 를 런타임과 **같은 규약**으로 연다: WAL·FULL·마이그레이션·lease 청구.
/// 살아 있는 러너가 있으면 여기서 `LeaseHeld` 로 멈춘다.
fn runtime_writer(
    path: &Path,
) -> Result<stock_domain::sqlite::WriterConnection, stock_domain::error::DomainError> {
    stock_domain::sqlite::open_with_wal(
        path,
        stock_domain::sqlite::WriterId::StockRuntime,
        stock_domain::sqlite::RUNTIME_DDL,
        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
        stock_domain::sqlite::durability_for(stock_domain::sqlite::WriterId::StockRuntime),
    )
}

fn recorded_code(recorded: stock_domain::sqlite::research::Recorded) -> &'static str {
    match recorded {
        stock_domain::sqlite::research::Recorded::Inserted => "INSERTED",
        stock_domain::sqlite::research::Recorded::AlreadyRecorded => "ALREADY_RECORDED",
    }
}

fn canonical_pin_root(root: &str) -> PyResult<String> {
    let root = Path::new(root).canonicalize().map_err(arg_err)?;
    if !root.is_dir() {
        return Err(arg_err("lake root must be an existing directory"));
    }
    root.to_str()
        .map(str::to_owned)
        .ok_or_else(|| arg_err("lake root must be UTF-8"))
}

/// 도달할 수 없게 된 generation 과 유예가 끝난 격리물을 지운다.
///
/// 기간 파티션(`D1` = 월)은 커밋마다 그 달 전체를 **다시 쓴다** — lake 세대는 델타가 아니라
/// 스냅샷이다. 그래서 gc 없이 한 달을 수집하면 같은 달의 세대가 거래일 수만큼 쌓인다
/// (실측 16.9×, `docs/research/2026-09-21-lake-partition-bench/`). 이 함수는 그 잔류를 지우는
/// 유일한 지점이다.
///
/// 수거 조건 다섯 가지는 전부 `stock_lake::compaction::gc` 가 소유한다: `CURRENT` 가 아니고,
/// `CURRENT` 보다 오래됐고, `committed_at_ns + grace_ns` 가 과거이며, `pinned` 에 없고,
/// 가격 기준 계보(이관 세대와 그 직전 세대)가 읽지 않는다.
/// 여기서 다시 판정하지 않는다.
///
/// * `grace_ns` — 세대가 밀려난 뒤 남아 있는 시간. reader-safety 바닥은
///   `stock_lake::DEFAULT_MIN_GRACE_NS`(60s)로 **고정**이고 호출자가 낮출 수 없다. reader 는
///   `CURRENT` 를 읽은 다음 그 manifest 가 지목한 파일을 여는데, 그 사이를 gc 가 비우면 이미
///   결정을 내린 reader 밑에서 파일이 사라진다. 바닥 아래 값은 `ValueError` 다.
/// * `evidence_json` / `binding_sha256` — complete current trial/capsule evidence
///   and the root-bound checkpoint received independently from its authority
///   owner. Rust re-derives pins and verifies the checkpoint before any GC I/O.
///   Whether that document is still current is the supplying owner's problem on
///   this path; [`lake_gc_from_authority`] is the one that answers it with a
///   lock instead of a rule. There is no raw `pinned=[]` escape hatch. Unknown
///   partitions are preserved.
/// * `exported_json` — optional `lake_pins.v1` export, compared exactly with the
///   trusted producer result. Never used as an independent pin authority.
/// * `quarantine_grace_ns` — `_quarantine/*` 은 사건 증거다. 제 유예를 넘긴 것만, 그리고
///   시각을 읽을 수 있는 것만 지운다.
/// * `now_ns` — grace 창을 재는 시계. 호출자가 준다(이 층이 시계를 숨기지 않는다).
///
/// 반환은 `GcReport` + 검증된 `pinned`·`pin_binding_sha256`다. 수거되지 않은 이유는
/// (`retained_in_grace`·`retained_pinned`·`retained_lineage`·`skipped_uncommitted`·
/// `skipped_corrupt`) — 가격 기준 계보가 읽는 세대(이관 세대와 그 직전 세대,
/// `stock_lake::price_basis`)는 유예·pin 과 무관하게 남고, 읽을 수 없는 manifest 는 나이를 알 수 없으니 지우지 않고 드러내고, `CURRENT` 앞선 것은 recover 의
/// 소관이라 gc 가 손대지 않는다.
///
/// 파티션 락은 `gc` 가 직접 잡는다(owner `"gc"`). 살아 있는 writer 가 쥐고 있으면
/// `PartitionLocked` = `RuntimeError` 이고, 이 함수는 기다리지 않고 그대로 올린다.
#[pyfunction]
#[pyo3(signature = (
    root,
    dataset,
    partition,
    *,
    grace_ns,
    quarantine_grace_ns,
    now_ns,
    evidence_json,
    binding_sha256,
    exported_json=None,
))]
// Python 쪽 키워드 인자 계약이다(`lake_commit_bars` 와 같은 이유). 구조체로 묶으면
// Python 호출자가 dict 를 만들어야 하고, 그 dict 가 다시 검증 대상이 된다.
#[allow(clippy::too_many_arguments)]
fn lake_gc(
    py: Python<'_>,
    root: &str,
    dataset: &str,
    partition: &str,
    grace_ns: i64,
    quarantine_grace_ns: i64,
    now_ns: i64,
    evidence_json: &str,
    binding_sha256: &str,
    exported_json: Option<&str>,
) -> PyResult<Py<PyDict>> {
    let evidence: stock_runtime::lake_pins::LakePinEvidence =
        serde_json::from_str(evidence_json).map_err(arg_err)?;
    let pins = evidence.produce().map_err(arg_err)?;
    let canonical_root = canonical_pin_root(root)?;
    pins.verify_binding_for_root(&canonical_root, binding_sha256)
        .map_err(arg_err)?;
    if let Some(exported) = exported_json {
        pins.verify_export(exported, pins.binding_sha256())
            .map_err(arg_err)?;
    }
    let Some(pinned) = pins.pinned(dataset, partition) else {
        let skipped = PyDict::new(py);
        skipped.set_item("skipped", "no_pin_entry")?;
        return Ok(skipped.unbind());
    };
    let request = GcRequest {
        root: Path::new(&canonical_root),
        dataset,
        partition,
        grace_ns,
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        quarantine_grace_ns,
        now_ns,
        pinned,
    };
    let report = py
        .detach(|| stock_lake::gc(&request))
        .map_err(lake_arg_err)?;
    let result = gc_dict(py, &report)?;
    result.bind(py).set_item("pinned", pinned)?;
    result
        .bind(py)
        .set_item("pin_binding_sha256", binding_sha256)?;
    Ok(result)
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
        .detach(|| stock_symbol::arrow_io::load_committed_cached(root_path, market))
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

/// 발행자 코드(`SEC_CIK`·`DART_CORP_CODE`) → 그 순간 그 코드가 덮은 종목 id 들(정렬).
///
/// 반환 = 코드 순서대로 `{"code", "instruments": [...]}`. 한 발행자는 여러 증권(보통주·종류주)을 덮을 수 있어
/// 목록이다 — 하나로 접지 않는다(호출자가 티커로 종류를 가른다). 빈 목록 = 그 순간 그 코드의 창이 없음(원장이 아직
/// 모르는 발행자). `at_ns` 는 사건 시각(공시 접수 시각 등)이다.
#[pyfunction]
#[pyo3(signature = (root, market, scheme, codes, *, provider, at_ns))]
fn symbol_issuer_instruments(
    py: Python<'_>,
    root: &str,
    market: &str,
    scheme: &str,
    codes: Vec<String>,
    provider: &str,
    at_ns: i64,
) -> PyResult<Py<PyList>> {
    let market = MarketId::from_code(market).map_err(arg_err)?;
    let scheme = stock_symbol::IssuerScheme::from_code(scheme).map_err(arg_err)?;
    let root_path = Path::new(root);
    let master = py
        .detach(|| stock_symbol::arrow_io::load_committed_cached(root_path, market))
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
    let out = PyList::empty(py);
    for code in &codes {
        let item = PyDict::new(py);
        item.set_item("code", code.as_str())?;
        let ids: Vec<String> = master
            .issuer_instruments(provider, scheme, code, at_ns)
            .iter()
            .map(|id| id.as_str().to_string())
            .collect();
        item.set_item("instruments", ids)?;
        out.append(item)?;
    }
    Ok(out.unbind())
}

/// `(provider 심볼, 시각)` 마다 **`known_at_ns` 에 알려진** 원장이 말하는 상장 상태 (T4.6, 2026-10-18).
///
/// 반환 = `queries` **순서 그대로**의 리스트, 각 항목 =
/// `{"symbol", "at_ns", "state", "instrument_id", "venue", "valid_from_ns", "valid_to_ns",
/// "evidence", "successors", "candidates", "reason"}`.
///
/// * `state` = `OPEN` · `CLOSED` · `CONTINUED`(같은 종목이 다른 티커로 이어진다 — 개명) ·
///   `ENDED_UNSTATED`(창이 끝났지만 닫힘을 말하는 사건이 없다 — 이력 가져오기의 끝) · `AMBIGUOUS` · `UNKNOWN`
///   (`stock_symbol::state::ListingState`). `CLOSED`·`CONTINUED` 만 "원장이 닫혔다고 말한다"이다.
/// * `evidence` = 끝난 창을 낸 사건 `{"kind", "event_id", "revision", "source_id", "source_revision",
///   "occurred_at_ns", "available_at_ns", "ingested_at_ns"}`, 없으면 `None`.
/// * `successors` = `CONTINUED` 의 `[[symbol, venue, valid_from_ns], ...]`, `candidates` = `AMBIGUOUS` 의 id 들.
///
/// 사건은 `available_at_ns` 와 `ingested_at_ns` 가 둘 다 `known_at_ns` 이하일 때만 센다 — 그때 없던 닫힘을
/// 과거 판단에 섞지 않는다. 판정은 오류가 아니라 값이다(`symbol_resolve` 와 같은 규칙). 커밋된 원장이 없으면
/// `RuntimeError` — 호출자는 "닫힘을 판정하지 못했다"로 다뤄야 하고, 열린 것으로 읽으면 안 된다.
#[pyfunction]
#[pyo3(signature = (root, market, queries, *, provider, known_at_ns))]
fn symbol_listing_states(
    py: Python<'_>,
    root: &str,
    market: &str,
    queries: Vec<(String, i64)>,
    provider: &str,
    known_at_ns: i64,
) -> PyResult<Py<PyList>> {
    let market = MarketId::from_code(market).map_err(arg_err)?;
    let root_path = Path::new(root);
    let master = py
        .detach(|| stock_symbol::arrow_io::load_committed_cached(root_path, market))
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
    if master.events().is_empty() {
        return Err(PyRuntimeError::new_err(format!(
            "{root} 에 {} symbol master 가 커밋돼 있지 않다 — \
             `stock-migrate symbols bootstrap --apply` 먼저",
            market.code()
        )));
    }
    let known = master.listings_known_at(provider, known_at_ns);
    let out = PyList::empty(py);
    for (symbol, at_ns) in &queries {
        let state = known.state(symbol, *at_ns);
        let item = PyDict::new(py);
        item.set_item("symbol", symbol.as_str())?;
        item.set_item("at_ns", *at_ns)?;
        item.set_item("state", state.code())?;
        let window = state.window();
        item.set_item(
            "instrument_id",
            window.map(|w| w.instrument.as_str().to_string()),
        )?;
        item.set_item("venue", window.map(|w| w.venue.clone()))?;
        item.set_item("valid_from_ns", window.map(|w| w.valid_from_ns))?;
        item.set_item("valid_to_ns", window.and_then(|w| w.valid_to_ns))?;
        match state.evidence() {
            Some(evidence) => {
                let entry = PyDict::new(py);
                entry.set_item("kind", evidence.kind.code())?;
                entry.set_item("event_id", evidence.event_id.as_str())?;
                entry.set_item("revision", evidence.revision)?;
                entry.set_item("source_id", evidence.source_id.as_str())?;
                entry.set_item("source_revision", evidence.source_revision.as_str())?;
                entry.set_item("occurred_at_ns", evidence.occurred_at_ns)?;
                entry.set_item("available_at_ns", evidence.available_at_ns)?;
                entry.set_item("ingested_at_ns", evidence.ingested_at_ns)?;
                item.set_item("evidence", entry)?;
            }
            None => item.set_item("evidence", py.None())?,
        }
        let successors = PyList::empty(py);
        let candidates = PyList::empty(py);
        match &state {
            stock_symbol::ListingState::Continued {
                successors: next, ..
            } => {
                for successor in next {
                    successors.append((
                        successor.symbol.as_str(),
                        successor.venue.as_str(),
                        successor.valid_from_ns,
                    ))?;
                }
            }
            stock_symbol::ListingState::Ambiguous { instruments } => {
                for instrument in instruments {
                    candidates.append(instrument.as_str())?;
                }
            }
            _ => {}
        }
        item.set_item("successors", successors)?;
        item.set_item("candidates", candidates)?;
        item.set_item("reason", state.reason(provider, symbol, *at_ns))?;
        out.append(item)?;
    }
    Ok(out.unbind())
}

// ── canonical source 데이터셋 (S8 E-5c) ────────────────────────────────────

/// `fundamentals`·`events`·`corporate_actions`·`relations` 결속: dataset → (schema 버전, 파티션 안 유일 키).
///
/// bars 가 전용 함수를 유지하는 이유와 같은 이유로 이 셋은 **일반 함수**다 — 봉은 가격 기하라는
/// 고유 규칙이 있어 `stock_data::bar::Bar` 를 경유해야 하지만, 이 셋의 규칙은 전부
/// `stock_domain::canonical` 이 소유하므로 dataset 마다 함수를 복제하면 같은 변환이 세 벌이 된다.
///
/// 키가 행 id 하나인 것은 계약이다: `fact_id`·`event_id`·`action_row_id` 는 "source 신원 +
/// revision" 으로 만들어진 **불변 행 식별자**라 정정판(revision+1)은 다른 행이고, 논리 신원으로
/// 키를 잡으면 정정이 원본을 덮어쓴다.
const CANONICAL_DATASETS: [(&str, &str, &str); 13] = [
    (
        domain_canonical::FUNDAMENTALS_DATASET,
        lake_schema::FUNDAMENTALS_V1,
        "fact_id",
    ),
    (
        domain_canonical::EVENTS_DATASET,
        lake_schema::EVENTS_V1,
        "event_id",
    ),
    (
        domain_canonical::CORPORATE_ACTIONS_DATASET,
        lake_schema::CORPORATE_ACTIONS_V1,
        "action_row_id",
    ),
    (
        domain_canonical::RELATIONS_DATASET,
        lake_schema::RELATIONS_V1,
        "edge_id",
    ),
    (
        domain_canonical::DAILY_VALUES_DATASET,
        lake_schema::DAILY_VALUES_V1,
        "value_id",
    ),
    (
        domain_canonical::REGULAR_SESSION_VALUES_DATASET,
        lake_schema::REGULAR_SESSION_VALUES_V1,
        "row_id",
    ),
    (
        domain_canonical::INVESTOR_FLOWS_DATASET,
        lake_schema::INVESTOR_FLOWS_V1,
        "flow_id",
    ),
    (
        domain_canonical::BREAK_VERDICTS_DATASET,
        lake_schema::BREAK_VERDICTS_V1,
        "verdict_id",
    ),
    (
        domain_canonical::VOLUME_PROFILES_DATASET,
        lake_schema::VOLUME_PROFILES_V1,
        "profile_id",
    ),
    (
        domain_canonical::SESSION_DELTAS_DATASET,
        lake_schema::SESSION_DELTAS_V1,
        "delta_id",
    ),
    (
        domain_canonical::OPTIONS_CHAIN_DATASET,
        lake_schema::OPTIONS_CHAIN_V1,
        "row_id",
    ),
    (
        domain_canonical::SEC_FETCH_RECEIPTS_DATASET,
        lake_schema::SEC_FETCH_RECEIPTS_V1,
        "receipt_id",
    ),
    (
        domain_canonical::DART_LIST_RECEIPTS_DATASET,
        lake_schema::DART_LIST_RECEIPTS_V1,
        "receipt_id",
    ),
];

pub(crate) fn canonical_binding(dataset: &str) -> PyResult<(&'static str, &'static str)> {
    CANONICAL_DATASETS
        .iter()
        .find(|(name, _, _)| *name == dataset)
        .map(|(_, version, key)| (*version, *key))
        .ok_or_else(|| {
            PyValueError::new_err(format!(
                "canonical source dataset 이 아니다: {dataset} ({}). bars 는 \
                 lake_commit_bars/lake_read_bars, features 는 lake_commit_features/\
                 lake_read_features 를 쓴다",
                CANONICAL_DATASETS
                    .iter()
                    .map(|(name, _, _)| *name)
                    .collect::<Vec<_>>()
                    .join("|")
            ))
        })
}

/// dataset 별 행 규칙(`stock_domain::canonical` · `stock_domain::feature_rows`). 커밋 전에 여기서
/// 한 번, lake 가 다시 한 번 본다 — 앞의 것은 위치를 담은 `ValueError` 를 주고, 뒤의 것은 이
/// 바인딩을 거치지 않은 writer 까지 막는다.
pub(crate) fn validate_rows_arg(
    dataset: &str,
    partition: &str,
    batches: &[RecordBatch],
) -> PyResult<()> {
    // 규칙은 한 곳에만 있다 — `stock_lake::schema::validate_rows` 가 dataset 별 행 규칙·파티션
    // 대조·payload 정규형까지 전부 소유하고, 여기서는 그 거부를 호출자 잘못(`ValueError`)으로
    // 옮기기만 한다. 커밋 경로가 같은 검사를 다시 하지만 그것은 이 바인딩을 거치지 않는 writer 를
    // 위한 것이다.
    lake_schema::validate_rows(dataset, partition, batches).map_err(lake_arg_err)
}

/// 한 열의 값들. Arrow 배열 생성을 열 타입 하나당 한 곳에서만 한다.
enum ColumnValues {
    Text(Vec<Option<String>>),
    I64(Vec<Option<i64>>),
    I32(Vec<Option<i32>>),
    U8(Vec<Option<u8>>),
    U32(Vec<Option<u32>>),
    F64(Vec<Option<f64>>),
    Date(Vec<Option<i32>>),
    Digest(Vec<Option<Vec<u8>>>),
    /// `List<Int64>` (`volume_profiles.volumes`): a Python `list` of `int`.
    I64List(Vec<Option<Vec<i64>>>),
    /// `Boolean` (`sec_fetch_receipts.recent_truncated`): exactly a Python `bool`.
    Bool(Vec<Option<bool>>),
}

impl ColumnValues {
    fn empty(data_type: &DataType, name: &str) -> PyResult<ColumnValues> {
        Ok(match data_type {
            DataType::Utf8 => ColumnValues::Text(Vec::new()),
            DataType::Int64 => ColumnValues::I64(Vec::new()),
            DataType::Int32 => ColumnValues::I32(Vec::new()),
            DataType::UInt8 => ColumnValues::U8(Vec::new()),
            DataType::UInt32 => ColumnValues::U32(Vec::new()),
            DataType::Float64 => ColumnValues::F64(Vec::new()),
            DataType::Date32 => ColumnValues::Date(Vec::new()),
            DataType::FixedSizeBinary(DIGEST_BYTES) => ColumnValues::Digest(Vec::new()),
            DataType::List(item) if item.data_type() == &DataType::Int64 => {
                ColumnValues::I64List(Vec::new())
            }
            DataType::Boolean => ColumnValues::Bool(Vec::new()),
            other => {
                return Err(PyRuntimeError::new_err(format!(
                    "{name} 열의 Arrow 타입 {other:?} 은 이 바인딩이 변환하지 못한다"
                )));
            }
        })
    }

    fn push(&mut self, value: Option<Bound<'_, PyAny>>, index: usize, name: &str) -> PyResult<()> {
        match self {
            ColumnValues::Text(values) => values.push(match value {
                None => None,
                Some(value) => Some(text_value(&value, index, name)?),
            }),
            ColumnValues::I64(values) => values.push(match value {
                None => None,
                Some(value) => Some(int_value(&value, index, name)?),
            }),
            ColumnValues::I32(values) => values.push(match value {
                None => None,
                Some(value) => Some(bounded_int::<i32>(&value, index, name, "i32")?),
            }),
            ColumnValues::U8(values) => values.push(match value {
                None => None,
                Some(value) => Some(bounded_int::<u8>(&value, index, name, "u8")?),
            }),
            ColumnValues::U32(values) => values.push(match value {
                None => None,
                Some(value) => Some(bounded_int::<u32>(&value, index, name, "u32")?),
            }),
            ColumnValues::F64(values) => values.push(match value {
                None => None,
                Some(value) => Some(float_value(&value, index, name)?),
            }),
            ColumnValues::Date(values) => values.push(match value {
                None => None,
                Some(value) => {
                    let iso = text_value(&value, index, name)?;
                    Some(
                        domain_canonical::date32_from_iso(&iso)
                            .map_err(|err| row_err(index, format!("{name}: {err} ({iso})")))?,
                    )
                }
            }),
            ColumnValues::Digest(values) => values.push(match value {
                None => None,
                Some(value) => {
                    let hex = text_value(&value, index, name)?;
                    Some(decode_digest(&hex, index, name)?)
                }
            }),
            ColumnValues::I64List(values) => values.push(match value {
                None => None,
                Some(value) => {
                    // Exactly a list: a str or a dict also iterates, and would become numbers.
                    let list = value.cast::<PyList>().map_err(|_| {
                        row_err(
                            index,
                            format!("{name} 가 list 가 아니다: {}", type_name(&value)),
                        )
                    })?;
                    let mut out = Vec::with_capacity(list.len());
                    for item in list.iter() {
                        out.push(int_value(&item, index, name)?);
                    }
                    Some(out)
                }
            }),
            ColumnValues::Bool(values) => values.push(match value {
                None => None,
                Some(value) => {
                    // Exactly a bool: 0/1 or "true" are not one.
                    if !value.is_exact_instance_of::<PyBool>() {
                        return Err(row_err(
                            index,
                            format!("{name} 가 bool 이 아니다: {}", type_name(&value)),
                        ));
                    }
                    Some(value.extract::<bool>()?)
                }
            }),
        }
        Ok(())
    }

    fn finish(self, name: &str) -> PyResult<ArrayRef> {
        Ok(match self {
            ColumnValues::Text(values) => Arc::new(values.into_iter().collect::<StringArray>()),
            ColumnValues::I64(values) => Arc::new(values.into_iter().collect::<Int64Array>()),
            ColumnValues::I32(values) => Arc::new(values.into_iter().collect::<Int32Array>()),
            ColumnValues::U8(values) => Arc::new(values.into_iter().collect::<UInt8Array>()),
            ColumnValues::U32(values) => Arc::new(values.into_iter().collect::<UInt32Array>()),
            ColumnValues::F64(values) => Arc::new(values.into_iter().collect::<Float64Array>()),
            ColumnValues::Date(values) => Arc::new(values.into_iter().collect::<Date32Array>()),
            ColumnValues::Digest(values) => Arc::new(
                FixedSizeBinaryArray::try_from_sparse_iter_with_size(
                    values.into_iter(),
                    DIGEST_BYTES,
                )
                .map_err(|err| PyRuntimeError::new_err(format!("{name} 열 생성 실패: {err}")))?,
            ),
            ColumnValues::I64List(values) => {
                Arc::new(ListArray::from_iter_primitive::<Int64Type, _, _>(
                    values
                        .into_iter()
                        .map(|list| list.map(|items| items.into_iter().map(Some))),
                ))
            }
            ColumnValues::Bool(values) => Arc::new(values.into_iter().collect::<BooleanArray>()),
        })
    }
}

/// `payload_sha256` 의 바이트 수. Arrow `FixedSizeBinary(32)` 와 같은 값이어야 한다.
const DIGEST_BYTES: i32 = 32;

fn text_value(value: &Bound<'_, PyAny>, index: usize, key: &str) -> PyResult<String> {
    value.extract::<String>().map_err(|_| {
        row_err(
            index,
            format!("{key} 가 문자열이 아니다: {}", type_name(value)),
        )
    })
}

/// `f64` 로 손실 없이 옮겨지는 가장 큰 정수 크기(2^53).
const F64_EXACT_INT: i64 = 1 << 53;

/// 정확히 Python `float`, 또는 ±2^53 안의 정확히 Python `int` 만 `f64` 로 받는다. `bool`·`numpy`
/// 스칼라·`Decimal`·`Fraction` 은 `__float__` 로 조용히 수가 되므로 거부하고, 2^53 을 넘는 정수는
/// 반올림되므로 거부한다. NaN·무한대는 여기서 막지 않는다 — 행 규칙(`feature_rows`)이 위치를 담아
/// 거부한다.
fn float_value(value: &Bound<'_, PyAny>, index: usize, key: &str) -> PyResult<f64> {
    if value.is_exact_instance_of::<PyFloat>() {
        return value
            .extract::<f64>()
            .map_err(|_| row_err(index, format!("{key} 를 읽지 못했다")));
    }
    if value.is_exact_instance_of::<PyInt>() {
        let raw = value
            .extract::<i64>()
            .map_err(|_| row_err(index, format!("{key} 정수가 i64 범위 밖이다")))?;
        if !(-F64_EXACT_INT..=F64_EXACT_INT).contains(&raw) {
            return Err(row_err(
                index,
                format!("{key} = {raw} 는 f64 로 정확히 옮겨지지 않는다(|값| > 2^53)"),
            ));
        }
        // |raw| <= 2^53 이므로 이 변환은 정확하다.
        return Ok(raw as f64);
    }
    Err(row_err(
        index,
        format!("{key} 가 float/int 가 아니다: {}", type_name(value)),
    ))
}

fn bounded_int<T: TryFrom<i64>>(
    value: &Bound<'_, PyAny>,
    index: usize,
    key: &str,
    bound: &str,
) -> PyResult<T> {
    let raw = int_value(value, index, key)?;
    T::try_from(raw).map_err(|_| row_err(index, format!("{key} 범위 밖({bound}): {raw}")))
}

/// 64 자 소문자 hex → 32 바이트. 다이제스트를 문자열로 주고받는 이유는 왕복 동일성이다 —
/// `bytes` 로 받으면 Python 쪽에서 `.hex()` 와 `.digest()` 가 섞인다.
fn decode_digest(value: &str, index: usize, key: &str) -> PyResult<Vec<u8>> {
    let expected = DIGEST_BYTES as usize * 2;
    if value.len() != expected {
        return Err(row_err(
            index,
            format!("{key} 는 {expected} 자 hex 여야 한다: {} 자", value.len()),
        ));
    }
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(DIGEST_BYTES as usize);
    for pair in bytes.chunks_exact(2) {
        let high = hex_nibble(pair[0])
            .ok_or_else(|| row_err(index, format!("{key} 가 hex 가 아니다: {value}")))?;
        let low = hex_nibble(pair[1])
            .ok_or_else(|| row_err(index, format!("{key} 가 hex 가 아니다: {value}")))?;
        out.push(high << 4 | low);
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

pub(crate) fn encode_digest(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// 행 dict 목록 → 스키마 계약대로의 `RecordBatch`.
///
/// 키 집합은 스키마 열과 **정확히** 같아야 한다. 누락 키를 NULL 로 채우지 않는 이유는 bars 와
/// 같다: 빠뜨린 열과 "없다고 진술한 열"은 다른 사실이고, 전자를 후자로 바꾸면 결손이 데이터가
/// 된다. 비-nullable 열의 `None` 도 마찬가지로 거부한다.
pub(crate) fn rows_to_batch(schema: &Schema, rows: &Bound<'_, PyAny>) -> PyResult<RecordBatch> {
    let names: Vec<&str> = schema.fields().iter().map(|f| f.name().as_str()).collect();
    let mut columns: Vec<ColumnValues> = schema
        .fields()
        .iter()
        .map(|field| ColumnValues::empty(field.data_type(), field.name()))
        .collect::<PyResult<_>>()?;

    let mut count = 0_usize;
    for (index, value) in rows.try_iter()?.enumerate() {
        let value = value?;
        let row = value
            .cast::<PyDict>()
            .map_err(|_| row_err(index, format!("dict 가 아니다: {}", type_name(&value))))?;
        for key in row.keys() {
            let name = key.extract::<String>().map_err(|_| {
                row_err(index, format!("키가 문자열이 아니다: {}", type_name(&key)))
            })?;
            if !names.contains(&name.as_str()) {
                return Err(row_err(
                    index,
                    format!("스키마에 없는 키: {name} ({} 열 = {names:?})", names.len()),
                ));
            }
        }
        for (field, column) in schema.fields().iter().zip(columns.iter_mut()) {
            let name = field.name().as_str();
            let cell = match row.get_item(name)? {
                None => {
                    return Err(row_err(
                        index,
                        format!("{name} 키 누락 — 없는 값은 None 으로 명시한다"),
                    ));
                }
                Some(value) if value.is_none() => {
                    if !field.is_nullable() {
                        return Err(row_err(
                            index,
                            format!("{name} 이 None 이다 — 이 열은 비-nullable 이다"),
                        ));
                    }
                    None
                }
                Some(value) => Some(value),
            };
            column.push(cell, index, name)?;
        }
        count += 1;
    }
    if count == 0 {
        return Err(PyValueError::new_err(
            "rows 가 비어 있다 — 빈 커밋은 generation 을 올리지 않는다(호출자가 판단한다)",
        ));
    }

    let arrays = columns
        .into_iter()
        .zip(schema.fields().iter())
        .map(|(column, field)| column.finish(field.name()))
        .collect::<PyResult<Vec<ArrayRef>>>()?;
    RecordBatch::try_new(Arc::new(schema.clone()), arrays)
        .map_err(|err| PyValueError::new_err(format!("RecordBatch 생성 실패: {err}")))
}

fn batch_to_rows(py: Python<'_>, batch: &RecordBatch, out: &Bound<'_, PyList>) -> PyResult<()> {
    for index in 0..batch.num_rows() {
        let row = PyDict::new(py);
        for (position, field) in batch.schema().fields().iter().enumerate() {
            let array = batch.column(position);
            let name = field.name().as_str();
            if array.is_null(index) {
                if !field.is_nullable() {
                    return Err(PyRuntimeError::new_err(format!(
                        "{name}[{index}] 가 null 이다 — 비-nullable 열이다"
                    )));
                }
                row.set_item(name, py.None())?;
                continue;
            }
            match field.data_type() {
                DataType::Utf8 => {
                    row.set_item(name, downcast::<StringArray>(array, name)?.value(index))?
                }
                DataType::Int64 => {
                    row.set_item(name, downcast::<Int64Array>(array, name)?.value(index))?
                }
                DataType::Int32 => {
                    row.set_item(name, downcast::<Int32Array>(array, name)?.value(index))?
                }
                DataType::UInt8 => {
                    row.set_item(name, downcast::<UInt8Array>(array, name)?.value(index))?
                }
                DataType::UInt32 => {
                    row.set_item(name, downcast::<UInt32Array>(array, name)?.value(index))?
                }
                DataType::Float64 => {
                    row.set_item(name, downcast::<Float64Array>(array, name)?.value(index))?
                }
                DataType::Date32 => {
                    let days = downcast::<Date32Array>(array, name)?.value(index);
                    let iso = domain_canonical::date32_to_iso(days).map_err(|err| {
                        PyRuntimeError::new_err(format!("{name}[{index}] = {days}: {err}"))
                    })?;
                    row.set_item(name, iso)?
                }
                DataType::FixedSizeBinary(DIGEST_BYTES) => row.set_item(
                    name,
                    encode_digest(downcast::<FixedSizeBinaryArray>(array, name)?.value(index)),
                )?,
                DataType::Boolean => {
                    row.set_item(name, downcast::<BooleanArray>(array, name)?.value(index))?
                }
                DataType::List(item) if item.data_type() == &DataType::Int64 => {
                    let list = downcast::<ListArray>(array, name)?.value(index);
                    let items = list.as_any().downcast_ref::<Int64Array>().ok_or_else(|| {
                        PyRuntimeError::new_err(format!("{name} 열의 항목이 Int64 가 아니다"))
                    })?;
                    if items.null_count() > 0 {
                        return Err(PyRuntimeError::new_err(format!(
                            "{name}[{index}] 에 null 항목이 있다"
                        )));
                    }
                    row.set_item(name, items.values().to_vec())?
                }
                other => {
                    return Err(PyRuntimeError::new_err(format!(
                        "{name} 열의 Arrow 타입 {other:?} 은 이 바인딩이 변환하지 못한다"
                    )));
                }
            }
        }
        out.append(row)?;
    }
    Ok(())
}

fn downcast<'a, T: 'static>(array: &'a ArrayRef, name: &str) -> PyResult<&'a T> {
    array
        .as_any()
        .downcast_ref::<T>()
        .ok_or_else(|| PyRuntimeError::new_err(format!("{name} 열이 계약 타입이 아니다")))
}

/// canonical source dataset 의 파티션(dataset 아래 상대 경로).
///
/// `market=None` 은 시장 전체 공지(`events` 전용, `market=GLOBAL`)다. 절삭은 Rust 가 한다 —
/// Python 이 `date[:4]` 를 쓰면 같은 규칙이 두 곳에 생긴다.
///
/// `events` 는 행의 `source_id`·`event_kind` 가 필수다(DAT-24c: `market=<M>/source=<원천
/// 계열>/period=<해 또는 달>`, `stock_domain::lake::events_partition`). 없으면 옛 배치
/// (`market/period`)로 쓰려던 호출자이므로 `ValueError` — 다른 dataset 에 주면 역시 거부한다.
///
/// `session_deltas` 는 행의 `instrument_id`(티커)가 필수다(`market=<M>/period=<해>/bucket=<NN>`,
/// `stock_domain::lake::session_deltas_partition` — 버킷 = 그 티커의 봉 해시 버킷). 다른 dataset 에
/// 주면 거부한다.
///
/// `options_chain` 은 `market`(KR)·`underlying`(K200)·`source_id`(`krx_open_api` = 달 ·
/// `kis_option_board` = 날)가 필수다(`market=<M>/underlying=<U>/source=<S>/period=<달 또는 날>`,
/// `stock_domain::lake::options_chain_partition`). `underlying` 을 다른 dataset 에 주면 거부한다.
#[pyfunction]
#[pyo3(signature = (dataset, date_iso, *, market=None, source_id=None, event_kind=None, instrument_id=None, underlying=None))]
fn canonical_partition(
    dataset: &str,
    date_iso: &str,
    market: Option<&str>,
    source_id: Option<&str>,
    event_kind: Option<&str>,
    instrument_id: Option<&str>,
    underlying: Option<&str>,
) -> PyResult<String> {
    let market_id = match market {
        None => None,
        Some(code) => Some(MarketId::from_code(code).map_err(arg_err)?),
    };
    let takes_source = dataset == domain_canonical::EVENTS_DATASET
        || dataset == domain_canonical::OPTIONS_CHAIN_DATASET;
    if (!takes_source && source_id.is_some())
        || (dataset != domain_canonical::EVENTS_DATASET && event_kind.is_some())
    {
        return Err(PyValueError::new_err(format!(
            "source_id 는 events·options_chain, event_kind 는 events 파티션 전용이다 — {dataset} 파티션에는 없다"
        )));
    }
    if dataset != domain_canonical::OPTIONS_CHAIN_DATASET && underlying.is_some() {
        return Err(PyValueError::new_err(format!(
            "underlying 은 options_chain 파티션 전용이다 — {dataset} 파티션에는 없다"
        )));
    }
    if dataset != domain_canonical::SESSION_DELTAS_DATASET && instrument_id.is_some() {
        return Err(PyValueError::new_err(format!(
            "instrument_id 는 session_deltas 파티션 전용이다 — {dataset} 파티션에는 없다"
        )));
    }
    let domain_path = match dataset {
        domain_canonical::FUNDAMENTALS_DATASET => {
            let market_id = market_id.ok_or_else(|| {
                PyValueError::new_err("fundamentals 파티션에는 market 이 필요하다")
            })?;
            domain_lake::fundamentals_partition(market_id, date_iso).map_err(arg_err)?
        }
        domain_canonical::EVENTS_DATASET => {
            let (Some(source_id), Some(event_kind)) = (source_id, event_kind) else {
                return Err(PyValueError::new_err(
                    "events 파티션에는 source_id·event_kind 가 필요하다 — market=<M>/source=<원천 계열>/period=<기간>",
                ));
            };
            domain_lake::events_partition(market_id, source_id, event_kind, date_iso)
                .map_err(arg_err)?
        }
        domain_canonical::CORPORATE_ACTIONS_DATASET => {
            let market_id = market_id.ok_or_else(|| {
                PyValueError::new_err("corporate_actions 파티션에는 market 이 필요하다")
            })?;
            domain_lake::corporate_actions_partition(market_id, date_iso).map_err(arg_err)?
        }
        domain_canonical::RELATIONS_DATASET => {
            return Err(PyValueError::new_err(
                "relations 파티션은 시장·날짜가 아니라 source·period 다 — relations_partition 을 쓴다",
            ));
        }
        domain_canonical::DAILY_VALUES_DATASET => {
            let market_id = market_id.ok_or_else(|| {
                PyValueError::new_err("daily_values 파티션에는 market 이 필요하다")
            })?;
            domain_lake::daily_values_partition(market_id, date_iso).map_err(arg_err)?
        }
        domain_canonical::REGULAR_SESSION_VALUES_DATASET => {
            let market_id = market_id.ok_or_else(|| {
                PyValueError::new_err("regular_session_values 파티션에는 market 이 필요하다")
            })?;
            domain_lake::regular_session_values_partition(market_id, date_iso).map_err(arg_err)?
        }
        domain_canonical::INVESTOR_FLOWS_DATASET => {
            let market_id = market_id.ok_or_else(|| {
                PyValueError::new_err("investor_flows 파티션에는 market 이 필요하다")
            })?;
            domain_lake::investor_flows_partition(market_id, date_iso).map_err(arg_err)?
        }
        domain_canonical::BREAK_VERDICTS_DATASET => {
            let market_id = market_id.ok_or_else(|| {
                PyValueError::new_err("break_verdicts 파티션에는 market 이 필요하다")
            })?;
            domain_lake::break_verdicts_partition(market_id, date_iso).map_err(arg_err)?
        }
        domain_canonical::VOLUME_PROFILES_DATASET => {
            let market_id = market_id.ok_or_else(|| {
                PyValueError::new_err("volume_profiles 파티션에는 market 이 필요하다")
            })?;
            domain_lake::volume_profiles_partition(market_id, date_iso).map_err(arg_err)?
        }
        domain_canonical::SESSION_DELTAS_DATASET => {
            let market_id = market_id.ok_or_else(|| {
                PyValueError::new_err("session_deltas 파티션에는 market 이 필요하다")
            })?;
            let instrument_id = instrument_id.ok_or_else(|| {
                PyValueError::new_err(
                    "session_deltas 파티션에는 instrument_id(티커)가 필요하다 — 버킷이 티커로 정해진다",
                )
            })?;
            domain_lake::session_deltas_partition(market_id, date_iso, instrument_id)
                .map_err(arg_err)?
        }
        domain_canonical::OPTIONS_CHAIN_DATASET => {
            let (Some(market_id), Some(underlying), Some(source_id)) =
                (market_id, underlying, source_id)
            else {
                return Err(PyValueError::new_err(
                    "options_chain 파티션에는 market·underlying·source_id 가 모두 필요하다",
                ));
            };
            domain_lake::options_chain_partition(market_id, underlying, source_id, date_iso)
                .map_err(arg_err)?
        }
        domain_canonical::SEC_FETCH_RECEIPTS_DATASET => {
            let market_id = market_id.ok_or_else(|| {
                PyValueError::new_err("sec_fetch_receipts 파티션에는 market 이 필요하다")
            })?;
            domain_lake::sec_fetch_receipts_partition(market_id, date_iso).map_err(arg_err)?
        }
        domain_canonical::DART_LIST_RECEIPTS_DATASET => {
            // A DART list is KR's: a market other than KR is the caller's mistake.
            if market_id.is_some_and(|market| market != MarketId::Kr) {
                return Err(PyValueError::new_err(
                    "dart_list_receipts 파티션은 KR 만 있다",
                ));
            }
            domain_lake::dart_list_receipts_partition(date_iso).map_err(arg_err)?
        }
        other => {
            canonical_binding(other)?;
            // A canonical dataset without its arm here: an error, never a panic in the
            // interpreter (tests/unit/test_canonical_partition_every_dataset.py walks them all).
            return Err(PyValueError::new_err(format!(
                "{other} 는 canonical dataset 인데 canonical_partition 에 파티션 규칙이 없다"
            )));
        }
    };
    layout::from_domain_partition(dataset, &domain_path).map_err(lake_err)
}

/// 정규화된 canonical source 행을 한 파티션의 다음 generation 으로 커밋한다 (S8 E-5c).
///
/// `dataset` = `fundamentals` · `events` · `corporate_actions` · `relations` ·
/// `daily_values`(티커 키 — `stock_domain::canonical::DAILY_VALUES_DATASET`). 행 dict 의 키 집합은 그
/// dataset 의 Arrow 스키마 열과 **정확히** 같아야 하고, 값 표기는 열 타입이 정한다:
/// `Date32` 열은 `YYYY-MM-DD` 문자열, `payload_sha256` 은 64 자 hex, 정수 열은 Python `int`
/// (`bool` 거부), 없는 값은 `None` 명시.
///
/// 열 규칙(PIT 3시각·midnight 위장·revision 계보·factor 계층·정확 유리수)은
/// `stock_domain::canonical` 이 소유하고 위반은 위치를 담은 `ValueError` 다. CAS·원자성·멱등
/// 재시도는 bars 와 같은 `stock_lake` 경로이므로 `RuntimeError` 로 올라온다.
#[pyfunction]
#[pyo3(signature = (
    root,
    dataset,
    partition,
    rows,
    *,
    writer_id,
    source_revisions,
    expected_prev,
))]
// 인자 8개 = Python 쪽 키워드 인자 계약이다(`lake_commit_bars` 와 같은 이유). 구조체로 묶으면
// Python 호출자가 dict 를 만들어야 하고, 그 dict 가 다시 검증 대상이 된다.
#[allow(clippy::too_many_arguments)]
fn lake_commit_rows(
    py: Python<'_>,
    root: &str,
    dataset: &str,
    partition: &str,
    rows: &Bound<'_, PyAny>,
    writer_id: &str,
    source_revisions: Vec<String>,
    expected_prev: u64,
) -> PyResult<Py<PyDict>> {
    let (schema_version, key_column) = canonical_binding(dataset)?;
    commit_rows(
        py,
        RowsCommit {
            root,
            dataset,
            schema_version,
            key_columns: &[key_column],
            partition,
            writer_id,
            source_revisions: &source_revisions,
            expected_prev,
            validate_before_collapse: false,
            append_only: false,
        },
        rows,
    )
}

/// 행 dict 커밋 한 건의 대상 — `lake_commit_rows` 와 `lake_commit_features` 가 같은 경로를 쓴다.
pub(crate) struct RowsCommit<'a> {
    pub(crate) root: &'a str,
    pub(crate) dataset: &'a str,
    pub(crate) schema_version: &'static str,
    pub(crate) key_columns: &'a [&'a str],
    pub(crate) partition: &'a str,
    pub(crate) writer_id: &'a str,
    pub(crate) source_revisions: &'a [String],
    pub(crate) expected_prev: u64,
    /// features: 행 규칙이 완전 동일 행을 허용하므로 접기 **전** 목록을 검증한다 — 거부 메시지의
    /// `rows[i]` 가 호출자가 보낸 위치와 같다. canonical 은 "한 사실에 두 행" 규칙이 있어 접은 뒤.
    pub(crate) validate_before_collapse: bool,
    /// features: 다음 generation 이 커밋된 행을 모두 그대로 담는지 확인한다(추가만 허용).
    pub(crate) append_only: bool,
}

/// 행 dict → 계약 스키마 batch → (행 규칙) → 같은 행 접기 → (행 규칙) → (추가만 허용) → CAS 커밋.
fn commit_rows(
    py: Python<'_>,
    target: RowsCommit<'_>,
    rows: &Bound<'_, PyAny>,
) -> PyResult<Py<PyDict>> {
    let contract =
        lake_schema::expected_schema(target.dataset, target.schema_version).map_err(lake_err)?;
    let batch = rows_to_batch(&contract, rows)?;
    commit_batch(py, target, batch, None)
}

/// [`commit_rows`] after the rows are a batch. `committed` = the generation the batch was merged
/// onto, when the caller holds it (the append-only check then reads it from there instead of
/// reading the partition again; the CAS on `expected_prev` still refuses a generation that moved).
pub(crate) fn commit_batch(
    py: Python<'_>,
    target: RowsCommit<'_>,
    batch: RecordBatch,
    committed: Option<&[RecordBatch]>,
) -> PyResult<Py<PyDict>> {
    if target.validate_before_collapse {
        validate_rows_arg(
            target.dataset,
            target.partition,
            std::slice::from_ref(&batch),
        )?;
    }
    // 커밋이 실제로 쓸 행으로 접는다 — ack 유실 재전송이 보낸 완전 동일 행은 같은 사실의
    // 재진술이고, canonical 은 접기 전 목록을 검증하면 그 재전송이 "한 사실에 두 행"으로 거부된다.
    // events 는 같은 사건의 재전달(IN-0053 식별자·revision·payload 같음, event_id·수신 시각만 다름)도
    // 첫 수신 하나로 접힌다. 접은 기록은 커밋 요약의 `collapsed` 로 남긴다(IN-0053 증거).
    let (batches, collapsed) =
        stock_lake::commit::collapse_rows(target.dataset, &[batch]).map_err(lake_err)?;
    if !target.validate_before_collapse {
        validate_rows_arg(target.dataset, target.partition, &batches)?;
    }
    if target.append_only {
        match committed {
            Some(held) => stock_domain::feature_rows::validate_features_append(held, &batches)
                .map_err(arg_err)?,
            None => refuse_dropped_rows(py, &target, &batches)?,
        }
    }

    let request = CommitRequest {
        root: Path::new(target.root),
        dataset: target.dataset,
        partition: target.partition,
        batches: &batches,
        schema_version: target.schema_version,
        key_columns: target.key_columns,
        expected_prev: target.expected_prev,
        writer_id: target.writer_id,
        source_revisions: target.source_revisions,
        heartbeat_rows: None,
    };
    let manifest = py
        .detach(|| stock_lake::commit_partition(&request))
        .map_err(lake_err)?;
    let summary = manifest_summary(py, &manifest)?;
    let report = PyDict::new(py);
    report.set_item("identical_rows", collapsed.identical_rows)?;
    let events = PyList::empty(py);
    for duplicate in &collapsed.duplicate_events {
        let entry = PyDict::new(py);
        entry.set_item("kept_event_id", &duplicate.kept_event_id)?;
        entry.set_item("dropped_event_id", &duplicate.dropped_event_id)?;
        events.append(entry)?;
    }
    report.set_item("duplicate_events", events)?;
    summary.bind(py).set_item("collapsed", report)?;
    Ok(summary)
}

/// canonical source 행을 **쓰지 않고** 커밋과 같은 규칙으로 검증한다 — 접기(collapse) 뒤의 행에
/// `stock_lake::schema::validate_rows`(dataset 별 행 규칙·파티션 대조). job 의 dry-run 이 실제 커밋이
/// 거부할 행을 통과로 보고하지 않게(2026-10-11: `id_resolved_at = LANE` 이 dry-run 은 녹색, 커밋은 거부).
/// 반환 = 접힌 뒤 행 수. 거부는 `ValueError`.
#[pyfunction]
fn lake_validate_rows(dataset: &str, partition: &str, rows: &Bound<'_, PyAny>) -> PyResult<usize> {
    let (schema_version, _) = canonical_binding(dataset)?;
    let contract = lake_schema::expected_schema(dataset, schema_version).map_err(lake_err)?;
    let batch = rows_to_batch(&contract, rows)?;
    let (batches, _) = stock_lake::commit::collapse_rows(dataset, &[batch]).map_err(lake_err)?;
    validate_rows_arg(dataset, partition, &batches)?;
    Ok(batches.iter().map(RecordBatch::num_rows).sum())
}

/// 커밋된 generation 의 canonical source 행을 읽는다 (S8 E-5c).
///
/// 반환 = `{"generation", "rows", "quarantined", "source_revisions"}` — `lake_read_bars` 와
/// 같은 모양이고, `rows` 의 표기도 `lake_commit_rows` 입력과 같다(날짜 = ISO 문자열, 다이제스트
/// = hex). 신뢰할 수 없는 파일은 건너뛰지 않고 `quarantined` 로 올라온다.
#[pyfunction]
#[pyo3(signature = (root, dataset, partition, *, verify="sha256"))]
fn lake_read_rows(
    py: Python<'_>,
    root: &str,
    dataset: &str,
    partition: &str,
    verify: &str,
) -> PyResult<Py<PyDict>> {
    canonical_binding(dataset)?;
    read_rows(py, root, dataset, partition, verify)
}

/// 커밋된 파티션의 현재 세대 파일들 — 각 파일을 lake 리더와 같이 검증(sha256 · 계약 스키마 · footer 행 수 대 manifest)하고
/// 행은 풀지 않는다(G2-T4 3: Python 빌더가 `gen-<N>` 을 pyarrow 로 직접 열어 manifest · sha256 · 격리 검사를 건너뛰던 것을
/// 막는다 — 빌더는 여기서 받은 파일만 연다). 반환 = 커밋된 것이 없으면 `None`, 아니면 `{"generation", "files": [절대
/// 경로, manifest 순서], "rows"}`. 검증되지 않은 파일이 하나라도 있으면 `RuntimeError`(반쪽 읽기 없음).
#[pyfunction]
#[pyo3(signature = (root, dataset, partition))]
fn lake_verified_files(
    py: Python<'_>,
    root: &str,
    dataset: &str,
    partition: &str,
) -> PyResult<Option<Py<PyDict>>> {
    let root_path = Path::new(root);
    let outcome =
        py.detach(|| stock_lake::verified_files(root_path, dataset, partition, Verify::Sha256));
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(stock_lake::LakeError::NotCommitted { .. }) => return Ok(None),
        Err(err) => return Err(lake_err(err)),
    };
    if !outcome.quarantined.is_empty() {
        let first = &outcome.quarantined[0];
        return Err(PyRuntimeError::new_err(format!(
            "{dataset}/{partition}: 검증되지 않은 파일 {}개 — 예: {} ({}) · 읽지 않음",
            outcome.quarantined.len(),
            first.path,
            first.reason
        )));
    }
    let out = PyDict::new(py);
    out.set_item("generation", outcome.generation)?;
    out.set_item(
        "files",
        outcome
            .files
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>(),
    )?;
    out.set_item("rows", outcome.rows)?;
    Ok(Some(out.unbind()))
}

/// 커밋된 canonical 파티션 행의 `columns` 값 묶음 집합 — 행을 dict 로 만들지 않는 "이미 있는 키" 읽기
/// (리드 46 2026-10-13 메모리 인벤토리 #8c, `backfill_kr_values.held_values`). 반환 = 커밋된 것이 없으면
/// `None`, 아니면 `{(값, …)}`(문자열 튜플의 `set`). 각 열은 Arrow cast 로 문자열이 된다 — `Date32` =
/// `YYYY-MM-DD`(`lake_read_rows` 의 표기), 정수 = 십진. `only = (열, 값)` 이면 그 열(같은 cast)이 값과 같은
/// 행만. 격리된 파일이 있으면 `RuntimeError`, 키 칸의 null 도 `RuntimeError` 다(키 열은 비-nullable —
/// `str(None)` 을 키로 만들지 않는다).
#[pyfunction]
#[pyo3(signature = (root, dataset, partition, columns, *, only=None))]
fn lake_rows_key_set<'py>(
    py: Python<'py>,
    root: &str,
    dataset: &str,
    partition: &str,
    columns: Vec<String>,
    only: Option<(String, String)>,
) -> PyResult<Option<Bound<'py, PySet>>> {
    canonical_binding(dataset)?;
    let root_path = Path::new(root);
    let dir = layout::partition_dir(root_path, dataset, partition).map_err(lake_arg_err)?;
    let Some(generation) = py.detach(|| layout::read_current(&dir)).map_err(lake_err)? else {
        return Ok(None);
    };
    let outcome = py
        .detach(|| {
            stock_lake::reader::read_generation(
                root_path,
                dataset,
                partition,
                generation,
                Verify::Sha256,
            )
        })
        .map_err(lake_err)?;
    if !outcome.quarantined.is_empty() {
        return Err(PyRuntimeError::new_err(format!(
            "{dataset}/{partition}: 격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다"
        )));
    }
    let mut keys: std::collections::HashSet<Vec<String>> = std::collections::HashSet::new();
    for batch in &outcome.batches {
        let text = |name: &str| -> PyResult<StringArray> {
            let column = batch
                .column_by_name(name)
                .ok_or_else(|| PyValueError::new_err(format!("{dataset} 에 {name} 열이 없다")))?;
            let cast = arrow::compute::cast(column, &DataType::Utf8)
                .map_err(|err| PyRuntimeError::new_err(format!("{name}: {err}")))?;
            cast.as_any()
                .downcast_ref::<StringArray>()
                .cloned()
                .ok_or_else(|| PyRuntimeError::new_err(format!("{name} 이 문자열로 바뀌지 않았다")))
        };
        let picked = columns
            .iter()
            .map(|name| text(name))
            .collect::<PyResult<Vec<_>>>()?;
        let filter = match &only {
            None => None,
            Some((name, value)) => Some((text(name)?, value.as_str())),
        };
        for i in 0..batch.num_rows() {
            if let Some((array, value)) = &filter
                && (array.is_null(i) || array.value(i) != *value)
            {
                continue;
            }
            let mut key = Vec::with_capacity(picked.len());
            for (array, name) in picked.iter().zip(&columns) {
                if array.is_null(i) {
                    return Err(PyRuntimeError::new_err(format!(
                        "{dataset}/{partition}: {name}[{i}] 가 null 이다 — 키 열이 아니다"
                    )));
                }
                key.push(array.value(i).to_string());
            }
            keys.insert(key);
        }
    }
    let out = PySet::empty(py)?;
    for key in keys {
        out.add(PyTuple::new(py, key)?)?;
    }
    Ok(Some(out))
}

/// `investor_flows` 의 시점 읽기(`stock_lake::investor_flows::read_window`, DAT-29 ②) — 요청한 종목·세션 창.
///
/// `sessions` = `YYYY-MM-DD` 오름차순, `tickers` = `None` 이면 읽은 파티션의 모든 종목, `mode` = `"LIVE"`(적재 + 15분부터) ·
/// `"RESEARCH"`(`BACKFILL` 행을 세션 정산 시각에 놓는다 — 결과에 `backfill_placed`). 돌려주는 dict:
/// `sessions` · `covered`(세션마다 덮였는가 — 100종목 이상 행) · `complete_through` · `partitions`([(이름, generation)]) ·
/// `backfill_placed` · `cells` = {종목: [세션마다 `None`(덮이지 않음 = 모름) | `"NO_TRADE"`(덮였고 행 없음 = 거래 없음) |
/// {`flow_id`, `revision`, `acquisition`, `knowable_ns`, `backfill_placed`, `groups`: {군: {`buy_qty`, `sell_qty`,
/// `net_qty`, `buy_value`, `sell_value`, `net_value`}}}]}. 금액 = 원(KRW), 수량 = 원 단위 주. 빈 원천 칸 = `None`.
/// `groups` = 넘길 군 이름 목록(기본 = 15군).
#[pyfunction]
#[pyo3(signature = (root, sessions, cutoff_ns, *, tickers=None, mode="LIVE", groups=None))]
fn investor_flows_window(
    py: Python<'_>,
    root: &str,
    sessions: Vec<String>,
    cutoff_ns: i64,
    tickers: Option<Vec<String>>,
    mode: &str,
    groups: Option<Vec<String>>,
) -> PyResult<Py<PyDict>> {
    use stock_domain::canonical::INVESTOR_FLOW_GROUPS;
    use stock_lake::investor_flows::{FlowCell, FlowReadMode, read_window};
    // 넘길 군(기본 = 15군 전부) — 수천 종목 × 수십 세션을 읽는 소비자는 쓰는 군만 받는다.
    let picked: Vec<(usize, &str)> = match &groups {
        None => INVESTOR_FLOW_GROUPS.iter().copied().enumerate().collect(),
        Some(names) => names
            .iter()
            .map(|n| {
                INVESTOR_FLOW_GROUPS
                    .iter()
                    .position(|g| g == n)
                    .map(|i| (i, INVESTOR_FLOW_GROUPS[i]))
                    .ok_or_else(|| {
                        PyValueError::new_err(format!("군 {n:?} 는 investor_flows 의 군이 아니다"))
                    })
            })
            .collect::<PyResult<_>>()?,
    };
    let mode = match mode {
        "LIVE" => FlowReadMode::Live,
        "RESEARCH" => FlowReadMode::Research,
        other => {
            return Err(PyValueError::new_err(format!(
                "mode {other:?} 는 LIVE 또는 RESEARCH 다"
            )));
        }
    };
    let days = sessions
        .iter()
        .map(|s| {
            chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .map_err(|_| PyValueError::new_err(format!("세션 {s:?} 는 YYYY-MM-DD 가 아니다")))
        })
        .collect::<PyResult<Vec<_>>>()?;
    let root = Path::new(root);
    let names: Option<Vec<&str>> = tickers
        .as_ref()
        .map(|t| t.iter().map(String::as_str).collect());
    let window = py
        .detach(|| read_window(root, names.as_deref(), &days, cutoff_ns, mode))
        .map_err(PyRuntimeError::new_err)?;
    let out = PyDict::new(py);
    out.set_item("sessions", &sessions)?;
    out.set_item("covered", &window.covered)?;
    out.set_item(
        "complete_through",
        window
            .complete_through()
            .map(|d| d.format("%Y-%m-%d").to_string()),
    )?;
    out.set_item("partitions", &window.partitions)?;
    out.set_item("backfill_placed", window.backfill_placed)?;
    let cells = PyDict::new(py);
    for (ticker, row) in &window.cells {
        let list = pyo3::types::PyList::empty(py);
        for cell in row {
            match cell {
                FlowCell::Unknown => list.append(py.None())?,
                FlowCell::NoTrade => list.append("NO_TRADE")?,
                FlowCell::Flow(flow) => {
                    let item = PyDict::new(py);
                    item.set_item("flow_id", &flow.flow_id)?;
                    item.set_item("revision", flow.revision)?;
                    item.set_item("acquisition", &flow.acquisition)?;
                    item.set_item("knowable_ns", flow.knowable_ns)?;
                    item.set_item("backfill_placed", flow.backfill_placed)?;
                    let groups = PyDict::new(py);
                    for (i, name) in &picked {
                        let g = &flow.groups[*i];
                        let gd = PyDict::new(py);
                        gd.set_item("buy_qty", g.buy_qty)?;
                        gd.set_item("sell_qty", g.sell_qty)?;
                        gd.set_item("net_qty", g.net_qty())?;
                        gd.set_item("buy_value", g.buy_value)?;
                        gd.set_item("sell_value", g.sell_value)?;
                        gd.set_item("net_value", g.net_value)?;
                        groups.set_item(*name, gd)?;
                    }
                    item.set_item("groups", groups)?;
                    list.append(item)?;
                }
            }
        }
        cells.set_item(ticker, list)?;
    }
    out.set_item("cells", cells)?;
    Ok(out.unbind())
}

/// 커밋된 generation 의 행을 커밋 입력과 같은 표기로 읽는다(두 read 바인딩 공통).
fn read_rows(
    py: Python<'_>,
    root: &str,
    dataset: &str,
    partition: &str,
    verify: &str,
) -> PyResult<Py<PyDict>> {
    let verify = verify_of(verify)?;
    let root = Path::new(root);
    let (outcome, revisions) = py
        .detach(|| {
            let outcome = stock_lake::read_partition(root, dataset, partition, verify)?;
            let manifest =
                stock_lake::reader::read_manifest_at(root, dataset, partition, outcome.generation)?;
            let revisions = manifest.source_revisions().to_vec();
            Ok::<_, LakeError>((outcome, revisions))
        })
        .map_err(lake_err)?;

    let rows = PyList::empty(py);
    for batch in &outcome.batches {
        batch_to_rows(py, batch, &rows)?;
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
    out.set_item("source_revisions", revisions)?;
    Ok(out.unbind())
}

// ── features (plan/DAT.md DAT-22) ──────────────────────────────────────────

/// `features.v1` 파티션 안 유일 키 — 한 순간·한 feature·한 의미 판본의 값은 하나다. 한 커밋 안의
/// 같은 키 다른 값은 행 규칙이 위치를 담아 거부하고(`ValueError`), 커밋 사이는 추가만 허용한다
/// (`refuse_dropped_rows`). 같은 순간의 정정(잠정 → 확정)은 `features.v1` 로 표현하지 못한다 — 첫
/// 수신이 남는다. `feature_version` 은 feature 의 의미 판본이지 데이터 정정 판본이 아니다.
const FEATURES_KEY_COLUMNS: [&str; 4] = ["instrument_id", "ts_ns", "feature_id", "feature_version"];

/// 다음 generation(`batches`)이 지금 커밋된 행을 모두 그대로 담는지 확인한다. generation 은
/// 파티션 스냅샷이라, 병합을 잊은 writer 의 커밋은 이력을 지우고(유예 뒤 gc 가 영구화) 첫 수신을
/// 덮어쓴다. 커밋이 없으면 확인할 것이 없고, 격리된 파일이 있으면 확인할 수 없으므로 거부한다.
/// CAS 는 lake 가 따로 본다 — 여기서 읽은 generation 과 `expected_prev` 가 다르면 커밋이 거부되거나
/// (ack 유실 재전송이면) 같은 generation 을 돌려받는다.
fn refuse_dropped_rows(
    py: Python<'_>,
    target: &RowsCommit<'_>,
    batches: &[RecordBatch],
) -> PyResult<()> {
    let root = Path::new(target.root);
    let current = py.detach(|| {
        stock_lake::read_partition(root, target.dataset, target.partition, Verify::Sha256)
    });
    let outcome = match current {
        Ok(outcome) => outcome,
        Err(LakeError::NotCommitted { .. }) => return Ok(()),
        Err(err) => return Err(lake_err(err)),
    };
    if !outcome.quarantined.is_empty() {
        return Err(PyRuntimeError::new_err(format!(
            "{} {} generation {} 에 격리된 파일이 있어 추가만 허용 규칙을 확인할 수 없다",
            target.dataset, target.partition, outcome.generation
        )));
    }
    stock_domain::feature_rows::validate_features_append(&outcome.batches, batches).map_err(arg_err)
}

/// 시장 범위 feature 파티션(dataset 아래 상대 경로) — `ts_ns` 의 UTC 달
/// (`market=KR/scope=MARKET/period=2026-09`). 절삭은 Rust 가 한다(`stock_domain::lake`).
/// `ts_ns` 는 정수만(`bool` 은 `int` 의 하위형이라 따로 거부한다).
#[pyfunction]
#[pyo3(signature = (market, ts_ns))]
fn market_features_partition(market: &str, ts_ns: &Bound<'_, PyAny>) -> PyResult<String> {
    if ts_ns.is_instance_of::<PyBool>() || !ts_ns.is_instance_of::<PyInt>() {
        return Err(PyValueError::new_err(format!(
            "ts_ns 는 정수 ns 여야 한다: {}",
            type_name(ts_ns)
        )));
    }
    let ts_ns: i64 = ts_ns
        .extract()
        .map_err(|_| PyValueError::new_err("ts_ns 가 i64 범위 밖이다"))?;
    let market_id = MarketId::from_code(market).map_err(arg_err)?;
    let domain_path = domain_lake::market_features_partition(market_id, ts_ns).map_err(arg_err)?;
    layout::from_domain_partition(domain_lake::FEATURES_DATASET, &domain_path).map_err(lake_err)
}

/// `relations.v1` 파티션(dataset 아래 상대 경로) — `source=<source_id>/period=<period 의 해>`
/// (DAT-24). `period` = 그 간선의 원천 기간(`YYYY`·`YYYY-MM`·`YYYY-MM-DD`), 절삭은 Rust 가 한다.
#[pyfunction]
#[pyo3(signature = (source_id, period))]
fn relations_partition(source_id: &str, period: &str) -> PyResult<String> {
    let domain_path = domain_lake::relations_partition(source_id, period).map_err(arg_err)?;
    layout::from_domain_partition(domain_canonical::RELATIONS_DATASET, &domain_path)
        .map_err(lake_err)
}

/// 종목 범위 feature 파티션(dataset 아래 상대 경로) — 한 묶음(set)·`ts_ns` 의 UTC 달
/// (`market=KR/scope=INSTRUMENT/set=kr_est/period=2026-10`, DAT-24). 행의 `feature_id` 는
/// `<set>__<이름>` 이어야 그 파티션에 커밋된다(`stock_domain::feature_rows::validate_features_partition`).
#[pyfunction]
#[pyo3(signature = (market, set, ts_ns))]
fn instrument_features_partition(
    market: &str,
    set: &str,
    ts_ns: &Bound<'_, PyAny>,
) -> PyResult<String> {
    if ts_ns.is_instance_of::<PyBool>() || !ts_ns.is_instance_of::<PyInt>() {
        return Err(PyValueError::new_err(format!(
            "ts_ns 는 정수 ns 여야 한다: {}",
            type_name(ts_ns)
        )));
    }
    let ts_ns: i64 = ts_ns
        .extract()
        .map_err(|_| PyValueError::new_err("ts_ns 가 i64 범위 밖이다"))?;
    let market_id = MarketId::from_code(market).map_err(arg_err)?;
    let domain_path =
        domain_lake::instrument_features_partition(market_id, set, ts_ns).map_err(arg_err)?;
    layout::from_domain_partition(domain_lake::FEATURES_DATASET, &domain_path).map_err(lake_err)
}

/// 시장 범위 feature 행을 한 파티션의 다음 generation 으로 커밋한다(DAT-22 수집 job).
///
/// 행 dict 의 키 = `features.v1` 12열 정확히(없는 값은 `None` 명시). 값 규칙 — kind 별 값 열,
/// 쓰기 쪽 품질(값 있음 HEALTHY·DEGRADED / 없음 MISSING·UNSUPPORTED), 시각(2000~2100 ns,
/// `available_at_ns >= ts_ns`), 한 커밋 안 같은 키 다른 값 금지, id 의 시장 = 파티션 시장, `ts_ns` 의
/// UTC 달 = 파티션 달 — 은 `stock_domain::feature_rows` 가 소유하고 위반은 위치(호출자가 보낸
/// 순서)를 담은 `ValueError` 다.
///
/// **한 커밋 = 파티션(한 달) 전체 스냅샷**이다. 호출자는 지금 generation 을 읽어 병합한 뒤(첫 수신이
/// 남는다) 커밋하고, 커밋된 행을 빠뜨리거나 바꾼 커밋은 여기서 `ValueError` 로 거부된다(추가만
/// 허용). CAS·원자성·멱등 재시도는 `lake_commit_rows` 와 같다.
#[pyfunction]
#[pyo3(signature = (root, partition, rows, *, writer_id, source_revisions, expected_prev))]
fn lake_commit_features(
    py: Python<'_>,
    root: &str,
    partition: &str,
    rows: &Bound<'_, PyAny>,
    writer_id: &str,
    source_revisions: Vec<String>,
    expected_prev: u64,
) -> PyResult<Py<PyDict>> {
    commit_rows(
        py,
        RowsCommit {
            root,
            dataset: domain_lake::FEATURES_DATASET,
            schema_version: lake_schema::FEATURES_V1,
            key_columns: &FEATURES_KEY_COLUMNS,
            partition,
            writer_id,
            source_revisions: &source_revisions,
            expected_prev,
            validate_before_collapse: true,
            append_only: true,
        },
        rows,
    )
}

/// `features.v1` 한 파티션의 읽기 → 병합 → 커밋을 Rust 에서 한 번에(리드 46 2026-10-13 메모리 인벤토리 #3).
///
/// 커밋된 세대는 Arrow 로 읽고(`stock_domain::feature_rows::feature_rows` 가 배열에서 빌려 온 행),
/// 새 행만 파이썬에서 온다. 병합 규칙은 `stock_data::rows_merge::features::merge_features`(첫 수신 유지 —
/// 같은 값 재관측, 다른 값 충돌 줄, 커밋된 행은 그대로)이고, 다음 세대는 커밋된 batch 와 새 행 batch 에서
/// `interleave` 로 만든다(행이 파이썬 dict 로 돌아오지 않는다). 순서: 병합 순서 `(feature_id, ts_ns)`, 또는
/// `instrument_first` 면 그 위에 `(instrument_id, feature_id, ts_ns)` 안정 정렬(종목 범위 파티션의 row-group
/// 통계용 — `ingest_symbol_features`·`_open_commit` 이 하던 정렬). 계보 = `revisions` ∪ 커밋된 세대의 계보.
///
/// 반환 `{"partition_rows", "added", "reobserved", "conflicts", "commit"}` — `added` = 들어간 새 행(호출자의
/// 객체 그대로), `commit` = `lake_commit_features` 와 같은 요약, 새 행이 없거나 `write=False` 면 `None`.
/// `write=False` 도 새 행이 있으면 다음 세대를 커밋과 같은 규칙으로 검증한다(dry run 이 커밋이 거부할 것을
/// 녹색으로 보고하지 않게). 격리된 파일이 있으면 `RuntimeError`.
#[pyfunction]
#[pyo3(signature = (root, partition, rows, revisions, *, writer_id, instrument_first, write=true))]
#[allow(clippy::too_many_arguments)]
fn features_snapshot_commit(
    py: Python<'_>,
    root: &str,
    partition: &str,
    rows: &Bound<'_, PyAny>,
    revisions: Vec<String>,
    writer_id: &str,
    instrument_first: bool,
    write: bool,
) -> PyResult<Py<PyDict>> {
    use stock_data::rows_merge::features::{FeatureSlot, merge_features};
    let dataset = domain_lake::FEATURES_DATASET;
    let contract = Arc::new(
        lake_schema::expected_schema(dataset, lake_schema::FEATURES_V1).map_err(lake_err)?,
    );
    let incoming = rows_to_batch(&contract, rows)?;
    let objects: Vec<Bound<'_, PyAny>> = rows.try_iter()?.collect::<PyResult<_>>()?;
    let root_path = Path::new(root);
    let dir = layout::partition_dir(root_path, dataset, partition).map_err(lake_arg_err)?;
    let current = py.detach(|| layout::read_current(&dir)).map_err(lake_err)?;
    let (committed, committed_revisions, expected_prev) = match current {
        None => (Vec::new(), Vec::new(), 0),
        Some(generation) => {
            let (outcome, held) = py
                .detach(|| {
                    let outcome = stock_lake::reader::read_generation(
                        root_path,
                        dataset,
                        partition,
                        generation,
                        Verify::Sha256,
                    )?;
                    let manifest = stock_lake::reader::read_manifest_at(
                        root_path, dataset, partition, generation,
                    )?;
                    Ok::<_, LakeError>((outcome, manifest.source_revisions().to_vec()))
                })
                .map_err(lake_err)?;
            if !outcome.quarantined.is_empty() {
                return Err(PyRuntimeError::new_err(format!(
                    "{partition}: 격리된 파일이 있다(generation {generation}) — 병합할 수 없다"
                )));
            }
            // One schema for the interleave: the contract's (a file's own schema may carry metadata).
            let batches = outcome
                .batches
                .iter()
                .map(|batch| RecordBatch::try_new(contract.clone(), batch.columns().to_vec()))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
            (batches, held, generation)
        }
    };
    let held_rows = stock_domain::feature_rows::feature_rows(&committed).map_err(|err| {
        PyRuntimeError::new_err(format!("{partition}: 커밋된 행을 읽지 못했다: {err}"))
    })?;
    let new_rows = stock_domain::feature_rows::feature_rows(std::slice::from_ref(&incoming))
        .map_err(arg_err)?;
    let merged = merge_features(&held_rows, &new_rows);
    let mut slots = merged.rows;
    if instrument_first {
        let row_of = |slot: &FeatureSlot| match *slot {
            FeatureSlot::Existing(i) => &held_rows[i],
            FeatureSlot::Incoming(i) => &new_rows[i],
        };
        // Stable: ties keep the merge order, as Python's `list.sort` did.
        slots.sort_by(|a, b| {
            let (x, y) = (row_of(a), row_of(b));
            (x.instrument_id, x.feature_id, x.ts_ns).cmp(&(y.instrument_id, y.feature_id, y.ts_ns))
        });
    }
    let out = PyDict::new(py);
    out.set_item("partition_rows", slots.len())?;
    let added = PyList::empty(py);
    for i in &merged.added {
        added.append(&objects[*i])?;
    }
    out.set_item("added", added)?;
    out.set_item("reobserved", merged.reobserved)?;
    out.set_item("conflicts", merged.conflicts.clone())?;
    out.set_item("commit", py.None())?;
    if merged.added.is_empty() {
        return Ok(out.unbind());
    }
    // The next generation from the two batches: (0, i) = committed row i, (1, i) = incoming row i.
    let base = if committed.is_empty() {
        RecordBatch::new_empty(contract.clone())
    } else {
        arrow::compute::concat_batches(&contract, &committed)
            .map_err(|err| PyRuntimeError::new_err(err.to_string()))?
    };
    let picks: Vec<(usize, usize)> = slots
        .iter()
        .map(|slot| match *slot {
            FeatureSlot::Existing(i) => (0, i),
            FeatureSlot::Incoming(i) => (1, i),
        })
        .collect();
    drop(held_rows);
    let next = arrow::compute::interleave_record_batch(&[&base, &incoming], &picks)
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
    drop(base);
    let source_revisions: Vec<String> = revisions
        .into_iter()
        .chain(committed_revisions)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    if !write {
        validate_rows_arg(dataset, partition, std::slice::from_ref(&next))?;
        stock_domain::feature_rows::validate_features_append(
            &committed,
            std::slice::from_ref(&next),
        )
        .map_err(arg_err)?;
        return Ok(out.unbind());
    }
    let target = RowsCommit {
        root,
        dataset,
        schema_version: lake_schema::FEATURES_V1,
        key_columns: &FEATURES_KEY_COLUMNS,
        partition,
        writer_id,
        source_revisions: &source_revisions,
        expected_prev,
        validate_before_collapse: true,
        append_only: true,
    };
    let summary = commit_batch(py, target, next, Some(&committed))?;
    out.set_item("commit", summary)?;
    Ok(out.unbind())
}

/// 커밋된 feature 행을 읽는다 — 반환 모양은 `lake_read_rows` 와 같다.
#[pyfunction]
#[pyo3(signature = (root, partition, *, verify="sha256"))]
fn lake_read_features(
    py: Python<'_>,
    root: &str,
    partition: &str,
    verify: &str,
) -> PyResult<Py<PyDict>> {
    read_rows(py, root, domain_lake::FEATURES_DATASET, partition, verify)
}

/// lake 함수를 `stockcore` 모듈에 등록한다.
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(lake_commit_bars, m)?)?;
    m.add_function(wrap_pyfunction!(lake_read_bars, m)?)?;
    m.add_function(wrap_pyfunction!(lake_read_bars_instrument, m)?)?;
    m.add_function(wrap_pyfunction!(lake_commit_rows, m)?)?;
    m.add_function(wrap_pyfunction!(lake_validate_rows, m)?)?;
    m.add_function(wrap_pyfunction!(lake_read_rows, m)?)?;
    m.add_function(wrap_pyfunction!(lake_rows_key_set, m)?)?;
    m.add_function(wrap_pyfunction!(lake_verified_files, m)?)?;
    m.add_function(wrap_pyfunction!(investor_flows_window, m)?)?;
    m.add_function(wrap_pyfunction!(canonical_partition, m)?)?;
    m.add_function(wrap_pyfunction!(market_features_partition, m)?)?;
    m.add_function(wrap_pyfunction!(instrument_features_partition, m)?)?;
    m.add_function(wrap_pyfunction!(relations_partition, m)?)?;
    m.add_function(wrap_pyfunction!(lake_commit_features, m)?)?;
    m.add_function(wrap_pyfunction!(lake_read_features, m)?)?;
    m.add_function(wrap_pyfunction!(features_snapshot_commit, m)?)?;
    m.add_function(wrap_pyfunction!(lake_current_generation, m)?)?;
    m.add_function(wrap_pyfunction!(lake_generation_lineage, m)?)?;
    m.add_function(wrap_pyfunction!(lake_recover, m)?)?;
    m.add_function(wrap_pyfunction!(lake_gc, m)?)?;
    m.add_function(wrap_pyfunction!(lake_pins, m)?)?;
    m.add_function(wrap_pyfunction!(lake_gc_from_authority, m)?)?;
    m.add_function(wrap_pyfunction!(record_trial, m)?)?;
    m.add_function(wrap_pyfunction!(record_capsule, m)?)?;
    m.add_function(wrap_pyfunction!(symbol_resolve, m)?)?;
    m.add_function(wrap_pyfunction!(symbol_issuer_instruments, m)?)?;
    m.add_function(wrap_pyfunction!(symbol_listing_states, m)?)?;
    Ok(())
}
