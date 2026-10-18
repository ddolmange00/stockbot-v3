//! 로테이션 히트맵 — `ui.sector_rotation.v1`, `GET /api/v1/atlas/sector-rotation?market=KR|US[&days=20]`
//! (`plan/impl/DESK-1018.md` §3.6 섹터 로테이션 히트맵, contract C9′): 지도·자료실 › 시장 지도의 세 번째
//! 보기. Rows = the declared sectors of the market (each with its fields), columns = the last
//! `days` sessions, a cell = that session's return of the group against the market's, in %p.
//!
//! One classification, one level, one benchmark — nothing is joined a second time:
//!
//! * **Groups** are the atlas tree's ([`super::tree::Tree`]): a sector's members are the members
//!   of its fields in this market — KR fields are the KIS industries, US fields take their sector
//!   from the runner's US sector source (`US_SECTOR_SOURCE`, [`super::us_reference`]) — the same
//!   groups the treemap, the flow map and the portfolio panel's sector exposure read.
//! * **Levels** are the flow map's ([`super::rotation::members_level`]): the cap-weighted daily
//!   return chained over the members with a close, [`super::rotation::MIN_MEMBERS`] at least; KR
//!   weighs each step by that session's KRX board cap when the boards cover every session read
//!   (`PIT_CAP`), otherwise every step by the current cap (`FIXED_ASOF_CAP`, display only).
//! * **The market** is the tree's benchmark (the registry's KOSPI / SPY — the one the portfolio
//!   panel compares holdings with), its completed lake closes knowable at the tree's instant
//!   ([`super::lake::usable_closes`]); its sessions are the axis.
//!
//! The numbers (unrounded until published, two decimals):
//!
//! * `cells[i]` = (L(t)/L(t−1) − 1) − (B(t)/B(t−1) − 1), ×100 — `ret[i]` the group's own part,
//!   `market.ret[i]` the benchmark's;
//! * `blocks[j]` = the same over five sessions (the header's [일별 · 5세션 묶음] toggle);
//! * `cum_<h>_pp` = (L(T)/L(T−h) − 1) − (B(T)/B(T−h) − 1), ×100, for h = 5 and 20 ending at the
//!   last session T; `rank_<h>` = its place among the siblings that have one (1 = the strongest;
//!   a tie goes by id), `rank_<h>_before` = the same rank of the window ending h sessions
//!   earlier, `rank_change_<h>` = before − now (positive = moved up). Sectors rank among the
//!   market's sectors, fields among their sector's fields.
//! * Order: `rank_20` ascending, the unranked last (then the name). No score, no grade.
//!
//! A blank cell is listed in its row's `blank_cells` with why (a session where fewer than
//! three members had a cap and a close, or a session the lake does not reach); a blank scalar
//! carries its `<field>_blank_reason`. Built on the request's thread from the atlas index and
//! kept per index parts ([`CACHE`]) like the flow map's bodies.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use serde_json::{Value, json};

use super::caps::{CapSet, KRX_DAILY};
use super::lake::{date_text, usable_closes};
use super::rotation::{CapBasis, MIN_MEMBERS, closes_on_axis, members_level};
use super::tree::Tree;
use super::{AtlasIndex, MarketGraph, Refused};
use crate::legacy_import::py::rfc3339_micros;
use crate::surface_http::blank;
use crate::surface_http::envelope::SourceFile;

/// The model.
pub const SECTOR_ROTATION: &str = "ui.sector_rotation.v1";
/// `days` default (`[U]`, DESK-1018 §3.6 "최근 [U 20] 세션").
pub const DAYS_DEFAULT: usize = 20;
/// `days` bounds; a multiple of [`BLOCK`].
pub const DAYS: (usize, usize) = (10, 60);
/// Sessions in a block (the 5세션 묶음 view).
pub const BLOCK: usize = 5;
/// The two rank windows (sessions).
pub const RANK_WINDOWS: [usize; 2] = [5, 20];
/// Bodies kept.
pub const CACHE: usize = 4;

/// The rule sentence (published as `rule`).
pub const RULE: &str = "칸 = 그 세션 묶음(섹터·분야) 지수의 일간 수익률 − 기준 종목 일간 수익률(%p). 묶음 지수 = 흐름 지도와 같은 시총 가중 연쇄(시총·종가가 있는 구성 종목 3 이상인 세션만). 5세션 묶음 칸 = 다섯 세션 누적의 같은 차. 누적 = 마지막 세션까지 5·20세션 묶음 수익률 − 기준 수익률. 순위 = 같은 부모 아래 누적이 큰 순(1 = 가장 강함, 같으면 id 순), 변화 = 그만큼 앞선 세션까지의 같은 순위 − 지금 순위(양수 = 올라옴). 정렬 = 20세션 순위. 점수·등급 아님";

/// A request's arguments, checked (an omitted `days` and its default are one request).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Args {
    /// `KR` or `US`.
    pub market: &'static str,
    /// Sessions shown.
    pub days: usize,
}

impl Args {
    /// The query's arguments, or why they are refused.
    pub fn parse(market: Option<&str>, days: Option<&str>) -> Result<Args, Refused> {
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
        let days = match days {
            None => DAYS_DEFAULT,
            Some(text) => text.parse::<usize>().map_err(|_| {
                Refused::Invalid(
                    "INVALID_DAYS",
                    format!("days must be an integer {}..={}", DAYS.0, DAYS.1),
                )
            })?,
        };
        if !(DAYS.0..=DAYS.1).contains(&days) || days % BLOCK != 0 {
            return Err(Refused::Invalid(
                "INVALID_DAYS",
                format!(
                    "days must be {}..={} and a multiple of {BLOCK}",
                    DAYS.0, DAYS.1
                ),
            ));
        }
        Ok(Args { market, days })
    }
}

fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn num(v: Option<f64>) -> Value {
    v.filter(|v| v.is_finite())
        .map_or(Value::Null, |v| json!(r2(v)))
}

/// `a(t)/a(from) − 1`, both positive.
fn change(series: &[Option<f64>], from: usize, to: usize) -> Option<f64> {
    match (
        series.get(from).copied().flatten(),
        series.get(to).copied().flatten(),
    ) {
        (Some(a), Some(b)) if a > 0.0 && b > 0.0 => Some(b / a - 1.0),
        _ => None,
    }
}

/// Why a group's change from session `from` to `to` (indices on `axis`) is blank: which end's
/// level is missing.
fn change_why(level: &[Option<f64>], axis: &[u32], from: usize, to: usize) -> Value {
    let missing: Vec<String> = [from, to]
        .into_iter()
        .filter(|&i| level.get(i).copied().flatten().is_none())
        .map(|i| date_text(axis[i]))
        .collect();
    if missing.is_empty() {
        return blank::unjudgeable(
            "묶음 지수 또는 기준 종목 종가가 0 이하 — 수익률을 내지 않음",
            "레이크 D1 종가",
            "값 0 이하",
        );
    }
    blank::unjudgeable(
        format!(
            "{} 에 시총·종가가 있는 구성 종목이 {MIN_MEMBERS} 미만 — 묶음 지수 없음",
            missing.join(" · ")
        ),
        "레이크 D1 종가 · 구성 종목 시총",
        "구성 종목 부족",
    )
}

/// What one group publishes before its rank among its siblings.
struct Row {
    kind: &'static str,
    id: String,
    name: String,
    members: usize,
    level: Vec<Option<f64>>,
    /// `cum_<h>` now and `h` sessions earlier, per [`RANK_WINDOWS`].
    cum: [(Option<f64>, Option<f64>); 2],
    fields: Vec<Row>,
}

/// The excess change over `h` sessions ending at `end`, %p.
fn excess(level: &[Option<f64>], bench: &[Option<f64>], end: usize, h: usize) -> Option<f64> {
    let from = end.checked_sub(h)?;
    Some((change(level, from, end)? - change(bench, from, end)?) * 100.0)
}

/// 1-based ranks of `values` (descending, ties by `ids`), `None` where there is no value.
fn ranks(values: &[Option<f64>], ids: &[&str]) -> Ranks {
    let mut order: Vec<usize> = (0..values.len()).filter(|&i| values[i].is_some()).collect();
    order.sort_by(|&a, &b| {
        values[b]
            .unwrap_or(0.0)
            .total_cmp(&values[a].unwrap_or(0.0))
            .then_with(|| ids[a].cmp(ids[b]))
    });
    let mut out = vec![None; values.len()];
    for (place, &i) in order.iter().enumerate() {
        out[i] = Some(place + 1);
    }
    out
}

/// What the published rows are computed against.
struct Frame<'a> {
    axis: &'a [u32],
    bench: &'a [Option<f64>],
    /// First axis index shown.
    shown_from: usize,
    sessions_read: usize,
}

/// Each row's rank (1 = first) in one window, `None` where the row has no value.
type Ranks = Vec<Option<usize>>;

/// The rows of one sibling set, ranked among themselves and in rank order.
fn publish(rows: Vec<Row>, frame: &Frame<'_>) -> Vec<Value> {
    let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    let mut ranked: [(Ranks, Ranks); 2] = Default::default();
    for (w, slot) in ranked.iter_mut().enumerate() {
        let now: Vec<Option<f64>> = rows.iter().map(|r| r.cum[w].0).collect();
        let before: Vec<Option<f64>> = rows.iter().map(|r| r.cum[w].1).collect();
        *slot = (ranks(&now, &ids), ranks(&before, &ids));
    }
    let mut out: Vec<(Option<usize>, String, Value)> = rows
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            let rank_now = [ranked[0].0[i], ranked[1].0[i]];
            let rank_before = [ranked[0].1[i], ranked[1].1[i]];
            (
                rank_now[1],
                row.name.clone(),
                row_json(row, frame, rank_now, rank_before),
            )
        })
        .collect();
    out.sort_by(|a, b| match (a.0, b.0) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.1.cmp(&b.1),
    });
    out.into_iter().map(|(_, _, v)| v).collect()
}

/// One group's published row.
fn row_json(
    row: Row,
    frame: &Frame<'_>,
    rank_now: [Option<usize>; 2],
    rank_before: [Option<usize>; 2],
) -> Value {
    let Frame {
        axis,
        bench,
        shown_from,
        sessions_read,
    } = *frame;
    let len = axis.len();
    let mut cells = Vec::with_capacity(len - shown_from);
    let mut own = Vec::with_capacity(len - shown_from);
    let mut blank_cells = Vec::new();
    for t in shown_from..len {
        let cell = excess(&row.level, bench, t, 1);
        own.push(num(t
            .checked_sub(1)
            .and_then(|p| change(&row.level, p, t))
            .map(|v| v * 100.0)));
        if cell.is_none() {
            let why = match t.checked_sub(1) {
                Some(p) => change_why(&row.level, axis, p, t),
                None => no_session_before(axis[t], sessions_read),
            };
            blank_cells.push(
                json!({"index": t - shown_from, "date": date_text(axis[t]), "blank_reason": why}),
            );
        }
        cells.push(num(cell));
    }
    let mut blocks = Vec::new();
    let mut start = shown_from;
    while start + BLOCK <= len {
        let end = start + BLOCK - 1;
        let value = excess(&row.level, bench, end, BLOCK);
        let mut block = json!({
            "from": date_text(axis[start]),
            "to": date_text(axis[end]),
            "excess_pp": num(value),
        });
        blank::reason_nulls(&mut block, |_key: &str| match start.checked_sub(1) {
            Some(from) => change_why(&row.level, axis, from, end),
            None => no_session_before(axis[start], sessions_read),
        });
        blocks.push(block);
        start += BLOCK;
    }
    let last = len.checked_sub(1);
    let mut out = json!({
        "kind": row.kind,
        "id": row.id,
        "name": row.name,
        "members": row.members,
        "cells": cells,
        "ret": own,
        "blank_cells": blank_cells,
        "blocks": blocks,
        "cum_5_pp": num(row.cum[0].0),
        "cum_20_pp": num(row.cum[1].0),
        "rank_5": rank_now[0],
        "rank_20": rank_now[1],
        "rank_5_before": rank_before[0],
        "rank_20_before": rank_before[1],
        "rank_change_5": rank_change(rank_now[0], rank_before[0]),
        "rank_change_20": rank_change(rank_now[1], rank_before[1]),
    });
    let level = row.level;
    blank::reason_nulls(&mut out, |key: &str| {
        let (w, before) = match key {
            "cum_5_pp" | "rank_5" => (0, false),
            "cum_20_pp" | "rank_20" => (1, false),
            "rank_5_before" => (0, true),
            "rank_20_before" => (1, true),
            "rank_change_5" => return change_blank(rank_now[0], rank_before[0], 5),
            "rank_change_20" => return change_blank(rank_now[1], rank_before[1], 20),
            _ => {
                return blank::unjudgeable(
                    format!("로테이션 히트맵 행의 {key} 값이 비어 있음"),
                    "로테이션 히트맵",
                    "값 없음",
                );
            }
        };
        let h = RANK_WINDOWS[w];
        match last {
            Some(end) => {
                let end = if before {
                    end.checked_sub(h)
                } else {
                    Some(end)
                };
                match end.and_then(|e| e.checked_sub(h).map(|from| (from, e))) {
                    Some((from, e)) => change_why(&level, axis, from, e),
                    None => blank::not_ready(
                        format!(
                            "레이크 기준 종목 일봉 {sessions_read}세션 — {h}세션 누적{}에 {}세션 필요",
                            if before { "의 앞 창" } else { "" },
                            if before { 2 * h + 1 } else { h + 1 }
                        ),
                        Some(sessions_read as u64),
                        Some((if before { 2 * h + 1 } else { h + 1 }) as u64),
                        "세션",
                    ),
                }
            }
            None => blank::not_ready(
                "기준 종목 일봉 없음 — 세션 축이 비어 있음",
                Some(0),
                Some((h + 1) as u64),
                "세션",
            ),
        }
    });
    if !row.fields.is_empty() {
        out["fields"] = Value::Array(publish(row.fields, frame));
    }
    out
}

fn rank_change(now: Option<usize>, before: Option<usize>) -> Option<i64> {
    Some(i64::try_from(before?).ok()? - i64::try_from(now?).ok()?)
}

/// Why a rank change is blank: which rank is missing.
fn change_blank(now: Option<usize>, before: Option<usize>, h: usize) -> Value {
    let which = match (now, before) {
        (None, None) => "지금 순위와 앞 창 순위가 둘 다",
        (None, _) => "지금 순위가",
        _ => "앞 창 순위가",
    };
    blank::unjudgeable(
        format!("{h}세션 누적의 {which} 없음 — 순위 변화 없음"),
        "로테이션 히트맵 누적 순위",
        "값 없음",
    )
}

/// Why the first session of the read axis has no cell: nothing before it was read.
fn no_session_before(day: u32, read: usize) -> Value {
    blank::not_ready(
        format!(
            "레이크 기준 종목 일봉 {read}세션의 첫 세션({}) — 그 앞 세션 종가가 없어 일간 수익률 없음",
            date_text(day)
        ),
        Some(read as u64),
        Some(read as u64 + 1),
        "세션",
    )
}

/// `ui.sector_rotation.v1` of `market`.
pub fn sector_rotation(
    index: &AtlasIndex,
    market: Option<&str>,
    days: Option<&str>,
) -> Result<(Value, Vec<SourceFile>), Refused> {
    let args = Args::parse(market, days)?;
    if let Some(kept) = kept(index, &args) {
        return Ok((*kept).clone());
    }
    let built = build(index, &args);
    keep(index, args, Arc::new(built.clone()));
    Ok(built)
}

/// The body of checked arguments.
#[allow(clippy::too_many_lines)]
pub fn build(index: &AtlasIndex, args: &Args) -> (Value, Vec<SourceFile>) {
    let market = args.market;
    let tree = &index.tree;
    let graph: &MarketGraph = graph_of(index, market);
    let mt = tree.market(market);
    let now_ns = tree.built_ns;
    let series = tree.series.get(market);
    let rows_of = |code: &str| series.and_then(|s| s.get(code));
    let bench_id = mt
        .and_then(|m| m.benchmark["instrument_id"].as_str())
        .map(str::to_string);
    let bench_rows = bench_id.as_deref().and_then(rows_of);
    let full: Vec<u32> = bench_rows
        .map(|rows| usable_closes(rows, now_ns).0.into_keys().collect())
        .unwrap_or_default();
    // Enough sessions for the shown cells (one before the first) and the 20-session rank of the
    // window before (2 × 20 + 1).
    let want = (args.days + 1).max(2 * RANK_WINDOWS[1] + 1);
    let axis: &[u32] = &full[full.len().saturating_sub(want)..];
    let len = axis.len();
    let sessions_read = len;
    let shown_from = len.saturating_sub(args.days);
    let bench = closes_on_axis(bench_rows, axis, now_ns);

    let caps: &CapSet = index.caps_kr.as_ref();
    let cover = if market == "KR" {
        caps.covers(axis, now_ns)
    } else {
        Err(super::caps::Uncovered::Missing(len))
    };
    let basis = if cover.is_ok() {
        CapBasis::Pit
    } else {
        CapBasis::Fixed
    };
    let market_fields: Vec<usize> = (0..tree.fields.len())
        .filter(|&f| tree.fields[f].market == market)
        .collect();
    // Each member's closes once (a node is in one field).
    let mut pre: Vec<Option<Vec<Option<f64>>>> = vec![None; graph.nodes.len()];
    for &f in &market_fields {
        for &m in &tree.fields[f].members {
            if pre[m].is_none() {
                pre[m] = Some(closes_on_axis(rows_of(&graph.nodes[m].code), axis, now_ns));
            }
        }
    }
    let closes = |m: usize| -> Vec<Option<f64>> {
        pre.get(m)
            .cloned()
            .flatten()
            .unwrap_or_else(|| vec![None; len])
    };
    let level_of =
        |members: &[usize]| members_level(graph, caps, basis, axis, now_ns, &closes, members);
    let last = len.checked_sub(1);
    let cum_of = |level: &[Option<f64>]| -> [(Option<f64>, Option<f64>); 2] {
        RANK_WINDOWS.map(|h| {
            let now = last.and_then(|end| excess(level, &bench, end, h));
            let before = last
                .and_then(|end| end.checked_sub(h))
                .and_then(|end| excess(level, &bench, end, h));
            (now, before)
        })
    };
    let field_row = |f: usize| -> Row {
        let field = &tree.fields[f];
        let level = level_of(&field.members);
        Row {
            kind: "FIELD",
            id: field.id.clone(),
            name: field.name.clone(),
            members: field.members.len(),
            cum: cum_of(&level),
            level,
            fields: Vec::new(),
        }
    };
    let tax = tree.taxonomy.as_deref();
    let sectors: Vec<Row> = tax
        .map(|t| {
            t.sectors
                .iter()
                .enumerate()
                .map(|(s, decl)| {
                    let fields: Vec<usize> = market_fields
                        .iter()
                        .copied()
                        .filter(|&f| tree.fields[f].sector == Some(s))
                        .collect();
                    let members: Vec<usize> = fields
                        .iter()
                        .flat_map(|&f| tree.fields[f].members.iter().copied())
                        .collect();
                    let level = level_of(&members);
                    Row {
                        kind: "SECTOR",
                        id: decl.id.clone(),
                        name: decl.name.clone(),
                        members: members.len(),
                        cum: cum_of(&level),
                        level,
                        fields: fields.into_iter().map(&field_row).collect(),
                    }
                })
                .filter(|row| row.members > 0)
                .collect()
        })
        .unwrap_or_default();
    let unplaced: Vec<usize> = market_fields
        .iter()
        .copied()
        .filter(|&f| tree.fields[f].sector.is_none())
        .collect();
    let frame = Frame {
        axis,
        bench: &bench,
        shown_from,
        sessions_read,
    };
    let rows = publish(sectors, &frame);

    let market_ret: Vec<Value> = (shown_from..len)
        .map(|t| {
            num(t
                .checked_sub(1)
                .and_then(|p| change(&bench, p, t))
                .map(|v| v * 100.0))
        })
        .collect();
    let (status, blank_reason) = if len == 0 {
        (
            "NOT_READY",
            Some(
                mt.and_then(|m| m.benchmark["blank_reason"].as_str())
                    .unwrap_or("기준 종목 일봉 없음")
                    .to_string(),
            ),
        )
    } else if rows.is_empty() {
        (
            "NOT_READY",
            Some(tax.map_or_else(
                || "선언 분류(atlas_taxonomy)를 읽지 못함 — 섹터 행 없음".to_string(),
                |_| format!("{market} 에 구성 종목이 있는 선언 섹터가 없음"),
            )),
        )
    } else {
        ("READY", None)
    };
    let weight_basis = match basis {
        CapBasis::Pit => json!({
            "rule": "PIT_CAP",
            "use": "PIT",
            "scan_input": true,
            "source": KRX_DAILY,
            "note": "세션마다 그날 KRX 보드 시가총액으로 가중(흐름 지도와 같은 규칙) — 그 시점에 받은 보드만",
        }),
        CapBasis::Fixed => json!({
            "rule": "FIXED_ASOF_CAP",
            "use": "DISPLAY_ONLY",
            "scan_input": false,
            "source": mt.map_or(Value::Null, |m| m.weight_basis["source"].clone()),
            "note": if market == "KR" {
                "읽은 세션 전부를 덮는 KRX 보드 시총이 없어 지금 시총으로 가중 — 표시 전용, 검색·예측 입력 아님"
            } else {
                "미장은 세션별 시총 원천이 없어 지금 시총으로 가중 — 표시 전용, 검색·예측 입력 아님"
            },
        }),
    };
    let mut weight_basis = weight_basis;
    blank::reason_nulls(&mut weight_basis, |_key: &str| {
        blank::unjudgeable(
            "이 시장의 분류 계층이 아직 없음 — 시총 원천을 정하지 못함",
            "아틀라스 분류 계층(atlas tree)",
            "없음",
        )
    });
    let mut benchmark = json!({
        "instrument_id": mt.map_or(Value::Null, |m| m.benchmark["instrument_id"].clone()),
        "name": mt.map_or(Value::Null, |m| m.benchmark["name"].clone()),
    });
    let bench_why = || {
        blank::unjudgeable(
            format!(
                "기준 종목 없음 — {}",
                mt.and_then(|m| m.benchmark["blank_reason"].as_str())
                    .unwrap_or("지도에 이 시장이 아직 없음")
            ),
            "python/stockbot_io/universe/benchmarks.v1.json",
            "없음",
        )
    };
    blank::reason_nulls(&mut benchmark, |_key: &str| bench_why());
    let unplaced_json = json!({
        "fields": unplaced.len(),
        "members": unplaced.iter().map(|&f| tree.fields[f].members.len()).sum::<usize>(),
        "reasons": unplaced
            .iter()
            .filter_map(|&f| tree.fields[f].sector_blank.clone())
            .take(10)
            .collect::<Vec<_>>(),
    });
    let mut files = graph.files.clone();
    files.push(index.lake_file.clone());
    files.extend(index.tree_files.iter().cloned());
    let mut data = json!({
        "market": market,
        "status": status,
        "blank_reason": blank_reason,
        "as_of": axis.last().copied().map(date_text),
        "computed_at": rfc3339_micros(now_ns.div_euclid(1_000)),
        "benchmark": benchmark,
        "weight_basis": weight_basis,
        "params": {
            "days": args.days,
            "block": BLOCK,
            "rank_windows": RANK_WINDOWS,
            "min_members": MIN_MEMBERS,
            "sessions_read": sessions_read,
        },
        "rule": RULE,
        "axis": axis[shown_from..].iter().map(|d| date_text(*d)).collect::<Vec<_>>(),
        "market_ret": market_ret,
        "rows": rows,
        "unplaced": unplaced_json,
    });
    blank::reason_nulls(&mut data, |key: &str| match key {
        "as_of" => bench_why(),
        "computed_at" => blank::unjudgeable(
            "계산 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
            "아틀라스 분류 계층 계산 시각",
            "범위 밖",
        ),
        _ => blank::unjudgeable(
            format!("로테이션 히트맵의 {key} 값이 비어 있음"),
            "로테이션 히트맵",
            "값 없음",
        ),
    });
    blank::intern_reasons(&mut data);
    (data, files)
}

fn graph_of<'a>(index: &'a AtlasIndex, market: &str) -> &'a Arc<MarketGraph> {
    if market == "KR" { &index.kr } else { &index.us }
}

/// What a kept body was built from (the parts [`build`] reads, by identity).
struct Parts {
    tree: Weak<Tree>,
    graph: Weak<MarketGraph>,
    caps: Weak<CapSet>,
    lake_file: SourceFile,
    tree_files: Vec<SourceFile>,
}

impl Parts {
    fn of(index: &AtlasIndex, market: &str) -> Parts {
        Parts {
            tree: Arc::downgrade(&index.tree),
            graph: Arc::downgrade(graph_of(index, market)),
            caps: Arc::downgrade(&index.caps_kr),
            lake_file: index.lake_file.clone(),
            tree_files: index.tree_files.clone(),
        }
    }

    fn current(&self, index: &AtlasIndex, market: &str) -> bool {
        Weak::as_ptr(&self.tree) == Arc::as_ptr(&index.tree)
            && Weak::as_ptr(&self.graph) == Arc::as_ptr(graph_of(index, market))
            && Weak::as_ptr(&self.caps) == Arc::as_ptr(&index.caps_kr)
            && self.lake_file == index.lake_file
            && self.tree_files == index.tree_files
    }
}

type Body = Arc<(Value, Vec<SourceFile>)>;

/// The last [`CACHE`] bodies built, most recent first (a body over parts the index no longer
/// holds is never served again).
static KEPT: Mutex<Vec<(Args, Parts, Body)>> = Mutex::new(Vec::new());

fn kept(index: &AtlasIndex, args: &Args) -> Option<Body> {
    let entries = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    entries
        .iter()
        .find(|(known, parts, _)| known == args && parts.current(index, args.market))
        .map(|(_, _, body)| Arc::clone(body))
}

fn keep(index: &AtlasIndex, args: Args, body: Body) {
    let mut entries = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    entries.retain(|(known, parts, _)| *known != args && parts.current(index, known.market));
    let parts = Parts::of(index, args.market);
    entries.insert(0, (args, parts, body));
    entries.truncate(CACHE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_a_multiple_of_the_block() {
        assert_eq!(Args::parse(Some("KR"), None).unwrap().days, DAYS_DEFAULT);
        assert!(Args::parse(Some("US"), Some("25")).is_ok());
        assert!(Args::parse(Some("US"), Some("22")).is_err());
        assert!(Args::parse(Some("US"), Some("5")).is_err());
        assert!(Args::parse(Some("JP"), None).is_err());
    }

    #[test]
    fn the_excess_is_the_group_change_less_the_market_change() {
        let level = [Some(100.0), Some(110.0), Some(99.0)];
        let bench = [Some(100.0), Some(105.0), Some(105.0)];
        let one = excess(&level, &bench, 1, 1).unwrap();
        assert!((one - 5.0).abs() < 1e-9, "{one}");
        let two = excess(&level, &bench, 2, 2).unwrap();
        assert!((two - (-1.0 - 5.0)).abs() < 1e-9, "{two}");
        assert_eq!(excess(&[None, Some(1.0)], &bench, 1, 1), None);
    }

    #[test]
    fn ranks_go_strongest_first_and_skip_the_blank() {
        let r = ranks(
            &[Some(1.0), None, Some(3.0), Some(1.0)],
            &["b", "x", "c", "a"],
        );
        assert_eq!(r, vec![Some(3), None, Some(1), Some(2)]);
        assert_eq!(rank_change(Some(1), Some(4)), Some(3));
        assert_eq!(rank_change(None, Some(4)), None);
    }

    #[test]
    fn a_published_row_reasons_every_blank() {
        let axis = [20261001, 20261002, 20261005, 20261006, 20261007, 20261008];
        let bench = [
            Some(100.0),
            Some(101.0),
            Some(102.0),
            Some(103.0),
            Some(104.0),
            Some(105.0),
        ];
        let level = vec![
            Some(100.0),
            None,
            Some(103.0),
            Some(104.0),
            Some(108.0),
            Some(110.0),
        ];
        let row = Row {
            kind: "SECTOR",
            id: "TECH".into(),
            name: "기술".into(),
            members: 3,
            cum: [(None, None), (None, None)],
            level,
            fields: Vec::new(),
        };
        let frame = Frame {
            axis: &axis,
            bench: &bench,
            shown_from: 1,
            sessions_read: axis.len(),
        };
        let out = row_json(row, &frame, [None, None], [None, None]);
        assert_eq!(out["cells"].as_array().unwrap().len(), 5);
        // Sessions 1 and 2 touch the missing level of 10-02.
        assert_eq!(out["blank_cells"].as_array().unwrap().len(), 2);
        assert!(
            blank::reasonless_nulls(&out).is_empty(),
            "{:?}",
            blank::reasonless_nulls(&out)
        );
        assert!(out.get("fields").is_none());
    }
}
