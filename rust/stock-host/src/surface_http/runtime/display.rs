//! The runner's display cells as the runner-source models carry them (`plan/UI.md` §16 · §18 ·
//! §19): an instrument's current mark, a scenario's distances, a lot's unrealized P&L and R
//! multiple, the 52-week range, an account's mark-to-market NAV — and the heartbeat, the
//! execution mode and the display-only KR+US combination under a USD/KRW rate.
//!
//! **Runtime generation 29 keeps no display valuation** (FIX-1025 B7, 정민님 2026-10-25 "사후에
//! 필요 없는 것들 굳이 저장해둘 필요 없잖아"): the runner's 5 s `runtime_mark` /
//! `runtime_valuation` rows are gone, so every such cell is blank with that cause
//! ([`RETIRED`]) — the shapes stay, the values do not, and nothing stands in for them (no lake
//! close, no ledger at cost). An account's worth is the broker's own answer
//! (`runtime::broker_book`, FIX-1025 E5). A candidate's grade is the runner's day record
//! (`candidate_day`, read by its own model).
//!
//! The one sum the surface does make is the combined view: KR NAV (KRW) plus US NAV (USD) × the
//! USD/KRW rate the desk's market strip already shows (`ui.index_strip.v1` `USDKRW`,
//! `kr_night_live.usdkrw`). It is labelled display-only: the markets never share capital
//! (`STRATEGY.md` §1), and no rate reaches a sizing path.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::read::Heartbeat;
use super::{RuntimeRead, at_ns, join};
use crate::legacy_import::py::kst_text_or_raw;

/// A capital-base publication older than this is stale (six missed 5 s publications) — the
/// order preview's rule for a NAV it reads.
pub const PUBLICATION_STALE_AFTER_NS: i64 = 30_000_000_000;
/// A heartbeat older than the writer lease's TTL is stale: the lease itself
/// may be taken over past it.
pub const HEARTBEAT_STALE_AFTER_NS: i64 = stock_domain::sqlite::LEASE_TTL_NS;

/// Why every display cell is blank since runtime generation 29 (module doc).
pub const RETIRED: &str = "러너 표시 평가(현재가 · 거리 · 평가 손익 · 52주 범위)는 러너 기록 세대 29부터 저장하지 않음(정민님 10-25 사후 불필요 기록 정리) — 계좌 평가는 증권사 잔고 조회 값(계좌 화면)";

fn seconds(ns: i64) -> f64 {
    ((ns as f64) / 1e8).round() / 10.0
}

/// The display cells of the runner-source models (module doc): each blank with [`RETIRED`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Display;

impl Display {
    /// The display cells.
    pub const fn new() -> Display {
        Display
    }

    /// Why nothing is published.
    pub fn publication_reason(&self) -> Option<String> {
        Some(RETIRED.to_string())
    }

    /// `current{price, source, as_of, age_sec, quality, stale, status, published_at,
    /// blank_reason}` of an instrument — blank ([`RETIRED`]).
    pub fn mark(&self, _instrument: &str) -> Value {
        json!({
            "price": null, "source": null, "as_of": null, "age_sec": null,
            "quality": null, "stale": null, "status": "MISSING",
            "published_at": null, "blank_reason": RETIRED,
        })
    }

    /// `distance{entry, stop, target, basis, blank_reason}` of an open candidate's scenario —
    /// blank ([`RETIRED`]).
    pub fn distance(&self, _candidate_id: &str) -> Value {
        json!({
            "entry": null, "stop": null, "target": null, "basis": null,
            "blank_reason": RETIRED,
        })
    }

    /// `valuation{market_value, unrealized_gross, close_fee, unrealized_net,
    /// unrealized_net_bp_of_cost, r_multiple_bp, close_fee_basis, mark, r_blank_reason,
    /// blank_reason}` of a position — blank ([`RETIRED`]).
    pub fn lot(&self, _position_id: &str, instrument: &str) -> Value {
        json!({
            "market_value": null, "unrealized_gross": null, "close_fee": null,
            "unrealized_net": null, "unrealized_net_bp_of_cost": null, "r_multiple_bp": null,
            "close_fee_basis": null, "mark": self.mark(instrument), "r_blank_reason": null,
            "blank_reason": RETIRED,
        })
    }

    /// `week52{…, blank_reason}` of an instrument — blank ([`RETIRED`]).
    pub fn week52(&self, _instrument: &str) -> Value {
        json!({
            "basis": null, "sessions": null, "complete": null, "from_date": null,
            "to_date": null, "high": null, "high_date": null, "low": null, "low_date": null,
            "last_close": null, "position_bp": null, "position_blank_reason": null,
            "blank_reason": RETIRED,
        })
    }

    /// `valuation{nav_mark, …, status, blank_reason}` of an account — blank ([`RETIRED`]; the
    /// broker's answer is `broker_book`'s).
    pub fn account(&self, _account_id: &str) -> Value {
        json!({
            "nav_mark": null, "nav_after_close_fees": null, "market_value": null,
            "unrealized_gross": null, "unrealized_net": null, "close_fees": null,
            "unrealized_net_bp_of_book": null, "book_at_cost": null, "lots": null,
            "lots_marked": null, "lots_stale_mark": null, "lots_without_mark": null,
            "published_at": null, "status": "MISSING",
            "blank_reason": RETIRED,
        })
    }
}

/// Adds `current` and `distance` to a candidate row (`runtime::candidate_row`).
pub fn decorate_candidate(row: &mut Value, display: Display) {
    let (Some(id), Some(instrument)) = (
        row.get("candidate_id")
            .and_then(Value::as_str)
            .map(str::to_string),
        row.get("instrument_id")
            .and_then(Value::as_str)
            .map(str::to_string),
    ) else {
        return;
    };
    if let Value::Object(map) = row {
        map.insert("current".into(), display.mark(&instrument));
        map.insert("distance".into(), display.distance(&id));
    }
}

/// Why a candidate's grade document is blank since runtime generation 29: the runner restated it
/// on the scenario's valuation document, which is gone; the card it graded by is the day record's
/// (`score_card`).
pub const GRADE_RETIRED: &str = "러너 후보 등급 문서(시나리오 평가)는 러너 기록 세대 29부터 저장하지 않음 — 등급·점수는 러너 일일 후보 기록의 점수 카드";

/// `candidate_grade` of a candidate since generation 29: `grade: null` and why ([`GRADE_RETIRED`];
/// no registry cause — the sentence says it).
pub fn grade_retired() -> Value {
    json!({"grade": null, "cause": null, "blank_reason": GRADE_RETIRED})
}

/// Adds `valuation` to a position row (`runtime::position_row`).
pub fn decorate_position(row: &mut Value, display: Display) {
    let (Some(id), Some(instrument)) = (
        row.get("position_id")
            .and_then(Value::as_str)
            .map(str::to_string),
        row.get("instrument_id")
            .and_then(Value::as_str)
            .map(str::to_string),
    ) else {
        return;
    };
    if let Value::Object(map) = row {
        map.insert("valuation".into(), display.lot(&id, &instrument));
    }
}

// ── heartbeat and execution mode ─────────────────────────────────────────────

/// One deployment's heartbeat row as `ui.runtime_health.v1.heartbeats[]`.
pub fn heartbeat_json(state_dir: &str, heartbeat: Option<&Heartbeat>, now_ns: i64) -> Value {
    match heartbeat {
        None => json!({
            "state_dir": state_dir, "writer": null, "pid": null, "sequence": null,
            "execution_mode": null, "phase": null, "sent_at": null, "age_sec": null,
            "status": "MISSING",
            "blank_reason": "runtime_heartbeat 행 없음 — 러너가 이 폴더에서 기동된 적 없음",
        }),
        Some(h) => {
            let age = now_ns.saturating_sub(h.sent_at_ns);
            let stale = age > HEARTBEAT_STALE_AFTER_NS;
            json!({
                "state_dir": state_dir,
                "writer": h.writer,
                "pid": h.pid,
                "sequence": h.sequence,
                "execution_mode": h.execution_mode,
                "phase": h.phase,
                "sent_at": at_ns(h.sent_at_ns),
                "age_sec": seconds(age),
                "status": if stale { "STALE" } else { "LIVE" },
                "blank_reason": stale.then(|| format!(
                    "마지막 heartbeat {} — 기준 {}초 초과, 러너가 멈췄을 수 있음",
                    kst_text_or_raw(h.sent_at_ns.div_euclid(1_000)),
                    HEARTBEAT_STALE_AFTER_NS / 1_000_000_000
                )),
            })
        }
    }
}

/// `(mode, as_of, reason)`: the execution mode every configured deployment's
/// fresh heartbeat states, or why none is stated.
pub fn execution_mode(read: &RuntimeRead) -> (Option<String>, Option<i64>, Option<String>) {
    let now_ns = read.now_ns();
    let mut modes: BTreeMap<String, i64> = BTreeMap::new();
    let mut reasons = Vec::new();
    for deployment in &read.deployments {
        match deployment.facts.as_ref().map(|f| f.heartbeat.as_ref()) {
            None => reasons.push(
                deployment
                    .runtime
                    .reason
                    .clone()
                    .unwrap_or_else(|| "러너 기록을 읽지 못함".to_string()),
            ),
            Some(None) => reasons.push("러너 신호 없음 — 러너 기동 전".to_string()),
            Some(Some(h)) if now_ns.saturating_sub(h.sent_at_ns) > HEARTBEAT_STALE_AFTER_NS => {
                reasons.push(format!(
                    "러너 신호가 {} 이후 멈춤",
                    kst_text_or_raw(h.sent_at_ns.div_euclid(1_000))
                ));
            }
            Some(Some(h)) => {
                let at = modes
                    .entry(h.execution_mode.clone())
                    .or_insert(h.sent_at_ns);
                *at = (*at).max(h.sent_at_ns);
            }
        }
    }
    if !reasons.is_empty() {
        return (None, None, join(&reasons));
    }
    match modes.len() {
        0 => (None, None, Some("러너 배포 없음".to_string())),
        1 => modes
            .into_iter()
            .next()
            .map_or((None, None, None), |(mode, at)| {
                (Some(mode), Some(at), None)
            }),
        _ => (
            None,
            None,
            Some(format!(
                "배포마다 실행 모드가 다름 — {}",
                modes.keys().cloned().collect::<Vec<_>>().join(", ")
            )),
        ),
    }
}

// ── FX and the combined view ─────────────────────────────────────────────────

/// A decimal string (`"-1350.25"`) as `(raw, scale)`, exactly; `None` for
/// anything else (an exponent, a second point, no digit).
pub fn parse_decimal(text: &str) -> Option<(i128, u8)> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    if !whole
        .bytes()
        .chain(fraction.bytes())
        .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let scale = u8::try_from(fraction.len()).ok().filter(|s| *s <= 18)?;
    let raw: i128 = format!("{whole}{fraction}").parse().ok()?;
    Some((if negative { -raw } else { raw }, scale))
}

fn widen(raw: i128, from: u8, to: u8) -> Option<i128> {
    raw.checked_mul(10_i128.checked_pow(u32::from(to.checked_sub(from)?))?)
}

/// `fx{pair, rate, as_of, status, source, use, blank_reason}` from the desk's
/// market strip (`ui.index_strip.v1` item `USDKRW`).
pub fn fx_from_strip(strip: &Value) -> Value {
    let item = strip
        .get("items")
        .and_then(Value::as_array)
        .and_then(|items| {
            items
                .iter()
                .find(|i| i.get("key").and_then(Value::as_str) == Some("USDKRW"))
        });
    let Some(item) = item else {
        return json!({
            "pair": "USD/KRW", "rate": null, "as_of": null, "status": "MISSING",
            "source": null, "use": "DISPLAY_ONLY",
            "blank_reason": "시장 띠에 USD/KRW 항목이 없음",
        });
    };
    let rate = item.get("value").and_then(|v| match v {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) => Some(s.clone()),
        _ => None,
    });
    let status = item
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("MISSING");
    let reason = if rate.is_none() {
        Some(
            item.get("blank_reason")
                .and_then(Value::as_str)
                .unwrap_or("USD/KRW 미수집")
                .to_string(),
        )
    } else if status == "STALE" {
        item.get("blank_reason")
            .and_then(Value::as_str)
            .map(|r| format!("환율 낡음 — {r}"))
    } else {
        None
    };
    json!({
        "pair": "USD/KRW",
        "rate": rate,
        "as_of": item.get("as_of").cloned().unwrap_or(Value::Null),
        "status": if rate.is_some() { status } else { "MISSING" },
        "source": item.get("source").cloned().unwrap_or(Value::Null),
        "use": "DISPLAY_ONLY",
        "blank_reason": reason,
    })
}

/// `combined{currency: KRW, kr_nav, us_nav, us_nav_krw, total, fx, status,
/// use, blank_reason}` — the KR and US mark-to-market NAVs added under `fx`,
/// for display only.
pub fn combined(read: &RuntimeRead, fx: &Value) -> Value {
    let mut reasons = Vec::new();
    let mut nav_stale = false;
    let mut nav = |market: &str, reasons: &mut Vec<String>| -> Option<String> {
        let (_, account) = match read.account_of(market) {
            Ok(found) => found,
            Err(reason) => {
                reasons.push(reason);
                return None;
            }
        };
        let valuation = Display::new().account(&account.account_id);
        match valuation.get("nav_mark").and_then(Value::as_str) {
            Some(nav) => {
                if valuation.get("status").and_then(Value::as_str) == Some("STALE") {
                    nav_stale = true;
                    reasons.push(format!(
                        "{} 평가 낡음 — {}",
                        super::market_word(market),
                        valuation
                            .get("blank_reason")
                            .and_then(Value::as_str)
                            .unwrap_or("REASON_NOT_RECORDED: 러너 평가 블록에 blank_reason 없음")
                    ));
                }
                Some(nav.to_string())
            }
            None => {
                reasons.push(format!(
                    "{} 평가 NAV 없음 — {}",
                    super::market_word(market),
                    valuation
                        .get("blank_reason")
                        .and_then(Value::as_str)
                        .unwrap_or("REASON_NOT_RECORDED: 러너 평가 블록에 blank_reason 없음")
                ));
                None
            }
        }
    };
    let kr = nav("KR", &mut reasons);
    let us = nav("US", &mut reasons);
    let rate = fx.get("rate").and_then(Value::as_str).map(str::to_string);
    if rate.is_none() {
        reasons.push(format!(
            "USD/KRW 없음 — {}",
            fx.get("blank_reason")
                .and_then(Value::as_str)
                .unwrap_or("환율 원천 없음")
        ));
    }
    let computed = (|| {
        let (k, ks) = parse_decimal(kr.as_deref()?)?;
        let (u, us_scale) = parse_decimal(us.as_deref()?)?;
        let (r, rs) = parse_decimal(rate.as_deref()?)?;
        let converted_scale = us_scale.checked_add(rs)?;
        let converted = u.checked_mul(r)?;
        let scale = ks.max(converted_scale);
        let total = widen(k, ks, scale)?.checked_add(widen(converted, converted_scale, scale)?)?;
        Some((
            super::portfolio::decimal128(converted, converted_scale),
            super::portfolio::decimal128(total, scale),
        ))
    })();
    let fx_stale = fx.get("status").and_then(Value::as_str) == Some("STALE");
    if fx_stale && let Some(reason) = fx.get("blank_reason").and_then(Value::as_str) {
        reasons.push(reason.to_string());
    }
    json!({
        "currency": "KRW",
        "kr_nav": kr,
        "us_nav": us,
        "us_nav_krw": computed.as_ref().map(|(c, _)| c.clone()),
        "total": computed.as_ref().map(|(_, t)| t.clone()),
        "fx": fx,
        "status": if computed.is_none() { "MISSING" } else if fx_stale || nav_stale { "STALE" } else { "LIVE" },
        "use": "DISPLAY_ONLY",
        "note": "표시용 환산 — 국장·미장 자본은 독립이고 환율은 어떤 사이징에도 쓰지 않음",
        "blank_reason": join(&reasons),
    })
}
