//! The 재무 tab's `selection_quality` block (`surface_http/analysis/selection.rs`,
//! `STRATEGY.md` §3-2a, PLAN STR-30): the producer's `scrin_select` run of one
//! KR instrument as written — the latest run whole, the bits split, a `MISSING`
//! rule named by its own reason row (unrecorded before them), a later run replacing the block from
//! the runner's admission of it on (its commit plus the feature admission delay, never earlier) —
//! and a blank with its reason for US, an unresolved symbol and no run.

#[path = "support/kr_status.rs"]
mod kr_status;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use stock_analysis::feature_commit::{OwnedFeature, commit_features, month_of};
use stock_domain::lake::instrument_features_segment;
use stock_domain::market::MarketId;
use stock_host::composition::runner_inputs::FEATURE_ADMISSION_DELAY_NS;
use stock_host::surface_http::analysis::{self, selection};

const NS: i64 = 1_000_000_000;
/// 2026-10-06 21:00 UTC (2026-10-07 06:00 KST): the producer's cutoff.
const CUTOFF: i64 = 1_791_320_400 * NS;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "host-select-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(path.join("data/lake/canonical")).expect("canonical");
        fs::create_dir_all(path.join("data/lake/features")).expect("features");
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Commits `rows` (`(master id, field, value)`, `None` = `MISSING`) as one
/// producer run at `cutoff`, admitted at `run`.
fn publish(root: &Path, cutoff: i64, run: i64, rows: &[(&str, &str, Option<f64>)]) {
    let qty = [
        "session",
        "eligible",
        "ineligible_bits",
        "fund_fiscal_year",
        "fund_scope",
    ];
    let out: Vec<OwnedFeature> = rows
        .iter()
        .map(|(id, field, value)| {
            let fid = format!("scrin_select__{field}");
            let kind = if qty.contains(field) || field.starts_with("rule_") {
                "QTY"
            } else {
                "STAT"
            };
            match (kind, value) {
                (_, None) => OwnedFeature::missing(id, cutoff, fid, kind, run),
                ("QTY", Some(v)) => OwnedFeature::qty(id, cutoff, fid, *v as i64, run, "HEALTHY"),
                (_, Some(v)) => OwnedFeature::stat(id, cutoff, fid, *v, run, "HEALTHY"),
            }
        })
        .collect();
    commit_features(
        &root.join("data/lake/features"),
        out,
        |row| {
            Ok(instrument_features_segment(
                MarketId::Kr,
                "scrin_select",
                &month_of(row.ts_ns)?,
            ))
        },
        "fixture",
        &["fixture".to_string()],
        false,
    )
    .expect("select rows");
}

fn read(root: &Path, market: &str, symbol: &str) -> (Value, String, Option<String>) {
    read_at(root, market, symbol, CUTOFF + 3_600 * NS)
}

fn read_at(root: &Path, market: &str, symbol: &str, now: i64) -> (Value, String, Option<String>) {
    let inst = analysis::instrument(Some(market), Some(symbol)).expect("instrument");
    let (value, file) = selection::read(root, &inst, now);
    // SB-52: every block, a run's or a blank's, says why each of its nulls is null.
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&value);
    assert!(
        unreasoned.is_empty(),
        "selection_quality {market}:{symbol}: null without a reason at {unreasoned:?}"
    );
    (value, file.status.code().to_string(), file.blank_reason)
}

#[test]
fn the_selection_block_is_the_producers_latest_run_or_says_why() {
    let temp = Temp::new();
    let root = temp.0.as_path();
    let ids = kr_status::list_tickers(
        &root.join("data/lake/canonical"),
        &["005930", "000660", "000990"],
        CUTOFF - 400 * 86_400 * NS,
    );
    let (sam, hynix, small) = (
        ids["005930"].as_str(),
        ids["000660"].as_str(),
        ids["000990"].as_str(),
    );
    let run = CUTOFF + 40 * 60 * NS;
    publish(
        root,
        CUTOFF,
        run,
        &[
            (sam, "session", Some(20_261_006.0)),
            (sam, "eligible", Some(1.0)),
            (sam, "ineligible_bits", Some(0.0)),
            (sam, "near_high", Some(0.96)),
            (sam, "trend_tpl", Some(1.0)),
            (sam, "adv20_research", Some(1.2e12)),
            (sam, "cash_quality", Some(1.0)),
            (sam, "earn_yield", Some(0.071)),
            (sam, "fund_fiscal_year", Some(2025.0)),
            (sam, "fund_scope", Some(1.0)),
            (sam, "pctile_a", Some(0.06)),
            (sam, "rule_a_trend_cash", Some(1.0)),
            (sam, "pctile_b", Some(0.32)),
            (sam, "rule_b_high_value", Some(0.0)),
            // In the population, its annual statement without operating cash flow.
            (hynix, "session", Some(20_261_006.0)),
            (hynix, "eligible", Some(1.0)),
            (hynix, "ineligible_bits", Some(0.0)),
            (hynix, "cash_quality", None),
            (hynix, "earn_yield", Some(0.02)),
            (hynix, "fund_fiscal_year", Some(2025.0)),
            (hynix, "fund_scope", Some(2.0)),
            (hynix, "pctile_a", None),
            (hynix, "rule_a_trend_cash", None),
            (hynix, "rule_a_reason", Some(3.0)),
            (hynix, "pctile_b", Some(0.5)),
            (hynix, "rule_b_high_value", Some(0.0)),
            // Outside the population: under ₩1,000 and a short history.
            (small, "session", Some(20_261_006.0)),
            (small, "eligible", Some(0.0)),
            (small, "ineligible_bits", Some(f64::from(2 | 8))),
            (small, "rule_a_trend_cash", None),
            (small, "rule_a_reason", Some(1.0)),
            (small, "rule_b_high_value", None),
            (small, "rule_b_reason", Some(1.0)),
        ],
    );

    // Before the runner's admission of the first run: nothing to show yet, and from when.
    let (early, status, _) = read_at(root, "KR", "005930", run + FEATURE_ADMISSION_DELAY_NS - NS);
    assert_eq!(status, "MISSING");
    assert!(early["blank_reason"].as_str().unwrap().contains("판독 전"));

    let (sam_block, status, reason) = read(root, "KR", "005930");
    assert_eq!(status, "OK");
    assert_eq!(reason, None);
    assert_eq!(sam_block["authority"], "OBSERVATION_WEIGHT_0");
    assert_eq!(sam_block["session"], "2026-10-06");
    assert_eq!(sam_block["eligible"], true);
    assert_eq!(sam_block["ineligible"], json!([]));
    // Field by field: a judged rule also says why it has no missing reason code (SB-52).
    let rules = sam_block["rules"].as_array().unwrap();
    assert_eq!(rules.len(), 2);
    for (rule, (id, tag, verdict, pctile)) in rules.iter().zip([
        ("rule_a_trend_cash", "SELECT_QUALITY_TREND_CASH", true, 0.06),
        (
            "rule_b_high_value",
            "SELECT_QUALITY_HIGH_VALUE",
            false,
            0.32,
        ),
    ]) {
        assert_eq!(rule["id"], id);
        assert_eq!(rule["tag"], tag);
        assert_eq!(rule["verdict"], verdict);
        assert_eq!(rule["missing_reason"], Value::Null);
        assert_eq!(rule["missing_reason_code"], Value::Null);
        assert_eq!(rule["pctile"], pctile);
        assert_eq!(
            rule["missing_reason_code_blank_reason"]["code"],
            "NOT_APPLICABLE"
        );
    }
    assert_eq!(
        sam_block["factors"],
        json!({"near_high": 0.96, "trend_tpl": 1.0, "cash_quality": 1.0,
               "earn_yield": 0.071, "adv20_research": 1.2e12})
    );
    assert_eq!(sam_block["fund_fiscal_year"], 2025);
    assert_eq!(sam_block["fund_scope"], "consolidated");
    assert_eq!(sam_block["blank_reason"], Value::Null);

    let (hynix_block, _, _) = read(root, "KR", "000660");
    assert_eq!(hynix_block["rules"][0]["verdict"], Value::Null);
    assert_eq!(
        hynix_block["rules"][0]["missing_reason"],
        "financial_input_missing"
    );
    assert_eq!(hynix_block["rules"][1]["verdict"], false);
    assert_eq!(hynix_block["fund_scope"], "separate");

    let (small_block, _, _) = read(root, "KR", "000990");
    assert_eq!(small_block["eligible"], false);
    assert_eq!(small_block["ineligible_bits"], 10);
    assert_eq!(
        small_block["ineligible"],
        json!(["price_below_floor", "history_short"])
    );
    assert_eq!(
        small_block["rules"][1]["missing_reason"],
        "outside_population"
    );
    assert_eq!(small_block["fund_fiscal_year"], Value::Null);

    // Blanks with their reason, never an error of the tab.
    let (us, status, reason) = read(root, "US", "NVDA");
    assert!(us["blank_reason"].as_str().unwrap().contains("국장만"));
    assert_eq!(status, "MISSING");
    assert!(reason.unwrap().contains("국장만"));
    let (unresolved, _, _) = read(root, "KR", "123450");
    assert!(
        unresolved["blank_reason"]
            .as_str()
            .unwrap()
            .contains("해석하지 못함")
    );
    let other = kr_status::list_tickers(
        &root.join("data/lake/canonical"),
        &["000770"],
        CUTOFF - 400 * 86_400 * NS,
    );
    assert!(other.contains_key("000770"));
    let (none, status, _) = read(root, "KR", "000770");
    assert!(none["blank_reason"].as_str().unwrap().contains("미생산"));
    assert_eq!(status, "MISSING");

    // A later run on the same session: the block is that run, whole.
    publish(
        root,
        CUTOFF + 3_600 * NS,
        run + 3_600 * NS,
        &[
            (sam, "session", Some(20_261_006.0)),
            (sam, "eligible", Some(1.0)),
            (sam, "ineligible_bits", Some(0.0)),
            (sam, "rule_a_trend_cash", Some(0.0)),
            (sam, "rule_b_high_value", None),
        ],
    );
    // Committed, not yet admitted: the runner cannot read it, so the block is still the first run.
    let rerun_at = run + 3_600 * NS;
    let (before, _, _) = read_at(
        root,
        "KR",
        "005930",
        rerun_at + FEATURE_ADMISSION_DELAY_NS - NS,
    );
    assert_eq!(before["rules"][0]["verdict"], true);
    let (rerun, _, _) = read_at(root, "KR", "005930", rerun_at + FEATURE_ADMISSION_DELAY_NS);
    assert_eq!(rerun["rules"][0]["verdict"], false);
    // A run of rule .1 (no reason rows): rule ⓑ MISSING is unrecorded, never re-derived —
    // though this run also has no fiscal-year row, "no annual statement" is not guessed.
    assert_eq!(rerun["rules"][1]["missing_reason"], "unrecorded");
    assert_eq!(rerun["rules"][1]["missing_reason_code"], Value::Null);
    assert_eq!(rerun["factors"]["near_high"], Value::Null);
    assert_eq!(rerun["fund_scope"], Value::Null);
}

/// The instrument's rows alone are read (DESK-1101-RUN P0-9), with the whole read's answers: over
/// two months the newest run knowable is shown — the older month's until the newer one's is
/// admitted, whichever instant asked first — and a generation holding a file that no longer
/// verifies is refused whole (`UNREADABLE`, the lake's reason), never served from its other files.
#[test]
fn one_instruments_rows_across_two_months_and_a_corrupt_generation_refused() {
    let temp = Temp::new();
    let root = temp.0.as_path();
    let ids = kr_status::list_tickers(
        &root.join("data/lake/canonical"),
        &["005930", "000660"],
        CUTOFF - 400 * 86_400 * NS,
    );
    let (sam, hynix) = (ids["005930"].as_str(), ids["000660"].as_str());
    // 2026-09-29 21:00 UTC: the September partition.
    let september = CUTOFF - 7 * 86_400 * NS;
    publish(
        root,
        september,
        september + 40 * 60 * NS,
        &[
            (sam, "session", Some(20_260_929.0)),
            (sam, "rule_a_trend_cash", Some(1.0)),
        ],
    );
    let october = CUTOFF + 40 * 60 * NS;
    publish(
        root,
        CUTOFF,
        october,
        &[
            (sam, "session", Some(20_261_006.0)),
            (sam, "rule_a_trend_cash", Some(0.0)),
            (hynix, "session", Some(20_261_006.0)),
        ],
    );
    // Asked first after October's admission, then at an instant before it: the held runs are
    // the same, the instant picks among them.
    let (after, status, _) = read_at(root, "KR", "005930", october + FEATURE_ADMISSION_DELAY_NS);
    assert_eq!(status, "OK");
    assert_eq!(after["session"], "2026-10-06");
    assert_eq!(after["rules"][0]["verdict"], false);
    let (before, status, _) = read_at(
        root,
        "KR",
        "005930",
        october + FEATURE_ADMISSION_DELAY_NS - NS,
    );
    assert_eq!(status, "OK");
    assert_eq!(before["session"], "2026-09-29");
    assert_eq!(before["rules"][0]["verdict"], true);

    // A later October run of another name: the generation moves, its second file is damaged.
    publish(
        root,
        CUTOFF + 3_600 * NS,
        october + 3_600 * NS,
        &[(hynix, "session", Some(20_261_006.0))],
    );
    let dir = stock_lake::layout::partition_dir(
        &root.join("data/lake/features"),
        "features",
        &instrument_features_segment(MarketId::Kr, "scrin_select", "2026-10"),
    )
    .expect("partition");
    let current = stock_lake::layout::read_current(&dir)
        .expect("CURRENT")
        .expect("committed");
    let generation = stock_lake::layout::generation_dir(&dir, current);
    let mut files: Vec<PathBuf> = fs::read_dir(&generation)
        .expect("generation")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("parquet"))
        .collect();
    files.sort();
    assert_eq!(files.len(), 2, "{files:?}");
    fs::write(&files[1], b"not the committed bytes").expect("damage");
    // Samsung's rows are all in the first file; the generation is refused all the same.
    let (refused, status, reason) = read_at(root, "KR", "005930", october + 2 * 3_600 * NS);
    assert_eq!(status, "UNREADABLE");
    let reason = reason.expect("reason");
    assert!(
        reason.contains("선정 품질 lake 를 읽을 수 없음"),
        "{reason}"
    );
    assert!(reason.contains("quarantined"), "{reason}");
    assert_eq!(refused["blank_reason"], reason.as_str());
}
