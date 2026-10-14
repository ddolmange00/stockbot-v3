//! A person's entry as the runner places it (`plan/impl/STAGE-BOUNDARIES.md` §9-3, lead 6e
//! 2026-10-14): `composition::human` on the repository's `HUMAN_MANUAL@1.0.0` — the ids of a
//! person's lot, a market buy's ceiling (X2), and the draft, plan and order link a `NEW_ENTRY`
//! opens, with the person's book and actor; no runner.

use stock_data::cost::KrCostModel;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::human::{ActionActor, EconomicBook};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Price, Qty};
use stock_execution::{AccountKey, FeeSchedule, TimeInForce};
use stock_host::composition::human::{
    self, EntryAsk, EntryTerms, HUMAN_ORDER_UNPLACEABLE, HUMAN_QUOTE_UNUSABLE, HumanEntry,
    HumanRefusal, QUOTE_ABSENT,
};
use stock_position::Purpose;
use stock_runtime::event::EventId;
use stock_runtime::tape::StepKind;
use stock_strategy::ir::CompiledPackage;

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
        confirm_high_value: false,
        expires_at_ns: T0 + 60_000_000_000,
    }
}

fn place(
    ask: &EntryAsk<'_>,
    mode: ExecutionMode,
    best_ask: Result<Price, &'static str>,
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
