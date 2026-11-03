//! `macro_release_analysis` from the official macro PIT ledger `data/state/macro_releases.sqlite3`
//! — the Python `readers._read_macro_release_analysis` and what it calls, ported rule for rule:
//!
//! * the ledger fold (`MacroReleaseStore.latest`, `macro-fold.v2.same_capture_measurements`):
//!   snapshots folded oldest-first per event up to the cutoff, a new measurement replacing its
//!   whole basis, the first-arrival stamps and the actual receipt derived in ledger order; then,
//!   like the window, the release scope ([`scope`], `macro-release-scope.v1`): a folded row that is
//!   not a release event (a US row of the retired FairEconomy export, a BLS row of another release
//!   than its kind) is left out, and the section names each one with its reason
//!   (`release_scope_excluded`, present when a row was left out);
//! * the deterministic interpretation (`macro_interpretation.interpret_macro_release`, policy
//!   `macro-interpretation.v3.reaction_receipt`) with the reaction receipt validation and the
//!   economic reading (`macro_economic_reading`, `macro_labor_context`);
//! * the section: the US releases of the last 90 days, the US schedule of the next 45 days with
//!   their expectations, the non-US schedule kept apart, and the observed reaction distribution.
//!
//! The ledger is opened read-only (`SQLITE_OPEN_READ_ONLY`; a WAL reader without a `-shm` file
//! uses a private index and creates nothing). Its snapshots are parsed once per (database, WAL)
//! version; the fold is kept while the cutoff takes the same snapshots ([`Folds`]), the windows and
//! the interpretation are recomputed at each cutoff.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value, json};

use super::super::FileMeta;
use super::super::py::{py_round, py_str, truthy};
use super::pyv::{
    aware_instant, finite, float_value, format_g, get, is_int, isclose_abs, isoformat_utc, number,
    py_eq, reported_scalar, str_or_empty,
};

pub mod scope;

pub const STORE_FILENAME: &str = "macro_releases.sqlite3";
const FOLD_POLICY_VERSION: &str = "macro-fold.v2.same_capture_measurements";
const INTERPRETATION_POLICY_VERSION: &str = "macro-interpretation.v3.reaction_receipt";
const ECONOMIC_RULE_VERSION: &str = "macro-economic.v1.official_current_series";
const LABOR_RULE_VERSION: &str = "macro-labor.v1.current_series";
const FOREIGN_UPCOMING_LIMIT: usize = 40;
const DAY_US: i64 = 86_400 * 1_000_000;

/// `shared.contracts.macro_actual.ACTUAL_RECEIPT_FIELDS`.
const ACTUAL_RECEIPT_FIELDS: [&str; 13] = [
    "event_id",
    "kind",
    "country",
    "actual",
    "unit",
    "data_period",
    "released_at_utc",
    "actual_source",
    "actual_series_id",
    "actual_calculation",
    "actual_basis",
    "actual_previous_current_series",
    "actual_previous_period",
];
/// `_ACTUAL_CAPTURE_FIELDS`: the receipt fields without the identity, plus the labor inputs.
const ACTUAL_CAPTURE_FIELDS: [&str; 11] = [
    "actual",
    "unit",
    "data_period",
    "released_at_utc",
    "actual_source",
    "actual_series_id",
    "actual_calculation",
    "actual_basis",
    "actual_previous_current_series",
    "actual_previous_period",
    "actual_labor_components",
];
/// `_EXPECTATION_CAPTURE_BUNDLES`, in its dict order.
const EXPECTATION_BUNDLES: [(&str, &[&str]); 2] = [
    (
        "survey_consensus",
        &[
            "survey_consensus",
            "survey_consensus_raw",
            "consensus_captured_at_utc",
            "consensus_source",
        ],
    ),
    (
        "model_nowcast",
        &[
            "model_nowcast",
            "model_nowcast_as_of",
            "model_nowcast_source",
            "model_nowcast_captured_at_utc",
            "model_nowcast_raw_sha256",
        ],
    ),
];

fn expectation_field(key: &str) -> bool {
    EXPECTATION_BUNDLES
        .iter()
        .any(|(_, fields)| fields.contains(&key))
}

/// One stored snapshot, parsed.
#[derive(Debug, Clone)]
pub struct Snapshot {
    instant: i64,
    event_id: String,
    captured_at: String,
    source_type: String,
    raw_sha256: String,
    payload: Map<String, Value>,
}

/// Every snapshot of the ledger in `(event_id, instant, captured_at, source_type)` order, or why
/// the ledger cannot be read (`(exception name, detail)`, as the Python `type(exc).__name__`).
pub type Ledger = Result<Vec<Snapshot>, (String, String)>;

/// Reads and parses the whole ledger once.
pub fn read_ledger(path: &Path) -> Ledger {
    let rows =
        read_rows(path).map_err(|error| ("OperationalError".to_string(), error.to_string()))?;
    let mut snapshots = Vec::with_capacity(rows.len());
    for (event_id, captured_at, payload, source_type, raw_sha256) in rows {
        let Some(instant) = aware_instant(Some(&Value::String(captured_at.clone()))) else {
            return Err((
                "ValueError".to_string(),
                format!("macro timestamp must include a timezone: {captured_at}"),
            ));
        };
        let decoded: Value = serde_json::from_str(&payload)
            .map_err(|error| ("ValueError".to_string(), error.to_string()))?;
        let Value::Object(payload) = decoded else {
            return Err((
                "ValueError".to_string(),
                "macro snapshot payload is not an object".to_string(),
            ));
        };
        snapshots.push(Snapshot {
            instant,
            event_id,
            captured_at,
            source_type,
            raw_sha256,
            payload,
        });
    }
    snapshots.sort_by(|a, b| {
        (&a.event_id, a.instant, &a.captured_at, &a.source_type).cmp(&(
            &b.event_id,
            b.instant,
            &b.captured_at,
            &b.source_type,
        ))
    });
    Ok(snapshots)
}

type Row = (String, String, String, String, String);

fn read_rows(path: &Path) -> rusqlite::Result<Vec<Row>> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_millis(500))?;
    let mut stmt = conn.prepare(
        "SELECT event_id, captured_at_utc, payload_json, source_type, raw_sha256 \
         FROM macro_release_snapshots ORDER BY event_id, captured_at_utc, source_type",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<Row>>>()?;
    Ok(rows)
}

/// One folded event ([`fold`]): the instant of its event time and its row.
type FoldedEvent = (i64, Map<String, Value>);

/// The fold of one read ledger, kept while the cutoff takes the same snapshots (DESK-1101-RUN
/// P0-9 `poll`: the section is recomputed every minute — its windows move with the clock — and
/// each time folded the whole ledger twice, 14,928 snapshots of 440 events on 11-03, ~0.3 s of
/// the desk's tick at every minute's first poll, sec 00–04 p50 304 ms against 10 ms the rest of
/// the minute).
///
/// The fold reads the cutoff only through which snapshots are at or before it
/// (`snap.instant > as_of` is skipped): the snapshots it takes are the first `n` of the ledger's
/// instants in order, so a cutoff that takes as many takes the same ones and folds to the same
/// events. Both windows of a section read the one fold.
#[derive(Debug, Default)]
pub struct Folds {
    /// The ledger's snapshot instants, sorted (once per ledger).
    instants: Option<Vec<i64>>,
    /// How many snapshots the kept fold took, and the fold.
    kept: Option<(usize, Result<Vec<FoldedEvent>, (String, String)>)>,
    /// Folds computed (tests).
    computed: usize,
}

impl Folds {
    /// The fold of `ledger` at `as_of` — kept, or computed when the cutoff takes other snapshots.
    /// One `Folds` is of one ledger (a ledger read again gets a fresh one).
    fn of(
        &mut self,
        ledger: &[Snapshot],
        as_of: i64,
    ) -> &Result<Vec<FoldedEvent>, (String, String)> {
        let instants = self.instants.get_or_insert_with(|| {
            let mut all: Vec<i64> = ledger.iter().map(|s| s.instant).collect();
            all.sort_unstable();
            all
        });
        let taken = instants.partition_point(|at| *at <= as_of);
        let kept = match self.kept.take() {
            Some((n, folded)) if n == taken => (n, folded),
            _ => {
                self.computed += 1;
                (taken, fold(ledger, as_of))
            }
        };
        &self.kept.insert(kept).1
    }

    /// How many folds were computed.
    pub fn computed(&self) -> usize {
        self.computed
    }
}

/// `MacroReleaseStore.latest_with_exclusions(window_start, window_end, as_of_utc=as_of)`: the
/// folded, windowed release events and the rows the release scope left out ([`scope`]) — the
/// kept fold ([`Folds`]) windowed.
fn latest(
    folds: &mut Folds,
    ledger: &[Snapshot],
    window: (i64, i64),
    as_of: i64,
) -> Result<scope::Scoped, (String, String)> {
    match folds.of(ledger, as_of) {
        Ok(folded) => Ok(windowed(folded, window)),
        Err(error) => Err(error.clone()),
    }
}

/// The events of `folded` whose event time is in `window` (inclusive), by scheduled time and
/// event id, split by the release scope ([`scope::split`]).
fn windowed(folded: &[FoldedEvent], window: (i64, i64)) -> scope::Scoped {
    let mut selected: Vec<Map<String, Value>> = folded
        .iter()
        .filter(|(at, _)| *at >= window.0 && *at <= window.1)
        .map(|(_, row)| row.clone())
        .collect();
    selected.sort_by(|a, b| {
        (
            str_or_empty(a.get("scheduled_at_utc")),
            str_or_empty(a.get("event_id")),
        )
            .cmp(&(
                str_or_empty(b.get("scheduled_at_utc")),
                str_or_empty(b.get("event_id")),
            ))
    });
    scope::split(selected)
}

/// The ledger's snapshots at or before `as_of` folded oldest-first per event (the fold half of
/// `MacroReleaseStore.latest`), in first-capture order, each event with the instant of its event
/// time (scheduled, else released, else received); an event without one is in no window and left
/// out, one whose time has no timezone is the read's error.
fn fold(ledger: &[Snapshot], as_of: i64) -> Result<Vec<FoldedEvent>, (String, String)> {
    let mut accumulated: BTreeMap<&str, Map<String, Value>> = BTreeMap::new();
    let mut order: Vec<&str> = Vec::new();
    let mut arrivals: BTreeMap<&str, Map<String, Value>> = BTreeMap::new();
    let mut actuals: BTreeMap<&str, Value> = BTreeMap::new();
    let mut unapplied: BTreeMap<&str, Map<String, Value>> = BTreeMap::new();
    for snap in ledger {
        if snap.instant > as_of {
            continue;
        }
        let event = snap.event_id.as_str();
        let target = accumulated.entry(event).or_insert_with(|| {
            order.push(event);
            Map::new()
        });
        let decoded = &snap.payload;
        let stamps = arrivals.entry(event).or_default();
        stamps
            .entry("first_captured_at_utc")
            .or_insert_with(|| json!(snap.captured_at));
        let has_actual = decoded.get("actual").is_some_and(|v| !v.is_null());
        if has_actual {
            stamps
                .entry("actual_first_captured_at_utc")
                .or_insert_with(|| json!(snap.captured_at));
            let values: Map<String, Value> = ACTUAL_RECEIPT_FIELDS
                .iter()
                .map(|key| ((*key).to_string(), get(decoded, key)))
                .collect();
            let mut receipt = json!({
                "schema": "macro_actual_receipt.v1", "captured_at_utc": snap.captured_at,
                "source_type": snap.source_type, "raw_sha256": snap.raw_sha256,
                "hash_basis": "STORED_CAPTURE_RECEIPT", "values": values,
            });
            if let Some(labor) = decoded.get("actual_labor_components") {
                receipt["labor_components"] = labor.clone();
            }
            actuals.insert(event, receipt);
        }
        for (key, value) in decoded {
            if expectation_field(key) {
                continue;
            }
            if !value.is_null() || !target.contains_key(key) {
                target.insert(key.clone(), value.clone());
            }
        }
        if has_actual {
            for key in ACTUAL_CAPTURE_FIELDS {
                match decoded.get(key) {
                    Some(value) => {
                        target.insert(key.to_string(), value.clone());
                    }
                    None => {
                        target.remove(key);
                    }
                }
            }
        }
        for (anchor, fields) in EXPECTATION_BUNDLES {
            let replace = |target: &mut Map<String, Value>| {
                for key in fields {
                    match decoded.get(*key) {
                        Some(value) => {
                            target.insert((*key).to_string(), value.clone());
                        }
                        None => {
                            target.remove(*key);
                        }
                    }
                }
            };
            if decoded.get(anchor).is_some_and(|v| !v.is_null()) {
                replace(target);
            } else if fields.iter().any(|key| decoded.contains_key(*key)) {
                let kept: Map<String, Value> = fields
                    .iter()
                    .filter_map(|key| decoded.get(*key).map(|v| ((*key).to_string(), v.clone())))
                    .collect();
                unapplied.entry(event).or_default().insert(
                    anchor.to_string(),
                    json!({
                        "reason": "NO_NEW_OBSERVATION", "captured_at_utc": snap.captured_at,
                        "source_type": snap.source_type, "raw_sha256": snap.raw_sha256,
                        "fields": kept,
                    }),
                );
                if target.get(anchor).is_none_or(Value::is_null) {
                    replace(target);
                }
            }
        }
    }
    let mut folded = Vec::with_capacity(order.len());
    for event in order {
        let mut row = accumulated.remove(event).unwrap_or_default();
        row.insert("fold_policy_version".into(), json!(FOLD_POLICY_VERSION));
        if let Some(stamps) = arrivals.remove(event) {
            row.extend(stamps);
        }
        if let Some(receipt) = actuals.remove(event) {
            row.insert("actual_receipt".into(), receipt);
        }
        if let Some(inputs) = unapplied.remove(event) {
            row.insert("unapplied_capture_inputs".into(), Value::Object(inputs));
        }
        let event_time = ["scheduled_at_utc", "released_at_utc", "received_at_utc"]
            .iter()
            .find_map(|key| row.get(*key).filter(|v| truthy(v)))
            .map(py_str)
            .unwrap_or_default();
        if event_time.is_empty() {
            continue; // every read here is windowed
        }
        let Some(at) = aware_instant(Some(&Value::String(event_time.clone()))) else {
            return Err((
                "ValueError".to_string(),
                format!("macro timestamp must include a timezone: {event_time}"),
            ));
        };
        folded.push((at, row));
    }
    Ok(folded)
}

// ── macro_interpretation ────────────────────────────────────────────────────────────────

/// `POLICY[kind]["label"]` (the kind itself when absent).
fn policy_label(kind: &str) -> String {
    match kind {
        "CPI" => "소비자물가",
        "CORE_CPI" | "CORE_CPI_MOM" => "근원 소비자물가",
        "PPI" => "생산자물가",
        "PCE" => "개인소비지출 물가",
        "NFP" => "고용",
        "UNEMPLOYMENT" => "실업률",
        "AVERAGE_HOURLY_EARNINGS_MOM" => "시간당 임금",
        "RETAIL_SALES" => "소매판매",
        "DURABLE_GOODS" => "내구재 주문",
        "HOUSING_STARTS" => "주택 착공",
        other => other,
    }
    .to_string()
}

/// `usable_consensus(event)`.
fn usable_consensus(event: &Map<String, Value>) -> (Option<f64>, Option<&'static str>) {
    let Some(consensus) = number(event.get("survey_consensus")) else {
        // 2026-10-18 부터 설문 원천을 수집하지 않는다(official_macro_releases 모듈 설명).
        return (
            None,
            Some(
                "설문 예상치 없음 — 수집하는 설문 원천이 없음(ForexFactory 는 약관이 복제·재배포를 금지해 2026-10-18 에 멈춤)",
            ),
        );
    };
    let captured = aware_instant(event.get("consensus_captured_at_utc"));
    let released = aware_instant(released_or_scheduled(event));
    let Some(captured) = captured else {
        return (
            None,
            Some("설문 예상치 수집 시각 없음 — 발표 전 값인지 확인 불가"),
        );
    };
    let Some(released) = released else {
        return (
            None,
            Some("발표 기준 시각 미확인 — 발표 전 예상인지 확인 불가"),
        );
    };
    if captured >= released {
        return (
            None,
            Some("설문 예상치가 발표 뒤에 수집됨 — 예상으로 쓰지 않음"),
        );
    }
    (Some(consensus), None)
}

/// `event.get("released_at_utc") or event.get("scheduled_at_utc")`.
fn released_or_scheduled(event: &Map<String, Value>) -> Option<&Value> {
    match event.get("released_at_utc") {
        Some(value) if truthy(value) => Some(value),
        _ => event.get("scheduled_at_utc"),
    }
}

/// `usable_nowcast(event, as_of=as_of)`.
fn usable_nowcast(
    event: &Map<String, Value>,
    as_of: Option<&str>,
) -> (Option<f64>, Option<&'static str>) {
    let Some(value) = number(event.get("model_nowcast")) else {
        return (None, Some("모델 예측 없음"));
    };
    let Some(captured) = aware_instant(event.get("model_nowcast_captured_at_utc")) else {
        return (
            None,
            Some("모델 예측 수집 시각 없음 — 발표 전 값인지 확인 불가"),
        );
    };
    if let Some(as_of) = as_of {
        let cutoff = aware_instant(Some(&json!(as_of)));
        if cutoff.is_none_or(|cutoff| captured > cutoff) {
            return (
                None,
                Some("모델 예측 수집 시각이 조회 시점에 확인되지 않음"),
            );
        }
    }
    let Some(released) = aware_instant(released_or_scheduled(event)) else {
        return (
            None,
            Some("발표 기준 시각 미확인 — 발표 전 모델 예측인지 확인 불가"),
        );
    };
    if captured >= released {
        return (
            None,
            Some("모델 예측이 발표 뒤에 수집됨 — 발표 전 예상으로 쓰지 않음"),
        );
    }
    if let Some(published) = aware_instant(event.get("model_nowcast_as_of"))
        && published > captured
    {
        return (
            None,
            Some("모델 판본 시각이 수집 시각보다 늦음 — 시각 근거 불일치"),
        );
    }
    (Some(value), None)
}

/// `_reaction_confirmation(reactions)`.
fn reaction_confirmation(reactions: &Map<String, Value>) -> &'static str {
    let observed: Vec<(&str, f64)> = ["US2Y", "DXY", "NQ", "BTC"]
        .iter()
        .filter_map(|key| number(reactions.get(*key)).map(|v| (*key, v)))
        .collect();
    if observed.is_empty() {
        return "UNOBSERVED";
    }
    let (mut supportive, mut opposing) = (0, 0);
    for (key, value) in &observed {
        let matches = if matches!(*key, "NQ" | "BTC") {
            *value > 0.0
        } else {
            *value < 0.0
        };
        if matches {
            supportive += 1;
        } else if *value != 0.0 {
            opposing += 1;
        }
    }
    let directional: BTreeSet<&str> = observed
        .iter()
        .filter(|(_, value)| *value != 0.0)
        .map(|(key, _)| *key)
        .collect();
    let cross_asset = (directional.contains("NQ") || directional.contains("BTC"))
        && (directional.contains("US2Y") || directional.contains("DXY"));
    if supportive >= 2 && opposing == 0 {
        return if cross_asset {
            "CONFIRMED_RISK_ON"
        } else {
            "PARTIAL_REACTION"
        };
    }
    if opposing >= 2 && supportive == 0 {
        return if cross_asset {
            "CONFIRMED_RISK_OFF"
        } else {
            "PARTIAL_REACTION"
        };
    }
    if supportive > 0 && opposing > 0 {
        return "MIXED_REACTION";
    }
    if supportive == 0 && opposing == 0 {
        "FLAT_REACTION"
    } else {
        "PARTIAL_REACTION"
    }
}

/// What the desk says beside a stored reaction measured on Yahoo (lead 2026-10-18): the venue
/// stays the stored rows' own, and no new reaction is collected there.
pub const YAHOO_RETIRED_NOTE: &str = "출처 Yahoo — 약관(Terms of Service §4 ⑨)이 자동 수집을 금지해 2026-10-18 에 멈춤 · 저장된 반응만, 새 수집 없음";

/// [`YAHOO_RETIRED_NOTE`] for a stored axis measured on `venue`.
pub fn retired_venue_note(venue: &str) -> Option<&'static str> {
    (venue == "YAHOO").then_some(YAHOO_RETIRED_NOTE)
}

/// `shared.contracts.macro_reaction.MACRO_REACTION_AXES`.
struct Axis {
    axis: &'static str,
    venue: &'static str,
    instrument: &'static str,
    sign: i64,
    basis: &'static str,
    kind: &'static str,
}

const AXES: [Axis; 4] = [
    Axis {
        axis: "US2Y",
        venue: "YAHOO",
        instrument: "ZT=F",
        sign: -1,
        basis: "ZT=F 2년물 국채선물 가격 %변화 부호반전 — 수익률 방향 프록시(bp 아님)",
        kind: "SIGNED_PRICE_RETURN_PROXY",
    },
    Axis {
        axis: "DXY",
        venue: "YAHOO",
        instrument: "DX-Y.NYB",
        sign: 1,
        basis: "달러지수 %변화",
        kind: "PRICE_RETURN",
    },
    Axis {
        axis: "NQ",
        venue: "YAHOO",
        instrument: "NQ=F",
        sign: 1,
        basis: "나스닥100 선물 %변화",
        kind: "PRICE_RETURN",
    },
    Axis {
        axis: "BTC",
        venue: "BINANCE",
        instrument: "BTCUSDT",
        sign: 1,
        basis: "Binance USD-M 선물 %변화",
        kind: "PRICE_RETURN",
    },
];

impl Axis {
    /// `MacroReactionAxis.to_dict()`.
    fn to_dict(&self) -> Value {
        json!({
            "venue": self.venue, "instrument": self.instrument,
            "sign_multiplier": self.sign, "basis": self.basis,
            "measurement_kind": self.kind, "unit": "PERCENT",
            "bar_interval_seconds": 300,
        })
    }
}

fn reason_label(code: &str) -> &'static str {
    match code {
        "MEASUREMENT_POLICY_UNVERIFIED" => "측정 판본을 확인할 수 없음",
        "OBSERVATION_CLOCK_UNVERIFIED" => "발표·수집·조회 시각 근거 부족",
        "REACTION_CAPTURE_AFTER_CUTOFF" => "조회 시점 뒤에 수집된 반응",
        "REACTION_CAPTURE_BEFORE_RELEASE" => "반응 수집 시각이 발표보다 이름",
        "BASELINE_UNVERIFIED" => "발표 전 기준봉 가격·시각 근거 부족",
        "BASELINE_OUTSIDE_PRE_RELEASE_WINDOW" => "기준봉이 발표 전 허용 구간 밖에 있음",
        "MEASUREMENT_UNIT_OR_SOURCE_MISMATCH" => "측정 단위·원천·부호 계약 불일치",
        "SOURCE_RECEIPT_MISSING" => "원천 수신 해시 근거 부족",
        "WINDOW_VALUE_UNAVAILABLE" => "해당 관측 창 값 없음",
        "WINDOW_CLOCK_UNVERIFIED" => "관측 창 봉의 종료 시각 근거 부족",
        "ENDPOINT_OUTSIDE_DECLARED_WINDOW" => "관측 봉이 표시된 시간 창을 덮지 않음",
        "WINDOW_NOT_YET_AVAILABLE" => "수집·조회 시점에 관측 창이 아직 완료되지 않음",
        "ENDPOINT_PRICE_UNVERIFIED" => "관측 창의 종료 가격 근거 부족",
        "MEASUREMENT_ARITHMETIC_MISMATCH" => "보존 가격으로 계산한 변화율과 보고값 불일치",
        "HEADLINE_TIMELINE_MISMATCH" => "대표 반응값과 +30분 값 불일치",
        _ => "",
    }
}

fn hex64(value: Option<&Value>) -> bool {
    value.and_then(Value::as_str).is_some_and(|text| {
        text.len() == 64
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn seconds(micros: i64) -> f64 {
    micros as f64 / 1e6
}

/// `validate_macro_reactions(event, reactions, as_of=as_of)` → (eligible, validation).
fn validate_reactions(
    event: &Map<String, Value>,
    reactions: &Map<String, Value>,
    as_of: Option<&str>,
) -> (Map<String, Value>, Value) {
    let released = aware_instant(event.get("released_at_utc"));
    let captured = aware_instant(event.get("reaction_captured_at_utc"));
    let cutoff = match as_of {
        Some(as_of) => aware_instant(Some(&json!(as_of))),
        None => captured,
    };
    let policy = event.get("reaction_policy_version");
    let legacy = policy.and_then(Value::as_str) == Some("macro-reaction.v1");
    let supported =
        legacy || policy.and_then(Value::as_str) == Some("macro-reaction.v2.measurement_receipt");
    let empty = Map::new();
    let timeline = event
        .get("reaction_timeline")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let provenance = event
        .get("reaction_baselines")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let mut eligible = Map::new();
    let mut axes: Vec<Value> = Vec::new();
    for spec in &AXES {
        if !reactions.contains_key(spec.axis) && !timeline.contains_key(spec.axis) {
            continue;
        }
        let points = timeline
            .get(spec.axis)
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let receipt = provenance
            .get(spec.axis)
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let baseline = number(receipt.get("baseline_close"));
        let baseline_end = number(receipt.get("baseline_bar_end_epoch"));
        let baseline_outside = {
            let released = seconds(released.unwrap_or_default());
            let end = baseline_end.unwrap_or_default();
            !(released - 2700.0 <= end && end <= released)
        };
        let measurement = receipt.get("measurement");
        let issue: Option<&str> = if !supported {
            Some("MEASUREMENT_POLICY_UNVERIFIED")
        } else if released.is_none() || captured.is_none() || cutoff.is_none() {
            Some("OBSERVATION_CLOCK_UNVERIFIED")
        } else if captured > cutoff {
            Some("REACTION_CAPTURE_AFTER_CUTOFF")
        } else if captured < released {
            Some("REACTION_CAPTURE_BEFORE_RELEASE")
        } else if baseline.is_none_or(|b| b <= 0.0) || baseline_end.is_none_or(|e| e.fract() != 0.0)
        {
            Some("BASELINE_UNVERIFIED")
        } else if baseline_outside {
            Some("BASELINE_OUTSIDE_PRE_RELEASE_WINDOW")
        } else if !legacy
            && (!measurement.is_some_and(|m| py_eq(m, &spec.to_dict()))
                || ["sign_multiplier", "bar_interval_seconds"]
                    .iter()
                    .any(|key| !is_int(measurement.and_then(|m| m.get(*key)))))
        {
            Some("MEASUREMENT_UNIT_OR_SOURCE_MISMATCH")
        } else if !legacy && !hex64(receipt.get("raw_sha256")) {
            Some("SOURCE_RECEIPT_MISSING")
        } else {
            None
        };
        let ends = receipt
            .get("point_bar_end_epochs")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let closes = receipt
            .get("point_closes")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let mut windows: Vec<Map<String, Value>> = Vec::new();
        for minutes in [5_i64, 30] {
            let key = minutes.to_string();
            let value = number(points.get(&key));
            let endpoint = number(ends.get(&key));
            let mut why = issue;
            if why.is_none() && value.is_none() {
                why = Some("WINDOW_VALUE_UNAVAILABLE");
            }
            if why.is_none() && endpoint.is_none_or(|e| e.fract() != 0.0) {
                why = Some("WINDOW_CLOCK_UNVERIFIED");
            }
            if why.is_none() {
                let horizon = seconds(released.unwrap_or_default()) + (minutes * 60) as f64;
                let endpoint = endpoint.unwrap_or_default();
                if !(horizon - 300.0 < endpoint && endpoint <= horizon) {
                    why = Some("ENDPOINT_OUTSIDE_DECLARED_WINDOW");
                } else if horizon > seconds(captured.unwrap_or_default())
                    || horizon > seconds(cutoff.unwrap_or_default())
                {
                    why = Some("WINDOW_NOT_YET_AVAILABLE");
                }
            }
            let close = number(closes.get(&key));
            if why.is_none() && !legacy {
                match close {
                    Some(close) if close > 0.0 => {
                        let expected = py_round((close / baseline.unwrap_or(1.0) - 1.0) * 100.0, 4)
                            * spec.sign as f64;
                        if !isclose_abs(value.unwrap_or_default(), expected, 1e-8) {
                            why = Some("MEASUREMENT_ARITHMETIC_MISMATCH");
                        }
                    }
                    _ => why = Some("ENDPOINT_PRICE_UNVERIFIED"),
                }
            }
            let status = match (why, legacy) {
                (None, true) => "RECORDED_LEGACY",
                (None, false) => "VERIFIED_RECEIPT",
                _ => "UNVERIFIED",
            };
            let mut window = Map::new();
            window.insert("minutes".into(), json!(minutes));
            window.insert(
                "value".into(),
                if why.is_none() {
                    float_value(value)
                } else {
                    Value::Null
                },
            );
            window.insert("raw_value".into(), reported_scalar(points.get(&key)));
            window.insert("bar_end_epoch".into(), reported_scalar(ends.get(&key)));
            window.insert("status".into(), json!(status));
            window.insert("reason".into(), json!(why));
            window.insert(
                "reason_label".into(),
                why.map_or(Value::Null, |code| json!(reason_label(code))),
            );
            window.insert("endpoint_close".into(), reported_scalar(closes.get(&key)));
            windows.push(window);
        }
        let headline_value = number(reactions.get(spec.axis));
        if let Some(headline) = windows.last_mut() {
            let window_value = headline.get("value").and_then(Value::as_f64);
            if let Some(window_value) = window_value {
                if headline_value == Some(window_value) {
                    eligible.insert(spec.axis.to_string(), float_value(headline_value));
                } else {
                    headline.insert("status".into(), json!("UNVERIFIED"));
                    headline.insert("reason".into(), json!("HEADLINE_TIMELINE_MISMATCH"));
                    headline.insert(
                        "reason_label".into(),
                        json!(reason_label("HEADLINE_TIMELINE_MISMATCH")),
                    );
                    headline.insert("value".into(), Value::Null);
                }
            }
        }
        let mut axis_out = json!({
            "axis": spec.axis,
            "measurement": if supported { spec.to_dict() } else { Value::Null },
            "baseline_close": reported_scalar(receipt.get("baseline_close")),
            "baseline_bar_end_epoch": reported_scalar(receipt.get("baseline_bar_end_epoch")),
            "raw_sha256": get(receipt, "raw_sha256"),
            "windows": windows,
        });
        if let Some(note) = retired_venue_note(spec.venue) {
            axis_out["source_note"] = json!(note);
        }
        axes.push(axis_out);
    }
    let names: BTreeSet<&str> = AXES.iter().map(|spec| spec.axis).collect();
    let present: BTreeSet<&str> = axes
        .iter()
        .filter_map(|axis| axis["axis"].as_str())
        .collect();
    let missing: Vec<&str> = names.difference(&present).copied().collect();
    let all_windows = || {
        axes.iter()
            .flat_map(|axis| axis["windows"].as_array().cloned().unwrap_or_default())
    };
    let observed_windows = all_windows().any(|window| window["reason"].is_null());
    let complete = !axes.is_empty()
        && missing.is_empty()
        && eligible.len() == axes.len()
        && all_windows().all(|window| window["reason"].is_null());
    let status = if complete && legacy {
        "RECORDED_LEGACY"
    } else if complete {
        "VERIFIED_RECEIPT"
    } else if !eligible.is_empty() || observed_windows {
        "PARTIAL"
    } else if !axes.is_empty() || !reactions.is_empty() || !timeline.is_empty() {
        "UNVERIFIED"
    } else {
        "UNOBSERVED"
    };
    let status_label = match status {
        "RECORDED_LEGACY" => "구 판본의 기록된 시각 근거",
        "VERIFIED_RECEIPT" => "보존된 측정 영수증 대조 완료",
        "PARTIAL" => "일부 측정 근거만 충족",
        "UNVERIFIED" => "측정 근거 확인 불가",
        _ => "반응 관측 없음",
    };
    let unsupported: BTreeSet<&str> = reactions
        .keys()
        .chain(timeline.keys())
        .map(String::as_str)
        .filter(|key| !names.contains(key))
        .collect();
    let validation = json!({
        "schema": "macro_reaction_validation.v1", "scope": "RECORDED_RECEIPT",
        "as_of": as_of, "producer_policy_version": policy.cloned().unwrap_or(Value::Null),
        "reaction_captured_at_utc": get(event, "reaction_captured_at_utc"),
        "status": status, "status_label": status_label,
        "verification_limit": "원천 응답 원문의 독립 재검증·사건 인과관계 입증은 포함하지 않음",
        "axes": axes,
        "missing_axes": missing,
        "unsupported_axes": unsupported,
    });
    (eligible, validation)
}

/// `interpret_macro_release(event, reactions, as_of=as_of)`.
fn interpret(
    event: &Map<String, Value>,
    reactions: &Map<String, Value>,
    as_of: Option<&str>,
) -> Map<String, Value> {
    let kind = match event.get("kind") {
        Some(value) if truthy(value) => py_str(value),
        _ => "UNKNOWN".to_string(),
    }
    .to_uppercase();
    let label = policy_label(&kind);
    let actual = number(event.get("actual"));
    let (consensus, consensus_reason) = usable_consensus(event);
    let (nowcast, nowcast_reason) = usable_nowcast(event, as_of);
    let previous_initial = number(event.get("previous_initial"));
    let previous_revised = number(event.get("previous_revised"));
    let surprise = match (actual, consensus) {
        (Some(actual), Some(consensus)) => Some(py_round(actual - consensus, 10)),
        _ => None,
    };
    let revision = match (previous_initial, previous_revised) {
        (Some(initial), Some(revised)) => Some(py_round(revised - initial, 10)),
        _ => None,
    };
    let (eligible, validation) = validate_reactions(event, reactions, as_of);
    let validation_status = validation["status"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let mut confirmation = reaction_confirmation(&eligible);
    if eligible.is_empty() && validation_status != "UNOBSERVED" {
        confirmation = if validation_status == "PARTIAL" {
            "PARTIAL_REACTION"
        } else {
            "REACTION_UNVERIFIED"
        };
    }
    let (summary, what_changed) = match (actual, surprise) {
        (None, _) => (
            format!("{label} 실제값이 아직 확인되지 않았습니다."),
            "ACTUAL_UNAVAILABLE",
        ),
        (Some(actual), None) => (
            format!(
                "{label} 실제값 {}; 발표 전 비교 기준이 없어 상대 판단은 보류합니다.",
                format_g(actual)
            ),
            "ACTUAL_WITHOUT_CONSENSUS",
        ),
        (Some(_), Some(surprise)) if surprise < 0.0 => (
            format!(
                "{label}가 설문예상보다 {} 낮았습니다.",
                format_g(surprise.abs())
            ),
            "BELOW_CONSENSUS",
        ),
        (Some(_), Some(surprise)) if surprise > 0.0 => (
            format!("{label}가 설문예상보다 {} 높았습니다.", format_g(surprise)),
            "ABOVE_CONSENSUS",
        ),
        _ => (
            format!("{label}가 설문예상과 같았습니다."),
            "MATCHED_CONSENSUS",
        ),
    };
    let reaction_quality = match event.get("reaction_quality") {
        Some(value) if truthy(value) => value.clone(),
        _ => json!(if !eligible.is_empty() {
            "OBSERVED"
        } else if validation_status == "PARTIAL" {
            "PARTIAL"
        } else if validation_status == "UNVERIFIED" {
            "UNVERIFIED"
        } else {
            "UNOBSERVED"
        }),
    };
    let components = match event.get("components") {
        Some(Value::Object(map)) => Value::Object(map.clone()),
        _ => json!({}),
    };
    let raw_transmission: Map<String, Value> = reactions
        .iter()
        .map(|(key, value)| (key.clone(), reported_scalar(Some(value))))
        .collect();
    let mut out = Map::new();
    out.insert("schema".into(), json!("macro_release_analysis.v1"));
    out.insert("event_id".into(), get(event, "event_id"));
    out.insert("kind".into(), json!(kind));
    out.insert("what_changed".into(), json!(what_changed));
    out.insert("surprise".into(), float_value(surprise));
    out.insert(
        "consensus_unavailable_reason".into(),
        json!(consensus_reason),
    );
    out.insert("model_nowcast".into(), float_value(nowcast));
    out.insert(
        "model_nowcast_raw".into(),
        reported_scalar(event.get("model_nowcast")),
    );
    out.insert(
        "model_nowcast_unavailable_reason".into(),
        json!(nowcast_reason),
    );
    out.insert("revision".into(), float_value(revision));
    out.insert("components".into(), components);
    out.insert("transmission".into(), Value::Object(eligible));
    out.insert("raw_transmission".into(), Value::Object(raw_transmission));
    out.insert("reaction_validation".into(), validation);
    out.insert("confirmation".into(), json!(confirmation));
    out.insert("summary".into(), json!(summary));
    out.insert(
        "counter_case".into(),
        json!("금리 방향 대리·달러와 위험자산의 가격 동행을 대조한 결과이며 발표의 인과관계나 기업 수혜를 입증하지 않습니다."),
    );
    out.insert("invalidates_at".into(), get(event, "next_revision_at_utc"));
    out.insert("reaction_quality".into(), reaction_quality);
    out.insert(
        "policy_version".into(),
        json!(INTERPRETATION_POLICY_VERSION),
    );
    out.insert("economic_reading".into(), economic_reading(event, as_of));
    out
}

// ── macro_economic_reading / macro_labor_context ─────────────────────────────────────────

/// The BLS actuals' source and basis (`BLS_PUBLIC_DATA_API`, the current official series).
const BLS_ACTUAL: (&str, &str) = ("BLS_PUBLIC_DATA_API", "CURRENT_OFFICIAL_SERIES");
/// The Census actuals' source and basis (FIX-1021 C3: the Economic Briefing Room feed's release
/// headline — the advance figure as released, not a current revised series).
const CENSUS_ACTUAL: (&str, &str) = ("CENSUS_ECONOMIC_BRIEFING_ROOM", "RELEASE_HEADLINE");

/// The source and basis an actual of `kind` must state ([`actual_definition`]).
fn actual_source(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "RETAIL_SALES" | "DURABLE_GOODS" | "HOUSING_STARTS" => CENSUS_ACTUAL,
        _ => BLS_ACTUAL,
    }
}

/// `BLS_ACTUAL_DEFINITIONS[kind]` → (series_id, calculation, unit, dimension, label, url), and the
/// Census release headlines (series id = the feed's indicator guid). Housing starts is the
/// headline's month-over-month % change, not the annual-rate level.
fn actual_definition(kind: &str) -> Option<[&'static str; 6]> {
    Some(match kind {
        "RETAIL_SALES" => [
            "retail_sales",
            "MOM_PERCENT",
            "%",
            "CONSUMER_SPENDING",
            "소매판매 전월 대비 변화율(발표 속보치)",
            "https://www.census.gov/retail/index.html",
        ],
        "DURABLE_GOODS" => [
            "durable_goods",
            "MOM_PERCENT",
            "%",
            "BUSINESS_ORDERS",
            "내구재 신규 주문 전월 대비 변화율(발표 속보치)",
            "https://www.census.gov/manufacturing/m3/index.html",
        ],
        "HOUSING_STARTS" => [
            "housing_starts",
            "MOM_PERCENT",
            "%",
            "HOUSING_ACTIVITY",
            "주택 착공 전월 대비 변화율(발표 속보치 — 연율 착공 수준이 아님)",
            "https://www.census.gov/construction/nrc/index.html",
        ],
        "CPI" => [
            "CUSR0000SA0",
            "MOM_PERCENT",
            "%",
            "CONSUMER_PRICES",
            "소비자물가 월간 변화율",
            "https://www.bls.gov/opub/hom/cpi/concepts.htm",
        ],
        "CORE_CPI" => [
            "CUSR0000SA0L1E",
            "MOM_PERCENT",
            "%",
            "CONSUMER_PRICES",
            "식품·에너지 제외 소비자물가 월간 변화율",
            "https://www.bls.gov/opub/hom/cpi/concepts.htm",
        ],
        "PPI" => [
            "WPSFD4",
            "MOM_PERCENT",
            "%",
            "PRODUCER_PRICES",
            "최종수요 생산자물가 월간 변화율",
            "https://www.bls.gov/ppi/overview.htm",
        ],
        "NFP" => [
            "CES0000000001",
            "MOM_CHANGE",
            "천명",
            "PAYROLL_EMPLOYMENT",
            "비농업 급여 일자리 월간 증감",
            "https://www.bls.gov/news.release/empsit.tn.htm",
        ],
        _ => return None,
    })
}

/// `BLS_LABOR_DEFINITIONS` in dict order → (metric, series_id, unit, change_unit,
/// change_calculation, survey, label, url).
const LABOR_DEFINITIONS: [[&str; 8]; 4] = [
    [
        "UNEMPLOYMENT_RATE",
        "LNS14000000",
        "%",
        "%p",
        "DIFFERENCE",
        "CPS",
        "실업률",
        "https://www.bls.gov/news.release/empsit.tn.htm",
    ],
    [
        "PARTICIPATION_RATE",
        "LNS11300000",
        "%",
        "%p",
        "DIFFERENCE",
        "CPS",
        "경제활동참가율",
        "https://www.bls.gov/news.release/empsit.tn.htm",
    ],
    [
        "HOURLY_EARNINGS",
        "CES0500000003",
        "USD/시간",
        "%",
        "MOM_PERCENT",
        "CES",
        "민간 전체 근로자 평균 시간당 보수",
        "https://fred.stlouisfed.org/series/CES0500000003",
    ],
    [
        "WEEKLY_HOURS",
        "CES0500000002",
        "시간",
        "시간",
        "DIFFERENCE",
        "CES",
        "민간 전체 근로자 평균 주당 노동시간",
        "https://fred.stlouisfed.org/series/AWHAETP",
    ],
];

/// `_receipt_view(value)`: every non-finite float replaced (JSON has none) — the value.
fn receipt_view(value: Option<&Value>) -> Value {
    reported_scalar(value)
}

fn month_period(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 7
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && matches!(
            (bytes[5], bytes[6]),
            (b'0', b'1'..=b'9') | (b'1', b'0'..=b'2')
        )
}

/// `build_economic_reading(event, as_of=as_of)`.
fn economic_reading(event: &Map<String, Value>, as_of: Option<&str>) -> Value {
    let kind = str_or_empty(event.get("kind"));
    let kind = if kind.is_empty() {
        "UNKNOWN".to_string()
    } else {
        kind.to_uppercase()
    };
    let definition = actual_definition(&kind);
    let receipt = event.get("actual_receipt").and_then(Value::as_object);
    let mut root = Map::new();
    root.insert("schema".into(), json!("macro_economic_reading.v1"));
    root.insert("rule_version".into(), json!(ECONOMIC_RULE_VERSION));
    root.insert("authority".into(), json!("EXPLANATION_ONLY"));
    root.insert("trade_weight".into(), json!(0));
    root.insert("event_id".into(), get(event, "event_id"));
    root.insert("pit_cutoff".into(), json!(as_of));
    root.insert("status".into(), json!("NOT_READY"));
    root.insert("reason".into(), Value::Null);
    root.insert(
        "definition".into(),
        definition.map_or(Value::Null, |d| {
            json!({"series_id": d[0], "calculation": d[1], "unit": d[2], "dimension": d[3],
                   "label": d[4], "definition_url": d[5]})
        }),
    );
    root.insert("observation".into(), Value::Null);
    root.insert(
        "source_receipt".into(),
        receipt.map_or(Value::Null, |r| {
            receipt_view(Some(&Value::Object(r.clone())))
        }),
    );
    root.insert("hypotheses".into(), json!([]));
    root.insert(
        "other_factors".into(),
        json!({"growth": "UNKNOWN", "inflation": "UNKNOWN", "employment": "UNKNOWN"}),
    );
    root.insert(
        "company_link_status".into(),
        json!("NOT_EVALUATED_EXPOSURES_REQUIRED"),
    );
    root.insert(
        "limits".into(),
        json!([
            "단일 지표로 경제 국면·정책금리 경로를 확정하지 않습니다.",
            "현재 공식 시계열의 수집 시점 값이며 최초 발표값·독립 원문 재검증은 아닙니다.",
            "기업별 수요·통화·차입·헤지·현금흐름·가격·수급·유동성·전략 자격 대조가 남아 있습니다."
        ]),
    );
    let unavailable = |mut root: Map<String, Value>, reason: &str| {
        root.insert("reason".into(), json!(reason));
        Value::Object(root)
    };
    let Some(definition) = definition else {
        return unavailable(
            root,
            "이 지표의 경제적 정의·단위 생산 계약이 아직 연결되지 않았습니다",
        );
    };
    let Some(receipt) = receipt
        .filter(|r| r.get("schema").and_then(Value::as_str) == Some("macro_actual_receipt.v1"))
    else {
        return unavailable(
            root,
            "현재 실제값과 함께 수집된 원천 판본·시각 근거가 없습니다",
        );
    };
    if receipt.get("hash_basis").and_then(Value::as_str) != Some("STORED_CAPTURE_RECEIPT")
        || !hex64(receipt.get("raw_sha256"))
    {
        return unavailable(root, "실제값의 수집 영수증 지문을 확인할 수 없습니다");
    }
    let values_match = receipt
        .get("values")
        .and_then(Value::as_object)
        .is_some_and(|values| {
            ACTUAL_RECEIPT_FIELDS.iter().all(|key| {
                py_eq(
                    values.get(*key).unwrap_or(&Value::Null),
                    event.get(*key).unwrap_or(&Value::Null),
                )
            })
        });
    if !values_match {
        return unavailable(
            root,
            "현재 실제값·기간·단위·원천 정의가 같은 수집 판본으로 묶이지 않았습니다",
        );
    }
    let text_is =
        |key: &str, expected: &str| event.get(key).and_then(Value::as_str) == Some(expected);
    let country = event.get("country").and_then(Value::as_str);
    let (source, basis) = actual_source(&kind);
    if !text_is("actual_source", source)
        || !text_is("actual_basis", basis)
        || !text_is("actual_series_id", definition[0])
        || !text_is("actual_calculation", definition[1])
        || !text_is("unit", definition[2])
        || !matches!(country, Some("US" | "USD"))
    {
        return unavailable(
            root,
            "공식 시계열·계산법·국가·단위 정의가 지원 계약과 다릅니다",
        );
    }
    let cutoff = as_of.and_then(|as_of| aware_instant(Some(&json!(as_of))));
    let captured = aware_instant(receipt.get("captured_at_utc"));
    let released = aware_instant(event.get("released_at_utc"));
    let ordered = matches!((cutoff, captured, released), (Some(cutoff), Some(captured), Some(released)) if released <= captured && captured <= cutoff);
    if !ordered {
        return unavailable(
            root,
            "발표·실제값 수집·판단 기준시점 순서를 확인할 수 없습니다",
        );
    }
    let released = released.unwrap_or_default();
    let period = event
        .get("data_period")
        .and_then(Value::as_str)
        .filter(|p| month_period(p));
    let Some(period) =
        period.filter(|p| aware_instant(Some(&json!(format!("{p}-01T00:00:00Z")))).is_some())
    else {
        return unavailable(root, "월간 대상 기간을 확인할 수 없습니다");
    };
    let released_month = chrono::DateTime::<chrono::Utc>::from_timestamp_micros(released)
        .map(|moment| moment.format("%Y-%m").to_string())
        .unwrap_or_default();
    if period >= released_month.as_str() {
        return unavailable(
            root,
            "대상 월이 발표 월 이전 완료 기간이라는 근거가 없습니다",
        );
    }
    let Some(actual) = number(event.get("actual")) else {
        return unavailable(root, "유효한 실제값이 없습니다");
    };
    let year: i32 = period[..4].parse().unwrap_or(0);
    let month: u32 = period[5..].parse().unwrap_or(1);
    let previous_period = if month == 1 {
        format!("{:04}-12", year - 1)
    } else {
        format!("{year:04}-{:02}", month - 1)
    };
    let previous = number(event.get("actual_previous_current_series"));
    let change = previous.map(|previous| actual - previous);
    let prior_valid = event.get("actual_previous_period").and_then(Value::as_str)
        == Some(previous_period.as_str())
        && change.is_some_and(f64::is_finite);
    let change = if prior_valid { change } else { None };
    let previous = if prior_valid { previous } else { None };
    let pace = match change {
        Some(c) if c < 0.0 => "LOWER",
        Some(c) if c > 0.0 => "HIGHER",
        Some(_) => "UNCHANGED",
        None => "UNKNOWN",
    };
    let activity = matches!(
        definition[3],
        "CONSUMER_SPENDING" | "BUSINESS_ORDERS" | "HOUSING_ACTIVITY"
    );
    let (state, mut text, hypotheses) = if activity {
        let state = if actual > 0.0 {
            "ACTIVITY_INCREASED"
        } else if actual < 0.0 {
            "ACTIVITY_DECREASED"
        } else {
            "ACTIVITY_UNCHANGED"
        };
        let what = policy_label(&kind);
        let text = if actual > 0.0 {
            format!("{what} — 전월보다 늘었습니다")
        } else if actual < 0.0 {
            format!("{what} — 전월보다 줄었습니다")
        } else {
            format!("{what} — 전월 대비 변화 0")
        };
        (
            state,
            text,
            json!([{
                "title": "수요 강도 경로",
                "condition": "같은 방향의 변화가 다른 수요·주문·주택 자료와 다음 달 개정에서도 확인될 때 검토",
                "opposite_case": "속보치는 다음 발표에서 개정되며 한 달의 변화로 수요 추세를 확정하지 않습니다",
                "market_checks": ["금리 방향 대리·달러·위험자산 반응을 별도 확인", "동시 발표·다음 거래일 반응 대조"],
                "company_checks": ["기업별 매출 노출(소비·설비 주문·주택)", "최근 실적·이익 추정·재고", "가격 부담·상대강도·정산 수급·유동성·실제 전략 조건"],
            }]),
        )
    } else if definition[3] == "PAYROLL_EMPLOYMENT" {
        let state = if actual > 0.0 {
            "EMPLOYMENT_INCREASED"
        } else if actual < 0.0 {
            "EMPLOYMENT_DECREASED"
        } else {
            "EMPLOYMENT_UNCHANGED"
        };
        let text = if actual > 0.0 {
            "급여 일자리는 증가했습니다"
        } else if actual < 0.0 {
            "급여 일자리는 감소했습니다"
        } else {
            "급여 일자리 순증감은 0입니다"
        }
        .to_string();
        (
            state,
            text,
            json!([{
                "title": "고용수요 약화·금리 하락 경로",
                "condition": "고용 감소·증가폭 둔화가 실업률·참가율·임금·다른 수요 자료에서도 확인될 때 검토",
                "opposite_case": "참가율·노동공급 변화나 정정으로 다른 결론이 나올 수 있으며 금리 하락만으로 기업 이익 개선을 확정하지 않습니다",
                "market_checks": ["금리 방향 대리와 실제 수익률·신용여건을 구분", "위험자산 반응·동시 발표·다음 거래일 반응 대조"],
                "company_checks": ["고객 수요와 최근 실적·이익 추정", "운전자본·차입 만기·현금흐름", "가격 부담·상대강도·정산 수급·유동성·실제 전략 조건"],
            }]),
        )
    } else {
        let state = if actual > 0.0 {
            "PRICES_INCREASED"
        } else if actual < 0.0 {
            "PRICES_DECREASED"
        } else {
            "PRICES_UNCHANGED"
        };
        let text = if actual > 0.0 {
            "가격은 상승했습니다"
        } else if actual < 0.0 {
            "가격은 하락했습니다"
        } else {
            "월간 가격 변화율은 0입니다"
        }
        .to_string();
        (
            state,
            text,
            json!([{
                "title": "물가 압력 완화·수요 유지 경로",
                "condition": "물가 상승률 둔화가 구성항목에서 확인되고 성장·고용·소비 수요가 유지될 때 검토",
                "opposite_case": "수요 악화가 물가를 낮추는 경우에는 기업 이익 감소가 할인율·조달비용 효과를 상쇄할 수 있습니다",
                "market_checks": ["정책 기대·명목/실질금리·달러 반응을 별도 확인", "관측 창 완료·교란·이론과 실제 반응의 불일치 대조"],
                "company_checks": ["기업별 수요·가격전가·수입 원가·통화/헤지 노출", "현금흐름·변동금리 부채·조달비용", "최근 실적·가격 부담·상대강도·정산 수급·유동성·실제 전략 조건"],
            }]),
        )
    };
    if definition[3] == "PAYROLL_EMPLOYMENT" {
        if actual > 0.0 && pace == "LOWER" {
            text.push_str("; 증가폭은 직전 달보다 작지만 일자리 감소를 뜻하지 않습니다");
        } else if actual < 0.0 && pace == "HIGHER" {
            text.push_str("; 감소폭이 줄어도 증가로 바뀐 것은 아닙니다");
        }
    } else if activity {
        if actual > 0.0 && pace == "LOWER" {
            text.push_str("; 증가율이 직전 달보다 낮아도 감소를 뜻하지 않습니다");
        }
    } else if actual > 0.0 && pace == "LOWER" {
        text.push_str("; 상승률이 낮아져도 가격 하락을 뜻하지 않습니다");
    }
    if basis == CENSUS_ACTUAL.1 {
        root.insert(
            "limits".into(),
            json!([
                "단일 지표로 경제 국면·정책금리 경로를 확정하지 않습니다.",
                "발표 시점의 머리 숫자(속보치)이며 다음 발표에서 개정될 수 있습니다.",
                "기업별 수요·통화·차입·헤지·현금흐름·가격·수급·유동성·전략 자격 대조가 남아 있습니다."
            ]),
        );
    }
    root.insert("status".into(), json!("OBSERVED_FACTOR"));
    root.insert(
        "observation".into(),
        json!({
            "value": actual, "unit": definition[2], "data_period": period, "state": state,
            "text": text, "previous_current_series": previous,
            "previous_period": if prior_valid { json!(previous_period) } else { Value::Null },
            "change_from_previous": change, "pace": pace,
            "previous_unavailable_reason": if prior_valid {
                Value::Null
            } else {
                json!("같은 수집 판본의 직전 달 계산 근거 없음 — 기존 설문 previous로 대체하지 않음")
            },
        }),
    );
    root.insert("hypotheses".into(), hypotheses);
    if kind == "NFP" {
        root.insert(
            "labor_context".into(),
            labor_context(receipt, period, &previous_period, actual),
        );
    }
    Value::Object(root)
}

fn valid_level(metric: &str, value: Option<f64>) -> bool {
    match value {
        None => false,
        Some(v) if v < 0.0 => false,
        Some(v) if matches!(metric, "UNEMPLOYMENT_RATE" | "PARTICIPATION_RATE") => v <= 100.0,
        Some(_) => true,
    }
}

/// `build_labor_context(receipt, period=..., previous_period=..., payroll_change=...)`.
fn labor_context(
    receipt: &Map<String, Value>,
    period: &str,
    previous_period: &str,
    payroll_change: f64,
) -> Value {
    let raw = receipt.get("labor_components").and_then(Value::as_object);
    let text_is = |key: &str, expected: &str| {
        raw.and_then(|raw| raw.get(key)).and_then(Value::as_str) == Some(expected)
    };
    let basis_valid = raw.is_some()
        && text_is("schema", "macro_labor_inputs.v1")
        && text_is("data_period", period)
        && text_is("source", "BLS_PUBLIC_DATA_API")
        && text_is("basis", "CURRENT_OFFICIAL_SERIES")
        && text_is("seasonal_adjustment", "SA");
    let rows: &[Value] = raw
        .and_then(|raw| raw.get("components"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice);
    let mut components: Vec<Value> = Vec::new();
    let mut directions: BTreeMap<&str, String> = BTreeMap::new();
    for definition in &LABOR_DEFINITIONS {
        let [
            metric,
            series_id,
            unit,
            change_unit,
            calculation,
            survey,
            label,
            url,
        ] = *definition;
        let mut row = json!({
            "metric": metric,
            "definition": {"series_id": series_id, "unit": unit, "change_unit": change_unit,
                           "change_calculation": calculation, "survey": survey, "label": label,
                           "definition_url": url},
            "status": "NOT_READY", "reason": null, "observation": null,
        });
        let matches: Vec<&Map<String, Value>> = rows
            .iter()
            .filter_map(Value::as_object)
            .filter(|item| item.get("metric").and_then(Value::as_str) == Some(metric))
            .collect();
        let mut reason: Option<&str> = None;
        let mut direction = "UNKNOWN".to_string();
        if !basis_valid {
            reason = Some("같은 실제값 수집 판본의 공식 고용 구성 입력이 없습니다");
        } else if matches.len() != 1 {
            reason = Some("공식 고용 구성 입력이 없거나 중복되어 단일 원천을 확정할 수 없습니다");
        } else {
            let item = matches[0];
            let current = item.get("current").and_then(Value::as_object);
            let previous = item.get("previous").and_then(Value::as_object);
            let item_is =
                |key: &str, expected: &str| item.get(key).and_then(Value::as_str) == Some(expected);
            if !item_is("series_id", series_id)
                || !item_is("unit", unit)
                || !item_is("survey", survey)
                || current.is_none_or(|c| c.get("period").and_then(Value::as_str) != Some(period))
            {
                reason = Some("고용 구성 입력의 시계열·단위·조사·대상 월이 공식 정의와 다릅니다");
            } else {
                let value = number(current.and_then(|c| c.get("value")));
                if !valid_level(metric, value) {
                    reason = Some("대상 월의 유효한 고용 구성 관측값이 없습니다");
                } else {
                    let value = value.unwrap_or_default();
                    let prior = previous.and_then(|p| number(p.get("value")));
                    let valid_prior = previous.is_some_and(|p| {
                        p.get("period").and_then(Value::as_str) == Some(previous_period)
                    }) && valid_level(metric, prior);
                    let prior = if valid_prior { prior } else { None };
                    let mut change = None;
                    let mut prior_reason = if prior.is_none() {
                        Some("같은 수집 판본의 직전 월 관측값·기간이 없습니다")
                    } else {
                        None
                    };
                    if let Some(prior) = prior {
                        if calculation == "MOM_PERCENT" {
                            change = (prior > 0.0).then(|| (value / prior - 1.0) * 100.0);
                            if change.is_none() {
                                prior_reason =
                                    Some("직전 월 보수가 0이어서 월간 변화율을 계산할 수 없습니다");
                            }
                        } else {
                            change = Some(value - prior);
                        }
                        if let Some(c) = change {
                            change = c.is_finite().then(|| py_round(c, 10));
                            if change.is_none() {
                                prior_reason = Some("월간 변화 계산이 유한 범위를 벗어났습니다");
                            }
                        }
                    }
                    direction = match change {
                        None => "UNKNOWN",
                        Some(c) if c > 0.0 => "UP",
                        Some(c) if c < 0.0 => "DOWN",
                        Some(_) => "UNCHANGED",
                    }
                    .to_string();
                    row["status"] = json!("OBSERVED_LEVEL");
                    row["observation"] = json!({
                        "value": value, "unit": unit, "data_period": period,
                        "previous_value": prior,
                        "previous_period": if prior.is_some() { json!(previous_period) } else { Value::Null },
                        "change": change, "change_unit": change_unit,
                        "change_calculation": calculation,
                        "direction": direction, "change_unavailable_reason": prior_reason,
                    });
                }
            }
        }
        if let Some(reason) = reason {
            row["reason"] = json!(reason);
        }
        directions.insert(metric, direction);
        components.push(row);
    }
    let observed = components
        .iter()
        .filter(|row| row["status"] == "OBSERVED_LEVEL")
        .count();
    let dir = |metric: &str| directions.get(metric).map_or("UNKNOWN", String::as_str);
    let mut notes = Vec::new();
    let (unemployment, participation) = (dir("UNEMPLOYMENT_RATE"), dir("PARTICIPATION_RATE"));
    if unemployment == "DOWN" && participation == "DOWN" {
        notes.push(json!({"code": "UNEMPLOYMENT_DOWN_PARTICIPATION_DOWN",
            "text": "실업률과 참가율이 함께 하락했습니다. 노동공급·분모 변화를 구분하기 전 고용수요 개선을 확정하지 않습니다."}));
    }
    if payroll_change > 0.0 && unemployment == "UP" {
        notes.push(json!({"code": "PAYROLL_UP_UNEMPLOYMENT_UP",
            "text": "급여 일자리는 증가했지만 가구조사 실업률도 상승했습니다. 두 조사의 모집단 차이·노동공급 변화를 대조해야 합니다."}));
    }
    if payroll_change < 0.0 && unemployment == "UP" {
        notes.push(json!({"code": "PAYROLL_DOWN_UNEMPLOYMENT_UP",
            "text": "급여 일자리 감소와 실업률 상승이 함께 관측됐습니다. 참가율·정정·다른 수요 자료를 확인하기 전 경기 국면이나 원인을 확정하지 않습니다."}));
    }
    if dir("HOURLY_EARNINGS") == "UP" && dir("WEEKLY_HOURS") == "DOWN" {
        notes.push(json!({"code": "AVERAGE_EARNINGS_UP_HOURS_DOWN",
            "text": "평균 시간당 보수 상승과 평균 주당 노동시간 감소가 함께 관측됐습니다. 구성 변화·물가·총 노동소득을 확인하기 전 구매력 개선을 확정하지 않습니다."}));
    }
    let total = components.len();
    json!({
        "schema": "macro_labor_context.v1", "rule_version": LABOR_RULE_VERSION,
        "authority": "EXPLANATION_ONLY", "trade_weight": 0,
        "status": if observed == total { "COMPLETE_LEVELS" } else if observed > 0 { "PARTIAL" } else { "NOT_READY" },
        "data_period": period, "captured_at_utc": get(receipt, "captured_at_utc"),
        "raw_sha256": get(receipt, "raw_sha256"), "hash_basis": "STORED_CAPTURE_RECEIPT",
        "coverage": {"observed_levels": observed, "required_levels": total},
        "components": components, "observation_notes": notes,
        "limits": [
            "급여 일자리는 사업체조사(CES), 실업률·참가율은 가구조사(CPS)이며 모집단·정의가 다릅니다.",
            "실업률 하락은 참가율·노동공급 변화와 함께 확인해야 하며 고용수요 개선을 단독 확정하지 않습니다.",
            "평균 시간당 보수는 명목 평균이며 근로자·산업 구성 변화의 영향이 있습니다. 개인 임금·실질 구매력 개선은 별도 확인해야 합니다.",
            "주당 노동시간 평균은 산업 구성·유급 시간 등의 영향을 받습니다. 지표의 동행만으로 원인·통화정책·기업 순효과를 확정하지 않습니다.",
            "현재 공식 시계열의 같은 수집 판본이며 최초 발표값·정정 전 값·독립 원문 재검증은 아닙니다."
        ],
        "regime_status": "NOT_DETERMINED", "company_effect_status": "NOT_EVALUATED",
    })
}

// ── prediction markets ───────────────────────────────────────────────────────────────────

fn clip(value: Option<&Value>, limit: usize) -> String {
    str_or_empty(value).chars().take(limit).collect()
}

fn clip_or_none(value: Option<&Value>, limit: usize) -> Value {
    let text = clip(value, limit);
    if text.is_empty() {
        Value::Null
    } else {
        json!(text)
    }
}

fn non_negative_int(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Number(n)) => n.is_u64() || n.as_i64().is_some_and(|v| v >= 0),
        _ => false,
    }
}

/// `re.fullmatch(r"https://polygonscan\.com/tx/0x[0-9a-fA-F]{64}#eventlog", text)`.
fn polygonscan_event(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("https://polygonscan.com/tx/0x") else {
        return false;
    };
    let Some(hash) = rest.strip_suffix("#eventlog") else {
        return false;
    };
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `readers._project_prediction_markets(value)`.
fn prediction_markets(value: Option<&Value>) -> Value {
    let Some(rows) = value.and_then(Value::as_array) else {
        return json!([]);
    };
    let mut projected = Vec::new();
    for raw in rows.iter().take(12) {
        let Some(raw) = raw.as_object() else { continue };
        let probability = finite(raw.get("probability"));
        let text_is =
            |key: &str, expected: &str| raw.get(key).and_then(Value::as_str) == Some(expected);
        if !probability.is_some_and(|p| (0.0..=1.0).contains(&p))
            || !text_is("provider", "POLYMARKET")
            || !text_is("provider_route", "POLYGON_ONCHAIN")
            || !text_is("probability_basis", "LAST_CONFIRMED_ONCHAIN_FILL")
            || !text_is("mapping_basis", "EXACT_ONCHAIN_TOKEN_REGISTRY")
            || !text_is("confirmation_basis", "POLYGON_FINALIZED_BLOCK_TAG")
            || !raw.get("chain_id").is_some_and(|c| py_eq(c, &json!(137)))
            || !text_is("decision_use", "CONTEXT_ONLY")
        {
            continue;
        }
        let mut source_url = clip(raw.get("source_url"), 500);
        if !source_url.starts_with("https://polymarket.com/event/") {
            source_url.clear();
        }
        let mut evidence_url = clip(raw.get("evidence_url"), 500);
        if !polygonscan_event(&evidence_url) {
            evidence_url.clear();
        }
        let token_id = clip(raw.get("outcome_token_id"), 78);
        let token_ok = !token_id.is_empty()
            && token_id.chars().all(|c| c.is_ascii_digit())
            && token_id.chars().any(|c| c != '0');
        if !token_ok
            || !non_negative_int(raw.get("block_number"))
            || !non_negative_int(raw.get("log_index"))
        {
            continue;
        }
        let volume = finite(raw.get("volume_usd")).filter(|v| *v >= 0.0);
        let liquidity = finite(raw.get("liquidity_usd")).filter(|v| *v >= 0.0);
        let nonempty = |text: String| {
            if text.is_empty() {
                Value::Null
            } else {
                json!(text)
            }
        };
        projected.push(json!({
            "provider": "POLYMARKET",
            "provider_route": "POLYGON_ONCHAIN",
            "mapping_id": clip_or_none(raw.get("mapping_id"), 160),
            "market_id": null,
            "condition_id": clip_or_none(raw.get("condition_id"), 160),
            "outcome_token_id": token_id,
            "market_slug": clip_or_none(raw.get("market_slug"), 240),
            "question": clip_or_none(raw.get("question"), 500),
            "outcome_label": clip_or_none(raw.get("outcome_label"), 120),
            "probability": probability,
            "probability_basis": "LAST_CONFIRMED_ONCHAIN_FILL",
            "observed_at_utc": clip_or_none(raw.get("observed_at_utc"), 80),
            "provider_updated_at_utc": clip_or_none(raw.get("provider_updated_at_utc"), 80),
            "market_closes_at_utc": clip_or_none(raw.get("market_closes_at_utc"), 80),
            "volume_usd": volume,
            "liquidity_usd": liquidity,
            "source_url": nonempty(source_url),
            "evidence_url": nonempty(evidence_url),
            "mapping_basis": "EXACT_ONCHAIN_TOKEN_REGISTRY",
            "identity_verification": "FINALIZED_TRANSACTION_CONDITION_AND_TOKEN_ID",
            "chain_id": 137,
            "confirmation_basis": "POLYGON_FINALIZED_BLOCK_TAG",
            "exchange": clip_or_none(raw.get("exchange"), 32),
            "exchange_address": clip_or_none(raw.get("exchange_address"), 42),
            "side": clip_or_none(raw.get("side"), 8),
            "block_number": get(raw, "block_number"),
            "block_hash": clip_or_none(raw.get("block_hash"), 66),
            "transaction_hash": clip_or_none(raw.get("transaction_hash"), 66),
            "log_index": get(raw, "log_index"),
            "decision_use": "CONTEXT_ONLY",
        }));
    }
    Value::Array(projected)
}

// ── the section ──────────────────────────────────────────────────────────────────────────

fn country(event: &Map<String, Value>) -> String {
    let text = str_or_empty(event.get("country"));
    if text.is_empty() {
        "US".to_string()
    } else {
        text.to_uppercase()
    }
}

fn broken(name: &str) -> Value {
    json!({
        "schema": "macro_release_analysis.v1", "status": "BROKEN", "as_of": null, "rows": [],
        "error": format!("macro release store unreadable: {name}"), "blank_reason": null,
    })
}

/// The ledger's presence and version: `None` when the database file is absent.
pub fn ledger_version(state_dir: &Path) -> Option<(Option<FileMeta>, Option<FileMeta>)> {
    let path = state_dir.join(STORE_FILENAME);
    let meta = std::fs::metadata(&path).ok()?;
    let wal = std::fs::metadata(state_dir.join(format!("{STORE_FILENAME}-wal")))
        .ok()
        .map(|m| FileMeta::of(&m));
    Some((Some(FileMeta::of(&meta)), wal))
}

/// `readers._read_macro_release_analysis(state_dir, now)` over a read ledger (`None` = absent).
pub fn section(ledger: Option<&Ledger>, now_us: i64) -> Value {
    section_with(ledger, &mut Folds::default(), now_us)
}

/// [`section`] over the ledger's kept fold (`folds`, of that ledger — the projection keeps one per
/// ledger read): the same section, folded again only when the cutoff takes other snapshots.
pub fn section_with(ledger: Option<&Ledger>, folds: &mut Folds, now_us: i64) -> Value {
    let Some(ledger) = ledger else {
        return json!({
            "schema": "macro_release_analysis.v1", "status": "UNAVAILABLE", "as_of": null,
            "rows": [], "error": null, "blank_reason": "공식 macro PIT 스냅샷 없음",
        });
    };
    let snapshots = match ledger {
        Ok(snapshots) => snapshots,
        Err((name, _)) => return broken(name),
    };
    let cutoff = isoformat_utc(now_us).unwrap_or_default();
    let (events, mut excluded): (Vec<Map<String, Value>>, scope::Exclusions) =
        match latest(folds, snapshots, (now_us - 90 * DAY_US, now_us), now_us) {
            Ok((events, excluded)) => (
                events.into_iter().filter(|e| country(e) == "US").collect(),
                excluded,
            ),
            Err((name, _)) => return broken(&name),
        };
    let mut rows: Vec<Map<String, Value>> = Vec::with_capacity(events.len());
    for event in &events {
        let empty = Map::new();
        let reactions = match event.get("reactions") {
            Some(Value::Object(map)) => map,
            _ => &empty,
        };
        let mut row = interpret(event, reactions, Some(&cutoff));
        let received = match event.get("actual_first_captured_at_utc") {
            Some(value) if truthy(value) => value.clone(),
            _ => get(event, "received_at_utc"),
        };
        row.insert("received_at_utc".into(), received);
        for key in [
            "scheduled_at_utc",
            "released_at_utc",
            "actual",
            "unit",
            "data_period",
            "actual_source",
            "actual_series_id",
            "actual_basis",
            "quality",
            "reaction_timeline",
            "reaction_basis",
            "reaction_baselines",
            "reaction_gaps",
            "reaction_windows_min",
            "reaction_captured_at_utc",
        ] {
            row.insert(key.into(), get(event, key));
        }
        row.insert(
            "survey_consensus".into(),
            float_value(usable_consensus(event).0),
        );
        row.insert(
            "survey_consensus_raw".into(),
            get(event, "survey_consensus"),
        );
        row.insert("consensus_source".into(), get(event, "consensus_source"));
        row.insert(
            "consensus_captured_at_utc".into(),
            get(event, "consensus_captured_at_utc"),
        );
        rows.push(row);
    }
    let sort_key = |row: &Map<String, Value>| match row.get("released_at_utc") {
        Some(value) if truthy(value) => py_str(value),
        _ => str_or_empty(row.get("scheduled_at_utc")),
    };
    rows.sort_by_key(|row| std::cmp::Reverse(sort_key(row)));
    let observed = rows
        .iter()
        .filter(|row| row.get("what_changed").and_then(Value::as_str) != Some("ACTUAL_UNAVAILABLE"))
        .count();

    let (all_future, future_excluded) =
        latest(folds, snapshots, (now_us, now_us + 45 * DAY_US), now_us).unwrap_or_default();
    excluded.extend(future_excluded);
    let mut upcoming: Vec<Value> = Vec::new();
    for event in all_future.iter().filter(|e| country(e) == "US") {
        if event.get("actual").is_some_and(|v| !v.is_null()) {
            continue;
        }
        let scheduled = str_or_empty(event.get("scheduled_at_utc"));
        if scheduled.is_empty() {
            continue;
        }
        let (nowcast, nowcast_reason) = usable_nowcast(event, Some(&cutoff));
        upcoming.push(json!({
            "event_id": get(event, "event_id"),
            "kind": get(event, "kind"),
            "scheduled_at_utc": scheduled,
            "survey_consensus": get(event, "survey_consensus"),
            "survey_consensus_raw": get(event, "survey_consensus_raw"),
            "consensus_source": get(event, "consensus_source"),
            "consensus_captured_at_utc": get(event, "consensus_captured_at_utc"),
            "model_nowcast": float_value(nowcast),
            "model_nowcast_raw": get(event, "model_nowcast"),
            "model_nowcast_unavailable_reason": nowcast_reason,
            "model_nowcast_as_of": get(event, "model_nowcast_as_of"),
            "model_nowcast_captured_at_utc": get(event, "model_nowcast_captured_at_utc"),
            "model_nowcast_source": get(event, "model_nowcast_source"),
            "prediction_markets": prediction_markets(event.get("prediction_markets")),
            "prediction_market_captured_at_utc": get(event, "prediction_market_captured_at_utc"),
            "quality": get(event, "quality"),
            "source_url": get(event, "source_url"),
        }));
    }
    upcoming.sort_by_key(|row| str_or_empty(row.get("scheduled_at_utc")));
    let mut foreign: Vec<Value> = Vec::new();
    for event in &all_future {
        let code = country(event);
        if matches!(code.as_str(), "US" | "USD" | "KR")
            || event.get("actual").is_some_and(|v| !v.is_null())
        {
            continue;
        }
        let scheduled = str_or_empty(event.get("scheduled_at_utc"));
        if scheduled.is_empty() {
            continue;
        }
        foreign.push(json!({
            "event_id": get(event, "event_id"),
            "country": code,
            "kind": get(event, "kind"),
            "title_raw": get(event, "title_raw"),
            "scheduled_at_utc": scheduled,
            "importance_raw": get(event, "importance_raw"),
            "previous_raw": get(event, "previous_raw"),
            "schedule_source": get(event, "schedule_source"),
        }));
    }
    foreign.sort_by_key(|row| str_or_empty(row.get("scheduled_at_utc")));
    foreign.truncate(FOREIGN_UPCOMING_LIMIT);
    let mut countries = Map::new();
    for row in &foreign {
        let code = str_or_empty(row.get("country"));
        let count = countries.get(&code).and_then(Value::as_u64).unwrap_or(0);
        countries.insert(code, json!(count + 1));
    }

    let mut history: BTreeMap<String, (u64, BTreeMap<String, Vec<f64>>)> = BTreeMap::new();
    for row in &rows {
        let kind = str_or_empty(row.get("kind"));
        let Some(reactions) = row.get("transmission").and_then(Value::as_object) else {
            continue;
        };
        if kind.is_empty() || reactions.is_empty() {
            continue;
        }
        let bucket = history.entry(kind).or_default();
        bucket.0 += 1;
        for (axis, value) in reactions {
            let number = match value {
                Value::Number(n) => n.as_f64(),
                Value::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
                _ => None,
            };
            if let Some(number) = number {
                bucket.1.entry(axis.clone()).or_default().push(number);
            }
        }
    }
    let reaction_history: Map<String, Value> = history
        .into_iter()
        .map(|(kind, (n, axes))| {
            let summarized: Map<String, Value> = axes
                .into_iter()
                .map(|(axis, mut values)| {
                    values.sort_by(f64::total_cmp);
                    let mid = values.len() / 2;
                    let median = if values.len() % 2 == 1 {
                        values[mid]
                    } else {
                        (values[mid - 1] + values[mid]) / 2.0
                    };
                    (
                        axis,
                        json!({
                            "median_pct": py_round(median, 4),
                            "min_pct": py_round(values[0], 4),
                            "max_pct": py_round(values[values.len() - 1], 4),
                            "n": values.len(),
                        }),
                    )
                })
                .collect();
            (kind, json!({"n": n, "axes": summarized}))
        })
        .collect();
    let as_of = events
        .iter()
        .map(|event| str_or_empty(event.get("received_at_utc")))
        .max()
        .filter(|text| !text.is_empty());
    let unobserved = rows.len() - observed;
    let status = if observed > 0 {
        "OBSERVED"
    } else if !rows.is_empty() {
        "PENDING_ACTUAL"
    } else {
        "EMPTY"
    };
    let blank = if observed > 0 {
        Value::Null
    } else if !rows.is_empty() {
        json!("최근 90일 공식 일정은 있으나 실제값이 확인된 발표가 없습니다.")
    } else {
        json!("최근 90일 공식 발표 행 없음")
    };
    let mut analysis = json!({
        "schema": "macro_release_analysis.v1",
        "status": status,
        "as_of": as_of,
        "rows": rows,
        "upcoming": upcoming,
        "foreign_upcoming": foreign,
        "foreign_countries": countries,
        "foreign_note": "비-US 일정은 제목 원문·중요도만 보존합니다(추적 kind·예상 숫자 없음). 미국 서프라이즈·이벤트 게이트 계산에는 들어가지 않습니다.",
        "reaction_history": reaction_history,
        "reaction_history_basis": "관측된 발표의 +30분 확인창 % 변화 — 예측이 아니라 표본 분포",
        "observed_count": observed,
        "unobserved_count": unobserved,
        "error": null,
        "blank_reason": blank,
    });
    // The rows of both reads the release scope left out, by reason (module doc).
    if !excluded.is_empty() {
        analysis["release_scope_excluded"] = excluded.to_value();
    }
    analysis
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One released row as the ledger folds it, with the capture receipt of its actual.
    fn released(kind: &str, series: &str, source: &str, basis: &str) -> Map<String, Value> {
        let mut event = json!({
            "event_id": format!("US:CENSUS:{kind}:2026-10-15"),
            "kind": kind,
            "country": "US",
            "actual": 0.8,
            "unit": "%",
            "data_period": "2026-09",
            "released_at_utc": "2026-10-15T12:30:00Z",
            "actual_source": source,
            "actual_series_id": series,
            "actual_calculation": "MOM_PERCENT",
            "actual_basis": basis,
            "actual_previous_current_series": 0.6,
            "actual_previous_period": "2026-08",
        });
        let values: Map<String, Value> = ACTUAL_RECEIPT_FIELDS
            .iter()
            .map(|key| ((*key).to_string(), event[*key].clone()))
            .collect();
        event["actual_receipt"] = json!({
            "schema": "macro_actual_receipt.v1",
            "captured_at_utc": "2026-10-15T12:31:00Z",
            // The Census rows' old source type label (not a forecast).
            "source_type": "SURVEY_CONSENSUS",
            "raw_sha256": "a".repeat(64),
            "hash_basis": "STORED_CAPTURE_RECEIPT",
            "values": values,
        });
        event.as_object().cloned().unwrap()
    }

    /// FIX-1021 C3/B8: a Census release headline (retail sales, durable goods, housing starts
    /// as the month-over-month % change) is read as an observed factor of its own kind; the
    /// same row naming the BLS source is refused, and no forecast is read from it.
    #[test]
    fn a_census_release_headline_is_an_observed_activity_factor() {
        let as_of = Some("2026-10-16T00:00:00Z");
        for (kind, series) in [
            ("RETAIL_SALES", "retail_sales"),
            ("DURABLE_GOODS", "durable_goods"),
            ("HOUSING_STARTS", "housing_starts"),
        ] {
            let event = released(
                kind,
                series,
                "CENSUS_ECONOMIC_BRIEFING_ROOM",
                "RELEASE_HEADLINE",
            );
            let reading = economic_reading(&event, as_of);
            assert_eq!(reading["status"], "OBSERVED_FACTOR", "{kind}: {reading}");
            assert_eq!(reading["observation"]["state"], "ACTIVITY_INCREASED");
            assert_eq!(reading["observation"]["value"], json!(0.8));
            assert_eq!(reading["observation"]["unit"], "%");
            let change = reading["observation"]["change_from_previous"].as_f64();
            assert_eq!(change.map(|c| (c * 10.0).round()), Some(2.0));
            assert_eq!(reading["definition"]["calculation"], "MOM_PERCENT");
            assert!(reading["limits"][1].as_str().unwrap().contains("속보치"));
            let analysis = interpret(&event, &Map::new(), as_of);
            assert_eq!(analysis["what_changed"], "ACTUAL_WITHOUT_CONSENSUS");
            let wrong = released(
                kind,
                series,
                "BLS_PUBLIC_DATA_API",
                "CURRENT_OFFICIAL_SERIES",
            );
            assert_eq!(economic_reading(&wrong, as_of)["status"], "NOT_READY");
        }
    }

    /// One stored snapshot of `payload` captured at `captured`.
    fn snapshot(captured: &str, payload: Value) -> Snapshot {
        let payload = payload.as_object().cloned().expect("an object");
        Snapshot {
            instant: aware_instant(Some(&json!(captured))).expect("a capture instant"),
            event_id: payload["event_id"].as_str().expect("an id").to_owned(),
            captured_at: captured.to_owned(),
            source_type: "FACT".to_owned(),
            raw_sha256: "a".repeat(64),
            payload,
        }
    }

    /// DESK-1101-RUN P0-9 `poll`: the section over the kept fold is the section folded afresh at
    /// every cutoff; the same minute again and the minutes after fold nothing while the cutoff
    /// takes the same snapshots, a cutoff that takes a capture it did not (now behind it) folds
    /// once, and an earlier cutoff that takes fewer folds again.
    #[test]
    fn the_kept_fold_is_the_fresh_fold_until_the_cutoff_takes_other_snapshots() {
        let official = json!({
            "event_id": "US:BLS:NFP:2026-09-04", "kind": "NFP", "country": "US",
            "schedule_source": "BLS", "scheduled_at_utc": "2026-09-04T12:30:00Z",
            "released_at_utc": "2026-09-04T12:30:00Z", "actual": 133.0, "unit": "천명",
            "data_period": "2026-08",
        });
        let mut revised = official.clone();
        revised["actual"] = json!(140.0);
        let ledger: Ledger = Ok(vec![
            snapshot("2026-10-31T19:30:01Z", official),
            snapshot("2026-11-01T03:30:00Z", revised),
            snapshot(
                "2026-10-31T19:30:01Z",
                json!({
                    "event_id": "US:BLS:NFP:2026-11-06", "kind": "NFP", "country": "US",
                    "schedule_source": "BLS", "scheduled_at_utc": "2026-11-06T13:30:00Z",
                    "source_title": "Employment Situation",
                }),
            ),
        ]);
        let at = |text: &str| aware_instant(Some(&json!(text))).expect("an instant");
        let mut folds = Folds::default();
        for (now, folded) in [
            ("2026-11-01T03:00:00Z", 1),
            ("2026-11-01T03:00:00Z", 1),
            ("2026-11-01T03:01:00Z", 1),
            ("2026-11-01T03:29:00Z", 1),
            ("2026-11-01T03:31:00Z", 2),
            ("2026-11-01T03:32:00Z", 2),
            ("2026-11-01T03:10:00Z", 3),
        ] {
            let now_us = at(now);
            let kept = section_with(Some(&ledger), &mut folds, now_us);
            assert_eq!(kept, section(Some(&ledger), now_us), "{now}");
            assert_eq!(folds.computed(), folded, "{now}");
            let actual = if now >= "2026-11-01T03:30:00Z" {
                140.0
            } else {
                133.0
            };
            assert_eq!(kept["rows"][0]["actual"], json!(actual), "{now}");
            assert_eq!(kept["upcoming"][0]["event_id"], "US:BLS:NFP:2026-11-06");
        }
    }

    /// The minute's section at the live ledger's size (11-03: 14,928 snapshots of 440 events) —
    /// folded afresh against over the kept fold. A measurement, not a check:
    /// `cargo test -p stock-host --lib bench_macro_section -- --ignored --nocapture`.
    #[test]
    #[ignore = "measurement"]
    fn bench_macro_section_minute() {
        let mut snapshots = Vec::new();
        for event in 0..440 {
            let day = 1 + event % 28;
            let month = 8 + (event / 28) % 4;
            for capture in 0..34 {
                let mut payload = json!({
                    "event_id": format!("US:BLS:K{event}:2026-{month:02}-{day:02}"),
                    "kind": "NFP", "country": "US", "schedule_source": "BLS",
                    "scheduled_at_utc": format!("2026-{month:02}-{day:02}T12:30:00Z"),
                    "source_title": "Employment Situation", "unit": "천명",
                    "data_period": "2026-08", "survey_consensus": 50.0 + f64::from(capture),
                    "consensus_source": "SURVEY", "quality": "OFFICIAL",
                    "reactions": {"SPY": {"m30": 0.1 * f64::from(capture)}},
                });
                if capture > 30 {
                    payload["actual"] = json!(133.0 + f64::from(capture));
                    payload["released_at_utc"] = payload["scheduled_at_utc"].clone();
                }
                let captured =
                    format!("2026-07-{:02}T{:02}:00:00Z", 1 + capture % 28, capture % 24);
                snapshots.push(snapshot(&captured, payload));
            }
        }
        snapshots.sort_by(|a, b| (&a.event_id, a.instant).cmp(&(&b.event_id, b.instant)));
        let ledger: Ledger = Ok(snapshots);
        let now = aware_instant(Some(&json!("2026-11-01T03:00:00Z"))).expect("now");
        let started = std::time::Instant::now();
        let fresh = section(Some(&ledger), now);
        let fresh_ms = started.elapsed().as_secs_f64() * 1e3;
        let mut folds = Folds::default();
        let _ = section_with(Some(&ledger), &mut folds, now - 60_000_000);
        let started = std::time::Instant::now();
        let kept = section_with(Some(&ledger), &mut folds, now);
        let kept_ms = started.elapsed().as_secs_f64() * 1e3;
        assert_eq!(fresh, kept);
        assert_eq!(folds.computed(), 1);
        eprintln!(
            "macro section, {} snapshots: folded afresh {fresh_ms:.1} ms · over the kept fold {kept_ms:.1} ms",
            440 * 34
        );
    }

    /// DESK-1101 (2026-11-01): the releases and the schedule hold no row that is not a release
    /// event — the ADP and core-CPI rows of the retired export, an untitled 10:00 ET "NFP" (the
    /// Veterans release), a titled Veterans release — and the section names each with its reason
    /// ([`scope`]); the export's consensus joined to the official NFP stays, the foreign schedule
    /// stays, and a ledger with nothing to leave out has no such field.
    #[test]
    fn the_section_leaves_out_rows_that_are_not_release_events() {
        let captured = "2026-10-31T19:30:01Z";
        let official = json!({
            "event_id": "US:BLS:NFP:2026-09-04", "kind": "NFP", "country": "US",
            "schedule_source": "BLS", "scheduled_at_utc": "2026-09-04T12:30:00Z",
            "released_at_utc": "2026-09-04T12:30:00Z", "actual": 133.0, "unit": "천명",
            "data_period": "2026-08", "survey_consensus": 55.0,
            "consensus_source": "FAIRECONOMY_WEEKLY_EXPORT",
            "consensus_captured_at_utc": "2026-09-04T04:55:02Z",
        });
        let ledger: Ledger = Ok(vec![
            snapshot(
                captured,
                json!({
                    "event_id": "EUR:FAIRECONOMY_WEEKLY_EXPORT:ZEW_ECONOMIC_SENTIMENT:2026-11-17",
                    "kind": "ZEW_ECONOMIC_SENTIMENT", "country": "EUR",
                    "schedule_source": "FAIRECONOMY_WEEKLY_EXPORT",
                    "scheduled_at_utc": "2026-11-17T10:00:00Z", "title_raw": "ZEW Economic Sentiment",
                }),
            ),
            snapshot(
                captured,
                json!({
                    "event_id": "US:BLS:NFP:2026-10-20", "kind": "NFP", "country": "US",
                    "schedule_source": "BLS", "scheduled_at_utc": "2026-10-20T14:00:00Z",
                    "released_at_utc": "2026-10-20T14:00:00Z", "actual": 214.0,
                }),
            ),
            snapshot(captured, official.clone()),
            snapshot(
                captured,
                json!({
                    "event_id": "US:BLS:NFP:2026-11-06", "kind": "NFP", "country": "US",
                    "schedule_source": "BLS", "scheduled_at_utc": "2026-11-06T13:30:00Z",
                    "source_title": "Employment Situation",
                }),
            ),
            snapshot(
                captured,
                json!({
                    "event_id": "US:BLS:NFP:2026-11-20", "kind": "NFP", "country": "US",
                    "schedule_source": "BLS", "scheduled_at_utc": "2026-11-20T15:00:00Z",
                    "source_title": "Employment Situation of Veterans",
                }),
            ),
            snapshot(
                captured,
                json!({
                    "event_id": "US:FAIRECONOMY_WEEKLY_EXPORT:CORE_CPI:2026-10-14", "kind": "CORE_CPI",
                    "country": "US", "schedule_source": "FAIRECONOMY_WEEKLY_EXPORT",
                    "scheduled_at_utc": "2026-10-14T12:30:00Z",
                }),
            ),
            snapshot(
                captured,
                json!({
                    "event_id": "US:FAIRECONOMY_WEEKLY_EXPORT:NFP:2026-09-02", "kind": "NFP",
                    "country": "US", "schedule_source": "FAIRECONOMY_WEEKLY_EXPORT",
                    "scheduled_at_utc": "2026-09-02T12:15:00Z", "released_at_utc": "2026-09-02T12:15:00Z",
                    "actual": 162.0, "quality": "SUPPLEMENTAL_ONLY",
                }),
            ),
        ]);
        let now_us = aware_instant(Some(&json!("2026-11-01T03:00:00Z"))).expect("now");
        let analysis = section(Some(&ledger), now_us);
        let ids = |key: &str| -> Vec<String> {
            analysis[key]
                .as_array()
                .expect("rows")
                .iter()
                .map(|row| row["event_id"].as_str().expect("an id").to_owned())
                .collect()
        };
        assert_eq!(ids("rows"), ["US:BLS:NFP:2026-09-04"]);
        assert_eq!(ids("upcoming"), ["US:BLS:NFP:2026-11-06"]);
        assert_eq!(
            ids("foreign_upcoming"),
            ["EUR:FAIRECONOMY_WEEKLY_EXPORT:ZEW_ECONOMIC_SENTIMENT:2026-11-17"]
        );
        assert_eq!(
            analysis["rows"][0]["consensus_source"],
            "FAIRECONOMY_WEEKLY_EXPORT"
        );
        assert_eq!(
            analysis["release_scope_excluded"],
            json!({
                "policy_version": "macro-release-scope.v1",
                "counts": {
                    "BLS_TITLE_NOT_THIS_RELEASE": 1,
                    "BLS_UNTITLED_OFF_RELEASE_CLOCK": 1,
                    "RETIRED_SUPPLEMENTAL_SCHEDULE": 2,
                },
                "event_ids": {
                    "BLS_TITLE_NOT_THIS_RELEASE": ["US:BLS:NFP:2026-11-20"],
                    "BLS_UNTITLED_OFF_RELEASE_CLOCK": ["US:BLS:NFP:2026-10-20"],
                    "RETIRED_SUPPLEMENTAL_SCHEDULE": [
                        "US:FAIRECONOMY_WEEKLY_EXPORT:CORE_CPI:2026-10-14",
                        "US:FAIRECONOMY_WEEKLY_EXPORT:NFP:2026-09-02",
                    ],
                },
            })
        );
        let clean: Ledger = Ok(vec![snapshot(captured, official)]);
        let analysis = section(Some(&clean), now_us);
        assert_eq!(analysis["rows"][0]["event_id"], "US:BLS:NFP:2026-09-04");
        assert!(analysis.get("release_scope_excluded").is_none());
    }
}
