//! `plan/UI.md` §18.1 — the review attribution kernel on synthetic lots whose
//! every number is computable by hand: an initial stop that price then
//! reclaims, a TP1 followed by the break-even stop, TP1 → TP2 → the trail, a
//! time stop, a holding limit, a manual exit, a US raised stop (price scale 4)
//! and a US accumulate lot (no R — percent). Each expectation below is written
//! from the inputs, not read back from the output; the whole answer is also a
//! golden (`tests/fixtures/runtime/golden/review_attribution_kernel.json`,
//! `STOCK_HOST_UPDATE_GOLDEN=1` rewrites it).

use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{Datelike, NaiveDate, Weekday};
use serde_json::{Value, json};
use stock_data::bar::Bar;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_host::surface_http::runtime::attribution::kernel::{
    self, Bars, CandidateInput, EntryPath, Leg, NoTradeInput, Period, TradeInput,
};

const HOUR: i64 = 3_600_000_000_000;

fn f(raw: i64, scale: u8) -> Fixed {
    Fixed::new(raw, scale).unwrap()
}

/// Weekdays from 2026-09-01 (D0), so `day(n)` is the n-th session.
fn day(n: usize) -> NaiveDate {
    let mut d = NaiveDate::from_ymd_opt(2026, 9, 1).unwrap();
    let mut left = n;
    while left > 0 {
        d = d.succ_opt().unwrap();
        if !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
            left -= 1;
        }
    }
    d
}

/// 00:00 UTC of a date (KR 09:00 · US 20:00 the day before — used for KR) plus `hours`.
fn utc(d: NaiveDate, hours: i64) -> i64 {
    d.and_hms_opt(0, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap()
        + hours * HOUR
}

/// A KR bar labelled at the session open (00:00 UTC = 09:00 KST).
fn kr_bar(n: usize, o: i64, h: i64, l: i64, c: i64) -> Bar {
    Bar::new(utc(day(n), 0), f(o, 0), f(h, 0), f(l, 0), f(c, 0), 1_000).unwrap()
}

/// A US bar labelled at 13:30 UTC (09:30 EDT), prices at scale 4.
fn us_bar(n: usize, o: i64, h: i64, l: i64, c: i64) -> Bar {
    let ts = utc(day(n), 13) + HOUR / 2;
    Bar::new(ts, f(o, 4), f(h, 4), f(l, 4), f(c, 4), 1_000).unwrap()
}

fn kr_at(n: usize) -> i64 {
    utc(day(n), 1) // 10:00 KST
}

fn us_at(n: usize) -> i64 {
    utc(day(n), 14) // 10:00 EDT
}

fn leg(id: &str, qty: i64, price: Fixed, fee: Fixed, at: i64, cause: Option<&str>) -> Leg {
    Leg {
        fill_id: id.into(),
        intent_id: cause.map_or_else(|| format!("entry-{id}"), |c| format!("pm:lot:{c}:{at}")),
        qty: f(qty, 0),
        price: Some(price),
        fee,
        at_ns: Some(at),
        cause: cause.map(str::to_string),
    }
}

fn detector(code: &str) -> EntryPath {
    EntryPath {
        kind: "DETECTOR",
        code: code.into(),
        basis: "RECOMPUTED_D1",
        blank_reason: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn swing(
    id: &str,
    market: MarketId,
    instrument: &str,
    path: &str,
    buys: Vec<Leg>,
    sells: Vec<Leg>,
    realized: Fixed,
    fees: Fixed,
    stops: (Fixed, Fixed),
    per_share: Fixed,
    one_r: Fixed,
) -> TradeInput {
    TradeInput {
        position_id: format!("ACCT:{id}"),
        market,
        instrument_id: instrument.into(),
        display: json!({"symbol": instrument, "name": null, "name_blank_reason": "fixture"}),
        strategy_id: "S04_SWING_BREAKOUT".into(),
        package_version: "1.0.0".into(),
        candidate_id: Some(format!("cand-{id}")),
        path: detector(path),
        sleeve: Some("SWING".into()),
        currency: if market == MarketId::Kr { "KRW" } else { "USD" }.into(),
        closed: true,
        buys,
        sells,
        realized,
        fees,
        slippage: None,
        initial_stop: Some(stops.0),
        last_stop: Some(stops.1),
        initial_risk_1r: Some(one_r),
        per_share_risk: Some(per_share),
        runner_sessions: None,
        decision_times: false,
        notes: Vec::new(),
    }
}

struct Fixture {
    trades: Vec<TradeInput>,
    candidates: Vec<CandidateInput>,
    no_trades: Vec<NoTradeInput>,
    bars: Bars,
}

fn fixture() -> Fixture {
    let k = |raw| f(raw, 0);
    let mut bars: Bars = BTreeMap::new();

    // A · RECTANGLE · buy 10 @1000 (stop 950 → R 50/share, 1R 500), stopped
    // at 950 on D2; price reclaims 1000 on the 2nd session after.
    let mut a = vec![
        kr_bar(0, 1_000, 1_010, 990, 1_000),
        kr_bar(1, 1_000, 1_020, 960, 970),
        kr_bar(2, 970, 975, 940, 945),
        kr_bar(3, 950, 980, 945, 975),
        kr_bar(4, 975, 1_005, 970, 1_000),
    ];
    for n in 5..=12 {
        a.push(kr_bar(n, 1_000, 1_010, 990, 1_000));
    }
    bars.insert(("KR", "A".into()), a);
    let trade_a = swing(
        "A",
        MarketId::Kr,
        "A",
        "RECTANGLE",
        vec![leg("a-in", 10, k(1_000), k(5), kr_at(0), None)],
        vec![leg(
            "a-out",
            10,
            k(950),
            k(10),
            kr_at(2),
            Some("PROTECTIVE_STOP"),
        )],
        k(-515),
        k(15),
        (k(950), k(950)),
        k(50),
        k(500),
    );

    // B · RECTANGLE · buy 10 @1000, TP1 4 @1050 on D1, then the break-even
    // stop 6 @1000 on D3. Realized 4×50 − fees 12 = 188 → 0.376R.
    bars.insert(
        ("KR", "B".into()),
        vec![
            kr_bar(0, 1_000, 1_010, 995, 1_005),
            kr_bar(1, 1_005, 1_060, 1_000, 1_050),
            kr_bar(2, 1_050, 1_055, 1_010, 1_020),
            kr_bar(3, 1_020, 1_025, 995, 1_000),
        ],
    );
    let trade_b = swing(
        "B",
        MarketId::Kr,
        "B",
        "RECTANGLE",
        vec![leg("b-in", 10, k(1_000), k(5), kr_at(0), None)],
        vec![
            leg("b-tp1", 4, k(1_050), k(3), kr_at(1), Some("TAKE_PROFIT_1")),
            leg(
                "b-out",
                6,
                k(1_000),
                k(4),
                kr_at(3),
                Some("PROTECTIVE_STOP"),
            ),
        ],
        k(188),
        k(12),
        (k(950), k(1_000)),
        k(50),
        k(500),
    );

    // C · MOMENTUM_52W · buy 10 @2000 (stop 1900 → R 100, 1R 1000); TP1 4
    // @2100 (D2), TP2 3 @2200 (D4), trail 3 @2350 (D8); highest high 2500 (D7).
    // MFE 5R; average exit 2205 → capture 205/500 = 41%; realized 2030 → 2.03R.
    // After the TP2 sell (D4) the next ten sessions reach 2500 → +3R.
    let mut c = vec![
        kr_bar(0, 2_000, 2_020, 1_980, 2_010),
        kr_bar(1, 2_010, 2_060, 2_000, 2_050),
        kr_bar(2, 2_050, 2_110, 2_040, 2_100),
        kr_bar(3, 2_100, 2_150, 2_080, 2_140),
        kr_bar(4, 2_140, 2_210, 2_130, 2_200),
        kr_bar(5, 2_200, 2_300, 2_190, 2_290),
        kr_bar(6, 2_290, 2_420, 2_280, 2_400),
        kr_bar(7, 2_400, 2_500, 2_380, 2_420),
        kr_bar(8, 2_420, 2_430, 2_340, 2_350),
    ];
    for n in 9..=18 {
        c.push(kr_bar(n, 2_350, 2_380, 2_300, 2_360));
    }
    bars.insert(("KR", "C".into()), c);
    let trade_c = swing(
        "C",
        MarketId::Kr,
        "C",
        "MOMENTUM_52W",
        vec![leg("c-in", 10, k(2_000), k(10), kr_at(0), None)],
        vec![
            leg("c-tp1", 4, k(2_100), k(4), kr_at(2), Some("TAKE_PROFIT_1")),
            leg("c-tp2", 3, k(2_200), k(3), kr_at(4), Some("TAKE_PROFIT_2")),
            leg(
                "c-out",
                3,
                k(2_350),
                k(3),
                kr_at(8),
                Some("PROTECTIVE_STOP"),
            ),
        ],
        k(2_030),
        k(20),
        (k(1_900), k(2_300)),
        k(100),
        k(1_000),
    );

    // D · MOMENTUM_52W · buy 10 @1500 (stop 1440 → R 60, 1R 600); time stop
    // 10 @1505 on D5; ten sessions later the close is 1600 → +95/60 = 1.5833R.
    let mut d = vec![kr_bar(0, 1_500, 1_510, 1_490, 1_500)];
    for n in 1..=5 {
        d.push(kr_bar(n, 1_500, 1_512, 1_495, 1_505));
    }
    for n in 6..=15 {
        let close = if n == 15 { 1_600 } else { 1_550 };
        d.push(kr_bar(n, 1_540, 1_600, 1_530, close));
    }
    bars.insert(("KR", "D".into()), d);
    let trade_d = swing(
        "D",
        MarketId::Kr,
        "D",
        "MOMENTUM_52W",
        vec![leg("d-in", 10, k(1_500), k(7), kr_at(0), None)],
        vec![leg(
            "d-out",
            10,
            k(1_505),
            k(7),
            kr_at(5),
            Some("TIME_STOP"),
        )],
        k(36),
        k(14),
        (k(1_440), k(1_440)),
        k(60),
        k(600),
    );

    // E · MOMENTUM_52W · holding limit at +1R before fees (1R 1000).
    bars.insert(
        ("KR", "E".into()),
        vec![
            kr_bar(0, 1_000, 1_010, 990, 1_000),
            kr_bar(1, 1_000, 1_110, 995, 1_100),
        ],
    );
    let trade_e = swing(
        "E",
        MarketId::Kr,
        "E",
        "MOMENTUM_52W",
        vec![leg("e-in", 10, k(1_000), k(5), kr_at(0), None)],
        vec![leg(
            "e-out",
            10,
            k(1_100),
            k(10),
            kr_at(1),
            Some("HOLDING_LIMIT"),
        )],
        k(985),
        k(15),
        (k(900), k(900)),
        k(100),
        k(1_000),
    );

    // F · RECTANGLE · a manual protective sell — counted, not eligible.
    let trade_f = swing(
        "F",
        MarketId::Kr,
        "F",
        "RECTANGLE",
        vec![leg("f-in", 10, k(1_000), k(5), kr_at(0), None)],
        vec![leg(
            "f-out",
            10,
            k(980),
            k(5),
            kr_at(1),
            Some("HUMAN_PROTECT"),
        )],
        k(-210),
        k(10),
        (k(950), k(950)),
        k(50),
        k(500),
    );

    // G · US · RECTANGLE · buy 5 @100.0000 (stop 95 → R 5, 1R 25), stop raised
    // to 100.5 and hit: realized 2.5 − fees 1 = 1.5 → 0.06R.
    let p = |raw| f(raw, 4);
    bars.insert(
        ("US", "G".into()),
        vec![
            us_bar(0, 1_000_000, 1_030_000, 995_000, 1_020_000),
            us_bar(1, 1_020_000, 1_040_000, 1_000_000, 1_005_000),
        ],
    );
    let trade_g = swing(
        "G",
        MarketId::Us,
        "G",
        "RECTANGLE",
        vec![leg("g-in", 5, p(1_000_000), p(5_000), us_at(0), None)],
        vec![leg(
            "g-out",
            5,
            p(1_005_000),
            p(5_000),
            us_at(1),
            Some("PROTECTIVE_STOP"),
        )],
        p(15_000),
        p(10_000),
        (p(950_000), p(1_005_000)),
        p(50_000),
        p(250_000),
    );

    // H · US · ACCUMULATE (no stop, no R): 2 @50 → 55 by hand; MFE in percent.
    bars.insert(
        ("US", "H".into()),
        vec![
            us_bar(0, 500_000, 520_000, 490_000, 510_000),
            us_bar(1, 510_000, 560_000, 505_000, 550_000),
        ],
    );
    let mut trade_h = swing(
        "H",
        MarketId::Us,
        "H",
        "QUALITY",
        vec![leg("h-in", 2, p(500_000), p(0), us_at(0), None)],
        vec![leg(
            "h-out",
            2,
            p(550_000),
            p(0),
            us_at(1),
            Some("HUMAN_PROTECT"),
        )],
        p(100_000),
        p(0),
        (p(0), p(0)),
        p(0),
        p(0),
    );
    trade_h.strategy_id = "ACC_HIDDEN_GEM".into();
    trade_h.path = EntryPath {
        kind: "DISCOVERY_AXIS",
        code: "QUALITY".into(),
        basis: "CANDIDATE_RECORD",
        blank_reason: None,
    };
    trade_h.sleeve = Some("ACCUMULATE".into());
    trade_h.initial_stop = None;
    trade_h.last_stop = None;
    trade_h.per_share_risk = None;
    trade_h.initial_risk_1r = None;

    // An open lot: never measured.
    let mut open = trade_a.clone();
    open.position_id = "ACCT:OPEN".into();
    open.closed = false;
    open.sells.clear();

    let cand =
        |id: &str, path: &str, ready: bool, trig: bool, filled: bool, closed: Option<&str>| {
            CandidateInput {
                candidate_id: id.into(),
                market: MarketId::Kr,
                strategy_id: "S04_SWING_BREAKOUT".into(),
                path: detector(path),
                created_at_ns: kr_at(0) - HOUR,
                scenario_ready: ready,
                triggered: trig,
                filled,
                closed_reason: closed.map(str::to_string),
            }
        };
    let candidates = vec![
        cand("cand-A", "RECTANGLE", true, true, true, None),
        cand("cand-B", "RECTANGLE", true, true, true, None),
        cand(
            "cand-R3",
            "RECTANGLE",
            true,
            true,
            false,
            Some("HORIZON_EXPIRED"),
        ),
        cand("cand-R4", "RECTANGLE", true, false, false, None),
        cand(
            "cand-R5",
            "RECTANGLE",
            false,
            false,
            false,
            Some("STRUCTURE_LOST"),
        ),
        cand("cand-C", "MOMENTUM_52W", true, true, true, None),
    ];
    let refusal = |reasons: &[&str], outcome: Option<(i64, &str)>| NoTradeInput {
        market: MarketId::Kr,
        strategy_id: "S04_SWING_BREAKOUT".into(),
        path: detector("RECTANGLE"),
        decided_at_ns: kr_at(1),
        reasons: reasons.iter().map(|r| r.to_string()).collect(),
        outcome: outcome.map(|(bp, k)| (bp, k.to_string())),
    };
    let no_trades = vec![
        refusal(&["ENTRY_NOT_TRIGGERED"], Some((20_000, "WIN"))),
        refusal(&["CAPITAL_DENY"], Some((-10_000, "LOSS"))),
        refusal(&["ENTRY_NOT_TRIGGERED"], Some((0, "NOT_FILLED"))),
        refusal(&["EXPIRED", "ENTRY_NOT_TRIGGERED"], None),
    ];
    Fixture {
        trades: vec![
            trade_a, trade_b, trade_c, trade_d, trade_e, trade_f, trade_g, trade_h, open,
        ],
        candidates,
        no_trades,
        bars,
    }
}

fn period(code: &'static str, from: Option<NaiveDate>, to: NaiveDate) -> Period {
    Period {
        code,
        from: BTreeMap::from([("KR", from), ("US", from)]),
        to: BTreeMap::from([("KR", to), ("US", to)]),
    }
}

fn trade<'v>(rows: &'v [Value], id: &str) -> &'v Value {
    rows.iter()
        .find(|r| r["position_id"] == format!("ACCT:{id}"))
        .unwrap_or_else(|| panic!("no trade {id}"))
}

fn group<'v>(rows: &'v [Value], key: &str) -> &'v Value {
    rows.iter()
        .find(|r| r["key"] == key)
        .unwrap_or_else(|| panic!("no group {key}"))
}

fn golden(name: &str, actual: &Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/runtime/golden")
        .join(format!("{name}.json"));
    let text = serde_json::to_string_pretty(actual).unwrap() + "\n";
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() || !path.exists() {
        std::fs::write(&path, &text).unwrap();
    }
    let expected: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(&expected, actual, "golden {name} differs");
}

#[test]
fn every_exit_is_classified_and_measured_by_hand() {
    let fx = fixture();
    let built = kernel::build(
        &[MarketId::Kr, MarketId::Us],
        true,
        &period("ALL", None, day(30)),
        &fx.trades,
        &fx.candidates,
        &fx.no_trades,
        &fx.bars,
    );
    let t = &built.trades;
    assert_eq!(built.trades_total, 8, "the open lot is not a trade");

    // A · initial stop.
    let a = trade(t, "A");
    assert_eq!(a["exit_class"], "INITIAL_STOP");
    assert_eq!(a["net_r_bp"], -10_300); // −515 / 500
    assert_eq!(a["gross_r_bp"], -10_000); // (950 − 1000) / 50
    assert_eq!(a["path_metrics"]["mfe_bp"], 4_000); // (1020 − 1000) / 50
    assert_eq!(a["path_metrics"]["mae_bp"], -12_000); // (940 − 1000) / 50
    assert_eq!(a["path_metrics"]["capture_bp"], -25_000); // −50 / 20
    assert_eq!(a["holding_sessions"], 3);
    let post = &a["exits"][0]["post"];
    assert_eq!(post["reclaimed_entry"], true);
    assert_eq!(post["reclaim_session"], 2);
    assert_eq!(post["complete"], true);
    assert_eq!(post["close_bp"], 10_000); // (1000 − 950) / 50

    // B · TP1 then the break-even stop.
    let b = trade(t, "B");
    assert_eq!(b["exit_class"], "BREAKEVEN_STOP");
    assert_eq!(b["exits"][0]["class"], "TAKE_PROFIT_1");
    assert_eq!(b["net_r_bp"], 3_760);
    assert_eq!(b["exits"][1]["post"]["complete"], false, "no bars after D3");

    // C · TP1 → TP2 → trail.
    let c = trade(t, "C");
    let classes: Vec<&str> = c["exits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["class"].as_str().unwrap())
        .collect();
    assert_eq!(classes, ["TAKE_PROFIT_1", "TAKE_PROFIT_2", "TRAIL_STOP"]);
    assert_eq!(c["avg_exit"], "2205");
    assert_eq!(c["path_metrics"]["mfe_bp"], 50_000); // (2500 − 2000) / 100
    assert_eq!(c["path_metrics"]["capture_bp"], 4_100); // 205 / 500
    assert_eq!(c["net_r_bp"], 20_300);
    assert_eq!(c["exits"][1]["post"]["max_high_bp"], 30_000); // (2500 − 2200) / 100

    // D · time stop, then price rose.
    let d = trade(t, "D");
    assert_eq!(d["exit_class"], "TIME_STOP");
    assert_eq!(d["net_r_bp"], 600); // 36 / 600
    assert_eq!(d["exits"][0]["post"]["close_bp"], 15_833); // (1600 − 1505) / 60, floored

    // E · holding limit · F · manual (not eligible).
    assert_eq!(trade(t, "E")["exit_class"], "HOLDING_LIMIT");
    assert_eq!(trade(t, "E")["net_r_bp"], 9_850);
    assert_eq!(trade(t, "F")["exit_class"], "HUMAN");
    assert_eq!(trade(t, "F")["eligible"], false);

    // G · US stop raised above the 100.0000 average and touched: a profit exit
    // (`PROFIT_STOP`, STR-28 — no longer a plain raised stop).
    let g = trade(t, "G");
    assert_eq!(g["exit_class"], "PROFIT_STOP");
    assert_eq!(g["exit_family"], "PROFIT");
    assert_eq!(g["net_r_bp"], 600); // 1.5 / 25
    assert_eq!(g["avg_entry"], "100.0000");

    // H · accumulate: no R, percent.
    let h = trade(t, "H");
    assert_eq!(h["net_r_bp"], Value::Null);
    assert_eq!(h["path_metrics"]["unit"], "PCT");
    assert_eq!(h["path_metrics"]["mfe_bp"], 1_200); // (56 − 50) / 50

    // KR · S04 · RECTANGLE: funnel, refusals, performance, management.
    let rect = group(&built.groups, "KR|S04_SWING_BREAKOUT|RECTANGLE");
    let funnel = &rect["funnel"];
    assert_eq!(
        (
            funnel["candidates"].as_u64(),
            funnel["scenario_ready"].as_u64(),
            funnel["triggered"].as_u64(),
            funnel["filled"].as_u64()
        ),
        (Some(5), Some(4), Some(3), Some(2))
    );
    assert_eq!(funnel["conversion"]["scenario_bp"], 8_000);
    assert_eq!(funnel["conversion"]["trigger_bp"], 7_500);
    assert_eq!(funnel["conversion"]["fill_bp"], 6_666);
    let nt = &rect["no_trade"];
    assert_eq!(
        (
            nt["records"].as_u64(),
            nt["labeled"].as_u64(),
            nt["not_filled"].as_u64()
        ),
        (Some(4), Some(3), Some(1))
    );
    assert_eq!(nt["missed"]["r_sum_bp"], 20_000);
    assert_eq!(nt["avoided"]["r_sum_bp"], -10_000);
    let perf = &rect["performance"];
    assert_eq!(
        (perf["closed"].as_u64(), perf["eligible"].as_u64()),
        (Some(3), Some(2))
    );
    assert_eq!(perf["r"]["n"], 2);
    assert_eq!(perf["r"]["mean_bp"], -3_270); // (−10300 + 3760) / 2
    assert_eq!(perf["money"][0]["net"], "-537"); // −515 + 188 − 210
    assert_eq!(perf["money"][0]["fees"], "37");
    assert_eq!(perf["evidence_label"], "HOLD");
    let mgmt = &rect["management"];
    assert_eq!(mgmt["after_stop"]["complete"], 1);
    assert_eq!(mgmt["after_stop"]["reclaimed"], 1);
    // Every verdict is gated: two strategy exits are no sample.
    for v in rect["verdicts"].as_array().unwrap() {
        assert_eq!(v["status"], "INSUFFICIENT_SAMPLE", "{v}");
        assert_eq!(v["value_bp"], Value::Null);
    }
    assert_eq!(rect["verdicts"][0]["text"], "기대값 음수 — 표본 부족 2/30");

    // The across-market group of RECTANGLE counts KR and US in R, money per currency.
    let across = group(
        built.combined.as_ref().unwrap(),
        "ALL|S04_SWING_BREAKOUT|RECTANGLE",
    );
    assert_eq!(across["performance"]["r"]["n"], 3);
    let currencies: Vec<&str> = across["performance"]["money"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["currency"].as_str().unwrap())
        .collect();
    assert_eq!(currencies, ["KRW", "USD"]);

    // SB-52: every blank cell says why — the accumulate lot's stops and R, the sells whose
    // next session is not in yet, the rules the short lanes cannot read, the empty samples.
    let h_stop = &h["initial_stop_blank_reason"];
    assert_eq!(h_stop["code"], "NOT_APPLICABLE", "{h_stop}");
    let pending = &b["exits"][1]["post"]["close_bp_blank_reason"];
    assert_eq!(
        (&pending["code"], &pending["have"], &pending["need"]),
        (&json!("NOT_READY"), &json!(0), &json!(10)),
        "{pending}"
    );
    let unread = &a["alternative_exits"]["rows"][0]["date_blank_reason"];
    assert_eq!(unread["code"], "UNJUDGEABLE", "{unread}");
    let gated = &rect["verdicts"][0]["value_bp_blank_reason"];
    assert_eq!(
        (&gated["code"], &gated["have"], &gated["need"]),
        (&json!("NOT_READY"), &json!(2), &json!(30)),
        "{gated}"
    );
    let answer = json!({"groups": built.groups, "combined": built.combined, "totals": built.totals, "trades": built.trades});
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&answer);
    assert!(
        unreasoned.is_empty(),
        "review attribution kernel: null without a reason at {unreasoned:?}"
    );
    golden("review_attribution_kernel", &answer);
}

#[test]
fn the_period_is_the_close_date_in_the_market() {
    let fx = fixture();
    // D2 only: A (closed D2) — B closed D3, C D8, D D5, E/F D1.
    let built = kernel::build(
        &[MarketId::Kr],
        false,
        &period("TODAY", Some(day(2)), day(2)),
        &fx.trades,
        &fx.candidates,
        &fx.no_trades,
        &fx.bars,
    );
    let ids: Vec<&str> = built
        .trades
        .iter()
        .map(|t| t["position_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["ACCT:A"]);
    assert!(built.combined.is_none());
    // Candidates were created on D0 and refusals decided on D1: outside D2.
    let total = group(&built.totals, "KR||");
    assert_eq!(total["funnel"]["candidates"], 0);
    assert_eq!(total["no_trade"]["records"], 0);
}

/// `n` initial-stop losers of −1R at 1000 → 950, each reclaiming the entry
/// on the first session after, closed on consecutive days.
fn losers(n: usize) -> (Vec<TradeInput>, Bars) {
    let k = |raw| f(raw, 0);
    let mut bars: Bars = BTreeMap::new();
    let mut trades = Vec::new();
    for i in 0..n {
        let id = format!("L{i}");
        let mut lane = vec![
            kr_bar(0, 1_000, 1_010, 990, 1_000),
            kr_bar(1, 1_000, 1_000, 945, 950),
        ];
        for s in 2..=11 {
            lane.push(kr_bar(s, 960, 1_020, 955, 1_000));
        }
        bars.insert(("KR", id.clone()), lane);
        trades.push(swing(
            &id,
            MarketId::Kr,
            &id,
            "RECTANGLE",
            vec![leg(&format!("{id}-in"), 10, k(1_000), k(0), kr_at(0), None)],
            vec![leg(
                &format!("{id}-out"),
                10,
                k(950),
                k(0),
                kr_at(1),
                Some("PROTECTIVE_STOP"),
            )],
            k(-500),
            k(0),
            (k(950), k(950)),
            k(50),
            k(500),
        ));
    }
    (trades, bars)
}

fn verdict<'v>(g: &'v Value, code: &str) -> &'v Value {
    g["verdicts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["code"] == code)
        .unwrap()
}

#[test]
fn a_verdict_waits_for_its_sample_and_then_states_the_measurement() {
    let span = period("ALL", None, day(30));
    let (trades, bars) = losers(29);
    let built = kernel::build(&[MarketId::Kr], false, &span, &trades, &[], &[], &bars);
    let g = group(&built.groups, "KR|S04_SWING_BREAKOUT|RECTANGLE");
    let neg = verdict(g, "NEGATIVE_EXPECTANCY");
    assert_eq!(neg["status"], "INSUFFICIENT_SAMPLE");
    assert_eq!(neg["text"], "기대값 음수 — 표본 부족 29/30");
    // 29 stops that all reclaimed: the stop gate (15) is met.
    let tight = verdict(g, "STOP_TOO_TIGHT");
    assert_eq!(tight["status"], "FIRED");
    assert_eq!(tight["value_bp"], 10_000);
    assert_eq!(
        tight["text"],
        "손절이 촘촘함 — 최초 손절 뒤 10세션 안 진입가 회복 100% (n=29)"
    );

    let (trades, bars) = losers(30);
    let built = kernel::build(&[MarketId::Kr], false, &span, &trades, &[], &[], &bars);
    let g = group(&built.groups, "KR|S04_SWING_BREAKOUT|RECTANGLE");
    let neg = verdict(g, "NEGATIVE_EXPECTANCY");
    assert_eq!(neg["status"], "FIRED");
    assert_eq!(neg["value_bp"], -10_000);
    assert_eq!(
        neg["text"],
        "기대값 음수 — 평균 −1.00R · 중앙 −1.00R (n=30, 수수료·세금 차감)"
    );
    assert_eq!(verdict(g, "POSITIVE_EXPECTANCY")["status"], "NOT_FIRED");
    assert_eq!(g["performance"]["evidence_label"], "REVIEW");
    assert_eq!(g["performance"]["r"]["max_drawdown_bp"], 300_000);
}

/// STR-26 (§7-1 ⑤): the runner's adverse-filing exit (`ADVERSE_DISCLOSURE`, protective `AUTO`)
/// is its own class in the protective family and counts as a strategy exit — never `UNKNOWN`.
#[test]
fn an_adverse_disclosure_exit_is_its_own_protective_class() {
    let k = |raw| f(raw, 0);
    let mut bars: Bars = BTreeMap::new();
    bars.insert(
        ("KR", "I".into()),
        vec![
            kr_bar(0, 1_000, 1_010, 990, 1_000),
            kr_bar(1, 1_000, 1_005, 930, 940),
        ],
    );
    // I · RECTANGLE · buy 10 @1000 (stop 900 → R 100, 1R 1000), sold 10 @940 on the filing:
    // realized −600 − fees 10 = −610 → −0.61R.
    let trade_i = swing(
        "I",
        MarketId::Kr,
        "I",
        "RECTANGLE",
        vec![leg("i-in", 10, k(1_000), k(5), kr_at(0), None)],
        vec![leg(
            "i-out",
            10,
            k(940),
            k(5),
            kr_at(1),
            Some("ADVERSE_DISCLOSURE"),
        )],
        k(-610),
        k(10),
        (k(900), k(900)),
        k(100),
        k(1_000),
    );
    let built = kernel::build(
        &[MarketId::Kr],
        true,
        &period("ALL", None, day(30)),
        &[trade_i],
        &[],
        &[],
        &bars,
    );
    let i = trade(&built.trades, "I");
    assert_eq!(i["exit_class"], "ADVERSE_DISCLOSURE");
    assert_eq!(i["exits"][0]["class"], "ADVERSE_DISCLOSURE");
    assert_eq!(i["net_r_bp"], -6_100);
    let answer = json!({"trade": i, "totals": built.totals});
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&answer);
    assert!(
        unreasoned.is_empty(),
        "review attribution adverse disclosure: null without a reason at {unreasoned:?}"
    );
    golden("review_attribution_adverse_disclosure", &answer);
}
