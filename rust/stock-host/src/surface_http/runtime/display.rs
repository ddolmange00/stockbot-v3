//! The runner's display facts (`runtime.sqlite` generation 10,
//! `composition::valuation`) as the runner-source models carry them
//! (`plan/UI.md` §16 · §18 · §19): the current mark of an instrument, a
//! scenario's distances, a lot's unrealized P&L and R multiple, the 52-week
//! range, an account's mark-to-market NAV, the heartbeat and the execution
//! mode — and the display-only KR+US combination under a USD/KRW rate.
//!
//! The surface computes none of these figures. It projects the runner's
//! documents, turns `*_ns` into RFC 3339, codes into sentences, and judges one
//! thing of its own: **age**. The runner restates its valuation every 5 s
//! (`PUBLISH_INTERVAL_NS`) and its heartbeat every second, so a publication
//! older than [`PUBLICATION_STALE_AFTER_NS`] (six missed publications) or a
//! heartbeat older than the writer lease's TTL is `STALE` — a runner that
//! stopped leaves its last rows behind, and they must not read as current.
//!
//! The one sum the surface does make is the combined view: KR NAV (KRW) plus
//! US NAV (USD) × the USD/KRW rate the desk's market strip already shows
//! (`ui.index_strip.v1` `USDKRW`, `kr_night_live.usdkrw`). It is labelled
//! display-only: the markets never share capital (`STRATEGY.md` §1), and no
//! rate reaches a sizing path.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::read::{DisplayFacts, Heartbeat, RuntimeFacts};
use super::{RuntimeRead, at_ns, at_value, join};
use crate::composition::valuation::MarkDoc;
use crate::legacy_import::py::kst_text_or_raw;

/// A valuation publication older than this is stale (six missed 5 s
/// publications).
pub const PUBLICATION_STALE_AFTER_NS: i64 = 30_000_000_000;
/// A heartbeat older than the writer lease's TTL is stale: the lease itself
/// may be taken over past it.
pub const HEARTBEAT_STALE_AFTER_NS: i64 = stock_domain::sqlite::LEASE_TTL_NS;

fn seconds(ns: i64) -> f64 {
    ((ns as f64) / 1e8).round() / 10.0
}

fn missing_text(code: &str) -> String {
    match code {
        "NO_MARK" => {
            "기준가 없음 — 러너가 이 종목의 호가·체결·완료 일봉을 하나도 갖고 있지 않음".to_string()
        }
        "FEE_REFUSED" => "가정 청산 수수료를 계좌 수수료표가 거부함".to_string(),
        "ARITHMETIC" => "금액 계산이 정수 범위를 넘음".to_string(),
        "NO_1R" => "이 로트에는 1R 이 없음(ACCUMULATE 는 R 을 쓰지 않음)".to_string(),
        "NON_POSITIVE_1R" => "1R 이 0 이하라 R 배수를 낼 수 없음".to_string(),
        "LOT_WITHOUT_MARK" => "기준가 없는 로트가 있어 평가 NAV 를 싣지 않음".to_string(),
        "NO_COMPLETED_D1" => "러너 봉 저장소에 이 종목의 완료 일봉이 없음".to_string(),
        "FLAT_RANGE" => "52주 고가와 저가가 같아 위치를 낼 수 없음".to_string(),
        other => format!("러너 사유 {other}"),
    }
}

fn source_word(source: &str) -> &'static str {
    match source {
        "BOOK_MID" => "호가 중간값",
        "TRADE" => "최근 체결(S1)",
        "D1_CLOSE" => "직전 완료 일봉 종가",
        _ => "목록 밖 원천 코드",
    }
}

/// The display facts of one deployment at one instant.
#[derive(Clone, Copy, Debug)]
pub struct Display<'a> {
    facts: Option<&'a DisplayFacts>,
    now_ns: i64,
}

impl<'a> Display<'a> {
    /// The deployment's facts.
    pub fn of(facts: Option<&'a RuntimeFacts>, now_ns: i64) -> Display<'a> {
        Display {
            facts: facts.map(|f| &f.display),
            now_ns,
        }
    }

    /// Straight from a read of the display tables.
    pub fn from_display(facts: &'a DisplayFacts, now_ns: i64) -> Display<'a> {
        Display {
            facts: Some(facts),
            now_ns,
        }
    }

    /// Why nothing (or nothing current) is published, when so.
    pub fn publication_reason(&self) -> Option<String> {
        let Some(facts) = self.facts else {
            return Some("러너 상태 DB 를 읽지 못해 평가를 싣지 않음".to_string());
        };
        match facts.published_at_ns {
            None => Some(
                "러너가 평가를 게시한 적 없음 — Shadow 러너 기동 전(또는 추적 종목 없음)"
                    .to_string(),
            ),
            Some(at) if self.now_ns.saturating_sub(at) > PUBLICATION_STALE_AFTER_NS => {
                Some(format!(
                    "러너 평가 게시가 {} 이후 멈춤(기준 {}초) — 러너가 멈췄을 수 있음",
                    kst_text_or_raw(at.div_euclid(1_000)),
                    PUBLICATION_STALE_AFTER_NS / 1_000_000_000
                ))
            }
            Some(_) => None,
        }
    }

    fn valuation(&self, scope: &str, subject: &str) -> Option<&'a Map<String, Value>> {
        self.facts?
            .valuations
            .get(&(scope.to_string(), subject.to_string()))
            .and_then(Value::as_object)
    }

    /// The planner's capital base the runner published for `account_id`
    /// (`runtime_valuation` ACCOUNT `capital_base`, lead 46 2026-10-13):
    /// `{value, scale, basis, marked, at_cost, marks}`; `None` when the
    /// runner published none (an older runner, or no valuation yet).
    pub fn capital_base(&self, account_id: &str) -> Option<&'a Value> {
        self.valuation("ACCOUNT", account_id)?
            .get("capital_base")
            .filter(|doc| doc.is_object())
    }

    fn mark_doc(&self, instrument: &str) -> Option<&'a MarkDoc> {
        self.facts?.marks.get(instrument)
    }

    /// `current{price, source, as_of, age_sec, quality, stale, status,
    /// published_at, blank_reason}` of an instrument.
    pub fn mark(&self, instrument: &str) -> Value {
        let publication = self.publication_reason();
        let Some(mark) = self.mark_doc(instrument) else {
            let reason = publication.unwrap_or_else(|| {
                "러너가 이 종목의 기준가를 게시하지 않음 — 호가·체결·완료 일봉이 모두 없거나 추적 종목이 아님"
                    .to_string()
            });
            return json!({
                "price": null, "source": null, "as_of": null, "age_sec": null,
                "quality": null, "stale": null, "status": "MISSING",
                "published_at": null, "blank_reason": reason,
            });
        };
        let mut reasons = Vec::new();
        if mark.stale {
            reasons.push(format!(
                "{} 기준({}) — 시세 허용 {}초를 넘은 값",
                source_word(mark.source.code()),
                kst_text_or_raw(mark.as_of_ns.div_euclid(1_000)),
                mark.max_age_ns / 1_000_000_000
            ));
        }
        reasons.extend(publication.clone());
        let age = self.now_ns.saturating_sub(mark.as_of_ns);
        json!({
            "price": mark.price,
            "source": mark.source.code(),
            "as_of": at_ns(mark.as_of_ns),
            "age_sec": seconds(age),
            "quality": mark.quality,
            "stale": mark.stale || publication.is_some(),
            "status": if mark.stale || publication.is_some() { "STALE" } else { "LIVE" },
            "published_at": at_ns(mark.published_at_ns),
            "blank_reason": join(&reasons),
        })
    }

    /// `distance{entry, stop, target, basis, blank_reason}` of an open
    /// candidate's scenario — each level `{price, distance, distance_bp}`.
    pub fn distance(&self, candidate_id: &str) -> Value {
        let Some(doc) = self.valuation("SCENARIO", candidate_id) else {
            return json!({
                "entry": null, "stop": null, "target": null, "basis": null,
                "blank_reason": self.publication_reason().unwrap_or_else(|| {
                    "러너가 이 후보의 시나리오 거리를 게시하지 않음 — 시나리오 전이거나 종목의 시장이 러너 시장 표에 없음".to_string()
                }),
            });
        };
        let mut reasons: Vec<String> = doc
            .get("missing")
            .and_then(Value::as_str)
            .map(missing_text)
            .into_iter()
            .collect();
        reasons.extend(self.publication_reason());
        json!({
            "entry": doc.get("entry").cloned().unwrap_or(Value::Null),
            "stop": doc.get("stop").cloned().unwrap_or(Value::Null),
            "target": doc.get("target").cloned().unwrap_or(Value::Null),
            "basis": doc.get("distance_basis").cloned().unwrap_or(Value::Null),
            "blank_reason": join(&reasons),
        })
    }

    /// `candidate_grade` of a candidate: what the runner restated on the
    /// scenario's valuation document (`composition/runner.rs`
    /// `grade_document`) — for S04 the §3-3 grade, playbook score, breakdown
    /// and sources with the screen; for every other package its `rule`,
    /// `rule_version`, `screen`, `screeners` and `candidate_types` only (de R1
    /// 74515b40d: the grade keys absent = no grading rule) — with
    /// `blank_reason` = why it is stale. Without it, `grade: null` and a
    /// registry cause (`desk.toml`): `DESK_SCENARIO_NOT_PUBLISHED` (no scenario
    /// document) or `DESK_CANDIDATE_SCREEN_ABSENT` (a document without the
    /// key). The surface grades nothing itself.
    pub fn candidate_grade(&self, candidate_id: &str) -> Value {
        let publication = self.publication_reason();
        let found = self
            .valuation("SCENARIO", candidate_id)
            .map(|doc| doc.get("candidate_grade"));
        match found {
            Some(Some(Value::Object(doc))) => {
                let mut doc = doc.clone();
                doc.insert(
                    "blank_reason".into(),
                    publication.map_or(Value::Null, Value::String),
                );
                Value::Object(doc)
            }
            found => json!({
                "grade": null,
                "cause": desk_cause(if found.is_some() {
                    "DESK_CANDIDATE_SCREEN_ABSENT"
                } else {
                    "DESK_SCENARIO_NOT_PUBLISHED"
                }),
                "blank_reason": publication.map_or(Value::Null, Value::String),
            }),
        }
    }

    /// `valuation{market_value, unrealized_gross, close_fee, unrealized_net,
    /// unrealized_net_bp_of_cost, r_multiple_bp, close_fee_basis, mark,
    /// r_blank_reason, blank_reason}` of a position (`<account>:<lot>`).
    pub fn lot(&self, position_id: &str, instrument: &str) -> Value {
        let mark = self.mark(instrument);
        let Some(doc) = self.valuation("LOT", position_id) else {
            return json!({
                "market_value": null, "unrealized_gross": null, "close_fee": null,
                "unrealized_net": null, "unrealized_net_bp_of_cost": null, "r_multiple_bp": null,
                "close_fee_basis": null, "mark": mark, "r_blank_reason": null,
                "blank_reason": self.publication_reason().unwrap_or_else(|| {
                    "러너가 이 로트의 평가를 게시하지 않음 — 열린 로트가 아님(수량 0) 또는 게시 전".to_string()
                }),
            });
        };
        let field = |key: &str| doc.get(key).cloned().unwrap_or(Value::Null);
        let mut reasons: Vec<String> = doc
            .get("missing")
            .and_then(Value::as_str)
            .map(missing_text)
            .into_iter()
            .collect();
        reasons.extend(self.publication_reason());
        json!({
            "market_value": field("market_value"),
            "unrealized_gross": field("unrealized_gross"),
            "close_fee": field("close_fee"),
            "unrealized_net": field("unrealized_net"),
            "unrealized_net_bp_of_cost": field("unrealized_net_bp_of_cost"),
            "r_multiple_bp": field("r_multiple_bp"),
            "close_fee_basis": field("close_fee_basis"),
            "mark": mark,
            "r_blank_reason": doc.get("r_missing").and_then(Value::as_str).map(missing_text),
            "blank_reason": join(&reasons),
        })
    }

    /// `week52{basis, sessions, complete, from_date, to_date, high, high_date,
    /// low, low_date, last_close, position_bp, position_blank_reason,
    /// blank_reason}` of an instrument, from completed daily bars.
    pub fn week52(&self, instrument: &str) -> Value {
        let empty = |reason: String| {
            json!({
                "basis": null, "sessions": null, "complete": null, "from_date": null,
                "to_date": null, "high": null, "high_date": null, "low": null, "low_date": null,
                "last_close": null, "position_bp": null, "position_blank_reason": null,
                "blank_reason": reason,
            })
        };
        let Some(doc) = self.valuation("INSTRUMENT", instrument) else {
            return empty(self.publication_reason().unwrap_or_else(|| {
                "러너가 이 종목의 52주 범위를 게시하지 않음 — 러너 추적 종목이 아님".to_string()
            }));
        };
        let Some(week52) = doc.get("week52").and_then(Value::as_object) else {
            return empty(
                doc.get("missing")
                    .and_then(Value::as_str)
                    .map_or_else(|| "52주 범위 없음".to_string(), missing_text),
            );
        };
        let mut out = week52.clone();
        let position_reason = week52
            .get("position_missing")
            .and_then(Value::as_str)
            .map(missing_text);
        out.remove("position_missing");
        out.insert(
            "position_blank_reason".into(),
            position_reason.map_or(Value::Null, Value::String),
        );
        let mut reasons = Vec::new();
        if week52.get("complete") == Some(&Value::Bool(false)) {
            reasons.push(format!(
                "완료 일봉 {}개 — 52주(252 세션)에 못 미침",
                week52.get("sessions").and_then(Value::as_u64).unwrap_or(0)
            ));
        }
        reasons.extend(self.publication_reason());
        out.insert(
            "blank_reason".into(),
            join(&reasons).map_or(Value::Null, Value::String),
        );
        Value::Object(out)
    }

    /// `valuation{nav_mark, nav_after_close_fees, market_value,
    /// unrealized_gross, unrealized_net, close_fees, unrealized_net_bp_of_book,
    /// book_at_cost, lots, lots_marked, lots_stale_mark, lots_without_mark,
    /// published_at, status, blank_reason}` of an account.
    pub fn account(&self, account_id: &str) -> Value {
        let publication = self.publication_reason();
        let Some(doc) = self.valuation("ACCOUNT", account_id) else {
            return json!({
                "nav_mark": null, "nav_after_close_fees": null, "market_value": null,
                "unrealized_gross": null, "unrealized_net": null, "close_fees": null,
                "unrealized_net_bp_of_book": null, "book_at_cost": null, "lots": null,
                "lots_marked": null, "lots_stale_mark": null, "lots_without_mark": null,
                "published_at": null, "status": "MISSING",
                "blank_reason": publication.unwrap_or_else(|| "러너가 이 계좌의 평가를 게시하지 않음".to_string()),
            });
        };
        let field = |key: &str| doc.get(key).cloned().unwrap_or(Value::Null);
        let mut reasons: Vec<String> = doc
            .get("missing")
            .and_then(Value::as_str)
            .map(|code| {
                if code == "LOT_WITHOUT_MARK" {
                    format!(
                        "기준가 없는 로트 {}개 — 평가 NAV 를 싣지 않음",
                        doc.get("lots_without_mark")
                            .and_then(Value::as_u64)
                            .unwrap_or(0)
                    )
                } else {
                    missing_text(code)
                }
            })
            .into_iter()
            .collect();
        let stale_marks = doc
            .get("lots_stale_mark")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if stale_marks > 0 {
            reasons.push(format!(
                "허용 시간을 넘은 기준가로 평가한 로트 {stale_marks}개"
            ));
        }
        reasons.extend(publication.clone());
        let stale = publication.is_some() || stale_marks > 0;
        json!({
            "nav_mark": field("nav_mark"),
            "nav_after_close_fees": field("nav_after_close_fees"),
            "market_value": field("market_value"),
            "unrealized_gross": field("unrealized_gross"),
            "unrealized_net": field("unrealized_net"),
            "close_fees": field("close_fees"),
            "unrealized_net_bp_of_book": field("unrealized_net_bp_of_book"),
            "book_at_cost": field("book_at_cost"),
            "lots": field("lots"),
            "lots_marked": field("lots_marked"),
            "lots_stale_mark": field("lots_stale_mark"),
            "lots_without_mark": field("lots_without_mark"),
            "published_at": at_value(doc.get("published_at_ns").and_then(Value::as_i64)),
            "status": if field("nav_mark").is_null() { "MISSING" } else if stale { "STALE" } else { "LIVE" },
            "blank_reason": join(&reasons),
        })
    }
}

/// Adds `current` and `distance` to a candidate row (`runtime::candidate_row`).
pub fn decorate_candidate(row: &mut Value, display: Display<'_>) {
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

/// A registry cause of the desk owner (`stock-reasons/registry/desk.toml`) without arguments.
pub(crate) fn desk_cause(code: &str) -> Value {
    json!({"owner": "desk", "code": code, "args": {}})
}

/// Adds `valuation` to a position row (`runtime::position_row`).
pub fn decorate_position(row: &mut Value, display: Display<'_>) {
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
            "blank_reason": "runtime_heartbeat 행 없음 — Shadow 러너가 이 폴더에서 기동된 적 없음",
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
        let (index, account) = match read.account_of(market) {
            Ok(found) => found,
            Err(reason) => {
                reasons.push(reason);
                return None;
            }
        };
        let facts = read.deployments[index].facts.as_ref();
        let valuation = Display::of(facts, read.now_ns()).account(&account.account_id);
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
            super::review::decimal128(converted, converted_scale),
            super::review::decimal128(total, scale),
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
