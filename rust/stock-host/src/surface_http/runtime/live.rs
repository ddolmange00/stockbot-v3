//! `ui.runtime_live_accounts.v1` — `/api/v1/runtime/live-accounts`, read on request
//! (`plan/impl/STAGE-BOUNDARIES.md` §9-6 ③, the auto page's per-account ON panel and the order
//! popup's live accounts).
//!
//! Every live account the deployment declares (`shadow_config.v1` `live`,
//! [`LiveVenueDecl`] — never its env file or token cache) with what the live execd states of it
//! in `<state_dir>/live-execd/live_venue_status.json` ([`LIVE_STATUS_FILE`], one
//! `toss_venue::LiveVenueStatus` per account, written whole at boot, on a change and every 30 s):
//!
//! - `venue_state` — `ENABLED` (opened) or `DISABLED` with the code it was not opened for;
//! - `approval` — the account's ON as execd read it (`ON` · `OFF` · `UNREADABLE`), the
//!   `LIVE_ENABLE` / `LIVE_DISABLE` command it rests on and since when;
//! - `approval_reason_code` — why an ON row reads OFF (`LIVE_APPROVAL_DECLARATION_CHANGED`: the
//!   `[[live]]` declaration changed under it; `LIVE_CREDENTIAL_CHANGED`: another Toss credential
//!   than the one the ON was first used under — turn it OFF and ON again), as the status file's
//!   `approval_code` states it (an older execd's file has no such key: a named blank);
//! - `prerequisites` — first the ten venue-open steps ([`OPEN_CHECKS`]) in the order
//!   `live_config::live_opener` and `TossLiveOpener::open` take them: the Toss client linked, the
//!   isolated identity declared, the execd running as its pinned principal, its inputs writable by
//!   no principal outside the allowlist, the account's env file private, its token cache private,
//!   the env file valid, one token cache per Toss client id, the venue accepting its configuration.
//!   Opened = every step met; refused at one = the earlier ones met, that one blocked, the later
//!   ones not judged (one exception: an env file refused as invalid may not exist, and its privacy
//!   is read only when it does, so that step is not judged). Then the six ON prerequisites
//!   ([`LiveOnBlocker::ALL`]), each `MET` or `BLOCKED` as execd's `on_blockers` states it: the same
//!   list the runtime refuses `LIVE_ENABLE` with, so the panel and the refusal never disagree. A
//!   venue execd did not open states no blockers, so those six are `NOT_JUDGED` with that venue's
//!   code;
//! - whether new risk may go, the order channel, the broker's cash and answers, the backup stops
//!   and their latest outcomes, the orders handed to an operator (an escalation — a vanished
//!   backup stop, a Toss maximum-amount refusal — blocks a later ON until the live execd restarts,
//!   through `LIVE_RECONCILE_OPEN`; an ON in force stays), the operator notices that hold nothing
//!   (a conditional of our kind we did not place, a protective sell withheld past the resend
//!   window), and the account's BUYs that may still work at the broker with whether a cancel of
//!   each is in flight (what a drain or a stop of the live execd waits on), and the same for its
//!   take-profit touch orders (`working_touch_orders`) with the symbols whose backup stop is not yet
//!   placed again after a cancel of ours ended one (`backup_restore_pending`) — safety audit #6
//!   MED-2: a drain cancels the touch orders and a stop waits on both; each such symbol with its
//!   lots and the backup row the ledger holds, as execd states it (`{account_id, symbol, since_ns,
//!   lots, backup}`, safety audit #7 follow-up 3 — an older execd states the symbol alone);
//! - `forced_stop` (model level) — the record a stop of the live execd that had to end it with
//!   orders still working leaves beside the status file (`live_config::LIVE_FORCED_STOP_FILE`):
//!   who, when, those BUYs, those touch orders and the symbols left without their backup stop
//!   (`touch_unknown_reason` when the last two could not be read — an older execd's record states
//!   neither, and says so). The next boot states it once and moves it aside, so it is shown until
//!   then.
//!
//! Nothing here judges ON or sizes an order: the desk shows the declaration and the file. An
//! `ENABLED` entry older than the account's declared cash validity is `STALE` (execd restates the
//! file every 30 s, so an old one means it stopped writing). The auto page asks for it every 30 s
//! from every tab, so it reads the shadow configs (cached by length and mtime) and the one status
//! file — never the deployments' databases.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::paper::{Freshness, StatusFile, broker_cash_of, read_status_file};
use super::read::{InstrumentMap, decimal, fixed};
use super::{Answer, NANOS_PER_MICRO, RuntimeConfig, at_text, at_value, gap};
use crate::deploy::LIVE_EXECD_STATE_DIR;
use crate::execution::live_approval::LiveOnBlocker;
use crate::execution::live_caps::{self, CapRule};
use crate::legacy_import::SourceStatus;
use crate::live_config::{
    self, LIVE_FORCED_STOP_FILE, LIVE_FORCED_STOP_SCHEMA, LIVE_STATUS_FILE, LIVE_STATUS_SCHEMA,
    LiveVenueDecl,
};
use crate::surface_http::blank::{error as blank_error, not_applicable, reason_nulls, unjudgeable};
use crate::surface_http::envelope::SourceFile;

/// `/api/v1/runtime/live-accounts`.
pub const RUNTIME_LIVE_ACCOUNTS: &str = "ui.runtime_live_accounts.v1";

/// The live execd's status file as one poll found it, and where.
pub(super) struct LiveFile {
    pub(super) path: Option<PathBuf>,
    pub(super) read: StatusFile,
}

/// The live execd runs beside the runtime of the deployment that declares the live accounts:
/// the first state directory whose `live-execd/` holds the file, else the first one's path
/// (absent).
pub(super) fn live_file(config: &RuntimeConfig) -> LiveFile {
    let mut first = None;
    for state_dir in &config.state_dirs {
        let path = state_dir.join(LIVE_EXECD_STATE_DIR).join(LIVE_STATUS_FILE);
        let found = read_status_file(&path, LIVE_STATUS_SCHEMA, "venues");
        if !matches!(found, StatusFile::Missing) {
            return LiveFile {
                path: Some(path),
                read: found,
            };
        }
        first.get_or_insert(path);
    }
    LiveFile {
        path: first,
        read: StatusFile::Missing,
    }
}

/// The per-order cap execd's admit holds `account` to now, as its status file states it
/// (`caps.per_order_raw` at `caps.money_scale`) — the order ticket's share-form cap; `None`
/// while the file states none (a venue not opened, a basis not stated, an older execd).
pub(crate) fn per_order_cap_now(
    config: &RuntimeConfig,
    account: &str,
) -> Option<stock_domain::numeric::Fixed> {
    let file = live_file(config);
    let StatusFile::Loaded { items, .. } = &file.read else {
        return None;
    };
    let caps = items
        .iter()
        .find(|v| v.get("account_id").and_then(Value::as_str) == Some(account))?
        .get("caps")?;
    let raw = caps.get("per_order_raw").and_then(Value::as_i64)?;
    let scale = u8::try_from(caps.get("money_scale").and_then(Value::as_u64)?).ok()?;
    stock_domain::numeric::Fixed::new(raw, scale).ok()
}

/// The source entry of the file.
pub(super) fn source(file: &LiveFile, stale: Option<String>) -> Option<SourceFile> {
    let path = file.path.as_ref()?;
    let (status, reason) = match &file.read {
        StatusFile::Missing => (
            SourceStatus::Missing,
            Some(
                "실거래 집행 상태 파일 없음 — 실거래 집행 미기동 또는 실거래 선언 전 배포"
                    .to_string(),
            ),
        ),
        StatusFile::Unreadable(why) => (
            SourceStatus::Unreadable,
            Some(format!("실거래 집행 상태 파일 {why}")),
        ),
        StatusFile::Loaded { .. } if stale.is_some() => (SourceStatus::Stale, stale),
        StatusFile::Loaded { .. } => (SourceStatus::Ok, None),
    };
    Some(SourceFile {
        name: "live_venue_status",
        path: path.display().to_string(),
        mtime: None,
        status,
        blank_reason: reason,
    })
}

/// How current `entry` is: an opened venue is restated every 30 s, so one older than the
/// account's cash validity means execd stopped writing; a venue not opened is written on a change
/// only (its age says nothing).
fn freshness(
    entry: Option<&Value>,
    produced_at_ns: Option<i64>,
    decl: &LiveVenueDecl,
    now_ns: i64,
) -> (Freshness, Option<String>) {
    let enabled = entry.and_then(|e| e.get("state")).and_then(Value::as_str) == Some("ENABLED");
    let limit = i64::try_from(decl.cash_validity_ms)
        .ok()
        .and_then(|ms| ms.checked_mul(1_000_000));
    match (entry.is_some(), enabled, limit, produced_at_ns) {
        (false, _, _, _) => (
            Freshness::NotJudged,
            Some("실거래 집행 상태 파일에 이 계좌 없음".to_string()),
        ),
        (true, false, _, _) => (
            Freshness::NotJudged,
            Some(
                "열리지 않은(DISABLED) 실거래 거래처는 상태가 바뀔 때만 기록 — 기록 시각만 표기"
                    .to_string(),
            ),
        ),
        (true, true, None, _) => (
            Freshness::NotJudged,
            Some("배포 설정의 현금 확인 주기가 너무 커 낡음 기준을 세우지 못함".to_string()),
        ),
        (true, true, Some(_), None) => (
            Freshness::NotJudged,
            Some("상태 파일에 기록 시각 없음".to_string()),
        ),
        (true, true, Some(limit), Some(at)) if now_ns.saturating_sub(at) > limit => (
            Freshness::Stale,
            Some(format!(
                "실거래 집행이 {} 이후 상태를 다시 쓰지 않음 — 현금 확인 주기({}초)를 넘김, 실거래 집행이 멈췄을 수 있음",
                at_text(at),
                limit / 1_000_000_000
            )),
        ),
        (true, true, Some(_), Some(_)) => (Freshness::Fresh, None),
    }
}

/// The venue-open steps the ON panel lists before the six ON prerequisites (module doc; lead
/// 2026-10-14, the live safety re-audit cd4a7d8c8), in the order `live_config::live_opener` and
/// `TossLiveOpener::open` take them: a venue refused at a later step passed every earlier one.
pub const OPEN_CHECKS: [&str; 10] = [
    live_config::LIVE_CLIENT_ABSENT,
    live_config::LIVE_ISOLATION_REQUIRED,
    live_config::LIVE_SAME_PRINCIPAL_UNBOUND,
    live_config::LIVE_IDENTITY_MISMATCH,
    live_config::LIVE_INPUT_WRITABLE,
    live_config::LIVE_ENV_EXPOSED,
    live_config::LIVE_TOKEN_CACHE_EXPOSED,
    live_config::LIVE_ENV_INVALID,
    live_config::LIVE_TOKEN_CACHE_SPLIT,
    live_config::LIVE_VENUE_REFUSED,
];

/// One venue-open step of `entry` (module doc): `(state, why not judged)`.
fn open_check(entry: &Value, code: &str) -> (&'static str, Option<String>) {
    let not_reached = || {
        (
            "NOT_JUDGED",
            Some(
                "실거래 거래처가 이 확인 전 단계에서 열리지 않음 — 열리지 않은 까닭은 계좌의 거래처 코드"
                    .to_string(),
            ),
        )
    };
    if entry.get("state").and_then(Value::as_str) != Some("DISABLED") {
        return ("MET", None);
    }
    let Some(reason) = entry.get("reason_code").and_then(Value::as_str) else {
        return not_reached();
    };
    let at = |c: &str| OPEN_CHECKS.iter().position(|step| *step == c);
    match (at(reason), at(code)) {
        (Some(refused), Some(check)) if refused == check => ("BLOCKED", None),
        // An env file refused as invalid may not exist, and its privacy is read only when it does.
        (Some(_), Some(_))
            if reason == live_config::LIVE_ENV_INVALID && code == live_config::LIVE_ENV_EXPOSED =>
        {
            (
                "NOT_JUDGED",
                Some(
                    "실거래 계좌 설정 파일이 거부됨 — 파일이 없으면 다른 계정의 권한은 보지 않으므로 이 확인을 가를 수 없음"
                        .to_string(),
                ),
            )
        }
        // Refused at a later step: this one passed.
        (Some(refused), Some(check)) if refused > check => ("MET", None),
        _ => not_reached(),
    }
}

/// The ON panel's rows of one account: the ten [`OPEN_CHECKS`], then the six ON prerequisites.
fn prerequisites(entry: Option<&Value>, missing: &str) -> Vec<Value> {
    let mut rows: Vec<Value> = OPEN_CHECKS
        .iter()
        .map(|code| {
            let (state, why) = match entry {
                None => ("NOT_JUDGED", Some(missing.to_string())),
                Some(entry) => open_check(entry, code),
            };
            json!({"code": code, "state": state, "blank_reason": why})
        })
        .collect();
    rows.extend(on_prerequisites(entry, missing));
    rows
}

/// The six ON prerequisites of one account ([`LiveOnBlocker::ALL`], in its order).
fn on_prerequisites(entry: Option<&Value>, missing: &str) -> Vec<Value> {
    let row = |code: &str, state: &str, why: Option<String>| json!({"code": code, "state": state, "blank_reason": why});
    LiveOnBlocker::ALL
        .iter()
        .map(|blocker| {
            let code = blocker.code();
            let Some(entry) = entry else {
                return row(code, "NOT_JUDGED", Some(missing.to_string()));
            };
            // The venue's own code is the row's `reason_code` (registry words on screen).
            if entry.get("state").and_then(Value::as_str) == Some("DISABLED") {
                return row(
                    code,
                    "NOT_JUDGED",
                    Some(
                        "실거래 거래처가 열리지 않음 — 실거래 집행이 켜기 전제 조건을 판정하지 않음(열리지 않은 까닭은 계좌의 거래처 코드)"
                            .to_string(),
                    ),
                );
            }
            match entry.get("on_blockers").and_then(Value::as_array) {
                Some(blockers) if blockers.iter().any(|b| b.as_str() == Some(code)) => {
                    row(code, "BLOCKED", None)
                }
                Some(_) => row(code, "MET", None),
                None => row(
                    code,
                    "NOT_JUDGED",
                    Some("상태 파일에 on_blockers 없음 — 켜기 차단 목록을 싣기 전 실거래 집행 빌드".to_string()),
                ),
            }
        })
        .collect()
}

/// Why `key` of an account row is blank (`key` = the status file's field).
fn field_blank(entry: Option<&Value>, missing: &str, key: &str) -> Value {
    let Some(entry) = entry else {
        return unjudgeable(missing, "live_venue_status.json", "계좌 없음");
    };
    if key == "approval_code" {
        // An older execd's file has no such key (module doc): named, not guessed.
        return match entry.get(key) {
            None => unjudgeable(
                "실거래 집행 상태 파일에 켜기가 풀린 사유 칸이 없음 — 실거래 집행이 그 칸을 싣기 전 빌드",
                "live_venue_status.json",
                "키 없음",
            ),
            Some(_) => not_applicable("켜기가 풀린 사유 없음 — 켜짐, 끄기 명령, 또는 켜기 전"),
        };
    }
    if entry.get(key).is_none() {
        return unjudgeable(
            format!("실거래 집행 상태 파일에 {key} 없음 — 이 칸을 싣기 전 실거래 집행 빌드"),
            "live_venue_status.json",
            "키 없음",
        );
    }
    let disabled = entry.get("state").and_then(Value::as_str) == Some("DISABLED");
    match key {
        _ if disabled => not_applicable(
            "실거래 거래처가 열리지 않음(DISABLED) — 증권사에 연결하지 않아 이 값이 없음",
        ),
        "reason_code" => not_applicable("실거래 거래처가 열려 있음(ENABLED) — 닫힌 사유 코드 없음"),
        "approval_command_id" | "approval_since_ns" => not_applicable(
            "켜기 · 끄기 명령이 한 번도 없음 — 선언된 실거래 계좌는 켜기 전까지 꺼짐",
        ),
        "token_rejected_at_ns" => not_applicable("증권사가 토큰을 거절하지 않음"),
        "account_answered_at_ns" => unjudgeable(
            "증권사 잔고 · 보유 응답을 아직 둘 다 받지 못함",
            "live_venue_status.json",
            "응답 전",
        ),
        "orders_listed_at_ns" => unjudgeable(
            "증권사 주문 목록(미체결 · 체결)을 아직 둘 다 받지 못함",
            "live_venue_status.json",
            "응답 전",
        ),
        "channel_connected" | "account_truth" => unjudgeable(
            format!("실거래 집행이 {key} 를 아직 정하지 않음"),
            "live_venue_status.json",
            "값 없음",
        ),
        _ => unjudgeable(
            format!("실거래 집행이 {key} 를 비워 보냄"),
            "live_venue_status.json",
            "값 없음",
        ),
    }
}

/// execd's latest backup-stop outcomes (`toss_venue::BackupOutcome`, tagged by `outcome`), each
/// price (`{raw, scale}`) as its decimal string so the desk reads no fixed-point; `null` when the
/// file states none (an older execd's).
pub(super) fn backup_outcomes(entry: Option<&Value>) -> Value {
    let Some(list) = entry
        .and_then(|e| e.get("backup_outcomes"))
        .and_then(Value::as_array)
    else {
        return Value::Null;
    };
    Value::Array(
        list.iter()
            .map(|outcome| {
                let mut out = outcome.clone();
                if let Some(fields) = out.as_object_mut() {
                    for value in fields.values_mut() {
                        if let Ok(price) =
                            serde_json::from_value::<stock_domain::numeric::Fixed>(value.clone())
                        {
                            *value = Value::String(fixed(price));
                        }
                    }
                }
                out
            })
            .collect(),
    )
}

/// One declared live account.
fn account_row(decl: &LiveVenueDecl, file: &LiveFile, now_ns: i64) -> Value {
    let (entry, produced_at_ns, listed) = match &file.read {
        StatusFile::Loaded {
            produced_at_ns,
            items,
            ..
        } => (
            items
                .iter()
                .find(|v| v.get("account_id").and_then(Value::as_str) == Some(&decl.account_id)),
            *produced_at_ns,
            items
                .iter()
                .filter_map(|v| v.get("account_id").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        _ => (None, None, String::new()),
    };
    let missing = match &file.read {
        StatusFile::Missing => {
            "실거래 집행 상태 파일 없음 — 실거래 집행 미기동 또는 실거래 선언 전 배포".to_string()
        }
        StatusFile::Unreadable(why) => format!("실거래 집행 상태 파일 {why}"),
        StatusFile::Loaded { .. } => format!(
            "실거래 집행 상태 파일에 이 계좌 없음(기록된 계좌: {}) — 이 선언 전에 기동한 실거래 집행의 기록일 수 있음",
            if listed.is_empty() {
                "없음"
            } else {
                listed.as_str()
            }
        ),
    };
    let (fresh, fresh_reason) = freshness(entry, produced_at_ns, decl, now_ns);
    let stale = fresh == Freshness::Stale;
    let field = |key: &str| {
        entry
            .and_then(|e| e.get(key))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let at = |key: &str| at_value(entry.and_then(|e| e.get(key)).and_then(Value::as_i64));
    let (broker_cash, cash_blank) = broker_cash_of(
        entry,
        &missing,
        stale,
        "실거래 거래처가",
        "live_venue_status.json",
        &decl.currency,
        now_ns,
    );
    let mut row = json!({
        "account_id": decl.account_id,
        "market": decl.market.code(),
        "currency": decl.currency,
        "venue": decl.venue,
        "fee_schedule": decl.fee_schedule,
        "declared_by": decl.approved_by,
        "order_notional_cap": decl.order_notional_cap.map(fixed),
        "daily_new_risk_cap": decl.daily_new_risk_cap.map(fixed),
        "cap_rule": cap_rule(decl),
        "caps_now": caps_now(entry),
        "reported": entry.is_some(),
        "venue_state": field("state"),
        "reason_code": field("reason_code"),
        "approval": field("approval"),
        "approval_command_id": field("approval_command_id"),
        "approval_since": at("approval_since_ns"),
        "approval_reason_code": field("approval_code"),
        "prerequisites": prerequisites(entry, &missing),
        "new_risk_ready": field("new_risk_ready"),
        "order_capability": field("order_capability"),
        "channel_connected": field("channel_connected"),
        "account_truth": field("account_truth"),
        "token_rejected_at": at("token_rejected_at_ns"),
        "account_answered_at": at("account_answered_at_ns"),
        "orders_listed_at": at("orders_listed_at_ns"),
        "degraded": field("degraded"),
        "manual_intervention": field("manual_intervention"),
        "backup_stops": field("backup_stops"),
        "backup_outcomes": backup_outcomes(entry),
        "operator_notices": field("operator_notices"),
        "working_buys": field("working_buys"),
        "working_touch_orders": field("working_touch_orders"),
        "backup_restore_pending": field("backup_restore_pending"),
        "broker_cash": broker_cash,
        "broker_cash_blank_reason": cash_blank,
        "freshness": fresh.code(),
        "freshness_reason": fresh_reason,
        "blank_reason": if entry.is_none() { Some(missing.clone()) } else { None },
    });
    // Each blank cell by the status file's field it shows.
    reason_nulls(&mut row, |key| match key {
        "order_notional_cap" | "daily_new_risk_cap" => {
            not_applicable("상한이 토스 평가금액(현금 + 보유 평가)의 비율 — 지금 금액은 caps_now")
        }
        "caps_now" => caps_now_blank(entry, &missing),
        "venue_state" => field_blank(entry, &missing, "state"),
        "approval_since" => field_blank(entry, &missing, "approval_since_ns"),
        "approval_reason_code" => field_blank(entry, &missing, "approval_code"),
        "token_rejected_at" => field_blank(entry, &missing, "token_rejected_at_ns"),
        "account_answered_at" => field_blank(entry, &missing, "account_answered_at_ns"),
        "orders_listed_at" => field_blank(entry, &missing, "orders_listed_at_ns"),
        _ => field_blank(entry, &missing, key),
    });
    row
}

/// The account's declared cap form (정민님 2026-10-25): `AMOUNT` with the two amounts, or
/// `SHARE` with each cap's share of the broker evaluation (ppm and percent text).
fn cap_rule(decl: &LiveVenueDecl) -> Value {
    match decl.cap_rules() {
        Some((CapRule::Fixed(per_order), CapRule::Fixed(daily))) => json!({
            "form": "AMOUNT", "per_order": fixed(per_order), "daily": fixed(daily),
        }),
        Some((CapRule::Ratio(per_order), CapRule::Ratio(daily))) => json!({
            "form": "SHARE",
            "per_order_ppm": per_order,
            "daily_ppm": daily,
            "per_order_pct": live_caps::ppm_text(per_order),
            "daily_pct": live_caps::ppm_text(daily),
        }),
        // A validated declaration has both caps in one form.
        _ => Value::Null,
    }
}

/// The caps execd's admit holds the account's new risk to now (`LiveCapsStatus`), every figure
/// a decimal string at the account's money scale: the broker evaluation a share is taken of and
/// when it arrived, the per-order and daily caps, what today's BUYs already sent and what is
/// left, `zero` when the cap is 0 (no deposit: every new-risk order is over it, not an error),
/// or the code that holds every new-risk order while a cap cannot be stated. `None` before the
/// file states it (a venue not opened, or an older execd).
fn caps_now(entry: Option<&Value>) -> Option<Value> {
    let caps = entry?.get("caps").filter(|caps| caps.is_object())?;
    let scale = caps.get("money_scale").and_then(Value::as_i64)?;
    let raw = |key: &str| caps.get(key).and_then(Value::as_i64);
    let text = |value: Option<i64>| value.map(|raw| decimal(raw, scale));
    let daily = raw("daily_raw");
    let sent = raw("daily_sent_raw");
    let left = daily
        .zip(sent)
        .map(|(daily, sent)| daily.saturating_sub(sent).max(0));
    Some(json!({
        "basis": text(raw("basis_raw")),
        "basis_at": at_value(raw("basis_as_of_ns")),
        "per_order": text(raw("per_order_raw")),
        "daily": text(daily),
        "daily_sent": text(sent),
        "daily_left": text(left),
        "zero": raw("per_order_raw") == Some(0) || left == Some(0),
        "refused_code": caps.get("refused_code").cloned().unwrap_or(Value::Null),
        "refused_detail": caps.get("refused_detail").cloned().unwrap_or(Value::Null),
    }))
}

/// Why `caps_now` is blank.
fn caps_now_blank(entry: Option<&Value>, missing: &str) -> Value {
    match entry {
        None => unjudgeable(missing, "live_venue_status.json", "계좌 없음"),
        Some(entry) if entry.get("state").and_then(Value::as_str) != Some("ENABLED") => {
            not_applicable("실거래 거래처가 열리지 않음 — 상한은 열린 거래처가 증권사 조회로 셈")
        }
        Some(_) => unjudgeable(
            "실거래 집행 상태 파일에 지금 상한 칸이 없음 — 상한을 싣기 전 실거래 집행 빌드",
            "live_venue_status.json",
            "키 없음",
        ),
    }
}

/// The record a forced stop of the live execd left beside its status file (module doc,
/// `forced_stop`) and why there is none: `(record, blank reason)`.
fn forced_stop(file: &LiveFile) -> (Value, Value) {
    let Some(path) = file
        .path
        .as_ref()
        .map(|status| status.with_file_name(LIVE_FORCED_STOP_FILE))
    else {
        return (
            Value::Null,
            not_applicable("러너 상태 폴더가 지정되지 않음 — 강제 정지 기록을 찾을 곳 없음"),
        );
    };
    let shown = path.display().to_string();
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (
                Value::Null,
                not_applicable(
                    "강제 정지 기록 없음 — 실거래 집행이 매수를 남긴 채 멈춘 적 없음, 또는 다음 기동이 이미 알리고 치움",
                ),
            );
        }
        Err(error) => {
            return (
                Value::Null,
                blank_error(
                    "실거래 집행의 강제 정지 기록을 읽지 못함",
                    &shown,
                    &error.kind().to_string(),
                    None,
                ),
            );
        }
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(record)
            if record.get("schema").and_then(Value::as_str) == Some(LIVE_FORCED_STOP_SCHEMA) =>
        {
            // A record of an execd before safety audit #6 states no touch orders: unknown, said so.
            let touch_unknown = if record.get("working_touch_orders").is_none() {
                json!(
                    "이 기록을 쓴 실거래 집행은 익절 주문과 예비 손절 복원을 적지 않는 판 — 증권사 화면에서 확인"
                )
            } else {
                record["touch_unknown_reason"].clone()
            };
            (
                json!({
                    "forced_by": record["forced_by"],
                    "forced_at": at_value(record["forced_at_ns"].as_i64()),
                    "working_buys": record["working_buys"],
                    "unknown_reason": record["unknown_reason"],
                    "working_touch_orders": record["working_touch_orders"],
                    "backup_restore_pending": record["backup_restore_pending"],
                    "touch_unknown_reason": touch_unknown,
                }),
                Value::Null,
            )
        }
        Ok(_) => (
            Value::Null,
            blank_error(
                "실거래 집행의 강제 정지 기록이 다른 형식",
                &shown,
                &format!("{LIVE_FORCED_STOP_SCHEMA} 아님"),
                None,
            ),
        ),
        Err(error) => (
            Value::Null,
            blank_error(
                "실거래 집행의 강제 정지 기록을 읽지 못함",
                &shown,
                &error.to_string(),
                None,
            ),
        ),
    }
}

/// `ui.runtime_live_accounts.v1` (module doc).
pub fn live_accounts_for(config: &RuntimeConfig, now_us: i64) -> Answer {
    let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
    let instruments = InstrumentMap::load_cached(&config.shadow_configs);
    let file = live_file(config);
    let accounts: Vec<Value> = instruments
        .live
        .iter()
        .map(|decl| account_row(decl, &file, now_ns))
        .collect();
    let stale = accounts
        .iter()
        .filter(|a| a["freshness"] == "STALE")
        .filter_map(|a| a["freshness_reason"].as_str())
        .next()
        .map(str::to_string);
    let produced_at_ns = match &file.read {
        StatusFile::Loaded { produced_at_ns, .. } => *produced_at_ns,
        _ => None,
    };
    let (status, blank_reason) = if !accounts.is_empty() {
        ("DECLARED", None)
    } else if !config.configured() {
        (
            "NOT_CONFIGURED",
            Some(
                "러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state".to_string(),
            ),
        )
    } else if !instruments.live_defects.is_empty() {
        (
            "UNREADABLE",
            Some(format!(
                "배포 설정의 실거래 선언을 읽지 못함 — {}",
                instruments.live_defects.join("; ")
            )),
        )
    } else {
        (
            "NOT_DECLARED",
            Some("실거래 계좌 미선언 — 배포 설정에 live 선언이 없음(선언 전에는 실거래 거래처도 켜기도 없음)".to_string()),
        )
    };
    let mut files: Vec<SourceFile> = instruments
        .files
        .iter()
        .map(|(path, status, reason)| SourceFile {
            name: "shadow_config",
            path: path.display().to_string(),
            mtime: None,
            status: *status,
            blank_reason: reason.clone(),
        })
        .collect();
    let (forced, forced_blank) = forced_stop(&file);
    files.extend(source(&file, stale));
    let data = json!({
        "status": status,
        "blank_reason": blank_reason,
        "forced_stop": forced,
        "forced_stop_blank_reason": forced_blank,
        "prerequisites": OPEN_CHECKS
            .iter()
            .copied()
            .chain(LiveOnBlocker::ALL.map(LiveOnBlocker::code))
            .collect::<Vec<_>>(),
        "accounts": accounts,
        "declaration_defects": instruments.live_defects,
        "produced_at": at_value(produced_at_ns),
        "gaps": [gap(
            "account_pnl",
            "실거래 계좌의 보유 · 주문 · 체결 · 손익은 계좌마다의 실거래 장부에 — 이 줄은 켜기 상태와 거래처만",
        )],
    });
    Ok((data, files))
}

#[cfg(test)]
mod tests {
    use stock_domain::market::MarketId;
    use stock_domain::numeric::Fixed;

    use super::*;

    fn decl() -> LiveVenueDecl {
        LiveVenueDecl {
            account_id: "KR-LIVE-1".into(),
            venue: "TOSS".into(),
            market: MarketId::Kr,
            currency: "KRW".into(),
            env_file: PathBuf::from(r"C:\nowhere\toss.env"),
            token_cache_dir: None,
            fee_schedule: "toss-kr-2026".into(),
            opening_cash: Fixed::new(10_000_000, 0).unwrap(),
            order_notional_cap: Some(Fixed::new(2_000_000, 0).unwrap()),
            daily_new_risk_cap: Some(Fixed::new(5_000_000, 0).unwrap()),
            order_notional_cap_ppm: None,
            daily_new_risk_cap_ppm: None,
            approved_by: "operator".into(),
            submit_wait_ms: 5_000,
            cash_max_age_ms: 60_000,
            cash_validity_ms: 90_000,
            unknown_escalate_after_ms: 300_000,
            backup_stop_buffer_bp: 50,
            same_principal: None,
        }
    }

    fn loaded(entry: Value, produced_at_ns: i64) -> LiveFile {
        LiveFile {
            path: Some(PathBuf::from("live-execd/live_venue_status.json")),
            read: StatusFile::Loaded {
                produced_at_ns: Some(produced_at_ns),
                producer: Some("stock-execd-live:1".into()),
                items: vec![entry],
            },
        }
    }

    const NOW: i64 = 1_800_000_000_000_000_000;

    /// The panel's six rows are execd's own blockers: BLOCKED where it lists one, MET
    /// elsewhere; the ON it read is shown with its command; the env file never appears.
    #[test]
    fn an_opened_account_shows_execds_blockers_and_its_on() {
        let entry = json!({
            "account_id": "KR-LIVE-1", "venue": "TOSS", "state": "ENABLED", "reason_code": null,
            "approval": "OFF", "approval_command_id": null, "approval_since_ns": null,
            "on_blockers": ["LIVE_BROKER_TRUTH_UNMATCHED", "LIVE_RECONCILE_OPEN"],
            "new_risk_ready": false, "order_capability": true, "degraded": [],
            "manual_intervention": [], "broker_cash": null, "channel_connected": true,
            "account_truth": "HEALTHY", "token_rejected_at_ns": null,
            "account_answered_at_ns": null, "orders_listed_at_ns": null,
            "backup_stops": [], "backup_outcomes": [],
        });
        let row = account_row(&decl(), &loaded(entry, NOW - 10_000_000_000), NOW);
        let states: Vec<(&str, &str)> = row["prerequisites"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["code"].as_str().unwrap(), p["state"].as_str().unwrap()))
            .collect();
        assert_eq!(
            states,
            vec![
                ("LIVE_CLIENT_ABSENT", "MET"),
                ("LIVE_ISOLATION_REQUIRED", "MET"),
                ("LIVE_SAME_PRINCIPAL_UNBOUND", "MET"),
                ("LIVE_IDENTITY_MISMATCH", "MET"),
                ("LIVE_INPUT_WRITABLE", "MET"),
                ("LIVE_ENV_EXPOSED", "MET"),
                ("LIVE_TOKEN_CACHE_EXPOSED", "MET"),
                ("LIVE_ENV_INVALID", "MET"),
                ("LIVE_TOKEN_CACHE_SPLIT", "MET"),
                ("LIVE_VENUE_REFUSED", "MET"),
                ("LIVE_VENUE_UNDECLARED", "MET"),
                ("LIVE_ORDER_FEATURE_ABSENT", "MET"),
                ("LIVE_CREDENTIALS_UNREADABLE", "MET"),
                ("LIVE_BROKER_TRUTH_UNMATCHED", "BLOCKED"),
                ("LIVE_RECONCILE_OPEN", "BLOCKED"),
                ("LIVE_CREDENTIAL_OWNERSHIP_UNMET", "MET"),
            ]
        );
        assert_eq!(row["approval"], "OFF");
        assert_eq!(row["freshness"], "FRESH");
        assert_eq!(row["order_notional_cap"], "2000000");
        assert_eq!(row["cap_rule"]["form"], "AMOUNT");
        assert!(row["caps_now"].is_null());
        assert!(row["caps_now_blank_reason"].is_object());
        assert!(row["approval_since_blank_reason"].is_object());
        assert!(!row.to_string().contains("toss.env"));
    }

    /// A share-form account (정민님 2026-10-25): the declared shares, no fixed amounts (named
    /// blank), and the caps execd states now as decimals — a 0 cap (no deposit) is `zero`, not a
    /// refusal; a basis execd could not state carries its code.
    #[test]
    fn share_caps_show_the_form_and_what_execd_holds_new_risk_to_now() {
        let mut share = decl();
        share.currency = "USD".into();
        share.order_notional_cap = None;
        share.daily_new_risk_cap = None;
        share.order_notional_cap_ppm = Some(300_000);
        share.daily_new_risk_cap_ppm = Some(1_000_000);
        let entry = |caps: Value| {
            json!({"account_id": "KR-LIVE-1", "state": "ENABLED", "approval": "OFF",
                "on_blockers": [], "caps": caps})
        };
        let row = account_row(
            &share,
            &loaded(
                entry(
                    json!({"money_scale": 4, "per_order_ppm": 300_000, "daily_ppm": 1_000_000,
                    "basis_raw": 52_345_678, "basis_as_of_ns": NOW, "per_order_raw": 15_703_703,
                    "daily_raw": 52_345_678, "daily_sent_raw": 2_000_000, "refused_code": null,
                    "refused_detail": null}),
                ),
                NOW,
            ),
            NOW,
        );
        assert_eq!(row["cap_rule"]["form"], "SHARE");
        assert_eq!(row["cap_rule"]["per_order_pct"], "30");
        assert_eq!(row["cap_rule"]["daily_pct"], "100");
        assert!(row["order_notional_cap"].is_null());
        assert!(row["order_notional_cap_blank_reason"].is_object());
        assert_eq!(row["caps_now"]["basis"], "5234.5678");
        assert_eq!(row["caps_now"]["per_order"], "1570.3703");
        assert_eq!(row["caps_now"]["daily_left"], "5034.5678");
        assert_eq!(row["caps_now"]["zero"], false);
        let row = account_row(
            &share,
            &loaded(
                entry(
                    json!({"money_scale": 0, "per_order_ppm": 300_000, "daily_ppm": 1_000_000,
                    "basis_raw": 0, "basis_as_of_ns": NOW, "per_order_raw": 0, "daily_raw": 0,
                    "daily_sent_raw": 0, "refused_code": null, "refused_detail": null}),
                ),
                NOW,
            ),
            NOW,
        );
        assert_eq!(row["caps_now"]["per_order"], "0");
        assert_eq!(row["caps_now"]["zero"], true);
        assert!(row["caps_now"]["refused_code"].is_null());
        let row = account_row(
            &share,
            &loaded(
                entry(
                    json!({"money_scale": 0, "per_order_ppm": 300_000, "daily_ppm": 1_000_000,
                    "basis_raw": null, "basis_as_of_ns": null, "per_order_raw": null,
                    "daily_raw": null, "daily_sent_raw": 0, "refused_code": "LIVE_CAP_BASIS_ABSENT",
                    "refused_detail": "no broker evaluation yet"}),
                ),
                NOW,
            ),
            NOW,
        );
        assert_eq!(row["caps_now"]["refused_code"], "LIVE_CAP_BASIS_ABSENT");
        assert!(row["caps_now"]["per_order"].is_null());
        assert_eq!(row["caps_now"]["zero"], false);
    }

    /// The venue-open steps read how far the open got: refused at one = the earlier ones met,
    /// that one blocked, the later ones not judged; an env file refused as invalid (it may not
    /// exist) leaves its privacy unjudged while the token cache check before it passed; a code
    /// outside the open leaves every step unjudged. The approval's reason passes through, a named
    /// blank when an older execd's file has no such key.
    #[test]
    fn the_open_checks_follow_the_open_order() {
        let states = |reason: &str| -> String {
            let entry = json!({"account_id": "KR-LIVE-1", "state": "DISABLED",
                "reason_code": reason, "approval": "OFF", "on_blockers": []});
            let row = account_row(&decl(), &loaded(entry, NOW), NOW);
            row["prerequisites"].as_array().unwrap()[..10]
                .iter()
                .map(|p| match p["state"].as_str().unwrap() {
                    "MET" => 'M',
                    "BLOCKED" => 'B',
                    _ => '-',
                })
                .collect()
        };
        assert_eq!(states("LIVE_CLIENT_ABSENT"), "B---------");
        assert_eq!(states("LIVE_SAME_PRINCIPAL_UNBOUND"), "MMB-------");
        assert_eq!(states("LIVE_INPUT_WRITABLE"), "MMMMB-----");
        assert_eq!(states("LIVE_ENV_EXPOSED"), "MMMMMB----");
        assert_eq!(states("LIVE_ENV_INVALID"), "MMMMM-MB--");
        assert_eq!(states("LIVE_TOKEN_CACHE_SPLIT"), "MMMMMMMMB-");
        assert_eq!(states("LIVE_VENUE_REFUSED"), "MMMMMMMMMB");
        assert_eq!(states("SOMETHING_ELSE"), "----------");
        let open = json!({"account_id": "KR-LIVE-1", "state": "ENABLED", "approval": "OFF",
            "on_blockers": []});
        let row = account_row(&decl(), &loaded(open, NOW), NOW);
        assert!(row["approval_reason_code"].is_null());
        assert!(row["approval_reason_code_blank_reason"].is_object());
        let changed = json!({"account_id": "KR-LIVE-1", "state": "ENABLED", "approval": "OFF",
            "approval_code": "LIVE_CREDENTIAL_CHANGED", "on_blockers": []});
        let row = account_row(&decl(), &loaded(changed, NOW), NOW);
        assert_eq!(row["approval_reason_code"], "LIVE_CREDENTIAL_CHANGED");
    }

    /// A venue execd did not open states no blockers: the step it was refused at is blocked and
    /// everything after it is not judged (never MET), with the code it was not opened for; an old
    /// file of an opened venue is STALE.
    #[test]
    fn a_closed_venue_is_not_judged_and_an_old_file_is_stale() {
        let closed = json!({"account_id": "KR-LIVE-1", "state": "DISABLED",
            "reason_code": "LIVE_CLIENT_ABSENT", "approval": "OFF", "on_blockers": []});
        let row = account_row(&decl(), &loaded(closed, NOW), NOW);
        assert_eq!(row["reason_code"], "LIVE_CLIENT_ABSENT");
        let rows = row["prerequisites"].as_array().unwrap();
        assert_eq!(rows[0]["state"], "BLOCKED");
        for p in &rows[1..] {
            assert_eq!(p["state"], "NOT_JUDGED", "{p}");
            assert!(p["blank_reason"].as_str().unwrap().contains("열리지 않"));
        }
        let open = json!({"account_id": "KR-LIVE-1", "state": "ENABLED", "approval": "ON",
            "on_blockers": []});
        let row = account_row(&decl(), &loaded(open, NOW - 120_000_000_000), NOW);
        assert_eq!(row["freshness"], "STALE");
        let missing = LiveFile {
            path: None,
            read: StatusFile::Missing,
        };
        let row = account_row(&decl(), &missing, NOW);
        assert_eq!(row["reported"], false);
        assert!(row["prerequisites"][0]["blank_reason"].is_string());
    }

    /// The re-audit's fields pass through as execd states them (notices that hold nothing, the
    /// BUYs and take-profit touch orders that may still work, the symbols waiting for their backup
    /// stop again — safety audit #6); an older execd's file without them shows a named blank. The
    /// forced-stop record beside the status file is read until the next boot moves it aside; an
    /// older execd's record, without the touch orders, says it does not state them.
    #[test]
    fn notices_working_buys_and_the_forced_stop_record() {
        let entry = json!({"account_id": "KR-LIVE-1", "state": "ENABLED", "approval": "ON",
            "on_blockers": [], "operator_notices": ["BACKUP_STOP_FOREIGN: conditional c-9 on 005930"],
            "working_buys": [{"intent_id": "i-1", "order_id": "toss:7", "state": "ACK",
                "cancel_sent": true}],
            "working_touch_orders": [{"intent_id": "pm:KR-LIVE-1:L-1:HUMAN_TP:1", "order_id": "toss:8",
                "state": "PENDING_CANCEL", "cancel_sent": true}],
            "backup_restore_pending": [{"account_id": "KR-LIVE-1", "symbol": "005930",
                "since_ns": NOW, "lots": [{"lot_key": "pos-1", "qty": "100", "stop": "70000"}],
                "backup": null}]});
        let row = account_row(&decl(), &loaded(entry, NOW), NOW);
        assert_eq!(row["working_touch_orders"][0]["order_id"], "toss:8");
        assert_eq!(row["backup_restore_pending"][0]["symbol"], "005930");
        assert_eq!(
            row["backup_restore_pending"][0]["lots"][0]["lot_key"],
            "pos-1"
        );
        assert!(row["backup_restore_pending"][0]["backup"].is_null());
        assert_eq!(
            row["operator_notices"][0],
            "BACKUP_STOP_FOREIGN: conditional c-9 on 005930"
        );
        assert_eq!(row["working_buys"][0]["cancel_sent"], true);
        // A backup outcome's price reaches the desk as a decimal string.
        let moved = json!({"account_id": "KR-LIVE-1", "state": "ENABLED", "approval": "ON",
            "on_blockers": [], "backup_outcomes": [{"outcome": "MOVED", "symbol": "005930",
                "from": {"raw": 68000, "scale": 0}, "to": {"raw": 69500, "scale": 0}},
                {"outcome": "RENEWED", "symbol": "005930", "expire_date": "2026-11-13"}]});
        let row = account_row(&decl(), &loaded(moved, NOW), NOW);
        assert_eq!(row["backup_outcomes"][0]["to"], "69500");
        assert_eq!(row["backup_outcomes"][1]["expire_date"], "2026-11-13");
        let older = json!({"account_id": "KR-LIVE-1", "state": "ENABLED", "approval": "ON",
            "on_blockers": []});
        let row = account_row(&decl(), &loaded(older, NOW), NOW);
        assert!(row["operator_notices"].is_null());
        assert!(row["operator_notices_blank_reason"].is_object());
        assert!(row["working_touch_orders"].is_null());
        assert!(row["working_touch_orders_blank_reason"].is_object());

        let dir =
            std::env::temp_dir().join(format!("live-forced-stop-{}-{}", std::process::id(), NOW));
        std::fs::create_dir_all(&dir).unwrap();
        let file = LiveFile {
            path: Some(dir.join(LIVE_STATUS_FILE)),
            read: StatusFile::Missing,
        };
        let (record, blank) = forced_stop(&file);
        assert!(record.is_null() && blank.is_object());
        std::fs::write(
            dir.join(LIVE_FORCED_STOP_FILE),
            json!({"schema": LIVE_FORCED_STOP_SCHEMA, "forced_by": "stockctl stop",
                "forced_at_ns": NOW, "working_buys": [{"intent_id": "i-1", "account_id": "KR-LIVE-1"}],
                "unknown_reason": null})
            .to_string(),
        )
        .unwrap();
        let (record, blank) = forced_stop(&file);
        assert!(blank.is_null());
        assert_eq!(record["forced_by"], "stockctl stop");
        assert_eq!(record["working_buys"][0]["intent_id"], "i-1");
        assert!(record["forced_at"].is_string());
        assert!(record["working_touch_orders"].is_null());
        assert!(
            record["touch_unknown_reason"]
                .as_str()
                .unwrap()
                .contains("적지 않는 판")
        );
        std::fs::write(
            dir.join(LIVE_FORCED_STOP_FILE),
            json!({"schema": LIVE_FORCED_STOP_SCHEMA, "forced_by": "stockctl stop",
                "forced_at_ns": NOW, "working_buys": [], "unknown_reason": null,
                "working_touch_orders": [{"intent_id": "pm:KR-LIVE-1:L-1:HUMAN_TP:1",
                    "order_id": "toss:8", "state": "ACK", "cancel_sent": false,
                    "account_id": "KR-LIVE-1"}],
                "backup_restore_pending": [{"symbol": "005930", "account_id": "KR-LIVE-1",
                    "since_ns": NOW, "lots": [{"lot_key": "pos-1", "qty": "100", "stop": "70000"}],
                    "backup": "WATCHING 40 share(s), trigger 67900"}],
                "touch_unknown_reason": null})
            .to_string(),
        )
        .unwrap();
        let (record, _) = forced_stop(&file);
        assert_eq!(record["working_touch_orders"][0]["order_id"], "toss:8");
        assert_eq!(record["backup_restore_pending"][0]["symbol"], "005930");
        assert_eq!(record["backup_restore_pending"][0]["lots"][0]["qty"], "100");
        assert_eq!(
            record["backup_restore_pending"][0]["backup"],
            "WATCHING 40 share(s), trigger 67900"
        );
        assert!(record["touch_unknown_reason"].is_null());
        let _ = std::fs::remove_dir_all(dir);
    }
}
