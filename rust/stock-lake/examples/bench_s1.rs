//! `bench_s1` — S8 E lake 파티션 상수 실측 도구 (측정 전용).
//!
//! `rust/stock-lake/src/**` 와 `rust/stock-domain/src/lake.rs` 의 상수를 **한 줄도 바꾸지 않고**,
//! 그 상수들이 실제 디스크에서 어떤 수치를 만드는지 잰다. 결과는 한 줄 JSON 으로 stdout 에 나가고
//! 사람용 표는 stderr 로 나간다 — 보고서(`docs/research/2026-09-21-lake-partition-bench/`)가 인용하는
//! 1차 출처는 그 JSON 이다.
//!
//! ```text
//! bench_s1 s1      --root <dir> [--date YYYY-MM-DD] [--symbols N] [--seconds N]
//!                  [--buckets N] [--heartbeat N]
//! bench_s1 inspect --root <lake-root> [--dataset bars]
//! bench_s1 read    --root <lake-root> --partition <p> [--dataset bars] [--reps N] [--verify sha256|none]
//! bench_s1 monthly --src-root <lake-root> --src-partition <p> --root <dir> [--partition <p>]
//! ```
//!
//! `monthly` = 커밋된 D1 월 파티션 하나를 **거래일 순서로 하루씩 누적 커밋**해 재작성 비용을 잰다.
//! `python/stockbot_io/jobs/ingest_bars.py` 가 매 거래일 하는 일(직전 세대를 읽어 그날 행과 합친 뒤
//! 월 전체를 다음 세대로 쓴다)과 같은 모양이고, 측정하는 것은 "그 달이 끝날 때까지 디스크에 쓴
//! 누적 바이트"다.
//!
//! `s1` = HOT 종목 × 하루치 1초봉을 [`bars_partition_bucketed`] 규칙대로 버킷에 나눠 커밋한다
//! (한 버킷 = 한 파티션 = 한 generation). 행 순서·정렬 키·스키마·source revision 표기는
//! `stock-stream` 의 production 커밋 경로(`pipeline.rs::take_ready` → `LakeWriter::commit`)와 같게
//! 맞췄다 — 정렬이 다르면 압축률이 달라져 바이트 수치가 production 과 무관해진다.
//!
//! 단 **스키마는 `bars.v1` 고정**이다(production 의 새 파티션 = `bars.v2` = +`ingested_at_ns`
//! Int64 1열). 기록된 실측치(`docs/research/2026-09-21-lake-partition-bench/`)와 비교 가능성을
//! 유지하기 위한 것이고, v2 파티션의 행당 바이트는 이 수치보다 그 한 열만큼 크다.
//!
//! `--heartbeat` 는 `CommitRequest::heartbeat_rows` 인자로만 들어간다. `HEARTBEAT_ROWS` 상수도
//! `TARGET_ROW_GROUP_ROWS` 상수도 수정하지 않는다.
//!
//! 측정 도구이므로 `unwrap`/`expect` 를 쓴다(실패는 그 자리에서 죽는 편이 낫다). 라이브러리는 그대로다.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use arrow::array::{Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_domain::lake::{INTRADAY_DEFAULT_BUCKETS, bars_partition_bucketed};
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, HEARTBEAT_ROWS, commit_partition};
use stock_lake::layout;
use stock_lake::reader::{Verify, read_partition};
use stock_lake::schema::BARS_V1;

/// 커밋 키 = 봉의 신원(instrument, interval, revision).
const COMMIT_KEY: [&str; 3] = ["instrument_id", "ts_ns", "revision"];
/// 데이터셋 이름.
const DATASET: &str = "bars";
/// 합성 데이터 시드. 같은 시드 = 같은 바이트.
const SEED: u64 = 20_260_921;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().map(String::as_str).unwrap_or("");
    let rest = &args[args.len().min(1)..];
    match mode {
        "s1" => run_s1(rest),
        "inspect" => run_inspect(rest),
        "read" => run_read(rest),
        "monthly" => run_monthly(rest),
        other => {
            eprintln!("unknown mode {other:?}; expected s1 | inspect | read | monthly");
            std::process::exit(2);
        }
    }
}

// ---------------------------------------------------------------- arg parsing

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|index| args.get(index + 1))
        .map(String::as_str)
}

fn need<'a>(args: &'a [String], name: &str) -> &'a str {
    flag(args, name).unwrap_or_else(|| panic!("{name} is required"))
}

fn num(args: &[String], name: &str, default: usize) -> usize {
    flag(args, name).map_or(default, |value| value.parse().expect("number"))
}

// ------------------------------------------------------------------- s1 bench

/// 결정론 LCG + SplitMix64 finalizer. 시드가 같으면 바이트가 같다.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// `0..bound` 균등.
    fn below(&mut self, bound: u64) -> u64 {
        self.next_u64() % bound
    }
}

/// 합성 1초봉 한 행. 컬럼 순서는 `bars_schema` 와 같다.
struct Row {
    instrument_id: String,
    ts_ns: i64,
    open: i64,
    high: i64,
    low: i64,
    close: i64,
    volume: i64,
    turnover: i64,
    pit_available_at_ns: i64,
    revision: u32,
}

/// KR 호가단위(원). 가격대별로 틱이 달라지므로 walk 도 이 단위로만 움직인다.
fn kr_tick(price: i64) -> i64 {
    match price {
        p if p < 2_000 => 1,
        p if p < 5_000 => 5,
        p if p < 20_000 => 10,
        p if p < 50_000 => 50,
        p if p < 200_000 => 100,
        p if p < 500_000 => 500,
        _ => 1_000,
    }
}

/// HOT 종목 하나의 하루치 1초봉.
///
/// 가격은 호가단위 단위의 랜덤워크(-2..=+2 틱, 0 근처 편중), 거래량은 개장·마감 쏠림을 준
/// 로그정규 근사다. `turnover = close * volume` 은 KR(price_scale 0)에서 스케일이 같아
/// `stock-stream` 이 실제로 채우는 조건과 일치한다.
fn synth_symbol(instrument_id: &str, day_open_ns: i64, seconds: usize, rng: &mut Rng) -> Vec<Row> {
    let base = [
        5_240_i64, 12_800, 27_450, 61_300, 84_900, 133_000, 219_500, 348_000, 71_600, 9_870,
    ];
    let mut price = base[(rng.below(base.len() as u64)) as usize];
    let mut rows = Vec::with_capacity(seconds);
    for second in 0..seconds {
        let tick = kr_tick(price);
        // -2..=2 틱, 가운데로 편중(0 이 40%).
        let step = match rng.below(10) {
            0 => -2,
            1 | 2 => -1,
            3..=6 => 0,
            7 | 8 => 1,
            _ => 2,
        };
        let open = price;
        let close = (price + step * tick).max(tick);
        let spread = i64::from(rng.below(3) as u32) * tick;
        let high = open.max(close) + spread;
        let low = (open.min(close) - spread).max(tick);
        price = close;

        // 개장 30분·마감 30분에 거래가 몰린다(U 자).
        let progress = second as f64 / seconds as f64;
        let shape = 1.0 + 6.0 * ((-progress / 0.08).exp() + (-(1.0 - progress) / 0.08).exp());
        let raw = 20.0 + (rng.below(4_000) as f64) * shape / 40.0;
        let volume = raw as i64;
        rows.push(Row {
            instrument_id: instrument_id.to_string(),
            ts_ns: day_open_ns + (second as i64) * 1_000_000_000,
            open,
            high,
            low,
            close,
            volume,
            turnover: close.saturating_mul(volume),
            // 봉이 닫힌 뒤 우리가 알게 된 시점: 초 경계 + 수집 지연 0~80 ms.
            pit_available_at_ns: day_open_ns
                + (second as i64 + 1) * 1_000_000_000
                + (rng.below(80) as i64) * 1_000_000,
            revision: 0,
        });
    }
    rows
}

fn rows_to_batch(rows: &[Row]) -> RecordBatch {
    let schema = Arc::new(bars_schema(Timeframe::S1));
    let instrument: StringArray = rows
        .iter()
        .map(|r| Some(r.instrument_id.as_str()))
        .collect();
    let market: StringArray = rows.iter().map(|_| Some("KR")).collect();
    let ts: Int64Array = rows.iter().map(|r| Some(r.ts_ns)).collect();
    let open: Int64Array = rows.iter().map(|r| Some(r.open)).collect();
    let high: Int64Array = rows.iter().map(|r| Some(r.high)).collect();
    let low: Int64Array = rows.iter().map(|r| Some(r.low)).collect();
    let close: Int64Array = rows.iter().map(|r| Some(r.close)).collect();
    let price_scale: UInt8Array = rows.iter().map(|_| Some(0_u8)).collect();
    let volume: Int64Array = rows.iter().map(|r| Some(r.volume)).collect();
    let turnover: Int64Array = rows.iter().map(|r| Some(r.turnover)).collect();
    let pit: Int64Array = rows.iter().map(|r| Some(r.pit_available_at_ns)).collect();
    let quality: StringArray = rows.iter().map(|_| Some("HEALTHY")).collect();
    let source: StringArray = rows.iter().map(|_| Some("kis-ws")).collect();
    let revision: UInt32Array = rows.iter().map(|r| Some(r.revision)).collect();
    RecordBatch::try_new(
        schema,
        vec![
            Arc::new(instrument),
            Arc::new(market),
            Arc::new(ts),
            Arc::new(open),
            Arc::new(high),
            Arc::new(low),
            Arc::new(close),
            Arc::new(price_scale),
            Arc::new(volume),
            Arc::new(turnover),
            Arc::new(pit),
            Arc::new(quality),
            Arc::new(source),
            Arc::new(revision),
        ],
    )
    .expect("bars batch")
}

fn run_s1(args: &[String]) {
    let root = PathBuf::from(need(args, "--root"));
    let date = flag(args, "--date").unwrap_or("2026-09-18").to_string();
    let symbols = num(args, "--symbols", 40);
    let seconds = num(args, "--seconds", 23_400);
    let buckets = num(args, "--buckets", usize::from(INTRADAY_DEFAULT_BUCKETS)) as u16;
    let heartbeat = num(args, "--heartbeat", HEARTBEAT_ROWS);

    // KR 정규장 개장 09:00 KST = 00:00 UTC. 달력 crate 없이 고정 날짜의 epoch 를 인자로 받는다.
    let day_open_ns = flag(args, "--day-open-ns")
        .map_or(1_789_772_400_000_000_000_i64, |v| v.parse().expect("i64"));

    // 종목 코드: KR 6자리, 결정론 생성.
    let mut rng = Rng(SEED);
    let ids: Vec<String> = (0..symbols)
        .map(|index| format!("{:06}", 5_930 + index * 137))
        .collect();

    let generate = Instant::now();
    let mut by_partition: BTreeMap<String, Vec<Row>> = BTreeMap::new();
    for id in &ids {
        let domain_path = bars_partition_bucketed(MarketId::Kr, Timeframe::S1, &date, id, buckets)
            .expect("bucketed partition");
        let partition = layout::from_domain_partition(DATASET, &domain_path).expect("partition");
        by_partition
            .entry(partition)
            .or_default()
            .extend(synth_symbol(id, day_open_ns, seconds, &mut rng));
    }
    // production 커밋 경로와 같은 정렬 키.
    for rows in by_partition.values_mut() {
        rows.sort_by(|a, b| {
            (a.instrument_id.as_str(), a.ts_ns, a.revision).cmp(&(
                b.instrument_id.as_str(),
                b.ts_ns,
                b.revision,
            ))
        });
    }
    let generate_ms = generate.elapsed().as_secs_f64() * 1e3;
    let total_rows: usize = by_partition.values().map(Vec::len).sum();

    let source_revisions = vec![
        "id-scheme:raw".to_string(),
        format!("kis-ws:H0STCNT0:{date}"),
    ];

    let mut entries = Vec::new();
    let commit_all = Instant::now();
    for (partition, rows) in &by_partition {
        let batch = rows_to_batch(rows);
        let batches = [batch];
        let started = Instant::now();
        let manifest = commit_partition(&CommitRequest {
            root: &root,
            dataset: DATASET,
            partition,
            batches: &batches,
            schema_version: BARS_V1,
            key_columns: &COMMIT_KEY,
            expected_prev: 0,
            writer_id: "bench_s1",
            source_revisions: &source_revisions,
            heartbeat_rows: Some(heartbeat),
        })
        .expect("commit");
        let commit_ms = started.elapsed().as_secs_f64() * 1e3;
        let partition_dir = layout::partition_dir(&root, DATASET, partition).expect("dir");
        let generation_dir = layout::generation_dir(&partition_dir, manifest.generation());
        let mut instruments: Vec<&str> = rows.iter().map(|r| r.instrument_id.as_str()).collect();
        instruments.sort_unstable();
        instruments.dedup();
        let files: Vec<serde_json::Value> = manifest
            .files()
            .iter()
            .map(|entry| {
                let stats = parquet_stats(&generation_dir.join(entry.path()));
                serde_json::json!({
                    "file": entry.path(),
                    "rows": entry.rows(),
                    "bytes": entry.bytes(),
                    "row_groups": stats.row_groups,
                    "row_group_rows": stats.row_group_rows,
                    "footer_bytes": stats.footer_bytes,
                    "compressed_bytes": stats.compressed_bytes,
                    "uncompressed_bytes": stats.uncompressed_bytes,
                })
            })
            .collect();
        let bytes: u64 = manifest.files().iter().map(|f| f.bytes()).sum();
        entries.push(serde_json::json!({
            "partition": partition,
            "instruments": instruments.len(),
            "rows": rows.len(),
            "bytes": bytes,
            "bytes_per_row": bytes as f64 / rows.len() as f64,
            "commit_ms": (commit_ms * 10.0).round() / 10.0,
            "overhead_bytes": partition_overhead_bytes(&partition_dir),
            "files": files,
        }));
    }
    let commit_ms = commit_all.elapsed().as_secs_f64() * 1e3;
    let total_bytes: u64 = entries
        .iter()
        .map(|entry| entry["bytes"].as_u64().unwrap())
        .sum();

    let report = serde_json::json!({
        "mode": "s1",
        "seed": SEED,
        "date": date,
        "symbols": symbols,
        "seconds_per_symbol": seconds,
        "buckets": buckets,
        "heartbeat_rows": heartbeat,
        "target_row_group_rows": stock_domain::lake::TARGET_ROW_GROUP_ROWS,
        "rows_total": total_rows,
        "bytes_total": total_bytes,
        "bytes_per_row": total_bytes as f64 / total_rows as f64,
        "generate_ms": (generate_ms * 10.0).round() / 10.0,
        "commit_ms_total": (commit_ms * 10.0).round() / 10.0,
        "partitions": entries,
    });
    println!("{report}");
    eprintln!(
        "s1: {symbols} symbols x {seconds}s -> {} partitions, {total_rows} rows, {total_bytes} B, \
         commit {commit_ms:.1} ms (heartbeat {heartbeat})",
        by_partition.len()
    );
}

// ------------------------------------------------------------------- parquet

/// 한 Parquet 파일의 물리 수치.
struct ParquetStats {
    row_groups: usize,
    row_group_rows: Vec<i64>,
    footer_bytes: u64,
    compressed_bytes: i64,
    uncompressed_bytes: i64,
}

/// footer(= Thrift metadata + 길이 4B + `PAR1` 4B) 바이트와 row group 통계.
fn parquet_stats(path: &Path) -> ParquetStats {
    let mut file = File::open(path).expect("open parquet");
    let length = file.metadata().expect("metadata").len();
    let mut tail = [0_u8; 8];
    file.seek(SeekFrom::End(-8)).expect("seek tail");
    file.read_exact(&mut tail).expect("read tail");
    assert_eq!(
        &tail[4..],
        b"PAR1",
        "not a parquet file: {}",
        path.display()
    );
    let metadata_len = u32::from_le_bytes([tail[0], tail[1], tail[2], tail[3]]);
    assert!(u64::from(metadata_len) + 8 <= length);

    let file = File::open(path).expect("reopen parquet");
    let builder = ParquetRecordBatchReaderBuilder::try_new(file).expect("parquet reader");
    let metadata = builder.metadata();
    let groups = metadata.row_groups();
    ParquetStats {
        row_groups: groups.len(),
        row_group_rows: groups.iter().map(|g| g.num_rows()).collect(),
        footer_bytes: u64::from(metadata_len) + 8,
        compressed_bytes: groups.iter().map(|g| g.compressed_size()).sum(),
        uncompressed_bytes: groups.iter().map(|g| g.total_byte_size()).sum(),
    }
}

/// Parquet 이 아닌 파티션 부속물(`CURRENT` + `_manifests/*.json`)의 바이트 합.
fn partition_overhead_bytes(partition_dir: &Path) -> u64 {
    let mut total = std::fs::metadata(partition_dir.join(layout::CURRENT_FILE))
        .map(|m| m.len())
        .unwrap_or(0);
    let manifests = partition_dir.join(layout::MANIFEST_DIR);
    if let Ok(entries) = std::fs::read_dir(&manifests) {
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata()
                && meta.is_file()
            {
                total += meta.len();
            }
        }
    }
    total
}

// -------------------------------------------------------------------- inspect

/// `CURRENT` 를 가진 디렉터리 = 파티션.
fn find_partitions(root: &Path, dataset: &str) -> Vec<String> {
    let dataset_dir = root.join(dataset);
    let mut found = Vec::new();
    let mut stack = vec![dataset_dir.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children = Vec::new();
        let mut has_current = false;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name == layout::CURRENT_FILE {
                has_current = true;
            } else if entry.path().is_dir() && !name.starts_with('_') && !name.starts_with("gen-") {
                children.push(entry.path());
            }
        }
        if has_current {
            let relative = dir
                .strip_prefix(&dataset_dir)
                .expect("under dataset")
                .to_string_lossy()
                .replace('\\', "/");
            found.push(relative);
        }
        stack.extend(children);
    }
    found.sort();
    found
}

fn run_inspect(args: &[String]) {
    let root = PathBuf::from(need(args, "--root"));
    let dataset = flag(args, "--dataset").unwrap_or(DATASET);
    let partitions = find_partitions(&root, dataset);
    let mut entries = Vec::new();
    for partition in &partitions {
        let partition_dir = layout::partition_dir(&root, dataset, partition).expect("dir");
        let generation = layout::read_current(&partition_dir)
            .expect("CURRENT")
            .expect("committed");
        let manifest = stock_lake::reader::read_manifest_at(&root, dataset, partition, generation)
            .expect("manifest");
        let generation_dir = layout::generation_dir(&partition_dir, generation);
        let files: Vec<serde_json::Value> = manifest
            .files()
            .iter()
            .map(|entry| {
                let stats = parquet_stats(&generation_dir.join(entry.path()));
                serde_json::json!({
                    "file": entry.path(),
                    "rows": entry.rows(),
                    "bytes": entry.bytes(),
                    "row_groups": stats.row_groups,
                    "row_group_rows": stats.row_group_rows,
                    "footer_bytes": stats.footer_bytes,
                    "compressed_bytes": stats.compressed_bytes,
                    "uncompressed_bytes": stats.uncompressed_bytes,
                })
            })
            .collect();
        let rows: u64 = manifest.files().iter().map(|f| f.rows()).sum();
        let bytes: u64 = manifest.files().iter().map(|f| f.bytes()).sum();
        entries.push(serde_json::json!({
            "partition": partition,
            "generation": generation,
            "rows": rows,
            "bytes": bytes,
            "overhead_bytes": partition_overhead_bytes(&partition_dir),
            "files": files,
        }));
    }
    let report = serde_json::json!({
        "mode": "inspect",
        "root": root.display().to_string(),
        "dataset": dataset,
        "partitions": entries,
    });
    println!("{report}");
    eprintln!("inspect: {} partitions", partitions.len());
}

// -------------------------------------------------------------------- monthly

/// 디렉터리 트리의 모든 파일 바이트 합.
fn tree_bytes(dir: &Path) -> u64 {
    let mut total = 0;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            total += tree_bytes(&entry.path());
        } else {
            total += meta.len();
        }
    }
    total
}

fn run_monthly(args: &[String]) {
    let src_root = PathBuf::from(need(args, "--src-root"));
    let src_partition = need(args, "--src-partition");
    let root = PathBuf::from(need(args, "--root"));
    let partition = flag(args, "--partition").unwrap_or(src_partition);
    let dataset = flag(args, "--dataset").unwrap_or(DATASET);

    let outcome =
        read_partition(&src_root, dataset, src_partition, Verify::Sha256).expect("read source");
    assert!(
        outcome.quarantined.is_empty(),
        "source has quarantined files"
    );
    let source_manifest =
        stock_lake::reader::read_manifest_at(&src_root, dataset, src_partition, outcome.generation)
            .expect("source manifest");
    let revisions = source_manifest.source_revisions().to_vec();

    // D1 은 거래일마다 ts_ns 가 하나다(세션 개장 시각), 그래서 서로 다른 ts_ns = 거래일.
    let mut days: Vec<i64> = Vec::new();
    for batch in &outcome.batches {
        let column = batch
            .column_by_name("ts_ns")
            .expect("ts_ns")
            .as_any()
            .downcast_ref::<Int64Array>()
            .expect("int64");
        days.extend(column.values().iter().copied());
    }
    days.sort_unstable();
    days.dedup();

    let mut per_day = Vec::with_capacity(days.len());
    let mut written_bytes = 0_u64;
    let started_all = Instant::now();
    for (index, cutoff) in days.iter().enumerate() {
        // 그날까지의 누적 스냅샷: ingest_bars 가 `merge_with_committed` 뒤에 커밋하는 것과 같은 집합.
        let kept: Vec<RecordBatch> = outcome
            .batches
            .iter()
            .map(|batch| {
                let column = batch
                    .column_by_name("ts_ns")
                    .expect("ts_ns")
                    .as_any()
                    .downcast_ref::<Int64Array>()
                    .expect("int64");
                let mask: arrow::array::BooleanArray = column
                    .values()
                    .iter()
                    .map(|ts| Some(ts <= cutoff))
                    .collect();
                arrow::compute::filter_record_batch(batch, &mask).expect("filter")
            })
            .filter(|batch| batch.num_rows() > 0)
            .collect();
        // 한 배치 = 한 Parquet 파일이다. production 경로(`stockcore.lake_commit_bars` →
        // `let batches = [batch]`)는 파티션마다 파일 하나를 쓰므로 여기서도 합친다 — 읽기가
        // 돌려준 1,024행 배치를 그대로 커밋하면 파일 수가 행 수에 비례해 늘어난다.
        let schema = outcome.batches[0].schema();
        let merged = arrow::compute::concat_batches(&schema, &kept).expect("concat");
        let rows = merged.num_rows();
        let cumulative = [merged];
        let started = Instant::now();
        let manifest = commit_partition(&CommitRequest {
            root: &root,
            dataset,
            partition,
            batches: &cumulative,
            schema_version: BARS_V1,
            key_columns: &COMMIT_KEY,
            expected_prev: index as u64,
            writer_id: "bench_monthly",
            source_revisions: &revisions,
            heartbeat_rows: None,
        })
        .expect("commit day");
        let commit_ms = started.elapsed().as_secs_f64() * 1e3;
        let bytes: u64 = manifest.files().iter().map(|f| f.bytes()).sum();
        written_bytes += bytes;
        per_day.push(serde_json::json!({
            "day_index": index + 1,
            "ts_ns": cutoff,
            "rows": rows,
            "generation": manifest.generation(),
            "bytes": bytes,
            "commit_ms": (commit_ms * 10.0).round() / 10.0,
        }));
    }
    let total_ms = started_all.elapsed().as_secs_f64() * 1e3;
    let partition_dir = layout::partition_dir(&root, dataset, partition).expect("dir");
    let final_bytes = per_day
        .last()
        .map_or(0, |day| day["bytes"].as_u64().unwrap());
    let report = serde_json::json!({
        "mode": "monthly",
        "src_root": src_root.display().to_string(),
        "src_partition": src_partition,
        "trading_days": days.len(),
        "final_rows": outcome.num_rows(),
        "final_bytes": final_bytes,
        "written_bytes_total": written_bytes,
        "write_amplification": written_bytes as f64 / final_bytes.max(1) as f64,
        "on_disk_bytes_all_generations": tree_bytes(&partition_dir),
        "total_ms": (total_ms * 10.0).round() / 10.0,
        "days": per_day,
    });
    println!("{report}");
    eprintln!(
        "monthly: {} days, final {final_bytes} B, written {written_bytes} B ({:.1}x), {total_ms:.1} ms",
        days.len(),
        written_bytes as f64 / final_bytes.max(1) as f64
    );
}

// ----------------------------------------------------------------------- read

fn run_read(args: &[String]) {
    let root = PathBuf::from(need(args, "--root"));
    let dataset = flag(args, "--dataset").unwrap_or(DATASET);
    let partition = need(args, "--partition");
    let reps = num(args, "--reps", 3);
    let verify = match flag(args, "--verify").unwrap_or("sha256") {
        "none" => Verify::None,
        "sha256" => Verify::Sha256,
        other => panic!("unknown verify {other}"),
    };
    let mut samples = Vec::with_capacity(reps);
    let mut rows = 0_usize;
    let mut quarantined = 0_usize;
    for _ in 0..reps {
        let started = Instant::now();
        let outcome = read_partition(&root, dataset, partition, verify).expect("read");
        let elapsed = started.elapsed().as_secs_f64() * 1e3;
        rows = outcome.num_rows();
        quarantined = outcome.quarantined.len();
        samples.push((elapsed * 1000.0).round() / 1000.0);
    }
    let mut sorted = samples.clone();
    sorted.sort_by(f64::total_cmp);
    let report = serde_json::json!({
        "mode": "read",
        "root": root.display().to_string(),
        "dataset": dataset,
        "partition": partition,
        "verify": match verify { Verify::Sha256 => "sha256", Verify::None => "none" },
        "reps": reps,
        "rows": rows,
        "quarantined": quarantined,
        "ms_runs": samples,
        "ms_median": sorted[sorted.len() / 2],
        "ms_min": sorted[0],
    });
    println!("{report}");
    eprintln!(
        "read: {partition} {rows} rows, median {:.3} ms",
        sorted[sorted.len() / 2]
    );
}
