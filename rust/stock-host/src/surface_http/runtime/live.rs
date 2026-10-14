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
//!   `[[live]]` declaration changed under it), as the status file's `approval_code` states it;
//!   execd's `LiveVenueStatus` does not carry that field yet, so it is a named blank until it does;
//! - `prerequisites` — first the two venue-open checks of the live safety fix ([`OPEN_CHECKS`]:
//!   the execd runs as its isolated identity, the account's env file is private to it), from how
//!   far the venue got in `live_config::live_opener`'s order ([`OPEN_ORDER`]): opened = both met,
//!   refused at one = that one blocked, refused before one = it not judged; then the six ON
//!   prerequisites ([`LiveOnBlocker::ALL`]), each `MET` or `BLOCKED` as execd's `on_blockers`
//!   states it: the same list the runtime refuses `LIVE_ENABLE` with, so the panel and the refusal
//!   never disagree. A venue execd did not open states no blockers, so those six are
//!   `NOT_JUDGED` with that venue's code;
//! - whether new risk may go, the order channel, the broker's cash and answers, the backup stops
//!   and the orders handed to an operator.
//!
//! Nothing here judges ON or sizes an order: the desk shows the declaration and the file. An
//! `ENABLED` entry older than the account's declared cash validity is `STALE` (execd restates the
//! file every 30 s, so an old one means it stopped writing). The auto page asks for it every 30 s
//! from every tab, so it reads the shadow configs (cached by length and mtime) and the one status
//! file — never the deployments' databases.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::paper::{Freshness, StatusFile, broker_cash_of, read_status_file};
use super::read::{InstrumentMap, fixed};
use super::{Answer, NANOS_PER_MICRO, RuntimeConfig, at_text, at_value, gap};
use crate::deploy::LIVE_EXECD_STATE_DIR;
use crate::execution::live_approval::LiveOnBlocker;
use crate::legacy_import::SourceStatus;
use crate::live_config::{LIVE_STATUS_FILE, LIVE_STATUS_SCHEMA, LiveVenueDecl};
use crate::surface_http::blank::{not_applicable, reason_nulls, unjudgeable};
use crate::surface_http::envelope::SourceFile;

/// `/api/v1/runtime/live-accounts`.
pub const RUNTIME_LIVE_ACCOUNTS: &str = "ui.runtime_live_accounts.v1";

/// The live execd's status file as one poll found it, and where.
struct LiveFile {
    path: Option<PathBuf>,
    read: StatusFile,
}

/// The live execd runs beside the runtime of the deployment that declares the live accounts:
/// the first state directory whose `live-execd/` holds the file, else the first one's path
/// (absent).
fn live_file(config: &RuntimeConfig) -> LiveFile {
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

/// The source entry of the file.
fn source(file: &LiveFile, stale: Option<String>) -> Option<SourceFile> {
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

/// The venue-open checks the ON panel lists before the six ON prerequisites (module doc; lead
/// 2026-10-14, safety fix 1987fa490): the execd's identity, the env file's privacy.
pub const OPEN_CHECKS: [&str; 2] = ["LIVE_IDENTITY_MISMATCH", "LIVE_ENV_EXPOSED"];

/// `live_config::live_opener` / `TossLiveOpener::open`, in order: a venue refused at a later
/// step passed the earlier ones. An env file that does not exist is refused `LIVE_ENV_INVALID`
/// without its privacy read, so that code says nothing of [`OPEN_CHECKS`]' second.
const OPEN_ORDER: [&str; 4] = [
    "LIVE_CLIENT_ABSENT",
    "LIVE_ISOLATION_REQUIRED",
    "LIVE_IDENTITY_MISMATCH",
    "LIVE_ENV_EXPOSED",
];

/// One venue-open check of `entry` (module doc): `(state, why not judged)`.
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
    if reason == code {
        return ("BLOCKED", None);
    }
    let at = |c: &str| OPEN_ORDER.iter().position(|step| *step == c);
    match (at(reason), at(code)) {
        // Refused at an earlier step: this check was not reached.
        (Some(refused), Some(check)) if refused < check => not_reached(),
        // Refused at a later step of the open: this check passed.
        (Some(_), Some(_)) => ("MET", None),
        // The env file was refused after the identity check; its privacy is read only when it
        // exists, so the second check may not have run.
        (None, Some(check)) if reason == "LIVE_ENV_INVALID" => {
            if OPEN_ORDER[check] == "LIVE_IDENTITY_MISMATCH" {
                ("MET", None)
            } else {
                (
                    "NOT_JUDGED",
                    Some(
                        "실거래 계좌 설정 파일이 거부됨 — 파일이 없으면 다른 계정의 읽기 권한은 보지 않으므로 이 확인을 가를 수 없음"
                            .to_string(),
                    ),
                )
            }
        }
        // The venue refused its configuration after the open: both checks passed.
        (None, Some(_)) if reason == "LIVE_VENUE_REFUSED" => ("MET", None),
        _ => not_reached(),
    }
}

/// The ON panel's rows of one account: [`OPEN_CHECKS`], then the six ON prerequisites.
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
        // Not in execd's LiveVenueStatus yet (module doc): named, not guessed.
        return match entry.get(key) {
            None => unjudgeable(
                "실거래 집행 상태 파일에 켜기가 풀린 사유 칸이 아직 없음 — 실거래 집행이 그 칸을 싣기 전 빌드",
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
        "order_notional_cap": fixed(decl.order_notional_cap),
        "daily_new_risk_cap": fixed(decl.daily_new_risk_cap),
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
        "backup_outcomes": field("backup_outcomes"),
        "broker_cash": broker_cash,
        "broker_cash_blank_reason": cash_blank,
        "freshness": fresh.code(),
        "freshness_reason": fresh_reason,
        "blank_reason": if entry.is_none() { Some(missing.clone()) } else { None },
    });
    // Each blank cell by the status file's field it shows.
    reason_nulls(&mut row, |key| match key {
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
    files.extend(source(&file, stale));
    let data = json!({
        "status": status,
        "blank_reason": blank_reason,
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
            "실거래 계좌의 보유 · 주문 · 체결 · 손익은 계좌를 고른 자동매매 모델(account=)에서 — 이 모델은 켜기 상태와 거래처만",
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
            order_notional_cap: Fixed::new(2_000_000, 0).unwrap(),
            daily_new_risk_cap: Fixed::new(5_000_000, 0).unwrap(),
            approved_by: "operator".into(),
            submit_wait_ms: 5_000,
            cash_max_age_ms: 60_000,
            cash_validity_ms: 90_000,
            unknown_escalate_after_ms: 300_000,
            backup_stop_buffer_bp: 50,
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
                ("LIVE_IDENTITY_MISMATCH", "MET"),
                ("LIVE_ENV_EXPOSED", "MET"),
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
        assert!(row["approval_since_blank_reason"].is_object());
        assert!(!row.to_string().contains("toss.env"));
    }

    /// The venue-open checks read how far the open got: refused at the env file's privacy = the
    /// identity passed and that check blocked; refused at the identity = the privacy not reached;
    /// an env file refused (it may not exist) leaves the privacy unjudged. The approval's reason
    /// is a named blank until execd writes `approval_code`, and passes through when it does.
    #[test]
    fn the_open_checks_follow_the_open_order() {
        let states = |reason: &str| -> Vec<(String, String)> {
            let entry = json!({"account_id": "KR-LIVE-1", "state": "DISABLED",
                "reason_code": reason, "approval": "OFF", "on_blockers": []});
            let row = account_row(&decl(), &loaded(entry, NOW), NOW);
            row["prerequisites"].as_array().unwrap()[..2]
                .iter()
                .map(|p| {
                    (
                        p["code"].as_str().unwrap().to_string(),
                        p["state"].as_str().unwrap().to_string(),
                    )
                })
                .collect()
        };
        let pair = |a: &str, b: &str| {
            vec![
                ("LIVE_IDENTITY_MISMATCH".to_string(), a.to_string()),
                ("LIVE_ENV_EXPOSED".to_string(), b.to_string()),
            ]
        };
        assert_eq!(states("LIVE_ENV_EXPOSED"), pair("MET", "BLOCKED"));
        assert_eq!(
            states("LIVE_IDENTITY_MISMATCH"),
            pair("BLOCKED", "NOT_JUDGED")
        );
        assert_eq!(states("LIVE_ENV_INVALID"), pair("MET", "NOT_JUDGED"));
        assert_eq!(states("LIVE_VENUE_REFUSED"), pair("MET", "MET"));
        assert_eq!(
            states("LIVE_ISOLATION_REQUIRED"),
            pair("NOT_JUDGED", "NOT_JUDGED")
        );
        let open = json!({"account_id": "KR-LIVE-1", "state": "ENABLED", "approval": "OFF",
            "on_blockers": []});
        let row = account_row(&decl(), &loaded(open, NOW), NOW);
        assert!(row["approval_reason_code"].is_null());
        assert!(row["approval_reason_code_blank_reason"].is_object());
        let changed = json!({"account_id": "KR-LIVE-1", "state": "ENABLED", "approval": "OFF",
            "approval_code": "LIVE_APPROVAL_DECLARATION_CHANGED", "on_blockers": []});
        let row = account_row(&decl(), &loaded(changed, NOW), NOW);
        assert_eq!(
            row["approval_reason_code"],
            "LIVE_APPROVAL_DECLARATION_CHANGED"
        );
    }

    /// A venue execd did not open states no blockers: its prerequisites are not judged (never
    /// MET), with the code it was not opened for; an old file of an opened venue is STALE.
    #[test]
    fn a_closed_venue_is_not_judged_and_an_old_file_is_stale() {
        let closed = json!({"account_id": "KR-LIVE-1", "state": "DISABLED",
            "reason_code": "LIVE_CLIENT_ABSENT", "approval": "OFF", "on_blockers": []});
        let row = account_row(&decl(), &loaded(closed, NOW), NOW);
        assert_eq!(row["reason_code"], "LIVE_CLIENT_ABSENT");
        for p in row["prerequisites"].as_array().unwrap() {
            assert_eq!(p["state"], "NOT_JUDGED", "{p}");
            assert!(p["blank_reason"].as_str().unwrap().contains("열리지 않음"));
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
}
