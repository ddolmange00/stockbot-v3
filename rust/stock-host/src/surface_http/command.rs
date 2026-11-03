//! Operator commands of `stock-surface serve` — plan/UI.md §22 (stage 8,
//! P-11 `ui.human_command.v1`).
//!
//! | route | answer |
//! |---|---|
//! | `GET /api/v1/commands` | `ui.human_command.v1`: which operator commands the runtime's own state allows now, each target's revision, the anti-CSRF token, the newest receipts |
//! | `POST /api/v1/commands` | one operator command forwarded to the audited human path: `202` + receipt (`SENDING`), or `200` + the first verdict for an id already asked |
//! | `GET /api/v1/commands/receipt?id=` | `ui.human_command_receipt.v1`: where that command is now (the ledger's state) |
//!
//! # Authority — nothing here is a second one
//!
//! * **The ledger decides.** A command is handed to the same audited path
//!   `stockctl drain|stop|reconcile` uses: a `HumanSubmission` on the stdin of
//!   `stock-human` ([`StockHumanDoor`]), which makes it durable in
//!   `human.sqlite`, reads the runtime's revision and dispatches it over the
//!   runtime's human pipe, authenticated by the Windows principal of this
//!   process (the pipe accepts only the deployment's operator SID). TTL,
//!   revision (IN-0037: a brake passes a moved revision and the waiver is
//!   recorded), actor binding and the runtime's own refusal are the
//!   `stock-surface` kernel's and the runtime's — this module re-implements
//!   none of them and reports what the ledger wrote.
//! * **Each order account's 자동매매 ON / OFF, the platform's shutdowns and a
//!   person's orders on the order accounts (§9-3 / §9-6) only.** The order
//!   accounts are the deployment's declared `paper` (KIS 모의투자) and `live`
//!   (Toss) accounts the pipe serves — there is no Shadow account (정민님
//!   2026-10-21). [`OFFERED`] is four risk-reducing kinds (pause new risk,
//!   request a reconcile, drain, stop), the two risk-increasing manual
//!   releases `STRATEGY.md` §8 asks for (`KILL_RELEASE`, `RESUME_NEW_RISK`),
//!   and a declared live account's ON and OFF (`STAGE-BOUNDARIES.md` §9-2):
//!   `LIVE_ENABLE`, a risk increase, and `LIVE_DISABLE`, a brake — both
//!   addressed to a `[[live]]` account the pipe serves. An account's one
//!   switch (정민님 2026-10-21) is OFF = `PAUSE_NEW_RISK` (a live account's
//!   `LIVE_DISABLE`), ON = `KILL_RELEASE` while its kill is engaged, then
//!   `RESUME_NEW_RISK` (a live account's `LIVE_ENABLE` while it is OFF) —
//!   `RESUME_NEW_RISK` is offered whether or not the account is paused, since
//!   it also acknowledges the runtime's daily loss hold. The kill switch itself
//!   is engaged by the runtime and `stockctl` only, never from the desk. A
//!   risk increase carries all five `IMP-60` §4 axes (the operator's read of
//!   the revision, that revision, the operator's confirmation, the approval,
//!   and — attached by `stock-human` from the OS — the authenticated actor) and
//!   is refused here already when the target's revision is not the one the
//!   operator saw (the ledger refuses it again: no stale pass for a risk
//!   increase). An ON is also held back while the live execd's status file
//!   refuses it, read deny-only through the runtime's own reader
//!   ([`crate::live_on::refusal`]) so the button and the runtime's refusal
//!   never disagree; the runtime reads the file again when it applies the ON.
//!   A held lot's `STOP_RAISE` (`STAGE-BOUNDARIES.md` §9-3) is a brake on that
//!   lot, addressed to the order account that holds it ([`ON_ORDER_ACCOUNTS`]):
//!   its new stop alone, at the market's price scale — raise-only is the
//!   runner's to judge, and a moved revision passes it as it passes every brake.
//!   `ORDER_CANCEL` and `ORDER_MODIFY` (§9-3 U8, de 78079c97a) name a person's
//!   working order (`ORDER:<intent>`) and the order account that holds it; both
//!   are risk increases — all five axes, the account's control revision the
//!   operator saw, offered only while the runtime is confirmed running
//!   ([`release_block`]). The runtime takes only a person's working order.
//!   A person's `NEW_ENTRY` (the order account itself, `SYSTEM:<account>`, at
//!   its control revision) and `ADD` (`POSITION:<lot>`, at the lot's
//!   `state_revision` — checked here against `open_positions` as the runtime
//!   reads it) are risk increases on the same terms; `REDUCE` and `EXIT` on a
//!   lot are protective: a moved revision passes them and nothing but control
//!   rows the runtime cannot read holds them back — never a kill, a pause, an
//!   OFF live account or the runtime's health (`AGENTS.md` §2). Every order is
//!   addressed to an order account the pipe serves ([`ON_ORDER_ACCOUNTS`]) and
//!   goes through the runtime and execd's preflight like any other. No mode,
//!   env or configuration change can be expressed in a request body.
//! * **Browser safety.** Every request already names a loopback `Host`
//!   (`server::loopback_host`). A POST must also carry `Origin` equal to
//!   `http://<Host>` (the page this server served — exact same origin), an
//!   `application/json` body (a cross-site form cannot send one without a CORS
//!   preflight, which this server never answers), the per-process token a
//!   same-origin GET hands out in `X-Desk-Token`, and at most [`BODY_MAX`]
//!   bytes; [`RATE_MAX`] per [`RATE_WINDOW`], one command in flight. The
//!   connection's owning process must be the operator's ([`Gate::check_peer`]),
//!   or — with `--tailnet-operator` — the Tailscale daemon carrying that
//!   person's `Tailscale-User-Login` from another tailnet device, under the
//!   `https://<--allow-host name>` origin ([`judge_peer`]); such a command's
//!   reason line and receipt carry `via: tailscale:<login>`.
//! * **Idempotent.** The client names the command id (`desk-…`); the same id
//!   with the same request answers the first verdict and sends nothing again,
//!   the same id with anything else is `409`.
//! * **Not running is an answer.** A shutdown without a live supervisor, or a
//!   release while the runtime is not confirmed running, answers
//!   `503 NOT_RUNNING` — the desk starts no process; the commander center starts
//!   the stack. A brake is never held back by that reading (it is a notice).
//!
//! What the runtime's contract has no field for — the operator's reason — is
//! appended to [`REASONS_FILE`] beside `human.sqlite` *before* the command is
//! forwarded (a command is never sent without its reason on disk), keyed by
//! command id. It annotates the ledger; it decides nothing.

use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{ConnectInfo, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_surface::{
    AccountId, ActorId, CommandId, CommandOutcome, CommandRecord, EntityId, EntityKind, EntityRef,
    HumanCommand, HumanCommandKind, HumanPayload, PayloadValue, RiskApproval, RiskIncreasing,
    RiskReducing,
};

use super::analysis::order_preview::sizing::{self, Basis};
use super::analysis::order_preview::{
    DESK_ORDER_MARKET_REMOVED, basis_of, capacity, collector_quote, reservation,
};
use super::blank;
use super::command_handoff::HandoffReader;
use super::envelope::{Effort, Published, SourceFile};
use super::materializer::{Store, now_us};
use super::runtime::read::{self, ControlView, HealthDocs};
use super::runtime::{RuntimeRead, runner_facts};
use super::server::{AppState, json_error, respond};
use crate::human::{HumanSubmission, read_recent, read_record};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
use stock_runtime::human::{HumanOrderType, HumanSide, OrderControl};

/// `GET /api/v1/commands`.
pub const MODEL: &str = "ui.human_command.v1";
/// `GET /api/v1/commands/receipt` and the POST answer.
pub const RECEIPT_MODEL: &str = "ui.human_command_receipt.v1";
/// `source.kind` of both: the runtime's state directory.
const SOURCE_KIND: &str = "RUNTIME";
/// The anti-CSRF header.
pub const TOKEN_HEADER: &str = "x-desk-token";
/// Largest POST body.
pub const BODY_MAX: usize = 4096;
/// POSTs (past the origin, type and token checks) allowed per [`RATE_WINDOW`].
pub const RATE_MAX: usize = 10;
/// The rate window.
pub const RATE_WINDOW: Duration = Duration::from_secs(60);
/// A command's authority window — the same minute `stockctl` gives its own.
pub const COMMAND_TTL_NS: i64 = 60_000_000_000;
/// Longest reason, in characters.
pub const REASON_MAX_CHARS: usize = 500;
/// The operator's reasons, one JSON line per asked command, beside `human.sqlite`.
pub const REASONS_FILE: &str = "desk_command_reasons.jsonl";
/// Receipts `GET /api/v1/commands` lists.
pub const HISTORY: usize = 20;
/// The id prefix of a desk command (stockctl's are `stockctl-…`).
pub const ID_PREFIX: &str = "desk-";
/// A person's limit that crosses the market's best quote by the window's threshold, or whose
/// distance from it cannot be measured, sent without the window's second confirmation
/// (`confirm_deviation`, lead T2.6 follow-up item 2) — `check_limit`.
pub const DESK_ORDER_CONFIRM_REQUIRED: &str = "DESK_ORDER_CONFIRM_REQUIRED";
/// An `ORDER_MODIFY` of an order that is no working `LIMIT` order of this runtime — a `MARKET`
/// one, or one whose type the door cannot read (lead T2.6 follow-up: a correction is a cancel and
/// a new order of the same type, so it must never make a new `MARKET` order) — `check_limit`.
pub const DESK_ORDER_MODIFY_NOT_LIMIT: &str = "DESK_ORDER_MODIFY_NOT_LIMIT";
/// A ticket's legs or lines the door cannot hand on (owner ticket design 2026-10-19): too many or
/// too few, sent beside the single-line form they replace, or a leg beside the order's own price,
/// shares or sizing basis — `ticket_entries`.
pub const DESK_TICKET_LINES_INVALID: &str = "DESK_TICKET_LINES_INVALID";
/// How long one `stock-human` run may take before it is stopped.
#[cfg(windows)]
/// Two exchanges of `human_ipc` `EXCHANGE_DEADLINE` (24 s) and a margin, inside the command's
/// minute of authority ([`COMMAND_TTL_NS`]) — RUNNER-LOOP-1020.
const DOOR_TIMEOUT: Duration = Duration::from_secs(55);
/// Door answers and failures kept for their receipts.
const KEPT: usize = 64;

const PAUSE_NEW_RISK: HumanCommandKind = HumanCommandKind::RiskReducing(RiskReducing::PauseNewRisk);
const REQUEST_RECONCILE: HumanCommandKind =
    HumanCommandKind::RiskReducing(RiskReducing::RequestReconcile);
const DRAIN: HumanCommandKind = HumanCommandKind::RiskReducing(RiskReducing::Drain);
const STOP: HumanCommandKind = HumanCommandKind::RiskReducing(RiskReducing::Stop);
const KILL_RELEASE: HumanCommandKind =
    HumanCommandKind::RiskIncreasing(RiskIncreasing::KillRelease);
const RESUME_NEW_RISK: HumanCommandKind =
    HumanCommandKind::RiskIncreasing(RiskIncreasing::ResumeNewRisk);
const LIVE_ENABLE: HumanCommandKind = HumanCommandKind::RiskIncreasing(RiskIncreasing::LiveEnable);
const LIVE_DISABLE: HumanCommandKind = HumanCommandKind::RiskReducing(RiskReducing::LiveDisable);
const STOP_RAISE: HumanCommandKind = HumanCommandKind::RiskReducing(RiskReducing::StopRaise);
const TP_LINE: HumanCommandKind = HumanCommandKind::RiskReducing(RiskReducing::TpLine);
const LOT_LINES: HumanCommandKind = HumanCommandKind::RiskReducing(RiskReducing::LotLines);
const ORDER_CANCEL: HumanCommandKind =
    HumanCommandKind::RiskIncreasing(RiskIncreasing::OrderCancel);
const ORDER_MODIFY: HumanCommandKind =
    HumanCommandKind::RiskIncreasing(RiskIncreasing::OrderModify);
const NEW_ENTRY: HumanCommandKind = HumanCommandKind::RiskIncreasing(RiskIncreasing::NewEntry);
const ADD: HumanCommandKind = HumanCommandKind::RiskIncreasing(RiskIncreasing::Add);
const REDUCE: HumanCommandKind = HumanCommandKind::RiskReducing(RiskReducing::Reduce);
const EXIT: HumanCommandKind = HumanCommandKind::RiskReducing(RiskReducing::Exit);

/// The only kinds a POST may name: four brakes (never the kill switch — the
/// runtime's and `stockctl`'s, 정민님 2026-10-21), the two manual releases, a
/// live account's ON / OFF and a person's orders — a held lot's stop raise,
/// take-profit line and ticket lines, the cancel / correction of their order, a
/// new entry, an add, a reduction and an exit (IMP-60 §4 — the risk increases
/// with every axis, the brakes with an actor).
pub const OFFERED: [HumanCommandKind; 17] = [
    PAUSE_NEW_RISK,
    REQUEST_RECONCILE,
    DRAIN,
    STOP,
    KILL_RELEASE,
    RESUME_NEW_RISK,
    LIVE_ENABLE,
    LIVE_DISABLE,
    STOP_RAISE,
    ORDER_CANCEL,
    ORDER_MODIFY,
    NEW_ENTRY,
    ADD,
    REDUCE,
    EXIT,
    TP_LINE,
    LOT_LINES,
];

/// The two manual releases [`OFFERED`] holds.
const RELEASES: [HumanCommandKind; 2] = [KILL_RELEASE, RESUME_NEW_RISK];

/// The rows of an order account's 자동매매 switch (정민님 2026-10-21): OFF
/// (`PAUSE_NEW_RISK`), ON (`KILL_RELEASE` while the kill is engaged, then
/// `RESUME_NEW_RISK`), and the reconcile request — on every order account; a
/// live account adds its [`LIVE_SWITCHES`].
const ACCOUNT_SWITCH: [HumanCommandKind; 4] = [
    PAUSE_NEW_RISK,
    RESUME_NEW_RISK,
    KILL_RELEASE,
    REQUEST_RECONCILE,
];

/// Every risk-increasing kind [`OFFERED`] holds — sent only against the
/// revision the operator saw, with all five axes.
const INCREASES: [HumanCommandKind; 7] = [
    KILL_RELEASE,
    RESUME_NEW_RISK,
    LIVE_ENABLE,
    ORDER_CANCEL,
    ORDER_MODIFY,
    NEW_ENTRY,
    ADD,
];

/// A live account's ON and OFF (§9-2): addressed to a `LIVE` order account,
/// never a market's.
const LIVE_SWITCHES: [HumanCommandKind; 2] = [LIVE_ENABLE, LIVE_DISABLE];

/// The kinds [`OFFERED`] holds that are a person's orders (§9-3 / §9-6):
/// addressed to an order account — `NEW_ENTRY` names it as its `SYSTEM` target,
/// the others name the lot or the order it holds — and judged on that account
/// ([`Gate::order_block`]), never on its market's. Risk increases (the cancel,
/// the correction, a new entry, an add) on [`release_block`]'s terms; brakes
/// (the stop raise, the take-profit line, the ticket lines, a reduction, an
/// exit) held back only by control rows the runtime cannot read.
const ON_ORDER_ACCOUNTS: [HumanCommandKind; 9] = [
    STOP_RAISE,
    ORDER_CANCEL,
    ORDER_MODIFY,
    NEW_ENTRY,
    ADD,
    REDUCE,
    EXIT,
    TP_LINE,
    LOT_LINES,
];

// ── configuration ────────────────────────────────────────────────────────────

/// How this server reaches the runtime's human pipe: the deployment's own
/// `stockctl.toml` (the file `stockctl` reads) plus its state directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandConfig {
    /// The state directory (`human.sqlite`, `runtime.sqlite`, `health/`, the
    /// supervisor's owner record).
    pub state_dir: PathBuf,
    /// `--human-pipe` of the runtime.
    pub namespace: String,
    /// `--runtime-sid` of the runtime (the pipe server must be this principal).
    pub runtime_sid: String,
    /// `--human-sid`: the only principal the pipe accepts.
    pub operator_sid: String,
    /// Every `--human-account`: the accounts the pipe serves (sorted). An
    /// account command names one of them; DRAIN/STOP are platform-wide and are
    /// recorded under [`CommandConfig::platform_account`].
    pub accounts: Vec<String>,
    /// Why `order_accounts` is empty or a served account is not one of them,
    /// when that is so.
    pub order_accounts_blank_reason: Option<String>,
    /// Every account the desk may name — the deployment's declared `paper`
    /// (KIS 모의투자) then `live` (Toss) accounts (`shadow_config.v1`, the
    /// runtime's `--shadow-config`), in declaration order, kept where the pipe
    /// serves them (STAGE-BOUNDARIES §9-6). Each carries its own 자동매매 switch,
    /// judged on that account alone; a market's primary account is its first
    /// `PAPER` one.
    pub order_accounts: Vec<OrderAccount>,
    /// `stock-human.exe`.
    pub human_exe: PathBuf,
}

impl CommandConfig {
    /// Reads the human-pipe identities from the runtime arguments of
    /// `stockctl.toml` — the same values the supervisor starts the runtime
    /// with, so this server cannot be pointed at another pipe or account.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed, or a flag is missing or repeated.
    pub fn from_stockctl(state_dir: &Path, stockctl: &Path) -> Result<CommandConfig, String> {
        let text = std::fs::read_to_string(stockctl)
            .map_err(|error| format!("{}: {error}", stockctl.display()))?;
        let config = crate::supervisor::config::Config::parse(&text)
            .map_err(|error| format!("{}: {error}", stockctl.display()))?;
        let flag = |name: &str| -> Result<String, String> {
            let values: Vec<&String> = config
                .runtime_args
                .windows(2)
                .filter(|pair| pair[0] == name)
                .map(|pair| &pair[1])
                .collect();
            match values.as_slice() {
                [one] if !one.trim().is_empty() => Ok((*one).clone()),
                [] => Err(format!(
                    "{}: runtime_args 에 {name} 없음 — 러너 human pipe 가 설정되지 않은 배포",
                    stockctl.display()
                )),
                _ => Err(format!(
                    "{}: runtime_args 의 {name} 가 비었거나 둘 이상",
                    stockctl.display()
                )),
            }
        };
        let human_exe = match &config.human_exe {
            Some(path) => path.clone(),
            None => crate::supervisor::sibling_exe("stock-human.exe")
                .map_err(|error| error.to_string())?,
        };
        let mut accounts: Vec<String> = config
            .runtime_args
            .windows(2)
            .filter(|pair| pair[0] == "--human-account")
            .map(|pair| pair[1].clone())
            .collect();
        if accounts.is_empty() || accounts.iter().any(|a| a.trim().is_empty()) {
            return Err(format!(
                "{}: runtime_args 에 --human-account 가 없거나 비었음 — 러너 human pipe 가 받는 계좌가 없는 배포",
                stockctl.display()
            ));
        }
        accounts.sort();
        if accounts.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(format!(
                "{}: runtime_args 의 --human-account 가 겹침",
                stockctl.display()
            ));
        }
        let (order_accounts, order_accounts_blank_reason) = match flag("--shadow-config") {
            Ok(path) => {
                let path = PathBuf::from(path);
                let path = if path.is_relative() {
                    stockctl.parent().unwrap_or(Path::new(".")).join(path)
                } else {
                    path
                };
                deployment_accounts(&path, &accounts)?
            }
            Err(why) => (
                Vec::new(),
                Some(format!(
                    "배포 설정 인자(--shadow-config)가 없어 주문 계좌를 읽지 않음(첫 부팅 설정일 수 있음) — {why}"
                )),
            ),
        };
        Ok(CommandConfig {
            state_dir: state_dir.to_path_buf(),
            namespace: flag("--human-pipe")?,
            runtime_sid: flag("--runtime-sid")?,
            operator_sid: flag("--human-sid")?,
            accounts,
            order_accounts_blank_reason,
            order_accounts,
            human_exe,
        })
    }

    /// The `LIVE` order account `account` — declared under `live` and served
    /// by the pipe — if it is one.
    fn live_account(&self, account: &str) -> Option<&OrderAccount> {
        self.order_accounts
            .iter()
            .find(|o| o.lane == "LIVE" && o.account_id == account)
    }

    /// The order account `account`, any lane (declared and served).
    fn order_account(&self, account: &str) -> Option<&OrderAccount> {
        self.order_accounts.iter().find(|o| o.account_id == account)
    }

    /// The accounts a desk POST of `kind` may name — the `SYSTEM` target's id,
    /// or a lot's or an order's `account`: a lot's or an order's kind
    /// ([`ON_ORDER_ACCOUNTS`]) every order account (§9-6); every other kind
    /// [`Self::desk_targets`] (a live ON / OFF named on a paper account is then
    /// refused by the gate with its own sentence, [`Gate::live_block`], never as
    /// a malformed target).
    fn addressable(&self, kind: HumanCommandKind) -> Vec<String> {
        if ON_ORDER_ACCOUNTS.contains(&kind) {
            self.order_accounts
                .iter()
                .map(|o| o.account_id.clone())
                .collect()
        } else {
            self.desk_targets()
        }
    }

    /// The account DRAIN/STOP are recorded under (they act on the whole
    /// runtime whichever served account they name): the first order account
    /// (a paper one when any is declared); any served account when none is.
    fn platform_account(&self) -> Option<&str> {
        self.order_accounts
            .iter()
            .find(|o| o.lane == "PAPER")
            .or_else(|| self.order_accounts.first())
            .map(|o| o.account_id.as_str())
            .or_else(|| self.accounts.first().map(String::as_str))
    }

    /// The accounts a desk command may name: every declared order account —
    /// its 자동매매 switch is the desk's, paper and live alike (정민님
    /// 2026-10-21, reversing the 10-11 "paper brakes are `stockctl`'s only") —
    /// or every served account while none is declared (a first-boot
    /// configuration).
    pub fn desk_targets(&self) -> Vec<String> {
        if self.order_accounts.is_empty() {
            return self.accounts.clone();
        }
        self.order_accounts
            .iter()
            .map(|o| o.account_id.clone())
            .collect()
    }

    fn human_db(&self) -> PathBuf {
        self.state_dir.join("human.sqlite")
    }

    fn reasons(&self) -> PathBuf {
        self.state_dir.join(REASONS_FILE)
    }
}

/// One account a desk order may name, as the deployment declares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderAccount {
    /// `PAPER` (a KIS 모의투자 account, `paper`) or `LIVE` (a Toss account,
    /// `live` — OFF until its `LIVE_ENABLE`).
    pub lane: &'static str,
    /// `KIS_PAPER` · `TOSS`.
    pub venue: &'static str,
    /// `KR` · `US`.
    pub market: String,
    /// The internal account label.
    pub account_id: String,
    /// A `LIVE` account's ON terms, as the runtime derives them from its
    /// declaration (`local.rs`): what the live execd's status file is read
    /// against before an ON is offered ([`crate::live_on::refusal`]). `Err` =
    /// the declaration did not read (no ON is offered); `None` on the other
    /// lanes.
    pub live_terms: Option<Result<crate::live_on::LiveDeclared, String>>,
}

/// A `[[live]]` entry's ON terms, derived as the runtime derives them
/// (`local.rs` `declare_live_on`): its venue, its declaration's sha256 and its
/// cash validity — or why they do not read.
fn live_terms_of(entry: &Value) -> Result<crate::live_on::LiveDeclared, String> {
    let decl: crate::live_config::LiveVenueDecl = serde_json::from_value(entry.clone())
        .map_err(|error| format!("배포 설정의 실거래 선언을 읽지 못함 — {error}"))?;
    let declaration_sha256 = decl.declaration_sha256().ok_or_else(|| {
        "실거래 선언의 지문을 만들지 못함 — 선언의 경로가 UTF-8 이 아님".to_string()
    })?;
    let cash_validity_ns = i64::try_from(decl.cash_validity_ms)
        .ok()
        .and_then(|ms| ms.checked_mul(1_000_000))
        .ok_or_else(|| {
            format!(
                "실거래 선언의 현금 유효 시간 {}ms 가 범위 밖",
                decl.cash_validity_ms
            )
        })?;
    Ok(crate::live_on::LiveDeclared {
        venue: decl.venue,
        declaration_sha256,
        cash_validity_ns,
        market: decl.market,
    })
}

/// Every served order account, and why a served account is none.
type DeploymentAccounts = (Vec<OrderAccount>, Option<String>);

/// The order accounts of `shadow_config.v1` — its `paper` (KIS 모의투자,
/// `plan/LIVE.md` LIVE-13) then its `live` (Toss) entries, in declaration
/// order, kept where the pipe serves the account — and why any served account
/// is none of them. The file's `accounts` (the retired Shadow accounts) are
/// not read: the desk has no Shadow account (정민님 2026-10-21).
///
/// # Errors
///
/// The file cannot be read or is not JSON.
fn deployment_accounts(path: &Path, served: &[String]) -> Result<DeploymentAccounts, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let document: Value =
        serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    // deploy.rs: the pipe serves each live account after the paper ones, each
    // with its declared market.
    let mut order_accounts: Vec<OrderAccount> = Vec::new();
    for (list, lane, venue) in [("paper", "PAPER", "KIS_PAPER"), ("live", "LIVE", "TOSS")] {
        for entry in document
            .get(list)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (Some(account), Some(market)) = (
                entry.get("account_id").and_then(Value::as_str),
                entry.get("market").and_then(Value::as_str),
            ) else {
                continue;
            };
            if served.iter().any(|a| a == account)
                && !order_accounts.iter().any(|o| o.account_id == account)
            {
                order_accounts.push(OrderAccount {
                    lane,
                    venue,
                    market: market.to_string(),
                    account_id: account.to_string(),
                    live_terms: (lane == "LIVE").then(|| live_terms_of(entry)),
                });
            }
        }
    }
    let unmapped: Vec<&str> = served
        .iter()
        .filter(|a| !order_accounts.iter().any(|o| o.account_id == a.as_str()))
        .map(String::as_str)
        .collect();
    let reason = if order_accounts.is_empty() {
        Some(format!(
            "배포 설정(shadow_config)에 러너 명령 통로가 받는 주문 계좌(모의 · 실거래 선언)가 없음{}",
            if unmapped.is_empty() {
                String::new()
            } else {
                format!(" — 통로 계좌 {}", unmapped.join(", "))
            }
        ))
    } else {
        (!unmapped.is_empty()).then(|| {
            format!(
                "러너 명령 통로 계좌 {} 는 배포 설정(shadow_config)의 주문 계좌(모의 · 실거래)가 아님 — 데스크에 보이지 않음",
                unmapped.join(", ")
            )
        })
    };
    Ok((order_accounts, reason))
}

/// Takes `--stockctl-config <path>` out of the `serve` arguments (the rest
/// goes to [`super::ServeConfig::from_args`]).
///
/// # Errors
///
/// The flag without a value, or twice.
pub fn take_stockctl_flag(
    args: impl IntoIterator<Item = String>,
) -> Result<(Option<PathBuf>, Vec<String>), String> {
    let mut rest = Vec::new();
    let mut found = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--stockctl-config" {
            let value = args
                .next()
                .ok_or_else(|| "--stockctl-config requires a value".to_string())?;
            if found.replace(PathBuf::from(value)).is_some() {
                return Err("duplicate option --stockctl-config".to_string());
            }
        } else {
            rest.push(arg);
        }
    }
    Ok((found, rest))
}

/// Where the Tailscale daemon is installed by default (`tailscaled.exe`, run as LocalSystem).
pub const DEFAULT_TAILSCALED_EXE: &str = r"C:\Program Files\Tailscale\tailscaled.exe";

/// The Windows SID of LocalSystem — the account `tailscaled.exe` runs as.
const LOCAL_SYSTEM_SID: &str = "S-1-5-18";

/// The one tailnet person whose phone may send the desk's commands through `tailscale serve`
/// (정민님 2026-10-22: "테일스케일 허용"): `stock-surface serve --tailnet-operator <login>
/// [--tailscaled-exe <path>]`. Absent = only the operator's own local processes
/// ([`Gate::check_peer`]).
///
/// `tailscale serve` (v1.102.3 `ipn/ipnlocal/serve.go` `addTailscaleIdentityHeaders`) first
/// deletes any client-sent `Tailscale-User-Login`, then sets it from its own `WhoIs` of the
/// tailnet source address for a request from a user-owned tailnet node — never for a Funnel
/// request (`Tailscale-Funnel-Request: ?1` instead) or a tagged node. So the header is
/// believed only on a connection whose owning process is that daemon (the image path below,
/// running as LocalSystem).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TailnetOperator {
    /// The tailnet login (`LoginName`), lower-cased; compared ignoring ASCII case.
    login: String,
    /// The daemon's image path, as `QueryFullProcessImageNameW` reports it.
    tailscaled_exe: String,
}

impl TailnetOperator {
    /// A tailnet operator: `login` an ASCII login name with `@` (as `tailscale status --json`
    /// shows `User[..].LoginName`), `tailscaled_exe` an absolute path (default
    /// [`DEFAULT_TAILSCALED_EXE`]).
    ///
    /// # Errors
    ///
    /// The login is empty, too long, not plain ASCII or has no `@`; the path is not absolute.
    pub fn new(login: &str, tailscaled_exe: Option<&str>) -> Result<TailnetOperator, String> {
        let login = login.trim();
        let plain = !login.is_empty()
            && login.len() <= 128
            && login.contains('@')
            && login.bytes().all(|b| b.is_ascii_graphic());
        if !plain {
            return Err(format!(
                "--tailnet-operator {login}: tailnet 로그인(LoginName, 예 name@example.com)은 공백 없는 ASCII 128자 이하, '@' 포함"
            ));
        }
        let exe = tailscaled_exe.unwrap_or(DEFAULT_TAILSCALED_EXE).trim();
        let absolute =
            exe.len() > 3 && exe.as_bytes()[0].is_ascii_alphabetic() && exe[1..].starts_with(":\\");
        if !absolute {
            return Err(format!(
                "--tailscaled-exe {exe}: 드라이브부터 쓴 Windows 절대 경로(예 {DEFAULT_TAILSCALED_EXE})"
            ));
        }
        Ok(TailnetOperator {
            login: login.to_ascii_lowercase(),
            tailscaled_exe: exe.to_string(),
        })
    }

    /// The login (lower-cased).
    pub fn login(&self) -> &str {
        &self.login
    }
}

/// Takes `--tailnet-operator <login>` and `--tailscaled-exe <path>` out of the `serve`
/// arguments (the rest goes on): the tailnet operator, or `None` when not given.
///
/// # Errors
///
/// A flag without a value or twice, `--tailscaled-exe` without `--tailnet-operator`, or a
/// value [`TailnetOperator::new`] refuses.
pub fn take_tailnet_flags(
    args: impl IntoIterator<Item = String>,
) -> Result<(Option<TailnetOperator>, Vec<String>), String> {
    let mut rest = Vec::new();
    let (mut login, mut exe): (Option<String>, Option<String>) = (None, None);
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let slot = match arg.as_str() {
            "--tailnet-operator" => &mut login,
            "--tailscaled-exe" => &mut exe,
            _ => {
                rest.push(arg);
                continue;
            }
        };
        let value = args
            .next()
            .ok_or_else(|| format!("{arg} requires a value"))?;
        if slot.replace(value).is_some() {
            return Err(format!("duplicate option {arg}"));
        }
    }
    match (login, exe) {
        (None, None) => Ok((None, rest)),
        (None, Some(_)) => Err("--tailscaled-exe needs --tailnet-operator".to_string()),
        (Some(login), exe) => Ok((Some(TailnetOperator::new(&login, exe.as_deref())?), rest)),
    }
}

// ── the door to the audited path ─────────────────────────────────────────────

/// The one way a command leaves this server.
pub trait HumanDoor: Send + Sync {
    /// The OS principal commands are authenticated as (every command's
    /// `actor`: the human pipe binds the actor to its peer).
    ///
    /// # Errors
    ///
    /// Why no principal can be established here.
    fn principal(&self) -> Result<String, String>;

    /// Hands one submission to the audited path and returns the record the
    /// ledger holds afterwards.
    ///
    /// # Errors
    ///
    /// Why the path did not finish (the ledger may still hold the command,
    /// recoverable by the next run).
    fn submit(&self, submission: &HumanSubmission) -> Result<CommandRecord, String>;
}

/// `stock-human <state-dir> <namespace> <runtime-sid>`, one submission on
/// stdin — exactly how `stockctl drain|stop|reconcile` issues its commands.
pub struct StockHumanDoor {
    #[cfg_attr(not(windows), allow(dead_code))]
    config: CommandConfig,
}

impl StockHumanDoor {
    /// The door of `config`.
    pub fn new(config: CommandConfig) -> StockHumanDoor {
        StockHumanDoor { config }
    }
}

#[cfg(windows)]
impl HumanDoor for StockHumanDoor {
    fn principal(&self) -> Result<String, String> {
        stock_ipc::windows::process_user_sid(None).map_err(|error| error.to_string())
    }

    fn submit(&self, submission: &HumanSubmission) -> Result<CommandRecord, String> {
        use std::io::Read;
        use std::process::{Command, Stdio};
        let line = serde_json::to_string(submission).map_err(|error| error.to_string())?;
        let exe = &self.config.human_exe;
        let mut child = Command::new(exe)
            .arg(&self.config.state_dir)
            .arg(&self.config.namespace)
            .arg(&self.config.runtime_sid)
            .current_dir(&self.config.state_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("{} 시작 실패 — {error}", exe.display()))?;
        {
            let mut stdin = child
                .stdin
                .take()
                .ok_or_else(|| "stock-human stdin 없음".to_string())?;
            writeln!(stdin, "{line}")
                .map_err(|error| format!("stock-human 입력 실패 — {error}"))?;
            // Closing stdin ends stock-human's loop after this one command.
        }
        let mut stdout = child.stdout.take();
        let mut stderr = child.stderr.take();
        let out = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(pipe) = stdout.as_mut() {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        });
        let err = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(pipe) = stderr.as_mut() {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        });
        let deadline = Instant::now() + DOOR_TIMEOUT;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(format!(
                        "stock-human 이 {}초 안에 끝나지 않아 멈춤 — 명령은 human.sqlite 에 남아 다음 전달 때 복구됨",
                        DOOR_TIMEOUT.as_secs()
                    ));
                }
                Err(error) => break Err(format!("stock-human 대기 실패 — {error}")),
            }
        };
        let out = out.join().unwrap_or_default();
        let err = err.join().unwrap_or_default();
        let status = status?;
        if !status.success() {
            let last = err
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("");
            let last: String = last.chars().take(300).collect();
            return Err(format!(
                "stock-human 이 끝내지 못함(종료 코드 {}) — {last}",
                status
                    .code()
                    .map_or_else(|| "없음".to_string(), |c| c.to_string())
            ));
        }
        let line = out
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .ok_or_else(|| "stock-human 이 원장 기록을 출력하지 않음".to_string())?;
        serde_json::from_str::<CommandRecord>(line)
            .map_err(|error| format!("stock-human 출력이 원장 기록이 아님 — {error}"))
    }
}

#[cfg(not(windows))]
impl HumanDoor for StockHumanDoor {
    fn principal(&self) -> Result<String, String> {
        Err(NOT_WINDOWS.to_string())
    }

    fn submit(&self, _submission: &HumanSubmission) -> Result<CommandRecord, String> {
        Err(NOT_WINDOWS.to_string())
    }
}

#[cfg(not(windows))]
const NOT_WINDOWS: &str =
    "운영 명령은 Windows 인증 파이프(stock-human)로만 보낸다 — 이 플랫폼에서는 꺼져 있음";

// ── the gate ─────────────────────────────────────────────────────────────────

struct Setup {
    config: CommandConfig,
    door: Arc<dyn HumanDoor>,
    /// The principal commands are issued as, or why commands are off.
    principal: Result<String, String>,
}

#[derive(Default)]
struct Inner {
    posts: VecDeque<Instant>,
    in_flight: Option<String>,
    failed: BTreeMap<String, String>,
    answered: BTreeMap<String, CommandRecord>,
}

/// Everything the three routes share.
pub struct Gate {
    setup: Option<Setup>,
    token: String,
    inner: Mutex<Inner>,
    /// Who owns the client end of a POST's connection.
    peer: Arc<dyn PeerIdentity>,
    /// The bound address — the server end every POST connection names.
    server: OnceLock<SocketAddr>,
    /// The tailnet operator whose device may also send commands through `tailscale serve`, if
    /// configured ([`Gate::with_tailnet`]).
    tailnet: Option<TailnetOperator>,
}

// ── who is on the other end ─────────────────────────────────────────────────

/// The OS user behind a loopback connection. The anti-CSRF token keeps a
/// browser page of another origin out; this keeps every local process that is
/// not the operator's out — they could read the token with a plain GET.
pub trait PeerIdentity: Send + Sync {
    /// The Windows user SID of the process that owns the client end `peer` of
    /// a TCP connection to `server`.
    ///
    /// # Errors
    ///
    /// Why the owner cannot be established — the POST is then refused.
    fn peer_sid(&self, peer: SocketAddr, server: SocketAddr) -> Result<String, String>;

    /// The user SID and the image path of that one process — the image is what tells the
    /// Tailscale daemon ([`TailnetOperator`]) from any other LocalSystem process. The default
    /// knows the SID only.
    ///
    /// # Errors
    ///
    /// As [`PeerIdentity::peer_sid`].
    fn peer_process(&self, peer: SocketAddr, server: SocketAddr) -> Result<PeerProcess, String> {
        Ok(PeerProcess {
            sid: self.peer_sid(peer, server)?,
            image: Err("이 확인기는 접속 프로세스의 실행 파일 경로를 읽지 않음".to_string()),
        })
    }
}

/// The process that owns the client end of a POST's connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerProcess {
    /// Its token user SID.
    pub sid: String,
    /// Its image path (`QueryFullProcessImageNameW`, Win32 form), or why it was not read.
    pub image: Result<String, String>,
}

/// The operating system's answer ([`tcp_peer_sid`], [`tcp_peer_process`]).
pub struct OsPeer;

impl PeerIdentity for OsPeer {
    fn peer_sid(&self, peer: SocketAddr, server: SocketAddr) -> Result<String, String> {
        tcp_peer_sid(peer, server)
    }

    fn peer_process(&self, peer: SocketAddr, server: SocketAddr) -> Result<PeerProcess, String> {
        tcp_peer_process(peer, server)
    }
}

/// Who a POST was accepted from ([`Gate::check_peer`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Requester {
    /// A process of the deployment's operator on this machine.
    Operator,
    /// The tailnet operator's device through `tailscale serve` ([`TailnetOperator`]).
    Tailnet {
        /// The tailnet login (lower-cased).
        login: String,
    },
}

impl Requester {
    /// How the request reached this server when not from a local operator process:
    /// `tailscale:<login>`.
    pub fn via(&self) -> Option<String> {
        match self {
            Requester::Operator => None,
            Requester::Tailnet { login } => Some(format!("tailscale:{login}")),
        }
    }

    /// The actor a desk ledger records: the OS principal, with ` via tailscale:<login>` when
    /// the request came from the tailnet.
    pub fn actor(&self, principal: &str) -> String {
        match self.via() {
            None => principal.to_string(),
            Some(via) => format!("{principal} via {via}"),
        }
    }
}

/// The refusal of a process that is not the operator's (and not the accepted tailnet path).
const NOT_OPERATOR: &str =
    "요청한 프로세스의 사용자가 배포의 운영자가 아님 — 운영 명령은 운영자 사용자의 브라우저에서만";

/// The one value of header `name`, or why there is not exactly one readable one.
fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, String> {
    let mut values = headers.get_all(name).iter();
    let Some(first) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(format!("{name} 머리글이 둘 이상"));
    }
    first
        .to_str()
        .map(|v| Some(v.trim()))
        .map_err(|_| format!("{name} 머리글이 글자가 아님"))
}

/// Who asked, judged from the connection's owning process and the request's headers — the
/// whole decision of [`Gate::check_peer`], platform-independent so it is tested everywhere.
///
/// * The operator's own process (`process.sid == operator_sid`) → [`Requester::Operator`].
/// * Otherwise only with a configured [`TailnetOperator`] and all of: the process runs as
///   LocalSystem and its image is the configured `tailscaled.exe` (no other process can set
///   the identity header the daemon strips and sets); not a Funnel request; exactly one
///   `Tailscale-User-Login` equal to the configured login ignoring ASCII case; `Origin` is
///   `https://<Host>` exactly and `proxied(origin, host)` holds (the `--allow-host` tailnet
///   name, [`super::server::proxied_same_origin`]); and one `X-Forwarded-For` (the daemon's
///   tailnet source address) that is not an address of this machine (`is_local`) — a process
///   of any local user reaching this machine's own tailnet name would otherwise arrive with the
///   operator's login (the daemon's `WhoIs` includes its own node).
///
/// # Errors
///
/// The refusal's sentence.
pub fn judge_peer(
    operator_sid: &str,
    tailnet: Option<&TailnetOperator>,
    process: &PeerProcess,
    headers: &HeaderMap,
    proxied: &dyn Fn(&str, &str) -> bool,
    is_local: &dyn Fn(std::net::IpAddr) -> Result<bool, String>,
) -> Result<Requester, String> {
    if process.sid == operator_sid {
        return Ok(Requester::Operator);
    }
    let Some(tailnet) = tailnet else {
        return Err(NOT_OPERATOR.to_string());
    };
    let refuse = |why: String| Err(format!("{NOT_OPERATOR} (tailnet 경로도 아님 — {why})"));
    if process.sid != LOCAL_SYSTEM_SID {
        return refuse("접속 프로세스가 LocalSystem 이 아님".to_string());
    }
    let image = match &process.image {
        Ok(image) => image,
        Err(why) => return refuse(format!("접속 프로세스의 실행 파일을 읽지 못함: {why}")),
    };
    if !same_windows_path(image, &tailnet.tailscaled_exe) {
        return refuse(format!(
            "접속 프로세스 {image} 가 설정된 tailscaled({})가 아님",
            tailnet.tailscaled_exe
        ));
    }
    if headers.contains_key("tailscale-funnel-request") {
        return refuse("Funnel(공개 인터넷) 요청".to_string());
    }
    let login = match single_header(headers, "tailscale-user-login") {
        Ok(Some(login)) if !login.is_empty() => login,
        Ok(_) => {
            return refuse(
                "Tailscale-User-Login 없음(Funnel·태그 노드·tailnet 밖 요청)".to_string(),
            );
        }
        Err(why) => return refuse(why),
    };
    if !login.eq_ignore_ascii_case(&tailnet.login) {
        return refuse("tailnet 사용자가 설정된 운영자 로그인이 아님".to_string());
    }
    let host = match single_header(headers, header::HOST.as_str()) {
        Ok(Some(host)) if !host.is_empty() => host,
        Ok(_) => return refuse("Host 없음".to_string()),
        Err(why) => return refuse(why),
    };
    let origin = match single_header(headers, header::ORIGIN.as_str()) {
        Ok(Some(origin)) => origin,
        Ok(None) => return refuse("Origin 없음".to_string()),
        Err(why) => return refuse(why),
    };
    if origin != format!("https://{host}") || !proxied(origin, host) {
        return refuse(format!(
            "Origin {origin} 이 허용된 tailnet 이름(--allow-host)의 https://{host} 가 아님"
        ));
    }
    let source = match single_header(headers, "x-forwarded-for") {
        Ok(Some(source)) => source,
        Ok(None) => return refuse("X-Forwarded-For 없음".to_string()),
        Err(why) => return refuse(why),
    };
    let Ok(source) = source.parse::<std::net::IpAddr>() else {
        return refuse(format!("X-Forwarded-For {source} 가 주소 하나가 아님"));
    };
    match is_local(source) {
        Ok(false) => {}
        Ok(true) => {
            return refuse(format!(
                "이 PC 자신({source})에서 tailnet 이름으로 들어온 요청 — 이 PC 에서는 http://127.0.0.1:9120 으로"
            ));
        }
        Err(why) => return refuse(format!("요청 출발 주소 {source} 를 확인하지 못함: {why}")),
    }
    Ok(Requester::Tailnet {
        login: tailnet.login.clone(),
    })
}

/// Two Windows paths name the same file as written: `\\?\` dropped, `/` as `\`, ASCII case
/// ignored (NTFS names are case-insensitive).
fn same_windows_path(a: &str, b: &str) -> bool {
    let plain = |p: &str| {
        p.trim()
            .strip_prefix(r"\\?\")
            .unwrap_or(p.trim())
            .replace('/', "\\")
            .to_ascii_lowercase()
    };
    plain(a) == plain(b)
}

/// Whether `ip` is an address of this machine: binding a UDP socket to it succeeds only then
/// (`AddrNotAvailable` otherwise).
///
/// # Errors
///
/// The bind failed for another reason.
pub fn is_local_address(ip: std::net::IpAddr) -> Result<bool, String> {
    match std::net::UdpSocket::bind(SocketAddr::new(ip, 0)) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::AddrNotAvailable => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

/// The user SID of the process owning the client end `peer` of a loopback TCP
/// connection to `server`: the connection's owner PID from the IPv4 TCP table
/// (`GetExtendedTcpTable`, `TCP_TABLE_OWNER_PID_ALL`), then that process's
/// token user (`stock_ipc::windows::process_user_sid`).
///
/// # Errors
///
/// Not IPv4, no row or more than one owner for the endpoint pair, or the
/// process cannot be opened (another user's process usually cannot).
#[cfg(windows)]
pub fn tcp_peer_sid(peer: SocketAddr, server: SocketAddr) -> Result<String, String> {
    let pid = tcp_owner_pid(peer, server)?;
    stock_ipc::windows::process_user_sid(Some(pid))
        .map_err(|error| format!("접속 프로세스(pid {pid})의 사용자를 읽지 못함 — {error}"))
}

/// Not Windows: no owner lookup, so every POST is refused.
///
/// # Errors
///
/// Always.
#[cfg(not(windows))]
pub fn tcp_peer_sid(_peer: SocketAddr, _server: SocketAddr) -> Result<String, String> {
    Err("접속 프로세스의 사용자 확인은 Windows 전용 — 이 플랫폼에서는 명령을 받지 않음".to_string())
}

/// The user SID and image path of the process owning the client end `peer` of a loopback TCP
/// connection to `server` ([`tcp_peer_sid`]'s owner, its image by
/// `QueryFullProcessImageNameW`). One handle is held across both reads, so the PID cannot name
/// another process in between.
///
/// # Errors
///
/// As [`tcp_peer_sid`]; an image that cannot be read is reported in [`PeerProcess::image`].
#[cfg(windows)]
pub fn tcp_peer_process(peer: SocketAddr, server: SocketAddr) -> Result<PeerProcess, String> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    let pid = tcp_owner_pid(peer, server)?;
    // SAFETY: a query-only handle for the OS-reported owner PID; null on failure.
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if raw.is_null() {
        return Err(format!(
            "접속 프로세스(pid {pid})를 열지 못함 — {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: OpenProcess returned this handle; it is closed once, by the OwnedHandle.
    let process = unsafe { OwnedHandle::from_raw_handle(raw) };
    let sid = stock_ipc::windows::process_user_sid(Some(pid))
        .map_err(|error| format!("접속 프로세스(pid {pid})의 사용자를 읽지 못함 — {error}"))?;
    let mut buffer = vec![0_u16; 32_768];
    let mut length = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
    // SAFETY: `buffer`/`length` describe the same live buffer; the handle is open.
    let ok = unsafe {
        QueryFullProcessImageNameW(process.as_raw_handle(), 0, buffer.as_mut_ptr(), &mut length)
    };
    let image = if ok == 0 {
        Err(format!(
            "pid {pid} 실행 파일 경로를 읽지 못함 — {}",
            std::io::Error::last_os_error()
        ))
    } else {
        let length = usize::try_from(length).unwrap_or(0).min(buffer.len());
        Ok(String::from_utf16_lossy(&buffer[..length]))
    };
    drop(process);
    Ok(PeerProcess { sid, image })
}

/// Not Windows: no owner lookup ([`tcp_peer_sid`]).
///
/// # Errors
///
/// Always.
#[cfg(not(windows))]
pub fn tcp_peer_process(_peer: SocketAddr, _server: SocketAddr) -> Result<PeerProcess, String> {
    Err("접속 프로세스 확인은 Windows 전용 — 이 플랫폼에서는 명령을 받지 않음".to_string())
}

#[cfg(windows)]
fn tcp_owner_pid(peer: SocketAddr, server: SocketAddr) -> Result<u32, String> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, TCP_TABLE_OWNER_PID_ALL,
    };
    const AF_INET: u32 = 2;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    /// `MIB_TCPROW_OWNER_PID`: six `u32` — state, local addr, local port,
    /// remote addr, remote port, owning pid — after the `u32` row count.
    const ROW: usize = 24;
    let (SocketAddr::V4(peer), SocketAddr::V4(server)) = (peer, server) else {
        return Err("IPv4 루프백 접속만 확인한다".to_string());
    };
    let mut size: u32 = 0;
    let mut buffer: Vec<u64> = Vec::new();
    let mut filled = false;
    for _ in 0..4 {
        let table = if buffer.is_empty() {
            std::ptr::null_mut()
        } else {
            buffer.as_mut_ptr().cast()
        };
        // SAFETY: `table` is null with `size` 0 (a size query) or points to
        // `buffer`, whose byte length is at least `size`.
        let status = unsafe {
            GetExtendedTcpTable(table, &mut size, 0, AF_INET, TCP_TABLE_OWNER_PID_ALL, 0)
        };
        match status {
            0 if !buffer.is_empty() => {
                filled = true;
                break;
            }
            0 | ERROR_INSUFFICIENT_BUFFER => {
                buffer = vec![0u64; (size as usize).div_ceil(8) + 1];
                size = u32::try_from(buffer.len() * 8).unwrap_or(u32::MAX);
            }
            other => return Err(format!("TCP 표를 읽지 못함(GetExtendedTcpTable {other})")),
        }
    }
    if !filled {
        return Err("TCP 표가 계속 커져 읽지 못함".to_string());
    }
    // SAFETY: the call succeeded and wrote at most `size` bytes into `buffer`,
    // which is at least that long; the bytes are read as plain integers.
    let bytes: &[u8] = unsafe {
        std::slice::from_raw_parts(
            buffer.as_ptr().cast::<u8>(),
            (size as usize).min(buffer.len() * 8),
        )
    };
    let word = |at: usize| -> Option<u32> {
        bytes
            .get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .map(u32::from_ne_bytes)
    };
    let count = word(0).ok_or("TCP 표가 비었음")? as usize;
    let port = |raw: u32| u16::from_be((raw & 0xffff) as u16);
    let mut owners: Vec<u32> = Vec::new();
    for index in 0..count {
        let at = 4 + index * ROW;
        let (Some(local), Some(local_port), Some(remote), Some(remote_port), Some(pid)) = (
            word(at + 4),
            word(at + 8),
            word(at + 12),
            word(at + 16),
            word(at + 20),
        ) else {
            return Err("TCP 표 행이 잘림".to_string());
        };
        if local.to_ne_bytes() == peer.ip().octets()
            && port(local_port) == peer.port()
            && remote.to_ne_bytes() == server.ip().octets()
            && port(remote_port) == server.port()
            && !owners.contains(&pid)
        {
            owners.push(pid);
        }
    }
    match owners.as_slice() {
        [pid] if *pid != 0 => Ok(*pid),
        [] => Err(format!(
            "{peer} → {server} 접속을 가진 프로세스를 찾지 못함"
        )),
        _ => Err(format!(
            "{peer} → {server} 접속의 소유 프로세스가 하나로 정해지지 않음"
        )),
    }
}

/// Why commands are off when no `--stockctl-config` was given.
const NOT_CONFIGURED: &str = "운영 명령 통로 미설정 — stock-surface serve --runtime-state <폴더> --stockctl-config <stockctl.toml>(러너 human pipe 배포)로 켜진다";

impl Gate {
    /// No command path: every command is off, with the reason.
    pub fn disabled() -> Gate {
        Gate {
            setup: None,
            token: fresh_token(),
            inner: Mutex::new(Inner::default()),
            peer: Arc::new(OsPeer),
            server: OnceLock::new(),
            tailnet: None,
        }
    }

    /// The gate of `config`, forwarding through `door`; a POST is taken only
    /// from a connection whose owning process runs as the operator (`peer`).
    pub fn new(
        config: CommandConfig,
        door: Arc<dyn HumanDoor>,
        peer: Arc<dyn PeerIdentity>,
    ) -> Gate {
        let principal = door.principal().and_then(|principal| {
            if principal == config.operator_sid {
                Ok(principal)
            } else {
                Err("이 표면 프로세스의 사용자가 배포의 운영자 SID(--human-sid)가 아님 — 러너 human pipe 가 이 사용자의 명령을 받지 않음".to_string())
            }
        });
        Gate {
            setup: Some(Setup {
                config,
                door,
                principal,
            }),
            token: fresh_token(),
            inner: Mutex::new(Inner::default()),
            peer,
            server: OnceLock::new(),
            tailnet: None,
        }
    }

    /// This gate, also taking the tailnet operator's device through `tailscale serve`
    /// (`--tailnet-operator`, [`judge_peer`]); `None` keeps the operator's local processes only.
    #[must_use]
    pub fn with_tailnet(mut self, tailnet: Option<TailnetOperator>) -> Gate {
        self.tailnet = tailnet;
        self
    }

    /// The bound address (set once by `start_with_commands`).
    pub fn bind(&self, server: SocketAddr) {
        let _ = self.server.set(server);
    }

    /// Refuses a POST whose connection is not owned by an operator process, unless it is the
    /// configured tailnet operator's through the Tailscale daemon ([`judge_peer`]); answers who
    /// asked. Also the alert mute and interest list ledgers' check ([`super::alert_mute`],
    /// [`super::interest_list`], the desk's non-trading writes that name an actor).
    pub(super) fn check_peer(
        &self,
        peer: SocketAddr,
        headers: &HeaderMap,
    ) -> Result<Requester, Refused> {
        let forbidden = |message: String| Refused(StatusCode::FORBIDDEN, "PEER_REFUSED", message);
        let Some(setup) = &self.setup else {
            return Ok(Requester::Operator);
        };
        let server = self.server.get().copied().ok_or_else(|| {
            forbidden(
                "서버 수신 주소가 아직 정해지지 않음(수신 대기 전) — 접속 프로세스를 확인할 수 없어 거절"
                    .to_string(),
            )
        })?;
        // Without a tailnet operator the image is never needed: the SID alone, as before.
        let process = if self.tailnet.is_some() {
            self.peer.peer_process(peer, server)
        } else {
            self.peer.peer_sid(peer, server).map(|sid| PeerProcess {
                sid,
                image: Err("tailnet 운영자 미설정 — 실행 파일 경로를 읽지 않음".to_string()),
            })
        }
        .map_err(|why| forbidden(format!("접속 프로세스를 확인하지 못해 거절 — {why}")))?;
        judge_peer(
            &setup.config.operator_sid,
            self.tailnet.as_ref(),
            &process,
            headers,
            &super::server::proxied_same_origin,
            &is_local_address,
        )
        .map_err(forbidden)
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The per-process anti-CSRF token — the one `GET /api/v1/commands`
    /// hands out. The desk's other write (`POST /api/v1/analysis/request`,
    /// [`super::analysis_request`]) is checked against the same token.
    pub(super) fn token(&self) -> &str {
        &self.token
    }

    /// The OS principal this door issues commands as (the deployment's operator), or why there is
    /// none — the actor the alert mute ledger records ([`super::alert_mute`]).
    pub(super) fn operator(&self) -> Result<String, String> {
        match &self.setup {
            None => Err(NOT_CONFIGURED.to_string()),
            Some(setup) => setup.principal.clone(),
        }
    }

    /// Why no command can be sent at all, or `None`.
    fn off(&self) -> Option<String> {
        match &self.setup {
            None => Some(NOT_CONFIGURED.to_string()),
            Some(setup) => setup.principal.as_ref().err().cloned(),
        }
    }
}

/// 256 bits for the per-process anti-CSRF token: SHA-256 over four SipHash
/// outputs whose keys `RandomState` draws from the OS random source, plus the
/// pid and the start instant. The token is not a credential — the OS
/// principal is — it only proves the POST came from a page that could read
/// this server's same-origin GET.
fn fresh_token() -> String {
    use sha2::{Digest, Sha256};
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut digest = Sha256::new();
    for salt in 0u64..4 {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(salt);
        hasher.write_u128(nanos);
        hasher.write_u32(std::process::id());
        digest.update(hasher.finish().to_le_bytes());
    }
    digest.update(nanos.to_le_bytes());
    hex::encode(digest.finalize())
}

fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ── what the runtime's own state allows now ─────────────────────────────────

/// One read of the state directory: supervisor, runtime, accounts, control.
#[derive(Clone, Debug)]
struct Now {
    /// The instant of the read, UNIX ns.
    at_ns: i64,
    supervisor_live: Option<bool>,
    supervisor_reason: Option<String>,
    runtime_alive: Option<bool>,
    lifecycle: Option<String>,
    runtime_reason: Option<String>,
    runtime_db: read::DbFile,
    db_reason: Option<String>,
    /// Each served account's controls as the runtime itself reads them
    /// ([`ControlView`] — the reader every new-risk gate uses).
    controls: BTreeMap<String, ControlView>,
}

/// The control of an account with no control rows (what [`ControlView::of`] reads of it).
static NO_CONTROL_ROWS: ControlView = ControlView::Absent;

impl Now {
    /// The runtime's reading of `account`, or `None` when the database could
    /// not be read at all. An account the read did not list has no control rows: the tick's
    /// read ([`read::runtime_facts`]) lists every opened account and every account a control
    /// row names, so one missing from it is what [`ControlView::of`] reads of it — `Absent`.
    fn control(&self, account: &str) -> Option<&ControlView> {
        self.controls
            .get(account)
            .or_else(|| self.db_reason.is_none().then_some(&NO_CONTROL_ROWS))
    }
}

/// What `GET /api/v1/commands` reads of one state directory, as the desk's last tick read it
/// (FIX-1025 E17: the GET opened `runtime.sqlite` and parsed every health document per request
/// on the shared reads pool — p50 15.9 s on 2026-10-25). Built by the tick
/// ([`super::materializer`]) from the runner adapter's own read of the directory
/// ([`RuntimeRead`]); a command's POST still reads the database itself before it sends
/// ([`read_now`]).
#[derive(Clone, Debug)]
pub struct TickNow {
    state_dir: PathBuf,
    now: Now,
}

impl TickNow {
    /// One per deployment the tick read.
    pub fn of(read: &RuntimeRead) -> Vec<TickNow> {
        let now_ns = read.now_us.saturating_mul(1_000);
        read.deployments
            .iter()
            .map(|deployment| {
                let (supervisor_live, supervisor_reason) = supervisor_of(&deployment.state_dir);
                let facts = runner_facts(&deployment.health, now_ns);
                let (controls, db_reason) = match &deployment.facts {
                    Some(facts) => (
                        facts.control_views.clone(),
                        deployment.runtime.reason.clone(),
                    ),
                    None => (
                        BTreeMap::new(),
                        Some(deployment.runtime.reason.clone().unwrap_or_else(|| {
                            format!("{} 를 읽지 못함", read::db_text(read::RUNTIME_DB))
                        })),
                    ),
                };
                TickNow {
                    state_dir: deployment.state_dir.clone(),
                    now: Now {
                        at_ns: now_ns,
                        supervisor_live,
                        supervisor_reason,
                        runtime_alive: facts.alive,
                        lifecycle: facts.lifecycle,
                        runtime_reason: facts.reason,
                        runtime_db: deployment.runtime.clone(),
                        db_reason,
                        controls,
                    },
                }
            })
            .collect()
    }
}

/// Whether two spellings name one directory.
fn same_dir(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (std::fs::canonicalize(a), std::fs::canonicalize(b)),
            (Ok(a), Ok(b)) if a == b
        )
}

/// The command surface's reading of `config`'s state directory from the tick's: the deployment
/// read there, or — the tick has not read it (the desk serves no runner adapter over that
/// folder, `--runtime-state`) — nothing judged, with why.
fn tick_now(config: &CommandConfig, tick: &[TickNow], now_ns: i64) -> Now {
    if let Some(found) = tick
        .iter()
        .find(|t| same_dir(&t.state_dir, &config.state_dir))
    {
        return found.now.clone();
    }
    let why = "데스크가 이 러너 상태 폴더를 읽지 않음 — 데스크 시작 인자(--runtime-state)에 이 폴더가 없음".to_string();
    let path = config.state_dir.join(read::RUNTIME_DB);
    Now {
        at_ns: now_ns,
        supervisor_live: None,
        supervisor_reason: Some(why.clone()),
        runtime_alive: None,
        lifecycle: None,
        runtime_reason: Some(why.clone()),
        runtime_db: read::DbFile::unread(
            read::RUNTIME_DB,
            path,
            stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
            why.clone(),
        ),
        db_reason: Some(why),
        controls: BTreeMap::new(),
    }
}

/// Whether the supervisor owning `state_dir` is live, and why not.
fn supervisor_of(state_dir: &Path) -> (Option<bool>, Option<String>) {
    match crate::supervisor::lock::read_record(state_dir) {
            Ok(record) => match record.is_live() {
                Ok(true) => (Some(true), None),
                Ok(false) => (
                    Some(false),
                    Some(format!(
                        "감독기(stockctl, pid {})가 가동 중이 아님",
                        record.pid
                    )),
                ),
                Err(error) => (
                    None,
                    Some(format!("감독기 가동 여부를 읽지 못함 — {error}")),
                ),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (
                Some(false),
                Some(
                    "감독기 기록(stockctl.owner.json) 없음 — stockctl 이 이 폴더를 감독하지 않음"
                        .to_string(),
                ),
            ),
            Err(error) => (None, Some(format!("감독기 기록을 읽지 못함 — {error}"))),
    }
}

fn read_now(config: &CommandConfig, now_ns: i64) -> Now {
    let (supervisor_live, supervisor_reason) = supervisor_of(&config.state_dir);
    let facts = runner_facts(&HealthDocs::read(&config.state_dir), now_ns);
    let (runtime_db, conn) = read::open_checked(
        &config.state_dir,
        read::RUNTIME_DB,
        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
    );
    let mut now = Now {
        at_ns: now_ns,
        supervisor_live,
        supervisor_reason,
        runtime_alive: facts.alive,
        lifecycle: facts.lifecycle,
        runtime_reason: facts.reason,
        db_reason: runtime_db.reason.clone(),
        runtime_db,
        controls: BTreeMap::new(),
    };
    if let Some(conn) = conn {
        // One read snapshot for every served account.
        match conn.unchecked_transaction() {
            Ok(tx) => {
                for account in &config.accounts {
                    now.controls
                        .insert(account.clone(), ControlView::of(&tx, account));
                }
            }
            Err(error) => {
                now.db_reason = Some(format!(
                    "{} 읽기 실패 — {error}",
                    read::db_text(read::RUNTIME_DB)
                ));
            }
        }
    }
    now
}

/// The control of `account` as the desk shows it: the runtime's reading, and
/// for rows it cannot read `null` flags and the reason — never "open". `null`
/// when the database could not be read (the scope's revision reason says why).
fn control_value(view: Option<&ControlView>) -> Value {
    match view {
        None => Value::Null,
        Some(ControlView::Absent) => json!({
            "state": "ABSENT",
            "kill_engaged": false,
            "paused": false,
            "reconcile_requested": false,
            "blank_reason": "제어 기록 없음 — 열린 상태(킬 꺼짐 · 일시정지 없음)",
        }),
        Some(ControlView::Read {
            kill_engaged,
            paused,
            reconcile_requested,
            ..
        }) => json!({
            "state": if *kill_engaged { "ENGAGED" } else { "CLEAR" },
            "kill_engaged": kill_engaged,
            "paused": paused,
            "reconcile_requested": reconcile_requested,
            "blank_reason": null,
        }),
        Some(ControlView::Unreadable(why)) => json!({
            "state": "UNREADABLE",
            "kill_engaged": null,
            "paused": null,
            "reconcile_requested": null,
            "blank_reason": format!("{UNREADABLE_SAYS}: {why}"),
        }),
    }
}

/// A receipt with no ledger row and no answer this process saw.
const UNKNOWN_SAYS: &str = "결과 기록 없음 — 원장에 행이 없고 이 표면은 전달 결과를 받지 못함(표면 재기동 뒤일 수 있음 · stock-human 이 아직 돌고 있으면 행이 뒤늦게 생길 수 있음)";

/// What the desk says of rows the runtime cannot read.
const UNREADABLE_SAYS: &str = "제어 기록 판독 불가 — 러너는 킬이 켜진 것으로 취급(신규 진입 차단)";

/// Why one command cannot be sent now.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Block {
    /// The platform (supervisor or runtime) is not running.
    NotRunning(String),
    /// Anything else: not configured, not this account, already in effect.
    NotAllowed(String),
}

impl Block {
    fn reason(&self) -> &str {
        match self {
            Block::NotRunning(reason) | Block::NotAllowed(reason) => reason,
        }
    }
    const fn code(&self) -> &'static str {
        match self {
            Block::NotRunning(_) => "NOT_RUNNING",
            Block::NotAllowed(_) => "NOT_ALLOWED",
        }
    }
}

/// The surface's reading of the runtime's health, as a sentence when it is not
/// "running" — a notice on a brake, never its block: stale health, a
/// supervisor fault or an unreadable database are exactly when a brake is
/// needed, and the pipe and the ledger answer whether it was carried out.
fn runtime_notice(now: &Now) -> Option<String> {
    let why = now
        .runtime_reason
        .as_deref()
        .unwrap_or("REASON_NOT_RECORDED: 러너 건강 판정(runner_facts)이 사유를 남기지 않음");
    let health = match now.runtime_alive {
        Some(true) => None,
        Some(false) => Some(format!("표면 판정: 러너 가동 확인 안 됨 — {why}")),
        None => Some(format!("표면 판정: 러너 가동을 판정하지 못함 — {why}")),
    };
    let lifecycle = now
        .lifecycle
        .as_deref()
        .filter(|state| matches!(*state, "DRAINING" | "STOPPING" | "STOPPED"))
        .map(|state| format!("러너 수명 상태 {state}"));
    let db = now
        .db_reason
        .as_ref()
        .map(|reason| format!("러너 DB 를 지금 읽지 못함({reason})"));
    let parts: Vec<String> = [health, lifecycle, db].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| {
        format!(
            "{} · 그래도 보내면 러너 파이프·원장이 실제로 받았는지 답한다",
            parts.join(" · ")
        )
    })
}

/// The block of a risk increase — a manual release (`KILL_RELEASE`,
/// `RESUME_NEW_RISK`), a live account's ON (`LIVE_ENABLE`) or a person's cancel
/// / correction of their order (`ORDER_CANCEL`, `ORDER_MODIFY`) — on `account`.
/// It adds risk, so — unlike a brake — it is offered only on what this read
/// can confirm: the runtime's rows read now and readable, the runtime running
/// and not shutting down, and, for a release, the state the runtime itself
/// accepts it in (`service/durable/control.rs`: a release only under an
/// engaged kill; a resume only with the kill off — a kill release keeps the
/// pause the kill carried). A resume is offered paused or not: the ON of an
/// account's switch also acknowledges the runtime's daily loss hold
/// (`DAILY_LOSS_LIMIT`, 정민님 2026-10-21), which is no pause.
fn release_block(kind: HumanCommandKind, account: &str, now: &Now) -> Option<Block> {
    let what = match kind {
        LIVE_ENABLE => "실거래 켜기",
        ORDER_CANCEL => "주문 취소",
        ORDER_MODIFY => "주문 정정",
        NEW_ENTRY => "신규 진입",
        ADD => "추가 매수",
        _ => "해제·재개",
    };
    let view = match (now.control(account), &now.db_reason) {
        (Some(view), None) => view,
        (_, reason) => {
            return Some(Block::NotAllowed(format!(
                "러너 DB 를 지금 읽지 못해 현재 revision 을 확인할 수 없음 — 위험을 늘리는 명령은 보내지 않음({})",
                reason.as_deref().unwrap_or(
                    "REASON_NOT_RECORDED: 이 계좌의 제어 행을 읽지 않음 — 표면 설정의 계좌 목록에 없는 계좌"
                )
            )));
        }
    };
    if let ControlView::Unreadable(why) = view {
        return Some(Block::NotAllowed(format!(
            "{UNREADABLE_SAYS} — 러너가 {what}를 거부함: {why}"
        )));
    }
    let why = now
        .runtime_reason
        .as_deref()
        .unwrap_or("REASON_NOT_RECORDED: 러너 건강 판정(runner_facts)이 사유를 남기지 않음");
    match now.runtime_alive {
        Some(true) => {}
        Some(false) => {
            return Some(Block::NotRunning(format!(
                "러너가 가동 중이 아님 — {why} · {what}는 가동이 확인될 때만"
            )));
        }
        None => {
            return Some(Block::NotRunning(format!(
                "러너 가동을 판정하지 못함 — {why} · {what}는 가동이 확인될 때만"
            )));
        }
    }
    if let Some(state) = now
        .lifecycle
        .as_deref()
        .filter(|state| matches!(*state, "DRAINING" | "STOPPING" | "STOPPED"))
    {
        return Some(Block::NotAllowed(format!(
            "러너가 종료 절차 중(수명 상태 {state}) — {what} 없음"
        )));
    }
    let kill_engaged = matches!(
        view,
        ControlView::Read {
            kill_engaged: true,
            ..
        }
    );
    let refused = match kind {
        KILL_RELEASE if !kill_engaged => Some("긴급 차단(킬)이 켜져 있지 않음"),
        RESUME_NEW_RISK if kill_engaged => {
            Some("긴급 차단(킬)이 켜져 있음 — 먼저 킬 해제, 그다음 재개")
        }
        _ => None,
    };
    refused.map(|reason| Block::NotAllowed(reason.to_string()))
}

fn supervisor_block(now: &Now) -> Option<Block> {
    match now.supervisor_live {
        Some(true) => None,
        _ => Some(Block::NotRunning(
            now.supervisor_reason.clone().unwrap_or_else(|| {
                "REASON_NOT_RECORDED: 감독기 판정(read_now)이 사유를 남기지 않음".to_string()
            }),
        )),
    }
}

impl Gate {
    /// The block of an account switch row ([`ACCOUNT_SWITCH`]) on `account`,
    /// or of a platform shutdown (`DRAIN`, `STOP` — `account` `None`), in
    /// `now` (`None` = it may be sent).
    fn block(&self, kind: HumanCommandKind, account: Option<&str>, now: &Now) -> Option<Block> {
        if let Some(off) = self.off() {
            return Some(Block::NotAllowed(off));
        }
        let setup = self.setup.as_ref()?;
        if !OFFERED.contains(&kind) {
            return Some(Block::NotAllowed(format!(
                "데스크가 보내지 않는 명령 {}",
                kind.code()
            )));
        }
        if LIVE_SWITCHES.contains(&kind) {
            // Judged on the live account itself ([`Gate::live_block`]).
            return Some(Block::NotAllowed(
                "실거래 켜기 · 끄기는 실거래 계좌 줄에서".to_string(),
            ));
        }
        if ON_ORDER_ACCOUNTS.contains(&kind) {
            // Judged on the order account that holds the lot ([`Gate::order_block`]).
            return Some(Block::NotAllowed(
                "보유 로트 · 주문 명령은 그 주문 계좌 줄에서".to_string(),
            ));
        }
        // The account is one the deployment declares (shadow_config paper ·
        // live ∩ --human-account), never guessed from runtime rows; every check
        // below is on that one account.
        if let Some(account) = account
            && !setup.config.desk_targets().iter().any(|a| a == account)
        {
            return Some(Block::NotAllowed(format!(
                "계좌 {account} 는 배포가 선언한 주문 계좌가 아님 — {}",
                setup
                    .config
                    .order_accounts_blank_reason
                    .as_deref()
                    .unwrap_or("러너 명령 통로(--human-account)가 받는 모의 · 실거래 계좌만")
            )));
        }
        if RELEASES.contains(&kind) {
            return match account {
                Some(account) => release_block(kind, account, now),
                None => Some(Block::NotAllowed("계좌가 정해지지 않음".to_string())),
            };
        }
        if matches!(kind, DRAIN | STOP) {
            // A shutdown is gated as `stockctl drain|stop` gates it: a live
            // supervisor must own the directory. A runtime already shutting
            // down refuses a second one (`HostService::apply_human`: "runtime is
            // draining"), which would strand a DISPATCHED row — so that stays a
            // block too. Health that is merely stale is a notice.
            if let Some(block) = supervisor_block(now) {
                return Some(block);
            }
            if let Some(state) = now
                .lifecycle
                .as_deref()
                .filter(|state| matches!(*state, "DRAINING" | "STOPPING" | "STOPPED"))
            {
                return Some(Block::NotAllowed(format!(
                    "러너가 이미 종료 절차 중(수명 상태 {state})"
                )));
            }
            return None;
        }
        // A brake is never held back by the surface's health reading
        // (`runtime_notice`). Only a state the runtime's own rows say is
        // already in effect is.
        let view = account.and_then(|account| now.control(account));
        match view {
            // The database could not be read: nothing the runtime's rows say
            // is known, and a brake is not held back by that.
            None | Some(ControlView::Absent) => None,
            // Rows the runtime cannot read are already an engaged kill to every
            // gate, and the runtime refuses any control command against them
            // (`apply_human` reads the same rows first).
            Some(ControlView::Unreadable(why)) => Some(Block::NotAllowed(format!(
                "{UNREADABLE_SAYS} — 이 명령도 러너가 거부함: {why}"
            ))),
            Some(ControlView::Read {
                paused,
                reconcile_requested,
                ..
            }) => {
                let already = match kind {
                    PAUSE_NEW_RISK if *paused => Some("이미 일시정지(킬이 켜지면 함께 정지)"),
                    REQUEST_RECONCILE if *reconcile_requested => {
                        Some("앞선 대사 요청이 아직 처리 전")
                    }
                    _ => None,
                };
                already.map(|reason| Block::NotAllowed(reason.to_string()))
            }
        }
    }

    /// The rows of `kinds` on `account` (an account's switch) or on the
    /// platform (`None`: the shutdowns).
    fn command_rows(
        &self,
        kinds: &[HumanCommandKind],
        account: Option<&str>,
        now: &Now,
    ) -> Vec<Value> {
        let health = runtime_notice(now);
        kinds
            .iter()
            .map(|kind| {
                let block = self.block(*kind, account, now);
                // A release is only offered on a runtime confirmed running, so
                // the health notice belongs to the brakes and shutdowns.
                let paused = account
                    .and_then(|account| now.control(account))
                    .is_some_and(|view| matches!(view, ControlView::Read { paused: true, .. }));
                let notice = if *kind == KILL_RELEASE {
                    // control.rs: a release keeps the pause the kill carried —
                    // the switch's ON sends the resume after it.
                    (block.is_none() && paused).then(|| {
                        "킬이 함께 건 일시정지는 남는다 — 자동매매 ON 은 킬 해제 뒤 재개까지 보낸다"
                            .to_string()
                    })
                } else if RELEASES.contains(kind) {
                    None
                } else {
                    health.clone().filter(|_| block.is_none())
                };
                command_row_value(*kind, block.as_ref(), notice)
            })
            .collect()
    }

    /// The block of a live account's ON / OFF (§9-2) on `account` (`None` = it
    /// may be sent). The account must be a `LIVE` order account the pipe
    /// serves. The OFF is a brake: nothing the runtime's health or rows say
    /// holds it back. The ON is a risk increase: offered only on what
    /// [`release_block`] confirms, then only while it is not already ON for
    /// this declaration ([`crate::live_on::already_on`] — a second ON would
    /// restart its "since") and the live execd's status file refuses nothing
    /// ([`crate::live_on::refusal`], deny-only): the runtime's own readers in
    /// the runtime's order, so this block's `CODE: detail` is the sentence the
    /// runtime refuses the ON with.
    fn live_block(&self, kind: HumanCommandKind, account: &str, now: &Now) -> Option<Block> {
        if let Some(off) = self.off() {
            return Some(Block::NotAllowed(off));
        }
        let setup = self.setup.as_ref()?;
        let Some(live) = setup.config.live_account(account) else {
            return Some(Block::NotAllowed(format!(
                "계좌 {account} 는 배포가 선언한 실거래 계좌가 아님 — 켜기 · 끄기는 실거래 계좌에만"
            )));
        };
        if kind == LIVE_DISABLE {
            return None;
        }
        if kind != LIVE_ENABLE {
            return Some(Block::NotAllowed(format!(
                "실거래 계좌 줄에서 보내지 않는 명령 {}",
                kind.code()
            )));
        }
        if let Some(block) = release_block(kind, account, now) {
            return Some(block);
        }
        let terms = match &live.live_terms {
            Some(Ok(terms)) => terms,
            Some(Err(why)) => return Some(Block::NotAllowed(why.clone())),
            None => {
                return Some(Block::NotAllowed(
                    "실거래 계좌의 켜기 조건(선언)이 이 표면 설정에 없음".to_string(),
                ));
            }
        };
        // The runtime's order: an ON already in force for this declaration
        // (execd's own approval reader), then the live execd's status file.
        let state_dir = &setup.config.state_dir;
        crate::live_on::already_on(state_dir, account, terms)
            .or_else(|| {
                crate::live_on::refusal(
                    &crate::live_on::status_file(state_dir),
                    account,
                    terms,
                    now.at_ns,
                )
            })
            .map(Block::NotAllowed)
    }

    /// The ON / OFF rows of the live order account `account` (§9-2).
    fn live_rows(&self, account: &str, now: &Now) -> Vec<Value> {
        let health = runtime_notice(now);
        LIVE_SWITCHES
            .iter()
            .map(|kind| {
                let block = self.live_block(*kind, account, now);
                // The ON is only offered on a runtime confirmed running, so the
                // health notice belongs to the OFF.
                let notice = if *kind == LIVE_DISABLE {
                    health.clone().filter(|_| block.is_none())
                } else {
                    None
                };
                command_row_value(*kind, block.as_ref(), notice)
            })
            .collect()
    }

    /// The block of a lot's or an order's kind ([`ON_ORDER_ACCOUNTS`]) on the
    /// order account `account` (`None` = it may be sent), judged on that
    /// account itself (§9-6), never on its market's. The stop raise is a brake
    /// on one lot (§9-3): neither the runtime's health nor a kill, a pause or an
    /// OFF live account holds it back — only control rows the runtime cannot
    /// read, which it refuses every command against. A person's cancel or
    /// correction is a risk increase: offered only on what [`release_block`]
    /// confirms — the rows read now and readable, the runtime running and not
    /// shutting down — and sent only against the revision the operator saw.
    fn order_block(&self, kind: HumanCommandKind, account: &str, now: &Now) -> Option<Block> {
        if let Some(off) = self.off() {
            return Some(Block::NotAllowed(off));
        }
        let setup = self.setup.as_ref()?;
        if !OFFERED.contains(&kind) || !ON_ORDER_ACCOUNTS.contains(&kind) {
            return Some(Block::NotAllowed(format!(
                "주문 계좌 줄에서 보내지 않는 명령 {}",
                kind.code()
            )));
        }
        if setup.config.order_account(account).is_none() {
            return Some(Block::NotAllowed(format!(
                "계좌 {account} 는 배포가 선언한 주문 계좌가 아님 — 보유 로트 · 주문 명령은 주문 계좌에만"
            )));
        }
        if INCREASES.contains(&kind) {
            return release_block(kind, account, now);
        }
        match now.control(account) {
            Some(ControlView::Unreadable(why)) => Some(Block::NotAllowed(format!(
                "{UNREADABLE_SAYS} — 이 명령도 러너가 거부함: {why}"
            ))),
            _ => None,
        }
    }

    /// The order rows of the order account `account` (§9-6): the brakes (stop
    /// raise, reduction, exit) with the runtime's health notice; the risk
    /// increases (cancel, correction, new entry, add), offered only on a
    /// runtime confirmed running, with none.
    fn order_rows(&self, account: &str, now: &Now) -> Vec<Value> {
        let health = runtime_notice(now);
        ON_ORDER_ACCOUNTS
            .iter()
            .map(|kind| {
                let block = self.order_block(*kind, account, now);
                let notice = if INCREASES.contains(kind) {
                    None
                } else {
                    health.clone().filter(|_| block.is_none())
                };
                command_row_value(*kind, block.as_ref(), notice)
            })
            .collect()
    }

    /// `ui.human_command.v1` `data`, its files and the instant its controls are as of (the
    /// tick's read, [`TickNow`]).
    fn availability(&self, now_ns: i64, tick: &[TickNow]) -> (Value, Vec<SourceFile>, i64) {
        // Where a slow read's time went (`SLOW_PARTS`; 2026-11-03: 10-94 s at times, 12-27 ms
        // otherwise — the slow ones in the minutes the desk's working set was trimmed).
        let mut parts = super::blocking::Parts::new("commands.availability", String::new());
        let Some(setup) = &self.setup else {
            return (
                json!({
                    "configured": false,
                    "blank_reason": NOT_CONFIGURED,
                    "csrf_token": null,
                    "pipe": null,
                    "platform": null,
                    "scopes": [],
                    "order_accounts": [],
                    "order_accounts_blank_reason": NOT_CONFIGURED,
                    "recent": [],
                    "recent_blank_reason": NOT_CONFIGURED,
                    "reason_log": null,
                    "limits": limits(),
                }),
                Vec::new(),
                now_ns,
            );
        };
        let config = &setup.config;
        let now = tick_now(config, tick, now_ns);
        let platform = config.platform_account().unwrap_or_default();
        // The revision a command against `account` is compared with: the
        // runtime's reading — never a coerced 0 for rows it cannot read.
        let revision = |account: Option<&str>| -> (Value, Option<String>) {
            let Some(account) = account else {
                return (Value::Null, Some("계좌 없음".to_string()));
            };
            match (now.control(account), &now.db_reason) {
                (Some(view), None) => match view.revision() {
                    Some(revision) => (Value::from(revision), None),
                    None => (
                        Value::Null,
                        Some(format!("{UNREADABLE_SAYS} — revision 없음")),
                    ),
                },
                (_, reason) => (Value::Null, reason.clone()),
            }
        };
        // The platform's shutdowns only: every account's switch is on its own
        // order account row below (정민님 2026-10-21 — no market scope).
        let (rev, rev_blank) = revision(Some(platform));
        let scopes = vec![json!({
            "scope": "PLATFORM",
            "market": null,
            "market_blank_reason": blank::not_applicable("플랫폼 범위 — 시장 없음"),
            "account_id": platform,
            "target": {"kind": EntityKind::System.code(), "id": platform},
            "revision": rev,
            "revision_blank_reason": rev_blank,
            "control": null,
            "control_blank_reason": blank::not_applicable(
                "플랫폼 범위 명령(종료 절차·정지)은 계좌 제어 행이 없음",
            ),
            "commands": self.command_rows(&[DRAIN, STOP], None, &now),
            "gaps": [],
        })];
        // Each order account (§9-6) with the revision a command against it is
        // compared with, its control, its 자동매매 switch and the person's
        // orders it takes.
        let order_accounts: Vec<Value> = config
            .order_accounts
            .iter()
            .map(|o| {
                let (rev, rev_blank) = revision(Some(&o.account_id));
                // The account's switch, a live account's ON / OFF, then a
                // person's orders every order account takes.
                let mut commands = self.command_rows(&ACCOUNT_SWITCH, Some(&o.account_id), &now);
                if o.lane == "LIVE" {
                    commands.extend(self.live_rows(&o.account_id, &now));
                }
                commands.extend(self.order_rows(&o.account_id, &now));
                let mut row = json!({
                    "lane": o.lane,
                    "venue": o.venue,
                    "market": o.market,
                    "account_id": o.account_id,
                    "target": {"kind": EntityKind::System.code(), "id": o.account_id},
                    "revision": rev,
                    "revision_blank_reason": rev_blank,
                    "control": control_value(now.control(&o.account_id)),
                    "commands": commands,
                    // Every order kind is on the row (blocked ones with why).
                    "commands_blank_reason": null,
                });
                blank::reason_nulls(&mut row, |_| match &now.db_reason {
                    Some(why) => blank::error(
                        "러너 제어 기록을 읽지 못함",
                        "runtime.sqlite kill_switch · human_account_control",
                        why,
                        None,
                    ),
                    None => blank::unjudgeable(
                        "러너 제어 판독에 이 계좌가 없음 — 러너가 이 계좌를 다루지 않음",
                        "runtime.sqlite human_account_control",
                        "행 없음",
                    ),
                });
                row
            })
            .collect();
        parts.mark("controls");
        let db = config.human_db();
        let reasons = config.reasons();
        let journal = read_asked(&reasons);
        parts.mark("reasons");
        let reason_log = match &journal {
            Ok(journal) if journal.defects.is_empty() => json!({
                "status": if reasons.is_file() { "OK" } else { "MISSING" },
                "blank_reason": (!reasons.is_file()).then_some("사유 기록 없음 — 아직 데스크에서 보낸 명령이 없음"),
                "defects": [],
            }),
            Ok(journal) => json!({
                "status": "DEFECTS",
                "blank_reason": format!("사유 기록 {}줄을 읽지 못함 — 그 명령의 사유는 비어 보인다", journal.defects.len()),
                "defects": journal.defects_json(),
            }),
            Err(error) => json!({
                "status": "UNREADABLE",
                "blank_reason": format!("사유 기록을 읽지 못함 — {error} · 이 동안 명령을 받지 않음"),
                "defects": [],
            }),
        };
        let (recent, recent_blank) = match read_recent(&db, HISTORY) {
            Ok(records) => {
                // One read of runtime.sqlite for every receipt's runner answer.
                let handoffs = HandoffReader::open(&config.state_dir);
                let rows: Vec<Value> = records
                    .iter()
                    .map(|r| {
                        let id = r.command().command_id().as_str();
                        let (asked, blank) = asked_of(&journal, id);
                        let handoff = handoffs.handoff(
                            id,
                            market_buy(asked),
                            protective(asked, Some(r)),
                            price_scale_of(config, asked),
                        );
                        receipt_value(id, asked, blank, Some(r), None, false, None, handoff)
                    })
                    .collect();
                let blank = rows
                    .is_empty()
                    .then_some("human.sqlite 에 명령 기록 없음".to_string());
                (rows, blank)
            }
            Err(error) => (
                Vec::new(),
                Some(format!("human.sqlite 를 읽지 못함 — {error}")),
            ),
        };
        parts.mark("recent");
        let data = json!({
            "configured": true,
            "blank_reason": self.off(),
            "csrf_token": self.off().is_none().then(|| self.token.clone()),
            "pipe": {
                "accounts": config.accounts,
                "state_dir": config.state_dir.display().to_string(),
            },
            "platform": {
                "supervisor_live": now.supervisor_live,
                "supervisor_blank_reason": now.supervisor_reason,
                "runtime_alive": now.runtime_alive,
                "lifecycle_state": now.lifecycle,
                "runtime_blank_reason": now.runtime_reason,
            },
            "scopes": scopes,
            "order_accounts": order_accounts,
            "order_accounts_blank_reason": config
                .order_accounts
                .is_empty()
                .then(|| config.order_accounts_blank_reason.clone().unwrap_or_else(|| {
                    "배포 설정에 주문 계좌가 없음 — 러너 명령 통로가 받는 계좌가 모의 · 실거래 선언에 없음".to_string()
                })),
            "recent": recent,
            "recent_blank_reason": recent_blank,
            "reason_log": reason_log,
            "limits": limits(),
        });
        let files = vec![
            SourceFile {
                name: "runtime_db",
                path: now.runtime_db.path.display().to_string(),
                mtime: None,
                status: now.runtime_db.status,
                blank_reason: now.runtime_db.reason.clone(),
            },
            SourceFile {
                name: "human_db",
                path: db.display().to_string(),
                mtime: None,
                status: if db.is_file() {
                    SourceStatus::Ok
                } else {
                    SourceStatus::Missing
                },
                blank_reason: (!db.is_file())
                    .then(|| "human.sqlite 없음 — 아직 한 번도 명령이 기록되지 않음".to_string()),
            },
        ];
        (data, files, now.at_ns)
    }
}

/// One `commands[]` row: the kind, whether it may be sent now, why not, and
/// the notice (SB-52: every null with its reason).
fn command_row_value(
    kind: HumanCommandKind,
    block: Option<&Block>,
    notice: Option<String>,
) -> Value {
    let mut row = json!({
        "kind": kind.code(),
        "risk_class": kind.risk_class().code(),
        "allowed": block.is_none(),
        "block": block.map(Block::code),
        "blank_reason": block.map(|b| b.reason().to_string()),
        "notice": notice,
    });
    let blocked = block.is_some();
    blank::reason_nulls(&mut row, |key| match key {
        "block" => blank::not_applicable("막힘 없음 — 이 명령을 보낼 수 있음"),
        _ if blocked => {
            blank::not_applicable("막힌 명령 — 주의 대신 막힌 사유(blank_reason)를 보임")
        }
        _ if kind == KILL_RELEASE => {
            blank::not_applicable("킬이 함께 건 일시정지 없음 — 해제 뒤 남는 정지 없음")
        }
        _ if RELEASES.contains(&kind) => blank::not_applicable(
            "해제 명령에는 러너 상태 주의를 붙이지 않음 — 해제는 러너 가동이 확인될 때만 열림",
        ),
        _ if kind == LIVE_ENABLE => blank::not_applicable(
            "실거래 켜기에는 러너 상태 주의를 붙이지 않음 — 켜기는 러너 가동이 확인될 때만 열림",
        ),
        _ if INCREASES.contains(&kind) => blank::not_applicable(
            "위험을 늘리는 명령에는 러너 상태 주의를 붙이지 않음 — 러너 가동이 확인될 때만 열림",
        ),
        _ => blank::not_applicable("러너 상태 주의 없음 — 러너가 정상 가동으로 읽힘"),
    });
    row
}

fn limits() -> Value {
    json!({
        "ttl_ms": COMMAND_TTL_NS / 1_000_000,
        "rate_max": RATE_MAX,
        "rate_window_ms": RATE_WINDOW.as_millis() as u64,
        "body_max_bytes": BODY_MAX,
        "reason_max_chars": REASON_MAX_CHARS,
        "id_prefix": ID_PREFIX,
    })
}

// ── the asked log (reasons) ─────────────────────────────────────────────────

/// A POST body — and, with `asked_at`, one line of [`REASONS_FILE`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    command_id: String,
    kind: String,
    target: Target,
    expected_revision: u64,
    reason: String,
    /// An order command's fields ([`OrderAsk`]); absent for every other kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    payload: Option<OrderAsk>,
    /// The account a `POSITION` / `ORDER` target belongs to (a lot or an
    /// order names no account); absent for a `SYSTEM` target, whose id is the
    /// account ([`target_kind_of`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    asked_at: Option<String>,
    /// The whole shares the door computed for a percentage or an amount (T2.6) and on what, as
    /// it handed them on — written by the door, never sent ([`SizedLine`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sized: Option<SizedLine>,
    /// How the request reached this server when not from the operator's local process —
    /// `tailscale:<login>` ([`Requester::via`]); written by the door, never sent. The ledger's
    /// `actor` stays the OS principal the human pipe binds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    via: Option<String>,
}

/// A person's quantity the door computed at acceptance (T2.6, owner decision 2026-10-18 #8):
/// the shares handed on as the ledger's `qty`, the basis they were asked on, and the capacity
/// and price at that instant — `analysis::order_preview::{capacity, sizing}`, the preview's
/// own functions. Rounded down to whole shares.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SizedLine {
    /// Whole shares.
    qty: String,
    /// `AMOUNT` · `CASH_PCT`.
    basis: String,
    /// `CASH_PCT`: the share asked, basis points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pct_bp: Option<u32>,
    /// `AMOUNT`: the amount asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    amount: Option<String>,
    /// The limit the quantity was sized at.
    price: String,
    /// The capacity at that instant: `{amount, unit, source, as_of}`.
    capacity: SizedCapacity,
    /// `BUY`: the shares' notional and the fee of one fill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cash_needed: Option<String>,
    /// When the door sized it, RFC 3339.
    sized_at: String,
}

/// [`SizedLine::capacity`] (`sizing::Capacity` as the line keeps it).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SizedCapacity {
    amount: String,
    unit: String,
    source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    as_of: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    kind: String,
    id: String,
}

impl Asked {
    /// Same request, ignoring when it was asked and what the door sized for it.
    fn same(&self, other: &Asked) -> bool {
        self.command_id == other.command_id
            && self.kind == other.kind
            && self.target == other.target
            && self.expected_revision == other.expected_revision
            && self.reason == other.reason
            && self.payload == other.payload
            && self.account == other.account
    }

    /// The account the command is addressed to: the named one for a lot or an
    /// order, else the `SYSTEM` target's id.
    fn account(&self) -> &str {
        self.account.as_deref().unwrap_or(&self.target.id)
    }
}

/// What a kind targets: a held lot (`ADD`, `REDUCE`, `EXIT`, `STOP_RAISE`, `TP_LINE`,
/// `LOT_LINES`), an order
/// (`ORDER_CANCEL`, `ORDER_MODIFY` — human-origin orders only, the runtime's
/// rule), else the account itself (`SYSTEM`: the brakes, the releases,
/// `NEW_ENTRY`, `LIVE_ENABLE` / `LIVE_DISABLE`).
fn target_kind_of(kind: &str) -> EntityKind {
    match kind {
        "ADD" | "REDUCE" | "EXIT" | "STOP_RAISE" | "TP_LINE" | "LOT_LINES" => EntityKind::Position,
        "ORDER_CANCEL" | "ORDER_MODIFY" => EntityKind::Order,
        _ => EntityKind::System,
    }
}

// ── an order's fields (STAGE-BOUNDARIES §9-6) ────────────────────────────────

/// An order command's fields as the desk sends them: decimal strings and plain
/// words, never `Fixed` raw and scale — the door builds the ledger's
/// [`HumanPayload`] at the market's scales ([`order_entries`], [`payload_of`]), so the page
/// picks no scale and computes nothing. Every field is optional here; which
/// ones a kind takes and needs is [`order_entries`]'s.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OrderAsk {
    /// NEW_ENTRY: the runner's instrument id (`KR:005930`, `US:AAPL` — the
    /// deployment's `shadow_config.v1` `instruments[].instrument_id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    instrument_id: Option<String>,
    /// NEW_ENTRY: `BUY` (a sale is REDUCE or EXIT on a position).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    side: Option<String>,
    /// `LIMIT` — a person's order is a limit order (T2.6, owner decision 2026-10-18 #8);
    /// `MARKET` is refused ([`DESK_ORDER_MARKET_REMOVED`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    order_type: Option<String>,
    /// Whole shares, a decimal string — absent when `qty_basis` has the door size them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    qty: Option<String>,
    /// The limit price, a decimal string (LIMIT only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    limit_price: Option<String>,
    /// `DAY`, `OPG` (KR) or `CLS` (US limit orders).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tif: Option<String>,
    /// NEW_ENTRY: the stop line, a decimal string (required).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stop_line: Option<String>,
    /// NEW_ENTRY: the take-profit line, a decimal string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tp_line: Option<String>,
    /// `true` only from the popup's second amount confirmation (the Toss venue
    /// reads it); `false` is not a value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    confirm_high_value: Option<bool>,
    /// NEW_ENTRY: the playbook whose zone machine manages the lot, as 정민님
    /// picks it (STAGE-BOUNDARIES §9-3, owner decision 2026-10-14) — one of
    /// [`HUMAN_PLAYBOOKS`]; absent = none (the V4 axes only: raise-only stop,
    /// breakeven, trailing, protective exits, no zone machine). The runtime
    /// reads the scan's zones for it and refuses the entry when it cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    playbook: Option<String>,
    /// STOP_RAISE: the held lot's new stop, a decimal string (required) —
    /// whether it is above the stop in force is the runner's to judge (§9-3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stop: Option<String>,
    /// TP_LINE: the held lot's new take-profit line, a decimal string; absent
    /// retires the line (de ad3a37ca5 — the line is watched, nothing rests).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tp: Option<String>,
    /// NEW_ENTRY · ADD · REDUCE: how the quantity is asked (T2.6, DESK-1018 §4.1 C1) —
    /// `SHARES` (or absent: `qty`), `AMOUNT` (`amount`), `CASH_PCT` (`pct_bp`). For the last two
    /// the door computes the whole shares at acceptance from the account's capacity at that
    /// instant (a `BUY`'s orderable cash with the fee inside, a `REDUCE`'s sellable shares of the
    /// lot), rounded down, and hands them on as `qty`; the page never computes a quantity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    qty_basis: Option<String>,
    /// `CASH_PCT`: the share of the capacity, basis points 1–10 000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pct_bp: Option<u32>,
    /// `AMOUNT`: the amount in the account's currency, a decimal string at most the market's
    /// price places.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    amount: Option<String>,
    /// NEW_ENTRY · ADD · REDUCE · EXIT · ORDER_MODIFY: the window's second confirmation of a limit
    /// far from the market (lead T2.6 follow-up item 2) — only `true` counts; `false` or absent is
    /// no confirmation. The door measures the limit against the filling side's best quote at
    /// acceptance with the preview's own function ([`check_limit`]) and refuses
    /// [`DESK_ORDER_CONFIRM_REQUIRED`] when it needs one — or cannot be measured — and this is not
    /// `true`. The reason journal keeps it; the ledger's payload does not carry it (the runtime
    /// takes no such key).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    confirm_deviation: Option<bool>,
    /// NEW_ENTRY · ADD: the ticket's legs (owner ticket design 2026-10-19), 1–5, the first being
    /// the order itself — the form of `limit_price` + `qty` with later legs, never beside them
    /// nor beside a basis the door sizes (`qty_basis`, `pct_bp`, `amount`): a leg's shares are
    /// the person's. Prices strictly descending and above the highest stop line are the
    /// runtime's to judge. LOT_LINES: the lot's unfilled legs the person keeps, 0–5 — every
    /// other one is withdrawn (lead decision 2, 10-19).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legs: Option<Vec<TicketLine>>,
    /// NEW_ENTRY · LOT_LINES: the stop lines, 1–3 — on a new entry the form of `stop_line` for
    /// several lines, never beside it; their shares are every leg's (a new entry) or the lot's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stop_lines: Option<Vec<TicketLine>>,
    /// NEW_ENTRY · LOT_LINES: the take-profit lines, 0–3 (`[]` on a `LOT_LINES` removes every
    /// one) — on a new entry the form of `tp_line` for several lines, never beside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tp_lines: Option<Vec<TicketLine>>,
    /// NEW_ENTRY · LOT_LINES: the close-confirmed invalidation line, a decimal string; `NONE`
    /// clears it (a `LOT_LINES` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    invalidation_line: Option<String>,
}

/// One leg or line of a person's ticket as the desk sends it: decimal strings, the price at the
/// market's scale and whole shares.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TicketLine {
    price: String,
    qty: String,
}

/// The value of `invalidation_line` that clears the line (a `LOT_LINES`).
const INVALIDATION_NONE: &str = "NONE";

/// The playbooks a human entry may name (§9-3): the pullback and the breakout
/// playbook, spelled as the runtime spells them. The door never picks one.
const HUMAN_PLAYBOOKS: [stock_strategy::playbook::Playbook; 2] = [
    stock_strategy::playbook::Playbook::Pull,
    stock_strategy::playbook::Playbook::Brk,
];

impl OrderAsk {
    /// The ledger key of each field that is present, in declaration order.
    fn present(&self) -> Vec<&'static str> {
        [
            ("instrument_id", self.instrument_id.is_some()),
            ("side", self.side.is_some()),
            ("order_type", self.order_type.is_some()),
            ("qty", self.qty.is_some()),
            ("limit_price", self.limit_price.is_some()),
            ("tif", self.tif.is_some()),
            ("stop_line", self.stop_line.is_some()),
            ("tp_line", self.tp_line.is_some()),
            ("confirm_high_value", self.confirm_high_value.is_some()),
            ("playbook", self.playbook.is_some()),
            ("stop", self.stop.is_some()),
            ("tp", self.tp.is_some()),
            ("qty_basis", self.qty_basis.is_some()),
            ("pct_bp", self.pct_bp.is_some()),
            ("amount", self.amount.is_some()),
            ("confirm_deviation", self.confirm_deviation.is_some()),
            ("legs", self.legs.is_some()),
            ("stop_lines", self.stop_lines.is_some()),
            ("tp_lines", self.tp_lines.is_some()),
            ("invalidation_line", self.invalidation_line.is_some()),
        ]
        .into_iter()
        .filter_map(|(key, here)| here.then_some(key))
        .collect()
    }
}

/// Shares are whole on both markets (`Qty::new(_, 0)` system-wide, lead 6e
/// 2026-10-14) — a fractional quantity is refused, never rounded.
const QTY_SCALE: u8 = 0;

/// The fields each kind takes ([`order_entries`]); a kind not named takes none.
fn order_fields(kind: &str) -> &'static [&'static str] {
    match kind {
        "NEW_ENTRY" => &[
            "instrument_id",
            "side",
            "order_type",
            "qty",
            "limit_price",
            "tif",
            "stop_line",
            "tp_line",
            "confirm_high_value",
            "playbook",
            "qty_basis",
            "pct_bp",
            "amount",
            "confirm_deviation",
            "legs",
            "stop_lines",
            "tp_lines",
            "invalidation_line",
        ],
        "ADD" => &[
            "order_type",
            "qty",
            "limit_price",
            "tif",
            "confirm_high_value",
            "qty_basis",
            "pct_bp",
            "amount",
            "confirm_deviation",
            "legs",
        ],
        "REDUCE" => &[
            "qty",
            "order_type",
            "limit_price",
            "tif",
            "confirm_high_value",
            "qty_basis",
            "pct_bp",
            "amount",
            "confirm_deviation",
        ],
        "EXIT" => &[
            "order_type",
            "limit_price",
            "tif",
            "confirm_high_value",
            "confirm_deviation",
        ],
        // A correction's own amount and distance confirmations (lead 10-15, T2.6 follow-up): the
        // person confirmed the original order, not the corrected one.
        "ORDER_MODIFY" => &[
            "qty",
            "limit_price",
            "confirm_high_value",
            "confirm_deviation",
        ],
        "STOP_RAISE" => &["stop"],
        // Absent retires the line; nothing else is taken.
        "TP_LINE" => &["tp"],
        // Owner ticket design 2026-10-19: the lot's sections, at least one.
        "LOT_LINES" => &["stop_lines", "tp_lines", "invalidation_line", "legs"],
        _ => &[],
    }
}

/// A field's name on the operator's screen.
fn field_label(key: &str) -> &'static str {
    match key {
        "instrument_id" => "종목",
        "side" => "매수·매도",
        "order_type" => "주문 방식",
        "qty" => "수량",
        "limit_price" => "지정가",
        "tif" => "체결 조건",
        "stop_line" => "손절선",
        "tp_line" => "익절선",
        "confirm_high_value" => "고액 확인",
        "playbook" => "플레이북",
        "stop" => "새 손절가",
        "tp" => "익절선",
        "qty_basis" => "수량 기준",
        "pct_bp" => "비율",
        "amount" => "금액",
        "confirm_deviation" => "호가 거리 확인",
        "legs" => "분할 매수",
        "stop_lines" => "손절선들",
        "tp_lines" => "익절선들",
        "invalidation_line" => "무효화 선",
        _ => "주문 칸",
    }
}

/// A positive decimal string at exactly `scale` places or fewer — never
/// rounded: a price finer than the market's scale or a fractional share is
/// refused.
fn order_amount(key: &str, text: &str, scale: u8) -> Result<Fixed, Refused> {
    let bad = || {
        unprocessable(
            "DESK_ORDER_FIELD_INVALID",
            format!(
                "{} {text:?} — 0보다 큰 수, 소수 {scale}자리까지",
                field_label(key)
            ),
        )
    };
    let (whole, frac) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
        || (text.contains('.') && frac.is_empty())
        || frac.len() > usize::from(scale)
    {
        return Err(bad());
    }
    let digits = format!("{whole}{frac:0<width$}", width = usize::from(scale));
    let raw: i64 = digits.parse().map_err(|_| bad())?;
    if raw <= 0 {
        return Err(bad());
    }
    Fixed::new(raw, scale).map_err(|_| bad())
}

/// The ledger payload of `kind` on `market` from the desk's order fields ([`order_entries`])
/// with no quantity for the door to size — the tests' and every non-sized order's.
#[cfg(test)]
fn order_payload(
    kind: &str,
    market: &str,
    ask: Option<&OrderAsk>,
) -> Result<HumanPayload, Refused> {
    let (entries, basis) = order_entries(kind, market, ask)?;
    if basis.is_some() {
        return Err(unprocessable(
            "DESK_ORDER_FIELD_MISSING",
            "수량 기준이 금액 · 비율이면 수량은 받을 때 서버가 정함",
        ));
    }
    payload_of(entries, None)
}

/// The ledger payload of the checked `entries`, with the door's sized whole shares as `qty`.
fn payload_of(
    mut entries: BTreeMap<String, PayloadValue>,
    sized: Option<&SizedLine>,
) -> Result<HumanPayload, Refused> {
    if let Some(sized) = sized {
        let qty = sized
            .qty
            .parse::<i64>()
            .ok()
            .and_then(|qty| Fixed::new(qty, QTY_SCALE).ok())
            .ok_or_else(|| unprocessable("INVALID_BODY", "서버가 정한 수량을 싣지 못함"))?;
        entries.insert("qty".into(), PayloadValue::Amount(qty));
    }
    HumanPayload::new(entries).map_err(|error| unprocessable("INVALID_BODY", error.to_string()))
}

/// The checked entries of `kind`'s ledger payload on `market` from the desk's order fields,
/// and the door's own rules (§9-6): a kind takes only its fields; NEW_ENTRY names its
/// instrument, `BUY`, type, quantity (or its basis), time in force and **stop line**; a person's
/// order is a `LIMIT` with its limit price (T2.6 — `MARKET` is [`DESK_ORDER_MARKET_REMOVED`]);
/// OPG on KR only; CLS on US only; amounts positive at the market's scales. With them the
/// basis the door is to size the quantity on (`AMOUNT` · `CASH_PCT`), `None` when the shares
/// are stated. What the runtime and the preflight judge — tick, price band, fee, buying power,
/// sellable quantity, the venue — stays theirs; this only refuses what no venue could read.
fn order_entries(
    kind: &str,
    market: &str,
    ask: Option<&OrderAsk>,
) -> Result<(BTreeMap<String, PayloadValue>, Option<Basis>), Refused> {
    let fields = order_fields(kind);
    let mut ask = ask.cloned().unwrap_or_default();
    let present = ask.present();
    if fields.is_empty() {
        return if present.is_empty() {
            Ok((BTreeMap::new(), None))
        } else {
            Err(unprocessable(
                "DESK_PAYLOAD_NOT_ACCEPTED",
                format!("{kind} 명령은 주문 칸을 받지 않음"),
            ))
        };
    }
    if let Some(extra) = present.iter().copied().find(|key| !fields.contains(key)) {
        return Err(unprocessable(
            "DESK_ORDER_FIELD_INVALID",
            format!("{kind} 명령은 {} 칸을 받지 않음", field_label(extra)),
        ));
    }
    let missing = |key: &str| {
        unprocessable(
            "DESK_ORDER_FIELD_MISSING",
            format!("{kind} 명령에 {} 칸이 없음", field_label(key)),
        )
    };
    let invalid = |key: &str, why: &str| {
        unprocessable(
            "DESK_ORDER_FIELD_INVALID",
            format!("{} — {why}", field_label(key)),
        )
    };
    // Owner ticket design 2026-10-19: legs are the form of `limit_price` + `qty` with later
    // legs — the first leg is the order itself, so every rule of the order reads it as before.
    if let Some(legs) = ask.legs.clone().filter(|_| kind != "LOT_LINES") {
        if let Some(beside) = ["qty", "limit_price", "qty_basis", "pct_bp", "amount"]
            .into_iter()
            .find(|key| present.contains(key))
        {
            return Err(unprocessable(
                DESK_TICKET_LINES_INVALID,
                format!(
                    "분할 매수는 {} 칸과 함께 보내지 않음 — 첫 다리가 그 주문의 가격과 수량",
                    field_label(beside)
                ),
            ));
        }
        let Some(first) = legs.first().filter(|_| legs.len() <= TICKET_LEGS_MAX) else {
            return Err(unprocessable(
                DESK_TICKET_LINES_INVALID,
                format!("분할 매수는 1–{TICKET_LEGS_MAX}개"),
            ));
        };
        ask.limit_price = Some(first.price.clone());
        ask.qty = Some(first.qty.clone());
    }
    // A person's order states its type (a `LIMIT`, T2.6) and its quantity or the basis the
    // door sizes it on (below); a new entry its stop — one line or the lines.
    if kind == "NEW_ENTRY" && ask.stop_line.is_none() && ask.stop_lines.is_none() {
        return Err(missing("stop_line"));
    }
    let required: &[&str] = match kind {
        "NEW_ENTRY" => &["instrument_id", "side", "order_type", "tif"],
        "ADD" => &["order_type", "tif"],
        "REDUCE" | "EXIT" => &["order_type"],
        "STOP_RAISE" => &["stop"],
        _ => &[],
    };
    if let Some(key) = required.iter().copied().find(|key| !present.contains(key)) {
        return Err(missing(key));
    }
    if kind == "ORDER_MODIFY"
        && !present
            .iter()
            .any(|key| matches!(*key, "qty" | "limit_price"))
    {
        return Err(unprocessable(
            "DESK_ORDER_FIELD_MISSING",
            "정정은 수량이나 지정가 중 하나는 바꾼다",
        ));
    }
    let price_scale = MarketId::from_code(market)
        .map_err(|_| unprocessable("TARGET_REFUSED", format!("시장 {market} 은 KR·US 가 아님")))?
        .price_scale();
    let mut entries = BTreeMap::new();
    if let Some(id) = &ask.instrument_id {
        let id = id.trim();
        if id.is_empty()
            || id.len() > 32
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'.' | b'/' | b'-'))
        {
            return Err(invalid("instrument_id", "러너 종목 id 형식이 아님"));
        }
        entries.insert("instrument_id".into(), PayloadValue::Text(id.to_string()));
    }
    if let Some(side) = &ask.side {
        if side != "BUY" {
            return Err(invalid(
                "side",
                "신규 진입은 매수만 — 매도는 보유 종목의 줄이기·청산",
            ));
        }
        entries.insert("side".into(), PayloadValue::Text(side.clone()));
    }
    if let Some(order_type) = &ask.order_type {
        match order_type.as_str() {
            "LIMIT" => {}
            "MARKET" => {
                return Err(unprocessable(
                    DESK_ORDER_MARKET_REMOVED,
                    "시장가 주문은 없음 — 지정가만: 매수는 미리보기의 추격 상한 가격(chase_limit), 매도는 매수 1호가를 지정가로",
                ));
            }
            _ => return Err(invalid("order_type", "지정가(LIMIT)만")),
        }
        entries.insert("order_type".into(), PayloadValue::Text(order_type.clone()));
    }
    // A limit price with every order (all are LIMIT); a correction may move the
    // price of the limit order it names without restating the type.
    let limit = ask.order_type.as_deref() == Some("LIMIT");
    match (&ask.limit_price, ask.order_type.is_some(), limit) {
        (None, _, true) => return Err(missing("limit_price")),
        (Some(_), false, _) if kind != "ORDER_MODIFY" => {
            return Err(missing("order_type"));
        }
        _ => {}
    }
    if let Some(tif) = &ask.tif {
        if ask.order_type.is_none() {
            return Err(missing("order_type"));
        }
        match (tif.as_str(), market) {
            ("DAY", _) | ("OPG", "KR") => {}
            ("CLS", "US") if limit => {}
            ("OPG", _) => {
                return Err(unprocessable(
                    "DESK_ORDER_TIF_REFUSED",
                    "장 시작 동시호가(OPG)는 국장 주문만",
                ));
            }
            ("CLS", _) => {
                return Err(unprocessable(
                    "DESK_ORDER_TIF_REFUSED",
                    "장 마감 주문(CLS)은 미장 지정가 주문만",
                ));
            }
            _ => return Err(invalid("tif", "당일(DAY) · 시가(OPG) · 종가(CLS) 중 하나")),
        }
        entries.insert("tif".into(), PayloadValue::Text(tif.clone()));
    }
    for (key, text, scale) in [
        ("qty", &ask.qty, QTY_SCALE),
        ("limit_price", &ask.limit_price, price_scale),
        ("stop_line", &ask.stop_line, price_scale),
        ("tp_line", &ask.tp_line, price_scale),
        ("stop", &ask.stop, price_scale),
        ("tp", &ask.tp, price_scale),
    ] {
        if let Some(text) = text {
            entries.insert(
                key.into(),
                PayloadValue::Amount(order_amount(key, text.trim(), scale)?),
            );
        }
    }
    if let Some(playbook) = &ask.playbook {
        let Some(known) = HUMAN_PLAYBOOKS
            .iter()
            .find(|p| p.code() == playbook.as_str())
        else {
            return Err(invalid(
                "playbook",
                "눌림 · 돌파 플레이북 중 하나(없으면 이 칸을 보내지 않음 — 존 기계 없는 관리)",
            ));
        };
        entries.insert(
            "playbook".into(),
            PayloadValue::Text(known.code().to_string()),
        );
    }
    ticket_entries(kind, &ask, price_scale, &mut entries)?;
    match ask.confirm_high_value {
        Some(true) => {
            entries.insert("confirm_high_value".into(), PayloadValue::Count(1));
        }
        Some(false) => {
            return Err(invalid(
                "confirm_high_value",
                "확인하지 않은 주문은 이 칸을 보내지 않음",
            ));
        }
        None => {}
    }
    // T2.6: the quantity as stated (whole shares), or the basis the door sizes it on at
    // acceptance (`AMOUNT` · `CASH_PCT`) — the preview's own rule ([`basis_of`]).
    let qty = match entries.get("qty") {
        Some(PayloadValue::Amount(qty)) => Some(*qty),
        _ => None,
    };
    let pct_bp = ask.pct_bp.map(|bp| bp.to_string());
    let basis = basis_of(
        ask.qty_basis.as_deref(),
        qty,
        pct_bp.as_deref(),
        ask.amount.as_deref().map(str::trim),
        price_scale,
    )
    .map_err(|(field, why)| {
        unprocessable(
            "DESK_ORDER_FIELD_INVALID",
            format!("{} — {why}", field_label(field)),
        )
    })?;
    let sized = basis.filter(|basis| !matches!(basis, Basis::Shares(_)));
    if matches!(kind, "NEW_ENTRY" | "ADD" | "REDUCE") && qty.is_none() && sized.is_none() {
        return Err(missing("qty"));
    }
    Ok((entries, sized))
}

/// Most legs a ticket buys in (`stock_runtime::human::MAX_LEGS`).
const TICKET_LEGS_MAX: usize = stock_runtime::human::MAX_LEGS;
/// Most stop lines a lot keeps (`stock_runtime::human::MAX_STOP_LINES`).
const TICKET_STOPS_MAX: usize = stock_runtime::human::MAX_STOP_LINES;
/// Most take-profit lines a lot keeps (`stock_runtime::human::MAX_TP_LINES`).
const TICKET_TPS_MAX: usize = stock_runtime::human::MAX_TP_LINES;

/// A ticket's sections as the ledger's indexed keys (owner ticket design 2026-10-19,
/// `stock_runtime::human`): `legs` — the count, and each later leg's `leg_<i>_price` ·
/// `leg_<i>_qty` (the first is the order's `limit_price` · `qty`) —, `stop_lines` · `tp_lines` —
/// the count and each line's `stop_<i>_*` · `tp_<i>_*` —, and `invalidation` (the price) or
/// `invalidation_clear` (the count 1). Counts, single-line forms and decimals only: what the legs
/// and lines mean against the order and the lot is the runtime's to judge.
fn ticket_entries(
    kind: &str,
    ask: &OrderAsk,
    price_scale: u8,
    entries: &mut BTreeMap<String, PayloadValue>,
) -> Result<(), Refused> {
    let invalid = |why: String| unprocessable(DESK_TICKET_LINES_INVALID, why);
    let lot = kind == "LOT_LINES";
    if let Some(legs) = &ask.legs {
        if lot {
            // The unfilled legs kept (lead decision 2): every other one is withdrawn.
            if legs.len() > TICKET_LEGS_MAX {
                return Err(invalid(format!("남길 매수 다리는 {TICKET_LEGS_MAX}개까지")));
            }
            put_lines(entries, "keep_legs", "keep", legs, 0, price_scale)?;
        } else {
            put_lines(entries, "legs", "leg", legs, 1, price_scale)?;
        }
    }
    if let Some(stops) = &ask.stop_lines {
        if ask.stop_line.is_some() {
            return Err(invalid(
                "손절선은 한 줄(stop_line) 또는 여러 줄(stop_lines) 중 하나로".to_owned(),
            ));
        }
        if stops.is_empty() || stops.len() > TICKET_STOPS_MAX {
            return Err(invalid(format!("손절선은 1–{TICKET_STOPS_MAX}줄")));
        }
        put_lines(entries, "stop_lines", "stop", stops, 0, price_scale)?;
    }
    if let Some(tps) = &ask.tp_lines {
        if ask.tp_line.is_some() {
            return Err(invalid(
                "익절선은 한 줄(tp_line) 또는 여러 줄(tp_lines) 중 하나로".to_owned(),
            ));
        }
        if tps.len() > TICKET_TPS_MAX {
            return Err(invalid(format!("익절선은 {TICKET_TPS_MAX}줄까지")));
        }
        // A new entry's none is no section; a lot's `[]` removes every line.
        if lot || !tps.is_empty() {
            put_lines(entries, "tp_lines", "tp", tps, 0, price_scale)?;
        }
    }
    if let Some(line) = &ask.invalidation_line {
        let line = line.trim();
        if line == INVALIDATION_NONE {
            if !lot {
                return Err(invalid(
                    "새 진입의 무효화 선은 가격 — 없으면 이 칸을 보내지 않음".to_owned(),
                ));
            }
            entries.insert("invalidation_clear".into(), PayloadValue::Count(1));
        } else {
            entries.insert(
                "invalidation".into(),
                PayloadValue::Amount(order_amount("invalidation_line", line, price_scale)?),
            );
        }
    }
    if lot
        && ask.stop_lines.is_none()
        && ask.tp_lines.is_none()
        && ask.invalidation_line.is_none()
        && ask.legs.is_none()
    {
        return Err(unprocessable(
            "DESK_ORDER_FIELD_MISSING",
            "LOT_LINES 는 손절선들 · 익절선들 · 무효화 선 · 남길 매수 다리 중 하나는 바꾼다",
        ));
    }
    Ok(())
}

/// `lines` under `count_key` (their count) and `<prefix>_<i>_price` · `<prefix>_<i>_qty` (`i`
/// from 1), the first `skip` of them counted but not written (a ticket's first leg is the order's
/// own price and shares) — each a positive decimal at `price_scale` and whole shares.
fn put_lines(
    entries: &mut BTreeMap<String, PayloadValue>,
    count_key: &'static str,
    prefix: &str,
    lines: &[TicketLine],
    skip: usize,
    price_scale: u8,
) -> Result<(), Refused> {
    let count = i64::try_from(lines.len())
        .map_err(|_| unprocessable(DESK_TICKET_LINES_INVALID, "줄이 너무 많음"))?;
    entries.insert(count_key.into(), PayloadValue::Count(count));
    for (index, line) in lines.iter().enumerate().skip(skip) {
        let n = index + 1;
        entries.insert(
            format!("{prefix}_{n}_price"),
            PayloadValue::Amount(order_amount(count_key, line.price.trim(), price_scale)?),
        );
        entries.insert(
            format!("{prefix}_{n}_qty"),
            PayloadValue::Amount(order_amount(count_key, line.qty.trim(), QTY_SCALE)?),
        );
    }
    Ok(())
}

/// The whole shares of a person's order asked on `basis` (T2.6), sized now on the account's
/// capacity at this instant — the order preview's own reader and arithmetic
/// (`analysis::order_preview::{capacity, sizing}`), so the window's `sizing.qty` and the door
/// agree on one basis. A `BUY` (`NEW_ENTRY` · `ADD`) on the account's orderable cash with the
/// account's fee inside the budget; a `REDUCE` on the sellable shares of its lot. The capacity
/// is read from the door's own state directory (`runtime.sqlite`, the execd's status files) and
/// the deployment's files the surface serves (the shadow config, the broker view).
///
/// # Errors
///
/// `409` with the registered cause when the capacity does not read or is stale
/// (`CASH_UNKNOWN` · `CASH_STALE` · `SELLABLE_UNKNOWN`) or the basis buys no whole share
/// (`QTY_ZERO_AT_BASIS`); `422` for a basis that cannot be sized as asked.
fn sized_order(
    store: &Store,
    config: &CommandConfig,
    asked: &Asked,
    entries: &BTreeMap<String, PayloadValue>,
    basis: Basis,
    market: &str,
    now_ns: i64,
) -> Result<SizedLine, Refused> {
    let conflict = |(cause, why): sizing::Refusal| Refused(StatusCode::CONFLICT, cause, why);
    let account = asked.account();
    let lane = config
        .order_account(account)
        .map(|o| o.lane)
        .ok_or_else(|| {
            Refused(
                StatusCode::CONFLICT,
                "NOT_ALLOWED",
                format!("계좌 {account} 는 배포가 선언한 주문 계좌가 아님"),
            )
        })?;
    let market_id = MarketId::from_code(market)
        .map_err(|_| unprocessable("TARGET_REFUSED", format!("시장 {market} 은 KR·US 가 아님")))?;
    let side = if asked.kind == "REDUCE" {
        stock_position::Side::Sell
    } else {
        stock_position::Side::Buy
    };
    let Some(PayloadValue::Amount(price)) = entries.get("limit_price") else {
        return Err(unprocessable(
            sizing::PRICE_REQUIRED,
            "금액 · 비율로 수량을 정하려면 지정가가 있어야 함",
        ));
    };
    let price = *price;
    let lot = (side == stock_position::Side::Sell).then_some(asked.target.id.as_str());
    let capacity = capacity::read(
        store,
        &config.state_dir,
        &capacity::Ask {
            lane,
            account,
            side,
            market: market_id,
            lot,
            instruments: &[],
        },
        now_ns,
    )
    .map_err(conflict)?;
    // A buy's budget holds its fee: an account whose fee schedule does not read is not sized.
    let fees = super::outlook::shadow(store.runtime_config())
        .ok()
        .and_then(|(shadow, _)| shadow.order_fees(account));
    if side == stock_position::Side::Buy && fees.is_none() {
        return Err(Refused(
            StatusCode::CONFLICT,
            sizing::CASH_UNKNOWN,
            "이 계좌의 수수료 표를 읽지 못해 수수료를 넣은 수량을 정하지 않음 — 주 수로 보낸다"
                .to_string(),
        ));
    }
    let fee_at = fees.as_ref().map(|fees| {
        move |side: stock_position::Side, price: Fixed, qty: i64| -> Result<Fixed, String> {
            let qty = Fixed::new(qty, QTY_SCALE).map_err(|error| error.to_string())?;
            fees.fill_fee(side, price, qty)
                .map_err(|error| error.to_string())
        }
    });
    let fee = fee_at.as_ref().map(|fee| fee as sizing::FeeOf<'_>);
    let found =
        sizing::size(side, basis, Some(price), Some(&capacity), fee).map_err(|(cause, why)| {
            if cause == sizing::PRICE_REQUIRED {
                unprocessable(cause, why)
            } else {
                Refused(StatusCode::CONFLICT, cause, why)
            }
        })?;
    Ok(SizedLine {
        qty: found.qty.to_string(),
        basis: basis.code().to_string(),
        pct_bp: match basis {
            Basis::CashPct(bp) => Some(bp),
            _ => None,
        },
        amount: match basis {
            Basis::Amount(amount) => Some(read::fixed(amount)),
            _ => None,
        },
        price: read::fixed(price),
        capacity: SizedCapacity {
            amount: read::fixed(capacity.amount),
            unit: capacity.unit.to_string(),
            source: capacity.source.to_string(),
            as_of: capacity.as_of.clone(),
        },
        cash_needed: found.cash_needed.map(read::fixed),
        sized_at: rfc3339_micros(now_ns.div_euclid(1_000)).unwrap_or_default(),
    })
}

/// The reason journal as read: every asked command by id, and the lines that
/// did not parse (reported, never silently dropped).
#[derive(Default)]
struct Journal {
    asked: BTreeMap<String, Asked>,
    /// `(1-based line, why)`.
    defects: Vec<(usize, String)>,
}

impl Journal {
    fn defects_json(&self) -> Vec<Value> {
        self.defects
            .iter()
            .map(|(line, reason)| json!({"line": line, "reason": reason}))
            .collect()
    }
}

/// Reads [`REASONS_FILE`]. A missing file is an empty journal; any other read
/// failure is an error — a journal that cannot be read is not "no reasons".
fn read_asked(path: &Path) -> std::io::Result<Journal> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Journal::default());
        }
        Err(error) => return Err(error),
    };
    let mut journal = Journal::default();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Asked>(line) {
            Ok(asked) => {
                journal.asked.insert(asked.command_id.clone(), asked);
            }
            Err(error) => journal.defects.push((index + 1, error.to_string())),
        }
    }
    Ok(journal)
}

/// Appends one line with a single write (line and newline together), then
/// fsyncs.
fn append_asked(path: &Path, asked: &Asked) -> std::io::Result<()> {
    let mut line = serde_json::to_string(asked).map_err(std::io::Error::other)?;
    line.push('\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(line.as_bytes())?;
    file.sync_all()
}

// ── receipts ─────────────────────────────────────────────────────────────────

fn ns_text(ns: i64) -> Option<String> {
    rfc3339_micros(ns.div_euclid(1_000))
}

/// The asked line of `id`, or why the receipt has no reason.
fn asked_of<'j>(
    journal: &'j std::io::Result<Journal>,
    id: &str,
) -> (Option<&'j Asked>, Option<String>) {
    match journal {
        Ok(journal) => match journal.asked.get(id) {
            Some(asked) => (Some(asked), None),
            None if journal.defects.is_empty() => (
                None,
                Some("데스크 사유 기록에 없음(데스크 밖에서 보낸 명령)".to_string()),
            ),
            None => (
                None,
                Some(format!(
                    "데스크 사유 기록에 없음 — 읽지 못한 줄 {}개 중 하나일 수 있음",
                    journal.defects.len()
                )),
            ),
        },
        Err(error) => (None, Some(format!("사유 기록을 읽지 못함 — {error}"))),
    }
}

/// The lot `position_id`'s `state_revision` in `state_dir`'s `runtime.sqlite` — the row the
/// runtime reads for a `POSITION` target (`service/durable/control.rs` `position`): `Ok(None)`
/// when it holds no such lot, `Err` when the file does not read.
fn lot_revision(state_dir: &Path, position_id: &str) -> Result<Option<u64>, String> {
    use rusqlite::OptionalExtension;
    let (db, conn) = read::open_checked(
        state_dir,
        read::RUNTIME_DB,
        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
    );
    let conn = conn.ok_or_else(|| {
        db.reason
            .clone()
            .unwrap_or_else(|| "runtime.sqlite 를 열지 못함".to_string())
    })?;
    conn.query_row(
        "SELECT state_revision FROM open_positions WHERE position_id = ?1",
        [position_id],
        |r| r.get::<_, i64>(0),
    )
    .optional()
    .map_err(|error| error.to_string())?
    .map(|revision| u64::try_from(revision).map_err(|_| format!("음수 state_revision {revision}")))
    .transpose()
}

/// The instrument of lot `position_id` as the runtime holds it (`open_positions`, the row the
/// runtime reads for a `POSITION` target): `Ok(None)` when it holds no such lot, `Err` when the
/// file does not read.
fn lot_instrument(state_dir: &Path, position_id: &str) -> Result<Option<String>, String> {
    use rusqlite::OptionalExtension;
    let (db, conn) = read::open_checked(
        state_dir,
        read::RUNTIME_DB,
        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
    );
    let conn = conn.ok_or_else(|| {
        db.reason
            .clone()
            .unwrap_or_else(|| "runtime.sqlite 를 열지 못함".to_string())
    })?;
    conn.query_row(
        "SELECT instrument_id FROM open_positions WHERE position_id = ?1",
        [position_id],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .map_err(|error| error.to_string())
}

/// The order an `ORDER_MODIFY` corrects, as the runtime reads it when it evaluates the command
/// (`service::durable::control::order_of`): only a `LIMIT` order of this runtime is corrected —
/// a `MARKET` one, or an id the runtime holds no order of (its type unread), is
/// [`DESK_ORDER_MODIFY_NOT_LIMIT`]; a runtime that does not read is `RUNTIME_UNREADABLE`, never a
/// guessed type.
fn modified_order(config: &CommandConfig, intent_id: &str) -> Result<OrderControl, Refused> {
    let unreadable = |why: String| {
        Refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "RUNTIME_UNREADABLE",
            format!(
                "러너 장부(runtime.sqlite)를 읽지 못해 정정할 주문의 종류를 확인할 수 없음 — {why}"
            ),
        )
    };
    let (db, conn) = read::open_checked(
        &config.state_dir,
        read::RUNTIME_DB,
        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
    );
    let conn = conn.ok_or_else(|| {
        unreadable(
            db.reason
                .clone()
                .unwrap_or_else(|| "runtime.sqlite 를 열지 못함".to_string()),
        )
    })?;
    let row = crate::service::durable::control::order_of(&conn, intent_id)
        .map_err(|error| unreadable(error.to_string()))?;
    let not_limit = |why: String| Refused(StatusCode::CONFLICT, DESK_ORDER_MODIFY_NOT_LIMIT, why);
    let Some(row) = row else {
        return Err(not_limit(format!(
            "이 러너가 주문 {intent_id} 를 갖고 있지 않아 지정가 주문인지 확인할 수 없음 — 정정하지 않음(취소한 뒤 새 지정가로)"
        )));
    };
    if row.order.order_type == HumanOrderType::Market {
        return Err(not_limit(
            "시장가 주문은 정정하지 않음 — 정정은 취소 뒤 같은 종류의 새 주문이라 시장가를 다시 내게 됨: 취소한 뒤 새 지정가로"
                .to_string(),
        ));
    }
    Ok(row.order)
}

/// How far a person's limit `price` stands from the filling side's best quote of `instrument` —
/// a `BUY`'s best ask, a `SELL`'s best bid — read by the door now: the collector's quote held to
/// the deployment's quote tolerance (`order_preview::{collector_quote, reservation}`) and the
/// preview's own [`sizing::deviation`], so the window's `needs_confirm` and the door's agree.
/// `Err` = why it cannot be measured.
fn limit_deviation(
    store: &Store,
    config: &CommandConfig,
    market: MarketId,
    side: stock_position::Side,
    instrument: &str,
    price: Fixed,
    now_ns: i64,
) -> Result<(sizing::Deviation, Fixed, &'static str), String> {
    let symbol = read::InstrumentMap::load_cached(&store.runtime_config().shadow_configs)
        .symbol(instrument)
        .map(str::to_owned)
        .ok_or_else(|| format!("배포 설정이 종목 {instrument} 의 거래소 심볼을 잇지 않음"))?;
    let (shadow, _) = super::outlook::shadow(store.runtime_config())
        .map_err(|why| format!("배포 설정을 읽지 못해 호가 허용 시간을 정하지 못함 — {why}"))?;
    let best = collector_quote(&config.state_dir, market, &symbol)
        .map_err(|why| format!("수집기 실시간 호가를 읽지 못함 — {why}"))?;
    let (side_quote, what) = match side {
        stock_position::Side::Buy => (best.ask, "매도 1호가"),
        stock_position::Side::Sell => (best.bid, "매수 1호가"),
    };
    let (quote, _) =
        reservation(side_quote, now_ns, shadow.quote_max_age_ns(), what).map_err(|(_, why)| why)?;
    let found = sizing::deviation(market, side, price, quote)
        .map_err(|why| format!("호가와의 거리를 셀 수 없음 — {why}"))?;
    Ok((found, quote, what))
}

/// The door's checks of a person's limit against the market (lead T2.6 follow-up item 2), at
/// acceptance — a failed or absent preview never becomes an unconfirmed acceptance:
///
/// * an `ORDER_MODIFY` corrects a `LIMIT` order of this runtime only ([`modified_order`]);
/// * a limit — a `NEW_ENTRY`'s or an `ADD`'s `BUY` against the best ask, a `REDUCE`'s or an
///   `EXIT`'s `SELL` against the best bid, a correction's new limit against its order's filling
///   side — that crosses the quote by the window's threshold (`needs_confirm`: 300 bp or 10
///   ticks on the aggressive side; a resting limit never), or whose distance cannot be measured,
///   is [`DESK_ORDER_CONFIRM_REQUIRED`] unless the body carries `confirm_deviation: true`. A
///   correction of the quantity alone moves no price and is not measured.
fn check_limit(
    store: &Store,
    config: &CommandConfig,
    asked: &Asked,
    entries: &BTreeMap<String, PayloadValue>,
    market: &str,
    now_ns: i64,
) -> Result<(), Refused> {
    use stock_position::Side;
    let kind = asked.kind.as_str();
    if !matches!(
        kind,
        "NEW_ENTRY" | "ADD" | "REDUCE" | "EXIT" | "ORDER_MODIFY"
    ) {
        return Ok(());
    }
    let order = if kind == "ORDER_MODIFY" {
        Some(modified_order(config, &asked.target.id)?)
    } else {
        None
    };
    let Some(PayloadValue::Amount(price)) = entries.get("limit_price") else {
        return Ok(());
    };
    if asked.payload.as_ref().and_then(|p| p.confirm_deviation) == Some(true) {
        return Ok(());
    }
    let lot = || match lot_instrument(&config.state_dir, &asked.target.id) {
        Ok(Some(instrument)) => Ok(instrument),
        Ok(None) => Err(format!(
            "러너 장부에 로트 {} 가 없어 종목을 찾지 못함",
            asked.target.id
        )),
        Err(why) => Err(format!(
            "러너 장부를 읽지 못해 로트의 종목을 찾지 못함 — {why}"
        )),
    };
    let (side, instrument) = match (&order, kind) {
        (Some(order), _) => (
            match order.side {
                HumanSide::Buy => Side::Buy,
                HumanSide::Sell => Side::Sell,
            },
            Ok(order.instrument_id.clone()),
        ),
        (None, "NEW_ENTRY") => (
            Side::Buy,
            match entries.get("instrument_id") {
                Some(PayloadValue::Text(id)) => Ok(id.clone()),
                _ => Err("신규 진입에 종목이 없음".to_string()),
            },
        ),
        (None, "ADD") => (Side::Buy, lot()),
        _ => (Side::Sell, lot()),
    };
    let market_id = MarketId::from_code(market)
        .map_err(|_| unprocessable("TARGET_REFUSED", format!("시장 {market} 은 KR·US 가 아님")))?;
    let again = "두 번째 확인(confirm_deviation: true)을 실어 다시 보낸다";
    match instrument.and_then(|instrument| {
        limit_deviation(store, config, market_id, side, &instrument, *price, now_ns)
    }) {
        Ok((found, _, _)) if !found.needs_confirm => Ok(()),
        Ok((found, quote, what)) => Err(Refused(
            StatusCode::CONFLICT,
            DESK_ORDER_CONFIRM_REQUIRED,
            format!(
                "지정가 {} 가 {what} {} 에서 바로 체결되는 쪽으로 {}bp · {}틱 벗어남(문턱 {}bp 또는 {}틱) — {again}",
                read::fixed(*price),
                read::fixed(quote),
                found.bp,
                found.ticks,
                sizing::DEVIATION_CONFIRM_BP,
                sizing::DEVIATION_CONFIRM_TICKS
            ),
        )),
        Err(why) => Err(Refused(
            StatusCode::CONFLICT,
            DESK_ORDER_CONFIRM_REQUIRED,
            format!("지정가와 최우선 호가의 거리를 잴 수 없음 — {why}: {again}"),
        )),
    }
}

/// Whether the command is a protective sell (`REDUCE`, `EXIT` — the runtime's protective
/// handoff), whose `FILL` · `RECONCILE` · `EXPIRY` are the protection's: the ledger's kind, else
/// the asked one.
fn protective(asked: Option<&Asked>, record: Option<&CommandRecord>) -> bool {
    let kind = record
        .map(|r| r.command().kind().code())
        .or_else(|| asked.map(|a| a.kind.as_str()));
    matches!(kind, Some("REDUCE" | "EXIT"))
}

/// The price scale of the market of the order account the asked command names: a lot command's
/// `APPLIED` cause is `<from>-><to>` in raw prices at it. `None` without the asked line or for an
/// account that is no order account.
fn price_scale_of(config: &CommandConfig, asked: Option<&Asked>) -> Option<u8> {
    let market = &config.order_account(asked?.account())?.market;
    MarketId::from_code(market).ok().map(MarketId::price_scale)
}

/// Whether the asked command is a market buy (`NEW_ENTRY` / `ADD` with `MARKET`): the runner
/// sent it as a LIMIT at its ceiling (§9-3 H2 ②), which its order's limit then is. Only a line
/// asked before T2.6 (limit orders only) is one — its receipt still reads so.
fn market_buy(asked: Option<&Asked>) -> bool {
    asked.is_some_and(|a| {
        matches!(a.kind.as_str(), "NEW_ENTRY" | "ADD")
            && a.payload.as_ref().and_then(|p| p.order_type.as_deref()) == Some("MARKET")
    })
}

/// A receipt (`ui.human_command_receipt.v1`); `handoff` = the runner's answer to a person's order
/// and its blank reason ([`HandoffReader::handoff`]).
#[allow(clippy::too_many_arguments)]
fn receipt_value(
    id: &str,
    asked: Option<&Asked>,
    asked_blank: Option<String>,
    record: Option<&CommandRecord>,
    ledger_blank: Option<String>,
    in_flight: bool,
    door_error: Option<String>,
    handoff: (Value, Value),
) -> Value {
    // No ledger row and nothing in flight: FAILED only when this process holds
    // the door's failure; otherwise the outcome is unknown — after a surface
    // restart the stock-human child can outlive it and still write the row.
    let phase = match (record, in_flight, &door_error) {
        (Some(record), _, _) => record.state().code(),
        (None, true, _) => "SENDING",
        (None, false, Some(_)) => "FAILED",
        (None, false, None) => "UNKNOWN",
    };
    // Settled = nothing more will happen without a new action: the door has
    // answered. A row still RECEIVED/DISPATCHED then waits for recovery (the
    // next stock-human run finishes it), which the page shows as such.
    let settled = !in_flight;
    let ledger = record.map(|record| {
        let intake = match record.intake() {
            CommandOutcome::Accepted(_) => "ACCEPTED",
            CommandOutcome::AcceptedStale { .. } => "ACCEPTED_STALE",
            CommandOutcome::Rejected(_) => "REJECTED",
        };
        json!({
            "state": record.state().code(),
            "intake": intake,
            "received_at": ns_text(record.received_at_ns()),
            "applied_at": record.applied_at_ns().and_then(ns_text),
            "expires_at": ns_text(record.command().expires_at_ns()),
            "rejection": record.rejection().map(|r| json!({"reason": r.reason().code(), "detail": r.detail()})),
            "stale_observed": record.stale_observed().iter().map(|s| json!({
                "stage": s.stage().code(),
                "expected_revision": s.expected_revision(),
                "current_revision": s.current_revision(),
                "at": ns_text(s.at_ns()),
            })).collect::<Vec<_>>(),
        })
    });
    let command = record.map(CommandRecord::command);
    let kind = command
        .map(|c| c.kind().code().to_string())
        .or_else(|| asked.map(|a| a.kind.clone()));
    let target = command
        .map(|c| json!({"kind": c.target().kind().code(), "id": c.target().id().as_str()}))
        .or_else(|| asked.map(|a| json!({"kind": a.target.kind, "id": a.target.id})));
    let expected = command
        .map(|c| c.expected_revision())
        .or_else(|| asked.map(|a| a.expected_revision));
    let unknown = (phase == "UNKNOWN").then(|| UNKNOWN_SAYS.to_string());
    let mut ledger = ledger;
    if let Some(row) = ledger.as_mut() {
        // SB-52: a ledger row's blanks — not rejected, not applied yet.
        let state = row["state"].as_str().unwrap_or("상태 없음").to_string();
        blank::reason_nulls(row, |key| match key {
            "rejection" => blank::not_applicable("거부되지 않음(접수됨) — 거부 사유 없음"),
            "applied_at" if state == "REJECTED" => {
                blank::not_applicable("거부된 명령(REJECTED) — 적용 없음")
            }
            "applied_at" => blank::not_ready(
                format!("아직 적용 전 — 원장 상태 {state}(RECEIVED 저장·DISPATCHED 러너 인계)"),
                None,
                None,
                "",
            ),
            _ => blank::unjudgeable(
                format!("명령 원장 행에 {key} 값이 없음"),
                "human.sqlite human_command",
                "값 없음",
            ),
        });
    }
    let mut receipt = json!({
        "command_id": id,
        "kind": kind,
        "target": target,
        "expected_revision": expected,
        "reason": asked.map(|a| a.reason.clone()),
        "reason_blank_reason": asked_blank,
        "asked_at": asked.and_then(|a| a.asked_at.clone()),
        "phase": phase,
        "in_flight": in_flight,
        "settled": settled,
        "ledger": ledger,
        "ledger_blank_reason": ledger_blank
            .or(unknown)
            .or_else(|| record.is_none().then(|| "원장(human.sqlite)에 아직 행이 없음".to_string())),
        "door_error": door_error,
        // §9-3: how the runner acted on a person's order — issued, refused, a correction's case.
        "handoff": handoff.0,
    });
    if receipt["handoff"].is_null() {
        receipt["handoff_blank_reason"] = handoff.1;
    }
    // T2.6: an order whose quantity the door sized states it (absent on every other receipt).
    if let Some(sized) = asked.and_then(|a| a.sized.as_ref()) {
        receipt["sized"] = serde_json::to_value(sized).unwrap_or(Value::Null);
    }
    // A command asked through the tailnet states it (`tailscale:<login>`; absent for the
    // operator's local process).
    if let Some(via) = asked.and_then(|a| a.via.as_ref()) {
        receipt["via"] = json!(via);
    }
    let asked_here = asked.is_some();
    blank::reason_nulls(&mut receipt, |key| match key {
        "door_error" => {
            blank::not_applicable("이 서버가 이 명령의 전달 실패를 받지 않음 — 도어 오류 없음")
        }
        "asked_at" if asked_here => blank::unjudgeable(
            "데스크 사유 기록에 요청 시각이 없음",
            "사유 기록(reasons)",
            "시각 없음",
        ),
        _ => blank::unjudgeable(
            format!("원장 행도 데스크 사유 기록도 없음 — {key} 의 출처 없음"),
            "human.sqlite · 사유 기록(reasons)",
            "기록 없음",
        ),
    });
    receipt
}

impl Gate {
    /// The receipt of `id`, or `None` when this server never saw it and the
    /// ledger has no such row.
    fn receipt(&self, id: &str) -> Option<Value> {
        let setup = self.setup.as_ref()?;
        // The door's side first: the door writes the ledger before it answers,
        // and its answer and the end of "in flight" land under one lock — so a
        // snapshot taken before the ledger read can never pair "not in flight"
        // with a ledger that has not been written yet.
        let (in_flight, door_error, answered) = {
            let inner = self.inner();
            (
                inner.in_flight.as_deref() == Some(id),
                inner.failed.get(id).cloned(),
                inner.answered.get(id).cloned(),
            )
        };
        let journal = read_asked(&setup.config.reasons());
        let (asked, asked_blank) = asked_of(&journal, id);
        let ledger = CommandId::new(id)
            .ok()
            .map(|cid| read_record(&setup.config.human_db(), &cid));
        let (record, ledger_blank) = match ledger {
            Some(Ok(Some(record))) => (Some(record), None),
            Some(Ok(None)) => (answered, None),
            Some(Err(error)) => (
                answered,
                Some(format!("human.sqlite 를 읽지 못함 — {error}")),
            ),
            None => (None, None),
        };
        if asked.is_none() && record.is_none() && !in_flight && door_error.is_none() {
            return None;
        }
        let handoff = HandoffReader::open(&setup.config.state_dir).handoff(
            id,
            market_buy(asked),
            protective(asked, record.as_ref()),
            price_scale_of(&setup.config, asked),
        );
        Some(receipt_value(
            id,
            asked,
            asked_blank,
            record.as_ref(),
            ledger_blank,
            in_flight,
            door_error,
            handoff,
        ))
    }
}

// ── the POST ─────────────────────────────────────────────────────────────────

/// A refused request: status, error code, message.
#[derive(Debug)]
pub(super) struct Refused(
    pub(super) StatusCode,
    pub(super) &'static str,
    pub(super) String,
);

impl Refused {
    pub(super) fn response(self) -> Response {
        json_error(self.0, self.1, &self.2)
    }
}

fn unprocessable(code: &'static str, message: impl Into<String>) -> Refused {
    Refused(StatusCode::UNPROCESSABLE_ENTITY, code, message.into())
}

/// Origin, content type, fetch site and token — before the body is read.
pub(super) fn check_headers(gate: &Gate, headers: &HeaderMap) -> Result<(), Refused> {
    let forbidden = |code, message: &str| Refused(StatusCode::FORBIDDEN, code, message.to_string());
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| forbidden("HOST_NOT_LOOPBACK", "Host 없음"))?;
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            forbidden(
                "ORIGIN_REFUSED",
                "명령은 이 서버가 준 페이지에서만(Origin 없음)",
            )
        })?;
    if origin != format!("http://{host}") && !super::server::proxied_same_origin(origin, host) {
        return Err(forbidden(
            "ORIGIN_REFUSED",
            "명령은 이 서버가 준 페이지에서만(Origin 이 이 서버와 다름)",
        ));
    }
    if let Some(site) = headers.get("sec-fetch-site")
        && site.as_bytes() != b"same-origin"
    {
        return Err(forbidden(
            "ORIGIN_REFUSED",
            "같은 출처 요청만(Sec-Fetch-Site)",
        ));
    }
    let json_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"));
    if !json_type {
        return Err(Refused(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "CONTENT_TYPE_REFUSED",
            "Content-Type 은 application/json 만".to_string(),
        ));
    }
    let token_ok = headers
        .get(TOKEN_HEADER)
        .is_some_and(|v| same_bytes(v.as_bytes(), gate.token.as_bytes()));
    if !token_ok {
        return Err(forbidden(
            "TOKEN_REFUSED",
            "데스크 토큰이 없거나 다름 — GET /api/v1/commands 로 새로 받는다",
        ));
    }
    Ok(())
}

fn check_body(bytes: &[u8], config: &CommandConfig) -> Result<(Asked, HumanCommandKind), Refused> {
    let mut asked: Asked = serde_json::from_slice(bytes).map_err(|error| {
        unprocessable("INVALID_BODY", format!("본문이 명령 계약과 다름 — {error}"))
    })?;
    if asked.asked_at.is_some() {
        return Err(unprocessable("INVALID_BODY", "asked_at 은 서버가 적는다"));
    }
    if asked.sized.is_some() {
        return Err(unprocessable("INVALID_BODY", "sized 는 서버가 적는다"));
    }
    if asked.via.is_some() {
        return Err(unprocessable("INVALID_BODY", "via 는 서버가 적는다"));
    }
    let id = asked.command_id.as_str();
    let id_ok = id.starts_with(ID_PREFIX)
        && (ID_PREFIX.len() + 8..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !id_ok {
        return Err(unprocessable(
            "INVALID_COMMAND_ID",
            format!(
                "command_id 는 `{ID_PREFIX}` 로 시작하는 영숫자·-·_ {}–64자",
                ID_PREFIX.len() + 8
            ),
        ));
    }
    let kind = HumanCommandKind::from_code(&asked.kind)
        .ok()
        .filter(|kind| OFFERED.contains(kind))
        .ok_or_else(|| {
            unprocessable(
                "KIND_NOT_OFFERED",
                format!(
                    "데스크가 보내는 명령은 {} 뿐",
                    OFFERED.map(HumanCommandKind::code).join(", ")
                ),
            )
        })?;
    if asked.payload.is_some() && order_fields(&asked.kind).is_empty() {
        return Err(unprocessable(
            "DESK_PAYLOAD_NOT_ACCEPTED",
            format!("{} 명령은 주문 칸을 받지 않음", asked.kind),
        ));
    }
    // The accounts this kind may name ([`CommandConfig::addressable`]).
    let served = config.addressable(kind);
    let wanted = target_kind_of(&asked.kind);
    let system = wanted == EntityKind::System;
    let target_ok = asked.target.kind == wanted.code()
        && !asked.target.id.trim().is_empty()
        && if system {
            asked.account.is_none() && served.contains(&asked.target.id)
        } else {
            asked.account.as_ref().is_some_and(|a| served.contains(a))
        };
    if !target_ok {
        return Err(unprocessable(
            "TARGET_REFUSED",
            if served.is_empty() {
                format!("{} 명령을 받을 계좌가 배포에 없음", asked.kind)
            } else if system {
                format!(
                    "{} 명령의 대상은 러너 명령 통로 계좌 SYSTEM:{} 뿐",
                    asked.kind,
                    served.join(" · SYSTEM:")
                )
            } else {
                format!(
                    "{} 명령의 대상은 {}(보유 로트 · 주문) — 그 계좌(account)가 데스크 주문 계좌 {} 중 하나",
                    asked.kind,
                    wanted.code(),
                    served.join(" · ")
                )
            },
        ));
    }
    let reason = asked.reason.trim();
    if reason.is_empty()
        || reason.chars().count() > REASON_MAX_CHARS
        || reason.chars().any(|c| c.is_control() && c != '\n')
    {
        return Err(unprocessable(
            "REASON_REQUIRED",
            format!("사유는 필수 — 공백이 아닌 {REASON_MAX_CHARS}자 이하(제어 문자 없음)"),
        ));
    }
    // From here on the reason is the trimmed one: the journal stores it and
    // every idempotency comparison uses it.
    asked.reason = reason.to_string();
    Ok((asked, kind))
}

/// What the gate decided for one POST.
enum Accepted {
    /// Already asked (or in flight): answer its receipt, send nothing.
    Known,
    /// New: the submission is on its way (its own thread, [`InFlight`]).
    Sent,
}

/// "This command is in flight", ended exactly once whatever happens to the
/// thread carrying it.
struct InFlight {
    gate: Arc<Gate>,
    id: String,
    done: bool,
}

impl InFlight {
    fn finish(mut self, result: Result<CommandRecord, String>) {
        self.gate.record_answer(&self.id, result);
        self.done = true;
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        if !self.done {
            self.gate.record_answer(
                &self.id,
                Err(
                    "전달 작업이 답 없이 끝남 — 원장에 남았다면 다음 stock-human 실행 때 복구"
                        .to_string(),
                ),
            );
        }
    }
}

impl Gate {
    fn rate(&self) -> Result<(), Refused> {
        let mut inner = self.inner();
        let now = Instant::now();
        while inner
            .posts
            .front()
            .is_some_and(|at| now.duration_since(*at) >= RATE_WINDOW)
        {
            inner.posts.pop_front();
        }
        if inner.posts.len() >= RATE_MAX {
            return Err(Refused(
                StatusCode::TOO_MANY_REQUESTS,
                "RATE_LIMITED",
                format!("{}초에 {RATE_MAX}번까지", RATE_WINDOW.as_secs()),
            ));
        }
        inner.posts.push_back(now);
        Ok(())
    }

    /// Blocking: idempotency, the runtime's current allowance, the reason on
    /// disk, then the submission to hand on.
    fn accept(
        self: &Arc<Self>,
        asked: Asked,
        kind: HumanCommandKind,
        store: &Store,
    ) -> Result<Accepted, Refused> {
        let Some(setup) = &self.setup else {
            return Err(Refused(
                StatusCode::SERVICE_UNAVAILABLE,
                "COMMANDS_NOT_CONFIGURED",
                NOT_CONFIGURED.to_string(),
            ));
        };
        let config = &setup.config;
        let id = CommandId::new(asked.command_id.clone())
            .map_err(|error| unprocessable("INVALID_COMMAND_ID", error.to_string()))?;
        // The inner lock is held from the idempotency check to the in-flight
        // mark, so two POSTs of one id cannot both reach the door.
        let mut inner = self.inner();
        // A journal that cannot be read is not an empty one: idempotency and
        // the reason-before-action rule both depend on it.
        let mut journal = read_asked(&config.reasons()).map_err(|error| {
            Refused(
                StatusCode::SERVICE_UNAVAILABLE,
                "REASONS_UNREADABLE",
                format!("사유 기록을 읽지 못해 받지 않음 — {error}"),
            )
        })?;
        if inner.in_flight.as_deref() == Some(id.as_str()) {
            let known = journal.asked.remove(id.as_str());
            return match known {
                Some(known) if known.same(&asked) => Ok(Accepted::Known),
                _ => Err(Refused(
                    StatusCode::CONFLICT,
                    "COMMAND_ID_CONFLICT",
                    "같은 id 의 다른 명령이 처리 중".to_string(),
                )),
            };
        }
        if let Some(known) = journal.asked.remove(id.as_str()) {
            return if known.same(&asked) {
                Ok(Accepted::Known)
            } else {
                Err(Refused(
                    StatusCode::CONFLICT,
                    "COMMAND_ID_CONFLICT",
                    "이미 다른 내용으로 보낸 id — 새 명령은 새 id 로".to_string(),
                ))
            };
        }
        match read_record(&config.human_db(), &id) {
            Ok(None) => {}
            Ok(Some(_)) => {
                return Err(Refused(
                    StatusCode::CONFLICT,
                    "COMMAND_ID_CONFLICT",
                    "원장에 이미 있는 id — 새 명령은 새 id 로".to_string(),
                ));
            }
            Err(error) => {
                return Err(Refused(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "LEDGER_UNREADABLE",
                    format!("human.sqlite 를 읽지 못함 — {error}"),
                ));
            }
        }
        if let Some(other) = &inner.in_flight {
            return Err(Refused(
                StatusCode::CONFLICT,
                "BUSY",
                format!("다른 명령({other})이 처리 중 — 끝난 뒤 다시"),
            ));
        }
        let now_ns = now_us().saturating_mul(1_000);
        let now = read_now(config, now_ns);
        let account = asked.account().to_string();
        // An order's market is its order account's; an account's switch and the
        // platform's shutdowns carry no order fields, and `block` judges the
        // named account itself (addressable already held it to a declared one).
        let market = match kind {
            _ if ACCOUNT_SWITCH.contains(&kind) => None,
            DRAIN | STOP => None,
            // A live account's ON / OFF names the live account; its market is
            // the one it is declared on.
            LIVE_ENABLE | LIVE_DISABLE => Some(
                config
                    .live_account(&account)
                    .map(|live| live.market.as_str())
                    .ok_or_else(|| {
                        Refused(
                            StatusCode::CONFLICT,
                            "NOT_ALLOWED",
                            format!(
                                "계좌 {account} 는 배포가 선언한 실거래 계좌가 아님 — 켜기 · 끄기는 실거래 계좌에만"
                            ),
                        )
                    })?,
            ),
            // A lot's or an order's kind names the order account that holds
            // it; its market is the one that account is declared on (§9-6).
            _ if ON_ORDER_ACCOUNTS.contains(&kind) => Some(
                config
                    .order_account(&account)
                    .map(|o| o.market.as_str())
                    .ok_or_else(|| {
                        Refused(
                            StatusCode::CONFLICT,
                            "NOT_ALLOWED",
                            format!(
                                "계좌 {account} 는 배포가 선언한 주문 계좌가 아님 — 보유 로트 · 주문 명령은 주문 계좌에만"
                            ),
                        )
                    })?,
            ),
            _ => {
                return Err(Refused(
                    StatusCode::CONFLICT,
                    "NOT_ALLOWED",
                    format!("데스크가 보내지 않는 명령 {}", kind.code()),
                ));
            }
        };
        // The order's fields, judged before the runtime's allowance: a body no
        // venue could read is refused as such, not reported as not running.
        let (entries, basis) = match market {
            Some(market) => order_entries(&asked.kind, market, asked.payload.as_ref())?,
            None => (BTreeMap::new(), None),
        };
        let block = if LIVE_SWITCHES.contains(&kind) {
            self.live_block(kind, &account, &now)
        } else if ON_ORDER_ACCOUNTS.contains(&kind) {
            self.order_block(kind, &account, &now)
        } else if matches!(kind, DRAIN | STOP) {
            self.block(kind, None, &now)
        } else {
            self.block(kind, Some(&account), &now)
        };
        if let Some(block) = block {
            let status = match block {
                Block::NotRunning(_) => StatusCode::SERVICE_UNAVAILABLE,
                Block::NotAllowed(_) => StatusCode::CONFLICT,
            };
            return Err(Refused(status, block.code(), block.reason().to_string()));
        }
        // A risk increase is sent only against the revision the operator saw:
        // the ledger refuses a moved one (`STALE_COMMAND`, no waiver), and so
        // does this surface before anything is written.
        if INCREASES.contains(&kind) {
            // The revision the runtime compares (`human_revision`): a lot's
            // `state_revision` for a POSITION target (an add), else the
            // account's control revision — `block` let a risk increase through
            // only on readable rows.
            let lot = target_kind_of(&asked.kind) == EntityKind::Position;
            let current = if lot {
                lot_revision(&config.state_dir, &asked.target.id).map_err(|why| {
                    Refused(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "RUNTIME_UNREADABLE",
                        format!("러너 장부(runtime.sqlite open_positions)를 읽지 못해 로트 revision 을 확인할 수 없음 — {why}"),
                    )
                })?
            } else {
                now.control(&account).and_then(ControlView::revision)
            };
            if current != Some(asked.expected_revision) {
                return Err(Refused(
                    StatusCode::CONFLICT,
                    "STALE_REVISION",
                    format!(
                        "화면의 revision {} ≠ 지금 {} — 위험을 늘리는 명령은 낡은 화면으로 보내지 않음: 새로 보고 다시",
                        asked.expected_revision,
                        current.map_or_else(
                            || if lot {
                                "없음(러너 장부에 이 로트가 없음)".to_string()
                            } else {
                                "없음(이 계좌의 제어 행을 읽지 못함)".to_string()
                            },
                            |r| r.to_string()
                        )
                    ),
                ));
            }
        }
        // T2.6 follow-up item 2: a limit far from the market on the side that fills at once —
        // or one the door cannot measure — goes only with the window's second confirmation; a
        // correction is of a working limit order only.
        if let Some(market) = market {
            check_limit(store, config, &asked, &entries, market, now_ns)?;
        }
        // T2.6: a percentage or an amount is sized now, on the capacity at this instant; the
        // line keeps what was sized and on what.
        let sized = match (basis, market) {
            (Some(basis), Some(market)) => Some(sized_order(
                store, config, &asked, &entries, basis, market, now_ns,
            )?),
            _ => None,
        };
        let payload = payload_of(entries, sized.as_ref())?;
        let principal = setup
            .principal
            .as_ref()
            .map_err(|off| Refused(StatusCode::CONFLICT, "NOT_ALLOWED", off.clone()))?;
        let field =
            |error: stock_surface::SurfaceError| unprocessable("INVALID_BODY", error.to_string());
        let actor = ActorId::new(principal.as_str()).map_err(field)?;
        let command = HumanCommand::new(
            id.clone(),
            actor.clone(),
            kind,
            EntityRef::new(
                target_kind_of(&asked.kind),
                EntityId::new(asked.target.id.as_str()).map_err(field)?,
            )
            .map_err(field)?,
            asked.expected_revision,
            now_ns,
            now_ns.saturating_add(COMMAND_TTL_NS),
            payload,
        )
        .map_err(field)?;
        let approval = if INCREASES.contains(&kind) {
            // `state_refresh` is this surface's read of the revision the
            // runtime compares (the account's control revision, a lot's
            // `state_revision` for an add), which it has just checked equals
            // the one the operator saw; the confirmation is the operator's.
            crate::human::release_evidence(&id, &actor, asked.expected_revision, now_ns)
                .map_err(field)?
        } else {
            RiskApproval::none()
        };
        let submission = HumanSubmission {
            account: AccountId::new(account.as_str()).map_err(field)?,
            command,
            approval,
        };
        let line = Asked {
            reason: asked.reason.trim().to_string(),
            asked_at: rfc3339_micros(now_ns / 1_000),
            sized,
            ..asked
        };
        append_asked(&config.reasons(), &line).map_err(|error| {
            Refused(
                StatusCode::INTERNAL_SERVER_ERROR,
                "REASON_NOT_RECORDED",
                format!("사유를 기록하지 못해 보내지 않음 — {error}"),
            )
        })?;
        inner.in_flight = Some(id.as_str().to_string());
        drop(inner);
        // The forward runs on its own thread, owned by nothing the request
        // holds: a client that disconnects or a shutdown that drops the
        // request future cannot leave the command "in flight" forever. The
        // guard ends "in flight" and records an outcome on every exit —
        // an answer, a failure, a panic, or a thread that never started.
        let guard = InFlight {
            gate: Arc::clone(self),
            id: id.as_str().to_string(),
            done: false,
        };
        std::thread::Builder::new()
            .name("desk-command".to_string())
            .spawn(move || {
                let result = match &guard.gate.setup {
                    Some(setup) => setup.door.submit(&submission),
                    None => Err(NOT_CONFIGURED.to_string()),
                };
                guard.finish(result);
            })
            .map_err(|error| {
                Refused(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "DOOR_NOT_STARTED",
                    format!("전달 작업을 시작하지 못함 — {error}(사유 기록만 남고 보내지 않음)"),
                )
            })?;
        Ok(Accepted::Sent)
    }

    /// Ends "in flight" for `id` and keeps the door's outcome for its receipt.
    fn record_answer(&self, id: &str, result: Result<CommandRecord, String>) {
        let mut inner = self.inner();
        if inner.in_flight.as_deref() == Some(id) {
            inner.in_flight = None;
        }
        let id = id.to_string();
        match result {
            Ok(record) => {
                inner.answered.insert(id, record);
                while inner.answered.len() > KEPT {
                    inner.answered.pop_first();
                }
            }
            Err(error) => {
                inner.failed.insert(id, error);
                while inner.failed.len() > KEPT {
                    inner.failed.pop_first();
                }
            }
        }
    }
}

// ── routes ───────────────────────────────────────────────────────────────────

/// The three routes, merged into the router by `server::router`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/commands", get(availability).post(post_command))
        .route("/api/v1/commands/receipt", get(receipt))
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn envelope(schema: &'static str, data: &Value, files: &[SourceFile]) -> Published {
    envelope_at(schema, data, files, now_us())
}

fn envelope_at(
    schema: &'static str,
    data: &Value,
    files: &[SourceFile],
    generated_at_us: i64,
) -> Published {
    Published::build_kind(
        SOURCE_KIND,
        schema,
        data,
        files,
        generated_at_us,
        String::new(),
        Effort::Dynamic,
    )
}

/// The command surface (FIX-1025 E17): the controls and the platform's state as the last tick
/// read them (`generated_at` = that read — the desk's next step of a switch waits for one after
/// its last command, `commands.svelte.ts fresh`), the person's own ledger read now; on the
/// command pool, never queued behind the runner's slow reads.
async fn availability(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let gate = Arc::clone(&state.commands);
    let tick = state.store.command_now();
    let built = super::blocking::writes()
        .run("commands", move || {
            let (data, files, at_ns) =
                gate.availability(now_us().saturating_mul(1_000), &tick);
            envelope_at(MODEL, &data, &files, at_ns / 1_000)
        })
        .await;
    match built {
        Ok(published) => no_store(respond(&published, &headers)),
        Err(denied) => denied.response(),
    }
}

type QueryPairs = Result<Query<Vec<(String, String)>>, QueryRejection>;

async fn receipt(State(state): State<AppState>, headers: HeaderMap, query: QueryPairs) -> Response {
    let Ok(Query(pairs)) = query else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "INVALID_QUERY",
            "query is not form-encoded",
        );
    };
    let Some(id) = pairs
        .iter()
        .rev()
        .find(|(k, _)| k == "id")
        .map(|(_, v)| v.clone())
    else {
        return json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_ID",
            "id is required",
        );
    };
    answer_receipt(Arc::clone(&state.commands), id, StatusCode::OK, &headers).await
}

async fn answer_receipt(
    gate: Arc<Gate>,
    id: String,
    status: StatusCode,
    headers: &HeaderMap,
) -> Response {
    let built = super::blocking::reads()
        .run("command_receipt", move || {
            gate.receipt(&id)
                .map(|data| envelope(RECEIPT_MODEL, &data, &[]))
        })
        .await;
    match built {
        Ok(Some(published)) => {
            let mut response = no_store(respond(&published, headers));
            if response.status() == StatusCode::OK {
                *response.status_mut() = status;
            }
            response
        }
        Ok(None) => json_error(
            StatusCode::NOT_FOUND,
            "RECEIPT_UNKNOWN",
            "결과 기록 없음 — 이 id 는 사유 기록에도 원장에도 없음(표면 재기동 뒤일 수 있음)",
        ),
        Err(denied) => denied.response(),
    }
}

async fn post_command(State(state): State<AppState>, request: Request) -> Response {
    let gate = Arc::clone(&state.commands);
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0);
    let (parts, body) = request.into_parts();
    let headers = parts.headers;
    if let Err(refused) = check_headers(&gate, &headers) {
        return refused.response();
    }
    let Some(config) = gate.setup.as_ref().map(|s| s.config.clone()) else {
        return Refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "COMMANDS_NOT_CONFIGURED",
            NOT_CONFIGURED.to_string(),
        )
        .response();
    };
    // The token keeps other origins out; this keeps other local users' processes
    // out — any of them could read the token with a plain GET.
    let checking = Arc::clone(&gate);
    let peer_headers = headers.clone();
    let peer_ok = match peer {
        None => Err(Refused(
            StatusCode::FORBIDDEN,
            "PEER_REFUSED",
            "요청에 접속 주소가 실리지 않음 — 접속 프로세스를 확인할 수 없어 거절".to_string(),
        )),
        Some(peer) => match super::blocking::writes()
            .run("command_peer", move || {
                checking.check_peer(peer, &peer_headers)
            })
            .await
        {
            Ok(checked) => checked,
            Err(super::blocking::Denied::Panicked) => Err(Refused(
                StatusCode::FORBIDDEN,
                "PEER_REFUSED",
                "접속 프로세스 확인 작업 실패 — 거절".to_string(),
            )),
            Err(denied) => return denied.response(),
        },
    };
    let requester = match peer_ok {
        Ok(requester) => requester,
        Err(refused) => return refused.response(),
    };
    if let Err(refused) = gate.rate() {
        let mut response = refused.response();
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        return response;
    }
    let Ok(bytes) = axum::body::to_bytes(body, BODY_MAX).await else {
        return Refused(
            StatusCode::PAYLOAD_TOO_LARGE,
            "BODY_TOO_LARGE",
            format!("본문은 {BODY_MAX}바이트까지"),
        )
        .response();
    };
    let (mut asked, kind) = match check_body(&bytes, &config) {
        Ok(checked) => checked,
        Err(refused) => return refused.response(),
    };
    asked.via = requester.via();
    let id = asked.command_id.clone();
    let deciding = Arc::clone(&gate);
    let store = Arc::clone(&state.store);
    let decided = super::blocking::writes()
        .run("command_accept", move || {
            deciding.accept(asked, kind, &store)
        })
        .await;
    let status = match decided {
        Ok(Ok(Accepted::Known)) => StatusCode::OK,
        // Already on its own thread (`Gate::accept`): the answer is the
        // receipt; the page follows the ledger through the receipt route.
        Ok(Ok(Accepted::Sent)) => StatusCode::ACCEPTED,
        Ok(Err(refused)) => return refused.response(),
        Err(denied) => return denied.response(),
    };
    answer_receipt(gate, id, status, &headers).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stockctl_flag_is_taken_once() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let (found, rest) =
            take_stockctl_flag(args(&["--repo-root", "r", "--stockctl-config", "s.toml"])).unwrap();
        assert_eq!(found, Some(PathBuf::from("s.toml")));
        assert_eq!(rest, args(&["--repo-root", "r"]));
        assert!(take_stockctl_flag(args(&["--stockctl-config"])).is_err());
        assert!(
            take_stockctl_flag(args(&["--stockctl-config", "a", "--stockctl-config", "b"]))
                .is_err()
        );
    }

    fn ask(fields: Value) -> OrderAsk {
        serde_json::from_value(fields).unwrap()
    }

    /// T2.6 follow-up item 2: `confirm_deviation` rides on the five order kinds as the window's
    /// second confirmation — the door reads it, the ledger never carries it (the runtime takes no
    /// such key) — and no other kind takes it; it changes nothing a correction must change.
    #[test]
    fn the_deviation_confirmation_is_the_doors_never_the_ledgers() {
        let entry = json!({"instrument_id": "KR:005930", "side": "BUY", "order_type": "LIMIT",
            "qty": "10", "limit_price": "71200", "tif": "DAY", "stop_line": "68000",
            "confirm_deviation": true});
        let payload = order_payload("NEW_ENTRY", "KR", Some(&ask(entry))).unwrap();
        assert_eq!(payload.get("confirm_deviation"), None);
        assert_eq!(
            payload.get("limit_price"),
            Some(&PayloadValue::Amount(Fixed::new(71_200, 0).unwrap()))
        );
        for (kind, fields) in [
            (
                "ADD",
                json!({"order_type": "LIMIT", "qty": "3", "limit_price": "72000", "tif": "DAY",
                       "confirm_deviation": false}),
            ),
            (
                "REDUCE",
                json!({"qty": "3", "order_type": "LIMIT", "limit_price": "70000",
                       "confirm_deviation": true}),
            ),
            (
                "EXIT",
                json!({"order_type": "LIMIT", "limit_price": "69900", "confirm_deviation": true}),
            ),
            (
                "ORDER_MODIFY",
                json!({"limit_price": "70100", "confirm_deviation": true}),
            ),
        ] {
            let payload = order_payload(kind, "KR", Some(&ask(fields))).unwrap();
            assert_eq!(payload.get("confirm_deviation"), None, "{kind}");
        }
        assert_eq!(
            refused(
                "STOP_RAISE",
                "KR",
                json!({"stop": "68000", "confirm_deviation": true})
            ),
            "DESK_ORDER_FIELD_INVALID"
        );
        assert_eq!(
            refused("ORDER_MODIFY", "KR", json!({"confirm_deviation": true})),
            "DESK_ORDER_FIELD_MISSING",
            "a correction changes the quantity or the limit price"
        );
    }

    fn refused(kind: &str, market: &str, fields: Value) -> &'static str {
        match order_payload(kind, market, Some(&ask(fields))) {
            Ok(payload) => panic!("{kind} {market}: passed as {payload:?}"),
            Err(Refused(_, code, _)) => code,
        }
    }

    /// The door's §9-6 rules: a NEW_ENTRY carries its stop line, every order is a
    /// LIMIT with its price (T2.6 — MARKET is its own refusal), OPG on KR only, CLS
    /// on US only, amounts at the market's scales and never rounded.
    #[test]
    fn an_order_payload_is_built_at_the_market_scales_under_the_door_rules() {
        let entry = json!({"instrument_id": "KR:005930", "side": "BUY", "order_type": "LIMIT",
            "qty": "10", "limit_price": "71200", "tif": "DAY", "stop_line": "68000",
            "tp_line": "80000", "confirm_high_value": true});
        let payload = order_payload("NEW_ENTRY", "KR", Some(&ask(entry.clone()))).unwrap();
        assert_eq!(
            payload.get("limit_price"),
            Some(&PayloadValue::Amount(Fixed::new(71_200, 0).unwrap()))
        );
        assert_eq!(
            payload.get("qty"),
            Some(&PayloadValue::Amount(Fixed::new(10, 0).unwrap()))
        );
        assert_eq!(
            payload.get("confirm_high_value"),
            Some(&PayloadValue::Count(1))
        );
        // §9-3: the playbook rides on NEW_ENTRY as the runtime spells it; none is
        // its absence, any other word is refused, and no other kind takes it.
        assert_eq!(payload.get("playbook"), None);
        let mut pulled = entry.clone();
        pulled["playbook"] = json!(stock_strategy::playbook::Playbook::Pull.code());
        let payload_pb = order_payload("NEW_ENTRY", "KR", Some(&ask(pulled))).unwrap();
        assert_eq!(
            payload_pb.get("playbook"),
            Some(&PayloadValue::Text("PB_PULL".into()))
        );
        for word in ["none", "PB_BRK_PB", "pb_pull", ""] {
            let mut fields = entry.clone();
            fields["playbook"] = json!(word);
            assert_eq!(
                refused("NEW_ENTRY", "KR", fields),
                "DESK_ORDER_FIELD_INVALID",
                "{word:?}"
            );
        }
        assert_eq!(
            refused(
                "ADD",
                "KR",
                json!({"order_type": "LIMIT", "qty": "1", "limit_price": "70000", "tif": "DAY",
                       "playbook": "PB_BRK"})
            ),
            "DESK_ORDER_FIELD_INVALID"
        );
        let us = json!({"instrument_id": "US:BRK.B", "side": "BUY", "order_type": "LIMIT",
            "qty": "3", "limit_price": "412.5", "tif": "CLS", "stop_line": "398.1234"});
        let payload = order_payload("NEW_ENTRY", "US", Some(&ask(us))).unwrap();
        assert_eq!(
            payload.get("limit_price"),
            Some(&PayloadValue::Amount(Fixed::new(4_125_000, 4).unwrap()))
        );

        let without = |key: &str| {
            let mut fields = entry.clone();
            fields.as_object_mut().unwrap().remove(key);
            fields
        };
        let with = |key: &str, value: Value| {
            let mut fields = entry.clone();
            fields[key] = value;
            fields
        };
        assert_eq!(
            refused("NEW_ENTRY", "KR", without("stop_line")),
            "DESK_ORDER_FIELD_MISSING"
        );
        assert_eq!(
            refused("NEW_ENTRY", "KR", without("limit_price")),
            "DESK_ORDER_FIELD_MISSING"
        );
        // T2.6: a market order is refused by its own code, with or without a price, on
        // every kind that takes a type; any other word is a field refusal.
        let mut market = with("order_type", json!("MARKET"));
        assert_eq!(
            refused("NEW_ENTRY", "KR", market.clone()),
            DESK_ORDER_MARKET_REMOVED
        );
        market.as_object_mut().unwrap().remove("limit_price");
        assert_eq!(
            refused("NEW_ENTRY", "KR", market.clone()),
            DESK_ORDER_MARKET_REMOVED
        );
        for (kind, fields) in [
            (
                "ADD",
                json!({"order_type": "MARKET", "qty": "1", "tif": "DAY"}),
            ),
            ("REDUCE", json!({"order_type": "MARKET", "qty": "1"})),
            ("EXIT", json!({"order_type": "MARKET"})),
        ] {
            assert_eq!(
                refused(kind, "KR", fields),
                DESK_ORDER_MARKET_REMOVED,
                "{kind}"
            );
        }
        assert_eq!(
            refused("NEW_ENTRY", "KR", with("order_type", json!("STOP"))),
            "DESK_ORDER_FIELD_INVALID"
        );
        assert!(order_payload("NEW_ENTRY", "KR", Some(&ask(with("tif", json!("OPG"))))).is_ok());
        assert_eq!(
            refused("NEW_ENTRY", "US", with("tif", json!("OPG"))),
            "DESK_ORDER_TIF_REFUSED"
        );
        assert_eq!(
            refused("NEW_ENTRY", "KR", with("tif", json!("CLS"))),
            "DESK_ORDER_TIF_REFUSED"
        );
        market["tif"] = json!("CLS");
        assert_eq!(
            refused("NEW_ENTRY", "US", market),
            DESK_ORDER_MARKET_REMOVED
        );
        // Never rounded: a won fraction, a fractional share, a zero, a sign.
        for (key, value) in [
            ("limit_price", "71200.5"),
            ("qty", "1.5"),
            ("qty", "0"),
            ("stop_line", "-1"),
            ("stop_line", "1e3"),
        ] {
            assert_eq!(
                refused("NEW_ENTRY", "KR", with(key, json!(value))),
                "DESK_ORDER_FIELD_INVALID",
                "{key} {value}"
            );
        }
        assert_eq!(
            refused("NEW_ENTRY", "KR", with("side", json!("SELL"))),
            "DESK_ORDER_FIELD_INVALID"
        );
        assert_eq!(
            refused("NEW_ENTRY", "KR", with("confirm_high_value", json!(false))),
            "DESK_ORDER_FIELD_INVALID"
        );

        // A kind takes its own fields only; brakes and releases take none.
        assert_eq!(
            refused("ADD", "KR", entry.clone()),
            "DESK_ORDER_FIELD_INVALID"
        );
        assert_eq!(
            refused("PAUSE_NEW_RISK", "KR", json!({"qty": "1"})),
            "DESK_PAYLOAD_NOT_ACCEPTED"
        );
        assert!(
            order_payload("PAUSE_NEW_RISK", "KR", None)
                .unwrap()
                .is_empty()
        );
        // A person's REDUCE and EXIT are limit orders too (T2.6): the type and its price
        // are required; the no-field marketable default is the break-glass console's
        // (`stock-human`), never the desk's.
        assert_eq!(
            order_payload(
                "REDUCE",
                "KR",
                Some(&ask(
                    json!({"qty": "3", "order_type": "LIMIT", "limit_price": "70000"})
                ))
            )
            .unwrap()
            .iter()
            .count(),
            3
        );
        assert!(
            order_payload(
                "EXIT",
                "KR",
                Some(&ask(
                    json!({"order_type": "LIMIT", "limit_price": "70000", "tif": "DAY"})
                ))
            )
            .is_ok()
        );
        for (kind, fields) in [
            ("EXIT", json!({})),
            ("EXIT", json!({"limit_price": "70000"})),
            ("EXIT", json!({"order_type": "LIMIT"})),
            ("REDUCE", json!({"qty": "3"})),
            ("REDUCE", json!({"qty": "3", "tif": "DAY"})),
            (
                "REDUCE",
                json!({"order_type": "LIMIT", "limit_price": "70000"}),
            ),
        ] {
            assert_eq!(
                refused(kind, "KR", fields.clone()),
                "DESK_ORDER_FIELD_MISSING",
                "{kind} {fields}"
            );
        }
        assert!(order_payload("EXIT", "KR", None).is_err());
        // A correction moves the quantity or the price, and needs one of them.
        let price = ask(json!({"limit_price": "70500"}));
        assert!(order_payload("ORDER_MODIFY", "KR", Some(&price)).is_ok());
        assert_eq!(
            refused("ORDER_MODIFY", "KR", json!({})),
            "DESK_ORDER_FIELD_MISSING"
        );
        // Its own amount confirmation rides with a change, never alone (lead 10-15).
        assert!(
            order_payload(
                "ORDER_MODIFY",
                "KR",
                Some(&ask(json!({"qty": "1500", "confirm_high_value": true})))
            )
            .is_ok()
        );
        assert_eq!(
            refused("ORDER_MODIFY", "KR", json!({"confirm_high_value": true})),
            "DESK_ORDER_FIELD_MISSING"
        );
        // A held lot's stop raise (§9-3): its new stop alone, at the market's
        // price scale, never rounded.
        assert_eq!(
            order_payload("STOP_RAISE", "US", Some(&ask(json!({"stop": "12.34"}))))
                .unwrap()
                .get("stop"),
            Some(&PayloadValue::Amount(Fixed::new(123_400, 4).unwrap()))
        );
        assert_eq!(
            refused("STOP_RAISE", "KR", json!({})),
            "DESK_ORDER_FIELD_MISSING"
        );
        assert_eq!(
            refused("STOP_RAISE", "KR", json!({"stop": "70000", "qty": "1"})),
            "DESK_ORDER_FIELD_INVALID"
        );
        assert_eq!(
            refused("STOP_RAISE", "KR", json!({"stop": "70000.5"})),
            "DESK_ORDER_FIELD_INVALID"
        );
        assert_eq!(
            refused("STOP_RAISE", "KR", json!({"stop": "0"})),
            "DESK_ORDER_FIELD_INVALID"
        );
        assert_eq!(
            refused("NEW_ENTRY", "KR", json!({"stop": "70000"})),
            "DESK_ORDER_FIELD_INVALID"
        );
        // A lot's take-profit line (de ad3a37ca5): its line alone at the market's
        // price scale; none retires it.
        assert_eq!(
            order_payload("TP_LINE", "KR", Some(&ask(json!({"tp": "82000"}))))
                .unwrap()
                .get("tp"),
            Some(&PayloadValue::Amount(Fixed::new(82_000, 0).unwrap()))
        );
        assert!(order_payload("TP_LINE", "KR", None).unwrap().is_empty());
        assert_eq!(
            refused("TP_LINE", "KR", json!({"tp": "82000", "qty": "1"})),
            "DESK_ORDER_FIELD_INVALID"
        );
        assert_eq!(
            refused("TP_LINE", "KR", json!({"tp": "0"})),
            "DESK_ORDER_FIELD_INVALID"
        );
    }

    /// Owner ticket design 2026-10-19: a ticket's legs and lines reach the ledger as the
    /// runtime's indexed keys — the first leg as the order's own `limit_price` · `qty` (so the
    /// door's distance and amount rules read it as before), each later leg and every line under
    /// its index with its section's count — and the door refuses what no ticket can say.
    #[test]
    fn a_ticket_is_handed_on_as_indexed_legs_and_lines() {
        let amount = |raw: i64, scale: u8| PayloadValue::Amount(Fixed::new(raw, scale).unwrap());
        let entry = json!({"instrument_id": "KR:005930", "side": "BUY", "order_type": "LIMIT",
            "tif": "DAY",
            "legs": [{"price": "70000", "qty": "10"}, {"price": "69000", "qty": "10"},
                     {"price": "68000", "qty": "20"}],
            "stop_lines": [{"price": "67000", "qty": "15"}, {"price": "65000", "qty": "25"}],
            "tp_lines": [{"price": "75000", "qty": "20"}],
            "invalidation_line": "66000"});
        let payload = order_payload("NEW_ENTRY", "KR", Some(&ask(entry.clone()))).unwrap();
        for (key, value) in [
            ("limit_price", amount(70_000, 0)),
            ("qty", amount(10, 0)),
            ("legs", PayloadValue::Count(3)),
            ("leg_2_price", amount(69_000, 0)),
            ("leg_2_qty", amount(10, 0)),
            ("leg_3_price", amount(68_000, 0)),
            ("leg_3_qty", amount(20, 0)),
            ("stop_lines", PayloadValue::Count(2)),
            ("stop_1_price", amount(67_000, 0)),
            ("stop_1_qty", amount(15, 0)),
            ("stop_2_price", amount(65_000, 0)),
            ("stop_2_qty", amount(25, 0)),
            ("tp_lines", PayloadValue::Count(1)),
            ("tp_1_price", amount(75_000, 0)),
            ("tp_1_qty", amount(20, 0)),
            ("invalidation", amount(66_000, 0)),
        ] {
            assert_eq!(payload.get(key), Some(&value), "{key}");
        }
        assert_eq!(
            payload.get("leg_1_price"),
            None,
            "the first leg is the order's own"
        );
        assert_eq!(payload.get("stop_line"), None);
        // A US ticket at the market's four places.
        let us = order_payload(
            "LOT_LINES",
            "US",
            Some(&ask(
                json!({"stop_lines": [{"price": "12.3456", "qty": "3"}],
                "tp_lines": [], "invalidation_line": "NONE"}),
            )),
        )
        .unwrap();
        assert_eq!(us.get("stop_1_price"), Some(&amount(123_456, 4)));
        assert_eq!(
            us.get("tp_lines"),
            Some(&PayloadValue::Count(0)),
            "[] removes them"
        );
        assert_eq!(us.get("invalidation_clear"), Some(&PayloadValue::Count(1)));
        // Lead decision 2: a LOT_LINES keeps the legs it names, from the first.
        let keep = order_payload(
            "LOT_LINES",
            "KR",
            Some(&ask(json!({"legs": [{"price": "69000", "qty": "10"}]}))),
        )
        .unwrap();
        assert_eq!(keep.get("keep_legs"), Some(&PayloadValue::Count(1)));
        assert_eq!(keep.get("keep_1_price"), Some(&amount(69_000, 0)));
        assert_eq!(keep.get("limit_price"), None, "no order of a LOT_LINES");
        let none = order_payload("LOT_LINES", "KR", Some(&ask(json!({"legs": []})))).unwrap();
        assert_eq!(
            none.get("keep_legs"),
            Some(&PayloadValue::Count(0)),
            "every leg withdrawn"
        );
        // An add buys in legs too; a new entry's empty take-profit set is no section.
        let add = order_payload(
            "ADD",
            "KR",
            Some(&ask(json!({"order_type": "LIMIT", "tif": "DAY",
                "legs": [{"price": "70000", "qty": "5"}, {"price": "69500", "qty": "5"}]}))),
        )
        .unwrap();
        assert_eq!(add.get("leg_2_price"), Some(&amount(69_500, 0)));
        let mut no_tp = entry.clone();
        no_tp["tp_lines"] = json!([]);
        assert_eq!(
            order_payload("NEW_ENTRY", "KR", Some(&ask(no_tp)))
                .unwrap()
                .get("tp_lines"),
            None
        );
        let with = |key: &str, value: Value| {
            let mut fields = entry.clone();
            fields[key] = value;
            fields
        };
        for (why, fields, code) in [
            (
                "a leg beside the order's price",
                with("limit_price", json!("70000")),
                DESK_TICKET_LINES_INVALID,
            ),
            (
                "a leg beside a sizing basis",
                with("qty_basis", json!("AMOUNT")),
                DESK_TICKET_LINES_INVALID,
            ),
            ("no leg", with("legs", json!([])), DESK_TICKET_LINES_INVALID),
            (
                "six legs",
                with(
                    "legs",
                    json!([{"price": "70000", "qty": "1"}, {"price": "69000", "qty": "1"},
                    {"price": "68000", "qty": "1"}, {"price": "67900", "qty": "1"},
                    {"price": "67800", "qty": "1"}, {"price": "67700", "qty": "1"}]),
                ),
                DESK_TICKET_LINES_INVALID,
            ),
            (
                "both stop forms",
                with("stop_line", json!("66000")),
                DESK_TICKET_LINES_INVALID,
            ),
            (
                "both take-profit forms",
                with("tp_line", json!("80000")),
                DESK_TICKET_LINES_INVALID,
            ),
            (
                "a cleared line on an entry",
                with("invalidation_line", json!("NONE")),
                DESK_TICKET_LINES_INVALID,
            ),
            (
                "a fractional leg",
                with("legs", json!([{"price": "70000", "qty": "0.5"}])),
                "DESK_ORDER_FIELD_INVALID",
            ),
            (
                "an unknown line key",
                with(
                    "stop_lines",
                    json!([{"price": "67000", "qty": "40", "kind": "X"}]),
                ),
                "INVALID_BODY",
            ),
        ] {
            let code_seen = match serde_json::from_value::<OrderAsk>(fields.clone()) {
                Ok(ask) => order_payload("NEW_ENTRY", "KR", Some(&ask))
                    .err()
                    .map(|refused| refused.1)
                    .unwrap_or("ACCEPTED"),
                Err(_) => "INVALID_BODY",
            };
            assert_eq!(code_seen, code, "{why}");
        }
        assert_eq!(
            refused("NEW_ENTRY", "KR", {
                let mut fields = entry.clone();
                fields.as_object_mut().unwrap().remove("stop_lines");
                fields
            }),
            "DESK_ORDER_FIELD_MISSING",
            "a new entry states its stop"
        );
        assert_eq!(
            refused("LOT_LINES", "KR", json!({"stop": "70000"})),
            "DESK_ORDER_FIELD_INVALID"
        );
    }

    /// T2.6: a person's quantity as a share or an amount — the door takes `qty_basis` with its
    /// `pct_bp` / `amount` on NEW_ENTRY · ADD · REDUCE, hands on no quantity of the page's, and
    /// sizes the shares at acceptance; a basis without its value, a stated `qty` beside it, a
    /// stray value, `RISK_R` and a kind that sizes nothing are refused; the sized shares become
    /// the ledger's `qty`.
    #[test]
    fn a_percentage_or_an_amount_is_sized_by_the_door_never_sent_as_shares() {
        let entry = json!({"instrument_id": "KR:005930", "side": "BUY", "order_type": "LIMIT",
            "limit_price": "70000", "tif": "DAY", "stop_line": "66000",
            "qty_basis": "CASH_PCT", "pct_bp": 5000});
        let (entries, basis) = order_entries("NEW_ENTRY", "KR", Some(&ask(entry.clone()))).unwrap();
        assert_eq!(basis, Some(Basis::CashPct(5_000)));
        assert_eq!(entries.get("qty"), None, "the door sizes it");
        assert!(
            !entries.contains_key("qty_basis") && !entries.contains_key("pct_bp"),
            "the ledger payload carries the shares only"
        );
        assert_eq!(
            refused("NEW_ENTRY", "KR", entry.clone()),
            "DESK_ORDER_FIELD_MISSING",
            "no shares without the door's sizing"
        );
        let line = SizedLine {
            qty: "7".into(),
            basis: "CASH_PCT".into(),
            pct_bp: Some(5_000),
            amount: None,
            price: "70000".into(),
            capacity: SizedCapacity {
                amount: "1000000".into(),
                unit: "KRW".into(),
                source: capacity::LEDGER_CASH.into(),
                as_of: None,
            },
            cash_needed: Some("490074".into()),
            sized_at: "2026-10-18T00:00:00.000000Z".into(),
        };
        let payload = payload_of(entries, Some(&line)).unwrap();
        assert_eq!(
            payload.get("qty"),
            Some(&PayloadValue::Amount(Fixed::new(7, 0).unwrap()))
        );
        let (_, amount) = order_entries(
            "REDUCE",
            "US",
            Some(&ask(json!({"order_type": "LIMIT", "limit_price": "150.25",
                             "qty_basis": "AMOUNT", "amount": "1000.5"}))),
        )
        .unwrap();
        assert_eq!(
            amount,
            Some(Basis::Amount(Fixed::new(10_005_000, 4).unwrap()))
        );
        let (_, shares) = order_entries(
            "ADD",
            "KR",
            Some(&ask(
                json!({"order_type": "LIMIT", "limit_price": "70000", "tif": "DAY",
                             "qty_basis": "SHARES", "qty": "3"}),
            )),
        )
        .unwrap();
        assert_eq!(shares, None, "stated shares need no sizing");
        let with = |key: &str, value: Value| {
            let mut fields = entry.clone();
            fields[key] = value;
            fields
        };
        for fields in [
            with("qty", json!("3")),
            with("pct_bp", json!(0)),
            with("pct_bp", json!(10_001)),
            with("qty_basis", json!("RISK_R")),
            with("qty_basis", json!("LOTS")),
            with("amount", json!("500000")),
        ] {
            assert_eq!(
                refused("NEW_ENTRY", "KR", fields.clone()),
                "DESK_ORDER_FIELD_INVALID",
                "{fields}"
            );
        }
        assert_eq!(
            refused(
                "EXIT",
                "KR",
                json!({"order_type": "LIMIT", "limit_price": "70000", "pct_bp": 5000})
            ),
            "DESK_ORDER_FIELD_INVALID"
        );
        assert_eq!(
            refused(
                "ORDER_MODIFY",
                "KR",
                json!({"qty_basis": "CASH_PCT", "pct_bp": 5000})
            ),
            "DESK_ORDER_FIELD_INVALID"
        );
        // The asked line keeps the request; the door's sizing rides beside it and is not part
        // of the request's identity (a retry of the same id is the same command).
        let asked = |sized: Option<SizedLine>| Asked {
            command_id: "desk-ent-00000001".into(),
            kind: "NEW_ENTRY".into(),
            target: Target {
                kind: "SYSTEM".into(),
                id: "KR-PAPER-1".into(),
            },
            expected_revision: 1,
            reason: "50 % 매수".into(),
            payload: Some(ask(entry.clone())),
            account: None,
            asked_at: None,
            sized,
            via: None,
        };
        assert!(asked(None).same(&asked(Some(line.clone()))));
        let text = serde_json::to_string(&asked(Some(line))).unwrap();
        let back: Asked = serde_json::from_str(&text).unwrap();
        assert_eq!(back.sized.as_ref().map(|s| s.qty.as_str()), Some("7"));
        // The tailnet channel rides beside the request too (a retry from the PC is the same
        // command), and is written to the asked line.
        let mut through = asked(None);
        through.via = Requester::Tailnet {
            login: "owner@example.com".into(),
        }
        .via();
        assert!(asked(None).same(&through));
        let text = serde_json::to_string(&through).unwrap();
        assert!(
            text.contains(r#""via":"tailscale:owner@example.com""#),
            "{text}"
        );
        assert!(!serde_json::to_string(&asked(None)).unwrap().contains("via"));
    }

    // ── the tailnet path (정민님 2026-10-22) ─────────────────────────────────

    const OPERATOR: &str = "S-1-5-21-1-2-3-1001";
    const TS_HOST: &str = "desk-host.example.ts.net:8445";
    const TS_EXE: &str = r"C:\Program Files\Tailscale\tailscaled.exe";
    const PHONE: &str = "100.101.102.103";

    fn tailnet() -> TailnetOperator {
        TailnetOperator::new("Owner@Example.com", None).unwrap()
    }

    fn process(sid: &str, image: &str) -> PeerProcess {
        PeerProcess {
            sid: sid.into(),
            image: Ok(image.into()),
        }
    }

    fn tailscaled() -> PeerProcess {
        process(LOCAL_SYSTEM_SID, TS_EXE)
    }

    /// The headers `tailscale serve` hands on for the owner's phone.
    fn served(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in [
            ("host", TS_HOST),
            ("origin", "https://desk-host.example.ts.net:8445"),
            ("x-forwarded-for", PHONE),
            ("tailscale-user-login", "owner@example.com"),
        ] {
            headers.insert(
                axum::http::HeaderName::from_static(name),
                HeaderValue::from_static(value),
            );
        }
        for (name, value) in pairs {
            let name = axum::http::HeaderName::from_bytes(name.as_bytes()).unwrap();
            if value.is_empty() {
                headers.remove(&name);
            } else {
                headers.insert(name, HeaderValue::from_str(value).unwrap());
            }
        }
        headers
    }

    /// The `--allow-host` check, for the example name only.
    fn proxied(origin: &str, host: &str) -> bool {
        origin.starts_with("https://desk-host.example.ts.net")
            && host.starts_with("desk-host.example.ts.net")
    }

    fn remote(_ip: std::net::IpAddr) -> Result<bool, String> {
        Ok(false)
    }

    fn judge(
        tailnet: Option<&TailnetOperator>,
        process: &PeerProcess,
        headers: &HeaderMap,
    ) -> Result<Requester, String> {
        judge_peer(OPERATOR, tailnet, process, headers, &proxied, &remote)
    }

    #[test]
    fn the_local_operator_is_accepted_with_or_without_a_tailnet_operator() {
        let local = process(OPERATOR, r"C:\Program Files\Microsoft\Edge\msedge.exe");
        let plain = HeaderMap::new();
        assert_eq!(judge(None, &local, &plain), Ok(Requester::Operator));
        assert_eq!(
            judge(Some(&tailnet()), &local, &plain),
            Ok(Requester::Operator)
        );
        // A local operator page that also carries the header is still the operator.
        assert_eq!(
            judge(Some(&tailnet()), &local, &served(&[])),
            Ok(Requester::Operator)
        );
    }

    #[test]
    fn the_tailscale_daemon_with_the_operators_login_is_the_tailnet_operator() {
        let accepted = judge(Some(&tailnet()), &tailscaled(), &served(&[]));
        assert_eq!(
            accepted,
            Ok(Requester::Tailnet {
                login: "owner@example.com".into()
            })
        );
        let requester = accepted.unwrap();
        assert_eq!(
            requester.via().as_deref(),
            Some("tailscale:owner@example.com")
        );
        assert_eq!(
            requester.actor(OPERATOR),
            format!("{OPERATOR} via tailscale:owner@example.com")
        );
        assert_eq!(Requester::Operator.actor(OPERATOR), OPERATOR);
        // Login case differs; the image path as `\\?\` and in another case — the same.
        let upper = served(&[("tailscale-user-login", "OWNER@example.COM")]);
        assert!(judge(Some(&tailnet()), &tailscaled(), &upper).is_ok());
        let long = process(
            LOCAL_SYSTEM_SID,
            r"\\?\c:\program files\tailscale\TAILSCALED.EXE",
        );
        assert!(judge(Some(&tailnet()), &long, &served(&[])).is_ok());
    }

    #[test]
    fn without_a_tailnet_operator_the_daemon_is_refused_as_before() {
        let refused = judge(None, &tailscaled(), &served(&[])).unwrap_err();
        assert_eq!(refused, NOT_OPERATOR);
    }

    #[test]
    fn the_tailnet_path_refuses_everything_but_the_daemon_and_the_operators_login() {
        let t = tailnet();
        let refused = |process: &PeerProcess, headers: &HeaderMap, says: &str| {
            let why = judge(Some(&t), process, headers).unwrap_err();
            assert!(why.starts_with(NOT_OPERATOR), "{why}");
            assert!(why.contains(says), "{says} ⊄ {why}");
        };
        // No login (a tagged node, a request from outside the tailnet).
        refused(
            &tailscaled(),
            &served(&[("tailscale-user-login", "")]),
            "Tailscale-User-Login 없음",
        );
        // Another tailnet user.
        refused(
            &tailscaled(),
            &served(&[("tailscale-user-login", "someone@example.com")]),
            "운영자 로그인이 아님",
        );
        // Funnel: the daemon sets this instead of a login.
        refused(
            &tailscaled(),
            &served(&[
                ("tailscale-user-login", ""),
                ("tailscale-funnel-request", "?1"),
            ]),
            "Funnel",
        );
        refused(
            &tailscaled(),
            &served(&[("tailscale-funnel-request", "?1")]),
            "Funnel",
        );
        // Two logins.
        let mut twice = served(&[]);
        twice.append(
            "tailscale-user-login",
            HeaderValue::from_static("owner@example.com"),
        );
        refused(&tailscaled(), &twice, "둘 이상");
        // Another LocalSystem process sending the header itself.
        refused(
            &process(LOCAL_SYSTEM_SID, r"C:\Windows\System32\svchost.exe"),
            &served(&[]),
            "tailscaled",
        );
        // A tailscaled.exe copy running as an ordinary user.
        refused(
            &process("S-1-5-21-9-9-9-2002", TS_EXE),
            &served(&[]),
            "LocalSystem",
        );
        // The daemon whose image could not be read.
        refused(
            &PeerProcess {
                sid: LOCAL_SYSTEM_SID.into(),
                image: Err("denied".into()),
            },
            &served(&[]),
            "실행 파일을 읽지 못함",
        );
    }

    #[test]
    fn the_tailnet_path_needs_the_tailnet_origin_and_a_remote_source() {
        let t = tailnet();
        let refused = |headers: &HeaderMap, says: &str| {
            let why = judge(Some(&t), &tailscaled(), headers).unwrap_err();
            assert!(why.contains(says), "{says} ⊄ {why}");
        };
        // A loopback page through the daemon, a plain-http origin, another port, another name.
        refused(&served(&[("origin", "http://127.0.0.1:9120")]), "Origin");
        refused(
            &served(&[("origin", "http://desk-host.example.ts.net:8445")]),
            "Origin",
        );
        refused(
            &served(&[("origin", "https://desk-host.example.ts.net:9999")]),
            "Origin",
        );
        refused(
            &served(&[
                ("host", "other.example.ts.net:8445"),
                ("origin", "https://other.example.ts.net:8445"),
            ]),
            "Origin",
        );
        refused(&served(&[("origin", "")]), "Origin 없음");
        refused(&served(&[("host", "")]), "Host 없음");
        // The source address: missing, a list, or this machine itself.
        refused(&served(&[("x-forwarded-for", "")]), "X-Forwarded-For 없음");
        refused(
            &served(&[("x-forwarded-for", "100.1.1.1, 100.2.2.2")]),
            "주소 하나가 아님",
        );
        let local = |_ip: std::net::IpAddr| Ok(true);
        let why = judge_peer(
            OPERATOR,
            Some(&t),
            &tailscaled(),
            &served(&[]),
            &proxied,
            &local,
        )
        .unwrap_err();
        assert!(why.contains("이 PC 자신"), "{why}");
        let unknown = |_ip: std::net::IpAddr| Err("bind failed".to_string());
        let why = judge_peer(
            OPERATOR,
            Some(&t),
            &tailscaled(),
            &served(&[]),
            &proxied,
            &unknown,
        )
        .unwrap_err();
        assert!(why.contains("확인하지 못함"), "{why}");
    }

    #[test]
    fn this_machines_own_addresses_are_local() {
        assert_eq!(is_local_address("127.0.0.1".parse().unwrap()), Ok(true));
        // TEST-NET-1 (RFC 5737) is never assigned to a host.
        assert_eq!(is_local_address("192.0.2.1".parse().unwrap()), Ok(false));
    }

    #[test]
    fn the_tailnet_flags_are_taken_once_and_checked() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let (found, rest) = take_tailnet_flags(args(&[
            "--repo-root",
            "r",
            "--tailnet-operator",
            "Owner@Example.com",
        ]))
        .unwrap();
        let found = found.unwrap();
        assert_eq!(found.login(), "owner@example.com");
        assert_eq!(found.tailscaled_exe, DEFAULT_TAILSCALED_EXE);
        assert_eq!(rest, args(&["--repo-root", "r"]));
        let (found, _) = take_tailnet_flags(args(&[
            "--tailnet-operator",
            "owner@example.com",
            "--tailscaled-exe",
            r"D:\Tailscale\tailscaled.exe",
        ]))
        .unwrap();
        assert_eq!(
            found.unwrap().tailscaled_exe,
            r"D:\Tailscale\tailscaled.exe"
        );
        assert_eq!(
            take_tailnet_flags(args(&["--repo-root", "r"])).unwrap().0,
            None
        );
        for bad in [
            &["--tailnet-operator"][..],
            &["--tailnet-operator", "a@b", "--tailnet-operator", "c@d"],
            &["--tailscaled-exe", TS_EXE],
            &["--tailnet-operator", "owner"],
            &["--tailnet-operator", "own er@example.com"],
            &["--tailnet-operator", "정민@example.com"],
            &[
                "--tailnet-operator",
                "a@b",
                "--tailscaled-exe",
                "tailscaled.exe",
            ],
        ] {
            assert!(take_tailnet_flags(args(bad)).is_err(), "{bad:?}");
        }
    }

    /// Each kind names its own accounts: every kind the declared order accounts
    /// (paper and live alike — 정민님 2026-10-21, no Shadow account); a live
    /// ON / OFF named on a paper account is the gate's refusal (409), never a
    /// malformed target. A served account no declaration names is none of
    /// them; without any declaration every served account is.
    #[test]
    fn each_kind_names_its_own_accounts() {
        let order = |lane: &'static str, venue: &'static str, id: &str| OrderAccount {
            lane,
            venue,
            market: "KR".into(),
            account_id: id.into(),
            live_terms: None,
        };
        let mut config = CommandConfig {
            state_dir: PathBuf::from("state"),
            namespace: "test".into(),
            runtime_sid: "S-1-5-21-R".into(),
            operator_sid: "S-1-5-21-O".into(),
            accounts: vec![
                "KR-LIVE-1".into(),
                "KR-PAPER-1".into(),
                "KR-RETIRED-0".into(),
            ],
            order_accounts_blank_reason: None,
            order_accounts: vec![
                order("PAPER", "KIS_PAPER", "KR-PAPER-1"),
                order("LIVE", "TOSS", "KR-LIVE-1"),
            ],
            human_exe: PathBuf::from("stock-human.exe"),
        };
        let names = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        for kind in OFFERED {
            assert_eq!(
                config.addressable(kind),
                names(&["KR-PAPER-1", "KR-LIVE-1"]),
                "{kind}"
            );
        }
        assert_eq!(config.platform_account(), Some("KR-PAPER-1"));
        config.order_accounts.clear();
        assert_eq!(
            config.addressable(PAUSE_NEW_RISK),
            names(&["KR-LIVE-1", "KR-PAPER-1", "KR-RETIRED-0"])
        );
        assert!(config.addressable(STOP_RAISE).is_empty());
        assert_eq!(config.platform_account(), Some("KR-LIVE-1"));
    }

    #[test]
    fn brakes_the_two_manual_releases_and_the_live_on_off_are_offered() {
        for kind in OFFERED {
            assert_eq!(
                kind.fail_safe_when_stale(),
                !INCREASES.contains(&kind),
                "{kind}"
            );
        }
        let increasing: Vec<_> = OFFERED
            .into_iter()
            .filter(|kind| !kind.fail_safe_when_stale())
            .collect();
        assert_eq!(increasing, INCREASES.to_vec());
        assert!(RELEASES.iter().all(|kind| INCREASES.contains(kind)));
        // The OFF is a brake, the ON a risk increase; both are offered.
        assert!(LIVE_SWITCHES.iter().all(|kind| OFFERED.contains(kind)));
        assert!(LIVE_DISABLE.fail_safe_when_stale() && !LIVE_ENABLE.fail_safe_when_stale());
        // A held lot's stop raise is a brake on that lot, addressed to the order
        // account that holds it.
        assert!(STOP_RAISE.fail_safe_when_stale() && TP_LINE.fail_safe_when_stale());
        // A person's cancel and correction (§9-3 U8): risk increases on the order
        // account that holds the order.
        for kind in [ORDER_CANCEL, ORDER_MODIFY] {
            assert!(
                INCREASES.contains(&kind) && !kind.fail_safe_when_stale(),
                "{kind}"
            );
            assert_eq!(target_kind_of(kind.code()), EntityKind::Order, "{kind}");
        }
        // A person's entry and add are risk increases; their reduction and exit
        // are protective (AGENTS.md §2).
        assert!(INCREASES.contains(&NEW_ENTRY) && INCREASES.contains(&ADD));
        assert!(REDUCE.fail_safe_when_stale() && EXIT.fail_safe_when_stale());
        for kind in ON_ORDER_ACCOUNTS {
            assert!(OFFERED.contains(&kind), "{kind}");
            // A new entry names the order account itself; every other order
            // names its lot or its order.
            assert_eq!(
                target_kind_of(kind.code()) == EntityKind::System,
                kind == NEW_ENTRY,
                "{kind}"
            );
        }
    }
}
