//! The selection-quality axis (`STRATEGY.md` §3-2a, owner approval 2026-10-07, PLAN STR-30) —
//! **observation only**: the rows are weight-0 facts the runner records as candidate tags for tag
//! edge; no gate, grade, rank or size reads them until the §11 promotion.
//!
//! The definitions are the research's, exactly (`scripts/research/acc_factor_search.py` at
//! 306ef0fe, `docs/research/2026-10-06-acc-factor-search/README.md` "재무 지표 단계"), pinned by
//! `tests/selection_golden.rs`:
//!
//! * **Bars** = every common KR lane (`[0-9A-Z]{5}0`) on its corporate-action view
//!   ([`crate::daily_view`], the `bars_view_panel` values), aligned on the market calendar
//!   (dates where ≥ [`MIN_SESSION_LANES`] lanes hold a bar). Prices and the traded value pass
//!   through `f32` as the research's matrices did.
//! * **Factors at the as-of session** ([`technical_at`]): pandas semantics — the close is carried
//!   over at most 10 missing sessions (`ffill(limit=10)`), a rolling window counts the non-missing
//!   values in its last `n` sessions and needs `min_periods` of them, standard deviations are
//!   sample (ddof 1), a segment changes at each session following a cut.
//! * **Turnover** for the liquidity floor = the bar's stored traded value, else close × volume on
//!   the view (`adv20_research`). It is **not** the runner's floor input (that one fills a missing
//!   value from `daily_values`, DAT-28) — kept as the research measured it until the next
//!   preregistration re-measures with the official values.
//! * **Population**: a bar at the session (unfilled close) ∧ close ≥ ₩1,000 ∧ `adv20_research` ≥
//!   ₩1bn ∧ 252 sessions in one segment ∧ all eight technical factors computable. A name outside it
//!   gets `eligible = 0` and `ineligible_bits` ([`Ineligible`]).
//! * **Financials** ([`select_annual`], `plan/DAT.md` DAT-11): annual KRW rows filed by the as-of
//!   session (`available_date` ≤ S — a date-only receipt counts from the next session, the decision
//!   being on S + 1) and ingested by the cutoff; the newest fiscal year known, consolidated before
//!   separate, the latest receipt within it (an amendment of that year), the two DART API rows of
//!   one receipt merged field by field. The research took the latest receipt over all years — an
//!   older year's late amendment could displace the newer report there (no measured cohort had
//!   one); here it cannot.
//! * **Rules** = the mean of the factors' percentile ranks within the population (ties averaged,
//!   a name missing a factor has no score), top 10 % by the score's descending percentile:
//!   ⓐ `near_high + trend_tpl + cash_quality` · ⓑ `near_high + earn_yield`. A rule is `Unknown`
//!   (quality `MISSING`, never 0) for a name outside the population or without the rule's
//!   financial input.

use std::collections::BTreeMap;

use chrono::NaiveDate;

use crate::daily_view::ViewSeries;
use crate::staging::PeriodRow;

/// Feature set of the axis.
pub const SET_SELECT: &str = "scrin_select";
/// Lanes a date needs to be a market session (`scan_setups::MIN_SESSION_LANES`).
pub const MIN_SESSION_LANES: usize = 100;
/// Sessions of history the factors need behind the as-of session (252-session window, the
/// 200-session average 22 sessions back, the 10-session carry, room).
pub const HISTORY_SESSIONS: usize = 300;
/// Price floor, won (research `MIN_PRICE["KR"]`).
pub const MIN_PRICE: f64 = 1_000.0;
/// 20-session average traded-value floor, won (research `MIN_TURNOVER["KR"]`).
pub const MIN_TURNOVER: f64 = 1.0e9;
/// The share of the population a rule selects.
pub const TOP_SHARE: f64 = 0.10;

/// Whether `id` is a KR common share code (research `common_filter`).
pub fn is_common(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 6
        && b[5] == b'0'
        && b[..5]
            .iter()
            .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
}

/// The sessions (ascending) at least [`MIN_SESSION_LANES`] lanes hold a bar on.
pub fn calendar(lanes: &BTreeMap<String, ViewSeries>) -> Vec<NaiveDate> {
    let mut count: BTreeMap<NaiveDate, usize> = BTreeMap::new();
    for s in lanes.values() {
        for d in &s.days {
            *count.entry(*d).or_default() += 1;
        }
    }
    count
        .into_iter()
        .filter(|&(_, n)| n >= MIN_SESSION_LANES)
        .map(|(d, _)| d)
        .collect()
}

/// One lane on the calendar: `None` = no bar that session (research `NaN`).
#[derive(Clone, Debug, PartialEq)]
pub struct Aligned {
    pub close: Vec<Option<f64>>,
    pub high: Vec<Option<f64>>,
    pub low: Vec<Option<f64>>,
    pub turnover: Vec<Option<f64>>,
    /// Segment number, carried forward over missing sessions; `None` before the first bar.
    pub seg: Vec<Option<i64>>,
}

fn f32ed(v: f64) -> f64 {
    f64::from(v as f32)
}

/// `s` on `cal` — values through `f32`, the traded value filled with close × volume where the
/// bar states none, the segment counted at each session following a cut.
pub fn align(s: &ViewSeries, cal: &[NaiveDate]) -> Aligned {
    let n = cal.len();
    let pos: BTreeMap<NaiveDate, usize> = cal.iter().enumerate().map(|(i, d)| (*d, i)).collect();
    let mut out = Aligned {
        close: vec![None; n],
        high: vec![None; n],
        low: vec![None; n],
        turnover: vec![None; n],
        seg: vec![None; n],
    };
    let mut seg = 0i64;
    let mut own_seg: Vec<(usize, i64)> = Vec::new();
    for (k, day) in s.days.iter().enumerate() {
        if s.cuts.contains(day) {
            seg += 1;
        }
        let Some(&i) = pos.get(day) else { continue };
        let close = f32ed(s.close[k]);
        out.close[i] = Some(close);
        out.high[i] = Some(f32ed(s.high[k]));
        out.low[i] = Some(f32ed(s.low[k]));
        let tv = s.turnover[k].unwrap_or(s.close[k] * s.volume[k]);
        out.turnover[i] = Some(f32ed(tv));
        own_seg.push((i, seg));
    }
    // seg = cumsum on the lane's own days, reindexed then forward-filled.
    let mut last: Option<i64> = None;
    let mut next = own_seg.iter().peekable();
    for i in 0..n {
        while let Some(&&(j, v)) = next.peek() {
            if j == i {
                last = Some(v);
                next.next();
            } else {
                break;
            }
        }
        out.seg[i] = last;
    }
    out
}

/// `close.ffill(limit=10)`.
fn carried(close: &[Option<f64>]) -> Vec<Option<f64>> {
    let mut out = Vec::with_capacity(close.len());
    let (mut last, mut gap) = (None, 0usize);
    for &v in close {
        match v {
            Some(x) => {
                last = Some(x);
                gap = 0;
                out.push(Some(x));
            }
            None => {
                gap += 1;
                out.push(if gap <= 10 { last } else { None });
            }
        }
    }
    out
}

/// The non-missing values of `x` in the `n` sessions ending at `i`, when there are at least
/// `min` of them (pandas `rolling(n, min_periods=min)`).
fn window(x: &[Option<f64>], i: usize, n: usize, min: usize) -> Option<Vec<f64>> {
    let from = (i + 1).saturating_sub(n);
    let v: Vec<f64> = x[from..=i].iter().flatten().copied().collect();
    (v.len() >= min).then_some(v)
}

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len() as f64
}

fn std1(v: &[f64]) -> Option<f64> {
    (v.len() >= 2).then(|| {
        let m = mean(v);
        (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (v.len() - 1) as f64).sqrt()
    })
}

fn at(x: &[Option<f64>], i: usize, lag: usize) -> Option<f64> {
    i.checked_sub(lag).and_then(|j| x[j])
}

fn same_seg(seg: &[Option<i64>], i: usize, lag: usize) -> bool {
    match (seg[i], i.checked_sub(lag).and_then(|j| seg[j])) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// The eight technical factors, the research's 20-session turnover and its 252-session test, at
/// calendar index `i`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Technical {
    pub mom_12_1: Option<f64>,
    pub mom_6: Option<f64>,
    pub near_high: Option<f64>,
    pub trend_tpl: Option<f64>,
    pub tight_base: Option<f64>,
    pub vol_contract: Option<f64>,
    pub turnover_surge: Option<f64>,
    pub low_vol: Option<f64>,
    pub adv20_research: Option<f64>,
    pub ok252: bool,
}

impl Technical {
    /// The eight factors in the research's order (`T_FACTORS` less `sector_rs`).
    pub fn eight(&self) -> [Option<f64>; 8] {
        [
            self.mom_12_1,
            self.mom_6,
            self.near_high,
            self.trend_tpl,
            self.tight_base,
            self.vol_contract,
            self.turnover_surge,
            self.low_vol,
        ]
    }
}

fn div(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) if b != 0.0 => Some(a / b),
        (Some(a), Some(_)) => Some(if a == 0.0 {
            f64::NAN
        } else {
            a.signum() * f64::INFINITY
        }),
        _ => None,
    }
    .filter(|v| !v.is_nan())
}

/// The research's `technical_factors` at index `i` of `a`.
pub fn technical_at(a: &Aligned, i: usize) -> Technical {
    let cf = carried(&a.close);
    let ok252 = same_seg(&a.seg, i, 251) && at(&cf, i, 251).is_some();
    let gate = |v: Option<f64>, ok: bool| v.filter(|_| ok);
    let mom_12_1 = gate(div(at(&cf, i, 21), at(&cf, i, 251)).map(|v| v - 1.0), ok252);
    let mom_6 = gate(
        div(cf[i], at(&cf, i, 126)).map(|v| v - 1.0),
        same_seg(&a.seg, i, 126),
    );
    let hi252 = window(&a.high, i, 252, 230).map(|v| v.iter().copied().fold(f64::MIN, f64::max));
    let near_high = gate(div(cf[i], hi252), ok252);
    let sma = |j: Option<usize>, n: usize, min: usize| {
        j.and_then(|j| window(&cf, j, n, min)).map(|v| mean(&v))
    };
    let (s50, s150, s200) = (
        sma(Some(i), 50, 45),
        sma(Some(i), 150, 135),
        sma(Some(i), 200, 180),
    );
    let s200_22 = sma(i.checked_sub(22), 200, 180);
    let gt = |x: Option<f64>, y: Option<f64>| matches!((x, y), (Some(x), Some(y)) if x > y);
    let tpl = gt(s50, s150)
        && gt(s150, s200)
        && gt(s200, s200_22)
        && near_high.is_some_and(|v| v >= 0.75);
    let trend_tpl = ok252.then_some(if tpl { 1.0 } else { 0.0 });
    let tight_base = gate(
        match (window(&a.high, i, 60, 54), window(&a.low, i, 60, 54)) {
            (Some(h), Some(l)) => div(
                Some(h.iter().copied().fold(f64::MIN, f64::max)),
                Some(l.iter().copied().fold(f64::MAX, f64::min)),
            )
            .map(|v| v - 1.0),
            _ => None,
        },
        same_seg(&a.seg, i, 59),
    );
    let r: Vec<Option<f64>> = (0..a.close.len())
        .map(|j| {
            if !same_seg(&a.seg, j, 1) {
                return None;
            }
            match (cf[j], at(&cf, j, 1)) {
                (Some(x), Some(y)) if y > 0.0 && x > 0.0 => Some(f64::from(((x / y) as f32).ln())),
                _ => None,
            }
        })
        .collect();
    let sd20 = window(&r, i, 20, 18).and_then(|v| std1(&v));
    let sd120 = window(&r, i, 120, 108).and_then(|v| std1(&v));
    let vol_contract = div(sd20, sd120);
    let tv20 = window(&a.turnover, i, 20, 18).map(|v| mean(&v));
    let tv120 = window(&a.turnover, i, 120, 108).map(|v| mean(&v));
    Technical {
        mom_12_1,
        mom_6,
        near_high,
        trend_tpl,
        tight_base,
        vol_contract,
        turnover_surge: div(tv20, tv120),
        low_vol: sd120,
        adv20_research: tv20,
        ok252,
    }
}

/// Why a name is outside the population (`ineligible_bits`, OR-ed).
pub struct Ineligible;

impl Ineligible {
    /// No bar at the as-of session.
    pub const NO_BAR: i64 = 1;
    /// Close under [`MIN_PRICE`].
    pub const PRICE: i64 = 2;
    /// `adv20_research` under [`MIN_TURNOVER`] or not computable.
    pub const TURNOVER: i64 = 4;
    /// Fewer than 252 sessions in one segment (short history or a cut inside it).
    pub const HISTORY: i64 = 8;
    /// One of the eight technical factors not computable.
    pub const FACTOR: i64 = 16;
}

/// The population test at the as-of session: `0` = eligible, else [`Ineligible`] bits.
pub fn ineligible_bits(close_at: Option<f64>, t: &Technical) -> i64 {
    let mut bits = 0;
    match close_at {
        None => bits |= Ineligible::NO_BAR,
        Some(c) if c < MIN_PRICE => bits |= Ineligible::PRICE,
        Some(_) => {}
    }
    if !t.adv20_research.is_some_and(|v| v >= MIN_TURNOVER) {
        bits |= Ineligible::TURNOVER;
    }
    if !t.ok252 {
        bits |= Ineligible::HISTORY;
    }
    if t.eight().iter().any(Option::is_none) {
        bits |= Ineligible::FACTOR;
    }
    bits
}

/// The annual statement a name is judged on (module doc, "Financials").
#[derive(Clone, Debug, PartialEq)]
pub struct Annual {
    pub fiscal_year: i32,
    /// `CONSOLIDATED` | `SEPARATE`.
    pub scope: String,
    /// DART receipt number.
    pub receipt: String,
    pub available_date: i32,
    pub eps: Option<f64>,
    pub operating_profit: Option<f64>,
    pub operating_cash_flow: Option<f64>,
}

/// The receipt a period row was filed under (the source revision's second part).
pub(crate) fn receipt_of(row: &PeriodRow) -> &str {
    row.source_revision
        .split(':')
        .nth(1)
        .unwrap_or(&row.source_revision)
}

/// The annual rows one name is judged on ([`select_annual`]'s rule for any market): of one fiscal
/// year, consolidated before separate, the latest receipt within it, its rows (the two DART API
/// rows of one receipt) read field by field.
#[derive(Clone, Debug, PartialEq)]
pub struct AnnualPick<'a> {
    pub fiscal_year: i32,
    /// `CONSOLIDATED` | `SEPARATE`.
    pub scope: &'static str,
    /// The receipt (DART receipt number; the SEC rows' own revision token).
    pub receipt: &'a str,
    pub available_date: i32,
    /// The rows of that receipt, input order.
    pub rows: Vec<&'a PeriodRow>,
}

impl AnnualPick<'_> {
    /// The first of the receipt's rows that states `name`.
    pub fn field(&self, name: &str) -> Option<f64> {
        self.rows.iter().find_map(|r| r.number(name))
    }

    /// The amounts' currency (the first row's).
    pub fn currency(&self) -> &str {
        self.rows.first().map_or("", |r| r.currency.as_str())
    }
}

/// The annual statement of fiscal year `year` (the newest known when `None`) of one name, filed by
/// session `as_of` (date32, `available_date ≤ as_of`) and ingested by `cutoff_ns`, in `currency`
/// when one is named; `None` when that year has no such row.
pub fn pick_annual<'a>(
    rows: &[&'a PeriodRow],
    as_of: i32,
    cutoff_ns: i64,
    currency: Option<&str>,
    year: Option<i32>,
) -> Option<AnnualPick<'a>> {
    let known: Vec<&'a PeriodRow> = rows
        .iter()
        .copied()
        .filter(|r| {
            r.period_type == "ANNUAL"
                && currency.is_none_or(|c| r.currency == c)
                && r.ingested_at_ns <= cutoff_ns
                && r.available_date.is_some_and(|d| d <= as_of)
                && matches!(r.statement_scope.as_str(), "CONSOLIDATED" | "SEPARATE")
        })
        .collect();
    let year = match year {
        Some(year) => year,
        None => known.iter().map(|r| r.fiscal_year).max()?,
    };
    let in_year: Vec<&'a PeriodRow> = known
        .into_iter()
        .filter(|r| r.fiscal_year == year)
        .collect();
    let scope = if in_year.iter().any(|r| r.statement_scope == "CONSOLIDATED") {
        "CONSOLIDATED"
    } else {
        "SEPARATE"
    };
    let scoped: Vec<&'a PeriodRow> = in_year
        .into_iter()
        .filter(|r| r.statement_scope == scope)
        .collect();
    let latest = scoped
        .iter()
        .map(|r| (r.available_date.unwrap_or(i32::MIN), receipt_of(r)))
        .max()?;
    let same: Vec<&'a PeriodRow> = scoped
        .into_iter()
        .filter(|r| (r.available_date.unwrap_or(i32::MIN), receipt_of(r)) == latest)
        .collect();
    Some(AnnualPick {
        fiscal_year: year,
        scope,
        receipt: latest.1,
        available_date: latest.0,
        rows: same,
    })
}

/// The annual statement of one name known at session `as_of` (date32) and `cutoff_ns`: KRW rows,
/// the newest fiscal year ([`pick_annual`]).
pub fn select_annual(rows: &[&PeriodRow], as_of: i32, cutoff_ns: i64) -> Option<Annual> {
    let pick = pick_annual(rows, as_of, cutoff_ns, Some("KRW"), None)?;
    Some(Annual {
        fiscal_year: pick.fiscal_year,
        scope: pick.scope.to_string(),
        receipt: pick.receipt.to_string(),
        available_date: pick.available_date,
        eps: pick.field("eps"),
        operating_profit: pick.field("operating_profit"),
        operating_cash_flow: pick.field("operating_cash_flow"),
    })
}

/// `cash_quality`: operating cash flow > 0 ∧ operating profit > 0 (1/0), `None` when either is
/// missing.
pub fn cash_quality(a: &Annual) -> Option<f64> {
    match (a.operating_cash_flow, a.operating_profit) {
        (Some(ocf), Some(op)) => Some(if ocf > 0.0 && op > 0.0 { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// One name of the population with the rules' factors.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub id: String,
    pub near_high: f64,
    pub trend_tpl: f64,
    pub cash_quality: Option<f64>,
    pub earn_yield: Option<f64>,
}

/// pandas `rank(pct=True)` (method average) over the present values, `ascending`.
pub(crate) fn pct_rank(values: &[Option<f64>], ascending: bool) -> Vec<Option<f64>> {
    let mut idx: Vec<usize> = (0..values.len()).filter(|&i| values[i].is_some()).collect();
    let key = |i: usize| {
        let v = values[i].unwrap_or(0.0);
        if ascending { v } else { -v }
    };
    idx.sort_by(|&a, &b| key(a).total_cmp(&key(b)));
    let n = idx.len() as f64;
    let mut out = vec![None; values.len()];
    let mut k = 0;
    while k < idx.len() {
        let mut j = k;
        while j + 1 < idx.len() && key(idx[j + 1]) == key(idx[k]) {
            j += 1;
        }
        let avg = ((k + 1 + j + 1) as f64) / 2.0;
        for &i in &idx[k..=j] {
            out[i] = Some(avg / n);
        }
        k = j + 1;
    }
    out
}

/// A rule's score percentile (descending, 0 = best) and verdict per member, in input order.
pub fn rule(
    members: &[Member],
    factors: &[fn(&Member) -> Option<f64>],
) -> Vec<(Option<f64>, Option<bool>)> {
    let ranks: Vec<Vec<Option<f64>>> = factors
        .iter()
        .map(|f| pct_rank(&members.iter().map(f).collect::<Vec<_>>(), true))
        .collect();
    let score: Vec<Option<f64>> = (0..members.len())
        .map(|i| {
            let parts: Option<Vec<f64>> = ranks.iter().map(|r| r[i]).collect();
            parts.map(|p| mean(&p))
        })
        .collect();
    let desc = pct_rank(&score, false);
    desc.into_iter()
        .map(|p| (p, p.map(|p| p <= TOP_SHARE)))
        .collect()
}

/// Rule ⓐ factors.
pub const RULE_A: [fn(&Member) -> Option<f64>; 3] = [
    |m| Some(m.near_high),
    |m| Some(m.trend_tpl),
    |m| m.cash_quality,
];
/// Rule ⓑ factors.
pub const RULE_B: [fn(&Member) -> Option<f64>; 2] = [|m| Some(m.near_high), |m| m.earn_yield];

/// Sessions of a lane's own bars the D3 filter's drawdown reads (`dd756`, S1 F06 —
/// `docs/research/2026-10-12-d3-filter-forward/PREREGISTRATION.md`).
pub const DD_SESSIONS: usize = 756;
/// The D3 filter's drawdown bound: `dd756 ≤` this is a hit (S1 cohort Z DEV F06 first quintile edge
/// −0.5426, frozen by the preregistration).
pub const D3F_DD_BOUND: f64 = -0.543;

/// `close / max(close of the last DD_SESSIONS bars) − 1` of `s` at `session` — the lane's own bars
/// (not the market calendar), all inside one segment (no cut after the window's first bar), as S1's
/// F06 (`s1_selection.py` `lane_features`). `None`: no bar at `session`, fewer bars, a cut inside.
pub fn drawdown_at(s: &ViewSeries, session: NaiveDate, n: usize) -> Option<f64> {
    let k = s.days.binary_search(&session).ok()?;
    let first = k.checked_sub(n.checked_sub(1)?)?;
    if s.days[first + 1..=k].iter().any(|d| s.cuts.contains(d)) {
        return None;
    }
    let max = s.close[first..=k]
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    (max.is_finite() && max > 0.0).then(|| s.close[k] / max - 1.0)
}

/// Whether [`drawdown_at`] at `session` is unknown only for want of older bars: the lane has a bar
/// at `session`, fewer than `n` bars up to it and no cut after its first bar — a longer read can
/// decide it; a cut inside cannot.
pub fn drawdown_wants_history(s: &ViewSeries, session: NaiveDate, n: usize) -> bool {
    let Ok(k) = s.days.binary_search(&session) else {
        return false;
    };
    k + 1 < n && !s.days[1..=k].iter().any(|d| s.cuts.contains(d))
}

/// The D3 filter on one name (preregistration §0): `Some(true)` when the drawdown is at or below
/// [`D3F_DD_BOUND`] **or** the latest annual operating profit is not positive (either alone
/// decides a hit), `Some(false)` when both are known and neither holds, `None` otherwise — an
/// undecided filter is never a clear one.
pub fn d3_filter(dd: Option<f64>, operating_profit_positive: Option<bool>) -> Option<bool> {
    let deep = dd.map(|d| d <= D3F_DD_BOUND);
    match (deep, operating_profit_positive) {
        (Some(true), _) | (_, Some(false)) => Some(true),
        (Some(false), Some(true)) => Some(false),
        _ => None,
    }
}

/// The axis for one name at the as-of session.
#[derive(Clone, Debug, PartialEq)]
pub struct Judged {
    pub id: String,
    pub technical: Technical,
    pub close: Option<f64>,
    pub ineligible_bits: i64,
    pub annual: Option<Annual>,
    pub cash_quality: Option<f64>,
    pub earn_yield: Option<f64>,
    pub pctile_a: Option<f64>,
    pub rule_a: Option<bool>,
    pub pctile_b: Option<f64>,
    pub rule_b: Option<bool>,
}

/// The axis over `lanes` (common KR lanes on their view) at the last calendar session on or
/// before `as_of` (date32), with each name's annual rows. Returns that session and one entry per
/// lane that has a calendar index there.
pub fn judge(
    lanes: &BTreeMap<String, ViewSeries>,
    periods: &BTreeMap<String, Vec<&PeriodRow>>,
    as_of: i32,
    cutoff_ns: i64,
) -> Option<(NaiveDate, Vec<Judged>)> {
    let owned: BTreeMap<String, ViewSeries> = lanes
        .iter()
        .filter(|(id, _)| is_common(id))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let cal = calendar(&owned);
    let limit = crate::time::date_of(as_of)?;
    let i = cal.iter().rposition(|d| *d <= limit)?;
    let session = cal[i];
    let s32 = crate::time::date32(session);
    let mut judged: Vec<Judged> = Vec::new();
    for (id, series) in &owned {
        let a = align(series, &cal[..=i]);
        let t = technical_at(&a, i);
        let close = a.close[i];
        let bits = ineligible_bits(close, &t);
        let annual = periods
            .get(id)
            .and_then(|rows| select_annual(rows, s32, cutoff_ns));
        let cq = annual.as_ref().and_then(cash_quality);
        let ey = match (annual.as_ref().and_then(|x| x.eps), close) {
            (Some(eps), Some(c)) if c != 0.0 => Some(eps / c),
            _ => None,
        };
        judged.push(Judged {
            id: id.clone(),
            technical: t,
            close,
            ineligible_bits: bits,
            annual,
            cash_quality: cq,
            earn_yield: ey,
            pctile_a: None,
            rule_a: None,
            pctile_b: None,
            rule_b: None,
        });
    }
    let pop: Vec<usize> = (0..judged.len())
        .filter(|&k| judged[k].ineligible_bits == 0)
        .collect();
    let members: Vec<Member> = pop
        .iter()
        .map(|&k| {
            let j = &judged[k];
            Member {
                id: j.id.clone(),
                near_high: j.technical.near_high.unwrap_or(f64::NAN),
                trend_tpl: j.technical.trend_tpl.unwrap_or(f64::NAN),
                cash_quality: j.cash_quality,
                earn_yield: j.earn_yield,
            }
        })
        .collect();
    let a = rule(&members, &RULE_A);
    let b = rule(&members, &RULE_B);
    for (n, &k) in pop.iter().enumerate() {
        judged[k].pctile_a = a[n].0;
        judged[k].rule_a = a[n].1;
        judged[k].pctile_b = b[n].0;
        judged[k].rule_b = b[n].1;
    }
    Some((session, judged))
}

#[cfg(test)]
mod d3_filter_tests {
    use super::*;

    fn lane(closes: &[f64], cut_at: Option<usize>) -> ViewSeries {
        let start = NaiveDate::from_ymd_opt(2020, 1, 1).expect("date");
        let days: Vec<NaiveDate> = (0..closes.len())
            .map(|i| start + chrono::Duration::days(i as i64))
            .collect();
        let cuts = cut_at.map(|i| days[i]).into_iter().collect();
        ViewSeries {
            days,
            open: closes.to_vec(),
            high: closes.to_vec(),
            low: closes.to_vec(),
            close: closes.to_vec(),
            volume: vec![1.0; closes.len()],
            turnover: vec![None; closes.len()],
            cuts,
        }
    }

    #[test]
    fn the_drawdown_reads_the_last_n_own_bars_inside_one_segment() {
        let mut c = vec![100.0; 10];
        c[3] = 200.0; // inside the 7-bar window ending at index 9
        c[9] = 50.0;
        let s = lane(&c, None);
        let last = s.days[9];
        assert_eq!(drawdown_at(&s, last, 7), Some(50.0 / 200.0 - 1.0));
        // the window is the last 7 bars: index 2 (outside) does not count
        let mut c2 = c.clone();
        c2[3] = 100.0;
        c2[2] = 400.0;
        assert_eq!(
            drawdown_at(&lane(&c2, None), last, 7),
            Some(50.0 / 100.0 - 1.0)
        );
        // too few bars, no bar on the session, a cut inside the window
        assert_eq!(drawdown_at(&s, last, 11), None);
        assert_eq!(drawdown_at(&s, last + chrono::Duration::days(1), 7), None);
        assert_eq!(drawdown_at(&lane(&c, Some(5)), last, 7), None);
        // a cut on the window's first bar is the segment's start: allowed (S1 `age >= n - 1`)
        assert!(drawdown_at(&lane(&c, Some(3)), last, 7).is_some());
    }

    #[test]
    fn only_a_lane_short_of_bars_without_a_cut_asks_for_a_longer_read() {
        let s = lane(&[100.0; 10], None);
        let last = s.days[9];
        // ten bars, eleven wanted, no cut: a longer read can decide it
        assert!(drawdown_wants_history(&s, last, 11));
        // enough bars already, no bar on the session
        assert!(!drawdown_wants_history(&s, last, 7));
        assert!(!drawdown_wants_history(
            &s,
            last + chrono::Duration::days(1),
            11
        ));
        // a cut after the first bar: older bars are another segment
        assert!(!drawdown_wants_history(
            &lane(&[100.0; 10], Some(4)),
            last,
            11
        ));
        // a cut on the first bar read is no cut inside
        assert!(drawdown_wants_history(
            &lane(&[100.0; 10], Some(0)),
            last,
            11
        ));
        // one bar only
        let one = lane(&[100.0], None);
        assert!(drawdown_wants_history(&one, one.days[0], 2));
    }

    #[test]
    fn the_filter_is_a_hit_on_either_leg_and_undecided_without_both() {
        assert_eq!(d3_filter(Some(-0.60), None), Some(true));
        assert_eq!(d3_filter(None, Some(false)), Some(true));
        assert_eq!(d3_filter(Some(-0.543), Some(true)), Some(true));
        assert_eq!(d3_filter(Some(-0.20), Some(true)), Some(false));
        assert_eq!(d3_filter(Some(-0.20), None), None);
        assert_eq!(d3_filter(None, Some(true)), None);
        assert_eq!(d3_filter(None, None), None);
    }
}
