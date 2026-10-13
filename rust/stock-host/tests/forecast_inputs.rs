//! Golden: the exit forecast's market regime and sector strength
//! (`composition/forecast_inputs.rs`), pinned to the Python originals.
//!
//! `fixtures/forecast_inputs/parity.json` is an observation of
//! `KospiRegimeFeed.get_regime` → `effective_manage_regime` at revision
//! `13dc15eb` (the parent of the legacy runner's deletion), written by
//! `scripts/parity/gen_forecast_inputs_parity.py` over synthetic KOSPI-like
//! series and a scripted KIS holiday table. What it proves:
//!
//! * the window: 420 calendar days before today, today's own bar never read —
//!   `window_cut` reads `panic` (→ `sideways`) where the whole series reads
//!   `normal` (→ `bull`);
//! * the floor (21 bars), the stale rule (one missed session fresh, two stale;
//!   the 11-day fallback where the calendar does not know a day) and a
//!   weekend decision on Friday's bar;
//! * the trend and volatility labels and the manage regime: `bull`
//!   demoted to `sideways` by a panic, `bear` kept in one, no regime without
//!   the 264-bar trend label.
//!
//! The ① streak half of the fixture is driven through the manage runtime in
//! `tests/manage.rs`.

use std::collections::BTreeSet;

use chrono::NaiveDate;
use serde_json::Value;
use stock_data::bar::Bar;
use stock_data::calendar::TradingDaySet;
use stock_data::quant::limit_reaper::decide_support_lost;
use stock_data::regime::Board;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_host::composition::forecast_inputs::{regime_of, regime_of_on, sector_strength};
use stock_strategy::candidate_grade::SectorReading;

const PARITY: &str = include_str!("fixtures/forecast_inputs/parity.json");

fn date(text: &str) -> NaiveDate {
    text.parse().expect("fixture date")
}

fn index(raw: &Value) -> Price {
    Price::new(raw.as_i64().expect("raw"), 2).expect("price")
}

/// The scripted calendar: weekdays but the fixture's holidays, known only
/// within `known` — a day outside it is unknown, as KIS answers no row for it.
fn calendar(known: (NaiveDate, NaiveDate), holidays: &BTreeSet<NaiveDate>) -> TradingDaySet {
    let open = known
        .0
        .iter_days()
        .take_while(|day| *day <= known.1)
        .filter(|day| {
            use chrono::Datelike;
            day.weekday().num_days_from_monday() < 5 && !holidays.contains(day)
        })
        .collect();
    TradingDaySet::new(
        MarketId::Kr,
        open,
        BTreeSet::new(),
        BTreeSet::new(),
        known,
        "forecast-inputs-fixture",
    )
    .expect("calendar")
}

#[test]
fn the_manage_regime_matches_the_legacy_kospi_feed() {
    let fixture: Value = serde_json::from_str(PARITY).expect("fixture");
    assert_eq!(fixture["revision"], "13dc15eb");
    let holidays: BTreeSet<NaiveDate> = fixture["holidays"]
        .as_array()
        .expect("holidays")
        .iter()
        .map(|day| date(day.as_str().expect("date")))
        .collect();
    let cases = fixture["regime"].as_array().expect("cases");
    assert_eq!(cases.len(), 14);
    let mut seen = BTreeSet::new();
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let known = case["calendar_known"].as_array().expect("known");
        let calendar = calendar(
            (
                date(known[0].as_str().expect("from")),
                date(known[1].as_str().expect("to")),
            ),
            &holidays,
        );
        let bars: Vec<(NaiveDate, Bar)> = case["bars"]
            .as_array()
            .expect("bars")
            .iter()
            .enumerate()
            .map(|(at, row)| {
                let row = row.as_array().expect("row");
                let bar = Bar::new(
                    i64::try_from(at).expect("ts"),
                    index(&row[1]),
                    index(&row[2]),
                    index(&row[3]),
                    index(&row[4]),
                    0,
                )
                .expect("bar");
                (date(row[0].as_str().expect("date")), bar)
            })
            .collect();
        let today = date(case["today"].as_str().expect("today"));
        let got = regime_of(&bars, today, &calendar);
        let python = &case["python"];
        match got {
            None => assert!(python.is_null(), "{name}: Rust read no regime"),
            Some(reading) => {
                assert!(!python.is_null(), "{name}: Python read no regime");
                assert_eq!(
                    reading.trend.map(|state| state.code()),
                    python["state"].as_str(),
                    "{name} trend"
                );
                assert_eq!(
                    reading.volatility.map(|state| state.code()),
                    python["volatility"].as_str(),
                    "{name} volatility"
                );
                assert_eq!(
                    reading.manage_regime().map(|regime| regime.code()),
                    python["effective"].as_str(),
                    "{name} manage regime"
                );
                // `KospiRegime.realized_vol_annual_pct` — the §5-3
                // `vol_mult` input — bit for bit.
                let vol = python["realized_vol_annual_pct"]
                    .as_str()
                    .map(|text| text.parse::<f64>().expect("repr"));
                assert_eq!(
                    reading.realized_vol_annual_pct.map(f64::to_bits),
                    vol.map(f64::to_bits),
                    "{name} realized vol {:?} vs {vol:?}",
                    reading.realized_vol_annual_pct
                );
                if let Some(effective) = python["effective"].as_str() {
                    seen.insert(effective.to_owned());
                }
                // A board index other than the KOSPI benchmark (SB-56, module doc "Boards"):
                // the same window, trend and realized volatility; only the volatility label's
                // rule differs (no absolute cuts).
                assert_eq!(
                    regime_of_on(&bars, today, &calendar, Board::Kospi),
                    Some(reading),
                    "{name}"
                );
                let board = regime_of_on(&bars, today, &calendar, Board::Kosdaq)
                    .expect("the same window reads");
                assert_eq!(board.trend, reading.trend, "{name}");
                assert_eq!(
                    board.realized_vol_annual_pct.map(f64::to_bits),
                    reading.realized_vol_annual_pct.map(f64::to_bits),
                    "{name}"
                );
            }
        }
    }
    // Every regime the forecast reads is exercised.
    assert_eq!(
        seen,
        BTreeSet::from(["bear".to_owned(), "bull".to_owned(), "sideways".to_owned()])
    );
}

/// §7-1 ③ 종가확정 이탈's judgement is the legacy `decide_support_lost` with
/// `CloseConfirmParams.break_buffer_pct` 0.5: the runner calls the
/// `stock-data` port of it, here against the original's answers (including a
/// decimal level, where the threshold is not a whole price).
#[test]
fn the_close_confirm_judgement_is_the_legacy_support_lost_rule() {
    let fixture: Value = serde_json::from_str(PARITY).expect("fixture");
    let close = &fixture["close_confirm"];
    let buffer: f64 = close["break_buffer_pct"]
        .as_str()
        .expect("repr")
        .parse()
        .expect("float");
    assert_eq!(
        buffer.to_bits(),
        stock_host::composition::manage::CLOSE_CONFIRM_BUFFER_PCT.to_bits()
    );
    let cents = |value: &Value| -> Price {
        let text = value.as_str().expect("repr");
        let parsed: f64 = text.parse().expect("float");
        #[allow(clippy::cast_possible_truncation)]
        let raw = (parsed * 100.0).round() as i64;
        Price::new(raw, 2).expect("price")
    };
    let rows = close["support_lost"].as_array().expect("rows");
    assert_eq!(rows.len(), 8);
    for row in rows {
        let decision = decide_support_lost(
            Some(cents(&row["support"])),
            Some(cents(&row["price"])),
            buffer,
        )
        .expect("a valid buffer");
        assert_eq!(
            decision.should_reap(),
            row["should_reap"].as_bool().expect("bool"),
            "{row}"
        );
        assert_eq!(decision.detail(), row["detail"].as_str().expect("detail"));
    }
}

#[test]
fn the_sector_strength_is_the_legacy_rank_normalisation_of_the_grade_axis() {
    let rated = |rank, n_sectors| SectorReading::Rated {
        sector: "반도체".to_owned(),
        rank,
        n_sectors,
        rs_pct: 1.0,
        pctile: None,
        is_leading: false,
        is_lagging: false,
        members: 40,
    };
    // `1 − 2·(rank − 1)/(n − 1)`: the strongest +1, the weakest −1.
    assert_eq!(sector_strength(&rated(1, 5)), Some(1.0));
    assert_eq!(sector_strength(&rated(4, 5)), Some(-0.5));
    assert_eq!(sector_strength(&rated(5, 5)), Some(-1.0));
    // Below the ranking floor (three sectors) there is no strength.
    assert_eq!(sector_strength(&rated(1, 2)), None);
    assert_eq!(
        sector_strength(&SectorReading::Unranked { why: "no sector" }),
        None
    );
    assert_eq!(
        sector_strength(&SectorReading::NoMap { why: "no snapshot" }),
        None
    );
}
