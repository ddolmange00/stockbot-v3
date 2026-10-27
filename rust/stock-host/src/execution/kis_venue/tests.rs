//! The paper venue's pure helpers: identities, the cost schedule and the
//! contest list's contract. The venue's behaviour against a scripted broker is
//! pinned in `tests/paper_execution.rs`.

use super::*;

#[test]
fn trade_dates_and_instants_are_kst() {
    // 2026-10-12 00:30 UTC is 09:30 KST the same day; 15:30 UTC is the next
    // KST day.
    let morning = chrono::NaiveDate::from_ymd_opt(2026, 10, 12)
        .unwrap()
        .and_hms_opt(0, 30, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap();
    assert_eq!(kst_date(morning), "20261012");
    assert_eq!(kst_date(morning + 15 * 3_600 * 1_000_000_000), "20261013");
    assert_eq!(kst_instant("20261012", "093000"), Some(morning));
    assert_eq!(kst_instant("20261012", "9300"), None);
}

#[test]
fn broker_ids_round_trip_and_odno_zeros_do_not_matter() {
    let id = broker_order_id("20261012", "0000032341");
    assert_eq!(id, "kis-paper:20261012:0000032341");
    assert_eq!(
        split_broker_order_id(&id),
        Some(("20261012".to_string(), "0000032341".to_string()))
    );
    assert_eq!(odno_key("0000032341"), odno_key("32341"));
    assert_eq!(odno_key("0000000000"), "0");
    assert_eq!(split_broker_order_id("sim:abc"), None);
    assert_eq!(split_broker_order_id("kis-paper:2026101:1"), None);
}

#[test]
fn the_contest_cost_schedule_charges_commission_both_sides_and_tax_on_the_sell() {
    let costs = PaperCostSchedule::kis_contest_2026("2026-10-12").unwrap();
    let price = Price::new(70_000, 0).unwrap();
    let qty = Qty::new(10, 0).unwrap();
    // 700,000 × 0.0140527% = 98.3689 → 99 won (rounded up to the won).
    assert_eq!(
        costs.fill_fee(Side::Buy, price, qty, 0).unwrap(),
        Money::new(99, 0).unwrap()
    );
    // + 700,000 × 0.20% = 1,400 → 1,498.3689 → 1,499 won.
    assert_eq!(
        costs.fill_fee(Side::Sell, price, qty, 0).unwrap(),
        Money::new(1_499, 0).unwrap()
    );
    let FeeSchedule::Kr(model) = costs.schedule() else {
        panic!("a KR schedule");
    };
    assert_eq!(model.effective_from(), "2026-10-12");
    assert_eq!(model.version().as_str(), "KR-KIS-PAPER-CONTEST-2026");
    assert!(costs.source().contains("0.0140527%"));
    assert!(PaperCostSchedule::kis_contest_2026("2026/10/12").is_err());
}

#[test]
fn a_contest_list_holds_exactly_its_definition() {
    const SMALL: ContestDefinition = ContestDefinition {
        contest_id: "small",
        base_date: "2026-09-21",
        indexes: &[("KOSPI200", 2), ("KOSDAQ150", 1)],
    };
    let codes = |kospi: &[&str], kosdaq: &[&str]| {
        BTreeMap::from([
            (
                "KOSPI200".to_string(),
                kospi.iter().map(|c| (*c).to_string()).collect(),
            ),
            (
                "KOSDAQ150".to_string(),
                kosdaq.iter().map(|c| (*c).to_string()).collect(),
            ),
        ])
    };
    let list =
        ContestUniverse::from_codes(&SMALL, 7, &codes(&["005930", "0220W0"], &["247540"])).unwrap();
    assert!(list.contains("005930") && list.contains("0220W0") && list.contains("247540"));
    assert!(!list.contains("000660"));
    assert_eq!((list.len(), list.generation()), (3, 7));
    // One short, one too many, a repeat across indexes, a malformed code.
    assert!(ContestUniverse::from_codes(&SMALL, 7, &codes(&["005930"], &["247540"])).is_err());
    assert!(
        ContestUniverse::from_codes(&SMALL, 7, &codes(&["005930", "000660"], &["247540", "1"]))
            .is_err()
    );
    assert!(
        ContestUniverse::from_codes(&SMALL, 7, &codes(&["005930", "247540"], &["247540"])).is_err()
    );
    assert!(
        ContestUniverse::from_codes(&SMALL, 7, &codes(&["005930", "5930"], &["247540"])).is_err()
    );
    // The real contract's counts.
    assert_eq!(
        HANTOO_MTB_2026.indexes,
        &[("KOSPI200", 201), ("KOSDAQ150", 150)]
    );
}

#[test]
fn whole_won_refuses_a_fraction() {
    assert_eq!(whole_won(Price::new(70_000, 0).unwrap()), Some(70_000));
    assert_eq!(whole_won(Price::new(7_000_000, 2).unwrap()), Some(70_000));
    assert_eq!(whole_won(Price::new(7_000_050, 2).unwrap()), None);
    assert_eq!(
        won_price(KisDecimal::parse("72600.0000").unwrap()).map(|p| p.raw()),
        Some(72_600)
    );
    assert_eq!(won_price(KisDecimal::parse("72600.5").unwrap()), None);
}

/// SB-50 (lead 46 2026-10-13): an ambiguous sell is an operator's after a
/// minute — the lot's exits wait on it; a buy keeps the deployment's window.
#[test]
fn an_unknown_sell_goes_to_an_operator_after_a_minute_and_a_buy_keeps_its_window() {
    const TEN_MINUTES: i64 = 600 * 1_000_000_000;
    assert_eq!(
        unknown_escalate_window(Side::Sell, TEN_MINUTES),
        SELL_UNKNOWN_ESCALATE_AFTER_NS
    );
    assert_eq!(SELL_UNKNOWN_ESCALATE_AFTER_NS, 60 * 1_000_000_000);
    assert_eq!(unknown_escalate_window(Side::Buy, TEN_MINUTES), TEN_MINUTES);
    // A deployment window shorter than a minute is kept for both.
    assert_eq!(
        unknown_escalate_window(Side::Sell, 30 * 1_000_000_000),
        30 * 1_000_000_000
    );
}

#[test]
fn us_trade_dates_and_instants_are_new_york_local_with_daylight_saving() {
    let utc = |y, m, d, h, min| {
        chrono::NaiveDate::from_ymd_opt(y, m, d)
            .unwrap()
            .and_hms_opt(h, min, 0)
            .unwrap()
            .and_utc()
            .timestamp_nanos_opt()
            .unwrap()
    };
    // 2026-10-21 03:30 UTC = 23:30 EDT on 10-20; 13:30 UTC = 09:30 EDT.
    assert_eq!(
        market_date(MarketId::Us, utc(2026, 10, 21, 3, 30)),
        "20261020"
    );
    assert_eq!(
        market_date(MarketId::Us, utc(2026, 10, 21, 13, 30)),
        "20261021"
    );
    assert_eq!(
        market_instant(MarketId::Us, "20261021", "093000"),
        Some(utc(2026, 10, 21, 13, 30))
    );
    // After the fall back (2026-11-01): 09:30 EST = 14:30 UTC.
    assert_eq!(
        market_instant(MarketId::Us, "20261102", "093000"),
        Some(utc(2026, 11, 2, 14, 30))
    );
    // A local date ends at the next local midnight.
    assert_eq!(
        market_date_end_ns(MarketId::Us, "20261021"),
        Some(utc(2026, 10, 22, 4, 0))
    );
    // KR is unchanged.
    assert_eq!(
        market_date(MarketId::Kr, utc(2026, 10, 21, 3, 30)),
        kst_date(utc(2026, 10, 21, 3, 30))
    );
}

#[test]
fn the_us_paper_cost_schedule_is_the_us_rates_under_its_own_version() {
    let costs = PaperCostSchedule::kis_paper_us_2026("2026-10-21").unwrap();
    let FeeSchedule::Us(model) = costs.schedule() else {
        panic!("a US schedule");
    };
    let base = UsCostModel::default_2026().unwrap();
    assert_eq!(model.version().as_str(), US_PAPER_COST_VERSION);
    assert_eq!(model.version().as_str(), "US-KIS-PAPER-2026");
    assert_eq!(model.effective_from(), "2026-10-21");
    assert_eq!(model.commission_rate(), base.commission_rate());
    assert_eq!(model.sec_fee_rate(), base.sec_fee_rate());
    assert_eq!(model.taf_per_share(), base.taf_per_share());
    assert_eq!(model.taf_cap_per_trade(), base.taf_cap_per_trade());
    assert_eq!(model.slippage_rate().raw(), 0);
    // Never fee-free: a $100 × 10 buy pays the 0.25% commission.
    let fee = costs
        .fill_fee(
            Side::Buy,
            Price::new(1_000_000, 4).unwrap(),
            Qty::new(10, 0).unwrap(),
            4,
        )
        .unwrap();
    assert!(fee.raw() > 0);
    assert!(PaperCostSchedule::kis_paper_us_2026("2026/10/21").is_err());
}

#[test]
fn us_prices_are_read_exactly_at_four_places() {
    let read = |raw: &str| market_price(MarketId::Us, KisDecimal::parse(raw).unwrap());
    assert_eq!(
        read("187.2300").map(|p| (p.raw(), p.scale())),
        Some((1_872_300, 4))
    );
    assert_eq!(read("0.1234").map(|p| p.raw()), Some(1_234));
    assert_eq!(read("187.23005"), None);
    assert_eq!(read("0"), None);
    assert_eq!(
        market_price(MarketId::Kr, KisDecimal::parse("72600").unwrap()).map(|p| p.raw()),
        Some(72_600)
    );
}

#[test]
fn a_broker_average_off_the_grid_is_rounded_against_the_account() {
    let avg = |market, raw: &str, side| {
        average_price(market, KisDecimal::parse(raw).unwrap(), side).map(|p| (p.raw(), p.scale()))
    };
    // 6 @ 43.79 + 182 @ 43.80 (US-PAPER-1 GFL 2026-10-21): read exactly it was no average.
    assert_eq!(read_exact("43.79968085"), None);
    assert_eq!(
        avg(MarketId::Us, "43.79968085", Side::Buy),
        Some((437_997, 4))
    );
    assert_eq!(
        avg(MarketId::Us, "43.79968085", Side::Sell),
        Some((437_996, 4))
    );
    // On the grid it is the broker's figure, whatever the side.
    assert_eq!(
        avg(MarketId::Us, "145.25000000", Side::Buy),
        Some((1_452_500, 4))
    );
    assert_eq!(
        avg(MarketId::Kr, "69900.0000", Side::Sell),
        Some((69_900, 0))
    );
    // A won fraction: up for a buy, down for a sell.
    assert_eq!(
        avg(MarketId::Kr, "69933.3333", Side::Buy),
        Some((69_934, 0))
    );
    assert_eq!(
        avg(MarketId::Kr, "69933.3333", Side::Sell),
        Some((69_933, 0))
    );
    // No average is still none: zero, a sub-grid sell that floors to zero, negative.
    assert_eq!(avg(MarketId::Us, "0.00000000", Side::Buy), None);
    assert_eq!(avg(MarketId::Us, "0.00004", Side::Sell), None);
    assert_eq!(avg(MarketId::Kr, "-1", Side::Buy), None);
}

fn read_exact(raw: &str) -> Option<Price> {
    market_price(MarketId::Us, KisDecimal::parse(raw).unwrap())
}

#[test]
fn a_fill_ten_times_off_its_reference_is_a_decimal_slip_not_a_market() {
    let us = |raw: i64| Price::new(raw, 4).unwrap();
    let won = |raw: i64| Price::new(raw, 0).unwrap();
    // US-PAPER-1 PAX 2026-10-26: $100,000 booked against a $10 reservation.
    assert!(off_by_a_decimal(us(1_000_000_000), us(100_000)));
    // One implied decimal either way is the factor of ten.
    assert!(off_by_a_decimal(us(1_000_000), us(100_000)));
    assert!(off_by_a_decimal(us(10_000), us(100_000)));
    // A marketable sell 30 bp under its reference, a gap well past it: a market.
    assert!(!off_by_a_decimal(us(99_700), us(100_000)));
    assert!(!off_by_a_decimal(us(150_000), us(100_000)));
    assert!(!off_by_a_decimal(us(20_000), us(100_000)));
    // Across scales: a KRW fill against a reference stated at four places.
    assert!(!off_by_a_decimal(won(72_600), us(726_000_000)));
    assert!(off_by_a_decimal(won(726_000), us(726_000_000)));
    // Nothing to judge by.
    assert!(!off_by_a_decimal(won(72_600), won(0)));
}

#[test]
fn a_us_order_row_states_its_cumulative_and_never_a_cancel_or_refusal() {
    let row = |pairs: &[(&'static str, &str)]| DailyCcldRow {
        fields: pairs
            .iter()
            .map(|(name, value)| (*name, (*value).to_string()))
            .collect(),
    };
    let full = row(&[
        ("odno", "0030138295"),
        ("orgn_odno", ""),
        ("pdno", "AAPL"),
        ("sll_buy_dvsn_cd", "02"),
        ("ft_ord_qty", "3"),
        ("ft_ccld_qty", "2"),
        ("ft_ccld_unpr3", "187.2300"),
        ("ord_tmd", "093512"),
        ("ord_gno_brno", "01790"),
        ("rjct_rson", "some text"),
    ]);
    let order = CcldOrder::of_market(MarketId::Us, &full).unwrap();
    assert_eq!(order.odno_key, odno_key("30138295"));
    assert_eq!(order.orig_odno_key, "0");
    assert_eq!((order.ord_qty, order.tot_ccld_qty), (3, 2));
    assert_eq!(order.pdno, "AAPL");
    assert_eq!(order.org_no.as_deref(), Some("01790"));
    assert_eq!(
        order.avg_prvs.and_then(|avg| avg.units_at(US_PRICE_SCALE)),
        Some(1_872_300)
    );
    assert_eq!(order.cncl_yn, "");
    assert_eq!(order.rjct_qty, None);
    // A row without the US quantities is no row (the KR names do not stand
    // in for them).
    let kr_named = row(&[
        ("odno", "1"),
        ("pdno", "AAPL"),
        ("sll_buy_dvsn_cd", "02"),
        ("ord_qty", "3"),
        ("tot_ccld_qty", "0"),
        ("ord_tmd", "093512"),
    ]);
    assert!(CcldOrder::of_market(MarketId::Us, &kr_named).is_none());
}
