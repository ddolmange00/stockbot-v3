//! The one-name paper test (대표님 2026-10-13 02:1x/02:4x, through lead 46):
//! one KRX name, one share, a marketable limit BUY on the KIS paper account,
//! then the SELL of what filled — to see an order go out, fill and come back
//! during the session. Built only with feature `kis-paper-order`
//! (`src/bin/kis-paper-one-name.rs`); never part of the release
//! (`tests/paper_one_name_boundary.rs`).
//!
//! # What is execd's, unchanged
//!
//! * the order POSTs: `stock_broker_kis::net::KisPaperOrderSender`
//!   (`submit_cash_order`, `submit_rvsecncl`) — the sender `PaperService`'s
//!   worker calls for execd; each sends **once**, an unreadable answer is
//!   `AmbiguousSubmit`;
//! * the gate: [`stock_execution::preflight_with_paper`] with the paper-venue
//!   authority built as `ShadowConfig::paper_venue` builds it (`KIS_PAPER`,
//!   the declared account and approver), the market's lot, money scale and
//!   staleness tiers from the same `shadow_config.v1`
//!   (`ShadowConfig::paper_frame`);
//! * the kill switch: [`super::RuntimeKillReader`] over `runtime.sqlite`, read
//!   only;
//! * the book: `stock_stream::tape::parse_kr_book` over the `FHKST01010200`
//!   answer, turned into the preflight quote by the runner's own
//!   `composition::quotes::preflight` (freshness = the query's receipt, owner
//!   decision 2026-10-08), and the session as `broker_view(phase_of(…))` of the
//!   boot calendar — the Shadow tape's rule;
//! * the VI state: `stock_stream::vi::parse_kr_vi` over `FHKST01010100`, the
//!   VI poll's reader;
//! * the contest list: `kis_venue::load_contest_universe` (the caller reads
//!   it; [`OneNameFrame::contest_tradable`]).
//!
//! # What differs from execd, and why
//!
//! * **The market source.** Execd prices a paper order on the Shadow tape
//!   (the lake `bars`/`quotes` the stream writes for the runner's names);
//!   005930 was not on it (10-12: 39 names in `quotes`, 20 in `bars`). The
//!   tool asks the paper host for the book itself, with the same parser.
//! * **The account truth.** Execd's `KisPaperVenue::account_snapshot` states
//!   the account `DEGRADED` while the execution-notice channel is not
//!   continuous — and the notice channel is down (HTS id refused,
//!   `OPSP0017`). The tool opens no notice socket (execd holds the session);
//!   it reads the fill of its own order from the balance (`VTTC8434R`
//!   holding change) and the daily orders (`VTTC0081R`) instead, so its
//!   account truth is the freshness of its own buying-power answer.
//! * **Submit authority.** `KIS_PAPER_SUBMIT` stays `0` for execd; the tool
//!   sends only with `--confirm-paper-one-name-test`
//!   (`PaperCredentials::with_cli_submit`). Without it the run is a
//!   rehearsal: every read and the preflight (evaluated as if confirmed, so
//!   the gate's verdict can be read), nothing sent.
//! * **No execd database.** Nothing is booked in `execution.sqlite`; the
//!   report file is the record. Lots and position revisions are empty
//!   (check 12 holds the account-wide revision 0).
//!
//! # The sequence
//!
//! 1. the KST window (default 10:05–10:30), the regular session now and 15
//!    minutes on, the kill switch `CLEAR`, the name on the contest list;
//! 2. the balance (the name's holding before), the day's orders (no working
//!    order on the name), the VI state `CLEAR`, the book, the buying power;
//! 3. preflight of the BUY at the ask (`LIMIT`, `Purpose::Add`); a rehearsal
//!    ends here;
//! 4. the BUY, once. `Rejected`/`RateLimited`/`AuthFailed`/`AccountExpired`:
//!    nothing was taken, the run ends. `AmbiguousSubmit`: never resent — the
//!    balance and the day's orders are read for [`CONFIRM_WINDOW`]; neither
//!    shows it → `UNKNOWN`, a person checks the account;
//! 5. the fill is watched for `fill_timeout` (default 60 s); then the
//!    remainder is cancelled. A cancel refused by the rate limit (`EGW00201`,
//!    a definitive refusal) is sent again up to [`CANCEL_RESENDS`] times,
//!    [`CANCEL_RESEND_PAUSE`] apart; an ambiguous cancel is never resent;
//! 6. what filled is sold at the bid (`LIMIT`, `Purpose::Exit`), the same way
//!    (preflight, once, watched, cancelled at the timeout);
//! 7. the balance again: the name's holding must equal the one before.
//!    Otherwise `HOLDING_LEFT` — lead is told; nothing retries.
//!
//! Every broker call is at least [`OneNamePlan::pace`] after the last (paper
//! REST: one call a second per app key, and execd polls on the same key).
//!
//! # The stop-limit probe ([`OneNameMode::StopLimitProbe`], 정민님 2026-10-27)
//!
//! Whether the KIS paper host takes a 스톱지정가 (`ORD_DVSN` `22`, `CNDT_PRIC`
//! the trigger) is `[U]`; the runner's broker-resting protective stop needs it.
//! The probe asks once, with a stop that cannot fire:
//!
//! 1. the gates above (window — the bin's default 09:05–15:00 —, the regular
//!    session with 15 minutes to spare, the kill `CLEAR`, the contest list);
//! 2. the balance: the name held, at least one share of it orderable
//!    (`ord_psbl_qty`); the day's orders: no working order on the name; the VI
//!    state `CLEAR`, and the inquire-price answer's 하한가 `stck_llam`
//!    (unreadable, off the tick grid → refused);
//! 3. the price: trigger = 하한가 + 2 ticks, limit = 하한가; the trigger must
//!    lie below the bid of a fresh book (else refused — the stop could fire);
//!    preflight of the SELL (`LIMIT` at the limit, `Purpose::ProtectiveExit`);
//!    a rehearsal ends here;
//! 4. ONE `SELL` of one share as that stop-limit, KIS's answer recorded as
//!    given ([`stock_broker_kis::order::OrderAnswer`]: `rt_cd`, `msg_cd`,
//!    `msg1`, `ODNO`). A refusal is the probe's answer (`BROKER_REFUSED`); an
//!    ambiguous answer is never resent — the day's orders are read for
//!    [`CONFIRM_WINDOW`], and unseen it goes to a person;
//! 5. taken: the day's orders are read (its row's `ord_dvsn_cd`,
//!    `stpm_cndt_pric`, `stpm_efct_occr_yn`, `stpm_efct_occr_dtmd`), then the
//!    order is cancelled at once, all of it, restating the stop-limit
//!    (`RvseCnclAction::Cancel`), a rate-limited cancel resent as in step 5
//!    above;
//! 6. the balance over [`SETTLE_READS`] and the day's orders again: the
//!    holding as before and the order cancelled (its row `cncl_yn` `Y`, or
//!    nothing left and nothing filled, or a cancel row naming it) →
//!    `STOP_LIMIT_CANCELLED`; the cancel taken but no row confirming it →
//!    `CANCEL_UNCONFIRMED` (paper has not been seen to return daily-order rows,
//!    so this is the likely reading — a person checks 미체결); the cancel not
//!    taken → `UNKNOWN`; the holding moved → `HOLDING_LEFT`.
//!
//! The probe sells a share of a name the runner may manage: for the seconds the
//! stop rests, that share is not orderable, and a protective sell the runner
//! sends for the whole lot meanwhile may be refused by KIS for 주문가능수량 —
//! the runner's backoff takes it again after the cancel.

use std::sync::Arc;
use std::time::Duration;

use chrono::{NaiveTime, Timelike};
use serde::Serialize;
use serde_json::{Value, json};
use stock_broker_kis::config::{PaperCredentials, SubmitMode};
use stock_broker_kis::inquiry::{BuyingPower, DailyCcldRow};
use stock_broker_kis::net::order::KisPaperOrderSender;
use stock_broker_kis::net::{Balance, DailyCcld, KisPaperClient};
use stock_broker_kis::order::{
    CashOrder, OrderAnswer, OrderOutcome, OrderPrice, OrderSide, Pdno, RvseCnclAction,
    RvseCnclOrder, RvseCnclQty,
};
use stock_broker_kis::value::parse_count;
use stock_data::calendar::{MarketCalendar, SessionState, local_datetime, market_tz};
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money};
use stock_domain::quality::Quality;
use stock_execution::{
    ApprovalEvidence, BrokerSnapshot, CapitalAccountSnapshot, MarketState, OrderSession,
    PaperVenue, PaperVenueAuthority, PositionTruth, PreflightClock, PreflightIntent,
    PreflightOrderKind, PreflightPermit, PreflightQuote, StaleThresholds, preflight_with_paper,
};
use stock_position::{Purpose, Side};
use stock_stream::config::SessionSpec;
use stock_stream::tape::parse_kr_book;
use stock_stream::vi::{ViObserved, parse_kr_vi};

use super::market_feed::phase_of;
use super::shadow_adapter::broker_view;
use super::{KillRead, KillSource};

/// The report's schema.
pub const REPORT_SCHEMA: &str = "paper_one_name.v1";
/// Bought and sold back: the name's holding is what it was.
pub const EXIT_ROUND_TRIP: i32 = 0;
/// The command line or the deployment file could not be used.
pub const EXIT_USAGE: i32 = 2;
/// Refused before anything was sent (window, session, kill, VI, book,
/// preflight, a refused BUY). Nothing is held.
pub const EXIT_REFUSED: i32 = 3;
/// The BUY was taken and nothing filled before it was cancelled. Nothing is
/// held; the test did not reach the SELL.
pub const EXIT_NOT_FILLED: i32 = 4;
/// The name's holding differs from before: lead is told, nothing retries.
pub const EXIT_HOLDING_LEFT: i32 = 5;
/// An order's fate is unknown: a person checks the paper account.
pub const EXIT_UNKNOWN: i32 = 6;
/// A rehearsal (no `--confirm-paper-one-name-test`): every read and the
/// preflight passed; nothing was sent.
pub const EXIT_REHEARSAL: i32 = 7;
/// The stop-limit probe: KIS refused the stop-limit — the probe's answer,
/// recorded as given; nothing rests.
pub const EXIT_BROKER_REFUSED: i32 = 8;
/// How far above the 하한가 the probe's trigger lies, in ticks.
pub const PROBE_TRIGGER_TICKS: u32 = 2;

/// What one run does.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum OneNameMode {
    /// One marketable BUY and the SELL of what filled (module doc, "The sequence").
    RoundTrip,
    /// One stop-limit SELL that cannot fire, cancelled at once (module doc, "The
    /// stop-limit probe").
    StopLimitProbe,
}

impl OneNameMode {
    /// The report's code.
    pub const fn code(self) -> &'static str {
        match self {
            OneNameMode::RoundTrip => "ROUND_TRIP",
            OneNameMode::StopLimitProbe => "STOP_LIMIT_PROBE",
        }
    }
}

/// How long an ambiguous send is looked for in the balance and the day's
/// orders before it is handed to a person.
pub const CONFIRM_WINDOW: Duration = Duration::from_secs(20);
/// How many times a cancel refused by the rate limit is sent again.
pub const CANCEL_RESENDS: u32 = 3;
/// The pause before such a resend.
pub const CANCEL_RESEND_PAUSE: Duration = Duration::from_secs(2);
/// The most shares one run may order (SB-58 S1, lead 46 safety review
/// 2026-10-13): the owner's test is one share. A larger `--qty` is refused
/// before anything is read or sent; raising it is a reviewed code change.
pub const MAX_QTY: u64 = 1;
/// After a cancel, the balance is read at these pauses and the largest move
/// counts (SB-58 S2): a fill the balance shows late is not read as "nothing
/// filled".
pub const SETTLE_READS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(3),
];
/// The regular session must still run this long after the start.
pub const SESSION_HEADROOM_NS: i64 = 15 * 60 * 1_000_000_000;

/// What one run does (the command line).
#[derive(Clone, Debug)]
pub struct OneNamePlan {
    /// The internal paper account label (`KR-PAPER-1`).
    pub account_id: String,
    /// The KRX short code.
    pub code: String,
    /// Shares to buy.
    pub qty: u64,
    /// How long each order may work before its remainder is cancelled.
    pub fill_timeout: Duration,
    /// The least time between two broker calls (the broker applies it).
    pub pace: Duration,
    /// The KST window the run may start in.
    pub window: (NaiveTime, NaiveTime),
    /// `--confirm-paper-one-name-test` was given: orders are sent.
    pub send: bool,
    /// The run's label (order intent ids, the report).
    pub run_id: String,
    /// Round trip or the stop-limit probe.
    pub mode: OneNameMode,
}

/// What the deployment states for the account (`ShadowConfig::paper_frame`).
pub struct OneNameFrame {
    /// Who approved paper submission for the account.
    pub approved_by: String,
    /// The market's lot.
    pub lot_size: i64,
    /// The account's money scale.
    pub money_scale: u8,
    /// The staleness tiers (quote tolerance included).
    pub stale: StaleThresholds,
    /// Past this age the buying-power answer is not `HEALTHY`.
    pub cash_max_age_ns: i64,
    /// The market calendar of the boot document.
    pub calendar: Arc<dyn MarketCalendar + Send + Sync>,
    /// Whether the contest list holds the name, or why it could not be read.
    pub contest_tradable: Result<bool, String>,
}

/// The broker as the run uses it: execd's client and order sender, paced
/// (`KisOneNameBroker` in the bin), or a script in the tests.
pub trait OneNameBroker {
    /// Whether an order can be sent at all (the credentials allow it).
    fn order_capable(&self) -> bool;
    /// 주식잔고조회, every page.
    fn balance(&mut self) -> Result<Balance, String>;
    /// 매수가능조회 at `won`.
    fn buying_power(&mut self, pdno: &Pdno, won: u64) -> Result<BuyingPower, String>;
    /// `FHKST01010100`, the whole answer.
    fn price(&mut self, pdno: &Pdno) -> Result<Value, String>;
    /// `FHKST01010200`, the whole answer.
    fn book(&mut self, pdno: &Pdno) -> Result<Value, String>;
    /// 주식일별주문체결조회 of `trade_date` (`YYYYMMDD`), every page.
    fn daily_orders(&mut self, trade_date: &str) -> Result<DailyCcld, String>;
    /// One cash order, sent once, with KIS's answer as given. `Err` = refused
    /// before sending.
    fn send_cash(&mut self, order: &CashOrder) -> Result<(OrderOutcome, OrderAnswer), String>;
    /// One cancel, sent once, with KIS's answer as given. `Err` = refused before
    /// sending.
    fn send_cancel(&mut self, order: &RvseCnclOrder)
    -> Result<(OrderOutcome, OrderAnswer), String>;
}

/// Wall time and waiting.
pub trait OneNameClock {
    /// Now, ns since the unix epoch.
    fn now_ns(&self) -> i64;
    /// Waits `pause`.
    fn sleep(&mut self, pause: Duration);
}

/// One step of the run, as the report states it.
#[derive(Clone, Debug, Serialize)]
pub struct Step {
    /// When.
    pub at_ns: i64,
    /// What.
    pub step: &'static str,
    /// What it found.
    pub detail: Value,
}

/// The run's report (the file the bin writes; no account number, no key).
#[derive(Clone, Debug, Serialize)]
pub struct OneNameReport {
    /// [`REPORT_SCHEMA`].
    pub schema: &'static str,
    /// The run.
    pub run_id: String,
    /// The account label.
    pub account_id: String,
    /// The name.
    pub code: String,
    /// Shares asked.
    pub qty: u64,
    /// Orders were to be sent.
    pub send: bool,
    /// [`OneNameMode::code`].
    pub mode: &'static str,
    /// `ROUND_TRIP`, `REHEARSAL`, `REFUSED`, `NOT_FILLED`, `HOLDING_LEFT`,
    /// `UNKNOWN`; the probe's `STOP_LIMIT_CANCELLED`, `CANCEL_UNCONFIRMED`,
    /// `BROKER_REFUSED`.
    pub outcome: &'static str,
    /// The exit code.
    pub exit: i32,
    /// Why, in a line.
    pub reason: String,
    /// What a person must do now, when anything.
    pub operator: Option<String>,
    /// The name's holding before and after (shares).
    pub holding_before: Option<u64>,
    /// After the run.
    pub holding_after: Option<u64>,
    /// Shares bought and sold.
    pub bought: u64,
    /// Shares sold.
    pub sold: u64,
    /// Orders sent (each once).
    pub orders_sent: u32,
    /// Cancels sent (resends of a rate-limited cancel included).
    pub cancels_sent: u32,
    /// Start and end.
    pub started_at_ns: i64,
    /// End.
    pub ended_at_ns: i64,
    /// Every step.
    pub steps: Vec<Step>,
}

/// An order the broker took: its number, branch and the instant it went out.
#[derive(Clone, Debug)]
struct Working {
    odno: Option<String>,
    org_no: Option<String>,
    sent_at_ns: i64,
}

/// How an order leg ended.
enum LegEnd {
    /// Shares filled (0 when the remainder was cancelled with nothing filled).
    Filled(u64),
    /// The broker refused the order before taking it.
    Refused(String),
    /// Its fate cannot be stated.
    Unknown(String),
}

struct Run<'a> {
    plan: &'a OneNamePlan,
    frame: &'a OneNameFrame,
    broker: &'a mut dyn OneNameBroker,
    kills: &'a dyn KillSource,
    clock: &'a mut dyn OneNameClock,
    pdno: Pdno,
    instrument: InstrumentId,
    trade_date: String,
    session: Option<SessionSpec>,
    report: OneNameReport,
    /// Order numbers the broker took this run, in order.
    sent_odnos: Vec<String>,
}

/// Runs the test once (module doc) and returns its report.
pub fn run(
    plan: &OneNamePlan,
    frame: &OneNameFrame,
    broker: &mut dyn OneNameBroker,
    kills: &dyn KillSource,
    clock: &mut dyn OneNameClock,
) -> OneNameReport {
    let started = clock.now_ns();
    let report = OneNameReport {
        schema: REPORT_SCHEMA,
        run_id: plan.run_id.clone(),
        account_id: plan.account_id.clone(),
        code: plan.code.clone(),
        qty: plan.qty,
        send: plan.send,
        mode: plan.mode.code(),
        outcome: "REFUSED",
        exit: EXIT_REFUSED,
        reason: String::new(),
        operator: None,
        holding_before: None,
        holding_after: None,
        bought: 0,
        sold: 0,
        orders_sent: 0,
        cancels_sent: 0,
        started_at_ns: started,
        ended_at_ns: started,
        steps: Vec::new(),
    };
    let (pdno, instrument) = match (Pdno::new(&plan.code), InstrumentId::new(plan.code.clone())) {
        (Ok(pdno), Ok(instrument)) if plan.qty > 0 && plan.qty <= MAX_QTY => (pdno, instrument),
        _ => {
            let mut report = report;
            report.outcome = "REFUSED";
            report.exit = EXIT_USAGE;
            report.reason = format!(
                "{:?} x {} is not a KRX code and a quantity of 1 to {MAX_QTY}",
                plan.code, plan.qty
            );
            return report;
        }
    };
    let trade_date = local_datetime(started, market_tz(MarketId::Kr))
        .format("%Y%m%d")
        .to_string();
    let mut state = Run {
        plan,
        frame,
        broker,
        kills,
        clock,
        pdno,
        instrument,
        trade_date,
        session: None,
        report,
        sent_odnos: Vec::new(),
    };
    let (outcome, exit, reason) = state.drive();
    if state.report.orders_sent > 0 {
        state.daily_orders_after();
    }
    let mut report = state.report;
    report.outcome = outcome;
    report.exit = exit;
    report.reason = reason;
    report.ended_at_ns = state.clock.now_ns();
    report
}

type Ending = (&'static str, i32, String);

fn refused(reason: impl Into<String>) -> Ending {
    ("REFUSED", EXIT_REFUSED, reason.into())
}

impl Run<'_> {
    fn note(&mut self, step: &'static str, detail: Value) {
        let at_ns = self.clock.now_ns();
        self.report.steps.push(Step {
            at_ns,
            step,
            detail,
        });
    }

    fn drive(&mut self) -> Ending {
        if self.plan.mode == OneNameMode::StopLimitProbe {
            return self.probe();
        }
        if let Err(reason) = self.gates() {
            return refused(reason);
        }
        let before = match self.holding() {
            Ok(held) => held,
            Err(error) => return refused(format!("the balance cannot be read: {error}")),
        };
        self.report.holding_before = Some(before);
        if let Err(reason) = self.no_working_order() {
            return refused(reason);
        }
        if let Err(reason) = self.vi_clear() {
            return refused(reason);
        }
        let quote = match self.quote("book_before_buy") {
            Ok(quote) => quote,
            Err(reason) => return refused(reason),
        };
        let ask = quote.ask();
        let Some(ask_won) = won_of(ask) else {
            return refused(format!("the ask {ask:?} is not whole won"));
        };
        let permit = self.preflight(Side::Buy, Purpose::Add, ask_won, self.plan.qty, quote, true);
        if let Err(reason) = permit {
            return refused(reason);
        }
        if !self.plan.send {
            return (
                "REHEARSAL",
                EXIT_REHEARSAL,
                format!(
                    "rehearsal: every read and the BUY preflight at {ask_won} passed; nothing was sent \
                     (--confirm-paper-one-name-test sends)"
                ),
            );
        }
        let bought = match self.leg(OrderSide::Buy, ask_won, self.plan.qty, before) {
            LegEnd::Filled(filled) => filled,
            LegEnd::Refused(reason) => return refused(format!("the BUY was refused: {reason}")),
            LegEnd::Unknown(reason) => {
                self.report.operator = Some(format!(
                    "모의 계좌에서 {} 매수 주문의 상태(미체결·체결)를 확인해 주세요. 도구는 다시 보내지 않았습니다.",
                    self.plan.code
                ));
                return ("UNKNOWN", EXIT_UNKNOWN, reason);
            }
        };
        self.report.bought = bought;
        if bought == 0 {
            return (
                "NOT_FILLED",
                EXIT_NOT_FILLED,
                format!(
                    "the BUY at {ask_won} did not fill within {} s and was cancelled; nothing is held",
                    self.plan.fill_timeout.as_secs()
                ),
            );
        }
        let sold = self.sell(bought, before);
        self.report.sold = sold.as_ref().map_or(0, |(sold, _)| *sold);
        let after = self.holding().ok();
        self.report.holding_after = after;
        self.note("balance_after", json!({ "holding": after }));
        match (sold, after) {
            (Ok(_), Some(after)) if after == before => (
                "ROUND_TRIP",
                EXIT_ROUND_TRIP,
                format!("bought {bought} and sold them back; the holding is {before} as before"),
            ),
            (Err(unknown), _) => {
                self.report.operator = Some(format!(
                    "모의 계좌에서 {} 매도 주문의 상태를 확인하고, 남은 보유가 있으면 리드(46)에게 알려 주세요.",
                    self.plan.code
                ));
                ("UNKNOWN", EXIT_UNKNOWN, unknown)
            }
            (Ok((sold, why)), after) => {
                self.report.operator = Some(format!(
                    "{} 보유가 시험 전과 다릅니다(전 {before}, 후 {}). 리드(46)에게 알려 주세요. 도구는 다시 팔지 않습니다.",
                    self.plan.code,
                    after.map_or_else(|| "읽지 못함".to_string(), |held| held.to_string())
                ));
                (
                    "HOLDING_LEFT",
                    EXIT_HOLDING_LEFT,
                    format!("bought {bought}, sold {sold}: {why}"),
                )
            }
        }
    }

    /// Window, session, kill, contest list.
    fn gates(&mut self) -> Result<(), String> {
        let now = self.clock.now_ns();
        let local = local_datetime(now, market_tz(MarketId::Kr));
        let time = local
            .time()
            .with_nanosecond(0)
            .unwrap_or_else(|| local.time());
        let (from, until) = self.plan.window;
        self.note("window", json!({ "kst": time.to_string(), "from": from.to_string(), "until": until.to_string() }));
        if time < from || time > until {
            return Err(format!("{time} KST is outside the window {from}–{until}"));
        }
        let state_now = self
            .frame
            .calendar
            .session_state(now)
            .map_err(|error| error.to_string())?;
        let state_later = self
            .frame
            .calendar
            .session_state(now.saturating_add(SESSION_HEADROOM_NS))
            .map_err(|error| error.to_string())?;
        let (open, status) = broker_view(phase_of(state_now), OrderSession::Regular);
        self.note(
            "session",
            json!({ "now": format!("{state_now:?}"), "in_15_min": format!("{state_later:?}"),
                    "session_open": open, "instrument_status": status.code() }),
        );
        if state_now != SessionState::Regular || state_later != SessionState::Regular || !open {
            return Err("not inside the regular session with 15 minutes to spare".to_string());
        }
        let day = self
            .frame
            .calendar
            .trading_day(now)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "today is not a trading day".to_string())?;
        let hours = self
            .frame
            .calendar
            .session_hours(day.date)
            .map_err(|error| error.to_string())?;
        self.session = Some(
            SessionSpec::resolve(MarketId::Kr, &day.date.to_string(), true, day.early_close)
                .and_then(|spec| spec.with_session_hours(hours))
                .map_err(|error| error.to_string())?,
        );
        let kill = self.kills.kill(&self.plan.account_id);
        self.note("kill", json!({ "read": kill_code(&kill) }));
        if kill != KillRead::Clear {
            return Err(format!(
                "the kill switch of {} is not CLEAR ({})",
                self.plan.account_id,
                kill_code(&kill)
            ));
        }
        let tradable = self.frame.contest_tradable.clone();
        self.note(
            "contest",
            json!({ "tradable": tradable.as_ref().ok(), "error": tradable.as_ref().err() }),
        );
        match tradable {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!("{} is not on the contest list", self.plan.code)),
            Err(error) => Err(format!("the contest list cannot be read: {error}")),
        }
    }

    /// The name's holding (shares) in a fresh balance answer.
    fn holding(&mut self) -> Result<u64, String> {
        let balance = self.broker.balance()?;
        let mut held = 0_u64;
        for row in balance
            .holdings
            .iter()
            .filter(|row| row.pdno == self.plan.code)
        {
            let qty = row
                .hldg_qty
                .ok_or_else(|| format!("{}'s hldg_qty is unreadable", self.plan.code))?;
            held = held.checked_add(qty).ok_or("holding overflow")?;
        }
        self.note(
            "balance",
            json!({ "holding": held, "pages": balance.pages }),
        );
        Ok(held)
    }

    /// No working order on the name today (as far as the day's orders say).
    fn no_working_order(&mut self) -> Result<(), String> {
        let date = self.trade_date.clone();
        let orders = self.broker.daily_orders(&date)?;
        let working: Vec<String> = orders
            .rows
            .iter()
            .filter(|row| field(row, "pdno").as_deref() == Some(self.plan.code.as_str()))
            .filter(|row| count(row, "rmn_qty").is_some_and(|left| left > 0))
            .filter_map(|row| field(row, "odno"))
            .collect();
        self.note(
            "daily_orders",
            json!({ "rows": orders.rows.len(), "working_on_name": working }),
        );
        if working.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "{} has working orders today: {working:?}",
                self.plan.code
            ))
        }
    }

    /// The VI state `CLEAR`; the inquire-price answer it was read from.
    fn vi_clear(&mut self) -> Result<Value, String> {
        let body = self.broker.price(&self.pdno)?;
        let received = self.clock.now_ns();
        let row =
            parse_kr_vi(&body, &self.plan.code, received).map_err(|error| error.to_string())?;
        self.note(
            "vi",
            json!({ "state": row.state.code(), "vi_cls_code": row.vi_cls_code, "ovtm_vi_cls_code": row.ovtm_vi_cls_code,
                    "stck_prpr": row.stck_prpr }),
        );
        let band = price_band_evidence(&body);
        self.note("price_band", band);
        match row.state {
            ViObserved::Clear => Ok(body),
            other => Err(format!(
                "{}'s VI state is {} — no order",
                self.plan.code,
                other.code()
            )),
        }
    }

    fn quote(&mut self, step: &'static str) -> Result<PreflightQuote, String> {
        let body = self.broker.book(&self.pdno)?;
        let received = self.clock.now_ns();
        let session = self.session.as_ref().ok_or("no session resolved")?;
        let row = parse_kr_book(&body, &self.plan.code, session, received)
            .map_err(|error| error.to_string())?
            .ok_or("the paper host's book names no acceptance time at or before its receipt")?;
        let quote = crate::composition::quotes::preflight(&row, MarketId::Kr)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("the book is {} — no two-sided top", row.quality.code()))?;
        self.note(
            step,
            json!({ "bid": row.bid_price, "ask": row.ask_price, "bid_size": row.bid_size, "ask_size": row.ask_size,
                    "quality": row.quality.code(), "occurred_at_ns": row.occurred_at_ns, "received_at_ns": received }),
        );
        Ok(quote)
    }

    /// `preflight_with_paper` for one order (module doc).
    fn preflight(
        &mut self,
        side: Side,
        purpose: Purpose,
        won: u64,
        qty: u64,
        quote: PreflightQuote,
        ask_cash: bool,
    ) -> Result<PreflightPermit, String> {
        let now = self.clock.now_ns();
        let leg = if side == Side::Buy { "buy" } else { "sell" };
        // Cash: the buying-power answer at the order's price, `HEALTHY` while
        // younger than the venue's tolerance (module doc, "account truth").
        let (cash, truth) = if ask_cash {
            let power = self.broker.buying_power(&self.pdno, won)?;
            let at = self.clock.now_ns();
            let cash = power
                .ord_psbl_cash
                .and_then(|cash| cash.whole())
                .filter(|won| *won >= 0)
                .ok_or("ord_psbl_cash is absent or unreadable")?;
            self.note(
                "buying_power",
                json!({ "ord_psbl_cash": cash, "msg_cd": power.msg_cd }),
            );
            let fresh = now.saturating_sub(at) <= self.frame.cash_max_age_ns;
            (
                cash,
                if fresh {
                    Quality::Healthy
                } else {
                    Quality::Stale
                },
            )
        } else {
            // A SELL spends no cash: check 11 reads none.
            (0, Quality::Healthy)
        };
        let money = |raw: i64| {
            Money::new(raw, 0)
                .and_then(|value| value.normalize_to(self.frame.money_scale))
                .map_err(|error| error.to_string())
        };
        let account = CapitalAccountSnapshot::new(
            &self.plan.account_id,
            MarketId::Kr,
            money(cash)?,
            money(0)?,
            0,
            0,
        )
        .map_err(|deny| deny.to_string())?;
        let kill = self
            .kills
            .kill(&self.plan.account_id)
            .for_order(purpose.is_new_risk())?;
        let state = self
            .frame
            .calendar
            .session_state(now)
            .map_err(|error| error.to_string())?;
        let (session_open, status) = broker_view(phase_of(state), OrderSession::Regular);
        // A rehearsal asks the gate as if confirmed, so its verdict is read;
        // nothing can be sent without the confirmation (the sender refuses).
        let capable = self.broker.order_capable() || !self.plan.send;
        let broker = BrokerSnapshot::new(
            truth,
            session_open,
            capable,
            status,
            self.frame.lot_size,
            now,
        )
        .map_err(|deny| deny.to_string())?;
        let market = MarketState::new(quote.quality(), quote.as_of_ns(), kill, self.frame.stale);
        let truth = PositionTruth::new(false, true, None, now).map_err(|deny| deny.to_string())?;
        let authority = PaperVenueAuthority::new(
            PaperVenue::KisPaper,
            &self.plan.account_id,
            capable,
            Some(self.frame.approved_by.as_str()),
        );
        let price = Fixed::new(i64::try_from(won).map_err(|_| "price overflow")?, 0)
            .and_then(|price| price.normalize_to(MarketId::Kr.price_scale()))
            .map_err(|error| error.to_string())?;
        let qty_fixed = Fixed::new(i64::try_from(qty).map_err(|_| "qty overflow")?, 0)
            .map_err(|error| error.to_string())?;
        let intent = PreflightIntent::new(
            &format!("{}-{leg}", self.plan.run_id),
            &self.plan.account_id,
            MarketId::Kr,
            self.instrument.clone(),
            side,
            purpose,
            PreflightOrderKind::Limit,
            qty_fixed,
            Some(price),
            0,
            ExecutionMode::Paper,
        )
        .map_err(|deny| deny.to_string())?;
        let verdict = preflight_with_paper(
            &intent,
            &broker,
            &market,
            Some(&quote),
            &account,
            Some(&truth),
            &ApprovalEvidence::none(),
            Some(&authority),
            PreflightClock::new(now),
        );
        match verdict {
            Ok(permit) => {
                self.note(
                    if side == Side::Buy { "preflight_buy" } else { "preflight_sell" },
                    json!({ "permit": permit, "price": won, "qty": qty, "as_if_confirmed": !self.plan.send }),
                );
                Ok(permit)
            }
            Err(deny) => {
                self.note(
                    if side == Side::Buy {
                        "preflight_buy"
                    } else {
                        "preflight_sell"
                    },
                    json!({ "deny": deny, "price": won, "qty": qty }),
                );
                Err(format!("preflight refused the {leg}: {deny}"))
            }
        }
    }

    /// One order leg: send once, watch, cancel the remainder at the timeout,
    /// state what filled. `held_before` is the holding before this leg.
    fn leg(&mut self, side: OrderSide, won: u64, qty: u64, held_before: u64) -> LegEnd {
        let order = CashOrder {
            pdno: self.pdno.clone(),
            side,
            qty,
            price: OrderPrice::Limit { won },
        };
        let label = if side == OrderSide::Buy {
            "send_buy"
        } else {
            "send_sell"
        };
        let sent_at = self.clock.now_ns();
        let outcome = self.broker.send_cash(&order);
        self.report.orders_sent += u32::from(outcome.is_ok());
        let working = match outcome {
            Err(refused) => {
                self.note(label, json!({ "refused_before_send": refused }));
                return LegEnd::Refused(refused);
            }
            Ok((outcome, answer)) => {
                self.note(
                    label,
                    json!({ "price": won, "qty": qty, "outcome": outcome, "answer": answer }),
                );
                match outcome {
                    OrderOutcome::Accepted { odno, org_no, .. } => Working {
                        odno: Some(odno),
                        org_no,
                        sent_at_ns: sent_at,
                    },
                    OrderOutcome::AmbiguousSubmit { .. } => {
                        match self.confirm(side, qty, held_before, sent_at) {
                            Some(working) => working,
                            None => {
                                return LegEnd::Unknown(format!(
                                    "the {label} answer was ambiguous and neither the balance nor the day's orders \
                                 show it within {} s; not resent",
                                    CONFIRM_WINDOW.as_secs()
                                ));
                            }
                        }
                    }
                    other => return LegEnd::Refused(format!("{other:?}")),
                }
            }
        };
        if let Some(odno) = &working.odno {
            self.sent_odnos.push(odno.clone());
        }
        let filled = self.watch(side, qty, held_before, &working);
        if filled >= qty {
            return LegEnd::Filled(qty);
        }
        let cancelled = self.cancel(side, OrderPrice::Limit { won }, qty - filled, &working);
        // After the cancel: what filled, read again over a few seconds — a
        // fill the balance shows late counts (SB-58 S2).
        let mut settled: Option<u64> = None;
        for pause in SETTLE_READS {
            self.clock.sleep(pause);
            if let Some(read) = self.filled(side, held_before, &working) {
                settled = Some(settled.map_or(read, |seen| seen.max(read)));
            }
        }
        match settled {
            Some(filled) if filled >= qty => LegEnd::Filled(qty),
            // The remainder is still the broker's to fill: what filled so far
            // is not the end of it.
            Some(filled) if !cancelled => LegEnd::Unknown(format!(
                "the cancel of the remainder was not accepted ({filled} of {qty} filled so far); \
                 not resent"
            )),
            Some(filled) => LegEnd::Filled(filled),
            None => LegEnd::Unknown("what filled cannot be read after the cancel".to_string()),
        }
    }

    /// Shares filled by `working`: the holding change (the truth), or the
    /// order's row when the balance cannot be read.
    fn filled(&mut self, side: OrderSide, held_before: u64, working: &Working) -> Option<u64> {
        let held = self.holding().ok();
        let by_balance = held.map(|held| match side {
            OrderSide::Buy => held.saturating_sub(held_before),
            OrderSide::Sell => held_before.saturating_sub(held),
        });
        by_balance.or_else(|| {
            self.row_of(working)
                .and_then(|row| count(&row, "tot_ccld_qty"))
        })
    }

    fn watch(&mut self, side: OrderSide, qty: u64, held_before: u64, working: &Working) -> u64 {
        let deadline = working
            .sent_at_ns
            .saturating_add(duration_ns(self.plan.fill_timeout));
        let mut filled = 0;
        while self.clock.now_ns() < deadline {
            self.clock.sleep(Duration::from_secs(1));
            if let Some(now_filled) = self.filled(side, held_before, working) {
                filled = now_filled;
                if filled >= qty {
                    break;
                }
            }
        }
        self.note(
            "watched",
            json!({ "side": format!("{side:?}"), "filled": filled, "qty": qty }),
        );
        filled
    }

    /// Cancels the remainder of the order priced `original` (restated, as the
    /// cancel body requires): a definitive rate-limit refusal is resent up to
    /// [`CANCEL_RESENDS`] times; anything else is not. `true` when KIS
    /// accepted the cancel.
    fn cancel(
        &mut self,
        side: OrderSide,
        original: OrderPrice,
        left: u64,
        working: &Working,
    ) -> bool {
        let row = self.row_of(working);
        let odno = working
            .odno
            .clone()
            .or_else(|| row.as_ref().and_then(|row| field(row, "odno")));
        let org_no = working
            .org_no
            .clone()
            .or_else(|| row.as_ref().and_then(|row| field(row, "ord_gno_brno")));
        let (Some(odno), Some(org_no)) = (odno, org_no) else {
            self.note(
                "cancel",
                json!({ "skipped": "no order number or branch to cancel by" }),
            );
            return false;
        };
        let order = RvseCnclOrder {
            org_no,
            orig_odno: odno,
            action: RvseCnclAction::Cancel { original },
            qty: RvseCnclQty::AllRemaining { qty: left },
        };
        for attempt in 0..=CANCEL_RESENDS {
            if attempt > 0 {
                self.clock.sleep(CANCEL_RESEND_PAUSE);
            }
            let outcome = self.broker.send_cancel(&order);
            self.report.cancels_sent += u32::from(outcome.is_ok());
            self.note(
                "cancel",
                json!({ "side": format!("{side:?}"), "attempt": attempt,
                        "outcome": outcome.as_ref().ok().map(|(outcome, _)| outcome),
                        "answer": outcome.as_ref().ok().map(|(_, answer)| answer),
                        "refused_before_send": outcome.as_ref().err() }),
            );
            match outcome {
                Ok((OrderOutcome::RateLimited { .. }, _)) if attempt < CANCEL_RESENDS => {}
                Ok((OrderOutcome::Accepted { .. }, _)) => return true,
                _ => return false,
            }
        }
        false
    }

    /// An ambiguous send looked for in the balance and the day's orders.
    fn confirm(
        &mut self,
        side: OrderSide,
        qty: u64,
        held_before: u64,
        sent_at: i64,
    ) -> Option<Working> {
        let deadline = sent_at.saturating_add(duration_ns(CONFIRM_WINDOW));
        let code = if side == OrderSide::Buy { "02" } else { "01" };
        while self.clock.now_ns() < deadline {
            self.clock.sleep(Duration::from_secs(1));
            let date = self.trade_date.clone();
            if let Ok(orders) = self.broker.daily_orders(&date) {
                let at_or_after = local_datetime(sent_at, market_tz(MarketId::Kr))
                    .format("%H%M%S")
                    .to_string();
                if let Some(row) = orders.rows.iter().find(|row| {
                    field(row, "pdno").as_deref() == Some(self.plan.code.as_str())
                        && field(row, "sll_buy_dvsn_cd").as_deref() == Some(code)
                        && count(row, "ord_qty") == Some(qty)
                        && field(row, "ord_tmd").is_some_and(|tmd| tmd >= at_or_after)
                }) {
                    self.note(
                        "confirmed_by_daily_orders",
                        json!({ "odno": field(row, "odno") }),
                    );
                    return Some(Working {
                        odno: field(row, "odno"),
                        org_no: field(row, "ord_gno_brno"),
                        sent_at_ns: sent_at,
                    });
                }
            }
            if let Ok(held) = self.holding() {
                let moved = match side {
                    OrderSide::Buy => held > held_before,
                    OrderSide::Sell => held < held_before,
                };
                if moved {
                    self.note("confirmed_by_balance", json!({ "holding": held }));
                    return Some(Working {
                        odno: None,
                        org_no: None,
                        sent_at_ns: sent_at,
                    });
                }
            }
        }
        None
    }

    /// The day's orders read once more after a run that sent (lead 46,
    /// SB-48 3(b)): how many rows `VTTC0081R` returns, the name's rows, and
    /// whether each order this run sent has its row — a restarted execd takes
    /// a working paper order back only from that row (`match_unknown`), and
    /// paper has not been seen to return one. Recorded; the outcome is not
    /// changed by it.
    fn daily_orders_after(&mut self) {
        let date = self.trade_date.clone();
        let detail = match self.broker.daily_orders(&date) {
            Err(error) => json!({ "error": error }),
            Ok(orders) => {
                let on_name: Vec<&DailyCcldRow> = orders
                    .rows
                    .iter()
                    .filter(|row| field(row, "pdno").as_deref() == Some(self.plan.code.as_str()))
                    .collect();
                let sent: Vec<Value> = self
                    .sent_odnos
                    .iter()
                    .map(|odno| {
                        let row = orders.rows.iter().any(|row| {
                            field(row, "odno")
                                .is_some_and(|row_odno| odno_key(&row_odno) == odno_key(odno))
                        });
                        json!({ "odno": odno, "row": row })
                    })
                    .collect();
                json!({ "rows": orders.rows.len(), "pages": orders.pages, "msg_cd": orders.msg_cd,
                        "on_name": on_name, "sent": sent })
            }
        };
        self.note("daily_orders_after", detail);
    }

    /// The day's row of `working`, when the day's orders hold one.
    fn row_of(&mut self, working: &Working) -> Option<DailyCcldRow> {
        let odno = working.odno.as_deref()?;
        let date = self.trade_date.clone();
        let orders = self.broker.daily_orders(&date).ok()?;
        orders.rows.into_iter().find(|row| {
            field(row, "odno").is_some_and(|row_odno| odno_key(&row_odno) == odno_key(odno))
        })
    }

    /// The stop-limit probe (module doc, "The stop-limit probe").
    fn probe(&mut self) -> Ending {
        if let Err(reason) = self.gates() {
            return refused(reason);
        }
        let (before, orderable) = match self.holding_orderable() {
            Ok(read) => read,
            Err(error) => return refused(format!("the balance cannot be read: {error}")),
        };
        self.report.holding_before = Some(before);
        if orderable < self.plan.qty {
            return refused(format!(
                "{} holds {before} shares, {orderable} orderable: the probe sells {} held share",
                self.plan.code, self.plan.qty
            ));
        }
        if let Err(reason) = self.no_working_order() {
            return refused(reason);
        }
        let price_body = match self.vi_clear() {
            Ok(body) => body,
            Err(reason) => return refused(reason),
        };
        let prices = lower_limit(&price_body).and_then(|lower| {
            ticks_above(lower, PROBE_TRIGGER_TICKS).map(|trigger| (trigger, lower))
        });
        let (trigger, limit) = match prices {
            Ok(prices) => prices,
            Err(reason) => return refused(format!("no stop-limit price: {reason}")),
        };
        self.note(
            "stop_limit_prices",
            json!({ "lower_limit": limit, "trigger": trigger, "limit": limit,
                    "ticks_above_lower_limit": PROBE_TRIGGER_TICKS }),
        );
        let quote = match self.quote("book_before_probe") {
            Ok(quote) => quote,
            Err(reason) => return refused(reason),
        };
        let Some(bid_won) = won_of(quote.bid()) else {
            return refused(format!("the bid {:?} is not whole won", quote.bid()));
        };
        if trigger >= bid_won {
            return refused(format!(
                "the trigger {trigger} is not below the bid {bid_won}: the stop could fire at once"
            ));
        }
        let qty = self.plan.qty;
        if let Err(reason) = self.preflight(
            Side::Sell,
            Purpose::ProtectiveExit,
            limit,
            qty,
            quote,
            false,
        ) {
            return refused(reason);
        }
        if !self.plan.send {
            return (
                "REHEARSAL",
                EXIT_REHEARSAL,
                format!(
                    "rehearsal: every read and the stop-limit SELL preflight (trigger {trigger}, limit \
                     {limit}) passed; nothing was sent (--confirm-paper-one-name-test sends)"
                ),
            );
        }
        let price = OrderPrice::StopLimit {
            trigger_won: trigger,
            limit_won: limit,
        };
        let order = CashOrder {
            pdno: self.pdno.clone(),
            side: OrderSide::Sell,
            qty,
            price,
        };
        let sent_at = self.clock.now_ns();
        let outcome = self.broker.send_cash(&order);
        self.report.orders_sent += u32::from(outcome.is_ok());
        let outcome = match outcome {
            Err(refused_before) => {
                self.note(
                    "send_stop_limit",
                    json!({ "refused_before_send": refused_before }),
                );
                return refused(format!("the stop-limit was not sent: {refused_before}"));
            }
            Ok((outcome, answer)) => {
                self.note(
                    "send_stop_limit",
                    json!({ "ord_dvsn": "22", "trigger": trigger, "limit": limit, "qty": qty,
                            "outcome": outcome, "answer": answer }),
                );
                outcome
            }
        };
        let working = match outcome {
            OrderOutcome::Accepted { odno, org_no, .. } => Working {
                odno: Some(odno),
                org_no,
                sent_at_ns: sent_at,
            },
            OrderOutcome::Rejected {
                http_status,
                msg_cd,
                msg,
            } => {
                return (
                    "BROKER_REFUSED",
                    EXIT_BROKER_REFUSED,
                    format!(
                        "KIS refused the stop-limit (HTTP {http_status}, {msg_cd}: {msg}); nothing rests"
                    ),
                );
            }
            OrderOutcome::AmbiguousSubmit { .. } => {
                match self.confirm(OrderSide::Sell, qty, before, sent_at) {
                    Some(working) => working,
                    None => {
                        self.report.operator = Some(stop_left_note(&self.plan.code, None));
                        return (
                            "UNKNOWN",
                            EXIT_UNKNOWN,
                            format!(
                                "the stop-limit answer was ambiguous and the day's orders do not show it \
                                 within {} s; not resent",
                                CONFIRM_WINDOW.as_secs()
                            ),
                        );
                    }
                }
            }
            other => return refused(format!("the stop-limit was not taken: {other:?}")),
        };
        if let Some(odno) = &working.odno {
            self.sent_odnos.push(odno.clone());
        }
        self.stop_rows("daily_orders_stop_resting", &working);
        let cancelled = self.cancel(OrderSide::Sell, price, qty, &working);
        let mut after: Option<u64> = None;
        for pause in SETTLE_READS {
            self.clock.sleep(pause);
            if let Ok(held) = self.holding() {
                // The lowest read counts: a fill the balance shows late is not missed.
                after = Some(after.map_or(held, |seen| seen.min(held)));
            }
        }
        self.report.holding_after = after;
        let confirmed = self.stop_rows("daily_orders_after_cancel", &working);
        let odno = working.odno.clone();
        if after != Some(before) {
            self.report.operator = Some(format!(
                "{} 보유가 시험 전과 다릅니다(전 {before}, 후 {}). 스톱지정가 매도({})의 체결 여부를 확인하고 \
                 리드(46)에게 알려 주세요.",
                self.plan.code,
                after.map_or_else(|| "읽지 못함".to_string(), |held| held.to_string()),
                odno.as_deref().unwrap_or("증권사 답에 주문번호 없음")
            ));
            return (
                "HOLDING_LEFT",
                EXIT_HOLDING_LEFT,
                format!(
                    "after the stop-limit's cancel the holding reads {after:?}, {before} before"
                ),
            );
        }
        if !cancelled {
            self.report.operator = Some(stop_left_note(&self.plan.code, odno.as_deref()));
            return (
                "UNKNOWN",
                EXIT_UNKNOWN,
                "KIS took the stop-limit but not its cancel; not resent".to_string(),
            );
        }
        if confirmed {
            (
                "STOP_LIMIT_CANCELLED",
                EXIT_ROUND_TRIP,
                format!(
                    "KIS took the stop-limit (trigger {trigger}, limit {limit}) and its cancel; the day's \
                     orders show it cancelled and the holding is {before} as before"
                ),
            )
        } else {
            self.report.operator = Some(stop_left_note(&self.plan.code, odno.as_deref()));
            (
                "CANCEL_UNCONFIRMED",
                EXIT_UNKNOWN,
                format!(
                    "KIS took the stop-limit (trigger {trigger}, limit {limit}) and its cancel, and the \
                     holding is {before} as before, but no day's-order row shows it cancelled"
                ),
            )
        }
    }

    /// The name's holding and its orderable shares (`ord_psbl_qty`) in a fresh
    /// balance answer; an unreadable `ord_psbl_qty` refuses.
    fn holding_orderable(&mut self) -> Result<(u64, u64), String> {
        let balance = self.broker.balance()?;
        let (mut held, mut orderable) = (0_u64, 0_u64);
        for row in balance
            .holdings
            .iter()
            .filter(|row| row.pdno == self.plan.code)
        {
            let qty = row
                .hldg_qty
                .ok_or_else(|| format!("{}'s hldg_qty is unreadable", self.plan.code))?;
            let free = row
                .ord_psbl_qty
                .ok_or_else(|| format!("{}'s ord_psbl_qty is unreadable", self.plan.code))?;
            held = held.checked_add(qty).ok_or("holding overflow")?;
            orderable = orderable.checked_add(free).ok_or("holding overflow")?;
        }
        self.note(
            "balance",
            json!({ "holding": held, "orderable": orderable, "pages": balance.pages }),
        );
        Ok((held, orderable))
    }

    /// The day's orders as they state `working` (step `step`): its row with every
    /// kept field (the stop-limit's `ord_dvsn_cd` and `stpm_*` among them) and any
    /// row naming it as `orgn_odno` (its cancel). `true` when they show it
    /// cancelled: its row `cncl_yn` `Y`, or nothing left and nothing filled, or a
    /// cancel row naming it.
    fn stop_rows(&mut self, step: &'static str, working: &Working) -> bool {
        let date = self.trade_date.clone();
        let orders = match self.broker.daily_orders(&date) {
            Ok(orders) => orders,
            Err(error) => {
                self.note(step, json!({ "error": error }));
                return false;
            }
        };
        let Some(odno) = working.odno.as_deref().map(odno_key) else {
            self.note(
                step,
                json!({ "rows": orders.rows.len(), "skipped": "no order number" }),
            );
            return false;
        };
        let own = orders
            .rows
            .iter()
            .find(|row| field(row, "odno").is_some_and(|row_odno| odno_key(&row_odno) == odno));
        let cancels: Vec<&DailyCcldRow> = orders
            .rows
            .iter()
            .filter(|row| field(row, "orgn_odno").is_some_and(|orgn| odno_key(&orgn) == odno))
            .collect();
        let cancelled = own.is_some_and(|row| {
            field(row, "cncl_yn").as_deref() == Some("Y")
                || (count(row, "rmn_qty") == Some(0) && count(row, "tot_ccld_qty") == Some(0))
        }) || !cancels.is_empty();
        self.note(
            step,
            json!({ "rows": orders.rows.len(), "msg_cd": orders.msg_cd, "row": own,
                    "ord_dvsn_cd": own.and_then(DailyCcldRow::order_division),
                    "stpm_cndt_pric": own.and_then(DailyCcldRow::stop_condition_price),
                    "stpm_efct_occr_yn": own.and_then(DailyCcldRow::stop_triggered),
                    "stpm_efct_occr_dtmd": own.and_then(DailyCcldRow::stop_triggered_at),
                    "cancel_rows": cancels, "cancelled": cancelled }),
        );
        cancelled
    }

    /// Sells `qty` at the bid; `Ok((sold, why))` when the sale's fate is
    /// known, `Err` when it is not.
    fn sell(&mut self, qty: u64, before: u64) -> Result<(u64, String), String> {
        let quote = match self.quote("book_before_sell") {
            Ok(quote) => quote,
            Err(reason) => return Ok((0, format!("no SELL: {reason}"))),
        };
        let Some(bid_won) = won_of(quote.bid()) else {
            return Ok((0, "no SELL: the bid is not whole won".to_string()));
        };
        if let Err(reason) = self.preflight(Side::Sell, Purpose::Exit, bid_won, qty, quote, false) {
            return Ok((0, format!("no SELL: {reason}")));
        }
        let held = before.saturating_add(qty);
        match self.leg(OrderSide::Sell, bid_won, qty, held) {
            LegEnd::Filled(sold) if sold == qty => Ok((sold, String::new())),
            LegEnd::Filled(sold) => Ok((
                sold,
                format!("the SELL at {bid_won} filled {sold} of {qty} before its cancel"),
            )),
            LegEnd::Refused(reason) => Ok((0, format!("the SELL was refused: {reason}"))),
            LegEnd::Unknown(reason) => Err(reason),
        }
    }
}

/// The broker over execd's paper client and order sender
/// (`stock_broker_kis::net`): no token cache (one token for the run, nothing
/// written), no notice socket, every call at least `pace` after the last.
pub struct KisOneNameBroker {
    runtime: tokio::runtime::Runtime,
    client: KisPaperClient,
    pace: Duration,
    last: Option<std::time::Instant>,
}

impl KisOneNameBroker {
    /// The client for `credentials`' paper account.
    ///
    /// # Errors
    ///
    /// The client or its runtime cannot be built.
    pub fn open(
        credentials: &PaperCredentials,
        pace: Duration,
    ) -> Result<KisOneNameBroker, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| format!("the I/O runtime: {error}"))?;
        let client = KisPaperClient::new(credentials, None).map_err(|error| error.to_string())?;
        Ok(KisOneNameBroker {
            runtime,
            client,
            pace,
            last: None,
        })
    }

    fn wait(&mut self) {
        if let Some(last) = self.last {
            let since = last.elapsed();
            if since < self.pace {
                std::thread::sleep(self.pace - since);
            }
        }
        self.last = Some(std::time::Instant::now());
    }
}

impl OneNameBroker for KisOneNameBroker {
    fn order_capable(&self) -> bool {
        self.client.submit_mode() == SubmitMode::Submit
    }

    fn balance(&mut self) -> Result<Balance, String> {
        self.wait();
        let client = &mut self.client;
        self.runtime
            .block_on(client.inquire_balance())
            .map_err(|error| error.to_string())
    }

    fn buying_power(&mut self, pdno: &Pdno, won: u64) -> Result<BuyingPower, String> {
        self.wait();
        let client = &mut self.client;
        self.runtime
            .block_on(client.inquire_buying_power(pdno, won))
            .map_err(|error| error.to_string())
    }

    fn price(&mut self, pdno: &Pdno) -> Result<Value, String> {
        self.wait();
        let client = &mut self.client;
        self.runtime
            .block_on(client.inquire_price(pdno))
            .map_err(|error| error.to_string())
    }

    fn book(&mut self, pdno: &Pdno) -> Result<Value, String> {
        self.wait();
        let client = &mut self.client;
        self.runtime
            .block_on(client.inquire_asking_price(pdno))
            .map_err(|error| error.to_string())
    }

    fn daily_orders(&mut self, trade_date: &str) -> Result<DailyCcld, String> {
        self.wait();
        let client = &mut self.client;
        self.runtime
            .block_on(client.inquire_daily_ccld(trade_date, trade_date))
            .map_err(|error| error.to_string())
    }

    fn send_cash(&mut self, order: &CashOrder) -> Result<(OrderOutcome, OrderAnswer), String> {
        self.wait();
        let client = &mut self.client;
        self.runtime
            .block_on(async move {
                KisPaperOrderSender::new(client)?
                    .submit_cash_order_answered(order)
                    .await
            })
            .map_err(|error| error.to_string())
    }

    fn send_cancel(
        &mut self,
        order: &RvseCnclOrder,
    ) -> Result<(OrderOutcome, OrderAnswer), String> {
        self.wait();
        let client = &mut self.client;
        self.runtime
            .block_on(async move {
                KisPaperOrderSender::new(client)?
                    .submit_rvsecncl_answered(order)
                    .await
            })
            .map_err(|error| error.to_string())
    }
}

fn kill_code(read: &KillRead) -> String {
    match read {
        KillRead::Clear => "CLEAR".to_string(),
        KillRead::Engaged => "ENGAGED".to_string(),
        KillRead::Unreadable(why) => format!("UNREADABLE: {why}"),
    }
}

/// The broker's own daily limits beside the rule's (review D-5-BAND
/// condition 3, lead 46: evidence only, nothing decided on it): the
/// inquire-price answer's 기준가 `stck_sdpr`, 상한가 `stck_mxpr` and 하한가
/// `stck_llam`, and `stock_data::order_price::kr_limit_prices` of that 기준가.
/// `result` is `AGREES`, `PRICE_BAND_MISMATCH:<lower>-<upper>/<llam>-<mxpr>`
/// (the rule's, then the broker's), or `UNREADABLE:<field>` when a field is
/// absent, blank or not whole won.
fn price_band_evidence(body: &Value) -> Value {
    let won = |name: &str| {
        body["output"][name]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .and_then(|text| text.parse::<i64>().ok())
    };
    let (sdpr, mxpr, llam) = (won("stck_sdpr"), won("stck_mxpr"), won("stck_llam"));
    let broker = json!({ "stck_sdpr": sdpr, "stck_mxpr": mxpr, "stck_llam": llam });
    let unreadable = [
        ("stck_sdpr", sdpr),
        ("stck_mxpr", mxpr),
        ("stck_llam", llam),
    ]
    .into_iter()
    .find(|(_, value)| value.is_none())
    .map(|(name, _)| name);
    let (Some(sdpr), Some(mxpr), Some(llam)) = (sdpr, mxpr, llam) else {
        let name = unreadable.unwrap_or("stck_sdpr");
        return json!({ "broker": broker, "result": format!("UNREADABLE:{name}") });
    };
    let computed = Fixed::new(sdpr, 0)
        .ok()
        .and_then(|reference| stock_data::order_price::kr_limit_prices(reference).ok());
    let Some((upper, lower)) = computed else {
        return json!({ "broker": broker, "result": "UNREADABLE:stck_sdpr" });
    };
    let result = if (lower.raw(), upper.raw()) == (llam, mxpr) {
        "AGREES".to_string()
    } else {
        format!(
            "PRICE_BAND_MISMATCH:{}-{}/{llam}-{mxpr}",
            lower.raw(),
            upper.raw()
        )
    };
    json!({ "broker": broker, "computed": { "lower": lower.raw(), "upper": upper.raw() },
            "result": result })
}

/// What a person checks when the probe's stop-limit may still rest.
fn stop_left_note(code: &str, odno: Option<&str>) -> String {
    format!(
        "모의 계좌에서 {code} 스톱지정가 매도 주문({})이 미체결로 남았는지 확인하고, 남았으면 취소해 주세요. \
         도구는 다시 보내지 않았습니다.",
        odno.map_or_else(
            || "증권사 답에 주문번호 없음".to_string(),
            |odno| format!("주문번호 {odno}")
        )
    )
}

/// The inquire-price answer's 하한가 `stck_llam`, whole won on the KRX grid.
fn lower_limit(body: &Value) -> Result<u64, String> {
    let won = body["output"]["stck_llam"]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .and_then(|text| text.parse::<u64>().ok())
        .filter(|won| *won > 0)
        .ok_or("the 하한가 stck_llam is absent, blank or not whole won")?;
    let price = Fixed::new(i64::try_from(won).map_err(|_| "price overflow")?, 0)
        .map_err(|error| error.to_string())?;
    match stock_data::tick::is_tick_aligned(MarketId::Kr, price) {
        Ok(true) => Ok(won),
        Ok(false) => Err(format!("the 하한가 {won} is off the KRX tick grid")),
        Err(error) => Err(error.to_string()),
    }
}

/// `won` raised `ticks` steps on the KRX grid, each step its own band's tick.
fn ticks_above(won: u64, ticks: u32) -> Result<u64, String> {
    let mut price = Fixed::new(i64::try_from(won).map_err(|_| "price overflow")?, 0)
        .map_err(|error| error.to_string())?;
    for _ in 0..ticks {
        let tick =
            stock_data::tick::tick_size(MarketId::Kr, price).map_err(|error| error.to_string())?;
        let raw = price
            .raw()
            .checked_add(tick.raw())
            .ok_or("price overflow")?;
        price = Fixed::new(raw, 0).map_err(|error| error.to_string())?;
    }
    u64::try_from(price.raw()).map_err(|_| "price overflow".to_string())
}

fn field(row: &DailyCcldRow, name: &str) -> Option<String> {
    row.fields
        .get(name)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn count(row: &DailyCcldRow, name: &str) -> Option<u64> {
    field(row, name).and_then(|value| parse_count(&value))
}

/// An order number with its leading zeros dropped (the venue's rule:
/// `ODNO` and a row's `odno` may differ in padding).
fn odno_key(odno: &str) -> String {
    let trimmed = odno.trim().trim_start_matches('0');
    if trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// A KRW price as whole won.
fn won_of(price: Fixed) -> Option<u64> {
    let whole = price.normalize_to(0).ok()?;
    u64::try_from(whole.raw()).ok().filter(|won| *won > 0)
}

fn duration_ns(pause: Duration) -> i64 {
    i64::try_from(pause.as_nanos()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests;
