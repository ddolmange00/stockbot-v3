//! Owner D5 (2026-10-14, "미장도 똑같은 깊이로"): a held US lot leaves, or freezes, on an SEC
//! 8-K the lake holds — the runner's own composition, seam by seam, each fed by the previous
//! one's real output:
//!
//! 1. the SB-54 `events` rows (`market=US/source=sec_edgar`, `FILING_8K`, the form and items in
//!    `source_event_kind`, keyed by the symbol-master id) as `LakeInputs::sec_filings` reads them
//!    for the lot's instrument — what `runner.rs` `polled_of` hands the US;
//! 2. `disclosure::ExitMemo::freeze_trigger` on that list with the lot's own entry date —
//!    `gates`' §7-1c freeze — and the A11 reading `gates` writes into the add blocks
//!    (`disclosure::entry_gate`);
//! 3. `ManageRuntime::on_disclosure` on a filled US lot, that list the instrument's disclosure
//!    input in its account's sources (`AccountGates::sources`: what the runner's
//!    `disclosure_source` hands it — the SEC fetch receipts, none here, and the polled 8-Ks):
//!    the feature layer's `adverse_disclosure` (exit x1) decides the exit (c4a398cc2).
//!
//! Not a `Runner::tick`: no runner fixture holds a US lot (`tests/runner.rs` and
//! `tests/runner_setups.rs` boot a KR account, KR routes and `us: None` calendars), so the
//! runner's glue — `polled_of` in `manage_step`, the `DISCLOSURE_WARN_FREEZE` add block and
//! `InstrumentGates::warn_freeze` it sets in `gates` — is not exercised here. The freeze's
//! manage side (resting legs withdrawn) is market-independent and pinned in
//! `tests/starter_ladder.rs`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{DateTime, Datelike, NaiveDate};
use serde_json::json;
use sha2::{Digest, Sha256};
use stock_data::calendar::{MarketCalendar, TradingDaySet};
use stock_domain::candidate::CandidateId;
use stock_domain::canonical::{EventRow, events_batch};
use stock_domain::execution::OrderState;
use stock_domain::human::{ActionActor, ActionProvenance, EconomicBook};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::scenario::{
    Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
};
use stock_domain::time::{OrderingKey, Pit4};
use stock_execution::{
    AccountKey, IntentId, LotId, OrderEvent, StrategyId, StrategyIntent, TimeInForce,
};
use stock_features::{DisclosureFeed, DisclosureSource, QuoteObservation, TruthStamp};
use stock_host::composition::disclosure::{self, DisclosureGate, ExitMemo, SEC_SOURCE};
use stock_host::composition::manage::{
    AccountGates, Cause, EntryOpening, ExecutionFact, InstrumentGates, ManageBatch, ManageGates,
    ManageOutput, ManageRuntime, QuoteState, ViState,
};
use stock_host::composition::runner_inputs::{EVENT_ADMISSION_DELAY_NS, LakeInputs, SEC_SOURCE_US};
use stock_host::composition::scan::EntryIntentDraft;
use stock_host::execution::ExecutionPlan;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_position::{FillId, OrderId, PositionPhase, Purpose, Side};
use stock_runtime::event::EventId;
use stock_runtime::tape::{DecisionStep, StepItem, StepKind, TapeLink};
use stock_strategy::disclosure::{LISTING_NOTICE_UNJUDGED, PolledFiling, classify};
use stock_strategy::ir::CompileContext;
use stock_strategy::{VerifiedPackage, compile_and_lower, load_spkg};
use stock_symbol::arrow_io::{self, CommitLedger};
use stock_symbol::{Alias, EventKind, ListingEvent, NewListingEvent, SymbolMaster, Venue};

const NS: i64 = 1_000_000_000;
const DAY: i64 = 86_400 * NS;
const S04: &str = "S04_SWING_BREAKOUT";
const ACCOUNT: &str = "US-ACCT-1";
/// The runner's US instrument = the D1 lake's ticker, which the symbol master resolves under
/// provider `kis` (`runner_inputs.rs` module doc, "Identity").
const TICKER: &str = "AAPL";
/// Cents.
const SCALE: u8 = 2;
/// The lot: 100 shares at $150.00, stop $140.00.
const ENTRY: i64 = 15_000;
const STOP: i64 = 14_000;
const SHARES: i64 = 100;
const ACCOUNT_REVISION: u64 = 7;
const POSITION_REVISION: u64 = 3;
/// The lot's entry (a Monday) and the 8-K's day, New York.
const ENTERED: &str = "2026-09-21";
const FILED: &str = "2026-09-22";

// ── the package ─────────────────────────────────────────────────────────────

/// `include_str!` embeds the checkout's bytes, which may be CRLF.
fn lf(source: &str) -> String {
    source.replace("\r\n", "\n")
}

static PACKAGE: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    let source = lf(include_str!(
        "../../stock-strategy/tests/fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml"
    ));
    let ctx = CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries must build");
    let (_, artifacts) = compile_and_lower(&source, &ctx)
        .unwrap_or_else(|error| panic!("fixture must compile: {} {error}", error.code()));
    load_spkg(&artifacts.spkg_pb, &ctx).expect("the artifact proves its source")
});

// ── numbers and time ────────────────────────────────────────────────────────

fn price(raw: i64) -> Price {
    Price::new(raw, SCALE).expect("price")
}

fn shares(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

/// `day` at `hms` New York (EDT in September), ns.
fn et(day: &str, hms: &str) -> i64 {
    DateTime::parse_from_rfc3339(&format!("{day}T{hms}-04:00"))
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("in range")
}

fn pit(at: i64) -> Pit4 {
    Pit4::new(at, at, at, at).expect("pit4")
}

/// Every weekday of 2026-09 … 2026-12 is a US trading day.
fn us_calendar() -> TradingDaySet {
    let start = date("2026-09-01");
    let end = date("2026-12-31");
    let open = start
        .iter_days()
        .take_while(|day| *day <= end)
        .filter(|day| day.weekday().number_from_monday() <= 5)
        .collect();
    TradingDaySet::new(
        MarketId::Us,
        open,
        Default::default(),
        Default::default(),
        (start, end),
        "us-8k-fixture-v1",
    )
    .expect("calendar")
}

// ── the lake (SB-54 rows, as `stockbot_io.providers.us.sec_events` writes them) ─

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "host-us8k-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("scratch directory");
        Self(path)
    }

    fn canonical(&self) -> PathBuf {
        self.0.join("canonical")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Lists `ticker` in the US symbol master (venue `NYS`, provider `kis`) from `listed_ns`; its
/// master id.
fn list_us(canonical: &Path, ticker: &str, listed_ns: i64) -> String {
    let mut master = SymbolMaster::new();
    let id = master
        .mint(MarketId::Us, "us-8k-fixture", "us-8k-fixture-rev")
        .expect("mint");
    let event = ListingEvent::new(NewListingEvent {
        event_id: format!("us-8k-fixture-{}", id.as_str()),
        revision: 0,
        kind: EventKind::Listed,
        instrument: id.clone(),
        provider_id: "kis".into(),
        alias: Alias::Venue {
            venue: Venue::Nys,
            provider_symbol: ticker.to_owned(),
        },
        valid_from_ns: listed_ns,
        valid_to_ns: None,
        source_id: "symbol-master-fixture".into(),
        source_revision: "us-8k-1".into(),
        occurred_at_ns: listed_ns,
        available_at_ns: listed_ns,
        ingested_at_ns: listed_ns,
        supersedes: None,
    })
    .expect("listing");
    master.append(event.clone()).expect("appended");
    arrow_io::commit(&CommitLedger {
        root: canonical,
        market: MarketId::Us,
        period: "2026",
        events: &[event],
        writer_id: "us-8k-fixture",
        source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
        expected_prev: 0,
    })
    .expect("the US symbol master");
    id.as_str().to_owned()
}

/// Commits `filings` — `(accession, form:items)` — of the master id `instrument` into
/// `events/market=US/source=sec_edgar/period=2026`, each accepted by the SEC at `accepted` and
/// fetched (ingested) at `fetched`, as the SEC events normaliser spells a row.
fn commit_8ks(
    canonical: &Path,
    instrument: &str,
    filings: &[(&str, &str)],
    accepted: i64,
    fetched: i64,
) {
    let ids: Vec<String> = filings
        .iter()
        .map(|(accession, _)| format!("{SEC_SOURCE_US}:{accession}:FILING_8K:0"))
        .collect();
    let payloads: Vec<String> = filings
        .iter()
        .map(|&(accession, title)| {
            let (form, items) = title.split_once(':').unwrap_or((title, ""));
            json!({"accessionNumber": accession, "acceptanceDateTime": accepted,
                   "form": form, "items": items})
            .to_string()
        })
        .collect();
    let digests: Vec<Vec<u8>> = payloads
        .iter()
        .map(|payload| Sha256::digest(payload.as_bytes()).to_vec())
        .collect();
    let rows: Vec<EventRow<'_>> = filings
        .iter()
        .enumerate()
        .map(|(index, &(accession, title))| EventRow {
            event_id: &ids[index],
            instrument_id: Some(instrument),
            source_id: SEC_SOURCE_US,
            source_event_id: accession,
            event_kind: "FILING_8K",
            source_event_kind: Some(title),
            occurred_at_ns: None,
            available_at_ns: Some(accepted),
            available_date: None,
            availability_policy: "EXACT",
            ingested_at_ns: fetched,
            revision: 0,
            supersedes: None,
            payload_json: &payloads[index],
            payload_sha256: &digests[index],
            quality: "HEALTHY",
        })
        .collect();
    commit_partition(&CommitRequest {
        root: canonical,
        dataset: "events",
        partition: &format!("market=US/source={SEC_SOURCE_US}/period=2026"),
        batches: &[events_batch(&rows).expect("the 8-K batch")],
        schema_version: stock_lake::schema::EVENTS_V1,
        key_columns: &["event_id"],
        expected_prev: 0,
        writer_id: "us-8k-fixture",
        source_revisions: &["us-8k-fixture".to_string()],
        heartbeat_rows: None,
    })
    .expect("the 8-K events");
}

/// A canonical lake: [`TICKER`] listed since January, and `filings` of it accepted at
/// `accepted`, fetched at `fetched`.
fn sec_lake(filings: &[(&str, &str)], accepted: i64, fetched: i64) -> Temp {
    let lake = Temp::new();
    let canonical = lake.canonical();
    fs::create_dir_all(&canonical).expect("canonical");
    let id = list_us(&canonical, TICKER, et("2026-01-02", "09:30:00"));
    commit_8ks(&canonical, &id, filings, accepted, fetched);
    lake
}

/// What the runner's US `polled_of` hands over for `instrument` at `at`: the lake read the way
/// its probe reads it (US only), then `LakeInputs::sec_filings`.
fn read_8ks(lake: &Temp, instrument: &str, at: i64) -> Vec<PolledFiling> {
    let mut inputs = LakeInputs::from_lake(Some(lake.canonical()), None);
    inputs
        .refresh(&[MarketId::Us], at)
        .expect("the US lake reads");
    inputs.sec_filings(instrument, at)
}

/// The one filing the lake holds, as `sec_filings` must read it: dated the SEC acceptance's New
/// York day, usable from the later of acceptance and ingest plus the admission delay.
fn polled(accession: &str, title: &str, fetched: i64) -> PolledFiling {
    PolledFiling {
        date: date(FILED),
        filing: accession.to_owned(),
        title: title.to_owned(),
        available_at_ns: fetched + EVENT_ADMISSION_DELAY_NS,
    }
}

// ── the held US lot (`ManageRuntime`, the way `tests/manage.rs` opens one) ───

/// A US lot of the S04 fixture: opened a second after the open on [`ENTERED`] and filled whole
/// at its limit the second after; the gates a runner reads for its account.
struct Held {
    manage: ManageRuntime,
    calendar: TradingDaySet,
    gates: ManageGates,
    seq: u64,
    position_id: String,
    lot_id: String,
}

/// One item on the engine sequence the scan and the planner share.
fn item(seq: &mut u64, kind: StepKind, id: &str, class: u8) -> StepItem {
    *seq += 1;
    let key = OrderingKey {
        engine_delivery_seq: *seq,
        priority_class: class,
        source_seq: 1,
        stable_id: id.to_owned(),
    };
    StepItem::new(kind, id, "a".repeat(64), key, Vec::new()).expect("item")
}

/// One execution fact of the entry buy, with the order's record after it.
fn fact(
    causal: u64,
    intent: &str,
    event: OrderEvent,
    state: OrderState,
    order_id: Option<&OrderId>,
    filled: i64,
    at: i64,
) -> ExecutionFact {
    ExecutionFact {
        causal_seq: causal,
        event_id: format!("ev-{causal}"),
        intent_id: intent.to_owned(),
        account_id: ACCOUNT.to_owned(),
        instrument_id: InstrumentId::new(TICKER).expect("instrument"),
        side: Side::Buy,
        event,
        occurred_at_ns: at,
        order_id: order_id.cloned(),
        state,
        cumulative_filled: shares(filled),
        remaining: shares(SHARES - filled),
        cancelled: shares(0),
    }
}

fn held_us_lot() -> Held {
    let calendar = us_calendar();
    let at = et(ENTERED, "09:30:01");
    let mut seq = 0;
    let candidate =
        CandidateId::new(TICKER, S04, "1.0.0", "US_8K", Horizon::Days, 1).expect("candidate");
    let scenario_id = "SCN-US_8K".to_owned();
    let coordinates = ScenarioCoordinates::new(
        price(ENTRY),
        Some(price(STOP)),
        Some(price(ENTRY + 3 * (ENTRY - STOP))),
        "await".to_owned(),
        at + 30 * DAY,
    )
    .expect("coordinates");
    let scenario = ScenarioEnvelope::new(
        scenario_id.clone(),
        1,
        candidate.clone(),
        Horizon::Days,
        String::new(),
        Vec::new(),
        coordinates,
        vec![Invalidation {
            kind: InvalidationKind::PriceStop,
            spec: "base_low".to_owned(),
        }],
        "1.0.0".to_owned(),
        Vec::new(),
    )
    .expect("scenario");
    let ir = &PACKAGE.compiled.frozen.ir;
    let entry_decision = format!("entry:{candidate}@{at}");
    let pin = PositionPin::new(
        S04.to_owned(),
        PACKAGE.compiled.package_hash.clone(),
        ir.identity.version.clone(),
        scenario_id.clone(),
        1,
        ir.position_policy.version.clone(),
        entry_decision.clone(),
        S04.to_owned(),
    )
    .expect("pin");
    let read = EventId::new(format!("fact:us-m15:{TICKER}:{at}:0:US_8K")).expect("fact id");
    let cand = item(
        &mut seq,
        StepKind::CandidateTransition,
        &format!("{candidate}@{at}"),
        4,
    );
    let scn = item(
        &mut seq,
        StepKind::ScenarioRevision,
        &format!("{scenario_id}@1@{at}"),
        2,
    );
    let entry = item(&mut seq, StepKind::EntryPmIntent, &entry_decision, 2);
    let decision = DecisionStep::new(
        vec![read.clone()],
        vec![cand.clone(), scn.clone(), entry.clone()],
    )
    .expect("decision");
    let cand_link = TapeLink::new(None, vec![read], cand);
    let scn_link = TapeLink::new(Some(cand_link.link_id.clone()), Vec::new(), scn);
    let entry_link = TapeLink::new(Some(scn_link.link_id.clone()), Vec::new(), entry);
    let draft = EntryIntentDraft {
        candidate_id: candidate.clone(),
        scenario,
        pin: pin.clone(),
        decision: decision.clone(),
        links: vec![cand_link, scn_link, entry_link],
        notes: Vec::new(),
    };

    let intent_id = format!("buy:{candidate}@{at}");
    let lot_id = format!("lot:{candidate}@{at}");
    let order_key = item(&mut seq, StepKind::OrderIntent, &intent_id, 1)
        .ordering()
        .clone();
    let intent = StrategyIntent::new(
        IntentId::new(intent_id.clone()).expect("intent id"),
        StrategyId::new(S04).expect("strategy"),
        pin,
        Some(LotId::new(lot_id.clone()).expect("lot id")),
        AccountKey::new(ACCOUNT, MarketId::Us).expect("account"),
        InstrumentId::new(TICKER).expect("instrument"),
        Side::Buy,
        shares(SHARES),
        Some(price(ENTRY)),
        order_key,
    )
    .expect("entry intent")
    .with_provenance(ActionProvenance {
        book: EconomicBook::Shadow,
        actor: ActionActor::Auto,
    });
    let plan = ExecutionPlan {
        intents: vec![intent],
        intent_revision: 1,
        expected_account_revision: ACCOUNT_REVISION,
        expected_position_revision: 0,
        purpose: Purpose::Add,
        tif: TimeInForce::Day,
        reservation_price: price(ENTRY),
        fee_budget: Money::new(0, SCALE).expect("money"),
        decision,
        price_band: None,
        session: Default::default(),
    };
    let mut manage = ManageRuntime::new(std::iter::once(&*PACKAGE)).expect("the package loads");
    manage
        .open_entry(
            &EntryOpening {
                plan: &plan,
                draft: &draft,
                atr: Some(price(300)),
                starter: None,
                playbook: None,
                take_profit: None,
                ticket: None,
                stop: None,
            },
            &calendar,
            &mut seq,
            pit(at),
        )
        .expect("the lot opens");

    let filled_at = et(ENTERED, "09:30:02");
    let order_id = OrderId::new(format!("sim:{intent_id}")).expect("order id");
    let submitted = [
        fact(
            1,
            &intent_id,
            OrderEvent::PreflightPassed,
            OrderState::Preflight,
            None,
            0,
            filled_at,
        ),
        fact(
            2,
            &intent_id,
            OrderEvent::Submitted {
                order_id: order_id.clone(),
            },
            OrderState::Submitted,
            Some(&order_id),
            0,
            filled_at,
        ),
        fact(
            3,
            &intent_id,
            OrderEvent::Ack,
            OrderState::Ack,
            Some(&order_id),
            0,
            filled_at,
        ),
    ];
    manage
        .on_execution(&submitted, &mut seq)
        .expect("the entry is submitted");
    let fill = fact(
        4,
        &intent_id,
        OrderEvent::Fill {
            fill_id: FillId::new(format!("fill-{intent_id}")).expect("fill id"),
            qty: shares(SHARES),
            price: price(ENTRY),
            fee: Money::new(0, SCALE).expect("fee"),
        },
        OrderState::Filled,
        Some(&order_id),
        SHARES,
        filled_at,
    );
    manage
        .on_execution(&[fill], &mut seq)
        .expect("the entry fills");

    let gates = ManageGates {
        accounts: BTreeMap::from([(
            ACCOUNT.to_owned(),
            AccountGates {
                account_revision: ACCOUNT_REVISION,
                money_scale: SCALE,
                sources: stock_features::Sources::default(),
                untradable: std::collections::BTreeSet::new(),
                capital_actions: BTreeMap::new(),
                position_revisions: BTreeMap::from([(lot_id.clone(), POSITION_REVISION)]),
                ledger_qty: BTreeMap::new(),
                sell_ceilings: BTreeMap::new(),
                frozen_ledger_only: BTreeMap::new(),
                corporate_watch: BTreeMap::new(),
                instruments: BTreeMap::from([(
                    TICKER.to_owned(),
                    InstrumentGates {
                        truth_fresh: true,
                        market_event_ns: Some(filled_at),
                        quote: QuoteState::Usable,
                        // What the runner's quote source states for a US instrument.
                        vi: ViState::NotApplicable,
                        ..InstrumentGates::UNKNOWN
                    },
                )]),
                new_risk_block: None,
                order_capable: true,
                extended_orders: true,
                opposite_buy_refused: false,
                live_caps: None,
                add_blocks: BTreeMap::new(),
                junk_blocks: BTreeMap::new(),
                freeze_filings: BTreeMap::new(),
                cash_available: None,
                buy_commission: None,
                capital_base: None,
                per_instrument_cap_ppm: None,
                exposure_by_instrument: BTreeMap::new(),
                unquoted_adds: false,
            },
        )]),
        ..ManageGates::default()
    };
    let held = Held {
        manage,
        calendar,
        gates,
        seq,
        position_id: format!("{ACCOUNT}:{lot_id}"),
        lot_id,
    };
    let lot = held.manage.lot(&held.position_id).expect("the lot");
    assert_eq!(lot.state().phase(), PositionPhase::Open);
    assert_eq!(lot.state().qty().raw(), SHARES, "filled whole");
    held
}

impl Held {
    /// What `manage_step` reads of the lot: its instrument and its entry date.
    fn reading(&self) -> (String, Option<NaiveDate>) {
        let lot = self.manage.lot(&self.position_id).expect("the lot");
        (
            lot.state().instrument_id().as_str().to_owned(),
            lot.memory().entry_date(),
        )
    }

    /// The gates as a runner reads them before a decision at `now`: the market's age, each
    /// lot's durable ledger row, and the A11 add block `gates` writes for the instrument.
    fn refresh(&mut self, now: i64, add_block: Option<String>) {
        let rows: Vec<(String, i64)> = self
            .manage
            .lots()
            .map(|lot| (lot.lot_id().as_str().to_owned(), lot.state().qty().raw()))
            .collect();
        let account = self.gates.accounts.get_mut(ACCOUNT).expect("account gates");
        for gates in account.instruments.values_mut() {
            gates.market_event_ns = Some(now);
        }
        for (lot_id, qty) in rows {
            account.ledger_qty.insert(lot_id, shares(qty));
        }
        if let Some(why) = add_block {
            account.add_blocks.insert(TICKER.to_owned(), why);
        }
    }

    /// `ManageRuntime::on_disclosure` as the runner calls it at `at`: `filings` the instrument's
    /// disclosure input in the account's sources — no SEC fetch receipt, the polled 8-Ks
    /// (`disclosure::disclosure_source`) — the market's sessions the layer's decision day reads
    /// (the runner's `feature_sessions`: the session before the decision's date, and its own),
    /// and the instrument's broker truth, market event and quote as its gates state them (the
    /// gate table's columns: a reduce goes through the reduce class's g11 / g14 / g15r, the
    /// runner's `gate_sources`), then the account's lots judged on them.
    fn disclose(&mut self, filings: &[PolledFiling], at: i64) -> ManageBatch {
        let account = self.gates.accounts.get_mut(ACCOUNT).expect("account gates");
        let (fresh, event, usable) =
            account
                .instruments
                .get(TICKER)
                .map_or((false, None, false), |gates| {
                    (
                        gates.truth_fresh,
                        gates.market_event_ns,
                        gates.quote == QuoteState::Usable,
                    )
                });
        let sources = &mut account.sources;
        sources.set_broker_truth([(
            MarketId::Us,
            TICKER.to_owned(),
            TruthStamp {
                state: if fresh { "MATCHED" } else { "RECOVERING" }.to_owned(),
                observed_ns: at - NS,
                valid_until_ns: at + 60 * NS,
            },
        )]);
        if let Some(event) = event {
            sources.set_market_event(MarketId::Us, TICKER, event);
        }
        if usable {
            sources.set_quote(
                MarketId::Us,
                TICKER,
                QuoteObservation {
                    quality: Quality::Healthy,
                    as_of_ns: at - NS,
                },
            );
        }
        sources.set_sessions(
            MarketId::Us,
            vec![(at - 3 * DAY, at - 3 * DAY + NS), (at - NS, at + NS)],
        );
        sources.set_disclosures(
            MarketId::Us,
            TICKER,
            DisclosureSource {
                feed: DisclosureFeed::SecReceipts(Vec::new()),
                polled: filings.to_vec(),
            },
        );
        let session = self.calendar.session_state(at).ok();
        self.manage
            .on_disclosure(
                ACCOUNT,
                session,
                &self.calendar,
                &self.gates,
                &mut self.seq,
                pit(at),
            )
            .expect("on_disclosure")
    }

    /// The plans of `batch`.
    fn plans(batch: &ManageBatch) -> usize {
        batch
            .outputs
            .iter()
            .filter(|output| matches!(output, ManageOutput::Plan { .. }))
            .count()
    }

    fn phase(&self) -> PositionPhase {
        self.manage
            .lot(&self.position_id)
            .expect("the lot")
            .state()
            .phase()
    }
}

// ── the goldens ─────────────────────────────────────────────────────────────

/// §7-1 ⑤ in the US: an 8-K item 1.03 (bankruptcy) of the held instrument, accepted by the SEC
/// in the session, is read from the lake from its admission on — not a nanosecond before — and
/// the first decision then leaves the whole lot: one protective `MARKET` sell of all 100 shares,
/// `AUTO`, P0, cause `ADVERSE_DISCLOSURE`, its decision naming the filing under
/// `sec_8k_events`. The same 8-K blocks the instrument's adds (A11) — which never holds the
/// exit — and presented again while the sell works, it changes nothing.
#[test]
fn a_us_8k_bankruptcy_in_the_lake_sells_the_held_lot_whole_from_its_admission() {
    const BANKRUPTCY: &str = "0000320193-26-000101";
    let accepted = et(FILED, "10:05:00");
    let fetched = accepted + 20 * NS;
    let admitted = fetched + EVENT_ADMISSION_DELAY_NS;
    let at = et(FILED, "10:08:00");
    let lake = sec_lake(&[(BANKRUPTCY, "8-K:1.03,9.01")], accepted, fetched);
    let mut held = held_us_lot();
    let (instrument, entered) = held.reading();
    assert_eq!(instrument, TICKER);
    assert_eq!(entered, Some(date(ENTERED)));

    // 1. The lake: nothing before the admission, then the one 8-K, its title the form and items.
    assert!(read_8ks(&lake, &instrument, admitted - 1).is_empty());
    assert_eq!(admitted, et(FILED, "10:07:20"));
    let filings = read_8ks(&lake, &instrument, at);
    assert_eq!(filings, vec![polled(BANKRUPTCY, "8-K:1.03,9.01", fetched)]);

    // 2. The verdicts `gates` reads on that list: an exit filing (the layer's, step 3), no
    // freeze, adds blocked.
    let classification = classify("8-K:1.03,9.01");
    assert_eq!(classification.category, "bankruptcy");
    assert!(classification.exits());
    let mut memo = ExitMemo::default();
    assert_eq!(
        memo.freeze_trigger(
            &held.position_id,
            None,
            &filings,
            &held.calendar,
            MarketId::Us,
            &instrument,
            entered,
            at,
        ),
        None,
        "an exit filing does not freeze"
    );
    let add_block = match disclosure::entry_gate(
        None,
        &filings,
        &[],
        &held.calendar,
        MarketId::Us,
        &instrument,
        at,
    ) {
        DisclosureGate::Blocked { source, hit } => {
            assert_eq!(source, SEC_SOURCE);
            assert_eq!(hit.filing, BANKRUPTCY);
            // `runner.rs` `gates`' spelling of the A11 add block.
            format!("DISCLOSURE_BLOCK: {} in {source} (A11)", hit.describe())
        }
        other => panic!("a 1.03 blocks the instrument's adds: {other:?}"),
    };

    // 3. `on_disclosure` under those gates, the 8-Ks the instrument's disclosure input: the
    // layer's exit on the 1.03.
    held.refresh(at, Some(add_block));
    let batch = held.disclose(&filings, at);
    let plans: Vec<(String, Cause, ExecutionPlan)> = batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Plan {
                position_id,
                cause,
                plan,
            } => Some((position_id.clone(), *cause, (**plan).clone())),
            _ => None,
        })
        .collect();
    assert_eq!(plans.len(), 1, "exactly one plan: {:?}", batch.outputs);
    let (position_id, cause, plan) = &plans[0];
    assert_eq!(position_id, &held.position_id);
    assert_eq!(*cause, Cause::AdverseDisclosure);
    assert_eq!(plan.purpose, Purpose::ProtectiveExit);
    assert_eq!(plan.intents.len(), 1, "one intent per exit plan");
    let sell = &plan.intents[0];
    assert_eq!(sell.side(), Side::Sell);
    assert_eq!(sell.qty().raw(), SHARES, "the whole lot");
    assert_eq!(sell.limit().map(Price::raw), None, "a MARKET sell");
    assert_eq!(sell.account().market(), MarketId::Us);
    assert_eq!(sell.account().account_id(), ACCOUNT);
    assert_eq!(sell.instrument_id().as_str(), TICKER);
    let intent = format!("pm:{}:ADVERSE_DISCLOSURE:{at}", held.lot_id);
    assert_eq!(sell.intent_id().as_str(), intent.as_str());
    assert_eq!(
        sell.provenance().map(|provenance| provenance.actor),
        Some(ActionActor::Auto)
    );
    let pm = batch
        .links
        .iter()
        .find(|link| link.item.kind() == StepKind::EntryPmIntent)
        .expect("the PM decision link");
    assert_eq!(pm.item.ordering().priority_class, 0, "P0 safety");
    let named = format!("disclosure:{SEC_SOURCE}:{BANKRUPTCY}");
    assert!(
        pm.market_fact_ids
            .iter()
            .any(|fact| fact.as_str() == named.as_str()),
        "the decision names the filing under its source: {:?}",
        pm.market_fact_ids
    );
    assert_eq!(held.phase(), PositionPhase::Exiting);
    assert!(
        held.disclose(&filings, at + NS).outputs.is_empty(),
        "the working sell answers it"
    );
}

/// §4-1 약화 · §7-1c in the US: an 8-K item 3.02 (unregistered equity sale — 유증) of the held
/// instrument freezes the lot's new legs under `sec_8k_events` and never exits it — and, as a KR
/// 유증 (FLOW-1018 §1-5, KR/US one table), trims a third: the account's lots judged on it
/// (`on_disclosure`) plan one `MARKET` reduce of ⌊100 / 3⌋ = 33, once per filing. A 3.02 does not
/// block new risk by itself; without a fetch receipt the A11 reading is unknown, which holds the
/// adds as well.
#[test]
fn a_us_8k_unregistered_equity_sale_freezes_the_held_lot_and_trims_a_third() {
    const DILUTION: &str = "0000320193-26-000202";
    let accepted = et(FILED, "10:05:00");
    let fetched = accepted + 20 * NS;
    let at = et(FILED, "10:08:00");
    let lake = sec_lake(&[(DILUTION, "8-K:3.02")], accepted, fetched);
    let mut held = held_us_lot();
    let (instrument, entered) = held.reading();
    let filings = read_8ks(&lake, &instrument, at);
    assert_eq!(filings, vec![polled(DILUTION, "8-K:3.02", fetched)]);

    let mut memo = ExitMemo::default();
    let (source, hit, _others) = memo
        .freeze_trigger(
            &held.position_id,
            None,
            &filings,
            &held.calendar,
            MarketId::Us,
            &instrument,
            entered,
            at,
        )
        .expect("a 3.02 freezes a US lot");
    assert_eq!(source, SEC_SOURCE);
    assert_eq!(hit.filing, DILUTION);
    assert_eq!(hit.date, date(FILED));
    assert_eq!(hit.classification.category, "rights_issue");
    held.refresh(at, None);
    let batch = held.disclose(&filings, at);
    let trims: Vec<(Cause, Purpose, i64)> = batch
        .outputs
        .iter()
        .filter_map(|output| match output {
            ManageOutput::Plan { cause, plan, .. } => {
                Some((*cause, plan.purpose, plan.intents[0].qty().raw()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        trims,
        [(Cause::AdverseReduce, Purpose::Reduce, SHARES / 3)],
        "a third, never the lot: {:?}",
        batch.outputs
    );
    assert_eq!(held.phase(), PositionPhase::Reducing);
    assert_eq!(
        Held::plans(&held.disclose(&filings, at + NS)),
        0,
        "once per filing"
    );
    match disclosure::entry_gate(
        None,
        &filings,
        &[],
        &held.calendar,
        MarketId::Us,
        &instrument,
        at,
    ) {
        DisclosureGate::Unknown { reason } => {
            assert!(reason.starts_with(SEC_SOURCE), "{reason}");
            assert!(reason.contains("SEC fetch receipt"), "{reason}");
        }
        other => panic!("a 3.02 alone does not decide A11: {other:?}"),
    }
}

/// Lead 6e 2026-10-14 (`stock_strategy::disclosure` "SEC Form 8-K"): an 8-K item 3.01 cannot
/// tell a delisting notice from a voluntary transfer without its text — it blocks the held
/// instrument's adds (`listing_notice_unjudged`) and neither sells nor freezes the lot.
#[test]
fn a_us_8k_listing_notice_blocks_adds_but_neither_sells_nor_freezes_the_held_lot() {
    const NOTICE: &str = "0000320193-26-000303";
    let accepted = et(FILED, "10:05:00");
    let fetched = accepted + 20 * NS;
    let at = et(FILED, "10:08:00");
    let lake = sec_lake(&[(NOTICE, "8-K:3.01")], accepted, fetched);
    let mut held = held_us_lot();
    let (instrument, entered) = held.reading();
    let filings = read_8ks(&lake, &instrument, at);
    assert_eq!(filings, vec![polled(NOTICE, "8-K:3.01", fetched)]);
    let classification = classify("8-K:3.01");
    assert_eq!(classification.category, LISTING_NOTICE_UNJUDGED);
    assert!(classification.blocks_entry());

    held.refresh(at, None);
    let batch = held.disclose(&filings, at);
    assert_eq!(
        Held::plans(&batch),
        0,
        "a 3.01 never sells a lot: {:?}",
        batch.outputs
    );
    assert_eq!(held.phase(), PositionPhase::Open);
    let mut memo = ExitMemo::default();
    assert_eq!(
        memo.freeze_trigger(
            &held.position_id,
            None,
            &filings,
            &held.calendar,
            MarketId::Us,
            &instrument,
            entered,
            at,
        ),
        None,
        "nor freezes it"
    );
    match disclosure::entry_gate(
        None,
        &filings,
        &[],
        &held.calendar,
        MarketId::Us,
        &instrument,
        at,
    ) {
        DisclosureGate::Blocked { source, hit } => {
            assert_eq!(source, SEC_SOURCE);
            assert_eq!(hit.filing, NOTICE);
            assert_eq!(hit.classification.category, LISTING_NOTICE_UNJUDGED);
        }
        other => panic!("a 3.01 blocks the instrument's adds: {other:?}"),
    }
}
