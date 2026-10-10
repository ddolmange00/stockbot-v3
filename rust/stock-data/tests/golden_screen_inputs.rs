//! Golden: `screen::inputs` (the screener input tags), `kr_status` (KRX designations)
//! and `macro_window` (STRATEGY §9 macro event window).
//!
//! * Parity: `fixtures/screen_inputs_parity.json`, generated from the legacy Python
//!   (`gen_screen_inputs_parity.py`: `compute_sue`, `compute_supply_flow_signal`,
//!   `compute_short_signal`) — grades, streaks, acceleration and cover verdicts exactly,
//!   SUE values to the legacy's 4-decimal rounding.
//! * The three-state rules this port adds (Unknown where the legacy emitted nothing on
//!   data it could not judge), the designation table, and the macro window's
//!   not-ready-is-not-inactive rule.

use serde_json::Value;
use stock_data::event_windows::{EventKind, MacroReleaseRow, WindowKind};
use stock_data::kr_status::{Block, Designation, Notice, StatusFields, classify};
use stock_data::macro_window::{MAX_LEDGER_AGE_NS, MacroWindow, ScheduleRow, macro_window};
use stock_data::screen::inputs::{
    self as k, BalanceDay, FlowDay, SueParams, TagState, TagVerdict, reasons,
};
use stock_domain::market::MarketId;

fn fixture() -> Value {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/screen_inputs_parity.json"
    ))
    .expect("fixture");
    serde_json::from_str(&text).expect("json")
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

#[test]
fn sue_matches_the_legacy() {
    let doc = fixture();
    let cases = doc["sue"].as_array().expect("sue");
    assert!(cases.len() > 300);
    for case in cases {
        let eps: Vec<f64> = case["eps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap_or(f64::NAN))
            .collect();
        let got = k::compute_sue(&eps, &SueParams::default());
        match (&case["result"], got) {
            (Value::Null, None) => {}
            (expected, Some(sue)) if !expected.is_null() => {
                assert_eq!(
                    sue.fallback,
                    expected["fallback"].as_bool().unwrap(),
                    "{case}"
                );
                assert_eq!(
                    sue.points as u64,
                    expected["points"].as_u64().unwrap(),
                    "{case}"
                );
                let latest = expected["latest_surprise_rounded4"].as_f64().unwrap();
                assert!(
                    (round4(sue.latest_surprise) - latest).abs() < 1e-9,
                    "{case}"
                );
                if sue.fallback {
                    assert!(
                        expected["grade"].as_str().unwrap().ends_with("fallback"),
                        "{case}"
                    );
                    // The legacy never tags a fallback grade.
                    assert_ne!(k::sue_premium(Some(&sue)).state, TagState::Present);
                } else {
                    assert_eq!(sue.grade, expected["grade"].as_str().unwrap(), "{case}");
                    let value = expected["value_rounded4"].as_f64().unwrap();
                    assert!((round4(sue.value.unwrap()) - value).abs() < 1e-9, "{case}");
                    let premium = matches!(sue.grade, "strong_premium" | "moderate_premium");
                    assert_eq!(k::sue_premium(Some(&sue)), TagVerdict::decided(premium));
                }
            }
            (expected, got) => panic!("legacy {expected} vs port {got:?} for {case}"),
        }
    }
}

#[test]
fn supply_matches_the_legacy() {
    let doc = fixture();
    for case in doc["supply"].as_array().unwrap() {
        let days: Vec<FlowDay> = case["days"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, d)| FlowDay {
                date: 20_000 + i as i32,
                foreign: d[0].as_f64().unwrap(),
                institution: d[1].as_f64().unwrap(),
            })
            .collect();
        let s = k::supply_signal(&days, k::SUPPLY_MIN_STREAK);
        assert_eq!(
            s.combined_streak as u64,
            case["combined_streak"].as_u64().unwrap()
        );
        assert_eq!(
            s.foreign_streak as u64,
            case["foreign_streak"].as_u64().unwrap()
        );
        assert_eq!(s.inst_streak as u64, case["inst_streak"].as_u64().unwrap());
        assert_eq!(s.accelerating, case["accelerating"].as_bool(), "{case}");
        assert_eq!(s.qualifies, case["qualifies"].as_bool().unwrap());
    }
}

#[test]
fn short_matches_the_legacy() {
    let doc = fixture();
    for case in doc["short"].as_array().unwrap() {
        let days: Vec<BalanceDay> = case["levels"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, v)| BalanceDay {
                date: 20_000 + i as i32,
                level: v.as_f64().unwrap(),
            })
            .collect();
        let s = k::short_signal(&days, k::SHORT_LOOKBACK);
        match case["rel_change"].as_f64() {
            None => assert!(s.rel_change.is_none(), "{case}"),
            // serde_json's default float parser can land one ulp off the Python literal
            // (this crate's dev-dependency has no `float_roundtrip`), so the ratio is
            // compared to 1e-12 relative; the verdicts below are exact.
            Some(rel) => assert!(
                (s.rel_change.unwrap() - rel).abs() <= 1e-12 * rel.abs().max(1.0),
                "{case}"
            ),
        }
        assert_eq!(
            s.cover_meets,
            case["cover_meets"].as_bool().unwrap(),
            "{case}"
        );
        assert_eq!(
            s.surge_risk,
            case["surge_risk"].as_bool().unwrap(),
            "{case}"
        );
    }
}

#[test]
fn fund_quality_needs_seven_criteria() {
    assert_eq!(
        k::fund_quality_strong(None),
        TagVerdict::unknown(reasons::NO_SCORE)
    );
    assert_eq!(
        k::fund_quality_strong(Some((7, 6))),
        TagVerdict::unknown(reasons::LOW_COVERAGE)
    );
    assert_eq!(
        k::fund_quality_strong(Some((7, 7))),
        TagVerdict::decided(true)
    );
    assert_eq!(
        k::fund_quality_strong(Some((6, 9))),
        TagVerdict::decided(false)
    );
}

#[test]
fn sue_short_history_is_unknown_not_absent() {
    let p = SueParams::default();
    assert_eq!(
        k::sue_premium(None),
        TagVerdict::unknown(reasons::SHORT_EPS_HISTORY)
    );
    let three = k::compute_sue(&[3.0, 2.0, 1.0], &p).unwrap();
    assert_eq!(
        k::sue_premium(Some(&three)),
        TagVerdict::unknown(reasons::SHORT_EPS_HISTORY)
    );
    let flat = k::compute_sue(&[5.0, 4.0, 3.0, 2.0], &p).unwrap();
    assert_eq!(
        k::sue_premium(Some(&flat)),
        TagVerdict::unknown(reasons::SUE_FALLBACK)
    );
}

#[test]
fn supply_tags_respect_staleness() {
    let days = [
        FlowDay {
            date: 100,
            foreign: 1.0,
            institution: 1.0,
        },
        FlowDay {
            date: 101,
            foreign: 1.0,
            institution: 1.0,
        },
        FlowDay {
            date: 102,
            foreign: 1.0,
            institution: 3.0,
        },
    ];
    let s = k::supply_signal(&days, k::SUPPLY_MIN_STREAK);
    let fresh = k::supply_tags(&s, 102 + k::SUPPLY_MAX_STALE_DAYS);
    assert_eq!(
        fresh,
        (TagVerdict::decided(true), TagVerdict::decided(true))
    );
    let stale = k::supply_tags(&s, 103 + k::SUPPLY_MAX_STALE_DAYS);
    assert_eq!(stale.0, TagVerdict::unknown(reasons::FLOWS_STALE));
    let none = k::supply_tags(&k::supply_signal(&[], 3), 100);
    assert_eq!(none.0, TagVerdict::unknown(reasons::NO_FLOWS));
    // A one-day streak: decided, no acceleration (no streak to accelerate).
    let one = k::supply_signal(&days[2..], 3);
    assert_eq!(
        k::supply_tags(&one, 102),
        (TagVerdict::decided(false), TagVerdict::decided(false))
    );
}

#[test]
fn short_cover_states() {
    let mk = |levels: &[f64], last: i32| -> Vec<BalanceDay> {
        let n = levels.len() as i32;
        levels
            .iter()
            .enumerate()
            .map(|(i, v)| BalanceDay {
                date: last - n + 1 + i as i32,
                level: *v,
            })
            .collect()
    };
    let drop = k::short_signal(&mk(&[1.0, 1.0, 1.0, 1.0, 1.0, 0.7], 200), 5);
    assert_eq!(k::short_cover(&drop, 200), TagVerdict::decided(true));
    assert_eq!(
        k::short_cover(&drop, 200 + k::SHORT_MAX_STALE_DAYS + 1),
        TagVerdict::unknown(reasons::BALANCE_STALE)
    );
    let flat = k::short_signal(&mk(&[1.0, 1.0, 1.0, 1.0, 1.0, 0.9], 200), 5);
    assert_eq!(k::short_cover(&flat, 200), TagVerdict::decided(false));
    // Two observations are not "five back" (대표님 2026-10-10): undecided.
    let two = k::short_signal(&mk(&[1.0, 0.5], 200), 5);
    assert_eq!(
        k::short_cover(&two, 200),
        TagVerdict::unknown(reasons::BALANCE_SHORT)
    );
    let one = k::short_signal(&mk(&[1.0], 200), 5);
    assert_eq!(
        k::short_cover(&one, 200),
        TagVerdict::unknown(reasons::BALANCE_SHORT)
    );
    let zero_base = k::short_signal(&mk(&[0.0, 0.5], 200), 5);
    assert_eq!(
        k::short_cover(&zero_base, 200),
        TagVerdict::unknown(reasons::BALANCE_SHORT)
    );
    assert_eq!(
        k::short_cover(&k::short_signal(&[], 5), 200),
        TagVerdict::unknown(reasons::NO_BALANCE)
    );
}

// ── kr_status ───────────────────────────────────────────────────────────────

fn normal() -> StatusFields<'static> {
    // The 2026-06-01 probe answer of 005930 (tests/unit/test_stock_status.py).
    StatusFields {
        iscd_stat_cls_code: Some("55"),
        mrkt_warn_cls_code: Some("00"),
        sltr_yn: Some("N"),
        temp_stop_yn: Some("N"),
        mang_issu_cls_code: Some("N"),
    }
}

#[test]
fn designation_table() {
    assert_eq!(classify(&normal()), Designation::Clear { notices: vec![] });
    let masked_halt = StatusFields {
        temp_stop_yn: Some("Y"),
        ..normal()
    };
    assert_eq!(
        classify(&masked_halt),
        Designation::Blocked {
            blocks: vec![Block::TradingHalt],
            notices: vec![]
        }
    );
    let masked_mgmt = StatusFields {
        mang_issu_cls_code: Some("y"),
        iscd_stat_cls_code: Some("51"),
        ..normal()
    };
    assert_eq!(
        classify(&masked_mgmt),
        Designation::Blocked {
            blocks: vec![Block::Management],
            notices: vec![]
        }
    );
    let warn = StatusFields {
        mrkt_warn_cls_code: Some("02"),
        sltr_yn: Some("Y"),
        ..normal()
    };
    assert_eq!(
        classify(&warn),
        Designation::Blocked {
            blocks: vec![Block::InvestWarning, Block::Liquidation],
            notices: vec![]
        }
    );
    let caution = StatusFields {
        mrkt_warn_cls_code: Some("01"),
        iscd_stat_cls_code: Some("59"),
        ..normal()
    };
    assert_eq!(
        classify(&caution),
        Designation::Clear {
            notices: vec![Notice::InvestCaution, Notice::Overheat]
        }
    );
}

#[test]
fn designation_missing_field_is_unknown_not_clear() {
    let blank = StatusFields {
        temp_stop_yn: Some(" "),
        ..normal()
    };
    assert_eq!(
        classify(&blank),
        Designation::Unknown {
            missing: vec!["temp_stop_yn"],
            unknown_codes: vec![]
        }
    );
    let odd = StatusFields {
        iscd_stat_cls_code: Some("62"),
        ..normal()
    };
    assert_eq!(
        classify(&odd),
        Designation::Unknown {
            missing: vec![],
            unknown_codes: vec!["iscd_stat_cls_code=62".into()]
        }
    );
    // A stated block stands even when another field is missing.
    let halted = StatusFields {
        iscd_stat_cls_code: Some("58"),
        sltr_yn: None,
        ..normal()
    };
    assert!(matches!(classify(&halted), Designation::Blocked { .. }));
    assert!(matches!(
        classify(&StatusFields::default()),
        Designation::Unknown { .. }
    ));
}

#[test]
fn designation_from_the_lake_form() {
    use stock_data::kr_status::classify_features;
    // 005930's probe answer as stored: 55 · 0 · N N N.
    assert_eq!(
        classify_features([Some(55.0), Some(0.0), Some(0.0), Some(0.0), Some(0.0)]),
        Designation::Clear { notices: vec![] }
    );
    assert_eq!(
        classify_features([Some(55.0), Some(2.0), Some(0.0), Some(1.0), Some(0.0)]),
        Designation::Blocked {
            blocks: vec![Block::InvestWarning, Block::TradingHalt],
            notices: vec![]
        }
    );
    assert!(matches!(
        classify_features([Some(55.0), None, Some(0.0), Some(0.0), Some(0.0)]),
        Designation::Unknown { .. }
    ));
    assert!(matches!(
        classify_features([Some(55.5), Some(0.0), Some(0.0), Some(0.0), Some(0.0)]),
        Designation::Unknown { .. }
    ));
}

// ── macro_window ────────────────────────────────────────────────────────────

const MIN: i64 = 60 * 1_000_000_000;
const DAY: i64 = 1_440 * MIN;
/// 2026-10-14T12:30:00Z (a CPI release instant, 08:30 ET).
const CPI_AT: i64 = 1_791_981_000_000_000_000;

fn sched(kind: &str, country: &str, at: i64, known: i64, id: &str) -> ScheduleRow {
    ScheduleRow {
        known_at_ns: known,
        row: MacroReleaseRow {
            kind: kind.into(),
            country: Some(country.into()),
            scheduled_at_utc_ns: Some(at),
            event_id: Some(id.into()),
        },
    }
}

fn full_us(known: i64, far: i64) -> Vec<ScheduleRow> {
    ["FOMC", "CPI", "NFP", "PPI", "PCE", "GDP"]
        .iter()
        .map(|k| sched(k, "US", far, known, &format!("US:{k}:far")))
        .collect()
}

#[test]
fn macro_window_active_inactive_not_ready() {
    let known = CPI_AT - 2 * DAY;
    let far = CPI_AT + 20 * DAY;
    let mut rows = full_us(known, far);
    rows.push(sched("CPI", "US", CPI_AT, known, "US:BLS:CPI:2026-10-14"));
    // 30 minutes before: the PRE arm is open.
    match macro_window(CPI_AT - 30 * MIN, MarketId::Us, &rows, MAX_LEDGER_AGE_NS).unwrap() {
        MacroWindow::Active { windows } => {
            assert_eq!(windows.len(), 1);
            assert_eq!(windows[0].event_kind, EventKind::UsCpi);
            assert_eq!(windows[0].window_kind, WindowKind::Pre);
        }
        other => panic!("{other:?}"),
    }
    // Three hours after: closed, every kind scheduled ahead → inactive.
    assert_eq!(
        macro_window(CPI_AT + 180 * MIN, MarketId::Us, &rows, MAX_LEDGER_AGE_NS).unwrap(),
        MacroWindow::Inactive
    );
    // Without an FOMC row the schedule cannot say no window is open.
    let no_fomc: Vec<ScheduleRow> = rows
        .iter()
        .filter(|r| r.row.kind != "FOMC")
        .cloned()
        .collect();
    assert_eq!(
        macro_window(
            CPI_AT + 180 * MIN,
            MarketId::Us,
            &no_fomc,
            MAX_LEDGER_AGE_NS
        )
        .unwrap(),
        MacroWindow::NotReady {
            uncovered: vec![EventKind::UsFomc],
            stale: false
        }
    );
    // …but an open window is still a fact.
    assert_eq!(
        macro_window(CPI_AT - 30 * MIN, MarketId::Us, &no_fomc, MAX_LEDGER_AGE_NS)
            .unwrap()
            .code(),
        "ACTIVE"
    );
    // A ledger older than the limit is stale.
    let late = known + MAX_LEDGER_AGE_NS + DAY;
    assert!(matches!(
        macro_window(late, MarketId::Us, &rows, MAX_LEDGER_AGE_NS).unwrap(),
        MacroWindow::NotReady { stale: true, .. }
    ));
}

#[test]
fn macro_window_is_point_in_time() {
    let far = CPI_AT + 20 * DAY;
    let mut rows = full_us(CPI_AT - 2 * DAY, far);
    // The CPI date became known only an hour after the release: before that it is not a window.
    rows.push(sched(
        "CPI",
        "US",
        CPI_AT,
        CPI_AT + 60 * MIN,
        "US:BLS:CPI:2026-10-14",
    ));
    assert_eq!(
        macro_window(CPI_AT - 30 * MIN, MarketId::Us, &rows, MAX_LEDGER_AGE_NS).unwrap(),
        MacroWindow::Inactive
    );
    // A later revision of the same event moves the window from its own receipt on.
    let mut moved = full_us(CPI_AT - 2 * DAY, far);
    moved.push(sched("CPI", "US", CPI_AT, CPI_AT - 2 * DAY, "US:BLS:CPI:X"));
    moved.push(sched(
        "CPI",
        "US",
        CPI_AT + DAY,
        CPI_AT - DAY,
        "US:BLS:CPI:X",
    ));
    assert_eq!(
        macro_window(CPI_AT - 30 * MIN, MarketId::Us, &moved, MAX_LEDGER_AGE_NS).unwrap(),
        MacroWindow::Inactive
    );
}

#[test]
fn macro_window_kr_needs_kr_and_us_schedules() {
    let known = CPI_AT - 2 * DAY;
    let rows = full_us(known, CPI_AT + 20 * DAY);
    match macro_window(CPI_AT, MarketId::Kr, &rows, MAX_LEDGER_AGE_NS).unwrap() {
        MacroWindow::NotReady { uncovered, stale } => {
            assert!(!stale);
            assert_eq!(
                uncovered,
                vec![
                    EventKind::KrCpi,
                    EventKind::KrEmployment,
                    EventKind::KrIndustrialActivity
                ]
            );
        }
        other => panic!("{other:?}"),
    }
}
