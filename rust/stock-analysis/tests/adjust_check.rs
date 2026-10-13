//! DAT-13 `adjust-breaks` measurement (`stock_analysis::adjust_check`): a stored break a ledger
//! factor accounts for is explained, one without an action stays, a factor on a series that did
//! not break is reported as an introduced cut, an unmapped series keeps its breaks; and the ledger
//! reader goes through the committed `corporate_actions.v1` rows.

use std::path::PathBuf;

use stock_analysis::adjust_check::{MeasureInputs, load_actions, measure};
use stock_analysis::bars::{BarsLoad, RawBar};
use stock_data::adjust::{AsOf, Knowable, Ratio, RawAction, ReplayMode, ResolveConfig};
use stock_domain::canonical::{CorporateActionKind, CorporateActionRow, corporate_actions_batch};
use stock_domain::market::MarketId;
use stock_domain::quality::Quality;
use stock_lake::commit::{CommitRequest, commit_partition};

const DAY_NS: i64 = 86_400_000_000_000;
/// 2024-01-01 as days since 1970-01-01.
const START: i64 = 19_723;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sa-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A gentle daily walk of `n` weekdays (KR labels = 00:00 UTC of the session date); from
/// `split_at` on every price is halved (a 2:1 split the stored series still carries).
fn walk(n: usize, seed: u64, split_at: Option<usize>) -> Vec<RawBar> {
    let mut state = seed;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as i64
    };
    let mut close = 20_000i64;
    let mut out = Vec::with_capacity(n);
    let mut day = START;
    for i in 0..n {
        while (day + 3).rem_euclid(7) >= 5 {
            day += 1;
        }
        let open = close;
        close = (close + next() % 201 - 100).max(2_000);
        let high = open.max(close) + next() % 50;
        let low = (open.min(close) - next() % 50).max(1);
        let f = if split_at.is_some_and(|s| i >= s) {
            2
        } else {
            1
        };
        out.push(RawBar {
            ts_ns: day * DAY_NS,
            open: open / f,
            high: high / f,
            low: low / f,
            close: close / f,
            volume: 1 + next() % 10_000,
            official_value: None,
            available_ns: day * DAY_NS + DAY_NS / 2,
            revision: 1,
            scale: 0,
            source: 0,
        });
        day += 1;
    }
    out
}

fn day_of(bars: &[RawBar], index: usize) -> i32 {
    i32::try_from(bars[index].ts_ns / DAY_NS).expect("date32")
}

fn split(instrument: &str, ex_date: i32) -> RawAction {
    RawAction {
        action_row_id: format!("ksd:{instrument}:SPLIT:r0"),
        action_id: format!("ksd:{instrument}"),
        instrument_id: instrument.to_string(),
        kind: CorporateActionKind::Split,
        ex_date: Some(ex_date),
        record_date: None,
        ratio: Some(Ratio::new(2, 1).expect("ratio")),
        cash: None,
        knowable: Knowable::At(0),
        ingested_at_ns: 0,
        source_id: "kis_ksd".to_string(),
        source_revision: "fixture".to_string(),
        revision: 0,
        supersedes: None,
        quality: Quality::Degraded,
    }
}

#[test]
fn a_ledger_factor_explains_its_break_and_nothing_else() {
    let explained = walk(400, 11, Some(300));
    let unexplained = walk(400, 22, Some(200));
    let wrong = walk(400, 33, None);
    let unmapped = walk(400, 44, Some(100));
    let actions = vec![
        split("KR-000000100", day_of(&explained, 300)),
        split("KR-000000300", day_of(&wrong, 250)),
        split("KR-000000999", day_of(&wrong, 10)),
    ];
    let mut load = BarsLoad {
        sources: vec!["krx_openapi".to_string()],
        ..BarsLoad::default()
    };
    for (symbol, bars) in [
        ("000100", explained),
        ("000200", unexplained),
        ("000300", wrong),
        ("999999", unmapped),
    ] {
        load.series.insert(symbol.to_string(), bars);
    }
    let instrument_of = |symbol: &str, _at: i64| -> Option<String> {
        matches!(symbol, "000100" | "000200" | "000300").then(|| format!("KR-000{symbol}"))
    };
    let raw_print = |_source: &str| Some(false);
    let report = measure(
        &load,
        &MeasureInputs {
            market: MarketId::Kr,
            migrated: &raw_print,
            instrument_of: &instrument_of,
            actions: &actions,
            verdicts: &[],
            as_of: AsOf {
                at_ns: i64::MAX,
                market_date: 30_000,
                mode: ReplayMode::IdealPit,
            },
            config: ResolveConfig::default(),
            sample_limit: 5,
        },
    )
    .expect("measure");

    assert_eq!(
        (report.series, report.mapped_series, report.unmapped_series),
        (4, 3, 1)
    );
    assert_eq!(report.bars, 1600);
    assert_eq!(report.stored_breaks.total, 3);
    assert_eq!(report.stored_breaks.raw, 3);
    assert_eq!(report.explained.total, 1);
    assert!((report.explained_ratio - 1.0 / 3.0).abs() < 1e-12);
    assert_eq!(
        report.remaining_by_reason.get("UNEXPLAINED_BREAK"),
        Some(&2),
        "{:?}",
        report.remaining_by_reason
    );
    // The factor on a series that never split cuts where the stored series was continuous.
    assert_eq!(
        report.introduced_by_reason.get("UNEXPLAINED_BREAK"),
        Some(&1),
        "{:?}",
        report.introduced_by_reason
    );
    assert_eq!(report.ledger_rows, 3);
    assert_eq!(
        report.ledger_rows_on_series, 2,
        "KR-000000999 has no series"
    );
    assert_eq!(
        report.actions_by_kind_status.get("SPLIT/SINGLE_SOURCE"),
        Some(&2)
    );
    assert_eq!(report.applied_actions, 2);
    let explained = &report.samples["explained"][0];
    assert_eq!(explained.symbol, "000100");
    assert_eq!(explained.instrument_id.as_deref(), Some("KR-000000100"));
    assert!((explained.close_ratio - 0.5).abs() < 0.05);
    let remaining: Vec<&str> = report.samples["remaining_raw"]
        .iter()
        .map(|s| s.symbol.as_str())
        .collect();
    assert_eq!(remaining, vec!["000200", "999999"]);
}

/// DAT-13d (2026-10-04: `adjust-breaks US` failed whole on JAGX): a series whose view cannot be
/// built — here a print of 10^15 that the 4 extra view decimals carry past `i64` on its own
/// basis — is counted (its stored breaks remain as `VIEW_FAILED`) and named, and every other
/// series is still measured.
#[test]
fn one_series_that_cannot_be_viewed_never_stops_the_market() {
    let explained = walk(400, 11, Some(300));
    let mut huge = walk(60, 7, None);
    for bar in &mut huge[30..31] {
        bar.open = 1_000_000_000_000_000;
        bar.high = 1_000_000_000_000_000;
        bar.low = 1_000_000_000_000_000;
        bar.close = 1_000_000_000_000_000;
    }
    let actions = vec![split("KR-000000100", day_of(&explained, 300))];
    let mut load = BarsLoad {
        sources: vec!["krx_openapi".to_string()],
        ..BarsLoad::default()
    };
    load.series.insert("000100".to_string(), explained);
    load.series.insert("000500".to_string(), huge);
    let instrument_of = |symbol: &str, _at: i64| Some(format!("KR-000{symbol}"));
    let raw_print = |_source: &str| Some(false);
    let report = measure(
        &load,
        &MeasureInputs {
            market: MarketId::Kr,
            migrated: &raw_print,
            instrument_of: &instrument_of,
            actions: &actions,
            verdicts: &[],
            as_of: AsOf {
                at_ns: i64::MAX,
                market_date: 30_000,
                mode: ReplayMode::IdealPit,
            },
            config: ResolveConfig::default(),
            sample_limit: 5,
        },
    )
    .expect("one series never fails the market");
    assert_eq!(report.series, 2);
    assert_eq!(
        report.failed_series.keys().collect::<Vec<_>>(),
        vec!["000500"]
    );
    assert!(report.failed_series["000500"].contains("out of range"));
    // Into and out of the 10^15 print: two stored breaks, kept in the count.
    assert_eq!(report.stored_breaks.total, 3);
    assert_eq!(report.remaining_by_reason.get("VIEW_FAILED"), Some(&2));
    assert_eq!(
        report.explained.total, 1,
        "000100's split is still explained"
    );
}

#[test]
fn an_action_not_yet_knowable_explains_nothing() {
    let bars = walk(120, 5, Some(60));
    let ex = day_of(&bars, 60);
    let mut late = split("KR-000000100", ex);
    // Known only after the view instant (IDEAL PIT): the break stays a break.
    late.knowable = Knowable::At(i64::MAX - 1);
    let mut load = BarsLoad {
        sources: vec!["krx_openapi".to_string()],
        ..BarsLoad::default()
    };
    load.series.insert("000100".to_string(), bars);
    let instrument_of = |_symbol: &str, _at: i64| Some("KR-000000100".to_string());
    let raw_print = |_source: &str| Some(false);
    let report = measure(
        &load,
        &MeasureInputs {
            market: MarketId::Kr,
            migrated: &raw_print,
            instrument_of: &instrument_of,
            actions: &[late],
            verdicts: &[],
            as_of: AsOf {
                at_ns: i64::MAX - 2,
                market_date: 30_000,
                mode: ReplayMode::IdealPit,
            },
            config: ResolveConfig::default(),
            sample_limit: 1,
        },
    )
    .expect("measure");
    assert_eq!(report.stored_breaks.total, 1);
    assert_eq!(report.explained.total, 0);
    assert!(report.actions_by_kind_status.is_empty());
}

#[test]
fn the_ledger_is_read_from_committed_corporate_actions() {
    let temp = TempDir::new("adjust-ledger");
    let root = temp.0.as_path();
    let row = CorporateActionRow {
        action_row_id: "kis_ksd:X:e0:SPLIT:r0",
        action_id: "kis_ksd:X:e0",
        record_kind: "RAW_EVENT",
        instrument_id: "KR-000000100",
        action_kind: "SPLIT",
        ex_date: Some(19_863),
        record_date: None,
        pay_date: None,
        ratio_num: Some(50),
        ratio_den: Some(1),
        cash_amount_raw: None,
        cash_amount_scale: None,
        currency: None,
        announced_at_ns: None,
        effective_at_ns: None,
        available_at_ns: Some(1_791_000_000_000_000_000),
        available_date: None,
        availability_policy: "EXACT",
        ingested_at_ns: 1_791_000_000_000_000_000,
        factor_price_num: None,
        factor_price_den: None,
        factor_qty_num: None,
        factor_qty_den: None,
        factor_policy_version: None,
        derived_from_action_id: None,
        source_id: "kis_ksd",
        source_revision: "fixture",
        revision: 0,
        supersedes: None,
        quality: "DEGRADED",
    };
    let batch = corporate_actions_batch(&[row]).expect("batch");
    commit_partition(&CommitRequest {
        root,
        dataset: "corporate_actions",
        partition: "market=KR/period=2024",
        batches: std::slice::from_ref(&batch),
        schema_version: stock_lake::schema::CORPORATE_ACTIONS_V1,
        key_columns: &["action_row_id"],
        expected_prev: 0,
        writer_id: "test",
        source_revisions: &["fixture".to_string()],
        heartbeat_rows: None,
    })
    .expect("commit");
    let actions = load_actions(root, MarketId::Kr).expect("ledger");
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].kind, CorporateActionKind::Split);
    assert_eq!(actions[0].ratio, Some(Ratio::new(50, 1).expect("ratio")));
    assert_eq!(actions[0].quality, Quality::Degraded);
    assert!(
        load_actions(root, MarketId::Us)
            .expect("no US ledger")
            .is_empty()
    );
}
