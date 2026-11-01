//! 흐름 지도 — relative trend rotation against the parent, `ui.rs_rotation.v1`
//! (`plan/UI.md` §21.3 A·C, 4f rulings 2026-10-08).
//!
//! Over the closes the tree read ([`super::tree::Tree::series`], knowable at
//! the tree's instant, healthy, latest revision — [`super::lake::usable_closes`])
//! on the benchmark's session axis:
//!
//! * **Levels (C).** A child or parent group's level is the cap-weighted daily
//!   return chained from its first session with [`MIN_MEMBERS`] priced
//!   members; a session with fewer is `null` and the next one chains from the
//!   last valid session. The step from session `p` to `t` weighs each member
//!   by its cap **of `p`** when the market has a daily cap for every session of
//!   the axis (`PIT_CAP` — KR from the KRX boards in the analysis lake,
//!   [`super::caps`]; a member without a cap that day sits that step out);
//!   otherwise every step uses the **current** caps (`FIXED_ASOF_CAP` — weights
//!   from after the session they scale, published `DISPLAY_ONLY`, never a scan
//!   input). One basis per series, never mixed. The market parent is the
//!   benchmark close; an instrument child is its close.
//! * **Ratio (A).** `rs = L_c / L_p`; `ratio = 100 · EMA_fast(rs) / EMA_slow(rs)`
//!   once [`Params::warmup`] valid sessions have been folded in. A missing
//!   session is `null` and the EMAs carry their state across it; more than
//!   [`Params::gap_restart_after`] consecutive missing sessions restart them
//!   (the next valid session seeds, `null` until warm again).
//! * **Momentum (A).** `d(t) = ratio(t) − ratio(t − lag)`, `momentum = 100 +
//!   d(t) · k(t)`, `k(t)` = population std of `ratio − 100` over the std of `d`,
//!   pooled over every child of the parent and the [`Params::k_window`]
//!   sessions ending at `t` — trailing, nothing after `t` (4f: a scale that
//!   saw the future is lookahead once the series feeds a scan). Fewer than
//!   [`Params::k_min_sessions`] sessions with a pair: `k` and `momentum` are
//!   `null`.
//! * **Quadrant.** Sign definitions only: `LEAD` (ratio ≥ 100, momentum ≥ 100),
//!   `WEAK` (≥, <), `LAG` (<, <), `IMPR` (<, ≥). Not a score.
//!
//! An approximation of JdK RS-Ratio / RS-Momentum, not the original formula
//! (the `rule` sentence says so).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use serde_json::{Value, json};

use super::caps::CapSet;
use super::graph::{Facts, graph_mcap};
use super::lake::{DailyClose, date_text, usable_closes};
use super::tree::{NW, Tree, WINDOWS, round3};
use super::{AtlasIndex, MarketGraph, Refused, cap_reason, cap_sum_reason};
use crate::legacy_import::py::rfc3339_micros;
use crate::surface_http::blank;
use crate::surface_http::envelope::{Published, SourceFile};

/// The model.
pub const ROTATION: &str = "ui.rs_rotation.v1";
/// Members a group level needs on a session.
pub const MIN_MEMBERS: usize = 3;
/// `days` bounds (sessions published).
pub const DAYS: (usize, usize) = (40, 120);
/// `limit` default and bound (instruments under a field).
pub const LIMIT: (usize, usize) = (30, 200);

/// The published parameters (sessions).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Params {
    /// Fast EMA span.
    pub ema_fast: usize,
    /// Slow EMA span.
    pub ema_slow: usize,
    /// Momentum lag.
    pub momentum_lag: usize,
    /// Longest tail the screen draws.
    pub tail_max: usize,
    /// Sessions published at most.
    pub published: usize,
    /// Valid sessions folded in before a ratio is published.
    pub warmup: usize,
    /// Consecutive missing sessions the EMAs carry across; more restart them.
    pub gap_restart_after: usize,
    /// Trailing sessions `k` pools over.
    pub k_window: usize,
    /// Sessions with a pair `k` needs.
    pub k_min_sessions: usize,
}

/// §21.3 with the 4f rulings.
pub const PARAMS: Params = Params {
    ema_fast: 12,
    ema_slow: 36,
    momentum_lag: 10,
    tail_max: 40,
    published: 120,
    warmup: 108,
    gap_restart_after: 5,
    k_window: 252,
    k_min_sessions: 60,
};

/// What the rule sentence says (published as `rule`).
pub const RULE: &str = "상대선 rs = 자식 수준 ÷ 부모 수준(섹터·분야 = 시총 가중 일간 수익률 누적, 종목 = 종가, 시장 = 기준 종목 종가). 상대 추세 ratio = 100 × EMA12(rs) ÷ EMA36(rs) — 유효 세션 108개를 굴린 뒤부터. 빠진 세션은 null 이고 EMA 는 그대로 이어 가되, 5세션 넘게 연속으로 빠지면 다시 시작(그 뒤 108세션 동안 null). 추세 변화 momentum = 100 + (ratio(t) − ratio(t−10)) × k(t), k(t) = 같은 부모 아래 모든 자식의 t 까지 252세션(뒤쪽만, 미래 없음)에서 std(ratio − 100) ÷ std(ratio(t) − ratio(t−10)) 모집단 표준편차 — 쌍이 있는 세션 60 미만이면 null. 사분면 = 두 값의 부호(LEAD ≥100·≥100 · WEAK ≥100·<100 · LAG <100·<100 · IMPR <100·≥100), 점수·등급 아님. JdK RS-Ratio·RS-Momentum 의 공개 근사이며 원 공식이 아님.";

/// The weight sentence of `FIXED_ASOF_CAP` (appended to [`RULE`]).
pub const RULE_FIXED: &str = "묶음 가중치는 지금 시총(FIXED_ASOF_CAP) — 과거 날짜에 그 뒤 시총을 쓰므로 표시 전용, 검색·예측 입력으로 쓰지 않음";
/// The weight sentence of `PIT_CAP` (appended to [`RULE`]).
pub const RULE_PIT: &str = "묶음 가중치는 그날의 시총(PIT_CAP) — 세션 p→t 한 걸음을 p 날 KRX 보드 시가총액으로 가중, 그날 시총이 없는 종목은 그 걸음에서 빠짐. 값은 그 보드 날의 것이고 lake 의 available_at 은 받은 시각(소급 수집이면 그 수집 시각)";

/// `ratio` of one child per axis session (see the module doc).
pub fn ratio_series(rs: &[Option<f64>], p: &Params) -> (Vec<Option<f64>>, Vec<Gap>) {
    let fast = 2.0 / (p.ema_fast as f64 + 1.0);
    let slow = 2.0 / (p.ema_slow as f64 + 1.0);
    let mut state: Option<(f64, f64)> = None;
    let mut folded = 0usize;
    let mut missing = 0usize;
    let mut gap_from: Option<usize> = None;
    let mut out = Vec::with_capacity(rs.len());
    let mut gaps = Vec::new();
    for (t, value) in rs.iter().enumerate() {
        match value.filter(|v| v.is_finite() && *v > 0.0) {
            Some(x) => {
                if let Some(from) = gap_from.take() {
                    let restarted = state.is_some() && missing > p.gap_restart_after;
                    if state.is_some() {
                        gaps.push(Gap {
                            from,
                            to: t - 1,
                            restarted,
                        });
                    }
                    if restarted {
                        state = None;
                        folded = 0;
                    }
                }
                missing = 0;
                state = Some(match state {
                    None => (x, x),
                    Some((f, s)) => (fast * x + (1.0 - fast) * f, slow * x + (1.0 - slow) * s),
                });
                folded += 1;
                let (f, s) = state.unwrap_or((x, x));
                out.push((folded >= p.warmup && s > 0.0).then_some(100.0 * f / s));
            }
            None => {
                missing += 1;
                if gap_from.is_none() {
                    gap_from = Some(t);
                }
                out.push(None);
            }
        }
    }
    if let Some(from) = gap_from
        && state.is_some()
    {
        gaps.push(Gap {
            from,
            to: rs.len() - 1,
            restarted: missing > p.gap_restart_after,
        });
    }
    (out, gaps)
}

/// A run of missing sessions inside a child's series (axis indices, inclusive).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    /// First missing session.
    pub from: usize,
    /// Last missing session.
    pub to: usize,
    /// Whether the run was long enough to restart the EMAs.
    pub restarted: bool,
}

/// `d(t) = ratio(t) − ratio(t − lag)`.
pub fn ratio_change(ratio: &[Option<f64>], lag: usize) -> Vec<Option<f64>> {
    (0..ratio.len())
        .map(|t| {
            let now = ratio[t]?;
            let then = ratio[t.checked_sub(lag)?]?;
            Some(now - then)
        })
        .collect()
}

/// One child's `(ratio, d)` series, as [`trailing_k`] pools them.
pub type RatioAndChange<'a> = (&'a [Option<f64>], &'a [Option<f64>]);

/// `k(t)` per axis session, pooled over `children` = `(ratio, d)` series of
/// one parent, over the trailing [`Params::k_window`] sessions (see module doc).
pub fn trailing_k(children: &[RatioAndChange<'_>], len: usize, p: &Params) -> Vec<Option<f64>> {
    // Per session: pairs, Σa, Σa², Σb, Σb² (a = ratio − 100, b = d).
    let mut day = vec![(0usize, 0.0f64, 0.0f64, 0.0f64, 0.0f64); len];
    for (ratio, d) in children {
        for (t, s) in day.iter_mut().enumerate() {
            if let (Some(r), Some(b)) =
                (ratio.get(t).copied().flatten(), d.get(t).copied().flatten())
            {
                let a = r - 100.0;
                s.0 += 1;
                s.1 += a;
                s.2 += a * a;
                s.3 += b;
                s.4 += b * b;
            }
        }
    }
    let mut out = Vec::with_capacity(len);
    for t in 0..len {
        let start = (t + 1).saturating_sub(p.k_window);
        let window = &day[start..=t];
        let sessions = window.iter().filter(|s| s.0 > 0).count();
        if sessions < p.k_min_sessions {
            out.push(None);
            continue;
        }
        let n: usize = window.iter().map(|s| s.0).sum();
        let n = n as f64;
        let sum = |f: fn(&(usize, f64, f64, f64, f64)) -> f64| window.iter().map(f).sum::<f64>();
        let (sa, saa, sb, sbb) = (sum(|s| s.1), sum(|s| s.2), sum(|s| s.3), sum(|s| s.4));
        let var_a = (saa / n - (sa / n).powi(2)).max(0.0);
        let var_b = (sbb / n - (sb / n).powi(2)).max(0.0);
        out.push(
            (var_b > 0.0)
                .then(|| (var_a / var_b).sqrt())
                .filter(|k| k.is_finite()),
        );
    }
    out
}

/// `momentum = 100 + d · k`.
pub fn momentum_series(d: &[Option<f64>], k: &[Option<f64>]) -> Vec<Option<f64>> {
    d.iter()
        .zip(k)
        .map(|(d, k)| Some(100.0 + (*d)? * (*k)?))
        .collect()
}

/// The quadrant code of a (ratio, momentum) pair.
pub fn quadrant(ratio: Option<f64>, momentum: Option<f64>) -> Option<&'static str> {
    Some(match (ratio? >= 100.0, momentum? >= 100.0) {
        (true, true) => "LEAD",
        (true, false) => "WEAK",
        (false, false) => "LAG",
        (false, true) => "IMPR",
    })
}

/// A group's level per axis session (C): `members` = (cap weight, closes on the
/// axis). Chained from the first session with [`MIN_MEMBERS`] priced, weighted
/// members; a session with fewer is `null` and the next valid one chains from
/// the last valid session.
pub fn group_level(members: &[Member<'_>], len: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; len];
    let mut last: Option<(usize, f64)> = None;
    let weight_at =
        |w: &[Option<f64>], at: usize| w.get(at).copied().flatten().filter(|w| *w > 0.0);
    let close_at = |c: &[Option<f64>], at: usize| c.get(at).copied().flatten().filter(|v| *v > 0.0);
    for (t, slot) in out.iter_mut().enumerate() {
        match last {
            None => {
                let priced = members
                    .iter()
                    .filter(|&&(w, c)| weight_at(w, t).is_some() && close_at(c, t).is_some())
                    .count();
                if priced >= MIN_MEMBERS {
                    *slot = Some(100.0);
                    last = Some((t, 100.0));
                }
            }
            Some((p, level)) => {
                let (mut weight, mut weighted) = (0.0, 0.0);
                let mut used = 0usize;
                for &(w, c) in members {
                    // The step p → t weighs by the cap of p (the step's start).
                    if let (Some(w), Some(before), Some(now)) =
                        (weight_at(w, p), close_at(c, p), close_at(c, t))
                    {
                        weight += w;
                        weighted += w * (now / before - 1.0);
                        used += 1;
                    }
                }
                if used >= MIN_MEMBERS && weight > 0.0 {
                    let next = level * (1.0 + weighted / weight);
                    *slot = Some(next);
                    last = Some((t, next));
                }
            }
        }
    }
    out
}

/// A member's weights and closes on the axis, owned (what [`Member`] borrows).
type WeightedCloses = (Vec<Option<f64>>, Vec<Option<f64>>);

/// One member of a group level: its weight per axis session (the step from a
/// session weighs by that session's value) and its closes on the axis.
pub type Member<'a> = (&'a [Option<f64>], &'a [Option<f64>]);

/// The cap basis a series uses (one per series, never mixed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapBasis {
    /// The current caps on every session (`FIXED_ASOF_CAP`).
    Fixed,
    /// The cap of each session (`PIT_CAP`).
    Pit,
}

/// A group's level on `axis` over `members` (the market graph's node indices; `closes(m)` = a
/// member's closes on the axis): [`group_level`] with each member weighted by `basis` — its
/// current cap on every session (`Fixed`; a member without one sits out) or each session's KRX
/// board cap received by `now_ns` (`Pit`). The flow map ([`rotation_of`]) and the rotation
/// heatmap (`super::sector_rotation`) read every sector and field level through this function.
pub fn members_level(
    graph: &MarketGraph,
    caps: &CapSet,
    basis: CapBasis,
    axis: &[u32],
    now_ns: i64,
    closes: &dyn Fn(usize) -> Vec<Option<f64>>,
    members: &[usize],
) -> Vec<Option<f64>> {
    let len = axis.len();
    let series: Vec<WeightedCloses> = members
        .iter()
        .filter_map(|&m| {
            let node = &graph.nodes[m];
            let weights = match basis {
                CapBasis::Fixed => vec![Some(node.cap? as f64); len],
                CapBasis::Pit => axis
                    .iter()
                    .map(|&d| caps.on(&node.code, d, now_ns))
                    .collect(),
            };
            Some((weights, closes(m)))
        })
        .collect();
    let refs: Vec<Member<'_>> = series
        .iter()
        .map(|(w, c)| (w.as_slice(), c.as_slice()))
        .collect();
    group_level(&refs, len)
}

/// One instrument's closes on `axis`, knowable at `now_ns`.
pub fn closes_on_axis(
    rows: Option<&Vec<DailyClose>>,
    axis: &[u32],
    now_ns: i64,
) -> Vec<Option<f64>> {
    let Some(rows) = rows else {
        return vec![None; axis.len()];
    };
    let (closes, _) = usable_closes(rows, now_ns);
    axis.iter().map(|d| closes.get(d).copied()).collect()
}

/// `values` rebased so the first non-null of `from..` is 100, two decimals.
fn rebased(values: &[Option<f64>], from: usize) -> Vec<Value> {
    let base = values[from..].iter().flatten().copied().find(|v| *v > 0.0);
    values[from..]
        .iter()
        .map(|v| match (v, base) {
            (Some(v), Some(b)) => json!(round2(100.0 * v / b)),
            _ => Value::Null,
        })
        .collect()
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn two(values: &[Option<f64>]) -> Vec<Value> {
    values
        .iter()
        .map(|v| {
            v.filter(|v| v.is_finite())
                .map_or(Value::Null, |v| json!(round2(v)))
        })
        .collect()
}

/// What a request names as the parent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parent {
    /// The market (children = declared sectors).
    Market,
    /// A declared sector's part of the market (children = its fields).
    Sector(String),
    /// A field (children = its instruments).
    Field(String),
}

/// `parent=MARKET|SECTOR:<id>|FIELD:<id>`.
pub fn parse_parent(raw: Option<&str>) -> Result<Parent, Refused> {
    let bad = || {
        Refused::Invalid(
            "INVALID_PARENT",
            "parent must be MARKET, SECTOR:<id> or FIELD:<id>".to_string(),
        )
    };
    match raw.unwrap_or("MARKET") {
        "MARKET" => Ok(Parent::Market),
        text => match text.split_once(':') {
            Some(("SECTOR", id)) if !id.is_empty() && id.len() <= 200 => {
                Ok(Parent::Sector(id.to_string()))
            }
            Some(("FIELD", id)) if !id.is_empty() && id.len() <= 200 => {
                Ok(Parent::Field(id.to_string()))
            }
            _ => Err(bad()),
        },
    }
}

/// One child's ratio, its gaps and its change, over the whole axis.
struct Computed {
    ratio: Vec<Option<f64>>,
    gaps: Vec<Gap>,
    d: Vec<Option<f64>>,
}

/// The defensive line for a child cell no arm names.
fn no_child_value(key: &str) -> Value {
    blank::unjudgeable(
        format!("흐름 지도 자식 의 {key} 값이 비어 있음"),
        "흐름 지도(rs rotation)",
        "값 없음",
    )
}

/// Why a child's share of its parent is blank (`graph::share_bp`): its own cap (a group's: its
/// members' known-cap sum) is unknown — `share_blank`, the producer's sentence — or the market
/// part has no member at all.
fn share_why(share: Option<i64>, share_blank: Option<&str>, empty: bool) -> Option<Value> {
    if share.is_some() {
        return None;
    }
    Some(if empty {
        blank::not_applicable("이 시장 부분에 구성원이 없음 — 부모 안 비중 없음")
    } else {
        blank::unjudgeable(
            share_blank.unwrap_or("시총을 몰라 비중 없음(분모에서 뺌)"),
            "구성원 시총",
            "값 없음",
        )
    })
}

/// Why a cell the market's part of the tree would give is blank: the tree has none for it.
fn no_tree() -> Value {
    blank::unjudgeable(
        "이 시장의 상대강도 표가 없음 — 아틀라스 분류 계층이 아직 만들어지지 않음",
        "아틀라스 분류 계층(atlas tree)",
        "없음",
    )
}

/// One window of a child (the tree's numbers): its return and its difference to the parent.
/// Without a return the window says why (`why`, the tree's reason; none = no tree part); a
/// measured one without its difference names the parent return that is missing (`vs_why`).
fn window_json(
    w: usize,
    ret: Option<f64>,
    vs: Option<f64>,
    why: Option<String>,
    vs_why: Value,
) -> Value {
    let p3 = |v: Option<f64>| v.filter(|v| v.is_finite()).map(round3);
    let measured = p3(ret).is_some();
    let mut out = json!({"window": WINDOWS[w], "return_pct": p3(ret), "vs_parent_pct": p3(vs), "blank_reason": why});
    if measured {
        blank::reason_nulls(&mut out, |key: &str| match key {
            "vs_parent_pct" => vs_why.clone(),
            _ => blank::unjudgeable(
                format!("흐름 지도 창 의 {key} 값이 비어 있음"),
                "아틀라스 상대강도(atlas tree)",
                "값 없음",
            ),
        });
    } else if why.is_none() {
        blank::reason_nulls(&mut out, |_key: &str| no_tree());
    }
    out
}

/// One child before publication.
struct Child {
    kind: &'static str,
    id: String,
    code: Option<String>,
    name: String,
    mcap: Value,
    /// Why `mcap` is blank (the cap source, or no member cap of a group).
    mcap_blank: Option<Value>,
    share: Option<i64>,
    share_blank: Option<String>,
    /// Why `share` is blank (no cap of its own, or no member of the market part).
    share_why: Option<Value>,
    /// Group level (sectors and fields), on the axis.
    level: Option<Vec<Option<f64>>>,
    /// The child's own series (group level or close), on the axis.
    own: Vec<Option<f64>>,
    windows: Value,
    blank: Option<String>,
}

/// A request's arguments, checked — `parent`, `days` and `limit` with their
/// defaults filled in, so an omitted argument and its default are one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Args {
    /// `KR` or `US`.
    pub market: &'static str,
    /// The parent.
    pub parent: Parent,
    /// Sessions published.
    pub days: usize,
    /// Instruments under a field.
    pub limit: usize,
}

impl Args {
    /// The query's arguments, or why they are refused.
    pub fn parse(
        market: Option<&str>,
        parent: Option<&str>,
        days: Option<&str>,
        limit: Option<&str>,
    ) -> Result<Args, Refused> {
        let market = match market {
            Some("KR") => "KR",
            Some("US") => "US",
            _ => {
                return Err(Refused::Invalid(
                    "INVALID_MARKET",
                    "market must be KR or US".to_string(),
                ));
            }
        };
        let parent = parse_parent(parent)?;
        let number = |raw: Option<&str>,
                      default: usize,
                      (lo, hi): (usize, usize),
                      code: &'static str|
         -> Result<usize, Refused> {
            let n = match raw {
                None => default,
                Some(text) => text.parse::<usize>().map_err(|_| {
                    Refused::Invalid(code, format!("must be an integer {lo}..={hi}"))
                })?,
            };
            if (lo..=hi).contains(&n) {
                Ok(n)
            } else {
                Err(Refused::Invalid(code, format!("must be {lo}..={hi}")))
            }
        };
        Ok(Args {
            market,
            parent,
            days: number(days, DAYS.1, DAYS, "INVALID_DAYS")?,
            limit: number(limit, LIMIT.0, (1, LIMIT.1), "INVALID_LIMIT")?,
        })
    }
}

/// `ui.rs_rotation.v1` of `market` under `parent`.
pub fn rotation(
    index: &AtlasIndex,
    market: Option<&str>,
    parent: Option<&str>,
    days: Option<&str>,
    limit: Option<&str>,
) -> Result<(Value, Vec<SourceFile>), Refused> {
    rotation_of(index, &Args::parse(market, parent, days, limit)?)
}

/// `ui.rs_rotation.v1` of checked arguments.
#[allow(clippy::too_many_lines)]
pub fn rotation_of(index: &AtlasIndex, args: &Args) -> Result<(Value, Vec<SourceFile>), Refused> {
    let market = args.market;
    let parent = &args.parent;
    let days = args.days;
    let limit = args.limit;

    let tree = &index.tree;
    let graph: &MarketGraph = graph_of(index, market);
    let facts = index.facts.market(market);
    let tax = tree.taxonomy.as_deref();
    let mt = tree.market(market);
    let now_ns = tree.built_ns;
    let series = tree.series.get(market);
    let rows_of = |code: &str| series.and_then(|s| s.get(code));
    let bench_id = mt
        .and_then(|m| m.benchmark["instrument_id"].as_str())
        .map(str::to_string);
    let bench_rows = bench_id.as_deref().and_then(rows_of);
    let axis: Vec<u32> = bench_rows
        .map(|rows| usable_closes(rows, now_ns).0.into_keys().collect())
        .unwrap_or_default();
    let len = axis.len();
    let closes = |m: usize| closes_on_axis(rows_of(&graph.nodes[m].code), &axis, now_ns);
    // KR weighs each step by that session's KRX cap when a board covers every session of the axis.
    let caps = index.caps_kr.as_ref();
    // As of the tree's instant: a cap received later (a backfill run after it) is not known yet.
    let cap_cover = if market == "KR" {
        caps.covers(&axis, now_ns)
    } else {
        Err(super::caps::Uncovered::Missing(axis.len()))
    };
    let basis = if cap_cover.is_ok() {
        CapBasis::Pit
    } else {
        CapBasis::Fixed
    };
    let level_of =
        |members: &[usize]| members_level(graph, caps, basis, &axis, now_ns, &closes, members);
    let market_fields: Vec<usize> = (0..tree.fields.len())
        .filter(|&f| tree.fields[f].market == market)
        .collect();
    let sector_members = |s: usize| -> Vec<usize> {
        market_fields
            .iter()
            .filter(|&&f| tree.fields[f].sector == Some(s))
            .flat_map(|&f| tree.fields[f].members.iter().copied())
            .collect()
    };
    // Why a measured child's difference to its parent is blank: the parent's return over the
    // window is missing (the tree's reason, [`Tree::rs_blank`]).
    let vs_why = |field: Option<usize>, w: usize, key: &str| -> Value {
        mt.map_or_else(no_tree, |m| tree.rs_blank(m, field, w, key))
    };
    let no_level =
        "구성 종목 중 시총·종가가 있는 종목이 어느 세션에도 3 미만 — 묶음 지수 없음".to_string();

    let (parent_json, parent_level, mut children, coverage, truncated) = match parent {
        Parent::Market => {
            let bench_closes = closes_on_axis(bench_rows, &axis, now_ns);
            let children: Vec<Child> = tax
                .map(|t| {
                    t.sectors
                        .iter()
                        .enumerate()
                        .map(|(s, decl)| {
                            let level = level_of(&sector_members(s));
                            let rs = mt.and_then(|m| m.sector_rs.get(s));
                            let (nfields, count, sum) = mt
                                .and_then(|m| m.sector_counts.get(s).copied())
                                .unwrap_or((0, 0, None));
                            Child {
                                kind: "SECTOR",
                                id: decl.id.clone(),
                                code: None,
                                name: decl.name.clone(),
                                mcap: graph_mcap(market, sum),
                                mcap_blank: sum.is_none().then(|| {
                                    if count == 0 {
                                        blank::not_applicable(format!(
                                            "이 시장({market})에 이 섹터의 분야·구성 종목 없음 — 시총 합 없음"
                                        ))
                                    } else {
                                        blank::unjudgeable(
                                            format!("구성 분야 {nfields}개 모두 시총 합이 없음 — 시총 합 없음"),
                                            "구성 분야 시총",
                                            "값 없음",
                                        )
                                    }
                                }),
                                share: facts.and_then(|f| f.sector_share.get(s).copied().flatten()),
                                share_blank: facts
                                    .and_then(|f| f.sector_share.get(s).copied().flatten())
                                    .is_none()
                                    .then(|| {
                                        "구성 분야 시총을 몰라 비중 없음(분모에서 뺌)".to_string()
                                    }),
                                share_why: share_why(
                                    facts.and_then(|f| f.sector_share.get(s).copied().flatten()),
                                    Some("구성 분야 시총을 몰라 비중 없음(분모에서 뺌)"),
                                    count == 0,
                                ),
                                blank: level.iter().all(Option::is_none).then(|| no_level.clone()),
                                own: level.clone(),
                                level: Some(level),
                                windows: Value::Array(
                                    (0..NW)
                                        .map(|w| {
                                            let g = rs.map(|r| &r[w]);
                                            window_json(
                                                w,
                                                g.and_then(|g| g.ret),
                                                g.and_then(|g| g.vs_market),
                                                g.and_then(|g| g.blank.clone()),
                                                vs_why(None, w, "vs_market_pct"),
                                            )
                                        })
                                        .collect(),
                                ),
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            let coverage = facts.map(|f| f.market_coverage);
            (
                json!({"kind": "MARKET", "id": market, "name": mt.and_then(|m| m.benchmark["name"].as_str()).unwrap_or(market)}),
                bench_closes,
                children,
                coverage,
                false,
            )
        }
        Parent::Sector(id) => {
            let t = tax
                .ok_or_else(|| Refused::NotFound("분류표가 없어 섹터를 정하지 못함".to_string()))?;
            let s = t
                .sectors
                .iter()
                .position(|x| &x.id == id)
                .ok_or_else(|| Refused::NotFound(format!("섹터 {id} 없음")))?;
            let level = level_of(&sector_members(s));
            let children: Vec<Child> = market_fields
                .iter()
                .copied()
                .filter(|&f| tree.fields[f].sector == Some(s))
                .map(|f| {
                    let field = &tree.fields[f];
                    let level = level_of(&field.members);
                    let share = facts.and_then(|x| x.field_share.get(&f).copied().flatten());
                    Child {
                        kind: "FIELD",
                        id: field.id.clone(),
                        code: None,
                        name: field.name.clone(),
                        mcap: graph_mcap(market, field.mcap_sum),
                        mcap_blank: field
                            .mcap_sum
                            .is_none()
                            .then(|| cap_sum_reason(field.members.len())),
                        share,
                        share_blank: share
                            .is_none()
                            .then(|| "구성 종목 시총을 몰라 비중 없음(분모에서 뺌)".to_string()),
                        share_why: share_why(
                            share,
                            Some("구성 종목 시총을 몰라 비중 없음(분모에서 뺌)"),
                            field.members.is_empty(),
                        ),
                        blank: level.iter().all(Option::is_none).then(|| no_level.clone()),
                        own: level.clone(),
                        level: Some(level),
                        windows: Value::Array(
                            (0..NW)
                                .map(|w| {
                                    let g = &field.rs[w];
                                    window_json(
                                        w,
                                        g.ret,
                                        g.vs_sector,
                                        g.blank.clone(),
                                        vs_why(Some(f), w, "vs_sector_pct"),
                                    )
                                })
                                .collect(),
                        ),
                    }
                })
                .collect();
            let coverage = facts.and_then(|f| f.sector_coverage.get(s).copied());
            (
                json!({"kind": "SECTOR", "id": id, "name": t.sectors[s].name}),
                level,
                children,
                coverage,
                false,
            )
        }
        Parent::Field(id) => {
            let &f = tree
                .by_id
                .get(id)
                .filter(|&&f| tree.fields[f].market == market)
                .ok_or_else(|| Refused::NotFound(format!("{market} 에 분야 {id} 없음")))?;
            let field = &tree.fields[f];
            let level = level_of(&field.members);
            let children: Vec<Child> = field
                .members
                .iter()
                .map(|&m| {
                    let node = &graph.nodes[m];
                    let own = closes(m);
                    let share = facts.and_then(|x| x.weights.get(m)).and_then(|w| w.0);
                    let rs = mt.and_then(|t| t.node_rs.get(m));
                    Child {
                        kind: "INSTRUMENT",
                        id: node.code.clone(),
                        code: Some(node.code.clone()),
                        name: node.name.clone(),
                        mcap: graph_mcap(market, node.cap),
                        mcap_blank: node.cap.is_none().then(|| cap_reason(node)),
                        share,
                        share_blank: share
                            .is_none()
                            .then(|| "시총을 몰라 비중 없음(분모에서 뺌)".to_string()),
                        share_why: match (share, node.cap) {
                            (None, None) => Some(cap_reason(node)),
                            _ => {
                                share_why(share, Some("시총을 몰라 비중 없음(분모에서 뺌)"), false)
                            }
                        },
                        blank: own
                            .iter()
                            .all(Option::is_none)
                            .then(|| "레이크에 쓸 수 있는 일봉 없음".to_string()),
                        own,
                        level: None,
                        windows: Value::Array(
                            (0..NW)
                                .map(|w| {
                                    let r = rs.map(|r| &r[w]);
                                    window_json(
                                        w,
                                        r.and_then(|r| r.ret),
                                        r.and_then(|r| r.vs_field),
                                        r.and_then(|r| r.blank.clone()),
                                        vs_why(Some(f), w, "vs_field_pct"),
                                    )
                                })
                                .collect(),
                        ),
                    }
                })
                .collect();
            let coverage = Some((field.mcap_known, field.members.len()));
            (
                json!({"kind": "FIELD", "id": field.id, "name": field.name}),
                level,
                children,
                coverage,
                field.members.len() > limit,
            )
        }
    };

    // Ratio and d over the whole axis for every child; k pooled over all of them.
    let p = PARAMS;
    let computed: Vec<Computed> = children
        .iter()
        .map(|c| {
            let rs: Vec<Option<f64>> = c
                .own
                .iter()
                .zip(&parent_level)
                .map(|(a, b)| match (a, b) {
                    (Some(a), Some(b)) if *a > 0.0 && *b > 0.0 => Some(a / b),
                    _ => None,
                })
                .collect();
            let (ratio, gaps) = ratio_series(&rs, &p);
            let d = ratio_change(&ratio, p.momentum_lag);
            Computed { ratio, gaps, d }
        })
        .collect();
    let pairs: Vec<RatioAndChange<'_>> = computed
        .iter()
        .map(|c| (c.ratio.as_slice(), c.d.as_slice()))
        .collect();
    let k = trailing_k(&pairs, len, &p);

    let shown = days.min(len);
    let from = len - shown;
    let order: Vec<usize> = (0..children.len())
        .take(if truncated { limit } else { children.len() })
        .collect();
    let children_json: Vec<Value> = order
        .iter()
        .map(|&i| {
            let c = &mut children[i];
            let Computed { ratio, gaps, d } = &computed[i];
            let momentum = momentum_series(d, &k);
            let valid = ratio[from..].iter().zip(&momentum[from..]).filter(|(r, m)| r.is_some() && m.is_some()).count();
            let too_few = c.blank.is_none() && valid * 2 < p.tail_max;
            let blank = c.blank.take().or_else(|| {
                too_few.then(|| format!("공개 구간에 상대 추세·추세 변화가 함께 있는 세션 {valid} < {}(tail_max 의 절반) — 시계열 전체 null", p.tail_max / 2))
            });
            let nulls = || Value::Array(vec![Value::Null; shown]);
            let rel: Vec<Option<f64>> = c
                .own
                .iter()
                .zip(&parent_level)
                .map(|(a, b)| match (a, b) {
                    (Some(a), Some(b)) if *b > 0.0 => Some(a / b),
                    _ => None,
                })
                .collect();
            let published = blank.is_none();
            let mut row = json!({
                "kind": c.kind,
                "id": c.id,
                "code": c.code,
                "name": c.name,
                "mcap": c.mcap,
                "share_of_parent_bp": c.share,
                "share_blank_reason": c.share_blank,
                "level": c.level.as_ref().map(|l| Value::Array(rebased(l, from))),
                "rel": Value::Array(rebased(&rel, from)),
                "ratio": if published { Value::Array(two(&ratio[from..])) } else { nulls() },
                "momentum": if published { Value::Array(two(&momentum[from..])) } else { nulls() },
                "quadrant": if published {
                    Value::Array((from..len).map(|t| json!(quadrant(ratio[t], momentum[t]))).collect())
                } else {
                    nulls()
                },
                "gaps": gaps
                    .iter()
                    .filter(|g| g.to >= from)
                    .map(|g| json!({"from": date_text(axis[g.from.max(from)]), "to": date_text(axis[g.to]), "restarted": g.restarted}))
                    .collect::<Vec<_>>(),
                "windows": c.windows,
                "blank_reason": blank,
            });
            // A group child has a level and no code; an instrument child a code and no level.
            blank::reason_nulls(&mut row, |key: &str| match key {
                "code" => blank::not_applicable(format!(
                    "{} 자식 — 종목 코드는 종목(INSTRUMENT) 자식에만",
                    if c.kind == "SECTOR" { "섹터" } else { "분야" }
                )),
                "level" => blank::not_applicable(
                    "종목 자식 — 묶음 지수(level)는 섹터·분야 자식에만, 종목은 종가 상대선(rel)으로 읽음",
                ),
                "mcap" => c
                    .mcap_blank
                    .clone()
                    .unwrap_or_else(|| no_child_value(key)),
                "share_of_parent_bp" => c
                    .share_why
                    .clone()
                    .unwrap_or_else(|| no_child_value(key)),
                _ => no_child_value(key),
            });
            row
        })
        .collect();

    let (status, blank) = if len == 0 {
        (
            "NOT_READY",
            Some(
                mt.and_then(|m| m.benchmark["blank_reason"].as_str())
                    .unwrap_or("기준 종목 일봉 없음")
                    .to_string(),
            ),
        )
    } else if children_json.is_empty() {
        ("NOT_READY", Some("이 부모 아래 자식이 없음".to_string()))
    } else {
        ("READY", None)
    };
    // The US cap source the weights name (the runner's, `us_reference`).
    let us_cap = index.us.us_sources().cap;
    let mut weight_basis = mt.map_or(Value::Null, |m| match basis {
        CapBasis::Pit => json!({
            "source": super::caps::KRX_DAILY,
            "as_of": axis.last().copied().map(date_text),
            "rule": "PIT_CAP",
            "use": "PIT",
            "availability": "RECEIPT",
            "scan_input": true,
            "note": "세션마다 그날 KRX 보드 시가총액으로 가중(분석 lake instrument_reference) — 각 보드 시총은 그날의 공식 값이라 결정 시각 T 에 T 이하 날짜의 시총은 실제로 알려져 있다. 단 lake 의 available_at 은 받은 시각(소급분 = 소급 수집 시각)이라 과거 t 시점 읽기는 available_at ≤ t 만 쓴다 — 소급 수집 전 시점의 재생은 이 시총을 보지 못하고 FIXED_ASOF_CAP 으로 돌아간다(조용히 쓰지 않는다)",
            "pit_source": {
                "dataset": "analysis/instrument_reference",
                "source_id": super::caps::KRX_DAILY,
                "status": "IN_USE",
                "first_date": caps.first_day().map(date_text),
            },
        }),
        CapBasis::Fixed => json!({
            "source": m.weight_basis["source"],
            "as_of": m.weight_basis["as_of"],
            "rule": "FIXED_ASOF_CAP",
            "use": "DISPLAY_ONLY",
            "scan_input": false,
            "note": "지금 시총을 모든 과거 날짜의 가중치로 씀(과거 시점 시총 원천이 필요 이력만큼 없음) — 그날 이후 정보가 섞이므로 표시 전용, 검색·예측 입력 아님",
            "pit_source": {
                "dataset": "analysis/instrument_reference",
                "source_id": if market == "KR" { "krx_openapi_daily" } else { us_cap.id() },
                "status": if matches!(cap_cover, Err(super::caps::Uncovered::NotYetAvailable(_))) { "NOT_YET_AVAILABLE" } else { "INSUFFICIENT_HISTORY" },
                "first_date": if market == "KR" { caps.first_day().map(date_text) } else { None },
                "missing_sessions": match cap_cover { Err(super::caps::Uncovered::Missing(n)) if market == "KR" => Some(n), _ => None },
                "not_yet_available_sessions": match cap_cover { Err(super::caps::Uncovered::NotYetAvailable(n)) => Some(n), _ => None },
                "blank_reason": match cap_cover {
                    Err(super::caps::Uncovered::NotYetAvailable(_)) => Some("PIT 시총이 그 시점에 아직 없었다".to_string()),
                    Err(super::caps::Uncovered::Missing(n)) if market == "KR" => Some(format!("축의 {n}세션에 KRX 보드 시총이 없음")),
                    _ => None,
                },
                "note": "일별 시총이 축의 모든 세션을 덮지 못함 — 덮을 때(국장 = KRX 보드 소급 채움 뒤) PIT_CAP 으로 바꾼다. 한 계열 안에서 기준을 섞지 않는다",
            },
        }),
    });
    // The PIT source's counts state which way it does not cover the axis; the US has none.
    if let Some(pit) = weight_basis.get_mut("pit_source") {
        blank::reason_nulls(pit, |key: &str| match (key, market) {
            ("first_date" | "missing_sessions", "US") => {
                blank::not_applicable(super::us_reference::no_pit_note(us_cap))
            }
            ("first_date", _) => blank::unjudgeable(
                "분석 lake(instrument_reference)에 KRX 보드 시총이 아직 없음 — 첫 날짜 없음",
                "analysis/instrument_reference",
                "없음",
            ),
            ("missing_sessions", _) => blank::not_applicable(
                "빠진 세션 수는 KRX 보드 시총이 축을 다 덮지 못했을(INSUFFICIENT_HISTORY) 때만",
            ),
            ("not_yet_available_sessions", _) => blank::not_applicable(
                "아직 못 받은 세션 수는 PIT 시총이 그 시점에 아직 없었을(NOT_YET_AVAILABLE) 때만",
            ),
            _ => no_child_value(key),
        });
    }
    // The weight source's date as the tree read it (`tree::market_rs` gives its reason).
    let as_of_why = mt
        .map(|m| m.weight_basis["as_of_blank_reason"].clone())
        .filter(|why| !why.is_null());
    blank::reason_nulls(&mut weight_basis, |key: &str| match key {
        "as_of" => as_of_why.clone().unwrap_or_else(|| no_child_value(key)),
        _ => no_child_value(key),
    });
    let bench_why = || {
        blank::unjudgeable(
            format!(
                "기준 종목 일봉 없음 — {}",
                mt.and_then(|m| m.benchmark["blank_reason"].as_str())
                    .unwrap_or("세션 축이 비어 있음")
            ),
            "기준 종목 일봉",
            "값 없음",
        )
    };
    let mut benchmark = mt.map_or(
        Value::Null,
        |m| json!({"instrument_id": m.benchmark["instrument_id"], "name": m.benchmark["name"]}),
    );
    blank::reason_nulls(&mut benchmark, |_key: &str| bench_why());
    let mut files = graph.files.clone();
    files.push(index.lake_file.clone());
    files.extend(index.tree_files.iter().cloned());
    let mut data = json!({
        "market": market,
        "parent": parent_json,
        "status": status,
        "blank_reason": blank,
        "as_of": axis.last().copied().map(date_text),
        "computed_at": rfc3339_micros(now_ns.div_euclid(1_000)),
        "benchmark": benchmark,
        "weight_basis": weight_basis,
        "params": {
            "ema_fast": p.ema_fast,
            "ema_slow": p.ema_slow,
            "momentum_lag": p.momentum_lag,
            "tail_max": p.tail_max,
            "published": p.published,
            "warmup": p.warmup,
            "gap_restart_after": p.gap_restart_after,
            "k_basis": format!("TRAILING_{}", p.k_window),
            "k_window": p.k_window,
            "k_min_sessions": p.k_min_sessions,
            "min_members": MIN_MEMBERS,
            "days": shown,
        },
        "rule": format!("{RULE} {}", if basis == CapBasis::Pit { RULE_PIT } else { RULE_FIXED }),
        "axis": axis[from..].iter().map(|d| date_text(*d)).collect::<Vec<_>>(),
        "k": k[from..].iter().map(|v| v.map_or(Value::Null, |v| json!((v * 10_000.0).round() / 10_000.0))).collect::<Vec<_>>(),
        "parent_level": rebased(&parent_level, from),
        "children": children_json,
        "share_coverage": coverage.map(|(known, count)| json!({"known": known, "count": count})),
        "truncated": truncated,
        "gaps": [],
    });
    blank::reason_nulls(&mut data, |key: &str| match key {
        "as_of" => bench_why(),
        "computed_at" => blank::unjudgeable(
            "계산 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
            "아틀라스 분류 계층 계산 시각",
            "범위 밖",
        ),
        "benchmark" | "weight_basis" => no_tree(),
        "share_coverage" => blank::unjudgeable(
            "관계망 사실(비중)이 이 시장에 아직 없음 — 분류 계층을 만든 뒤 함께 만들어짐",
            "관계망 사실(graph facts)",
            "없음",
        ),
        _ => no_child_value(key),
    });
    Ok((data, files))
}

/// Rotation bodies kept built — the parents the desk walks, per market.
pub const CACHE: usize = 16;

/// What a kept body was built from: the index parts [`rotation_of`] reads, by
/// identity, and the source entries it publishes. A part is rebuilt (a new
/// allocation) whenever its inputs move — the tree when the lake, the masters,
/// the declared taxonomy or the cap set moved or a pending instant passed, a
/// graph when its masters or the links moved, the facts when the tree or an
/// analysis snapshot moved — so the same parts are the same tree instant, the
/// same caps known by it, the same closes. A [`Weak`] keeps the address of a
/// part it names from being reused while the entry lives; the part's contents
/// go with the last index that held it.
#[derive(Debug)]
struct Built {
    tree: Weak<Tree>,
    graph: Weak<MarketGraph>,
    facts: Weak<Facts>,
    caps: Weak<CapSet>,
    lake_file: SourceFile,
    tree_files: Vec<SourceFile>,
}

impl Built {
    fn of(index: &AtlasIndex, market: &str) -> Built {
        Built {
            tree: Arc::downgrade(&index.tree),
            graph: Arc::downgrade(graph_of(index, market)),
            facts: Arc::downgrade(&index.facts),
            caps: Arc::downgrade(&index.caps_kr),
            lake_file: index.lake_file.clone(),
            tree_files: index.tree_files.clone(),
        }
    }

    /// Whether `index` still holds every part this was built from.
    fn current(&self, index: &AtlasIndex, market: &str) -> bool {
        Weak::as_ptr(&self.tree) == Arc::as_ptr(&index.tree)
            && Weak::as_ptr(&self.graph) == Arc::as_ptr(graph_of(index, market))
            && Weak::as_ptr(&self.facts) == Arc::as_ptr(&index.facts)
            && Weak::as_ptr(&self.caps) == Arc::as_ptr(&index.caps_kr)
            && self.lake_file == index.lake_file
            && self.tree_files == index.tree_files
    }
}

fn graph_of<'a>(index: &'a AtlasIndex, market: &str) -> &'a Arc<MarketGraph> {
    if market == "KR" { &index.kr } else { &index.us }
}

/// The kept bodies, most recent first.
type Entries = Vec<(Args, Built, Arc<Published>)>;

/// The last [`CACHE`] rotation bodies built, most recent first, keyed by the
/// checked arguments and the index parts they were built from ([`Built`]): a
/// repeated request over an unchanged index is served (and answered 304 on its
/// ETag, the body's content id) without computing again. Only a body that
/// was built is kept — a refusal is answered again on the next request.
#[derive(Debug, Default)]
pub struct Cache {
    entries: Mutex<Entries>,
}

impl Cache {
    fn lock(&self) -> MutexGuard<'_, Entries> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `(bodies kept, their bytes)` — the desk's `OPEN_CENSUS` (DESK-1101-RUN P3-3).
    pub fn census(&self) -> (usize, usize) {
        let entries = self.lock();
        (
            entries.len(),
            entries
                .iter()
                .map(|(_, _, published)| published.held_bytes())
                .sum(),
        )
    }

    /// The body of `args` built over `index`'s parts, moved to the front.
    pub fn get(&self, index: &AtlasIndex, args: &Args) -> Option<Arc<Published>> {
        let mut entries = self.lock();
        let at = entries
            .iter()
            .position(|(known, built, _)| known == args && built.current(index, args.market))?;
        let entry = entries.remove(at);
        let published = Arc::clone(&entry.2);
        entries.insert(0, entry);
        Some(published)
    }

    /// Keeps a body built over `index`: bodies of parts `index` no longer
    /// holds go first (never served again), then the least recently used
    /// past [`CACHE`].
    pub fn put(&self, index: &AtlasIndex, args: Args, published: Arc<Published>) {
        let mut entries = self.lock();
        entries.retain(|(known, built, _)| *known != args && built.current(index, known.market));
        let built = Built::of(index, args.market);
        entries.insert(0, (args, built, published));
        entries.truncate(CACHE);
    }

    /// Kept bodies.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Whether nothing is kept.
    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: Params = Params {
        ema_fast: 1,
        ema_slow: 3,
        momentum_lag: 1,
        tail_max: 4,
        published: 4,
        warmup: 1,
        gap_restart_after: 2,
        k_window: 3,
        k_min_sessions: 2,
    };

    fn near(a: Option<f64>, b: f64) {
        let a = a.unwrap_or_else(|| panic!("expected {b}, got null"));
        assert!((a - b).abs() < 1e-9, "{a} vs {b}");
    }

    #[test]
    fn ratio_is_the_fast_over_slow_ema_by_hand() {
        // fast span 1 (α 1) = rs itself; slow span 3 (α ½): 1 → 1.5 → 2.25.
        let (ratio, gaps) = ratio_series(&[Some(1.0), Some(2.0), Some(3.0)], &SMALL);
        near(ratio[0], 100.0);
        near(ratio[1], 100.0 * 2.0 / 1.5);
        near(ratio[2], 100.0 * 3.0 / 2.25);
        assert!(gaps.is_empty());
        // Warm-up: nothing published before `warmup` sessions are folded in.
        let warm = Params { warmup: 3, ..SMALL };
        let (ratio, _) = ratio_series(&[Some(1.0), Some(2.0), Some(3.0)], &warm);
        assert_eq!(&ratio[..2], &[None, None]);
        near(ratio[2], 100.0 * 3.0 / 2.25);
    }

    #[test]
    fn a_short_gap_carries_the_emas_and_a_long_one_restarts_them() {
        // Two missing (= gap_restart_after): the state carries — slow 1 → (skip, skip) → ½·4 + ½·1 = 2.5.
        let (ratio, gaps) = ratio_series(&[Some(1.0), None, None, Some(4.0)], &SMALL);
        assert_eq!(&ratio[1..3], &[None, None]);
        near(ratio[3], 100.0 * 4.0 / 2.5);
        assert_eq!(
            gaps,
            [Gap {
                from: 1,
                to: 2,
                restarted: false
            }]
        );
        // Three missing (> 2): restart — the next session seeds, warm-up again.
        let warm = Params { warmup: 2, ..SMALL };
        let (ratio, gaps) = ratio_series(
            &[Some(1.0), Some(1.0), None, None, None, Some(4.0), Some(4.0)],
            &warm,
        );
        assert_eq!(ratio[5], None, "re-seeded, not warm");
        near(ratio[6], 100.0);
        assert_eq!(
            gaps,
            [Gap {
                from: 2,
                to: 4,
                restarted: true
            }]
        );
        // Leading nulls are no gap (nothing to carry).
        let (_, gaps) = ratio_series(&[None, None, None, None, Some(1.0)], &SMALL);
        assert!(gaps.is_empty());
    }

    #[test]
    fn k_is_trailing_and_never_sees_after_its_session() {
        let ratios = [
            vec![
                None,
                Some(101.0),
                Some(103.0),
                Some(99.0),
                Some(104.0),
                Some(97.0),
                Some(110.0),
            ],
            vec![
                None,
                Some(98.0),
                Some(97.0),
                Some(101.0),
                Some(100.0),
                Some(102.0),
                Some(90.0),
            ],
        ];
        let ds: Vec<Vec<Option<f64>>> = ratios.iter().map(|r| ratio_change(r, 1)).collect();
        let full: Vec<_> = ratios
            .iter()
            .zip(&ds)
            .map(|(r, d)| (r.as_slice(), d.as_slice()))
            .collect();
        let k = trailing_k(&full, 7, &SMALL);
        // Session 2 is the first with pairs; two sessions needed.
        assert_eq!(&k[..3], &[None, None, None]);
        assert!(k[3].is_some());
        // Cutting the inputs at t leaves k(t) unchanged (no lookahead).
        for t in 0..7 {
            let refs: Vec<RatioAndChange<'_>> = ratios
                .iter()
                .zip(&ds)
                .map(|(r, d)| (&r[..=t], &d[..=t]))
                .collect();
            assert_eq!(trailing_k(&refs, t + 1, &SMALL)[t], k[t], "session {t}");
        }
        // By hand at session 3 (window 1..=3, pairs at 2 and 3):
        // a = [3, −3, −1, 1] → var 5; b = [2, −1, −4, 4] → mean ¼, var 9.25 − 1/16 = 9.1875.
        near(k[3], (5.0_f64 / 9.1875).sqrt());
        // Momentum = 100 + d·k.
        let m = momentum_series(&ds[0], &k);
        near(m[3], 100.0 + (-4.0) * (5.0_f64 / 9.1875).sqrt());
    }

    #[test]
    fn quadrants_are_sign_definitions() {
        assert_eq!(quadrant(Some(100.0), Some(100.0)), Some("LEAD"));
        assert_eq!(quadrant(Some(101.0), Some(99.9)), Some("WEAK"));
        assert_eq!(quadrant(Some(99.0), Some(99.0)), Some("LAG"));
        assert_eq!(quadrant(Some(99.0), Some(100.5)), Some("IMPR"));
        assert_eq!(quadrant(None, Some(100.0)), None);
    }

    #[test]
    fn a_group_level_chains_cap_weighted_returns_and_needs_three_members() {
        let a = [Some(10.0), Some(11.0), Some(12.0), Some(12.0)];
        let b = [Some(20.0), Some(20.0), None, Some(18.0)];
        let c = [Some(5.0), Some(6.0), Some(6.0), Some(6.0)];
        let (one, two, zero) = ([Some(1.0); 4], [Some(2.0); 4], [Some(0.0); 4]);
        let level = group_level(
            &[(&one[..], &a[..]), (&two[..], &b[..]), (&one[..], &c[..])],
            4,
        );
        near(level[0], 100.0);
        // (1·10 % + 2·0 % + 1·20 %) / 4 = 7.5 %.
        near(level[1], 107.5);
        // Session 2: b has no close → two members < 3 → null.
        assert_eq!(level[2], None);
        // Session 3 chains from session 1: (1·(12/11 − 1) + 2·(18/20 − 1) + 1·0) / 4.
        near(
            level[3],
            107.5 * (1.0 + ((12.0 / 11.0 - 1.0) + 2.0 * (18.0 / 20.0 - 1.0)) / 4.0),
        );
        // A member without a weight is no member.
        let level = group_level(
            &[(&one[..], &a[..]), (&zero[..], &b[..]), (&one[..], &c[..])],
            4,
        );
        assert!(level.iter().all(Option::is_none));
    }

    #[test]
    fn a_point_in_time_weight_is_the_cap_of_the_steps_start_and_a_member_without_one_sits_out() {
        let a = [Some(10.0), Some(11.0), Some(11.0)];
        let b = [Some(20.0), Some(22.0), Some(22.0)];
        let c = [Some(5.0), Some(5.0), Some(6.0)];
        let d = [Some(8.0), Some(8.0), Some(4.0)];
        // Caps change by session; d has no cap on session 1.
        let wa = [Some(1.0), Some(3.0), Some(9.0)];
        let wb = [Some(1.0), Some(1.0), Some(9.0)];
        let wc = [Some(2.0), Some(1.0), Some(9.0)];
        let wd = [Some(1.0), None, Some(9.0)];
        let level = group_level(
            &[
                (&wa[..], &a[..]),
                (&wb[..], &b[..]),
                (&wc[..], &c[..]),
                (&wd[..], &d[..]),
            ],
            3,
        );
        near(level[0], 100.0);
        // Step 0 → 1 by the caps of 0: (1·10 % + 1·10 % + 2·0 % + 1·0 %) / 5.
        near(level[1], 100.0 * (1.0 + (0.1 + 0.1) / 5.0));
        // Step 1 → 2 by the caps of 1 (d sits out): (3·0 % + 1·0 % + 1·20 %) / 5.
        near(level[2], level[1].unwrap() * (1.0 + 0.2 / 5.0));
    }

    #[test]
    fn closes_on_the_axis_skip_future_rows_and_take_the_latest_healthy_revision() {
        let row = |date, close, pit_ns, revision| DailyClose {
            date,
            close,
            scale: 0,
            pit_ns,
            healthy: true,
            revision,
        };
        let rows = vec![
            row(20_260_901, 100, 10, 0),
            row(20_260_902, 101, 10, 0),
            // A correction knowable at 20, and a bar knowable only at 100.
            row(20_260_902, 105, 20, 1),
            row(20_260_903, 999, 100, 0),
        ];
        let axis = [20_260_901, 20_260_902, 20_260_903];
        assert_eq!(
            closes_on_axis(Some(&rows), &axis, 15),
            [Some(100.0), Some(101.0), None]
        );
        assert_eq!(
            closes_on_axis(Some(&rows), &axis, 50),
            [Some(100.0), Some(105.0), None]
        );
        assert_eq!(closes_on_axis(None, &axis, 50), [None, None, None]);
    }

    #[test]
    fn the_parent_parameter_names_one_of_three_kinds() {
        assert_eq!(parse_parent(None).ok(), Some(Parent::Market));
        assert_eq!(
            parse_parent(Some("SECTOR:TECH")).ok(),
            Some(Parent::Sector("TECH".into()))
        );
        assert_eq!(
            parse_parent(Some("FIELD:KR:ELEC")).ok(),
            Some(Parent::Field("KR:ELEC".into()))
        );
        assert!(parse_parent(Some("SECTOR:")).is_err());
        assert!(parse_parent(Some("THEME:x")).is_err());
    }
}
