//! `runner_observations.v1` — what the Shadow runner sees on a tick and keeps
//! nowhere durable (desk <-> runner parity 4, lead 97 2026-10-11;
//! `docs/research/2026-10-11-desk-runner-parity.md` A 32·35·40).
//!
//! A tick report carries values the commit does not: the §2 universe gates'
//! exclusions, the management gates' add blocks (disclosure, designation,
//! paper list, capital actions — LIVE-12), escalations, focus notes, drafts
//! the planner left alone, the paper accounts' notes, the KR floors and the
//! session inputs. Until now they were a log line (`SHADOW_RUNNER_TICK`) or
//! nothing. This module keeps them as rows, so the surface can show the
//! runner's "now" beside its decisions.
//!
//! # Contract (lead 97, 2026-10-11)
//!
//! * **Format** — Arrow IPC *streams*, one row per observed item
//!   ([`schema`]): `<state-dir>/runner_observations/<YYYY-MM-DD>_<pid>_<n>.arrows`,
//!   the date the KST calendar date of the batches it holds, one stream per
//!   file (a new process, or a reopen after a failure, starts a new file — a
//!   stream is never appended to by a second writer).
//! * **Date boundary** — every row carries its own market and that market's
//!   session date ([`Observation::session`]); readers filter on it. The file
//!   date only rotates and retains (one runner trades both markets: a file per
//!   market would have to guess the market of an account-only item).
//! * **Truncation** — a crash can leave a partial last message. The reader
//!   ignores it and counts it ([`FileRead::truncated`]); it never fails a file
//!   for it.
//! * **Failure** — nothing here can touch a tick: the recorder runs after the
//!   tick, on its report alone, and swallows every I/O error. It counts them
//!   ([`Health`]); the next batch it writes carries a `RECORDER` row with the
//!   count, and the first failure of a streak (and the recovery) is a
//!   `SHADOW_OBSERVATIONS` log line.
//! * **Retention** — [`RETAIN_TRADING_DAYS`] trading days per market: on a
//!   rotation, files dated before the earlier market's 30th most recent
//!   trading day (one day earlier still, for the US session's KST overlap) are
//!   deleted.
//! * **Volume** — a tick repeats most of what the last one saw. Event items
//!   (an exclusion, a skipped draft, a refusal, a focus change, ...) are written
//!   the first time they appear in a file day ([`ObservationRecorder::select`]);
//!   the two kinds that are the management's *current set* every managing tick
//!   (`ADD_BLOCK`, `ESCALATION`) are written whole when the set changes, and an
//!   emptied set as one `NONE` row — so the newest written set is the set now,
//!   never a cleared block shown as live. The first managing tick after a start
//!   always writes its sets.
//! * **The gate preview** (`GATE_PREVIEW`, desk <-> runner parity 5;
//!   `composition::gate_preview`) — a tick that previewed
//!   (`TickReport::gate_preview`) holds the whole preview, one row per
//!   (account, candidate). Whole, it is a *baseline*: a [`PREVIEW_BASELINE`]
//!   row (its `detail` the row count), then every row at the same instant —
//!   written at the first preview after a start or a failed write, and at the
//!   first of each file day, so a file day stands alone. Between baselines a
//!   preview writes only what changed: a candidate whose verdict is new or
//!   another (its `code` — the gate, the reason, the condition's code, never
//!   the condition's words or the numbers, which carry the instant), a
//!   passing one whose numbers are [`PREVIEW_REFRESH_NS`] old, and a
//!   [`PREVIEW_GONE`] row for one that waits no more. The preview now is the
//!   newest baseline with what was written after it, in order
//!   ([`preview_now`]). A whole set rewritten on every change would repeat
//!   every waiting candidate whenever one quote-sensitive verdict flips.
//! * The runtime database's generation is untouched.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{
    Array, ArrayRef, Date32Array, Date32Builder, Int64Array, Int64Builder, StringArray,
    StringBuilder, UInt64Array, UInt64Builder,
};
use arrow::datatypes::{DataType, Field, Schema, SchemaRef};
use arrow::ipc::reader::{StreamDecoder, StreamReader};
use arrow::ipc::writer::StreamWriter;
use arrow::record_batch::RecordBatch;
use chrono::{Days, NaiveDate};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_domain::market::MarketId;

use crate::composition::gate_preview::GatePreview;
use crate::composition::runner::{Runner, TickReport};

/// The schema name every file declares (Arrow schema metadata `schema`).
pub const SCHEMA: &str = "runner_observations.v1";
/// The directory under the state directory.
pub const DIR: &str = "runner_observations";
/// Trading days kept per market.
pub const RETAIN_TRADING_DAYS: usize = 30;
/// The file extension.
const EXT: &str = "arrows";

/// The kinds that are the management's current set each managing tick (module doc,
/// "Volume").
pub const SET_KINDS: [&str; 2] = ["ADD_BLOCK", "ESCALATION"];
/// The OPS-15 stage a tick marks when it ran management (`runner.rs`
/// `stage_mark`, [`TickReport::stage_ns`]): the set kinds are computed then.
const MANAGED_STAGE: &str = "tick.manage";

/// The gate preview's kind (module doc, "The gate preview").
pub const PREVIEW_KIND: &str = "GATE_PREVIEW";
/// The code of the row that heads a baseline: the whole preview follows at
/// its instant.
pub const PREVIEW_BASELINE: &str = "BASELINE";
/// The code of the row of a candidate that left the preview (it waits no
/// more: triggered, ordered, closed).
pub const PREVIEW_GONE: &str = "GONE";
/// A passing candidate's numbers are written again at least this often.
pub const PREVIEW_REFRESH_NS: i64 = 10 * 60 * 1_000_000_000;
/// The verdict code of a passing candidate (`GatePreview::code`).
const PREVIEW_PASS: &str = "PASS";

/// The kinds a row may state (module doc).
pub const KINDS: [&str; 25] = [
    "UNIVERSE_EXCLUDED",
    // Lead 46 2026-10-13: a KR or US discovery the §2 gate admitted — code
    // `TURNOVER_MEAN_N`, detail `TURNOVER_MEAN_N:<n>` (the sessions its traded
    // value was the mean of; under 20 = a new listing).
    "UNIVERSE_ADMITTED",
    // Lead 46 2026-10-13 (HOT proximity A-1 7, `composition/latency.rs`): a candidate
    // judged on an M1 more than a bar and a minute old — code = the lag bucket, detail = the
    // lag, the bar and where its minute waits (`lane_cause`).
    "JUDGE_LAG",
    // An entry committed this tick, its three instants (`latency.rs` `EntryLatency`).
    "ENTRY_LATENCY",
    "ADD_BLOCK",
    "ESCALATION",
    "FOCUS",
    "SKIPPED_DRAFT",
    "ACCOUNT_NOTE",
    "ACCOUNT_NOT_READY",
    "UNOWNED_INTENT",
    "CANDIDATE_CLOSED",
    "WEAKENED",
    "KR_LIQUIDITY_FLOOR",
    "KR_X1_FLOOR",
    "SESSION_INPUTS",
    "PRODUCER_REFUSAL",
    "RECORDER",
    PREVIEW_KIND,
    // Lead 46, 2026-10-12: a lane the discovery skipped because its
    // `STRUCTURE.SETUPS` fact is below HEALTHY (`runner.rs`
    // `SetupsNotHealthy`): code = the fact's quality, detail = the judged day
    // and the window's worst bar.
    "SETUPS_NOT_HEALTHY",
    // SB-40 (c): a lane fault common truth applied — code = the fault kind,
    // subject = the route, detail = how many and the first reason.
    "LANE_FAULT",
    // STR-32 WP3 (a): a V2 scenario attached — code = the playbook, subject =
    // the candidate, detail = the factory's decisions (X source, stale, reach,
    // legs, momentum ATR).
    "SCENARIO_V2",
    // 5a's §16 capture measurement (lead 46 2026-10-13, SB-59): a name the ranking lists
    // named outside the runner's universe — code = `ranks::outside_cause`'s
    // (`NOT_IN_DEPLOYED_UNIVERSE:<as of>`, `BENCHMARK`, `OTHER_MARKET:<m>`, …), detail = what
    // was read; the first time per name, code and file day.
    "RANK_OUTSIDE_UNIVERSE",
    // Lead 46 2026-10-13: what the discovery planner could not use — code =
    // the fault (`MOM_NO_M1_LANE`, `MOM_M1_NOT_FROM_OPEN`, `SETUPS_UNREADABLE`,
    // …), subject = the scope (an instrument or a strategy), once per session.
    "DISCOVERY_FAULT",
    // FLOW-1018 §1-1 (G2 strategy audit M11): a market's junk-filter day health whenever its census
    // moved — code = the run's state (`OK`, or `JUNK_RUN_NOT_READ` · `JUNK_RUN_STALE` ·
    // `JUNK_RULE_OTHER` when half the verdicts judged no rule), detail = the counts and the
    // unjudged share (`junk_filter::JunkHealth::detail`).
    "JUNK_HEALTH",
];

/// The Arrow schema of `runner_observations.v1`.
pub fn schema() -> SchemaRef {
    let fields = vec![
        Field::new("at_ns", DataType::Int64, false),
        Field::new("tick_seq", DataType::UInt64, true),
        Field::new("market", DataType::Utf8, true),
        Field::new("session", DataType::Date32, true),
        Field::new("kind", DataType::Utf8, false),
        Field::new("account", DataType::Utf8, true),
        Field::new("instrument", DataType::Utf8, true),
        Field::new("subject", DataType::Utf8, true),
        Field::new("code", DataType::Utf8, true),
        Field::new("detail", DataType::Utf8, true),
    ];
    let metadata = HashMap::from([("schema".to_string(), SCHEMA.to_string())]);
    Arc::new(Schema::new_with_metadata(fields, metadata))
}

/// One observed item of one tick.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Observation {
    /// The tick's instant, ns since the Unix epoch.
    pub at_ns: i64,
    /// The committed tick's number, when it committed.
    pub tick_seq: Option<u64>,
    /// `KR` · `US`, when the item has a market.
    pub market: Option<String>,
    /// That market's session date: the item's own when it names one, else the
    /// market's trading day at `at_ns` (its local date when closed).
    pub session: Option<NaiveDate>,
    /// One of [`KINDS`].
    pub kind: String,
    /// The account, for account items.
    pub account: Option<String>,
    /// The instrument, when the item names one.
    pub instrument: Option<String>,
    /// What else the item is about: a strategy, a candidate, a position, an
    /// intent.
    pub subject: Option<String>,
    /// The item's reason code(s) as the runner states them.
    pub code: Option<String>,
    /// The rest, verbatim (a sentence, or the item's JSON).
    pub detail: Option<String>,
}

/// Where an item belongs: its market and that market's session date. The
/// runner answers both ([`Runner::instrument_market`], its bar store's
/// calendars); tests answer them by hand.
pub trait Places {
    /// The market `instrument` trades on, when known.
    fn market_of(&self, instrument: &str) -> Option<MarketId>;
    /// `market`'s session date at `at_ns`.
    fn session_of(&self, market: MarketId, at_ns: i64) -> NaiveDate;
    /// A lot's instrument and market, by its position id.
    fn lot_of(&self, position_id: &str) -> Option<(String, MarketId)>;
}

impl Places for Runner {
    fn market_of(&self, instrument: &str) -> Option<MarketId> {
        self.instrument_market(instrument)
    }

    fn session_of(&self, market: MarketId, at_ns: i64) -> NaiveDate {
        self.bars()
            .calendar(market)
            .and_then(|calendar| calendar.trading_day(at_ns).ok().flatten())
            .map_or_else(|| local_date(market, at_ns), |day| day.date)
    }

    fn lot_of(&self, position_id: &str) -> Option<(String, MarketId)> {
        self.manage()
            .lot(position_id)
            .map(|lot| (lot.instrument().to_string(), lot.market()))
    }
}

/// `market`'s civil date at `at_ns`.
pub fn local_date(market: MarketId, at_ns: i64) -> NaiveDate {
    local_datetime(at_ns, market_tz(market)).date_naive()
}

/// The KST civil date at `at_ns` — the file date.
pub fn kst_date(at_ns: i64) -> NaiveDate {
    local_date(MarketId::Kr, at_ns)
}

/// The leading codes of a runner reason (`CODE: detail` parts joined by `; `,
/// `runner.rs` `add_block`), joined by `;` — `None` when no part starts with
/// one.
fn reason_codes(reason: &str) -> Option<String> {
    let codes: Vec<&str> = reason
        .split("; ")
        .filter_map(|part| part.split_once(':').map(|(code, _)| code.trim()))
        .filter(|code| {
            !code.is_empty()
                && code
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        })
        .collect();
    (!codes.is_empty()).then(|| codes.join(";"))
}

/// The rows of one tick report (pure: the report and where its items belong).
pub fn rows_of(report: &TickReport, places: &dyn Places) -> Vec<Observation> {
    let at_ns = report.now.unix_ns;
    let row = |kind: &str| Observation {
        at_ns,
        tick_seq: report.tick_seq,
        market: None,
        session: None,
        kind: kind.to_string(),
        account: None,
        instrument: None,
        subject: None,
        code: None,
        detail: None,
    };
    let placed = |mut obs: Observation, market: Option<MarketId>, session: Option<NaiveDate>| {
        obs.market = market.map(|m| m.code().to_string());
        obs.session = session.or_else(|| market.map(|m| places.session_of(m, at_ns)));
        obs
    };
    let mut out = Vec::new();
    for item in &report.universe_admitted {
        let mut obs = row("UNIVERSE_ADMITTED");
        obs.instrument = Some(item.instrument.clone());
        obs.subject = Some(item.strategy.clone());
        obs.code = Some(item.code.to_string());
        obs.detail = Some(item.detail.clone());
        out.push(placed(
            obs,
            places.market_of(&item.instrument),
            Some(item.session),
        ));
    }
    for item in &report.judge_lags {
        let mut obs = row("JUDGE_LAG");
        obs.instrument = Some(item.instrument.clone());
        obs.subject = Some(item.strategy.clone());
        obs.code = Some(
            match item.lag_ms {
                ..=180_000 => "LAG_UNDER_3M",
                180_001..=900_000 => "LAG_3M_15M",
                _ => "LAG_OVER_15M",
            }
            .to_owned(),
        );
        obs.detail = Some(format!(
            "candidate={} lag_ms={} last_bar_end_ns={} lane_cause {}",
            item.candidate,
            item.lag_ms,
            item.last_bar_end_ns
                .map_or_else(|| "NO_M1_TODAY".to_owned(), |end| end.to_string()),
            item.cause
        ));
        out.push(placed(obs, places.market_of(&item.instrument), None));
    }
    for item in &report.entry_latencies {
        let mut obs = row("ENTRY_LATENCY");
        obs.instrument = Some(item.instrument.clone());
        obs.subject = Some(item.candidate.clone());
        obs.code = Some(item.fact_tf.unwrap_or("NO_INTRADAY_BAR").to_owned());
        obs.detail = Some(item.detail());
        out.push(placed(obs, places.market_of(&item.instrument), None));
    }
    for item in &report.universe_excluded {
        let mut obs = row("UNIVERSE_EXCLUDED");
        obs.instrument = Some(item.instrument.clone());
        obs.subject = Some(item.strategy.clone());
        obs.code = Some(item.code.to_string());
        obs.detail = Some(item.detail.clone());
        out.push(placed(
            obs,
            places.market_of(&item.instrument),
            Some(item.session),
        ));
    }
    // FLOW-1018 §1-1 (G2 strategy audit M11): a market's junk-filter day health whenever its
    // census moved — `code` the run's state (`OK`, or the leading cause when half the verdicts
    // judged no rule: the desk's warning), `detail` the counts and the unjudged share.
    for item in &report.junk_health {
        let mut obs = row("JUNK_HEALTH");
        obs.code = Some(item.state.to_owned());
        obs.detail = Some(item.detail());
        out.push(placed(obs, Some(item.market), Some(item.session)));
    }
    for reading in &report.ranks {
        for item in &reading.outside_universe {
            let mut obs = row("RANK_OUTSIDE_UNIVERSE");
            obs.instrument = Some(item.instrument.clone());
            obs.code = Some(item.code.clone());
            obs.detail = Some(item.detail.clone());
            out.push(placed(obs, Some(reading.market), None));
        }
    }
    for item in &report.setups_not_healthy {
        let mut obs = row("SETUPS_NOT_HEALTHY");
        obs.instrument = Some(item.instrument.clone());
        obs.code = Some(item.quality.code().to_string());
        obs.detail = Some(item.detail.clone());
        out.push(placed(obs, Some(item.market), Some(item.session)));
    }
    for note in &report.scenario_notes {
        let mut obs = row("SCENARIO_V2");
        obs.instrument = Some(note.instrument.clone());
        obs.subject = Some(note.candidate.as_str().to_owned());
        obs.code = Some(note.code.to_string());
        obs.detail = Some(note.detail.clone());
        out.push(placed(obs, Some(note.market), None));
    }
    for fault in &report.discovery_faults {
        let mut obs = row("DISCOVERY_FAULT");
        obs.instrument = Some(fault.scope.clone());
        obs.subject = Some(fault.scope.clone());
        obs.code = Some(fault.code.to_string());
        obs.detail = Some(fault.detail.clone());
        out.push(placed(obs, places.market_of(&fault.scope), None));
    }
    for note in &report.lane_faults {
        let mut obs = row("LANE_FAULT");
        obs.instrument = Some(note.instrument.clone());
        obs.subject = Some(note.route.clone());
        obs.code = Some(note.kind.to_string());
        obs.detail = Some(format!("{} x{}: {}", note.route, note.count, note.reason));
        out.push(placed(obs, places.market_of(&note.instrument), None));
    }
    for (account, blocks) in &report.add_blocks {
        for (instrument, why) in blocks {
            let mut obs = row("ADD_BLOCK");
            obs.account = Some(account.clone());
            obs.instrument = Some(instrument.clone());
            obs.code = reason_codes(why);
            obs.detail = Some(why.clone());
            out.push(placed(obs, places.market_of(instrument), None));
        }
    }
    for item in &report.escalations {
        let mut obs = row("ESCALATION");
        obs.subject = Some(item.position_id.clone());
        obs.code = Some(format!("{};{}", item.cause.code(), item.reason.code()));
        obs.detail = Some(item.detail.clone());
        let lot = places.lot_of(&item.position_id);
        obs.instrument = lot.as_ref().map(|(instrument, _)| instrument.clone());
        out.push(placed(obs, lot.map(|(_, market)| market), None));
    }
    for item in &report.focus {
        let mut obs = row("FOCUS");
        obs.subject = Some(item.position_id.clone());
        obs.code = Some(format!("{};{}", item.event.code(), item.kind.code()));
        obs.detail = Some(to_json(&serde_json::json!({
            "level": item.level, "price": item.price, "at_ns": item.at_ns,
        })));
        let lot = places.lot_of(&item.position_id);
        obs.instrument = lot.as_ref().map(|(instrument, _)| instrument.clone());
        out.push(placed(obs, lot.map(|(_, market)| market), None));
    }
    for item in &report.skipped {
        let mut obs = row("SKIPPED_DRAFT");
        let instrument = item.candidate.instrument_id().to_string();
        obs.subject = Some(item.candidate.as_str().to_string());
        obs.code = Some(item.code.to_string());
        obs.detail = Some(item.detail.clone());
        obs.instrument = Some(instrument.clone());
        out.push(placed(obs, places.market_of(&instrument), None));
    }
    for item in &report.account_notes {
        let mut obs = row("ACCOUNT_NOTE");
        obs.account = Some(item.account_id.clone());
        obs.subject = Some(item.candidate_id.clone());
        obs.code = Some(item.code.to_string());
        obs.detail = Some(item.detail.clone());
        out.push(obs);
    }
    for item in &report.broker_notes {
        let mut obs = row("BROKER_NOTE");
        obs.account = Some(item.account_id.clone());
        obs.code = Some(item.code.to_string());
        obs.detail = Some(item.detail.clone());
        out.push(obs);
    }
    for (account, why) in &report.account_not_ready {
        let mut obs = row("ACCOUNT_NOT_READY");
        obs.account = Some(account.clone());
        obs.code = reason_codes(why);
        obs.detail = Some(why.clone());
        out.push(obs);
    }
    for intent in &report.unowned {
        let mut obs = row("UNOWNED_INTENT");
        obs.subject = Some(intent.clone());
        out.push(obs);
    }
    for item in &report.candidates_closed {
        let mut obs = row("CANDIDATE_CLOSED");
        let instrument = item.candidate_id.instrument_id().to_string();
        obs.subject = Some(item.candidate_id.as_str().to_string());
        obs.code = Some(item.why.code().to_string());
        obs.detail = (!item.evidence_refs.is_empty()).then(|| item.evidence_refs.join(" "));
        obs.instrument = Some(instrument.clone());
        out.push(placed(obs, places.market_of(&instrument), None));
    }
    for candidate in &report.weakened {
        let mut obs = row("WEAKENED");
        let instrument = candidate.instrument_id().to_string();
        obs.subject = Some(candidate.as_str().to_string());
        obs.instrument = Some(instrument.clone());
        out.push(placed(obs, places.market_of(&instrument), None));
    }
    for item in &report.liquidity_floors {
        let mut obs = row("KR_LIQUIDITY_FLOOR");
        obs.code = Some(item.rule.to_string());
        obs.detail = Some(to_json(item));
        out.push(placed(obs, Some(MarketId::Kr), Some(item.latest)));
    }
    for item in &report.x1_floors {
        let mut obs = row("KR_X1_FLOOR");
        obs.detail = Some(to_json(item));
        out.push(placed(obs, Some(MarketId::Kr), Some(item.latest)));
    }
    for item in &report.session_inputs {
        let mut obs = row("SESSION_INPUTS");
        obs.instrument = Some(item.instrument.clone());
        obs.detail = Some(to_json(item));
        out.push(placed(obs, Some(item.market), Some(item.session)));
    }
    for refusal in &report.refusals {
        let mut obs = row("PRODUCER_REFUSAL");
        obs.code = refusal.split(": ").nth(1).map(str::to_string);
        obs.detail = Some(refusal.clone());
        out.push(obs);
    }
    for preview in report.gate_preview.iter().flatten() {
        out.push(preview_row(
            preview,
            at_ns,
            report.tick_seq,
            places.session_of(preview.market, at_ns),
        ));
    }
    out
}

/// A gate preview's row (module doc, "The gate preview"): the candidate as
/// `subject`, its verdict as `code`, the verdict's words and numbers as
/// `detail` (`GatePreview::detail`).
pub fn preview_row(
    preview: &GatePreview,
    at_ns: i64,
    tick_seq: Option<u64>,
    session: NaiveDate,
) -> Observation {
    Observation {
        at_ns,
        tick_seq,
        market: Some(preview.market.code().to_string()),
        session: Some(session),
        kind: PREVIEW_KIND.to_string(),
        account: Some(preview.account_id.clone()),
        instrument: Some(preview.instrument.clone()),
        subject: Some(preview.candidate_id.as_str().to_string()),
        code: Some(preview.code()),
        detail: Some(preview.detail().to_string()),
    }
}

/// A row's content without its instant (what makes two ticks' rows the same item).
fn content(row: &Observation) -> Observation {
    Observation {
        at_ns: 0,
        tick_seq: None,
        ..row.clone()
    }
}

/// An item as `detail` — its JSON text, or why there is none.
fn to_json<T: serde::Serialize + ?Sized>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|e| format!("(not JSON: {e})"))
}

/// `rows` as one record batch of [`schema`].
pub fn batch_of(rows: &[Observation]) -> arrow::error::Result<RecordBatch> {
    let mut at_ns = Int64Builder::with_capacity(rows.len());
    let mut tick_seq = UInt64Builder::with_capacity(rows.len());
    let mut market = StringBuilder::new();
    let mut session = Date32Builder::with_capacity(rows.len());
    let mut kind = StringBuilder::new();
    let mut account = StringBuilder::new();
    let mut instrument = StringBuilder::new();
    let mut subject = StringBuilder::new();
    let mut code = StringBuilder::new();
    let mut detail = StringBuilder::new();
    for row in rows {
        at_ns.append_value(row.at_ns);
        tick_seq.append_option(row.tick_seq);
        market.append_option(row.market.as_deref());
        session.append_option(row.session.map(date32));
        kind.append_value(&row.kind);
        account.append_option(row.account.as_deref());
        instrument.append_option(row.instrument.as_deref());
        subject.append_option(row.subject.as_deref());
        code.append_option(row.code.as_deref());
        detail.append_option(row.detail.as_deref());
    }
    let columns: Vec<ArrayRef> = vec![
        Arc::new(at_ns.finish()),
        Arc::new(tick_seq.finish()),
        Arc::new(market.finish()),
        Arc::new(session.finish()),
        Arc::new(kind.finish()),
        Arc::new(account.finish()),
        Arc::new(instrument.finish()),
        Arc::new(subject.finish()),
        Arc::new(code.finish()),
        Arc::new(detail.finish()),
    ];
    RecordBatch::try_new(schema(), columns)
}

/// Arrow `Date32` = days since 1970-01-01 (`NaiveDate::from_num_days_from_ce` counts from 0001-01-01).
const UNIX_EPOCH_CE_DAYS: i32 = 719_163;

fn date32(date: NaiveDate) -> i32 {
    chrono::Datelike::num_days_from_ce(&date) - UNIX_EPOCH_CE_DAYS
}

fn from_date32(days: i32) -> Option<NaiveDate> {
    NaiveDate::from_num_days_from_ce_opt(days.checked_add(UNIX_EPOCH_CE_DAYS)?)
}

// ── the writer ──────────────────────────────────────────────────────────────

/// What the recorder has done since it started.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Health {
    /// Batches written.
    pub batches: u64,
    /// Rows written (its own `RECORDER` rows included).
    pub rows: u64,
    /// Writes that failed (the rows of those ticks are lost).
    pub failures: u64,
    /// Rows lost with them.
    pub lost_rows: u64,
    /// The last failure, verbatim.
    pub last_error: Option<String>,
    /// Old files the retention removed.
    pub removed_files: u64,
    /// Old files the retention could not remove.
    pub remove_failures: u64,
}

/// The file being written.
struct OpenFile {
    date: NaiveDate,
    path: PathBuf,
    writer: StreamWriter<BufWriter<File>>,
}

/// Keeps the runner's tick-only observations ([module doc](self)).
pub struct ObservationRecorder {
    dir: PathBuf,
    pid: u32,
    opened: u32,
    open: Option<OpenFile>,
    health: Health,
    /// The failure count the last written `RECORDER` row carried.
    reported_failures: u64,
    /// A failure streak is running (its first failure was logged).
    failing: bool,
    /// The set kinds' last written sets (absent = nothing written since the start).
    last_sets: HashMap<&'static str, Vec<Observation>>,
    /// Event rows written in the open file day, by their content.
    seen: HashSet<Observation>,
    /// The file day `seen` belongs to.
    seen_day: Option<NaiveDate>,
    /// The gate preview as written since its last baseline, by (account,
    /// candidate); `None` = no baseline since the start or the last failed
    /// write (module doc, "The gate preview").
    preview_written: Option<BTreeMap<(String, String), Written>>,
    /// The file day of the last baseline.
    preview_day: Option<NaiveDate>,
}

/// What the recorder last wrote of one previewed candidate.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Written {
    /// Its verdict code.
    code: Option<String>,
    /// When it was written.
    at_ns: i64,
    /// Where its `GONE` row belongs.
    market: Option<String>,
    session: Option<NaiveDate>,
    instrument: Option<String>,
}

impl ObservationRecorder {
    /// A recorder writing under `<state_dir>/runner_observations`. Nothing is
    /// created before the first row.
    pub fn new(state_dir: &Path) -> ObservationRecorder {
        ObservationRecorder {
            dir: state_dir.join(DIR),
            pid: std::process::id(),
            opened: 0,
            open: None,
            health: Health::default(),
            reported_failures: 0,
            failing: false,
            last_sets: HashMap::new(),
            seen: HashSet::new(),
            seen_day: None,
            preview_written: None,
            preview_day: None,
        }
    }

    /// The rows of a tick worth writing (module doc, "Volume"): event rows not
    /// yet written in the file day, the set kinds' sets when a managing tick
    /// changed them (`managed` = the tick ran management), and what changed of
    /// the gate preview when the tick previewed (`previewed`; module doc, "The
    /// gate preview").
    pub fn select(
        &mut self,
        at_ns: i64,
        rows: Vec<Observation>,
        managed: bool,
        previewed: bool,
    ) -> Vec<Observation> {
        let day = kst_date(at_ns);
        if self.seen_day != Some(day) {
            self.seen.clear();
            self.seen_day = Some(day);
        }
        let mut out = Vec::new();
        let mut sets: HashMap<&'static str, Vec<Observation>> =
            SET_KINDS.iter().map(|kind| (*kind, Vec::new())).collect();
        let mut previews = Vec::new();
        for row in rows {
            if row.kind == PREVIEW_KIND {
                previews.push(row);
            } else if let Some(kind) = SET_KINDS.iter().find(|kind| **kind == row.kind) {
                if let Some(set) = sets.get_mut(kind) {
                    set.push(row);
                }
            } else if self.seen.insert(content(&row)) {
                // Content without the instant: the same item on a later tick is the same item.
                out.push(row);
            }
        }
        if managed {
            for kind in SET_KINDS {
                let mut set = sets.remove(kind).unwrap_or_default();
                let mut now: Vec<Observation> = set.iter().map(content).collect();
                now.sort_by(|a, b| {
                    (&a.account, &a.instrument, &a.subject, &a.code, &a.detail).cmp(&(
                        &b.account,
                        &b.instrument,
                        &b.subject,
                        &b.code,
                        &b.detail,
                    ))
                });
                if self.last_sets.get(kind) != Some(&now) {
                    if set.is_empty() {
                        set.push(Observation {
                            at_ns,
                            tick_seq: None,
                            market: None,
                            session: None,
                            kind: kind.to_string(),
                            account: None,
                            instrument: None,
                            subject: None,
                            code: Some("NONE".to_string()),
                            detail: None,
                        });
                    }
                    out.extend(set);
                    self.last_sets.insert(kind, now);
                }
            }
        }
        if previewed {
            out.extend(self.select_preview(at_ns, previews));
        }
        out
    }

    /// What of this tick's gate preview to write (module doc, "The gate
    /// preview"): the whole of it as a baseline, or what changed since.
    fn select_preview(&mut self, at_ns: i64, rows: Vec<Observation>) -> Vec<Observation> {
        let day = kst_date(at_ns);
        let key = |row: &Observation| {
            (
                row.account.clone().unwrap_or_default(),
                row.subject.clone().unwrap_or_default(),
            )
        };
        let written_of = |row: &Observation| Written {
            code: row.code.clone(),
            at_ns,
            market: row.market.clone(),
            session: row.session,
            instrument: row.instrument.clone(),
        };
        let baseline = self.preview_day != Some(day) || self.preview_written.is_none();
        if baseline {
            self.preview_written =
                Some(rows.iter().map(|row| (key(row), written_of(row))).collect());
            self.preview_day = Some(day);
            let mut out = Vec::with_capacity(rows.len() + 1);
            out.push(Observation {
                at_ns,
                tick_seq: None,
                market: None,
                session: None,
                kind: PREVIEW_KIND.to_string(),
                account: None,
                instrument: None,
                subject: None,
                code: Some(PREVIEW_BASELINE.to_string()),
                detail: Some(serde_json::json!({"rows": rows.len()}).to_string()),
            });
            out.extend(rows);
            return out;
        }
        let written = self.preview_written.get_or_insert_with(BTreeMap::new);
        let mut out = Vec::new();
        let mut present = BTreeSet::new();
        for row in rows {
            let key = key(&row);
            let due = written.get(&key).is_none_or(|held| {
                held.code != row.code
                    || (row.code.as_deref() == Some(PREVIEW_PASS)
                        && (at_ns < held.at_ns || at_ns - held.at_ns >= PREVIEW_REFRESH_NS))
            });
            if due {
                written.insert(key.clone(), written_of(&row));
                out.push(row);
            }
            present.insert(key);
        }
        let gone: Vec<(String, String)> = written
            .keys()
            .filter(|key| !present.contains(*key))
            .cloned()
            .collect();
        for key in gone {
            let Some(held) = written.remove(&key) else {
                continue;
            };
            let (account, subject) = key;
            out.push(Observation {
                at_ns,
                tick_seq: None,
                market: held.market,
                session: held.session,
                kind: PREVIEW_KIND.to_string(),
                account: Some(account),
                instrument: held.instrument,
                subject: Some(subject),
                code: Some(PREVIEW_GONE.to_string()),
                detail: None,
            });
        }
        out
    }

    /// What the recorder has done.
    pub fn health(&self) -> &Health {
        &self.health
    }

    /// Records `report`'s rows (never fails, never touches the tick); a log
    /// line when a failure streak starts or ends.
    pub fn record(&mut self, report: &TickReport, runner: &Runner) -> Option<String> {
        let managed = report
            .stage_ns
            .iter()
            .any(|(stage, _)| *stage == MANAGED_STAGE);
        let previewed = report.gate_preview.is_some();
        let rows = self.select(
            report.now.unix_ns,
            rows_of(report, runner),
            managed,
            previewed,
        );
        self.record_rows(report.now.unix_ns, rows, &|market| {
            runner
                .bars()
                .calendar(market)
                .map(|calendar: &dyn MarketCalendar| {
                    let today = local_date(market, report.now.unix_ns);
                    trading_day_back(
                        &|date| calendar.is_open_day(date),
                        today,
                        RETAIN_TRADING_DAYS,
                    )
                })
        })
    }

    /// Records `rows` observed at `at_ns`. `oldest_kept(market)` = the oldest
    /// session date retention keeps for `market` (`None` = unknown: nothing is
    /// removed for it).
    pub fn record_rows(
        &mut self,
        at_ns: i64,
        mut rows: Vec<Observation>,
        oldest_kept: &dyn Fn(MarketId) -> Option<Option<NaiveDate>>,
    ) -> Option<String> {
        if rows.is_empty() {
            return None;
        }
        if self.health.failures != self.reported_failures {
            rows.push(self.recorder_row(at_ns));
        }
        let count = rows.len() as u64;
        match self.write(at_ns, &rows, oldest_kept) {
            Ok(()) => {
                self.health.batches += 1;
                self.health.rows += count;
                self.reported_failures = self.health.failures;
                let recovered = std::mem::replace(&mut self.failing, false);
                recovered.then(|| self.log_line("RECOVERED"))
            }
            Err(error) => {
                self.open = None;
                // What was selected is lost: the next ticks write their sets and events again,
                // and the next preview a baseline.
                self.last_sets.clear();
                self.seen.clear();
                self.preview_written = None;
                self.health.failures += 1;
                self.health.lost_rows += count;
                self.health.last_error = Some(error);
                let first = !std::mem::replace(&mut self.failing, true);
                first.then(|| self.log_line("WRITE_FAILED"))
            }
        }
    }

    fn recorder_row(&self, at_ns: i64) -> Observation {
        Observation {
            at_ns,
            tick_seq: None,
            market: None,
            session: None,
            kind: "RECORDER".to_string(),
            account: None,
            instrument: None,
            subject: None,
            // The counts since the recorder started; `failing` = the streak still runs.
            code: Some("WRITE_FAILURES".to_string()),
            detail: Some(
                serde_json::json!({
                    "failing": self.failing,
                    "failures": self.health.failures,
                    "lost_rows": self.health.lost_rows,
                    "last_error": self.health.last_error,
                    "removed_files": self.health.removed_files,
                    "remove_failures": self.health.remove_failures,
                })
                .to_string(),
            ),
        }
    }

    fn log_line(&self, state: &str) -> String {
        serde_json::json!({
            "event": "SHADOW_OBSERVATIONS",
            "state": state,
            "failures": self.health.failures,
            "lost_rows": self.health.lost_rows,
            "last_error": self.health.last_error,
            "dir": self.dir,
        })
        .to_string()
    }

    fn write(
        &mut self,
        at_ns: i64,
        rows: &[Observation],
        oldest_kept: &dyn Fn(MarketId) -> Option<Option<NaiveDate>>,
    ) -> Result<(), String> {
        let date = kst_date(at_ns);
        if self.open.as_ref().is_some_and(|open| open.date != date) {
            if let Some(mut open) = self.open.take() {
                // EOS on the finished day; a failure here loses nothing written.
                let _ = open.writer.finish();
            }
            self.retain(oldest_kept);
        }
        if self.open.is_none() {
            fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
            self.opened += 1;
            let path = self
                .dir
                .join(format!("{date}_{}_{}.{EXT}", self.pid, self.opened));
            let file = File::create_new(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let writer = StreamWriter::try_new(BufWriter::new(file), &schema())
                .map_err(|e| format!("{}: {e}", path.display()))?;
            self.open = Some(OpenFile { date, path, writer });
        }
        let batch = batch_of(rows).map_err(|e| format!("batch: {e}"))?;
        let open = self.open.as_mut().ok_or("no open file")?;
        open.writer
            .write(&batch)
            .and_then(|()| open.writer.flush())
            .map_err(|e| format!("{}: {e}", open.path.display()))
    }

    /// Removes the files every market's retention has passed.
    fn retain(&mut self, oldest_kept: &dyn Fn(MarketId) -> Option<Option<NaiveDate>>) {
        let mut cut: Option<NaiveDate> = None;
        for market in [MarketId::Kr, MarketId::Us] {
            match oldest_kept(market) {
                Some(Some(date)) => cut = Some(cut.map_or(date, |held| held.min(date))),
                // A market whose calendar cannot say: nothing is removed.
                Some(None) | None => return,
            }
        }
        // One more day: a US session's rows are in the KST file of the next day.
        let Some(cut) = cut.and_then(|date| date.checked_sub_days(Days::new(1))) else {
            return;
        };
        for (date, path) in list_files(&self.dir) {
            if date < cut {
                match fs::remove_file(&path) {
                    Ok(()) => self.health.removed_files += 1,
                    Err(_) => self.health.remove_failures += 1,
                }
            }
        }
    }
}

impl Drop for ObservationRecorder {
    fn drop(&mut self) {
        if let Some(mut open) = self.open.take() {
            let _ = open.writer.finish();
        }
    }
}

/// The `n`-th most recent open day on or before `today` (`today` counts when
/// open); `None` when the calendar cannot say within a year.
pub fn trading_day_back(
    is_open: &dyn Fn(NaiveDate) -> Option<bool>,
    today: NaiveDate,
    n: usize,
) -> Option<NaiveDate> {
    let mut found = 0;
    let mut day = today;
    for _ in 0..400 {
        if is_open(day)? {
            found += 1;
            if found == n {
                return Some(day);
            }
        }
        day = day.pred_opt()?;
    }
    None
}

// ── the reader ──────────────────────────────────────────────────────────────

/// The files under `dir`, `(file date, path)`, oldest first.
pub fn list_files(dir: &Path) -> Vec<(NaiveDate, PathBuf)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(NaiveDate, PathBuf)> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == EXT))
        .filter_map(|path| {
            let stem = path.file_stem()?.to_str()?;
            let date = NaiveDate::parse_from_str(stem.split('_').next()?, "%Y-%m-%d").ok()?;
            Some((date, path))
        })
        .collect();
    files.sort();
    files
}

/// What one file held.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileRead {
    /// Its rows, in written order.
    pub rows: Vec<Observation>,
    /// Messages it ended in that could not be read (a crash's partial last
    /// message): ignored, counted.
    pub truncated: usize,
    /// Why it could not be read at all (no stream header, another schema).
    pub unreadable: Option<String>,
}

/// Reads one file: every complete batch; a partial tail is counted, not fatal.
pub fn read_file(path: &Path) -> FileRead {
    let mut out = FileRead::default();
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) => {
            out.unreadable = Some(e.to_string());
            return out;
        }
    };
    let empty = file.metadata().is_ok_and(|meta| meta.len() == 0);
    let reader = match StreamReader::try_new(BufReader::new(file), None) {
        Ok(reader) => reader,
        Err(e) => {
            // A file a process created and died in before its header was out.
            if empty {
                out.truncated += 1;
            } else {
                out.unreadable = Some(e.to_string());
            }
            return out;
        }
    };
    if reader.schema().metadata().get("schema").map(String::as_str) != Some(SCHEMA) {
        out.unreadable = Some(format!("not {SCHEMA}"));
        return out;
    }
    for batch in reader {
        match batch {
            Ok(batch) => match rows_from(&batch) {
                Ok(rows) => out.rows.extend(rows),
                Err(e) => {
                    out.unreadable = Some(e);
                    return out;
                }
            },
            Err(_) => {
                out.truncated += 1;
                break;
            }
        }
    }
    out
}

/// A file read as it grows: each [`Tail::read_more`] decodes only the bytes written since the
/// last call (a partial message is held until its rest arrives). The alert feed re-read the whole
/// day's file — 33.5 MB on 2026-10-22, ~13 s — every time it grew, about once a minute.
pub struct Tail {
    decoder: StreamDecoder,
    /// Bytes of the file consumed so far.
    offset: u64,
    /// Why the file cannot be read (no stream header, another schema, a corrupt message): set
    /// once, the file is not read further.
    unreadable: Option<String>,
}

impl Default for Tail {
    fn default() -> Self {
        Tail::new()
    }
}

impl Tail {
    /// Nothing read yet.
    pub fn new() -> Tail {
        Tail {
            decoder: StreamDecoder::new(),
            offset: 0,
            unreadable: None,
        }
    }

    /// Bytes consumed so far.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Why the file cannot be read, once it cannot.
    pub fn unreadable(&self) -> Option<&str> {
        self.unreadable.as_deref()
    }

    /// The rows of every message completed since the last call, in written order. A file
    /// shorter than what was consumed (rewritten) is the caller's to restart with a new tail.
    pub fn read_more(&mut self, path: &Path) -> Vec<Observation> {
        use std::io::{Read, Seek, SeekFrom};
        let mut rows = Vec::new();
        if self.unreadable.is_some() {
            return rows;
        }
        let mut bytes = Vec::new();
        let read = File::open(path).and_then(|mut file| {
            file.seek(SeekFrom::Start(self.offset))?;
            file.read_to_end(&mut bytes)
        });
        if let Err(e) = read {
            self.unreadable = Some(e.to_string());
            return rows;
        }
        self.offset += bytes.len() as u64;
        let mut buffer = arrow::buffer::Buffer::from_vec(bytes);
        while !buffer.is_empty() {
            match self.decoder.decode(&mut buffer) {
                Ok(Some(batch)) => match rows_from(&batch) {
                    Ok(more) => rows.extend(more),
                    Err(e) => {
                        self.unreadable = Some(e);
                        return rows;
                    }
                },
                Ok(None) => {}
                Err(e) => {
                    self.unreadable = Some(e.to_string());
                    return rows;
                }
            }
            if let Some(schema) = self.decoder.schema()
                && schema.metadata().get("schema").map(String::as_str) != Some(SCHEMA)
            {
                self.unreadable = Some(format!("not {SCHEMA}"));
                return Vec::new();
            }
        }
        rows
    }
}

/// The gate preview now (module doc, "The gate preview").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewNow<'a> {
    /// The newest baseline's instant.
    pub baseline_at_ns: i64,
    /// The instant of the newest preview row written after it (the baseline's
    /// when none was).
    pub written_at_ns: i64,
    /// One row per (account, candidate), in (account, candidate) order: each
    /// candidate's newest verdict as written.
    pub rows: Vec<&'a Observation>,
}

/// The gate preview now from `rows` in written order: the newest baseline in
/// them, with every preview row written after it — a `GONE` row removing its
/// candidate. `None` when no baseline is among them: unknown, never "nothing
/// waits".
pub fn preview_now(rows: &[Observation]) -> Option<PreviewNow<'_>> {
    let start = rows.iter().rposition(|row| {
        row.kind == PREVIEW_KIND && row.code.as_deref() == Some(PREVIEW_BASELINE)
    })?;
    let baseline_at_ns = rows[start].at_ns;
    let mut written_at_ns = baseline_at_ns;
    let mut now: BTreeMap<(Option<&str>, Option<&str>), &Observation> = BTreeMap::new();
    for row in rows[start + 1..]
        .iter()
        .filter(|row| row.kind == PREVIEW_KIND)
    {
        written_at_ns = written_at_ns.max(row.at_ns);
        let key = (row.account.as_deref(), row.subject.as_deref());
        if row.code.as_deref() == Some(PREVIEW_GONE) {
            now.remove(&key);
        } else {
            now.insert(key, row);
        }
    }
    Some(PreviewNow {
        baseline_at_ns,
        written_at_ns,
        rows: now.into_values().collect(),
    })
}

/// The rows of one batch of [`schema`].
fn rows_from(batch: &RecordBatch) -> Result<Vec<Observation>, String> {
    fn column<'a, T: 'static>(batch: &'a RecordBatch, name: &str) -> Result<&'a T, String> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<T>())
            .ok_or_else(|| format!("column {name} missing or of another type"))
    }
    let at_ns = column::<Int64Array>(batch, "at_ns")?;
    let tick_seq = column::<UInt64Array>(batch, "tick_seq")?;
    let market = column::<StringArray>(batch, "market")?;
    let session = column::<Date32Array>(batch, "session")?;
    let kind = column::<StringArray>(batch, "kind")?;
    let account = column::<StringArray>(batch, "account")?;
    let instrument = column::<StringArray>(batch, "instrument")?;
    let subject = column::<StringArray>(batch, "subject")?;
    let code = column::<StringArray>(batch, "code")?;
    let detail = column::<StringArray>(batch, "detail")?;
    let text =
        |array: &StringArray, i: usize| (!array.is_null(i)).then(|| array.value(i).to_string());
    Ok((0..batch.num_rows())
        .map(|i| Observation {
            at_ns: at_ns.value(i),
            tick_seq: (!tick_seq.is_null(i)).then(|| tick_seq.value(i)),
            market: text(market, i),
            session: (!session.is_null(i))
                .then(|| session.value(i))
                .and_then(from_date32),
            kind: kind.value(i).to_string(),
            account: text(account, i),
            instrument: text(instrument, i),
            subject: text(subject, i),
            code: text(code, i),
            detail: text(detail, i),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000_000_000;
    /// 2026-10-12 09:30 KST.
    const MON: i64 = 1_791_765_000_000_000_000;

    fn row(at_ns: i64, kind: &str, instrument: &str) -> Observation {
        Observation {
            at_ns,
            tick_seq: Some(7),
            market: Some("KR".to_string()),
            session: Some(kst_date(at_ns)),
            kind: kind.to_string(),
            account: None,
            instrument: Some(instrument.to_string()),
            subject: Some("S04".to_string()),
            code: Some("BELOW_FLOOR".to_string()),
            detail: Some("value below the floor".to_string()),
        }
    }

    fn keep_all(_: MarketId) -> Option<Option<NaiveDate>> {
        Some(None)
    }

    /// A temporary directory, removed on drop (no `tempfile` in this crate).
    struct Temp(PathBuf);

    impl Temp {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn dir() -> Temp {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stock-host-observations-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Temp(path)
    }

    #[test]
    fn a_written_day_reads_back_row_for_row() {
        let tmp = dir();
        let mut recorder = ObservationRecorder::new(tmp.path());
        let rows = vec![
            row(MON, "UNIVERSE_EXCLUDED", "005930"),
            row(MON, "ADD_BLOCK", "000660"),
        ];
        assert_eq!(recorder.record_rows(MON, rows.clone(), &keep_all), None);
        recorder.record_rows(MON + 1, vec![row(MON + 1, "FOCUS", "005930")], &keep_all);
        drop(recorder);
        let files = list_files(&tmp.path().join(DIR));
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].0, kst_date(MON));
        let read = read_file(&files[0].1);
        assert_eq!(read.truncated, 0);
        assert_eq!(read.unreadable, None);
        assert_eq!(read.rows.len(), 3);
        assert_eq!(read.rows[..2], rows[..]);
    }

    #[test]
    fn a_partial_last_message_is_ignored_and_counted() {
        let tmp = dir();
        let mut recorder = ObservationRecorder::new(tmp.path());
        recorder.record_rows(
            MON,
            vec![row(MON, "UNIVERSE_EXCLUDED", "005930")],
            &keep_all,
        );
        recorder.record_rows(
            MON + 1,
            vec![row(MON + 1, "ADD_BLOCK", "000660")],
            &keep_all,
        );
        let path = recorder.open.as_ref().unwrap().path.clone();
        let two = fs::metadata(&path).unwrap().len();
        recorder.record_rows(MON + 2, vec![row(MON + 2, "FOCUS", "005930")], &keep_all);
        let three = fs::metadata(&path).unwrap().len();
        // A crash in the middle of the third batch: no EOS, half its message.
        std::mem::forget(recorder);
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(two + (three - two) / 2).unwrap();
        drop(file);
        let read = read_file(&path);
        assert_eq!(read.rows.len(), 2, "both complete batches survive");
        assert_eq!(read.truncated, 1);
        assert_eq!(read.unreadable, None);
    }

    /// A tail reads only what was written since its last read — the same rows, in order, as
    /// one whole read; a half-written message waits for its rest.
    #[test]
    fn a_tail_reads_only_the_new_messages() {
        let tmp = dir();
        let mut recorder = ObservationRecorder::new(tmp.path());
        recorder.record_rows(
            MON,
            vec![row(MON, "UNIVERSE_EXCLUDED", "005930")],
            &keep_all,
        );
        let path = recorder.open.as_ref().unwrap().path.clone();
        let mut tail = Tail::new();
        let first = tail.read_more(&path);
        assert_eq!(first, vec![row(MON, "UNIVERSE_EXCLUDED", "005930")]);
        assert_eq!(tail.offset(), fs::metadata(&path).unwrap().len());
        assert!(tail.read_more(&path).is_empty(), "nothing new");
        recorder.record_rows(
            MON + 1,
            vec![
                row(MON + 1, "ADD_BLOCK", "000660"),
                row(MON + 1, "FOCUS", "005930"),
            ],
            &keep_all,
        );
        let second = tail.read_more(&path);
        assert_eq!(second.len(), 2);
        assert_eq!(second[0].kind, "ADD_BLOCK");
        // half of the next message: held, then completed
        let before = fs::metadata(&path).unwrap().len();
        recorder.record_rows(MON + 2, vec![row(MON + 2, "FOCUS", "000660")], &keep_all);
        let after = fs::metadata(&path).unwrap().len();
        let whole = fs::read(&path).unwrap();
        let half = before + (after - before) / 2;
        let partial = tmp.path().join("partial.arrows");
        fs::write(&partial, &whole[..usize::try_from(half).unwrap()]).unwrap();
        let mut split = Tail::new();
        assert_eq!(split.read_more(&partial).len(), 3);
        fs::write(&partial, &whole).unwrap();
        assert_eq!(
            split.read_more(&partial),
            vec![row(MON + 2, "FOCUS", "000660")]
        );
        assert_eq!(split.unreadable(), None);
        assert_eq!(
            [first, second, tail.read_more(&path)].concat(),
            read_file(&path).rows
        );
    }

    #[test]
    fn a_file_that_died_before_its_header_is_a_truncation_not_a_failure() {
        let tmp = dir();
        let path = tmp.path().join(format!("2026-10-12_9_1.{EXT}"));
        fs::write(&path, b"").unwrap();
        let read = read_file(&path);
        assert_eq!(
            (read.rows.len(), read.truncated, read.unreadable),
            (0, 1, None)
        );
    }

    #[test]
    fn a_new_day_rotates_and_a_new_process_never_appends_to_a_written_stream() {
        let tmp = dir();
        let mut first = ObservationRecorder::new(tmp.path());
        first.record_rows(MON, vec![row(MON, "FOCUS", "005930")], &keep_all);
        first.record_rows(
            MON + DAY,
            vec![row(MON + DAY, "FOCUS", "005930")],
            &keep_all,
        );
        drop(first);
        let mut second = ObservationRecorder::new(tmp.path());
        second.opened = 0; // the same pid in one test process: the name must still be new
        second.pid += 1;
        second.record_rows(
            MON + DAY + 1,
            vec![row(MON + DAY + 1, "FOCUS", "005930")],
            &keep_all,
        );
        drop(second);
        let files = list_files(&tmp.path().join(DIR));
        assert_eq!(files.len(), 3);
        let rows: usize = files.iter().map(|(_, p)| read_file(p).rows.len()).sum();
        assert_eq!(rows, 3);
    }

    #[test]
    fn a_failed_write_is_counted_lost_and_reported_by_the_next_batch() {
        let tmp = dir();
        // The directory's place is taken by a file: every write fails.
        fs::write(tmp.path().join(DIR), b"not a directory").unwrap();
        let mut recorder = ObservationRecorder::new(tmp.path());
        let line = recorder.record_rows(MON, vec![row(MON, "FOCUS", "005930")], &keep_all);
        assert!(line.is_some_and(|l| l.contains("WRITE_FAILED")));
        assert_eq!(
            recorder.record_rows(MON + 1, vec![row(MON + 1, "FOCUS", "1")], &keep_all),
            None,
            "one line per streak"
        );
        assert_eq!(recorder.health().failures, 2);
        assert_eq!(
            recorder.health().lost_rows,
            3,
            "the second batch carried a RECORDER row too"
        );
        fs::remove_file(tmp.path().join(DIR)).unwrap();
        let line = recorder.record_rows(MON + 2, vec![row(MON + 2, "FOCUS", "005930")], &keep_all);
        assert!(line.is_some_and(|l| l.contains("RECOVERED")));
        drop(recorder);
        let files = list_files(&tmp.path().join(DIR));
        let rows = read_file(&files[0].1).rows;
        let recorder_row = rows.iter().find(|r| r.kind == "RECORDER").unwrap();
        assert!(
            recorder_row
                .detail
                .as_deref()
                .unwrap()
                .contains("\"failures\":2")
        );
    }

    #[test]
    fn retention_keeps_thirty_trading_days_of_the_earlier_market_and_a_day_more() {
        let tmp = dir();
        let base = tmp.path().join(DIR);
        fs::create_dir_all(&base).unwrap();
        for date in ["2026-08-20", "2026-08-27", "2026-08-28", "2026-10-09"] {
            fs::write(base.join(format!("{date}_1_1.{EXT}")), b"").unwrap();
        }
        let mut recorder = ObservationRecorder::new(tmp.path());
        let kr = NaiveDate::from_ymd_opt(2026, 8, 31).unwrap();
        let us = NaiveDate::from_ymd_opt(2026, 8, 28).unwrap();
        let oldest =
            move |market: MarketId| Some(Some(if market == MarketId::Kr { kr } else { us }));
        recorder.record_rows(MON, vec![row(MON, "FOCUS", "005930")], &oldest);
        recorder.record_rows(MON + DAY, vec![row(MON + DAY, "FOCUS", "005930")], &oldest);
        let dates: Vec<String> = list_files(&base)
            .iter()
            .map(|(d, _)| d.to_string())
            .collect();
        // cut = min(08-31, 08-28) - 1 day = 08-27: 08-20 goes, 08-27 stays.
        assert!(!dates.contains(&"2026-08-20".to_string()), "{dates:?}");
        assert!(dates.contains(&"2026-08-27".to_string()), "{dates:?}");
        assert_eq!(recorder.health().removed_files, 1);
    }

    #[test]
    fn an_unknown_calendar_removes_nothing() {
        let tmp = dir();
        let base = tmp.path().join(DIR);
        fs::create_dir_all(&base).unwrap();
        fs::write(base.join(format!("2020-01-02_1_1.{EXT}")), b"").unwrap();
        let mut recorder = ObservationRecorder::new(tmp.path());
        let unknown = |market: MarketId| (market == MarketId::Kr).then(|| Some(kst_date(MON)));
        recorder.record_rows(MON, vec![row(MON, "FOCUS", "1")], &unknown);
        recorder.record_rows(MON + DAY, vec![row(MON + DAY, "FOCUS", "1")], &unknown);
        assert_eq!(recorder.health().removed_files, 0);
    }

    #[test]
    fn trading_days_count_back_over_closed_days() {
        let weekdays = |d: NaiveDate| {
            Some(!matches!(
                d.format("%a").to_string().as_str(),
                "Sat" | "Sun"
            ))
        };
        let mon = NaiveDate::from_ymd_opt(2026, 10, 12).unwrap();
        assert_eq!(trading_day_back(&weekdays, mon, 1), Some(mon));
        assert_eq!(
            trading_day_back(&weekdays, mon, 2),
            NaiveDate::from_ymd_opt(2026, 10, 9)
        );
        assert_eq!(
            trading_day_back(&weekdays, mon, 6),
            NaiveDate::from_ymd_opt(2026, 10, 5)
        );
        assert_eq!(trading_day_back(&|_| None, mon, 1), None);
    }

    fn set_row(at_ns: i64, kind: &str, instrument: &str, why: &str) -> Observation {
        Observation {
            account: Some("SHADOW-KR".to_string()),
            code: Some(why.to_string()),
            detail: Some(format!("{why}: x")),
            subject: None,
            ..row(at_ns, kind, instrument)
        }
    }

    fn codes(rows: &[Observation]) -> Vec<(&str, Option<&str>)> {
        rows.iter()
            .map(|r| (r.kind.as_str(), r.code.as_deref()))
            .collect()
    }

    #[test]
    fn events_are_written_once_a_day_and_sets_when_they_change() {
        let tmp = dir();
        let mut recorder = ObservationRecorder::new(tmp.path());
        let excluded = row(MON, "UNIVERSE_EXCLUDED", "005930");
        let block = set_row(MON, "ADD_BLOCK", "000660", "DISCLOSURE_BLOCK");
        // The first managing tick writes its sets whole, the empty one as NONE.
        let first = recorder.select(MON, vec![excluded, block], true, false);
        assert_eq!(
            codes(&first),
            [
                ("UNIVERSE_EXCLUDED", Some("BELOW_FLOOR")),
                ("ADD_BLOCK", Some("DISCLOSURE_BLOCK")),
                ("ESCALATION", Some("NONE"))
            ]
        );
        // The same items on a later tick: nothing new.
        let again = recorder.select(
            MON + 5,
            vec![
                row(MON + 5, "UNIVERSE_EXCLUDED", "005930"),
                set_row(MON + 5, "ADD_BLOCK", "000660", "DISCLOSURE_BLOCK"),
            ],
            true,
            false,
        );
        assert!(again.is_empty(), "{again:?}");
        // A tick that did not manage says nothing about the sets.
        assert!(
            recorder
                .select(MON + 6, Vec::new(), false, false)
                .is_empty()
        );
        // The block clears: one NONE row; a new file day writes the event again.
        let cleared = recorder.select(MON + 7, Vec::new(), true, false);
        assert_eq!(codes(&cleared), [("ADD_BLOCK", Some("NONE"))]);
        let next_day = recorder.select(
            MON + DAY,
            vec![row(MON + DAY, "UNIVERSE_EXCLUDED", "005930")],
            false,
            false,
        );
        assert_eq!(next_day.len(), 1);
    }

    fn preview(at_ns: i64, candidate: &str, code: &str, words: &str) -> Observation {
        Observation {
            account: Some("SHADOW-KR".to_string()),
            subject: Some(candidate.to_string()),
            code: Some(code.to_string()),
            detail: Some(format!("{{\"condition\":\"{words}\"}}")),
            ..row(at_ns, PREVIEW_KIND, "005930")
        }
    }

    fn written(rows: &[Observation]) -> Vec<(Option<&str>, Option<&str>)> {
        rows.iter()
            .map(|r| (r.subject.as_deref(), r.code.as_deref()))
            .collect()
    }

    #[test]
    fn the_gate_preview_is_written_as_baselines_and_changes() {
        let mut recorder = ObservationRecorder::new(Path::new("unused"));
        let refused = "GATE_3;SAFETY_DENY;TRUTH_MISSING";
        // The first preview: a baseline — its head, then the whole preview.
        let first = recorder.select(
            MON,
            vec![
                preview(MON, "A", refused, "now=1"),
                preview(MON, "B", "PASS", ""),
            ],
            false,
            true,
        );
        assert_eq!(
            written(&first),
            [
                (None, Some(PREVIEW_BASELINE)),
                (Some("A"), Some(refused)),
                (Some("B"), Some("PASS"))
            ]
        );
        assert_eq!(first[0].detail.as_deref(), Some("{\"rows\":2}"));
        // The same verdicts in other words (the instant moved): nothing.
        let same = recorder.select(
            MON + 15,
            vec![
                preview(MON + 15, "A", refused, "now=2"),
                preview(MON + 15, "B", "PASS", ""),
            ],
            false,
            true,
        );
        assert!(same.is_empty(), "{same:?}");
        // A tick that did not preview says nothing about the preview — never a GONE.
        assert!(
            recorder
                .select(MON + 16, Vec::new(), true, false)
                .iter()
                .all(|r| r.kind != PREVIEW_KIND)
        );
        // A verdict changes, a candidate leaves, another arrives.
        let changed = recorder.select(
            MON + 30,
            vec![
                preview(MON + 30, "A", "PASS", ""),
                preview(MON + 30, "C", "NOT_PREVIEWED;NO_WAITING_DECISION", ""),
            ],
            false,
            true,
        );
        assert_eq!(
            written(&changed),
            [
                (Some("A"), Some("PASS")),
                (Some("C"), Some("NOT_PREVIEWED;NO_WAITING_DECISION")),
                (Some("B"), Some(PREVIEW_GONE))
            ]
        );
        // A passing candidate's numbers are written again once they are ten minutes old.
        let later = MON + 30 + PREVIEW_REFRESH_NS;
        let refreshed = recorder.select(
            later,
            vec![
                preview(later, "A", "PASS", ""),
                preview(later, "C", "NOT_PREVIEWED;NO_WAITING_DECISION", ""),
            ],
            false,
            true,
        );
        assert_eq!(written(&refreshed), [(Some("A"), Some("PASS"))]);
        // The next file day starts with a baseline.
        let next = recorder.select(
            MON + DAY,
            vec![preview(MON + DAY, "A", "PASS", "")],
            false,
            true,
        );
        assert_eq!(
            written(&next),
            [(None, Some(PREVIEW_BASELINE)), (Some("A"), Some("PASS"))]
        );

        // The reader: the newest baseline and what came after it.
        let mut rows = first.clone();
        rows.extend(changed.clone());
        rows.extend(refreshed.clone());
        let now = preview_now(&rows).expect("a baseline");
        assert_eq!(now.baseline_at_ns, MON);
        assert_eq!(now.written_at_ns, later);
        assert_eq!(
            written(&now.rows.iter().map(|r| (*r).clone()).collect::<Vec<_>>()),
            [
                (Some("A"), Some("PASS")),
                (Some("C"), Some("NOT_PREVIEWED;NO_WAITING_DECISION"))
            ]
        );
        assert_eq!(now.rows[0].at_ns, later, "the newest row of a candidate");
        rows.extend(next);
        assert_eq!(preview_now(&rows).expect("the next day's").rows.len(), 1);
        assert!(preview_now(&changed).is_none(), "no baseline read: unknown");
    }

    #[test]
    fn a_failed_write_makes_the_next_preview_a_baseline() {
        let tmp = dir();
        fs::write(tmp.path().join(DIR), b"not a directory").unwrap();
        let mut recorder = ObservationRecorder::new(tmp.path());
        let rows = recorder.select(MON, vec![preview(MON, "A", "PASS", "")], false, true);
        assert_eq!(rows.len(), 2, "a baseline");
        assert!(
            recorder.record_rows(MON, rows, &keep_all).is_some(),
            "the write failed"
        );
        let again = recorder.select(
            MON + 15,
            vec![preview(MON + 15, "A", "PASS", "")],
            false,
            true,
        );
        assert_eq!(
            written(&again),
            [(None, Some(PREVIEW_BASELINE)), (Some("A"), Some("PASS"))]
        );
    }

    #[test]
    fn reason_codes_are_the_runners_own_prefixes() {
        assert_eq!(
            reason_codes("DISCLOSURE_BLOCK: x in dart (A11); CORPORATE_ACTION_UNRESOLVED: y")
                .as_deref(),
            Some("DISCLOSURE_BLOCK;CORPORATE_ACTION_UNRESOLVED")
        );
        assert_eq!(reason_codes("no broker cash"), None);
    }

    /// Timing (the 5a slot's measurement ②, lead 97 2026-10-11; not a gate): one tick's selection
    /// and write — a gate preview baseline of 300 candidates beside 50 event rows, then a tick
    /// where 10 verdicts change. Debug build.
    #[test]
    #[ignore = "timing: --ignored --nocapture"]
    fn timing_select_and_write() {
        let tmp = dir();
        let mut recorder = ObservationRecorder::new(tmp.path());
        let rows = |at: i64, flipped: usize| -> Vec<Observation> {
            let mut out: Vec<Observation> = (0..300)
                .map(|k| {
                    let code = if k < flipped {
                        "PASS"
                    } else {
                        "GATE_3;SAFETY_DENY;TRUTH_MISSING"
                    };
                    preview(at, &format!("C{k:03}"), code, "now=1")
                })
                .collect();
            out.extend((0..50).map(|k| row(at, "UNIVERSE_EXCLUDED", &format!("{k:06}"))));
            out
        };
        let later = MON + 15_000_000_000;
        let (first_rows, next_rows) = (rows(MON, 0), rows(later, 10));
        let t = std::time::Instant::now();
        let first = recorder.select(MON, first_rows, false, true);
        let written_first = first.len();
        recorder.record_rows(MON, first, &keep_all);
        let baseline = t.elapsed().as_micros();
        let t = std::time::Instant::now();
        let next = recorder.select(later, next_rows, false, true);
        let written_next = next.len();
        recorder.record_rows(later, next, &keep_all);
        let change = t.elapsed().as_micros();
        println!(
            "TIMING baseline tick {written_first} rows {baseline} us; change tick {written_next} rows {change} us"
        );
    }
}
