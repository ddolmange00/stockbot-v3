//! `STRATEGY.md` §7-2 ACCUMULATE 매수 계획 — the weekly tranche schedule
//! (대표님 확정 2026-09-27) and the tranche sizing chain (§7-2 "ACCUMULATE
//! 사이징 계약").
//!
//! # Schedule
//!
//! Twelve tranches over twelve **trading weeks** — a Monday-to-Sunday week
//! of the market's calendar with at least one open day. The plan's first
//! tranche is bought in its start week; tranche `k` belongs to the `k`-th
//! trading week counted from that week. A week of only closed days uses no
//! tranche; a week whose tranche was not bought is not made up later (§7-2
//! "보류 회차를 뒤에 몰아 사지 않는다"). Due, on an open day: no plan yet (the
//! first tranche — its gates are the package's guard and the planner's), or
//! the current trading week is the `k`-th, `k ≤ 12`, and holds no bought
//! tranche. On a closed day nothing is due. A day the calendar does not know
//! is not decided.
//!
//! # Sizing (per account, never past its rules)
//!
//! ```text
//! target     = capital_base × target_weight_bps / 10 000          fixed when the plan starts
//! scheduled  = floor(target / 12)                                 equal tranches (never "remaining / 12")
//! mult       = clamp(grade × regime, 0.25, 2.0)                   grade A 1.5 · B 1.0 (C is no entry); regime floor 0.5
//! amount     = floor(scheduled × mult)
//! qty        = floor(amount / limit)
//! qty        ≤ floor(ADV × 1 % / limit)                           participation (§6)
//! qty        ≤ floor((10 % × capital − held) / limit)             one name ≤ 10 % (§6), held incl. working buys
//! over-5 %   : a name above 5 % of capital keeps the sum of such names ≤ 40 % (§6)
//! ```
//!
//! No regime producer exists: the regime multiplier is 1.0 and the result says
//! so (`regime_neutral`). Every figure is an integer at the account's money
//! scale; the only division is a floor.

use std::collections::BTreeSet;

use chrono::{Datelike, Days, NaiveDate};
use serde::Serialize;
use stock_data::calendar::TradingDayVerdict;

use super::Grade;

/// Tranches in a plan (`EQUAL_12_TRANCHE_V1`).
pub const TRANCHES: u32 = 12;
/// Parts per million.
pub const PPM: i128 = 1_000_000;
/// Grade A's multiplier (§7-2 ②).
pub const GRADE_A_PPM: i128 = 1_500_000;
/// Grade B's multiplier.
pub const GRADE_B_PPM: i128 = 1_000_000;
/// The regime multiplier's floor (§3-4).
pub const REGIME_FLOOR_PPM: i128 = 500_000;
/// The clamp of `grade × regime` (§7-2 회차 실행액).
pub const MULT_MIN_PPM: i128 = 250_000;
pub const MULT_MAX_PPM: i128 = 2_000_000;
/// Participation: 1 % of ADV (§6), in basis points.
pub const ADV_PARTICIPATION_BP: i128 = 100;
/// One name at most 10 % of capital (§6), in basis points.
pub const POSITION_CAP_BP: i128 = 1_000;
/// Names above 5 % of capital …
pub const LARGE_POSITION_BP: i128 = 500;
/// … together at most 40 %.
pub const LARGE_SUM_CAP_BP: i128 = 4_000;
const BP: i128 = 10_000;

/// A running plan: the day its first tranche was bought and the trading
/// weeks (their Mondays) that hold a bought tranche.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccPlan {
    pub start: Option<NaiveDate>,
    pub bought_weeks: BTreeSet<NaiveDate>,
}

/// Where the plan stands on a date.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlanState {
    NoPlan,
    Active,
    Complete,
}

impl PlanState {
    pub const fn code(self) -> &'static str {
        match self {
            PlanState::NoPlan => "NO_PLAN",
            PlanState::Active => "ACTIVE",
            PlanState::Complete => "COMPLETE",
        }
    }
}

/// The tranche verdict on one date.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TrancheDue {
    /// `None` when the calendar does not know a day it needs.
    pub due: Option<bool>,
    /// The tranche number of the current trading week (1-based), when a plan
    /// or its first tranche applies.
    pub index: Option<u32>,
    pub state: PlanState,
    /// Monday of the date's week.
    pub week: NaiveDate,
    pub reason: String,
}

/// Monday of `date`'s week.
pub fn week_of(date: NaiveDate) -> NaiveDate {
    date - Days::new(u64::from(date.weekday().num_days_from_monday()))
}

/// Whether the week starting `monday` has an open day; `None` = unknown.
fn trading_week(calendar: &dyn TradingDayVerdict, monday: NaiveDate) -> Option<bool> {
    let mut any = false;
    for offset in 0..7 {
        any |= calendar.is_open_day(monday + Days::new(offset))?;
    }
    Some(any)
}

/// The schedule on `date` (module doc).
pub fn tranche_due(
    plan: &AccPlan,
    calendar: &dyn TradingDayVerdict,
    date: NaiveDate,
) -> TrancheDue {
    let week = week_of(date);
    let verdict =
        |due: Option<bool>, index: Option<u32>, state: PlanState, reason: String| TrancheDue {
            due,
            index,
            state,
            week,
            reason,
        };
    let Some(open) = calendar.is_open_day(date) else {
        return verdict(
            None,
            None,
            PlanState::NoPlan,
            "달력이 모르는 날".to_string(),
        );
    };
    let Some(start) = plan.start else {
        return if open {
            verdict(
                Some(true),
                Some(1),
                PlanState::NoPlan,
                "계획 없음 — 첫 회차".to_string(),
            )
        } else {
            verdict(Some(false), None, PlanState::NoPlan, "휴장일".to_string())
        };
    };
    let mut index = 0_u32;
    let mut monday = week_of(start);
    while monday <= week {
        match trading_week(calendar, monday) {
            None => {
                return verdict(
                    None,
                    None,
                    PlanState::Active,
                    format!("거래일 달력에 {monday} 주의 개장 여부 없음"),
                );
            }
            Some(true) => index += 1,
            Some(false) => {}
        }
        monday = monday + Days::new(7);
    }
    if index > TRANCHES {
        return verdict(
            Some(false),
            None,
            PlanState::Complete,
            format!("{TRANCHES}회차 끝"),
        );
    }
    if !open {
        return verdict(
            Some(false),
            Some(index),
            PlanState::Active,
            "휴장일".to_string(),
        );
    }
    if plan.bought_weeks.contains(&week) {
        return verdict(
            Some(false),
            Some(index),
            PlanState::Active,
            format!("이번 주({week}) {index}회차 매수됨"),
        );
    }
    verdict(
        Some(true),
        Some(index),
        PlanState::Active,
        format!("{index}회차 — 이번 주 미매수"),
    )
}

/// What one tranche sizing reads, at the account's money scale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrancheSizing {
    /// The account's capital (`AccountSnapshot::capital_base`).
    pub capital_base: i128,
    pub target_weight_bps: u32,
    /// The plan's target when it started; `None` = this tranche starts it.
    pub plan_target: Option<i128>,
    pub grade: Grade,
    /// The regime multiplier in ppm; `None` = no producer (1.0).
    pub regime_ppm: Option<i128>,
    /// The order's limit price (same scale).
    pub limit: i128,
    /// 20-day ADV turnover; `None` = not known (not clipped, stated).
    pub adv_turnover: Option<i128>,
    /// This name's notional held, working buys included.
    pub held: i128,
    /// Every other name's notional.
    pub others: Vec<i128>,
}

/// A sized tranche.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TrancheSize {
    pub target: i128,
    pub scheduled: i128,
    pub mult_ppm: i128,
    pub amount: i128,
    pub qty: i128,
    pub regime_neutral: bool,
    pub adv_clipped: bool,
    pub cap_clipped: bool,
}

/// Why a tranche cannot be sized: `CAPITAL_DENY` | `LIQUIDITY_DENY` |
/// `SAFETY_DENY`, and the sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SizeRefusal {
    pub code: &'static str,
    pub why: String,
}

/// The §7-2 chain (module doc).
pub fn size_tranche(s: &TrancheSizing) -> Result<TrancheSize, SizeRefusal> {
    let refuse = |code: &'static str, why: String| Err(SizeRefusal { code, why });
    if s.capital_base <= 0 || s.limit <= 0 {
        return refuse(
            "SAFETY_DENY",
            format!(
                "자본 {} 또는 지정가 {} 가 양수가 아님",
                s.capital_base, s.limit
            ),
        );
    }
    let grade_ppm = match s.grade {
        Grade::A => GRADE_A_PPM,
        Grade::B => GRADE_B_PPM,
        Grade::C => return refuse("SAFETY_DENY", "등급 C 는 편입 자격이 없음".to_string()),
    };
    let regime = s.regime_ppm.unwrap_or(PPM).max(REGIME_FLOOR_PPM);
    let mult = (grade_ppm * regime / PPM).clamp(MULT_MIN_PPM, MULT_MAX_PPM);
    let target = s
        .plan_target
        .unwrap_or(s.capital_base * i128::from(s.target_weight_bps) / BP);
    let scheduled = target / i128::from(TRANCHES);
    let amount = scheduled * mult / PPM;
    let mut qty = amount / s.limit;
    if qty < 1 {
        return refuse(
            "CAPITAL_DENY",
            format!("회차 금액 {amount} 이 지정가 {} 에서 1주 미만", s.limit),
        );
    }
    let mut adv_clipped = false;
    if let Some(adv) = s.adv_turnover {
        let cap = adv * ADV_PARTICIPATION_BP / BP / s.limit;
        if cap < qty {
            qty = cap;
            adv_clipped = true;
        }
        if qty < 1 {
            return refuse(
                "LIQUIDITY_DENY",
                format!("ADV {adv} 의 1% 가 지정가 {} 에서 1주 미만", s.limit),
            );
        }
    }
    let mut cap_clipped = false;
    let one_name = s.capital_base * POSITION_CAP_BP / BP - s.held;
    let cap_qty = one_name.max(0) / s.limit;
    if cap_qty < qty {
        qty = cap_qty;
        cap_clipped = true;
    }
    let large = s.capital_base * LARGE_POSITION_BP / BP;
    let others_large: i128 = s.others.iter().filter(|n| **n > large).sum();
    let sum_cap = s.capital_base * LARGE_SUM_CAP_BP / BP;
    if s.held + qty * s.limit > large && others_large + s.held + qty * s.limit > sum_cap {
        // Either stay at or under 5 %, or keep the large names' sum at 40 %.
        let stay_small = (large - s.held).max(0) / s.limit;
        let fit_sum = (sum_cap - others_large - s.held).max(0) / s.limit;
        let limit_qty = stay_small.max(fit_sum).min(qty);
        if limit_qty < qty {
            qty = limit_qty;
            cap_clipped = true;
        }
    }
    if qty < 1 {
        return refuse(
            "CAPITAL_DENY",
            "종목 10% 또는 5% 초과 합 40% 한도가 1주도 남기지 않음".to_string(),
        );
    }
    Ok(TrancheSize {
        target,
        scheduled,
        mult_ppm: mult,
        amount,
        qty,
        regime_neutral: s.regime_ppm.is_none(),
        adv_clipped,
        cap_clipped,
    })
}
