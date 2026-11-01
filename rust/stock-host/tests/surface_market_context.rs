//! Golden: `ui.market_context.v1` — market-scope features read back from the lake
//! (`plan/DAT.md` DAT-22). The rows are committed the way the collector job commits
//! them (`stock_domain::feature_rows::features_batch` → `stock_lake::commit_partition`),
//! and the model is built from a fresh [`LakeFeatures`] reader:
//!
//! * the latest row per feature, with its clocks and this reader's age verdict and
//!   rule (US 36 h from `ts_ns`; KR by the KRX sessions — values that move only in
//!   the session 15 min inside it and the last close outside it, daily closes the
//!   last session before today, pre-open expectations until the open);
//! * the market's health over the values that should be current (not the pre-open
//!   expectations, the day verdicts or the optional daily components);
//! * the retired families (Cboe, CNN Fear & Greed — their collectors stopped on 2026-10-18)
//!   leave `latest` and the series and count in neither health nor `as_of`;
//! * a series for the daily gauges, oldest first, one point per instant;
//! * a market with no partition is `MISSING` with a reason, never an empty success;
//! * a partition the reader cannot trust turns the market's source `UNREADABLE`;
//! * a moved generation is read again, an unchanged one is not;
//! * the index strip's VIX and USD/KRW fallback are the same reader's daily closes.

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use legacy_repo::FixedProcess;
use stock_domain::feature_rows::{FeatureRow, features_batch};
use stock_domain::lake::{FEATURES_DATASET, LAKE_FEATURES, market_features_partition};
use stock_domain::market::MarketId;
use stock_host::legacy_import::Importer;
use stock_host::surface_http::atlas::lake::{DailyClose, Series};
use stock_host::surface_http::market_context::{LakeFeatures, market_context};
use stock_host::surface_http::models::{Context, index_strip};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::{layout, schema};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct Repo(PathBuf);

impl Repo {
    fn new(tag: &str) -> Repo {
        let path = std::env::temp_dir()
            .join("stock-host-market-context")
            .join(format!(
                "{tag}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&path).expect("temp repo");
        Repo(path)
    }

    fn lake(&self) -> PathBuf {
        self.0.join("data").join(LAKE_FEATURES)
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const MIN: i64 = 60_000_000_000;
const HOUR: i64 = 60 * MIN;
/// 2026-09-24 01:30:00 UTC = 10:30 KST.
const NOW_NS: i64 = 1_790_213_400_000_000_000;
/// A US value under the age rule that still counts: the KIS VIX close (`kis_obs_us`).
const VIX: &str = "us_idx_vix_ovrs_nmix_prpr";

fn row(market: MarketId, feature_id: &'static str, ts_ns: i64, value: f64) -> FeatureRow<'static> {
    FeatureRow {
        instrument_id: match market {
            MarketId::Kr => "MKT:KR",
            MarketId::Us => "MKT:US",
        },
        ts_ns,
        feature_id,
        feature_version: "1.0.0",
        value_kind: "STAT",
        value: Some(value),
        value_raw: None,
        value_scale: None,
        sample_n: Some(1),
        confidence: None,
        available_at_ns: ts_ns + 2_000_000_000,
        quality: "HEALTHY",
    }
}

fn count(feature_id: &'static str, ts_ns: i64, raw: i64) -> FeatureRow<'static> {
    FeatureRow {
        value_kind: "QTY",
        value: None,
        value_raw: Some(raw),
        value_scale: Some(0),
        ..row(MarketId::Kr, feature_id, ts_ns, 0.0)
    }
}

/// Commits `rows` (all in one market and month) as the next generation.
fn commit(repo: &Repo, market: MarketId, rows: &[FeatureRow<'_>], expected_prev: u64) {
    let domain = market_features_partition(market, rows[0].ts_ns).expect("partition");
    let partition = layout::from_domain_partition(FEATURES_DATASET, &domain).expect("relative");
    let batch = features_batch(rows).expect("valid rows");
    let batches = [batch];
    let request = CommitRequest {
        root: &repo.lake(),
        dataset: FEATURES_DATASET,
        partition: &partition,
        batches: &batches,
        schema_version: schema::FEATURES_V1,
        key_columns: &["instrument_id", "ts_ns", "feature_id", "feature_version"],
        expected_prev,
        writer_id: "test.market_context",
        source_revisions: &[],
        heartbeat_rows: None,
    };
    commit_partition(&request).expect("commit");
}

fn built(repo: &Repo, now_ns: i64) -> serde_json::Value {
    let mut lake = LakeFeatures::new(&repo.0);
    lake.refresh(now_ns / 1_000);
    market_context(&lake, now_ns / 1_000).data
}

#[test]
fn latest_values_series_and_age_verdicts() {
    let repo = Repo::new("latest");
    let sep23_open = NOW_NS - 25 * HOUR - 30 * MIN; // 2026-09-23 00:00 UTC = 09:00 KST
    let sep22_open = sep23_open - 24 * HOUR;
    commit(
        &repo,
        MarketId::Kr,
        &[
            row(MarketId::Kr, "kr_mkt_vkospi", sep22_open, 42.42),
            row(MarketId::Kr, "kr_mkt_vkospi", sep23_open, 42.98),
            count("kr_breadth_kospi_adv", NOW_NS - 5 * MIN, 311),
            count("kr_breadth_kospi_dec", NOW_NS - 20 * MIN, 548),
        ],
        0,
    );
    let data = built(&repo, NOW_NS);
    let kr = &data["markets"]["KR"];
    assert_eq!(kr["partitions_read"], 1);
    assert_eq!(kr["latest"]["kr_mkt_vkospi"]["value"], 42.98);
    assert_eq!(
        kr["latest"]["kr_mkt_vkospi"]["stale"], false,
        "the close of the last session before today"
    );
    assert_eq!(kr["latest"]["kr_mkt_vkospi"]["stale_rule"], "kr_daily");
    assert_eq!(kr["latest"]["kr_breadth_kospi_adv"]["value_raw"], 311);
    assert_eq!(kr["latest"]["kr_breadth_kospi_adv"]["stale"], false);
    assert_eq!(
        kr["latest"]["kr_breadth_kospi_dec"]["stale"], true,
        "breadth = 15 min"
    );
    assert_eq!(
        kr["latest"]["kr_breadth_kospi_dec"]["stale_rule"],
        "kr_session"
    );
    assert_eq!(
        kr["latest"]["kr_breadth_kospi_dec"]["stale_after_minutes"],
        serde_json::Value::Null
    );
    assert_eq!(kr["state"]["status"], "VALID");
    assert_eq!(kr["state"]["health"], "PARTIAL", "one of three is stale");
    assert_eq!(kr["state"]["as_of_basis"], "LAKE_AVAILABLE_AT");
    let vkospi = &kr["series"]["kr_mkt_vkospi"];
    let points = vkospi["points"].as_array().expect("series");
    assert_eq!(points.len(), 2);
    assert_eq!(points[0][1], 42.42, "oldest first");
    assert_eq!(points[1][0], "2026-09-23T00:00:00.000000Z");
    assert_eq!(vkospi["window_points"], 2);
    assert!((vkospi["change"].as_f64().unwrap() - 0.56).abs() < 1e-9);
    assert_eq!(
        vkospi["percentile"], 100.0,
        "the latest is the highest of the window"
    );

    // The US market has no partition: MISSING with a reason, and so is its source.
    let us = &data["markets"]["US"];
    assert_eq!(us["state"]["status"], "MISSING");
    assert!(
        us["state"]["blank_reason"]
            .as_str()
            .unwrap()
            .contains("수집")
    );
    assert_eq!(us["latest"], serde_json::json!({}));
    assert_eq!(data["blank_reason"], serde_json::Value::Null);
}

#[test]
fn nothing_collected_says_so() {
    let repo = Repo::new("empty");
    let output = {
        let mut lake = LakeFeatures::new(&repo.0);
        lake.refresh(NOW_NS / 1_000);
        market_context(&lake, NOW_NS / 1_000)
    };
    assert!(
        output.data["blank_reason"]
            .as_str()
            .unwrap()
            .contains("수집")
    );
    let statuses: Vec<String> = output
        .files
        .iter()
        .map(|file| format!("{}={:?}", file.name, file.status))
        .collect();
    assert_eq!(
        statuses,
        ["lake_features_kr=Missing", "lake_features_us=Missing"]
    );
    // SB-52: a market with no row says why each of its state cells is blank.
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&output.data);
    assert!(
        unreasoned.is_empty(),
        "market_context (nothing collected): null without a reason at {unreasoned:?}"
    );
    assert_eq!(
        output.data["markets"]["KR"]["state"]["as_of_blank_reason"]["code"],
        "NOT_READY"
    );
}

/// The CFTC positions (`cot_*`) no screen reads are left out of `latest` and counted in
/// `latest_omitted` — but they still take part in the market's health and `as_of`, so the
/// verdict is the same as when they were served.
#[test]
fn unread_families_leave_latest_but_still_count() {
    let repo = Repo::new("omitted");
    let fresh = NOW_NS - HOUR;
    let old = NOW_NS - 3 * 24 * HOUR; // past the 36-hour US age rule
    commit(
        &repo,
        MarketId::Us,
        &[
            row(MarketId::Us, VIX, fresh, 17.32),
            row(MarketId::Us, "cot_001602_noncommercial_long", old, 1000.0),
            row(MarketId::Us, "cot_001602_noncommercial_short", old, 900.0),
        ],
        0,
    );
    let data = built(&repo, NOW_NS);
    let us = &data["markets"]["US"];
    let latest = us["latest"].as_object().unwrap();
    assert_eq!(latest.keys().collect::<Vec<_>>(), [VIX]);
    assert_eq!(us["latest_omitted"][0]["prefix"], "cot_");
    assert_eq!(us["latest_omitted"][0]["count"], 2);
    assert!(
        us["latest_omitted"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("health")
    );
    // One fresh and two stale values count toward health: PARTIAL, as before the omission.
    assert_eq!(us["state"]["health"], "PARTIAL");
    // A market with nothing omitted says so with an empty list.
    assert_eq!(
        data["markets"]["KR"]["latest_omitted"],
        serde_json::json!([])
    );
}

/// The retired Cboe rows (`cboe_*` — Cboe's terms forbid storing its data, f1 2026-10-18) leave
/// `latest` and count in neither the health nor `as_of`: a stopped collector's old rows never
/// turn the US health PARTIAL.
#[test]
fn retired_cboe_rows_leave_latest_and_do_not_count() {
    let repo = Repo::new("retired");
    let fresh = NOW_NS - HOUR;
    let old = NOW_NS - 3 * 24 * HOUR; // past the 36-hour US age rule
    commit(
        &repo,
        MarketId::Us,
        &[
            row(MarketId::Us, VIX, fresh, 17.32),
            row(MarketId::Us, "cboe_vix_close", old, 18.5),
            row(MarketId::Us, "cboe_vvix_vvix", old, 92.0),
        ],
        0,
    );
    let data = built(&repo, NOW_NS);
    let us = &data["markets"]["US"];
    let latest = us["latest"].as_object().unwrap();
    assert_eq!(latest.keys().collect::<Vec<_>>(), [VIX]);
    assert_eq!(us["latest_omitted"][0]["prefix"], "cboe_");
    assert_eq!(us["latest_omitted"][0]["count"], 2);
    // Only the fresh VIX value counts: LIVE, where counting the stale Cboe rows said PARTIAL.
    assert_eq!(us["state"]["health"], "LIVE");
}

/// The retired CNN Fear & Greed rows (`us_mkt_fear_greed_cnn*` — CNN's terms allow personal use
/// only, lead 2026-10-18, source-terms addendum C5) leave `latest` and the series and count in
/// neither the health nor `as_of`: the stopped collector's stored rows never turn the US health
/// PARTIAL.
#[test]
fn retired_cnn_rows_leave_latest_and_do_not_count() {
    let repo = Repo::new("retired-cnn");
    let fresh = NOW_NS - HOUR;
    let old = NOW_NS - 3 * 24 * HOUR; // past the 36-hour US age rule
    commit(
        &repo,
        MarketId::Us,
        &[
            row(MarketId::Us, VIX, fresh, 17.32),
            row(MarketId::Us, "us_mkt_fear_greed_cnn", old, 45.0),
            row(MarketId::Us, "us_mkt_fear_greed_cnn_momentum", old, 31.8),
        ],
        0,
    );
    let data = built(&repo, NOW_NS);
    let us = &data["markets"]["US"];
    let latest = us["latest"].as_object().unwrap();
    assert_eq!(latest.keys().collect::<Vec<_>>(), [VIX]);
    assert_eq!(us["latest_omitted"][0]["prefix"], "us_mkt_fear_greed_cnn");
    assert_eq!(us["latest_omitted"][0]["count"], 2);
    assert_eq!(us["series"], serde_json::json!({}));
    assert_eq!(us["state"]["health"], "LIVE");
    assert_eq!(us["state"]["as_of"], "2026-09-24T00:30:02.000000Z");
}

#[test]
fn kr_values_follow_the_sessions_the_collector_judged() {
    let repo = Repo::new("session");
    let close_at = at("2026-09-23T06:35:00Z"); // Wed 15:35 KST — collected after the close
    let midday_at = at("2026-09-23T02:00:00Z"); // Wed 11:00 KST — the collector stopped
    let sep23_open = at("2026-09-23T00:00:00Z"); // the daily close label of Wed
    let rows = [
        count("kr_breadth_kospi_adv", close_at, 400),
        // The KRX close count of Wed, written the next morning under Wed's open label.
        count("kr_breadth_kospi_adv_close", sep23_open, 311),
        row(MarketId::Kr, "kr_mkt_fear_greed_kospi", midday_at, 40.0),
        row(
            MarketId::Kr,
            "kr_mkt_fear_greed_kospi_daily",
            sep23_open,
            51.7,
        ),
        // 2026-09-24 00:00 KST: the KIS holiday lookup says closed (Chuseok).
        count("kr_mkt_open_day", at("2026-09-23T15:00:00Z"), 0),
    ];
    commit(&repo, MarketId::Kr, &rows, 0);
    let verdict = |now: &str| {
        let data = built(&repo, at(now));
        let latest = &data["markets"]["KR"]["latest"];
        let pair = |id: &str| {
            (
                latest[id]["stale"].as_bool().unwrap(),
                latest[id]["market_closed"].as_bool().unwrap(),
            )
        };
        (
            pair("kr_breadth_kospi_adv"),
            pair("kr_mkt_fear_greed_kospi"),
            pair("kr_mkt_fear_greed_kospi_daily").0,
        )
    };
    let (closed, stale) = ((false, true), (true, false));
    // Thu (holiday by the verdict) 10:30 and 22:00: the Wed 15:35 close stands, the
    // 11:00 value is not a close (the collector died mid-session), and the Wed daily
    // close is the one expected — 36 hours old or not.
    assert_eq!(verdict("2026-09-24T01:30:00Z"), (closed, stale, false));
    assert_eq!(verdict("2026-09-24T13:00:00Z"), (closed, stale, false));
    // The KRX close count is a daily value (the Wed close is the one expected), not the board.
    let data = built(&repo, at("2026-09-24T01:30:00Z"));
    let close_count = &data["markets"]["KR"]["latest"]["kr_breadth_kospi_adv_close"];
    assert_eq!(close_count["stale_rule"], "kr_daily");
    assert_eq!(close_count["stale"], false);
    // The close count is a series too (the desk's breadth trend), served as its number.
    let series = &data["markets"]["KR"]["series"]["kr_breadth_kospi_adv_close"];
    assert_eq!(
        series["points"],
        serde_json::json!([["2026-09-23T00:00:00.000000Z", 311.0]])
    );
    assert_eq!(series["window_points"], 1);
    // Fri 10:00 with no verdict: a session day as far as this reader knows — the
    // Wed close is 15 minutes old at most in the session, so stale.
    assert_eq!(verdict("2026-09-25T01:00:00Z").0, stale);
    // Sat, still no Friday verdict: Friday was a session, so Wednesday's is not the
    // last close any more.
    assert_eq!(verdict("2026-09-26T02:00:00Z"), (stale, stale, true));

    // The collector judges Friday closed too.
    let mut more = rows.to_vec();
    more.push(count("kr_mkt_open_day", at("2026-09-24T15:00:00Z"), 0));
    commit(&repo, MarketId::Kr, &more, 1);
    assert_eq!(verdict("2026-09-26T02:00:00Z"), (closed, stale, false));
    // Mon 07:00, before the daily job: still Wednesday on both counts.
    assert_eq!(verdict("2026-09-27T22:00:00Z"), (closed, stale, false));
    // Mon 16:00: Monday's session ended with nothing collected.
    assert_eq!(verdict("2026-09-28T07:00:00Z").0, stale);
    // Tue 09:00: Monday's daily close was due at 07:30.
    assert!(verdict("2026-09-29T00:00:00Z").2);
}

#[test]
fn a_restated_version_wins_at_the_same_instant() {
    let repo = Repo::new("version");
    let day = at("2026-09-22T00:00:00Z");
    let earlier = at("2026-09-21T00:00:00Z");
    commit(
        &repo,
        MarketId::Kr,
        &[
            row(MarketId::Kr, "kr_mkt_fear_greed_kospi_daily", earlier, 40.0),
            // Restated without a value: the instant leaves the series instead of showing 40.0.
            FeatureRow {
                feature_version: "2.0.0",
                value: None,
                sample_n: None,
                quality: "MISSING",
                available_at_ns: earlier + HOUR,
                ..row(MarketId::Kr, "kr_mkt_fear_greed_kospi_daily", earlier, 0.0)
            },
            row(MarketId::Kr, "kr_mkt_fear_greed_kospi_daily", day, 52.1),
            // The restatement arrives later (as it does in the lake), so an earliest-receipt
            // preference ahead of the version would pick the old value.
            FeatureRow {
                feature_version: "2.0.0",
                available_at_ns: day + HOUR,
                ..row(MarketId::Kr, "kr_mkt_fear_greed_kospi_daily", day, 48.3)
            },
        ],
        0,
    );
    let data = built(&repo, at("2026-09-22T03:00:00Z"));
    let kr = &data["markets"]["KR"];
    assert_eq!(kr["latest"]["kr_mkt_fear_greed_kospi_daily"]["value"], 48.3);
    let points = kr["series"]["kr_mkt_fear_greed_kospi_daily"]["points"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(
        points.len(),
        1,
        "one point per instant, none where the restatement has no value"
    );
    assert_eq!(points[0][1], 48.3, "the restated method's value");
}

#[test]
fn pre_open_expectations_stand_until_the_open() {
    let repo = Repo::new("preopen");
    let preopen_at = at("2026-09-22T23:45:00Z"); // Wed 08:45 KST
    commit(
        &repo,
        MarketId::Kr,
        &[FeatureRow {
            value_kind: "RATIO",
            ..row(
                MarketId::Kr,
                "kr_preopen_kospi_exp_change_pct",
                preopen_at,
                2.0,
            )
        }],
        0,
    );
    let mut lake = LakeFeatures::new(&repo.0);
    let stale_at = |lake: &mut LakeFeatures, now: &str| {
        lake.refresh(at(now) / 1_000);
        market_context(lake, at(now) / 1_000).data["markets"]["KR"]["latest"]
            ["kr_preopen_kospi_exp_change_pct"]["stale"]
            .clone()
    };
    assert_eq!(stale_at(&mut lake, "2026-09-22T23:55:00Z"), false, "08:55");
    assert_eq!(stale_at(&mut lake, "2026-09-23T00:00:00Z"), true, "09:00");
}

#[test]
fn a_moved_generation_is_read_again_and_months_are_one_year() {
    let repo = Repo::new("moved");
    let a_year_ago = NOW_NS - 360 * 24 * HOUR;
    let too_old = NOW_NS - 400 * 24 * HOUR;
    // The latest value and the months read: a US value under the age rule.
    commit(
        &repo,
        MarketId::Us,
        &[row(MarketId::Us, VIX, a_year_ago, 21.0)],
        0,
    );
    commit(
        &repo,
        MarketId::Us,
        &[row(MarketId::Us, VIX, too_old, 30.0)],
        0,
    );
    let first = row(MarketId::Us, VIX, NOW_NS - 3 * HOUR, 17.32);
    commit(&repo, MarketId::Us, &[first], 0);
    // The series over the same months: a KR daily gauge (a series is built whatever the age).
    let vkospi = "kr_mkt_vkospi";
    commit(
        &repo,
        MarketId::Kr,
        &[row(MarketId::Kr, vkospi, a_year_ago, 56.77)],
        0,
    );
    commit(
        &repo,
        MarketId::Kr,
        &[row(MarketId::Kr, vkospi, too_old, 50.0)],
        0,
    );
    commit(
        &repo,
        MarketId::Kr,
        &[row(MarketId::Kr, vkospi, NOW_NS - 3 * HOUR, 34.69)],
        0,
    );

    let mut lake = LakeFeatures::new(&repo.0);
    lake.refresh(NOW_NS / 1_000);
    let data = market_context(&lake, NOW_NS / 1_000).data;
    let us = &data["markets"]["US"];
    assert_eq!(
        us["partitions_read"], 2,
        "the current month and the twelve before it"
    );
    assert_eq!(us["latest"][VIX]["value"], 17.32);
    assert_eq!(us["state"]["health"], "LIVE");
    let kr = &data["markets"]["KR"];
    assert_eq!(kr["partitions_read"], 2);
    let series = &kr["series"][vkospi];
    assert_eq!(series["points"].as_array().unwrap().len(), 2);
    assert_eq!(
        series["percentile"], 50.0,
        "34.69 is the lower of 56.77 and 34.69"
    );

    // The collector appends a newer reading: the same reader sees it on the next refresh.
    let second = row(MarketId::Us, VIX, NOW_NS - HOUR, 18.0);
    commit(&repo, MarketId::Us, &[first, second], 1);
    lake.refresh(NOW_NS / 1_000);
    let data = market_context(&lake, NOW_NS / 1_000).data;
    assert_eq!(data["markets"]["US"]["latest"][VIX]["value"], 18.0);
}

#[test]
fn an_untrusted_partition_is_unreadable_not_empty() {
    let repo = Repo::new("quarantine");
    commit(
        &repo,
        MarketId::Kr,
        &[row(MarketId::Kr, "kr_mkt_vkospi", NOW_NS - HOUR, 42.98)],
        0,
    );
    // Damage the committed Parquet file: the sha256 check quarantines it.
    let parquet = find_parquet(&repo.lake()).expect("a committed parquet file");
    let mut damaged = fs::read(&parquet).expect("read parquet");
    let middle = damaged.len() / 2;
    damaged[middle] ^= 0xFF;
    fs::write(&parquet, damaged).expect("damage");

    let mut lake = LakeFeatures::new(&repo.0);
    lake.refresh(NOW_NS / 1_000);
    let output = market_context(&lake, NOW_NS / 1_000);
    let kr_file = output
        .files
        .iter()
        .find(|file| file.name == "lake_features_kr")
        .unwrap();
    assert_eq!(format!("{:?}", kr_file.status), "Unreadable");
    assert!(kr_file.blank_reason.as_deref().unwrap().contains("period="));
    let kr = &output.data["markets"]["KR"];
    assert_eq!(kr["state"]["status"], "MISSING");
    assert_eq!(kr["state"]["health"], "BROKEN");
}

fn find_parquet(dir: &Path) -> Option<PathBuf> {
    for entry in fs::read_dir(dir).ok()? {
        let path = entry.ok()?.path();
        if path.is_dir() {
            if let Some(found) = find_parquet(&path) {
                return Some(found);
            }
        } else if path.extension().is_some_and(|ext| ext == "parquet") {
            return Some(path);
        }
    }
    None
}

// ── the index strip's lake closes (VIX, the USD/KRW fallback) ──────────────

/// `ui.index_strip.v1` over an empty repository (no export, so `fx_live` has no rate) and the
/// lake under the same root, refreshed at `now_ns`.
fn strip_at(repo: &Repo, now_ns: i64) -> serde_json::Value {
    strip_with(repo, now_ns, None)
}

/// [`strip_at`] with the US lake `D1` closes the atlas read (`us_d1`).
fn strip_with(repo: &Repo, now_ns: i64, us_d1: Option<&Series>) -> serde_json::Value {
    let now_us = now_ns / 1_000;
    let mut importer = Importer::new(repo.0.as_path());
    importer.poll_at(now_us);
    let mut lake = LakeFeatures::new(&repo.0);
    lake.refresh(now_us);
    let ctx = Context::new(&importer, &FixedProcess::gone(), now_us);
    let output = index_strip(&ctx, &lake, us_d1);
    // SB-52: every null the strip publishes carries its reason.
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&output.data);
    assert!(
        unreasoned.is_empty(),
        "index_strip: null without a reason at {unreasoned:?}"
    );
    let files: Vec<String> = output
        .files
        .iter()
        .filter(|file| file.name.starts_with("lake_"))
        .map(|file| format!("{}={:?}", file.name, file.status))
        .collect();
    serde_json::json!({"data": output.data, "lake_files": files})
}

fn strip_item<'a>(strip: &'a serde_json::Value, key: &str) -> &'a serde_json::Value {
    strip["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["key"] == key)
        .unwrap_or_else(|| panic!("no item {key}"))
}

/// VIX and — while `fx_live` has no rate — USD/KRW are the lake's daily closes (KIS
/// `FHKST03030100` through `kis_observe`): the latest close known by its market-local trade date
/// (`as_of` null), its change against the previous close, `CLOSE`; without a previous close the
/// moves are blank and say why; without a row each item is `MISSING` and names the feature.
#[test]
fn the_index_strip_reads_vix_and_the_usdkrw_fallback_from_the_lake() {
    let repo = Repo::new("strip");
    let vix_id = "us_idx_vix_ovrs_nmix_prpr";
    let fx_id = "kr_fx_fx_krw_ovrs_nmix_prpr";

    // Nothing written yet: each names its feature and why it is absent.
    let empty = strip_at(&repo, NOW_NS);
    let vix = strip_item(&empty, "VIX");
    assert_eq!(vix["status"], "MISSING");
    assert_eq!(
        vix["blank_reason"],
        "VIX 일봉 없음(미장 시장 지표가 아직 수집되지 않음 — 수집 작업이 아직 기록을 남기지 않음) · lake features MKT:US us_idx_vix_ovrs_nmix_prpr"
    );
    assert_eq!(vix["spark"], serde_json::Value::Null);
    assert_eq!(vix["spark_blank_reason"]["code"], "NOT_READY");
    let fx = strip_item(&empty, "USDKRW");
    assert_eq!(fx["status"], "MISSING");
    let fx_reason = fx["blank_reason"].as_str().unwrap();
    assert!(fx_reason.starts_with("화면 데이터 "), "{fx_reason}");
    assert!(
        fx_reason.ends_with(
            " · USD/KRW 일봉 없음(국장 시장 지표가 아직 수집되지 않음 — 수집 작업이 아직 기록을 남기지 않음) · lake features MKT:KR kr_fx_fx_krw_ovrs_nmix_prpr"
        ),
        "{fx_reason}"
    );

    // One close each: the value and its date, no move. 2026-09-23 09:30 EDT / 09:00 KST.
    let vix_sep22 = at("2026-09-22T13:30:00Z");
    let vix_sep23 = at("2026-09-23T13:30:00Z");
    let fx_sep22 = at("2026-09-22T00:00:00Z");
    let fx_sep23 = at("2026-09-23T00:00:00Z");
    // A US row from another family: the US partition exists, so VIX is "not written yet".
    let cot = row(
        MarketId::Us,
        "cot_001602_noncommercial_long",
        NOW_NS - HOUR,
        1000.0,
    );
    commit(&repo, MarketId::Us, &[cot], 0);
    let vix_reason = strip_item(&strip_at(&repo, NOW_NS), "VIX")["blank_reason"].clone();
    assert_eq!(
        vix_reason,
        "VIX 일봉 미적재 — kis_obs_us(08:10 KST 화–토)가 아직 쓰지 않음(설치 뒤 첫 실행부터 적재) · lake features MKT:US us_idx_vix_ovrs_nmix_prpr"
    );
    commit(
        &repo,
        MarketId::Us,
        &[cot, row(MarketId::Us, vix_id, vix_sep23, 17.32)],
        1,
    );
    commit(
        &repo,
        MarketId::Kr,
        &[row(MarketId::Kr, fx_id, fx_sep23, 1390.25)],
        0,
    );
    let single = strip_at(&repo, NOW_NS);
    let vix = strip_item(&single, "VIX");
    assert_eq!(vix["value"], 17.32);
    assert_eq!(vix["status"], "CLOSE");
    assert_eq!(vix["trade_date"], "2026-09-23");
    assert_eq!(vix["as_of"], serde_json::Value::Null);
    assert_eq!(vix["as_of_blank_reason"]["code"], "NOT_APPLICABLE");
    assert_eq!(vix["change"], serde_json::Value::Null);
    assert_eq!(vix["change_blank_reason"]["code"], "NOT_READY");
    assert_eq!(vix["change_pct_blank_reason"]["code"], "NOT_READY");
    let fx = strip_item(&single, "USDKRW");
    assert_eq!(fx["value"], 1390.25);
    assert_eq!(fx["change_basis"], serde_json::Value::Null);
    assert_eq!(fx["change_basis_blank_reason"]["code"], "NOT_READY");

    // Two closes each: the change against the previous close (VIX 2/2 digits, USD/KRW 4/2 as
    // `fx_live` rounds).
    commit(
        &repo,
        MarketId::Us,
        &[
            cot,
            row(MarketId::Us, vix_id, vix_sep22, 16.0),
            row(MarketId::Us, vix_id, vix_sep23, 17.32),
        ],
        2,
    );
    commit(
        &repo,
        MarketId::Kr,
        &[
            row(MarketId::Kr, fx_id, fx_sep22, 1385.1),
            row(MarketId::Kr, fx_id, fx_sep23, 1390.25),
        ],
        1,
    );
    let both = strip_at(&repo, NOW_NS);
    let vix = strip_item(&both, "VIX");
    assert_eq!(vix["value"], 17.32);
    assert_eq!(vix["change"], 1.32);
    assert_eq!(vix["change_pct"], 8.25);
    assert_eq!(vix["status"], "CLOSE");
    assert_eq!(vix["market"], "US");
    assert_eq!(vix["kind"], "VOLATILITY");
    assert_eq!(vix["change_basis"], serde_json::Value::Null);
    assert_eq!(vix["change_basis_blank_reason"]["code"], "NOT_APPLICABLE");
    assert_eq!(vix["session"], serde_json::Value::Null);
    assert_eq!(
        vix["source"],
        "lake features.v1 MKT:US us_idx_vix_ovrs_nmix_prpr (KIS FHKST03030100 N/VIX 일봉)"
    );
    let fx = strip_item(&both, "USDKRW");
    assert_eq!(fx["value"], 1390.25);
    assert_eq!(fx["change"], 5.15);
    assert_eq!(fx["change_pct"], 0.37);
    assert_eq!(fx["change_basis"], "PREV_CLOSE");
    assert_eq!(fx["status"], "CLOSE");
    assert_eq!(fx["trade_date"], "2026-09-23");
    assert_eq!(fx["as_of"], serde_json::Value::Null);
    assert_eq!(
        fx["source"],
        "lake features.v1 MKT:KR kr_fx_fx_krw_ovrs_nmix_prpr (KIS FHKST03030100 X/FX@KRW 일봉)"
    );
    // The small charts are the same lake closes, by trade date — the item's value is the last
    // close already, so no point of its own is added.
    assert_eq!(
        vix["spark"],
        serde_json::json!({
            "points": [
                {"date": "2026-09-22", "value": 16.0, "kind": "CLOSE"},
                {"date": "2026-09-23", "value": 17.32, "kind": "CLOSE"}
            ],
            "source": "lake features.v1 MKT:US us_idx_vix_ovrs_nmix_prpr"
        })
    );
    assert_eq!(
        fx["spark"]["points"],
        serde_json::json!([
            {"date": "2026-09-22", "value": 1385.1, "kind": "CLOSE"},
            {"date": "2026-09-23", "value": 1390.25, "kind": "CLOSE"}
        ])
    );
    // Past ui.market_context.v1's age rule for the same feature (36 h): STALE with the date,
    // never an old close shown as current.
    let later = strip_at(&repo, NOW_NS + 3 * 24 * HOUR);
    for key in ["VIX", "USDKRW"] {
        let item = strip_item(&later, key);
        assert_eq!(item["status"], "STALE", "{key}: {item:#}");
        let reason = item["blank_reason"].as_str().unwrap();
        assert!(reason.contains("lake 일봉 2026-09-23"), "{reason}");
        assert!(reason.contains("36시간 기준"), "{reason}");
    }
    // The live blank stays in the row so the desk shows why the live rate is missing.
    let fx_reason = fx["blank_reason"].as_str().unwrap();
    assert!(
        fx_reason.starts_with(
            "일별 · 2026-09-23 — 실시간 환율 없음, lake 일봉 종가로 대신함(화면 데이터 "
        ),
        "{fx_reason}"
    );
    assert_eq!(
        both["lake_files"],
        serde_json::json!(["lake_features_us=Ok", "lake_features_kr=Ok"])
    );
}

/// SPY · QQQ · DIA small charts are the US lake `D1` closes the atlas read: the last 20 knowable
/// closes, oldest first (the highest revision of a day; a bar not available yet is no point).
/// Before the atlas read the lake, and for a symbol it holds no knowable row of, the chart is
/// blank and says why; the night axis has no daily history at all.
#[test]
fn the_index_strip_small_charts_read_the_us_lake_daily_bars() {
    let repo = Repo::new("strip-us-d1");
    let bar = |date: u32, close: i64, pit_ns: i64, revision: u32| DailyClose {
        date,
        close,
        scale: 2,
        pit_ns,
        healthy: true,
        revision,
    };
    let known = NOW_NS - 30 * 24 * HOUR;
    let mut spy: Vec<DailyClose> = (1..=25u32)
        .map(|day| bar(20_260_800 + day, 50_000 + i64::from(day) * 100, known, 0))
        .collect();
    spy.push(bar(20_260_825, 99_999, NOW_NS - HOUR, 1));
    let mut series = Series::new();
    series.insert("SPY".to_string(), spy);
    series.insert(
        "QQQ".to_string(),
        vec![bar(20_260_825, 40_000, NOW_NS + HOUR, 0)],
    );
    let strip = strip_with(&repo, NOW_NS, Some(&series));
    let spy = strip_item(&strip, "US_SPY");
    let points = spy["spark"]["points"].as_array().unwrap();
    assert_eq!(points.len(), 20);
    assert_eq!(
        points[0],
        serde_json::json!({"date": "2026-08-06", "value": 506.0, "kind": "CLOSE"})
    );
    assert_eq!(
        points[19],
        serde_json::json!({"date": "2026-08-25", "value": 999.99, "kind": "CLOSE"})
    );
    assert_eq!(
        spy["spark"]["source"],
        "data/lake/canonical/bars market=US tf=D1 SPY"
    );
    for key in ["US_QQQ", "US_DIA"] {
        let item = strip_item(&strip, key);
        assert_eq!(item["spark"], serde_json::Value::Null, "{key}");
        assert_eq!(item["spark_blank_reason"]["code"], "NOT_READY", "{key}");
        let why = item["spark_blank_reason"]["text"].as_str().unwrap();
        assert!(why.contains("행이 없음 — 일봉 적재 전"), "{key}: {why}");
    }
    // Before the atlas read the lake, and after it read no US daily month, the reason is one and
    // the same — the strip does not change (and republish) when the atlas first reads an empty lake.
    let first = strip_at(&repo, NOW_NS);
    let why = strip_item(&first, "US_SPY")["spark_blank_reason"].clone();
    assert!(
        why["text"]
            .as_str()
            .unwrap()
            .contains("미장 lake 일봉을 아직 읽지 못함"),
        "{why}"
    );
    let empty = Series::new();
    let read_empty = strip_with(&repo, NOW_NS, Some(&empty));
    assert_eq!(strip_item(&read_empty, "US_SPY")["spark_blank_reason"], why);
    assert_eq!(first["data"], read_empty["data"]);
    for key in ["KR_NIGHT_FUTURES", "KR200_PERP", "KR_FEAR_GREED"] {
        let item = strip_item(&first, key);
        assert_eq!(item["spark"], serde_json::Value::Null, "{key}");
        assert_eq!(
            item["spark_blank_reason"]["code"], "NOT_APPLICABLE",
            "{key}"
        );
    }
}

// ── golden (the desk's FIXTURE mode and vitest read it) ─────────────────────

/// `2026-09-23T03:02:00Z` — the other surface goldens' `now_a` (12:02 KST).
const NOW_A_NS: i64 = 1_790_132_520_000_000_000;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/legacy")
}

fn golden(name: &str, actual: &serde_json::Value) {
    let path = fixtures().join("golden").join(format!("{name}.json"));
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, serde_json::to_string_pretty(actual).unwrap() + "\n").unwrap();
        return;
    }
    let text = fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} — run with STOCK_HOST_UPDATE_GOLDEN=1 and review it",
            path.display()
        )
    });
    let expected: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(actual, &expected, "golden {name} differs");
}

fn at(iso: &str) -> i64 {
    stock_host::legacy_import::py::parse_iso_text(iso).unwrap() * 1_000
}

/// Fixture values (breadth, VKOSPI, the intraday prints and the pre-open expectation
/// are the shapes the KIS probe returned on 2026-09-24; the KOSPI fear-greed scores and
/// the CNN components are fictional): the trading-day verdict for 2026-09-23, KR
/// breadth, prints and the real-time KOSPI fear-greed five minutes old, its daily
/// series three sessions with the components of the last one (and a breadth score
/// from the day before, which is not that day's), VKOSPI three sessions, the
/// pre-open expectation from 08:45
/// KST (stale by noon); US: the KIS VIX close of 2026-09-22 and the stored CNN rows (two
/// daily points, the current reading, components at their own timestamp) the reader now
/// leaves out (collection removed 2026-10-18, source-terms addendum C5).
#[test]
fn golden_market_context_now_a() {
    let repo = Repo::new("golden");
    let breadth_at = at("2026-09-23T02:57:00Z");
    let kr_counts = [
        ("kr_breadth_kospi_adv", 311),
        ("kr_breadth_kospi_dec", 548),
        ("kr_breadth_kospi_unch", 55),
        ("kr_breadth_kospi_limit_up", 0),
        ("kr_breadth_kospi_limit_down", 0),
        ("kr_breadth_kosdaq_adv", 856),
        ("kr_breadth_kosdaq_dec", 786),
        ("kr_breadth_kosdaq_unch", 94),
        ("kr_breadth_kosdaq_limit_up", 4),
        ("kr_breadth_kosdaq_limit_down", 0),
    ];
    let mut kr: Vec<FeatureRow<'static>> = kr_counts
        .iter()
        .map(|(id, n)| count(id, breadth_at, *n))
        .collect();
    kr.push(FeatureRow {
        value_kind: "RATIO",
        sample_n: Some(859),
        ..row(
            MarketId::Kr,
            "kr_breadth_kospi_adv_ratio",
            breadth_at,
            311.0 / 859.0,
        )
    });
    kr.push(FeatureRow {
        value_kind: "RATIO",
        sample_n: Some(1642),
        ..row(
            MarketId::Kr,
            "kr_breadth_kosdaq_adv_ratio",
            breadth_at,
            856.0 / 1642.0,
        )
    });
    for (day, close) in [
        ("2026-09-18T00:00:00Z", 43.56),
        ("2026-09-21T00:00:00Z", 42.99),
        ("2026-09-22T00:00:00Z", 42.42),
    ] {
        kr.push(row(MarketId::Kr, "kr_mkt_vkospi", at(day), close));
    }
    kr.push(row(
        MarketId::Kr,
        "kr_mkt_kospi",
        at("2026-09-22T00:00:00Z"),
        7017.91,
    ));
    let preopen_at = at("2026-09-22T23:45:00Z");
    kr.push(FeatureRow {
        value_kind: "RATIO",
        ..row(
            MarketId::Kr,
            "kr_preopen_kospi_exp_change_pct",
            preopen_at,
            2.0,
        )
    });
    kr.push(count("kr_preopen_kospi_exp_adv", preopen_at, 507));
    kr.push(count("kr_preopen_kospi_exp_dec", preopen_at, 169));
    kr.push(count("kr_mkt_open_day", at("2026-09-22T15:00:00Z"), 1));
    kr.push(row(MarketId::Kr, "kr_mkt_kospi_last", breadth_at, 7080.92));
    kr.push(row(MarketId::Kr, "kr_mkt_vkospi_last", breadth_at, 42.98));
    for (id, change) in [
        ("kr_mkt_kospi_last_change_pct", 0.90),
        ("kr_mkt_vkospi_last_change_pct", 1.32),
    ] {
        kr.push(FeatureRow {
            value_kind: "RATIO",
            ..row(MarketId::Kr, id, breadth_at, change)
        });
    }
    for (day, change) in [
        ("2026-09-18T00:00:00Z", 1.26),
        ("2026-09-21T00:00:00Z", -1.31),
        ("2026-09-22T00:00:00Z", -1.33),
    ] {
        kr.push(FeatureRow {
            value_kind: "RATIO",
            ..row(MarketId::Kr, "kr_mkt_vkospi_change_pct", at(day), change)
        });
    }
    kr.push(FeatureRow {
        value_kind: "PRICE",
        value: None,
        value_raw: Some(104_395),
        value_scale: Some(0),
        ..row(MarketId::Kr, "kr_mkt_ktb10y_etf_last", breadth_at, 0.0)
    });
    kr.push(FeatureRow {
        sample_n: Some(5),
        ..row(MarketId::Kr, "kr_mkt_fear_greed_kospi", breadth_at, 38.38)
    });
    for (id, score) in [
        ("kr_mkt_fear_greed_kospi_momentum", 44.8),
        ("kr_mkt_fear_greed_kospi_strength", 55.1),
        ("kr_mkt_fear_greed_kospi_breadth", 36.2),
        ("kr_mkt_fear_greed_kospi_volatility", 12.9),
        ("kr_mkt_fear_greed_kospi_safe_haven", 42.9),
    ] {
        kr.push(row(MarketId::Kr, id, breadth_at, score));
    }
    for (day, score) in [
        ("2026-09-18T00:00:00Z", 41.2),
        ("2026-09-21T00:00:00Z", 39.5),
        ("2026-09-22T00:00:00Z", 40.1),
    ] {
        kr.push(FeatureRow {
            sample_n: Some(4),
            ..row(
                MarketId::Kr,
                "kr_mkt_fear_greed_kospi_daily",
                at(day),
                score,
            )
        });
    }
    for (id, day, score) in [
        (
            "kr_mkt_fear_greed_kospi_daily_momentum",
            "2026-09-22T00:00:00Z",
            46.0,
        ),
        (
            "kr_mkt_fear_greed_kospi_daily_strength",
            "2026-09-22T00:00:00Z",
            58.4,
        ),
        (
            "kr_mkt_fear_greed_kospi_daily_volatility",
            "2026-09-22T00:00:00Z",
            15.2,
        ),
        (
            "kr_mkt_fear_greed_kospi_daily_safe_haven",
            "2026-09-22T00:00:00Z",
            40.8,
        ),
        (
            "kr_mkt_fear_greed_kospi_daily_breadth",
            "2026-09-21T00:00:00Z",
            30.0,
        ),
    ] {
        kr.push(row(MarketId::Kr, id, at(day), score));
    }
    // Two UTC months: the September rows and nothing else — one commit.
    commit(&repo, MarketId::Kr, &kr, 0);

    let mut us = vec![
        row(
            MarketId::Us,
            "us_mkt_fear_greed_cnn",
            at("2026-09-21T00:00:00Z"),
            31.2,
        ),
        row(
            MarketId::Us,
            "us_mkt_fear_greed_cnn",
            at("2026-09-22T00:00:00Z"),
            35.23,
        ),
        row(
            MarketId::Us,
            "us_mkt_fear_greed_cnn",
            at("2026-09-22T23:02:03Z"),
            34.69,
        ),
    ];
    let component_at = at("2026-09-22T20:36:22Z");
    for (id, score) in [
        ("us_mkt_fear_greed_cnn_momentum", 31.8),
        ("us_mkt_fear_greed_cnn_strength", 12.4),
        ("us_mkt_fear_greed_cnn_breadth", 22.0),
        ("us_mkt_fear_greed_cnn_put_call", 48.6),
        ("us_mkt_fear_greed_cnn_volatility", 30.1),
        ("us_mkt_fear_greed_cnn_junk_bond", 41.7),
        ("us_mkt_fear_greed_cnn_safe_haven", 55.2),
    ] {
        us.push(row(MarketId::Us, id, component_at, score));
    }
    us.push(row(MarketId::Us, VIX, at("2026-09-22T13:30:00Z"), 16.0));
    commit(&repo, MarketId::Us, &us, 0);

    let mut lake = LakeFeatures::new(&repo.0);
    lake.refresh(NOW_A_NS / 1_000);
    let output = market_context(&lake, NOW_A_NS / 1_000);
    let files: Vec<serde_json::Value> = output
        .files
        .iter()
        .map(|file| {
            serde_json::json!({
                "name": file.name, "path": file.path,
                "status": file.status.code(), "blank_reason": file.blank_reason,
            })
        })
        .collect();
    let kr = &output.data["markets"]["KR"];
    assert_eq!(
        kr["latest"]["kr_preopen_kospi_exp_adv"]["stale"], true,
        "08:45 KST by noon"
    );
    assert_eq!(kr["latest"]["kr_breadth_kospi_adv"]["stale"], false);
    assert_eq!(kr["latest"]["kr_mkt_fear_greed_kospi"]["stale"], false);
    assert_eq!(
        kr["latest"]["kr_mkt_fear_greed_kospi"]["market_closed"],
        false
    );
    assert_eq!(
        kr["series"]["kr_mkt_fear_greed_kospi_daily"]["window_points"],
        3
    );
    // The stale pre-open expectation and the day-before daily breadth component do
    // not count: everything that should be current is.
    assert_eq!(kr["state"]["health"], "LIVE");
    assert_eq!(output.data["markets"]["US"]["state"]["health"], "LIVE");
    // The stored CNN rows leave `latest` and the series and count in neither health nor
    // `as_of`; the VIX close is the counted US value.
    let us = &output.data["markets"]["US"];
    let us_latest = us["latest"].as_object().unwrap();
    assert_eq!(us_latest.keys().collect::<Vec<_>>(), [VIX]);
    assert_eq!(us["latest_omitted"][0]["prefix"], "us_mkt_fear_greed_cnn");
    assert_eq!(us["latest_omitted"][0]["count"], 8);
    assert_eq!(us["series"], serde_json::json!({}));
    // SB-52: every null of the model carries its reason — a count has no float `value`, a ratio
    // no `value_raw`, a session-bound or daily rule no minute limit, one point no change.
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&output.data);
    assert!(
        unreasoned.is_empty(),
        "market_context: null without a reason at {unreasoned:?}"
    );
    assert_eq!(
        kr["latest"]["kr_breadth_kospi_adv"]["value_blank_reason"]["code"],
        "NOT_APPLICABLE"
    );
    assert_eq!(
        kr["series"]["kr_mkt_kospi"]["change_blank_reason"]["code"],
        "NOT_READY"
    );
    golden(
        "market_context_now_a",
        &serde_json::json!({"data": output.data, "files": files}),
    );
}
