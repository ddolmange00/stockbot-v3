//! `ui.safety.v1` from the Rust runner's own state (plan/UI.md §14 · §16).
//!
//! [`super::models::safety`] is the legacy builder (pinned by the Python-parity goldens): its
//! `kill`, `entry` and their alerts read the retired Python runner's files
//! (`data/state/kill_switch.json`, `entry_pause.json`) and its `runner` the retired
//! `.run/trade_runner.pid`. The published model never carries those: [`apply_runtime`] runs on
//! every tick after the legacy builder and replaces them with what the Rust runner itself reads.
//!
//! * **Same tables, same reader.** Each account's control is
//!   [`ControlView`](super::runtime::read::ControlView) — `service::durable::control::account_control`,
//!   the reader `kill_view` wraps for every new-risk gate (`composition/runner.rs` "kill …, paused
//!   …" new-risk block, `execution/view.rs` `KillView::blocks_new_risk`). The rows are
//!   `runtime.sqlite` `kill_switch` + `human_account_control`, read through the §16 adapter
//!   ([`super::runtime::read`]: read-only, generation-checked).
//! * **Per account, per market, per venue.** The runner keeps one control per account and an
//!   account belongs to one market (`execution_accounts.market`); `kill.accounts[]` /
//!   `entry.accounts[]` list each with its venue ([`RuntimeRead::venue`]: `KIS_PAPER`,
//!   `LIMITED_LIVE`, … from the account's own orders, its declaration or the deployment's
//!   heartbeat, never from its name). The headline `kill.active` / `entry.paused` is the **order
//!   accounts'** (`scope: "ORDER_ACCOUNTS"`): every account the deployment declares `paper`
//!   (KIS 모의투자) or `live` (Toss) — there is no Shadow account (정민님 2026-10-21); a deployment
//!   that declares none has each market's default account ([`RuntimeRead::select_account`]). Any
//!   other account in the same `runtime.sqlite` (a retired Shadow account's rows) is never folded
//!   into it — it is its own row and its own `other_venues[]` entry (and its own alert code).
//! * **Fail-safe as the runner reads it.** An account whose control rows cannot be trusted is
//!   `UNREADABLE`: the runner treats it as killed **and** paused (`kill_view` →
//!   `(KillView::Unreadable, true)`, `STRATEGY.md` §8 판독불가 = ACTIVE), so it shows as such. A
//!   database the desk itself cannot open at the generation it reads (missing, older, newer) is
//!   not a runner fact at all: the headline is `null` with the reason — never `false`.
//! * **Liveness.** `runner` stays the supervisor judgement [`super::runtime::apply_runner`] puts
//!   there (stockctl health documents); `runner.heartbeats[]` adds each deployment's own
//!   `runtime_heartbeat` row and its freshness (the runtime writes it once a second) with the
//!   venue its execution mode names (`SHADOW`, `KIS_PAPER`), so both facts are on screen side by
//!   side.
//! * **Alerts.** The legacy `KILL_SWITCH_ON` / `ENTRY_PAUSED` (from the retired files) are dropped;
//!   `KILL_SWITCH_ON:<market>` (critical) and `ENTRY_PAUSED:<market>` (info, a pause without a
//!   kill) come from the runner's rows — `…:<market>:<venue>` for an account outside the
//!   headline's scope. A kill's onset is the row's `engaged_at_unix_s`
//!   (`PRODUCER`); the runner stores no pause start, so a pause's onset is the control row's last
//!   write (`CONTROL_UPDATED_AT`); an unreadable control has none (`id`, `onset` `null`).

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use super::blank;
use super::models::{ModelOutput, alert_id};
use super::runtime::read::{Account, Control, ControlView, RuntimeFacts};
use super::runtime::{self, RuntimeRead, Venue, display};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;

/// `kill.source` / `entry.source` when the runner's state was asked.
pub const SOURCE: &str = "RUST_RUNTIME";
/// `kill.scope` / `entry.scope`: the headline is the declared order accounts'.
pub const SCOPE: &str = "ORDER_ACCOUNTS";
/// `kill.source` / `entry.source` without a configured deployment.
pub const NOT_CONFIGURED: &str = "NOT_CONFIGURED";
/// The legacy alert codes the retired control files raised.
const LEGACY_ALERTS: [&str; 2] = ["KILL_SWITCH_ON", "ENTRY_PAUSED"];
/// The legacy importer's names of the retired runner's files (`source.files[].name`): the control
/// files, the PID file and the watchdog stamp/ledger.
const LEGACY_FILES: [&str; 5] = [
    "kill_switch",
    "entry_pause",
    "runner_pid",
    "runner_watchdog_stamp",
    "runner_watchdog_ledger",
];

const NOT_CONFIGURED_REASON: &str = "러너 상태 폴더가 지정되지 않음(stock-surface serve --runtime-state) — 러너의 킬·진입 정지를 읽을 수 없음(구 Python 파일은 퇴역해 읽지 않음)";

fn ns_text(ns: i64) -> Option<String> {
    rfc3339_micros(ns.div_euclid(1_000))
}

fn market_word(market: Option<&str>) -> &'static str {
    match market {
        Some("KR") => "국장",
        Some("US") => "미장",
        Some(_) => "KR·US 밖 시장 코드",
        None => "시장 칸 없음(계좌 행 없음)",
    }
}

/// One account's control as the runner reads it.
struct AccountControl<'a> {
    state_dir: String,
    account_id: &'a str,
    market: Option<&'a str>,
    view: &'a ControlView,
    rows: Option<&'a Control>,
    /// What the stored facts say the account trades through.
    venue: Venue,
    /// Whether it is an order account (the headline's scope).
    order_account: bool,
}

impl AccountControl<'_> {
    /// The kill row: `(engaged, reason, actor, engaged_at_unix_s)`.
    fn kill_row(&self) -> Option<&(bool, String, String, i64)> {
        self.rows.and_then(|rows| rows.kill.as_ref())
    }

    /// `human_account_control.updated_at_ns`.
    fn updated_at_ns(&self) -> Option<i64> {
        self.rows.and_then(|rows| rows.human.map(|human| human.3))
    }

    /// Whether the runner refuses new risk on the kill (`KillView::blocks_new_risk`).
    fn killed(&self) -> bool {
        matches!(
            self.view,
            ControlView::Unreadable(_)
                | ControlView::Read {
                    kill_engaged: true,
                    ..
                }
        )
    }

    /// Whether the runner reads a pause (`kill_view`: unreadable = paused).
    fn paused(&self) -> bool {
        matches!(
            self.view,
            ControlView::Unreadable(_) | ControlView::Read { paused: true, .. }
        )
    }

    fn label(&self) -> String {
        let venue = match self.venue.kind {
            "KIS_PAPER" => "(모의투자)",
            "LIMITED_LIVE" | "PRODUCTION_LIVE" | "LIVE_DRY_RUN" => "(실거래)",
            "SHADOW" => "(퇴역한 Shadow 장부)",
            _ => "(실행 장소 판정 안 됨)",
        };
        format!(
            "{} 계좌 {}{venue}",
            market_word(self.market),
            self.account_id
        )
    }

    /// The fields every account row carries about its market and venue.
    fn venue_fields(&self, map: &mut Map<String, Value>) {
        map.insert(
            "market_blank_reason".into(),
            json!(self.market.is_none().then(|| blank::unjudgeable(
                "계좌 행(execution_accounts) 없음 — 제어 행만 있어 시장 칸을 채우지 못함",
                "runtime.sqlite execution_accounts",
                "행 없음",
            ))),
        );
        map.insert("venue_kind".into(), json!(self.venue.kind));
        map.insert(
            "execution_mode".into(),
            json!(self.venue.execution_mode.as_deref()),
        );
        map.insert("order_account".into(), json!(self.order_account));
        map.insert(
            "venue_blank_reason".into(),
            json!(self.venue.reason.as_deref()),
        );
        map.insert(
            "execution_mode_blank_reason".into(),
            json!(
                self.venue
                    .reason
                    .as_deref()
                    .filter(|_| self.venue.execution_mode.is_none())
            ),
        );
    }

    fn kill_json(&self) -> Value {
        let unreadable = match self.view {
            ControlView::Unreadable(why) => Some(why.as_str()),
            _ => None,
        };
        let row = self.kill_row().filter(|_| unreadable.is_none());
        let mut out = json!({
            "state_dir": self.state_dir,
            "account_id": self.account_id,
            "market": self.market,
            "state": self.view.code(),
            "engaged": match self.view {
                ControlView::Unreadable(_) => Value::Null,
                ControlView::Absent => json!(false),
                ControlView::Read { kill_engaged, .. } => json!(kill_engaged),
            },
            "blocks_new_risk": self.killed(),
            // Lead 46 2026-10-13: the scoped kills engaged under the account —
            // shown only; they are engaged and released through stockctl.
            "scopes": self
                .rows
                .map(|rows| {
                    rows.scopes
                        .iter()
                        .map(|(scope, reason, actor, at)| {
                            json!({
                                "scope": scope,
                                "reason": reason,
                                "actor": actor,
                                "engaged_at": at.checked_mul(1_000_000).and_then(rfc3339_micros),
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            "reason": row.map(|row| row.1.clone()),
            "actor": row.map(|row| row.2.clone()),
            "engaged_at": row
                .filter(|row| row.0)
                .and_then(|row| row.3.checked_mul(1_000_000))
                .and_then(rfc3339_micros),
            "engaged_at_blank_reason": row
                .filter(|row| !row.0)
                .map(|_| blank::not_applicable("킬 작동 아님 — 작동 시각 없음")),
            "blank_reason": match (unreadable, row) {
                (Some(why), _) => json!(format!(
                    "제어 기록 판독 불가 — 러너는 킬 작동·진입 정지로 취급(신규 진입 차단): {why}"
                )),
                (None, None) => blank::not_applicable(
                    "킬 기록 없음 — 러너는 킬 작동 아님으로 읽음(계좌 개설 상태)",
                ),
                (None, Some(_)) => Value::Null,
            },
        });
        if let Value::Object(map) = &mut out {
            self.venue_fields(map);
        }
        out
    }

    fn entry_json(&self) -> Value {
        let unreadable = match self.view {
            ControlView::Unreadable(why) => Some(why.as_str()),
            _ => None,
        };
        let mut out = json!({
            "state_dir": self.state_dir,
            "account_id": self.account_id,
            "market": self.market,
            "state": self.view.code(),
            "paused": self.paused(),
            "updated_at": self.updated_at_ns().filter(|_| unreadable.is_none()).and_then(ns_text),
            "blank_reason": match (unreadable, self.view) {
                (Some(why), _) => Some(format!(
                    "제어 기록 판독 불가 — 러너는 진입 정지로 취급: {why}"
                )),
                (None, ControlView::Absent) => Some("제어 기록 없음 — 러너는 정지 아님으로 읽음(계좌 개설 상태)".to_string()),
                _ => None,
            },
        });
        if let Value::Object(map) = &mut out {
            self.venue_fields(map);
        }
        out
    }
}

/// Every account control of every configured deployment, and why some cannot be stated.
struct Controls<'a> {
    configured: bool,
    accounts: Vec<AccountControl<'a>>,
    /// Deployments whose `runtime.sqlite` this desk could not read.
    unread: Vec<String>,
    /// Markets with accounts but no default account (a deployment that declares no order
    /// account), and why.
    no_default: Vec<String>,
}

impl<'a> Controls<'a> {
    fn of(read: &'a RuntimeRead) -> Controls<'a> {
        let mut accounts = Vec::new();
        let mut unread = Vec::new();
        let declared = |id: &str| {
            read.instruments.paper_decl(id).is_some() || read.instruments.is_live(id)
        };
        let any_declared =
            !read.instruments.paper.is_empty() || !read.instruments.live.is_empty();
        let mut defaults: BTreeSet<(usize, &str)> = BTreeSet::new();
        let mut no_default = Vec::new();
        for market in runtime::MARKETS.iter().filter(|_| !any_declared) {
            match read.select_account(market, None) {
                Ok((index, account)) => {
                    defaults.insert((index, account.account_id.as_str()));
                }
                // A market none of whose accounts is open is not deployed here.
                Err(why)
                    if read
                        .deployments
                        .iter()
                        .filter_map(|d| d.facts.as_ref())
                        .any(|f| f.accounts.iter().any(|a| a.market == *market)) =>
                {
                    no_default.push(why);
                }
                Err(_) => {}
            }
        }
        for (index, deployment) in read.deployments.iter().enumerate() {
            let dir = deployment.state_dir.display().to_string();
            let Some(facts) = deployment.facts.as_ref() else {
                unread.push(format!(
                    "{dir}: {}",
                    deployment.runtime.reason.clone().unwrap_or_else(|| format!(
                        "{} 상태 {}",
                        runtime::read::RUNTIME_DB,
                        deployment.runtime.status.code()
                    ))
                ));
                continue;
            };
            for mut control in account_controls(&dir, facts) {
                control.venue = match facts
                    .accounts
                    .iter()
                    .find(|a| a.account_id == control.account_id)
                {
                    Some(account) => read.venue(index, account),
                    None => Venue {
                        kind: "UNKNOWN",
                        execution_mode: None,
                        source: None,
                        reason: Some(
                            "제어 행만 있고 계좌 행(execution_accounts)이 없음".to_string(),
                        ),
                    },
                };
                control.order_account = if any_declared {
                    declared(control.account_id)
                } else {
                    defaults.contains(&(index, control.account_id))
                };
                accounts.push(control);
            }
        }
        Controls {
            configured: read.config.configured(),
            accounts,
            unread,
            no_default,
        }
    }

    /// Why the headline cannot be `false` (it can still be `true`).
    fn unknown(&self) -> Option<String> {
        if !self.configured {
            return Some(NOT_CONFIGURED_REASON.to_string());
        }
        let mut reasons: Vec<String> = self
            .unread
            .iter()
            .map(|why| format!("러너 상태 DB 를 읽지 못함 — {why}"))
            .collect();
        reasons.extend(self.no_default.iter().cloned());
        if self.accounts.is_empty() && self.unread.is_empty() {
            reasons.push(
                "러너 계좌 없음 — 러너가 계좌를 연 적 없어 킬·진입 정지 행이 없음".to_string(),
            );
        } else if self.unread.is_empty() && !self.accounts.iter().any(|a| a.order_account) {
            reasons.push(
                "주문 계좌(모의 · 실거래) 없음 — 이 화면의 킬·진입 정지 기준 계좌를 정할 수 없음"
                    .to_string(),
            );
        }
        (!reasons.is_empty()).then(|| reasons.join(" · "))
    }

    fn source(&self) -> &'static str {
        if self.configured {
            SOURCE
        } else {
            NOT_CONFIGURED
        }
    }

    /// The accounts outside the headline's scope by venue: `[{venue_kind, <flag>, account_ids}]`.
    fn other_venues(&self, flag: &str, on: impl Fn(&AccountControl<'_>) -> bool) -> Value {
        let mut venues: Vec<(&str, bool, Vec<&str>)> = Vec::new();
        for account in self.accounts.iter().filter(|a| !a.order_account) {
            match venues
                .iter_mut()
                .find(|(kind, _, _)| *kind == account.venue.kind)
            {
                Some((_, any, ids)) => {
                    *any |= on(account);
                    ids.push(account.account_id);
                }
                None => venues.push((account.venue.kind, on(account), vec![account.account_id])),
            }
        }
        Value::Array(
            venues
                .into_iter()
                .map(|(kind, any, ids)| json!({"venue_kind": kind, flag: any, "account_ids": ids}))
                .collect(),
        )
    }

    fn kill_json(&self) -> Value {
        let killed: Vec<&AccountControl<'_>> = self
            .accounts
            .iter()
            .filter(|a| a.order_account && a.killed())
            .collect();
        let unknown = self.unknown();
        let active = if !killed.is_empty() {
            json!(true)
        } else if unknown.is_some() {
            Value::Null
        } else {
            json!(false)
        };
        let reason = (!killed.is_empty()).then(|| {
            killed
                .iter()
                .map(|a| match (a.view, a.kill_row()) {
                    (ControlView::Unreadable(_), _) => {
                        format!("{}: 제어 기록 판독 불가(러너는 킬로 취급)", a.label())
                    }
                    (_, Some(row)) => format!("{}: {}", a.label(), row.1),
                    (_, None) => format!("{}: 사유 없음", a.label()),
                })
                .collect::<Vec<_>>()
                .join(" · ")
        });
        let reason_blank = (reason.is_none() && unknown.is_none())
            .then(|| blank::not_applicable("킬 작동 아님 — 킬 사유 없음"));
        let mut blank: Vec<String> = Vec::new();
        if let Some(why) = &unknown {
            blank.push(why.clone());
        }
        json!({
            "source": self.source(),
            "scope": SCOPE,
            "active": active,
            "reason": reason,
            "reason_blank_reason": reason_blank,
            "accounts": self.accounts.iter().map(AccountControl::kill_json).collect::<Vec<_>>(),
            "other_venues": self.other_venues("active", |a: &AccountControl<'_>| a.killed()),
            "blank_reason": (!blank.is_empty()).then(|| blank.join(" · ")),
        })
    }

    fn entry_json(&self) -> Value {
        let paused: Vec<&AccountControl<'_>> = self
            .accounts
            .iter()
            .filter(|a| a.order_account && a.paused())
            .collect();
        let unknown = self.unknown();
        let value = if !paused.is_empty() {
            json!(true)
        } else if unknown.is_some() {
            Value::Null
        } else {
            json!(false)
        };
        // The runner stores neither a pause reason nor its start: with a pause the row's
        // reason below says so, without one they do not apply.
        let not_paused = (paused.is_empty() && unknown.is_none())
            .then(|| blank::not_applicable("진입 정지 아님 — 정지 사유·시작 시각 없음"));
        let mut blank: Vec<String> = Vec::new();
        if let Some(why) = &unknown {
            blank.push(why.clone());
        }
        if !paused.is_empty() {
            blank.push(format!(
                "진입 정지 계좌 {} — 러너 제어 행에는 정지 사유·시작 시각이 없음(계좌별 제어 기록 갱신 시각 = accounts[].updated_at, 사유는 운영 명령 기록)",
                paused.iter().map(|a| a.label()).collect::<Vec<_>>().join(", ")
            ));
        }
        json!({
            "source": self.source(),
            "scope": SCOPE,
            "paused": value,
            "reason": null,
            "reason_blank_reason": not_paused,
            "since": null,
            "since_blank_reason": not_paused,
            "accounts": self.accounts.iter().map(AccountControl::entry_json).collect::<Vec<_>>(),
            "other_venues": self.other_venues("paused", |a: &AccountControl<'_>| a.paused()),
            "blank_reason": (!blank.is_empty()).then(|| blank.join(" · ")),
        })
    }

    /// `KILL_SWITCH_ON:<market>` per killed account, `ENTRY_PAUSED:<market>` per paused account
    /// whose kill is off.
    fn alerts(&self) -> Vec<Value> {
        let mut out = Vec::new();
        for account in &self.accounts {
            let market = match (account.market.unwrap_or("UNKNOWN"), account.order_account) {
                (market, true) => market.to_string(),
                (market, false) => format!("{market}:{}", account.venue.kind),
            };
            let (code, severity, detail, onset, basis) = if account.killed() {
                let (detail, onset) = match (account.view, account.kill_row()) {
                    (ControlView::Unreadable(why), _) => (
                        format!(
                            "{} 제어 기록 판독 불가 — 러너는 킬 작동으로 취급: {why}",
                            account.label()
                        ),
                        None,
                    ),
                    (_, Some(row)) => (
                        format!("{} — {} (주체 {})", account.label(), row.1, row.2),
                        row.3.checked_mul(1_000_000),
                    ),
                    (_, None) => (account.label(), None),
                };
                (
                    format!("KILL_SWITCH_ON:{market}"),
                    "critical",
                    detail,
                    onset,
                    "PRODUCER",
                )
            } else if account.paused() {
                (
                    format!("ENTRY_PAUSED:{market}"),
                    "info",
                    format!("{} 신규 진입 정지", account.label()),
                    account.updated_at_ns().map(|ns| ns.div_euclid(1_000)),
                    "CONTROL_UPDATED_AT",
                )
            } else {
                continue;
            };
            let onset_at = onset.and_then(rfc3339_micros);
            let onset_blank = match (&onset_at, account.view) {
                (Some(_), _) => Value::Null,
                (None, ControlView::Unreadable(why)) => blank::error(
                    "제어 기록 판독 불가 — 경보 시작 시각을 읽지 못함",
                    "runtime.sqlite kill_switch · human_account_control",
                    why,
                    None,
                ),
                (None, _) => blank::unjudgeable(
                    "제어 행에 시각이 없어 경보 시작 시각 없음",
                    "runtime.sqlite kill_switch · human_account_control",
                    "시각 없음",
                ),
            };
            out.push(json!({
                "id": onset_at.as_deref().map(|at| alert_id(&format!("{code}|{}", account.account_id), at)),
                "code": code,
                "severity": severity,
                "detail": detail,
                "onset": onset_at,
                "onset_basis": onset_at.as_ref().map(|_| basis),
                "as_of": onset_at,
                "blank_reason": onset_blank,
            }));
        }
        out
    }
}

/// The accounts of one readable deployment: every opened account and every account a control
/// row names (the adapter's `control_views` keys), each with its market when opened.
fn account_controls<'a>(dir: &str, facts: &'a RuntimeFacts) -> Vec<AccountControl<'a>> {
    let opened =
        |id: &str| -> Option<&'a Account> { facts.accounts.iter().find(|a| a.account_id == id) };
    let mut ids: BTreeSet<&'a str> = facts
        .accounts
        .iter()
        .map(|a| a.account_id.as_str())
        .collect();
    ids.extend(facts.control_views.keys().map(String::as_str));
    ids.into_iter()
        .filter_map(|id| {
            let view = facts.control_views.get(id)?;
            Some(AccountControl {
                state_dir: dir.to_string(),
                account_id: id,
                market: opened(id).map(|a| a.market.as_str()),
                view,
                rows: facts.controls.get(id),
                venue: Venue {
                    kind: "UNKNOWN",
                    execution_mode: None,
                    source: None,
                    reason: None,
                },
                order_account: false,
            })
        })
        .collect()
}

/// Each configured deployment's `runtime_heartbeat` (or why it cannot be read).
fn heartbeats(read: &RuntimeRead) -> Vec<Value> {
    let now_ns = read.now_us.saturating_mul(1_000);
    read.deployments
        .iter()
        .map(|deployment| {
            let dir = deployment.state_dir.display().to_string();
            match deployment.facts.as_ref() {
                Some(facts) => {
                    let mut beat = display::heartbeat_json(&dir, facts.heartbeat.as_ref(), now_ns);
                    // The venue the heartbeat's execution mode names.
                    if let Value::Object(map) = &mut beat {
                        map.insert(
                            "venue_kind".into(),
                            json!(facts.heartbeat.as_ref().map(|h| runtime::venue_kind(&h.execution_mode))),
                        );
                    }
                    beat
                }
                None => json!({
                    "state_dir": dir, "writer": null, "pid": null, "sequence": null,
                    "execution_mode": null, "venue_kind": null, "phase": null, "sent_at": null, "age_sec": null,
                    "status": if deployment.runtime.status == SourceStatus::Missing { "MISSING" } else { "UNREADABLE" },
                    "blank_reason": format!(
                        "러너 상태 DB 를 읽지 못함 — {}",
                        deployment.runtime.reason.clone().unwrap_or_else(|| deployment.runtime.status.code().to_string())
                    ),
                }),
            }
        })
        .collect()
}

/// Puts the Rust runner's liveness ([`runtime::apply_runner`]), kill switch, entry pause and their
/// alerts on the legacy-built `ui.safety.v1` (module doc).
pub fn apply_runtime(safety: &mut ModelOutput, read: &RuntimeRead) {
    runtime::apply_runner(safety, read);
    let controls = Controls::of(read);
    let configured = controls.configured;
    let Value::Object(data) = &mut safety.data else {
        return;
    };
    data.insert("kill".into(), controls.kill_json());
    data.insert("entry".into(), controls.entry_json());
    match data.get_mut("runner") {
        Some(Value::Object(runner)) if configured => {
            runner.insert("heartbeats".into(), Value::Array(heartbeats(read)));
        }
        Some(Value::Object(runner)) => {
            // The legacy PID judgement is about the retired Python runner, not the Rust one.
            let mut blank = Map::new();
            for key in [
                "alive",
                "pid",
                "last_check_at",
                "heartbeat_age_sec",
                "watchdog_verdict",
            ] {
                blank.insert(key.into(), Value::Null);
            }
            blank.insert("source".into(), json!(NOT_CONFIGURED));
            blank.insert("heartbeats".into(), json!([]));
            blank.insert(
                "blank_reason".into(),
                json!("러너 상태 폴더가 지정되지 않음(stock-surface serve --runtime-state) — Rust 러너 생존을 읽을 수 없음(구 Python 러너 PID 파일은 퇴역해 판정에 쓰지 않음)"),
            );
            *runner = blank;
        }
        _ => {}
    }
    if let Some(Value::Array(alerts)) = data.get_mut("alerts") {
        alerts.retain(|alert| {
            !alert
                .get("code")
                .and_then(Value::as_str)
                .is_some_and(|code| LEGACY_ALERTS.contains(&code))
        });
        alerts.extend(controls.alerts());
    }
    // Neither the retired control files nor the retired runner's PID file and
    // watchdog are a source of this model any more.
    safety
        .files
        .retain(|file| !LEGACY_FILES.contains(&file.name));
    if configured {
        safety.files.extend(
            read.files()
                .into_iter()
                .filter(|file| file.name == "runtime_db"),
        );
    }
}
