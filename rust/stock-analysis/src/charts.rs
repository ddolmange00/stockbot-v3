//! Chart bar sets in the analysis lake (`chart_series.v1`, `chart_latest.v1`) and the converter
//! from the old files (`data/observe/chart_series/by_id/<bar_set_id>.json` revisions and the
//! `<M>_<S>_<interval>.json` latest pointers).
//!
//! A bar set is immutable and content-addressed by its `bar_set_id`, which analyses, candidates
//! and evaluations pin: its document is kept verbatim, appended once, never rewritten
//! (partition = a hash bucket of the id, [`SERIES_BUCKETS`]). The latest chart of an instrument
//! and interval is a pointer row (one small partition) the producer moves — or, when the new
//! series is a partial one, does not move (its downgrade guard, `ChartSeriesStore.save`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use arrow::array::{Int64Array, RecordBatch, StringArray};
use serde_json::Value;
use stock_lake::analysis_schema::{
    CHART_LATEST_DATASET, CHART_LATEST_V1, CHART_SERIES_DATASET, CHART_SERIES_V1,
    chart_latest_schema_v1, chart_series_schema_v1,
};

use crate::docstore::{self, AppendOutcome, DocRow, DocSpec, fnv1a32, mtime_ns, sha256_hex};
use crate::error::{Result, invalid};
use crate::table::{Cell, Table, column, opt_i64, opt_str};

/// Id buckets of `chart_series`. Fixed: changing it moves every row.
pub const SERIES_BUCKETS: u32 = 256;

/// `chart_series` as the append path sees it.
pub const SERIES_SPEC: DocSpec = DocSpec {
    dataset: CHART_SERIES_DATASET,
    version: CHART_SERIES_V1,
    key_columns: &["bar_set_id"],
};

/// `chart_latest` as the upsert path sees it.
pub const LATEST_SPEC: DocSpec = DocSpec {
    dataset: CHART_LATEST_DATASET,
    version: CHART_LATEST_V1,
    key_columns: &["market", "symbol", "interval"],
};

/// The one partition of `chart_latest`.
pub const LATEST_PARTITION: &str = "scope=all";

/// The old chart folder, below the data root.
pub const LEGACY_CHART_DIR: &str = "observe/chart_series";

/// Is `id` a bar set id (`bars_` + 24 hex)?
pub fn is_bar_set_id(id: &str) -> bool {
    id.len() == 29 && id.starts_with("bars_") && id[5..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Partition of a bar set: `bucket=<NNN>`.
pub fn series_partition(bar_set_id: &str) -> Result<String> {
    if !is_bar_set_id(bar_set_id) {
        return Err(invalid(format!(
            "bar_set_id {bar_set_id:?} is not bars_ + 24 hex"
        )));
    }
    let bucket = fnv1a32(bar_set_id.to_ascii_lowercase().bytes()) % SERIES_BUCKETS;
    Ok(format!("bucket={bucket:03}"))
}

/// One stored bar set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeriesRow {
    /// Content address.
    pub bar_set_id: String,
    /// Market of the instrument.
    pub market: String,
    /// Ticker.
    pub symbol: String,
    /// `1d`, `5m`, …
    pub interval: String,
    /// The set's `as_of`.
    pub as_of: Option<String>,
    /// The set's `source`.
    pub source: Option<String>,
    /// Bars in the set.
    pub bar_count: i64,
    /// The `chart_series.v1` document verbatim.
    pub document: String,
    /// Where the row came from.
    pub source_path: String,
    /// sha256 of the imported file's bytes.
    pub source_file_sha256: Option<String>,
    /// mtime of the imported file, UTC ns.
    pub source_mtime_ns: Option<i64>,
    /// When the row was written (the file's mtime for an import), UTC ns.
    pub written_at_ns: i64,
}

impl DocRow for SeriesRow {
    fn key(&self) -> String {
        self.bar_set_id.clone()
    }

    fn order(&self) -> (String, i64) {
        (self.bar_set_id.clone(), 0)
    }

    fn batch(rows: &[Self]) -> Result<RecordBatch> {
        let table = Table::new(chart_series_schema_v1());
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let mut c = table.row();
            let s = |v: &str| Cell::Str(v.to_string());
            table.set(&mut c, "bar_set_id", s(&r.bar_set_id))?;
            table.set(&mut c, "market", s(&r.market))?;
            table.set(&mut c, "symbol", s(&r.symbol))?;
            table.set(&mut c, "interval", s(&r.interval))?;
            table.set(&mut c, "as_of", Cell::opt_str(r.as_of.clone()))?;
            table.set(&mut c, "source", Cell::opt_str(r.source.clone()))?;
            table.set(&mut c, "bar_count", Cell::I64(r.bar_count))?;
            table.set(&mut c, "document", s(&r.document))?;
            table.set(&mut c, "source_path", s(&r.source_path))?;
            table.set(
                &mut c,
                "source_file_sha256",
                Cell::opt_str(r.source_file_sha256.clone()),
            )?;
            table.set(&mut c, "source_mtime_ns", Cell::opt_i64(r.source_mtime_ns))?;
            table.set(&mut c, "written_at_ns", Cell::I64(r.written_at_ns))?;
            out.push(c);
        }
        table.batch(&out)
    }

    fn rows(batch: &RecordBatch) -> Result<Vec<Self>> {
        let s = |name: &str| column::<StringArray>(batch, name);
        let (ids, markets, symbols, intervals, as_ofs, sources) = (
            s("bar_set_id")?,
            s("market")?,
            s("symbol")?,
            s("interval")?,
            s("as_of")?,
            s("source")?,
        );
        let (docs, paths, shas) = (s("document")?, s("source_path")?, s("source_file_sha256")?);
        let counts = column::<Int64Array>(batch, "bar_count")?;
        let mtimes = column::<Int64Array>(batch, "source_mtime_ns")?;
        let written = column::<Int64Array>(batch, "written_at_ns")?;
        Ok((0..batch.num_rows())
            .map(|i| SeriesRow {
                bar_set_id: ids.value(i).to_string(),
                market: markets.value(i).to_string(),
                symbol: symbols.value(i).to_string(),
                interval: intervals.value(i).to_string(),
                as_of: opt_str(as_ofs, i).map(str::to_string),
                source: opt_str(sources, i).map(str::to_string),
                bar_count: counts.value(i),
                document: docs.value(i).to_string(),
                source_path: paths.value(i).to_string(),
                source_file_sha256: opt_str(shas, i).map(str::to_string),
                source_mtime_ns: opt_i64(mtimes, i),
                written_at_ns: written.value(i),
            })
            .collect())
    }
}

/// One latest pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LatestRow {
    /// Market.
    pub market: String,
    /// Ticker.
    pub symbol: String,
    /// Interval.
    pub interval: String,
    /// The bar set it names.
    pub bar_set_id: String,
    /// That set's bar count (the downgrade guard compares it without opening the set).
    pub bar_count: i64,
    /// That set's source.
    pub source: Option<String>,
    /// That set's `as_of`.
    pub as_of: Option<String>,
    /// When the pointer was written, UTC ns.
    pub written_at_ns: i64,
}

impl LatestRow {
    /// `market|symbol|interval`.
    pub fn slot(&self) -> String {
        format!("{}|{}|{}", self.market, self.symbol, self.interval)
    }
}

impl DocRow for LatestRow {
    fn key(&self) -> String {
        self.slot()
    }

    fn digest(&self) -> Option<&str> {
        Some(&self.bar_set_id)
    }

    fn order(&self) -> (String, i64) {
        (self.slot(), 0)
    }

    fn batch(rows: &[Self]) -> Result<RecordBatch> {
        let table = Table::new(chart_latest_schema_v1());
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let mut c = table.row();
            let s = |v: &str| Cell::Str(v.to_string());
            table.set(&mut c, "market", s(&r.market))?;
            table.set(&mut c, "symbol", s(&r.symbol))?;
            table.set(&mut c, "interval", s(&r.interval))?;
            table.set(&mut c, "bar_set_id", s(&r.bar_set_id))?;
            table.set(&mut c, "bar_count", Cell::I64(r.bar_count))?;
            table.set(&mut c, "source", Cell::opt_str(r.source.clone()))?;
            table.set(&mut c, "as_of", Cell::opt_str(r.as_of.clone()))?;
            table.set(&mut c, "written_at_ns", Cell::I64(r.written_at_ns))?;
            out.push(c);
        }
        table.batch(&out)
    }

    fn rows(batch: &RecordBatch) -> Result<Vec<Self>> {
        let s = |name: &str| column::<StringArray>(batch, name);
        let (markets, symbols, intervals, ids, sources, as_ofs) = (
            s("market")?,
            s("symbol")?,
            s("interval")?,
            s("bar_set_id")?,
            s("source")?,
            s("as_of")?,
        );
        let counts = column::<Int64Array>(batch, "bar_count")?;
        let written = column::<Int64Array>(batch, "written_at_ns")?;
        Ok((0..batch.num_rows())
            .map(|i| LatestRow {
                market: markets.value(i).to_string(),
                symbol: symbols.value(i).to_string(),
                interval: intervals.value(i).to_string(),
                bar_set_id: ids.value(i).to_string(),
                bar_count: counts.value(i),
                source: opt_str(sources, i).map(str::to_string),
                as_of: opt_str(as_ofs, i).map(str::to_string),
                written_at_ns: written.value(i),
            })
            .collect())
    }
}

fn text(doc: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    doc.get(key).and_then(Value::as_str).map(str::to_string)
}

/// A row for `document` (a `chart_series.v1` JSON object), or why it is refused.
pub fn series_row(
    document: String,
    source_path: String,
    source_file_sha256: Option<String>,
    source_mtime_ns: Option<i64>,
    written_at_ns: i64,
) -> std::result::Result<SeriesRow, String> {
    let doc = match serde_json::from_str::<Value>(&document) {
        Ok(Value::Object(doc)) => doc,
        Ok(_) => return Err("최상위가 객체가 아님".into()),
        Err(e) => return Err(format!("JSON 아님 — {e}")),
    };
    if text(&doc, "schema_version").as_deref() != Some("chart_series.v1") {
        return Err("schema_version 이 chart_series.v1 이 아님".into());
    }
    let (Some(id), Some(market), Some(symbol), Some(interval)) = (
        text(&doc, "bar_set_id"),
        text(&doc, "market"),
        text(&doc, "symbol"),
        text(&doc, "interval"),
    ) else {
        return Err("bar_set_id·market·symbol·interval 없음".into());
    };
    if !is_bar_set_id(&id) || market.is_empty() || symbol.is_empty() || interval.is_empty() {
        return Err(format!(
            "신원이 비었거나 잘못됨 ({id} {market}:{symbol} {interval})"
        ));
    }
    let Some(bars) = doc.get("bars").and_then(Value::as_array) else {
        return Err("bars 가 배열이 아님".into());
    };
    Ok(SeriesRow {
        bar_count: i64::try_from(bars.len()).unwrap_or(i64::MAX),
        as_of: text(&doc, "as_of"),
        source: text(&doc, "source"),
        bar_set_id: id,
        market,
        symbol,
        interval,
        document,
        source_path,
        source_file_sha256,
        source_mtime_ns,
        written_at_ns,
    })
}

/// The pointer naming `row`.
pub fn latest_of(row: &SeriesRow, written_at_ns: i64) -> LatestRow {
    LatestRow {
        market: row.market.clone(),
        symbol: row.symbol.clone(),
        interval: row.interval.clone(),
        bar_set_id: row.bar_set_id.clone(),
        bar_count: row.bar_count,
        source: row.source.clone(),
        as_of: row.as_of.clone(),
        written_at_ns,
    }
}

// ── writing / reading ───────────────────────────────────────────────────────

/// Appends bar sets (one commit per touched bucket; an id already stored adds nothing).
pub fn put_series(lake: &Path, rows: Vec<SeriesRow>, now_ns: i64) -> Result<Vec<AppendOutcome>> {
    let mut grouped: BTreeMap<String, Vec<SeriesRow>> = BTreeMap::new();
    for row in rows {
        grouped
            .entry(series_partition(&row.bar_set_id)?)
            .or_default()
            .push(row);
    }
    let mut out = Vec::new();
    for (partition, rows) in grouped {
        out.push(docstore::append(
            lake,
            &SERIES_SPEC,
            &partition,
            rows,
            now_ns,
        )?);
    }
    Ok(out)
}

/// Writes pointers (a slot written again is moved).
pub fn put_latest(lake: &Path, rows: Vec<LatestRow>, now_ns: i64) -> Result<AppendOutcome> {
    docstore::upsert(lake, &LATEST_SPEC, LATEST_PARTITION, rows, now_ns)
}

/// Stored bar sets of the asked ids (absent ids are absent), each bucket read once.
pub fn get_series(lake: &Path, ids: &[String]) -> Result<HashMap<String, SeriesRow>> {
    let mut by_partition: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    for id in ids {
        by_partition
            .entry(series_partition(id)?)
            .or_default()
            .insert(id.to_ascii_lowercase());
    }
    let mut out = HashMap::new();
    for (partition, wanted) in by_partition {
        let (_, rows) = docstore::read::<SeriesRow>(lake, &SERIES_SPEC, &partition)?;
        for row in rows {
            if wanted.contains(&row.bar_set_id.to_ascii_lowercase()) {
                out.insert(row.bar_set_id.clone(), row);
            }
        }
    }
    Ok(out)
}

/// Every pointer.
pub fn latest(lake: &Path) -> Result<Vec<LatestRow>> {
    Ok(docstore::read::<LatestRow>(lake, &LATEST_SPEC, LATEST_PARTITION)?.1)
}

// ── converting the old files ────────────────────────────────────────────────

/// What one conversion (or verification) found.
#[derive(Clone, Debug, Default)]
pub struct ConvertReport {
    /// `by_id/*.json` files examined.
    pub revision_files: usize,
    /// Their bytes.
    pub revision_bytes: u64,
    /// Latest-pointer files examined.
    pub latest_files: usize,
    /// Their bytes.
    pub latest_bytes: u64,
    /// Bar sets added (including latest files whose revision was not in `by_id`).
    pub added: usize,
    /// Bar sets already stored.
    pub unchanged: usize,
    /// Pointers written.
    pub pointers: usize,
    /// Files refused (or, when verifying, not in the lake), with why.
    pub refused: Vec<(String, String)>,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string()
}

fn legacy_revisions(
    folder: &Path,
    report: &mut ConvertReport,
) -> Result<BTreeMap<String, Vec<PathBuf>>> {
    let mut grouped: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    let entries = match std::fs::read_dir(folder.join("by_id")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(grouped),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let path = entry?.path();
        let name = file_name(&path);
        let Some(id) = name.strip_suffix(".json") else {
            continue;
        };
        match series_partition(id) {
            Ok(partition) => grouped.entry(partition).or_default().push(path),
            Err(error) => report.refused.push((name, error.to_string())),
        }
    }
    for paths in grouped.values_mut() {
        paths.sort();
    }
    Ok(grouped)
}

fn legacy_latest(folder: &Path) -> Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_file() && file_name(&entry.path()).ends_with(".json") {
            paths.push(entry.path());
        }
    }
    paths.sort();
    Ok(paths)
}

fn legacy_row(
    path: &Path,
    bytes: Vec<u8>,
    report_path: &str,
) -> std::result::Result<SeriesRow, String> {
    let sha = sha256_hex(&bytes);
    let document = String::from_utf8(bytes).map_err(|_| "UTF-8 아님".to_string())?;
    let mtime = mtime_ns(path);
    series_row(
        document,
        report_path.to_string(),
        Some(sha),
        mtime,
        mtime.unwrap_or(0),
    )
}

fn now_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_nanos()).ok())
        .unwrap_or(0)
}

/// Imports the old revisions (bucket by bucket) and latest pointers of `data_root` into
/// `lake`. A latest file whose set is not among the revisions is stored as a set too. Pointers
/// already moved by the new store after the old file was written are kept.
pub fn convert(data_root: &Path, lake: &Path) -> Result<ConvertReport> {
    let folder = data_root.join(LEGACY_CHART_DIR);
    let mut report = ConvertReport::default();
    for (partition, paths) in legacy_revisions(&folder, &mut report)? {
        let mut rows = Vec::with_capacity(paths.len());
        for path in paths {
            let bytes = std::fs::read(&path)?;
            report.revision_files += 1;
            report.revision_bytes += bytes.len() as u64;
            let name = file_name(&path);
            let repo = format!("data/{LEGACY_CHART_DIR}/by_id/{name}");
            match legacy_row(&path, bytes, &repo) {
                Ok(row) if format!("{}.json", row.bar_set_id) == name => rows.push(row),
                Ok(row) => report.refused.push((
                    name,
                    format!("파일 이름과 bar_set_id {} 가 다름", row.bar_set_id),
                )),
                Err(why) => report.refused.push((name, why)),
            }
        }
        let outcome = docstore::append(lake, &SERIES_SPEC, &partition, rows, now_ns())?;
        report.added += outcome.added;
        report.unchanged += outcome.unchanged;
    }
    let moved: HashMap<String, i64> = latest(lake)?
        .into_iter()
        .map(|row| (row.slot(), row.written_at_ns))
        .collect();
    let mut pointers = Vec::new();
    // Pass 1 keeps only each latest file's pointer (no document), pass 2 stores their sets one
    // bucket at a time — memory stays one bucket's files, not the 200 MB of latest files.
    let mut by_partition: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for path in legacy_latest(&folder)? {
        let bytes = std::fs::read(&path)?;
        report.latest_files += 1;
        report.latest_bytes += bytes.len() as u64;
        let name = file_name(&path);
        match legacy_row(&path, bytes, "") {
            Ok(row) => {
                let pointer = latest_of(&row, row.written_at_ns);
                if moved
                    .get(&pointer.slot())
                    .is_none_or(|&at| at <= pointer.written_at_ns)
                {
                    pointers.push(pointer);
                }
                by_partition
                    .entry(series_partition(&row.bar_set_id)?)
                    .or_default()
                    .push(path);
            }
            Err(why) => report.refused.push((name, why)),
        }
    }
    for (partition, paths) in by_partition {
        let mut rows = Vec::with_capacity(paths.len());
        for path in paths {
            let repo = format!("data/{LEGACY_CHART_DIR}/{}", file_name(&path));
            if let Ok(row) = legacy_row(&path, std::fs::read(&path)?, &repo) {
                rows.push(row);
            }
        }
        let outcome = docstore::append(lake, &SERIES_SPEC, &partition, rows, now_ns())?;
        report.added += outcome.added;
        report.unchanged += outcome.unchanged;
    }
    report.pointers = pointers.len();
    if !pointers.is_empty() {
        put_latest(lake, pointers, now_ns())?;
    }
    Ok(report)
}

/// Checks every old file against the lake: a revision (or a latest file's set) is in the lake
/// when its id holds the file's bytes verbatim; a latest file also needs its slot's pointer to
/// name its set, unless the new store moved that pointer after the file was written.
pub fn verify(data_root: &Path, lake: &Path) -> Result<ConvertReport> {
    let folder = data_root.join(LEGACY_CHART_DIR);
    let mut report = ConvertReport::default();
    for (partition, paths) in legacy_revisions(&folder, &mut report)? {
        let (_, rows) = docstore::read::<SeriesRow>(lake, &SERIES_SPEC, &partition)?;
        let stored: HashMap<&str, &str> = rows
            .iter()
            .map(|row| (row.bar_set_id.as_str(), row.document.as_str()))
            .collect();
        for path in paths {
            let bytes = std::fs::read(&path)?;
            report.revision_files += 1;
            report.revision_bytes += bytes.len() as u64;
            let name = file_name(&path);
            let id = name.trim_end_matches(".json");
            if stored
                .get(id)
                .is_none_or(|doc| doc.as_bytes() != bytes.as_slice())
            {
                report
                    .refused
                    .push((name, "lake 에 바이트 그대로 없음".into()));
            }
        }
    }
    let pointers: HashMap<String, (String, i64)> = latest(lake)?
        .into_iter()
        .map(|row| (row.slot(), (row.bar_set_id, row.written_at_ns)))
        .collect();
    // Latest files grouped by their set's bucket (pass 1 keeps no document), then each bucket
    // read once and its files compared (pass 2) — memory stays one bucket.
    let mut by_partition: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for path in legacy_latest(&folder)? {
        let bytes = std::fs::read(&path)?;
        report.latest_files += 1;
        report.latest_bytes += bytes.len() as u64;
        match legacy_row(&path, bytes, "") {
            Ok(row) => by_partition
                .entry(series_partition(&row.bar_set_id)?)
                .or_default()
                .push(path),
            Err(why) => report.refused.push((file_name(&path), why)),
        }
    }
    let mut files = Vec::new();
    for (partition, paths) in by_partition {
        let (_, rows) = docstore::read::<SeriesRow>(lake, &SERIES_SPEC, &partition)?;
        let stored: HashMap<&str, &str> = rows
            .iter()
            .map(|row| (row.bar_set_id.as_str(), row.document.as_str()))
            .collect();
        for path in paths {
            let bytes = std::fs::read(&path)?;
            let Ok(row) = legacy_row(&path, bytes.clone(), "") else {
                continue;
            };
            let set_ok = stored
                .get(row.bar_set_id.as_str())
                .is_some_and(|doc| doc.as_bytes() == bytes.as_slice());
            files.push((path, row, set_ok));
        }
    }
    for (path, row, set_ok) in files {
        let name = file_name(&path);
        let pointer_ok = match pointers.get(&latest_of(&row, 0).slot()) {
            Some((id, _)) if *id == row.bar_set_id => true,
            Some((_, at)) => *at > row.written_at_ns,
            None => false,
        };
        if !set_ok {
            report
                .refused
                .push((name, "lake 에 이 bar set 이 바이트 그대로 없음".into()));
        } else if !pointer_ok {
            report
                .refused
                .push((name, "latest 포인터가 이 bar set 을 가리키지 않음".into()));
        }
    }
    Ok(report)
}
