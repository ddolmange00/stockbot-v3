//! A cold and a warm `selection_quality` block (the 재무 tab, `surface_http/analysis/selection.rs`)
//! over a synthetic `scrin_select` lake shaped as the desk's (2026-11-01, `period=2026-10`
//! generation 49: 2,107 files, 2.17 M rows, 49 producer runs of ~2,618 KR names). `--ignored`.
//!
//! The desk's first 재무 tab after a generation moved (08:18 / 09:22 KST) or after a restart took
//! 6.7–12.7 s, the `selection` part of `overview.read_with` (serve log 2026-10-31 · 11-01).
//!
//! The layout is the producer's: each commit re-writes the batches the committed generation reads
//! back in (1,024 rows each) and adds the new run as one more file, so an earlier run lies in
//! 1,024-row files and the newest in one. The producer writes a run in ticker order while master
//! ids are minted in listing order, so a later listing's id sits inside another range of ids and
//! widens that file's `instrument_id` statistics: here every 100th ticker is minted after the
//! others (the desk's lake: a sampled id's statistics hold in median 407 / p95 599 of 2,107 files;
//! the bench prints its own share).
//!
//! Printed: per step the time of `selection::read`, the digest of each answer (block and source
//! entry — the same lake answered the same before and after a reader change), and how many
//! files' statistics can hold the asked id.

#[path = "support/kr_status.rs"]
mod kr_status;

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::json;
use sha2::{Digest, Sha256};
use stock_analysis::feature_commit::{FEATURES_KEY, OwnedFeature, commit_features, month_of};
use stock_domain::feature_rows::{FeatureRow, features_batch};
use stock_domain::lake::{FEATURES_DATASET, instrument_features_segment};
use stock_domain::market::MarketId;
use stock_host::surface_http::analysis::{self, selection};
use stock_lake::schema::FEATURES_V1;
use stock_lake::{CommitRequest, commit_partition};

const NS: i64 = 1_000_000_000;
const HOUR: i64 = 3_600 * NS;
/// 2026-10-07 21:00 UTC (10-08 06:00 KST): the first run's cutoff.
const FIRST: i64 = 1_791_406_800 * NS;
/// Names judged per run (the desk's run: 2,618).
const NAMES: usize = 2_618;
/// Runs already committed in the measured October generation (the desk's: 48 before 11-01).
const RUNS: usize = 48;
/// Producer delay from cutoff to commit.
const COMMIT_DELAY: i64 = 40 * 60 * NS;

/// The producer's fields of one name (`screen_inputs::select_rows`), in its order.
const FIELDS: [&str; 17] = [
    "session",
    "eligible",
    "ineligible_bits",
    "near_high",
    "trend_tpl",
    "adv20_research",
    "cash_quality",
    "earn_yield",
    "fund_fiscal_year",
    "fund_scope",
    "dd756",
    "rule_a_trend_cash",
    "rule_b_high_value",
    "pctile_a",
    "rule_a_reason",
    "pctile_b",
    "rule_b_reason",
];

fn is_qty(field: &str) -> bool {
    matches!(
        field,
        "session"
            | "eligible"
            | "ineligible_bits"
            | "fund_fiscal_year"
            | "fund_scope"
            | "rule_a_trend_cash"
            | "rule_b_high_value"
            | "rule_a_reason"
            | "rule_b_reason"
    )
}

/// Run `k`'s cutoff: every 12 hours from [`FIRST`].
fn cutoff(k: usize) -> i64 {
    FIRST + 12 * HOUR * k as i64
}

/// The value of `field` for name `n` in run `k` (`None` = a `MISSING` row) — deterministic.
fn value(n: usize, k: usize, field: &str) -> Option<f64> {
    let spread = ((n * 31 + k * 7) % 100) as f64 / 100.0;
    let outside = n.is_multiple_of(9);
    let no_cash = n.is_multiple_of(5);
    match field {
        "session" => {
            let day = chrono::DateTime::from_timestamp((cutoff(k) + 9 * HOUR).div_euclid(NS), 0)
                .expect("in range")
                .date_naive();
            day.format("%Y%m%d").to_string().parse().ok()
        }
        "eligible" => Some(if outside { 0.0 } else { 1.0 }),
        "ineligible_bits" => Some(if outside { 10.0 } else { 0.0 }),
        "fund_fiscal_year" => (!outside).then_some(2025.0),
        "fund_scope" => (!outside).then_some(if n.is_multiple_of(2) { 1.0 } else { 2.0 }),
        "rule_a_trend_cash" => {
            (!outside && !no_cash).then_some(if spread < 0.2 { 1.0 } else { 0.0 })
        }
        "rule_b_high_value" => (!outside).then_some(if spread > 0.7 { 1.0 } else { 0.0 }),
        "rule_a_reason" => (outside || no_cash).then_some(if outside { 1.0 } else { 3.0 }),
        "rule_b_reason" => outside.then_some(1.0),
        "pctile_a" => (!outside && !no_cash).then_some(spread),
        "pctile_b" => (!outside).then_some(1.0 - spread),
        "cash_quality" => (!no_cash).then_some(spread),
        _ => (!outside).then_some(spread * 3.0),
    }
}

/// One run's rows in the producer's order (ticker order): `(master id, field id, value)`.
fn run_rows(ids: &[String], k: usize) -> Vec<(String, String, Option<f64>)> {
    let mut out = Vec::with_capacity(ids.len() * FIELDS.len());
    for (n, id) in ids.iter().enumerate() {
        for field in FIELDS {
            // A run that leaves a reason row out where it has none to state.
            if field.ends_with("_reason") && value(n, k, field).is_none() {
                continue;
            }
            out.push((
                id.clone(),
                format!("scrin_select__{field}"),
                value(n, k, field),
            ));
        }
    }
    out
}

fn owned(ids: &[String], k: usize) -> Vec<OwnedFeature> {
    let ts = cutoff(k);
    let run = ts + COMMIT_DELAY;
    run_rows(ids, k)
        .into_iter()
        .map(|(id, fid, v)| {
            let field = fid.trim_start_matches("scrin_select__");
            let kind = if is_qty(field) { "QTY" } else { "STAT" };
            match v {
                None => OwnedFeature::missing(&id, ts, fid, kind, run),
                Some(v) if kind == "QTY" => {
                    OwnedFeature::qty(&id, ts, fid, v as i64, run, "HEALTHY")
                }
                Some(v) => OwnedFeature::stat(&id, ts, fid, v, run, "HEALTHY"),
            }
        })
        .collect()
}

/// The October partition as the producer leaves it after `RUNS` runs, committed at once: runs
/// `0..RUNS-1` in 1,024-row files, the newest whole in one.
fn bulk(features: &Path, ids: &[String]) {
    let partition = instrument_features_segment(MarketId::Kr, "scrin_select", "2026-10");
    let mut batches = Vec::new();
    for k in 0..RUNS {
        let rows = owned(ids, k);
        let chunk = if k + 1 == RUNS { rows.len() } else { 1_024 };
        for part in rows.chunks(chunk) {
            let borrowed: Vec<FeatureRow<'_>> = part
                .iter()
                .map(|r| FeatureRow {
                    instrument_id: &r.instrument_id,
                    ts_ns: r.ts_ns,
                    feature_id: &r.feature_id,
                    feature_version: r.feature_version,
                    value_kind: r.value_kind,
                    value: r.value,
                    value_raw: r.value_raw,
                    value_scale: r.value_scale,
                    sample_n: r.sample_n,
                    confidence: None,
                    available_at_ns: r.available_at_ns,
                    quality: r.quality,
                })
                .collect();
            batches.push(features_batch(&borrowed).expect("batch"));
        }
    }
    commit_partition(&CommitRequest {
        root: features,
        dataset: FEATURES_DATASET,
        partition: &partition,
        batches: &batches,
        schema_version: FEATURES_V1,
        key_columns: &FEATURES_KEY,
        expected_prev: 0,
        writer_id: "bench",
        source_revisions: &["bench".to_string()],
        heartbeat_rows: None,
    })
    .expect("bulk commit");
}

/// One more producer run through the producer's own commit (the generation moves).
fn publish(features: &Path, ids: &[String], k: usize) {
    commit_features(
        features,
        owned(ids, k),
        |row| {
            Ok(instrument_features_segment(
                MarketId::Kr,
                "scrin_select",
                &month_of(row.ts_ns)?,
            ))
        },
        "bench",
        &["bench".to_string()],
        false,
    )
    .expect("publish");
}

/// Files of `period`'s current generation whose `instrument_id` statistics can hold `id`, of all.
fn statistics_hold(features: &Path, period: &str, id: &str) -> (usize, usize) {
    let dir = features
        .join(FEATURES_DATASET)
        .join(instrument_features_segment(
            MarketId::Kr,
            "scrin_select",
            period,
        ));
    let current = stock_lake::layout::read_current(&dir)
        .expect("CURRENT")
        .expect("committed");
    let generation = stock_lake::layout::generation_dir(&dir, current);
    let mut hold = 0;
    let mut total = 0;
    for entry in std::fs::read_dir(&generation).expect("generation") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("parquet") {
            continue;
        }
        total += 1;
        let file = std::fs::File::open(&path).expect("file");
        let builder = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(file)
            .expect("footer");
        let may = builder.metadata().row_groups().iter().any(|group| {
            group.column(0).statistics().is_none_or(|stats| {
                match (stats.min_bytes_opt(), stats.max_bytes_opt()) {
                    (Some(lo), Some(hi)) => lo <= id.as_bytes() && id.as_bytes() <= hi,
                    _ => true,
                }
            })
        });
        hold += usize::from(may);
    }
    (hold, total)
}

/// Times one `selection::read` of name `n` and prints it with the answer's digest; the answer is
/// checked against what the bench wrote for run `k`, the newest one knowable then.
fn timed(root: &Path, label: &str, symbol: &str, now: i64, (n, k): (usize, usize)) -> f64 {
    let inst = analysis::instrument(Some("KR"), Some(symbol)).expect("instrument");
    let started = Instant::now();
    let (block, file) = selection::read(root, &inst, now);
    let ms = started.elapsed().as_secs_f64() * 1e3;
    let answer = json!({
        "value": block,
        "status": file.status.code(),
        "path": file.path,
        "blank_reason": file.blank_reason,
    });
    let digest = hex::encode(Sha256::digest(answer.to_string().as_bytes()));
    println!(
        "{label:<44} {symbol} {ms:>9.1} ms  rules[0].verdict={} digest={}",
        block["rules"][0]["verdict"],
        &digest[..16]
    );
    assert_eq!(file.status.code(), "OK", "{label}: {:?}", file.blank_reason);
    let written = |field: &str| json!(value(n, k, field));
    let day = value(n, k, "session").map(|v| {
        let v = v as i64;
        format!("{}-{:02}-{:02}", v / 10_000, v / 100 % 100, v % 100)
    });
    assert_eq!(block["session"], json!(day), "{label}");
    assert_eq!(block["rules"][1]["pctile"], written("pctile_b"), "{label}");
    assert_eq!(
        block["factors"]["near_high"],
        written("near_high"),
        "{label}"
    );
    assert_eq!(
        block["factors"]["cash_quality"],
        written("cash_quality"),
        "{label}"
    );
    ms
}

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "writes a ~2.1 M-row synthetic scrin_select lake and times cold and warm reads"]
fn synthetic_select_lake_cold_and_warm_reads() {
    let temp = Temp(std::env::temp_dir().join(format!("select-bench-{}", std::process::id())));
    let root = temp.0.as_path();
    let canonical = root.join("data/lake/canonical");
    let features = root.join("data/lake/features");
    std::fs::create_dir_all(&canonical).unwrap();
    std::fs::create_dir_all(&features).unwrap();

    let started = Instant::now();
    // Tickers in the producer's order; every 100th listed (minted) after the others.
    let tickers: Vec<String> = (0..NAMES).map(|n| format!("{:06}", 100 + n * 3)).collect();
    let late = |n: usize| n % 100 == 50;
    let mint_order: Vec<&str> = (0..NAMES)
        .filter(|n| !late(*n))
        .chain((0..NAMES).filter(|n| late(*n)))
        .map(|n| tickers[n].as_str())
        .collect();
    let listed = FIRST - 400 * 86_400 * NS;
    let by_ticker = kr_status::list_tickers(&canonical, &mint_order, listed);
    let ids: Vec<String> = tickers.iter().map(|t| by_ticker[t].clone()).collect();
    bulk(&features, &ids);
    println!(
        "setup: master {} names + October generation of {RUNS} runs ({} rows) in {:.1} s",
        NAMES,
        RUNS * run_rows(&ids, 0).len(),
        started.elapsed().as_secs_f64()
    );

    // A mid name, a high one and a late-listed one (its id above every range it sits in).
    let (mid, high, listed_late) = (1_300, 2_200, 1_550);
    for n in [mid, high, listed_late] {
        let (hold, total) = statistics_hold(&features, "2026-10", &ids[n]);
        println!(
            "statistics of {hold:>4} / {total} files can hold {} ({})",
            ids[n], tickers[n]
        );
    }
    // `(label, name)` read in order two hours after run `k` (the newest knowable one); a "cold"
    // label is a read of a name not yet read in the generation(s) it reads.
    let mut cold = Vec::new();
    let mut warm = Vec::new();
    let mut ask = |steps: &[(&str, usize)], k: usize| {
        for &(label, n) in steps {
            let ms = timed(root, label, &tickers[n], cutoff(k) + 2 * HOUR, (n, k));
            if label.starts_with("cold") {
                cold.push(ms);
            } else {
                warm.push(ms);
            }
        }
    };
    ask(
        &[
            ("cold: first read after start", mid),
            ("warm: same name again", mid),
            ("cold: second name, same generation", high),
            ("warm: second name again", high),
            ("cold: late-listed name", listed_late),
        ],
        RUNS - 1,
    );

    // The October generation moves (the desk's 23:18 UTC commit), read again at once.
    let moved = Instant::now();
    publish(&features, &ids, RUNS);
    println!(
        "publish: run {} committed in {:.1} s",
        RUNS + 1,
        moved.elapsed().as_secs_f64()
    );
    ask(
        &[
            ("cold: first read after the move", mid),
            ("warm: same name again", mid),
            ("cold: second name after the move", high),
        ],
        RUNS,
    );

    // A November run: two partitions read (`selection::MONTHS`).
    publish(&features, &ids, RUNS + 3);
    ask(
        &[
            ("cold: November opened (two partitions)", mid),
            ("warm: same name again", mid),
            ("cold: late-listed name, two partitions", listed_late),
        ],
        RUNS + 3,
    );

    for (what, mut times) in [("cold", cold), ("warm", warm)] {
        times.sort_by(f64::total_cmp);
        println!(
            "{what} reads: n={} median {:.1} ms max {:.1} ms",
            times.len(),
            times[times.len() / 2],
            times[times.len() - 1]
        );
    }
}
