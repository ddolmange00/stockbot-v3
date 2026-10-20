//! A person's entry as the runner places it (`plan/impl/STAGE-BOUNDARIES.md` §9-3, lead 6e
//! 2026-10-14): `composition::human` on the repository's `HUMAN_MANUAL@1.0.0` — the ids of a
//! person's lot, a market buy's ceiling (X2), the draft, plan and order link a `NEW_ENTRY`
//! opens, with the person's book and actor, and a playbook's `X` from the zone the runner
//! states (X3); no runner.

use std::collections::BTreeMap;

use stock_data::cost::KrCostModel;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::human::{ActionActor, EconomicBook};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Price, Qty};
use stock_domain::quality::Quality;
use stock_execution::{AccountKey, FeeSchedule, PriceBand, TimeInForce};
use stock_host::composition::TruthView;
use stock_host::composition::human::{
    self, EntryAsk, EntryTerms, HUMAN_ORDER_UNPLACEABLE, HUMAN_PLAYBOOK_X_NOT_ABOVE_STOP,
    HUMAN_PLAYBOOK_ZONES_UNREAD, HUMAN_QUOTE_UNUSABLE, HumanEntry, HumanRefusal,
    PLAYBOOK_X_NOT_BELOW_ENTRY, PlaybookBand, QUOTE_ABSENT,
};
use stock_position::Purpose;
use stock_provider::orchestrator::registry::ProviderId;
use stock_runtime::event::EventId;
use stock_runtime::human::HumanPlaybook;
use stock_runtime::tape::StepKind;
use stock_strategy::ir::CompiledPackage;
use stock_strategy::playbook::Playbook;
use stock_strategy::registry::capability::{CapabilityId, RuntimeCapability};
use stock_stream::facts::NormalizedFact;

const T0: i64 = 1_760_000_000_000_000_000;
const ACCOUNT: &str = "KR-SHADOW-1";

fn human_manual() -> CompiledPackage {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../strategies/packages/HUMAN_MANUAL/1.0.0/strategy.toml");
    let source = std::fs::read_to_string(path)
        .expect("HUMAN_MANUAL@1.0.0")
        .replace("\r\n", "\n");
    let ctx = stock_host::packages::context(T0).expect("the builtin registries");
    stock_strategy::compile(&source, &ctx).expect("HUMAN_MANUAL compiles")
}

fn won(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

fn instrument() -> InstrumentId {
    InstrumentId::new("KRX:005930").expect("instrument")
}

/// A `LIMIT` buy of 10 at 70,000 with its stop line at 66,000.
fn limit_buy(instrument: &InstrumentId) -> EntryAsk<'_> {
    EntryAsk {
        command_id: "cmd:7@desk",
        instrument,
        quantity: Qty::new(10, 0).expect("qty"),
        limit: Some(won(70_000)),
        tif: TimeInForce::Day,
        stop_line: won(66_000),
        tp_line: None,
        legs: &[],
        stop_lines: &[],
        tp_lines: &[],
        invalidation: None,
        playbook: None,
        confirm_high_value: false,
        expires_at_ns: T0 + 60_000_000_000,
    }
}

fn place(
    ask: &EntryAsk<'_>,
    mode: ExecutionMode,
    best_ask: Result<Price, &'static str>,
) -> Result<HumanEntry, HumanRefusal> {
    place_on(ask, mode, best_ask, None)
}

/// [`place`] with the zone the runner states of the instrument.
fn place_on(
    ask: &EntryAsk<'_>,
    mode: ExecutionMode,
    best_ask: Result<Price, &'static str>,
    band: Option<&PlaybookBand>,
) -> Result<HumanEntry, HumanRefusal> {
    let package = human_manual();
    let account = AccountKey::new(ACCOUNT, MarketId::Kr).expect("account");
    let fees = FeeSchedule::Kr(KrCostModel::default_2026().expect("KR fees"));
    let facts = [EventId::new("human:cmd-7").expect("fact")];
    human::entry(
        ask,
        &EntryTerms {
            package: &package,
            account: &account,
            instrument_market: Some(MarketId::Kr),
            mode,
            fees: &fees,
            account_revision: 3,
            money_scale: 0,
            ask: best_ask,
            price_band: None,
            band,
            fact_ids: &facts,
            read_digest: "digest",
            decided_at_ns: T0,
            delivery_seq: 9,
        },
        100,
    )
    .map(|(entry, cursor)| {
        assert!(
            cursor > 100,
            "the entry's items are keyed after the sequence"
        );
        entry
    })
}

/// X2 (lead 6e 2026-10-14): the cap is HUMAN_MANUAL's own `chase_cap_pct` (3.0 → 30 000 ppm), and
/// the ceiling is the reservation raised by it, floored onto the market's tick grid — never above
/// the cap: KR 70,000 → 72,100 (on the 100-won grid), 51,300 → 52,839 → 52,800; US $150.03 →
/// $154.5309 → $154.53.
#[test]
fn a_market_buys_ceiling_is_the_packages_cap_floored_on_the_tick_grid() {
    let package = human_manual();
    let cap = human::chase_cap_ppm(&package.frozen.ir).expect("the cap");
    assert_eq!(cap, 30_000);
    assert_eq!(
        human::market_ceiling(MarketId::Kr, won(70_000), cap),
        Ok(won(72_100))
    );
    assert_eq!(
        human::market_ceiling(MarketId::Kr, won(51_300), cap),
        Ok(won(52_800))
    );
    let dollars = |raw: i64| Price::new(raw, 4).expect("price");
    assert_eq!(
        human::market_ceiling(MarketId::Us, dollars(1_500_300), cap),
        Ok(dollars(1_545_300))
    );
}

/// Audit #4 L7 (lead 6e 10-15): a KR market buy's ceiling stops at the session's upper limit
/// (상한가), as the automatic entries' does: 70,000 raised by 3 % is 72,100, over a 71,500 limit
/// → 71,500; under a 75,000 limit it stays 72,100; no limit known clamps nothing. An ask above
/// the limit is refused `ASK_ABOVE_UPPER_LIMIT`.
#[test]
fn a_market_buys_ceiling_stops_at_the_sessions_upper_limit() {
    let cap = human::chase_cap_ppm(&human_manual().frozen.ir).expect("the cap");
    let under = |ask: i64, upper: Option<i64>| {
        human::market_ceiling_under(MarketId::Kr, won(ask), cap, upper.map(won))
    };
    assert_eq!(under(70_000, Some(71_500)), Ok(won(71_500)));
    assert_eq!(under(70_000, Some(75_000)), Ok(won(72_100)));
    assert_eq!(under(70_000, None), Ok(won(72_100)));
    assert_eq!(
        under(71_500, Some(71_500)),
        Ok(won(71_500)),
        "an ask at the limit"
    );
    let refused = under(72_000, Some(71_500)).expect_err("an ask above the limit");
    assert_eq!(refused.code, human::HUMAN_ORDER_UNPLACEABLE);
    assert!(
        refused.cause.starts_with("ASK_ABOVE_UPPER_LIMIT: "),
        "{refused:?}"
    );
}

/// Lead 6e 10-15: a person's `LIMIT` buy outside the session's known daily limits is refused
/// before it is issued — above 71,500 `LIMIT_ABOVE_UPPER_LIMIT`, below 50,500
/// `LIMIT_BELOW_LOWER_LIMIT`; at either limit, or with no band known, it passes to preflight.
#[test]
fn a_persons_limit_buy_outside_the_daily_limits_is_refused() {
    let band = Some(PriceBand {
        lower: won(50_500),
        upper: won(71_500),
    });
    for limit in [50_500, 60_000, 71_500] {
        assert_eq!(human::limit_in_band(won(limit), band), Ok(()), "{limit}");
    }
    assert_eq!(human::limit_in_band(won(80_000), None), Ok(()));
    for (limit, code) in [
        (71_600, "LIMIT_ABOVE_UPPER_LIMIT: "),
        (50_400, "LIMIT_BELOW_LOWER_LIMIT: "),
    ] {
        let refused = human::limit_in_band(won(limit), band).expect_err("outside the band");
        assert_eq!(refused.code, human::HUMAN_ORDER_UNPLACEABLE);
        assert!(refused.cause.starts_with(code), "{limit}: {refused:?}");
    }
}

/// §9-3: a person's candidate scope is the command id with what a scope does not take replaced; the
/// candidate is `<instrument>:HUMAN_MANUAL@1.0.0:CMD-…:DAYS:1`.
#[test]
fn a_persons_candidate_is_named_by_the_command() {
    assert_eq!(human::command_scope("cmd:7@desk 1"), "CMD-cmd_7_desk_1");
    let candidate =
        human::candidate_id(&instrument(), "1.0.0", "cmd:7@desk").expect("a candidate id");
    assert_eq!(
        candidate.as_str(),
        "KRX:005930:HUMAN_MANUAL@1.0.0:CMD-cmd_7_desk:DAYS:1"
    );
}

/// §9-3 (lead 6e decision 2): a `LIMIT` `NEW_ENTRY` is one `LIMIT` `BUY` (`ADD`) at its limit, its
/// lot and intent the planner's ids under the person's candidate with the account's `#` suffix,
/// pinned to HUMAN_MANUAL, the person's actor — the `SHADOW` book on a Shadow account,
/// `MANUAL_LIVE` on a live one — and its `ORDER_INTENT` link under the draft's PM link, recording
/// the order and the stop line.
#[test]
fn a_limit_entry_is_a_limit_buy_in_the_persons_book_under_the_command() {
    let instrument = instrument();
    let ask = limit_buy(&instrument);
    let entry = place(&ask, ExecutionMode::Shadow, Err(QUOTE_ABSENT)).expect("placed");
    let plan = &entry.plan;
    assert_eq!(plan.purpose, Purpose::Add);
    assert_eq!(plan.tif, TimeInForce::Day);
    assert_eq!(plan.reservation_price, won(70_000));
    assert_eq!(plan.expected_account_revision, 3);
    let intent = &plan.intents[0];
    assert_eq!(intent.limit(), Some(won(70_000)));
    assert_eq!(intent.qty().raw(), 10);
    let candidate = "KRX:005930:HUMAN_MANUAL@1.0.0:CMD-cmd_7_desk:DAYS:1";
    assert_eq!(
        intent.intent_id().as_str(),
        format!("buy:{candidate}@{T0}#{ACCOUNT}")
    );
    assert_eq!(
        intent.lot_id().map(|lot| lot.as_str().to_owned()),
        Some(format!("lot:{candidate}@{T0}#{ACCOUNT}"))
    );
    assert_eq!(intent.pin().management_owner_strategy(), "HUMAN_MANUAL");
    assert_eq!(
        intent.provenance().map(|p| (p.book, p.actor)),
        Some((EconomicBook::Shadow, ActionActor::Human))
    );
    assert!(!intent.high_value_confirmed());
    assert_eq!(entry.reservation, won(70_000));
    assert_eq!(entry.ceiling, None);
    assert_eq!(entry.draft.scenario.coordinates().stop(), Some(won(66_000)));
    let pm = entry.draft.links.last().expect("the PM link");
    assert_eq!(pm.item.kind(), StepKind::EntryPmIntent);
    assert_eq!(entry.order.parent.as_deref(), Some(pm.link_id.as_str()));
    assert_eq!(entry.order.item.kind(), StepKind::OrderIntent);
    assert_eq!(entry.order.item.id(), intent.intent_id().as_str());

    let mut confirmed = limit_buy(&instrument);
    confirmed.confirm_high_value = true;
    let live = place(&confirmed, ExecutionMode::LimitedLive, Err(QUOTE_ABSENT)).expect("placed");
    let intent = &live.plan.intents[0];
    assert_eq!(
        intent.provenance().map(|p| (p.book, p.actor)),
        Some((EconomicBook::ManualLive, ActionActor::Human))
    );
    assert!(
        intent.high_value_confirmed(),
        "the popup's confirmation rides on the intent"
    );
}

/// X2: a market buy goes out as a `LIMIT` at its ceiling — the best ask raised by the cap — which
/// is also what it reserves on; the reservation it was raised from and the cap are recorded. No
/// usable ask refuses it `HUMAN_QUOTE_UNUSABLE` with the quote's state; a stop line not below the
/// reservation, or a time in force the market does not take, is unplaceable.
#[test]
fn a_market_entry_goes_as_a_limit_at_its_ceiling_and_what_cannot_be_placed_is_refused() {
    let instrument = instrument();
    let mut market = limit_buy(&instrument);
    market.limit = None;
    let entry = place(&market, ExecutionMode::Shadow, Ok(won(70_000))).expect("placed");
    assert_eq!(entry.ceiling, Some(won(72_100)));
    assert_eq!(entry.reservation, won(70_000));
    assert_eq!(entry.plan.intents[0].limit(), Some(won(72_100)));
    assert_eq!(entry.plan.reservation_price, won(72_100));

    let refused = place(&market, ExecutionMode::Shadow, Err(QUOTE_ABSENT)).expect_err("no ask");
    assert_eq!(
        (refused.code, refused.cause.as_str()),
        (HUMAN_QUOTE_UNUSABLE, QUOTE_ABSENT)
    );

    let mut high_stop = limit_buy(&instrument);
    high_stop.stop_line = won(70_000);
    let refused = place(&high_stop, ExecutionMode::Shadow, Err(QUOTE_ABSENT)).expect_err("stop");
    assert_eq!(refused.code, HUMAN_ORDER_UNPLACEABLE);
    assert!(
        refused.cause.starts_with("STOP_NOT_BELOW_ENTRY"),
        "{refused}"
    );

    let mut close = limit_buy(&instrument);
    close.tif = TimeInForce::Cls;
    let refused = place(&close, ExecutionMode::Shadow, Err(QUOTE_ABSENT)).expect_err("CLS on KR");
    assert!(refused.cause.starts_with("TIF_NOT_FOR_MARKET"), "{refused}");
}

/// A KR zone whose low is `lo` at scale 2 (hundredths of a won), as the runner states it.
fn zone(lo: i64) -> PlaybookBand {
    PlaybookBand {
        market: MarketId::Kr,
        lo: Price::new(lo, 2).expect("lo"),
        hi: Price::new(lo + 150_000, 2).expect("hi"),
        holds_price: true,
        observed_at_ns: T0,
    }
}

/// X3 (lead 6e 2026-10-14): a playbook the person chose runs on the zone the runner states of the
/// instrument — its `X` the zone's low floored onto the tick grid (67,050.50 → 67,000 on the
/// 100-won grid), frozen on the scenario as its structure floor, the playbook the lot's. No zone
/// is `HUMAN_PLAYBOOK_ZONES_UNREAD`; an `X` not above the stop line (66,050.50 floors onto the
/// stop line 66,000) `HUMAN_PLAYBOOK_X_NOT_ABOVE_STOP`; one not below the entry `E` unplaceable,
/// `PLAYBOOK_X_NOT_BELOW_ENTRY`. An entry without a playbook reads no zone.
#[test]
fn a_playbook_entry_draws_its_x_from_the_runners_zone() {
    let instrument = instrument();
    let mut pull = limit_buy(&instrument);
    pull.playbook = Some(HumanPlaybook::Pull);
    let entry = place_on(
        &pull,
        ExecutionMode::Shadow,
        Err(QUOTE_ABSENT),
        Some(&zone(6_705_050)),
    )
    .expect("placed");
    assert_eq!(entry.playbook, Some(Playbook::Pull));
    assert_eq!(
        entry.draft.scenario.coordinates().structure_floor(),
        Some(won(67_000))
    );
    assert_eq!(entry.draft.scenario.coordinates().entry(), won(70_000));
    assert_eq!(entry.plan.intents[0].limit(), Some(won(70_000)));

    let refused =
        place_on(&pull, ExecutionMode::Shadow, Err(QUOTE_ABSENT), None).expect_err("no zone");
    assert_eq!(refused.code, HUMAN_PLAYBOOK_ZONES_UNREAD);
    assert!(refused.cause.starts_with("PB_PULL: "), "{refused}");

    let refused = place_on(
        &pull,
        ExecutionMode::Shadow,
        Err(QUOTE_ABSENT),
        Some(&zone(6_605_050)),
    )
    .expect_err("X on the stop line");
    assert_eq!(refused.code, HUMAN_PLAYBOOK_X_NOT_ABOVE_STOP);
    assert!(
        refused.cause.starts_with("PB_PULL: X 66000.00 "),
        "{refused}"
    );

    let refused = place_on(
        &pull,
        ExecutionMode::Shadow,
        Err(QUOTE_ABSENT),
        Some(&zone(7_000_000)),
    )
    .expect_err("X at the entry");
    assert_eq!(refused.code, HUMAN_ORDER_UNPLACEABLE);
    assert!(
        refused
            .cause
            .starts_with(&format!("{PLAYBOOK_X_NOT_BELOW_ENTRY}: PB_PULL: ")),
        "{refused}"
    );

    let plain = place_on(
        &limit_buy(&instrument),
        ExecutionMode::Shadow,
        Err(QUOTE_ABSENT),
        Some(&zone(6_705_050)),
    )
    .expect("placed");
    assert_eq!(plain.playbook, None);
    assert_eq!(plain.draft.scenario.coordinates().structure_floor(), None);
}

/// X2 + X3: a PB-BRK market buy's `E` is its ceiling (70,000 → 72,100), and its `X` must sit
/// below that, not below the ask it was raised from: a zone at 70,500 above the ask still places.
#[test]
fn a_breakout_market_buy_takes_its_x_below_the_ceiling() {
    let instrument = instrument();
    let mut brk = limit_buy(&instrument);
    brk.limit = None;
    brk.playbook = Some(HumanPlaybook::Brk);
    let entry = place_on(
        &brk,
        ExecutionMode::Shadow,
        Ok(won(70_000)),
        Some(&zone(7_050_000)),
    )
    .expect("placed");
    assert_eq!(entry.playbook, Some(Playbook::Brk));
    assert_eq!(entry.ceiling, Some(won(72_100)));
    assert_eq!(entry.draft.scenario.coordinates().entry(), won(72_100));
    assert_eq!(
        entry.draft.scenario.coordinates().structure_floor(),
        Some(won(70_500))
    );
}

/// A view of `KRX:005930` whose `STRUCTURE.CONFLUENCE` fact, of `quality`, states `bands`
/// (`(prefix, lo, hi)` at scale 2).
fn confluence_view(quality: Quality, bands: &[(&str, i64, i64)]) -> TruthView {
    let id = CapabilityId("STRUCTURE.CONFLUENCE".to_owned());
    let mut values = BTreeMap::new();
    for (prefix, lo, hi) in bands {
        values.insert(format!("{prefix}_lo"), Price::new(*lo, 2).expect("lo"));
        values.insert(format!("{prefix}_hi"), Price::new(*hi, 2).expect("hi"));
    }
    let fact = NormalizedFact {
        provider: ProviderId::new("KIS_WS").expect("provider"),
        route: "kr-confluence".into(),
        instrument: "KRX:005930".into(),
        market: MarketId::Kr,
        occurred_at_ns: T0,
        available_at_ns: T0,
        ingested_at_ns: T0,
        revision: 0,
        quality,
        values,
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    };
    TruthView {
        market: MarketId::Kr,
        instrument: "KRX:005930".into(),
        delivery_seq: 9,
        decision_at_ns: T0,
        session: None,
        calendar_revision: "calendar".into(),
        session_revision: "session".into(),
        semantic_config_hash: "config".into(),
        clock_healthy: true,
        tape: None,
        capabilities: BTreeMap::from([(
            id.clone(),
            RuntimeCapability {
                id: id.clone(),
                quality,
                observed_at_ns: T0,
                revision: "0".to_owned(),
                observations: 1,
            },
        )]),
        facts: BTreeMap::from([(id, std::sync::Arc::new(fact))]),
    }
}

/// X3: the zone a person's playbook runs on is the `HEALTHY` confluence band holding the price
/// (`in_*`), else the support below it (`sup1_*`); a fact below `HEALTHY`, or one stating
/// neither, states no zone (the runner withdraws it); a view without the fact states nothing.
#[test]
fn a_playbooks_zone_is_the_band_holding_the_price_else_the_support_below() {
    let both = [("in", 6_900_000, 7_100_000), ("sup1", 6_600_000, 6_700_000)];
    let stated = |quality, bands: &[(&str, i64, i64)]| {
        human::playbook_band(&confluence_view(quality, bands))
    };
    assert_eq!(
        stated(Quality::Healthy, &both),
        Some(Some(PlaybookBand {
            market: MarketId::Kr,
            lo: Price::new(6_900_000, 2).expect("lo"),
            hi: Price::new(7_100_000, 2).expect("hi"),
            holds_price: true,
            observed_at_ns: T0,
        }))
    );
    let support = stated(Quality::Healthy, &both[1..])
        .flatten()
        .expect("the support below");
    assert!(!support.holds_price);
    assert_eq!(support.lo, Price::new(6_600_000, 2).expect("lo"));
    assert_eq!(stated(Quality::Healthy, &[]), Some(None));
    assert_eq!(stated(Quality::Degraded, &both), Some(None));
    let mut silent = confluence_view(Quality::Healthy, &both);
    silent.facts.clear();
    silent.capabilities.clear();
    assert_eq!(human::playbook_band(&silent), None);
}

/// X3, for the desk's preview (84): the zone the runner publishes in its confluence document
/// (`runner_facts::confluence_doc`) reads back (`playbook_band_of`) as the zone the runner reads
/// from its view, by the one rule — the band holding the price, else the support below it — and
/// none from a fact below `HEALTHY` or one stating neither.
#[test]
fn the_desk_reads_the_runners_playbook_zone_from_its_published_confluence() {
    use stock_host::composition::runner_facts::confluence_doc;
    let both = [("in", 6_900_000, 7_100_000), ("sup1", 6_600_000, 6_700_000)];
    let published = |quality: Quality, bands: &[(&str, i64, i64)]| {
        let view = confluence_view(quality, bands);
        let fact = view
            .facts
            .get(&CapabilityId("STRUCTURE.CONFLUENCE".to_owned()))
            .expect("the fact")
            .clone();
        (
            human::playbook_band_of(&confluence_doc(&fact, quality, T0 + 1)),
            human::playbook_band(&view).flatten(),
        )
    };
    let (desk, runner) = published(Quality::Healthy, &both);
    assert!(desk.is_some_and(|band| band.holds_price));
    assert_eq!(desk, runner);
    let (desk, runner) = published(Quality::Healthy, &both[1..]);
    assert!(desk.is_some_and(|band| !band.holds_price));
    assert_eq!(desk, runner);
    assert_eq!(published(Quality::Degraded, &both), (None, None));
    assert_eq!(published(Quality::Healthy, &[]), (None, None));
}

/// §9-3 U9 (lead 6e 10-14): a person's take-profit line rides on their entry to its lot — above
/// the order's limit, on the market's tick grid: 72,000 over a 70,000 limit is the lot's
/// (`HumanEntry::take_profit`); at the limit it is `TP_NOT_ABOVE_ENTRY`; 72,050, off the KR
/// 100-won grid at that price, `TP_OFF_TICK`.
#[test]
fn a_persons_take_profit_line_rides_on_the_entry_above_its_limit_on_the_grid() {
    let instrument = instrument();
    let mut ask = limit_buy(&instrument);
    ask.tp_line = Some(won(72_000));
    let entry = place(&ask, ExecutionMode::Shadow, Err(QUOTE_ABSENT)).expect("placed");
    assert_eq!(entry.take_profit, Some(won(72_000)));
    for (line, code) in [(70_000, "TP_NOT_ABOVE_ENTRY: "), (72_050, "TP_OFF_TICK: ")] {
        ask.tp_line = Some(won(line));
        let refused = place(&ask, ExecutionMode::Shadow, Err(QUOTE_ABSENT)).expect_err("refused");
        assert_eq!(refused.code, human::HUMAN_ORDER_UNPLACEABLE);
        assert!(refused.cause.starts_with(code), "{line}: {refused:?}");
    }
}

/// Owner ticket design 2026-10-19: a ticket's later legs and lines become the lot's — the legs
/// its planned rungs of the person's shares ([`human::HumanEntry::starter`], origin `Person`, the
/// 1R every leg filled and stopped at the lowest line: 10 × 4,000 + 10 × 3,000 + 20 × 2,000),
/// the lines and the legs that are the person's its ticket ([`human::HumanEntry::ticket`]) — and
/// the runner refuses a leg off the tick grid and a leg at or under the highest stop line.
#[test]
fn a_tickets_legs_and_lines_become_the_lots_plan_and_ticket() {
    use stock_host::composition::manage::LadderOrigin;
    use stock_position::RungKind;
    use stock_runtime::human::HumanLine;

    let line = |price: i64, qty: i64| HumanLine {
        price: won(price),
        qty: Qty::new(qty, 0).expect("qty"),
    };
    let instrument = instrument();
    let legs = [line(69_000, 10), line(68_000, 20)];
    let stops = [line(67_000, 15), line(66_000, 25)];
    let tps = [line(75_000, 20)];
    let ask = EntryAsk {
        legs: &legs,
        stop_lines: &stops,
        tp_lines: &tps,
        invalidation: Some(won(66_500)),
        ..limit_buy(&instrument)
    };
    let entry = place(&ask, ExecutionMode::Shadow, Err(QUOTE_ABSENT)).expect("placed");
    let starter = entry.starter.as_ref().expect("the legs are the lot's plan");
    assert_eq!(starter.budget_1r.raw(), 110_000);
    assert_eq!(starter.origin, LadderOrigin::Person);
    assert_eq!(
        starter
            .rungs
            .iter()
            .map(|rung| (
                rung.id.as_str(),
                rung.kind,
                rung.price.raw(),
                rung.qty.raw()
            ))
            .collect::<Vec<_>>(),
        vec![
            ("leg2", RungKind::Ladder, 69_000, 10),
            ("leg3", RungKind::Ladder, 68_000, 20),
        ]
    );
    let ticket = entry.ticket.as_ref().expect("the lot's ticket");
    assert_eq!(
        ticket
            .stops
            .iter()
            .map(|line| (line.price.raw(), line.qty.raw()))
            .collect::<Vec<_>>(),
        vec![(67_000, 15), (66_000, 25)]
    );
    assert_eq!(ticket.tps.len(), 1);
    assert_eq!(ticket.invalidation, Some(won(66_500)));
    assert_eq!(
        ticket.legs.keys().map(String::as_str).collect::<Vec<_>>(),
        ["leg2", "leg3"]
    );
    assert_eq!(
        entry.plan.intents[0].qty().raw(),
        10,
        "the order is the first leg"
    );

    let off_grid = [line(69_050, 10)];
    let refused = place(
        &EntryAsk {
            legs: &off_grid,
            ..ask.clone()
        },
        ExecutionMode::Shadow,
        Err(QUOTE_ABSENT),
    )
    .expect_err("off the grid");
    assert!(
        refused.cause.starts_with("EXEC_LINE_OFF_TICK"),
        "{refused:?}"
    );
    let high = [line(68_000, 15), line(66_000, 25)];
    let refused = place(
        &EntryAsk {
            stop_lines: &high,
            ..ask.clone()
        },
        ExecutionMode::Shadow,
        Err(QUOTE_ABSENT),
    )
    .expect_err("a leg at the highest line");
    assert_eq!(refused.code, human::BELOW_INVALIDATION, "{refused:?}");
}
