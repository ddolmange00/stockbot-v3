//! Golden: HOT subscription allocation (`plan/S8.md` §E, IN-0065).
//!
//! Cases 1~10 of the reviewed case table, the cooldown/UI interaction the
//! adversarial review found, and the determinism, snapshot and refusal
//! properties the spec names.

use stock_domain::instrument::InstrumentId;
use stock_domain::quality::Quality;
use stock_feed::IdScheme;
use stock_feed::alloc::{
    Allocation, Allocator, CapacityBreach, Demand, DemandReason, EvictReason,
    KIS_WS_SUBSCRIPTION_CAP_DEFAULT, NO_URGENCY, RejectReason,
};
use stock_feed::error::FeedError;

const COOLDOWN_NS: i64 = 1_000;

fn id(symbol: &str) -> InstrumentId {
    InstrumentId::new(symbol).expect("non-blank instrument id")
}

/// A demand costing one wire subscription — the single-feed venue case, and
/// the shape every case below was written against.
fn demand(symbol: &str, reason: DemandReason, strategy: Option<&str>, at: i64) -> Demand {
    weighted(symbol, reason, strategy, at, 1)
}

/// A demand costing `weight` wire subscriptions (KR = 3, US = 2).
fn weighted(
    symbol: &str,
    reason: DemandReason,
    strategy: Option<&str>,
    at: i64,
    weight: u16,
) -> Demand {
    Demand {
        instrument_id: id(symbol),
        reason,
        strategy_id: strategy.map(str::to_string),
        requested_at_ns: at,
        weight,
        urgency: NO_URGENCY,
        socket: true,
    }
}

fn subscribed(allocation: &Allocation) -> Vec<String> {
    allocation
        .subscribed
        .iter()
        .map(|sub| sub.instrument_id.to_string())
        .collect()
}

fn rejected(allocation: &Allocation) -> Vec<(String, RejectReason)> {
    allocation
        .rejected
        .iter()
        .map(|rej| (rej.instrument_id.to_string(), rej.reason))
        .collect()
}

fn evicted(allocation: &Allocation) -> Vec<(String, EvictReason)> {
    allocation
        .evicted
        .iter()
        .map(|ev| (ev.instrument_id.to_string(), ev.reason))
        .collect()
}

fn degraded(allocation: &Allocation) -> Vec<String> {
    allocation
        .degraded
        .iter()
        .map(|deg| deg.instrument_id.to_string())
        .collect()
}

/// Case 1: everything fits, and the order is priority order.
#[test]
fn case_01_under_the_cap_every_demand_is_granted_in_priority_order() {
    let mut allocator = Allocator::new(4, COOLDOWN_NS).expect("valid limit");
    let demands = vec![
        demand("005930", DemandReason::EntryNearCandidate, Some("s_a"), 300),
        demand("000660", DemandReason::OpenPosition, Some("s_b"), 100),
        demand("035420", DemandReason::OnDemandUi, None, 400),
        demand("068270", DemandReason::PendingOrder, Some("s_c"), 200),
    ];
    let allocation = allocator.allocate(&demands, 1_000).expect("allocates");

    assert_eq!(
        subscribed(&allocation),
        vec!["000660", "068270", "005930", "035420"],
        "rank decides the order, not the input order"
    );
    assert!(allocation.rejected.is_empty());
    assert!(allocation.evicted.is_empty());
    assert!(allocation.degraded.is_empty());
    assert_eq!(allocation.capacity_breach, None);
}

/// Case 2: one instrument, three strategies, one subscription.
#[test]
fn case_02_multiple_strategies_share_one_subscription() {
    let mut allocator = Allocator::new(4, COOLDOWN_NS).expect("valid limit");
    let demands = vec![
        demand(
            "005930",
            DemandReason::EntryNearCandidate,
            Some("swing"),
            300,
        ),
        demand("005930", DemandReason::OpenPosition, Some("accum"), 150),
        demand("005930", DemandReason::EntryNearCandidate, Some("orb"), 320),
        demand("005930", DemandReason::OnDemandUi, None, 400),
    ];
    let allocation = allocator.allocate(&demands, 1_000).expect("allocates");

    assert_eq!(allocation.subscribed.len(), 1, "one stream, not four");
    let sub = &allocation.subscribed[0];
    assert_eq!(
        sub.reasons,
        vec![
            DemandReason::OpenPosition,
            DemandReason::EntryNearCandidate,
            DemandReason::OnDemandUi
        ],
        "every reason is kept, strongest first"
    );
    assert_eq!(
        sub.holders,
        vec!["accum".to_string(), "orb".to_string(), "swing".to_string()],
        "holders are the union of the strategy claims"
    );
}

/// Case 3: cap 4 against eight mixed demands.
#[test]
fn case_03_cap_four_against_eight_mixed_demands() {
    let mut allocator = Allocator::new(4, COOLDOWN_NS).expect("valid limit");
    let demands = vec![
        demand("000660", DemandReason::OpenPosition, Some("s_a"), 100),
        demand("005930", DemandReason::OpenPosition, Some("s_b"), 110),
        demand("035420", DemandReason::PendingOrder, Some("s_c"), 120),
        demand("068270", DemandReason::PendingOrder, Some("s_d"), 130),
        demand("051910", DemandReason::EntryNearCandidate, Some("s_e"), 140),
        demand("207940", DemandReason::EntryNearCandidate, Some("s_f"), 150),
        demand("373220", DemandReason::OnDemandUi, None, 160),
        demand("006400", DemandReason::OnDemandUi, None, 170),
    ];
    let allocation = allocator.allocate(&demands, 1_000).expect("allocates");

    assert_eq!(
        subscribed(&allocation),
        vec!["000660", "005930", "035420", "068270"],
        "the four protective claims take the cap"
    );
    assert_eq!(
        rejected(&allocation),
        vec![
            ("006400".to_string(), RejectReason::LimitReservedForTrading),
            ("051910".to_string(), RejectReason::LimitExceeded),
            ("207940".to_string(), RejectReason::LimitExceeded),
            ("373220".to_string(), RejectReason::LimitReservedForTrading),
        ]
    );
    assert_eq!(
        degraded(&allocation),
        vec!["051910", "207940"],
        "only the trading claims degrade a capability; UI does not"
    );
    for entry in &allocation.degraded {
        assert_eq!(entry.state, Quality::Degraded);
    }
    assert_eq!(
        allocation.capacity_breach, None,
        "every protective instrument is watched"
    );
}

/// Case 4: the same set in any input order gives the same allocation.
#[test]
fn case_04_result_is_invariant_under_input_shuffling() {
    let base = [
        demand("000660", DemandReason::OpenPosition, Some("s_a"), 100),
        demand("005930", DemandReason::PendingOrder, Some("s_b"), 110),
        demand("035420", DemandReason::EntryNearCandidate, Some("s_c"), 120),
        demand("068270", DemandReason::EntryNearCandidate, Some("s_d"), 130),
        demand("051910", DemandReason::OnDemandUi, None, 140),
    ];
    let mut expected: Option<Allocation> = None;

    // Every rotation, plus the reverse, of the same demand set.
    for rotation in 0..base.len() {
        let mut shuffled: Vec<Demand> = base[rotation..].to_vec();
        shuffled.extend_from_slice(&base[..rotation]);
        for demands in [shuffled.clone(), {
            let mut reversed = shuffled.clone();
            reversed.reverse();
            reversed
        }] {
            let mut allocator = Allocator::new(3, COOLDOWN_NS).expect("valid limit");
            let allocation = allocator.allocate(&demands, 1_000).expect("allocates");
            match &expected {
                None => expected = Some(allocation),
                Some(first) => assert_eq!(
                    &allocation, first,
                    "allocation must not depend on demand order"
                ),
            }
        }
    }
}

/// Case 5: a UI request may not take a slot from an open position.
#[test]
fn case_05_ui_on_demand_cannot_displace_a_position() {
    let mut allocator = Allocator::new(2, COOLDOWN_NS).expect("valid limit");
    let held = vec![
        demand("000660", DemandReason::OpenPosition, Some("s_a"), 100),
        demand("005930", DemandReason::PendingOrder, Some("s_b"), 110),
    ];
    allocator.allocate(&held, 1_000).expect("allocates");

    let mut contested = held.clone();
    contested.push(demand("035420", DemandReason::OnDemandUi, None, 1_500));
    let allocation = allocator.allocate(&contested, 2_000).expect("allocates");

    assert_eq!(subscribed(&allocation), vec!["000660", "005930"]);
    assert_eq!(
        rejected(&allocation),
        vec![("035420".to_string(), RejectReason::LimitReservedForTrading)]
    );
    assert!(
        allocation.evicted.is_empty(),
        "no trading subscription may be evicted for a human request"
    );
    assert!(
        allocation.degraded.is_empty(),
        "a refused UI request is not a capability degradation"
    );
}

/// Case 6: a UI request is granted when a slot is genuinely spare.
#[test]
fn case_06_ui_on_demand_is_granted_when_capacity_is_spare() {
    let mut allocator = Allocator::new(3, COOLDOWN_NS).expect("valid limit");
    let demands = vec![
        demand("000660", DemandReason::OpenPosition, Some("s_a"), 100),
        demand("035420", DemandReason::OnDemandUi, None, 150),
    ];
    let allocation = allocator.allocate(&demands, 1_000).expect("allocates");

    assert_eq!(subscribed(&allocation), vec!["000660", "035420"]);
    assert!(allocation.rejected.is_empty());
}

/// Case 7: eviction under limit pressure opens a cooldown that blocks an
/// equal-or-weaker claim from flapping back in **while the slots stay
/// contended**.
#[test]
fn case_07_eviction_opens_a_cooldown_against_the_same_rank() {
    let mut allocator = Allocator::new(2, COOLDOWN_NS).expect("valid limit");
    let candidates = vec![
        demand("051910", DemandReason::EntryNearCandidate, Some("s_e"), 100),
        demand("207940", DemandReason::EntryNearCandidate, Some("s_f"), 110),
    ];
    let first = allocator.allocate(&candidates, 1_000).expect("allocates");
    assert_eq!(subscribed(&first), vec!["051910", "207940"]);

    let mut pressured = candidates.clone();
    pressured.push(demand(
        "000660",
        DemandReason::OpenPosition,
        Some("s_a"),
        1_500,
    ));
    pressured.push(demand(
        "005930",
        DemandReason::PendingOrder,
        Some("s_b"),
        1_600,
    ));
    let second = allocator.allocate(&pressured, 2_000).expect("allocates");

    assert_eq!(subscribed(&second), vec!["000660", "005930"]);
    assert_eq!(
        evicted(&second),
        vec![
            ("051910".to_string(), EvictReason::LimitPressure),
            ("207940".to_string(), EvictReason::LimitPressure),
        ]
    );
    assert_eq!(
        allocator.cooldown_until(&id("051910")),
        Some(2_000 + COOLDOWN_NS)
    );
    assert_eq!(allocator.last_evicted_at(&id("051910")), Some(2_000));
    assert_eq!(
        degraded(&second),
        vec!["051910", "207940"],
        "the trading demand we stopped watching must degrade its capability"
    );

    // One position closes; the candidates come back while a third trading
    // claim keeps the two slots contended, so the cooldown still holds.
    let mut contended = candidates.clone();
    contended.push(demand(
        "000660",
        DemandReason::OpenPosition,
        Some("s_a"),
        1_500,
    ));
    let third = allocator.allocate(&contended, 2_500).expect("allocates");
    assert_eq!(subscribed(&third), vec!["000660"]);
    assert_eq!(
        rejected(&third),
        vec![
            ("051910".to_string(), RejectReason::Cooldown),
            ("207940".to_string(), RejectReason::Cooldown),
        ]
    );
    assert_eq!(degraded(&third), vec!["051910", "207940"]);
    assert_eq!(
        evicted(&third),
        vec![("005930".to_string(), EvictReason::DemandCleared)]
    );
}

/// Case 8: after the cooldown elapses the same claim is allowed back.
#[test]
fn case_08_cooldown_expiry_allows_re_entry() {
    let mut allocator = Allocator::new(1, COOLDOWN_NS).expect("valid limit");
    let weak = vec![demand(
        "051910",
        DemandReason::EntryNearCandidate,
        Some("s_e"),
        100,
    )];
    allocator.allocate(&weak, 1_000).expect("allocates");

    let mut pressured = weak.clone();
    pressured.push(demand(
        "000660",
        DemandReason::OpenPosition,
        Some("s_a"),
        1_500,
    ));
    let second = allocator.allocate(&pressured, 2_000).expect("allocates");
    assert_eq!(subscribed(&second), vec!["000660"]);
    assert_eq!(
        evicted(&second),
        vec![("051910".to_string(), EvictReason::LimitPressure)]
    );

    // Two candidates for one slot: contended, so the cooldown decides.
    let contended = vec![
        demand("051910", DemandReason::EntryNearCandidate, Some("s_e"), 100),
        demand("207940", DemandReason::EntryNearCandidate, Some("s_f"), 900),
    ];
    let inside = allocator.allocate(&contended, 2_500).expect("allocates");
    assert_eq!(
        subscribed(&inside),
        vec!["207940"],
        "the cooling instrument yields to the one that was not evicted"
    );
    assert_eq!(
        rejected(&inside),
        vec![("051910".to_string(), RejectReason::Cooldown)]
    );
    assert_eq!(
        evicted(&inside),
        vec![("000660".to_string(), EvictReason::DemandCleared)],
        "demand that simply disappeared is released, not punished with a cooldown"
    );
    assert_eq!(allocator.cooldown_until(&id("000660")), None);

    // The cooldown ends exactly at `last_evicted_at + cooldown_ns`, and the
    // earlier claim takes the slot back.
    let outside = allocator.allocate(&contended, 3_000).expect("allocates");
    assert_eq!(subscribed(&outside), vec!["051910"]);
    assert_eq!(
        rejected(&outside),
        vec![("207940".to_string(), RejectReason::LimitExceeded)]
    );
    assert_eq!(allocator.cooldown_until(&id("051910")), None);
}

/// Case 9: promotion to a protective claim overrides the cooldown at once,
/// even under contention.
#[test]
fn case_09_promotion_bypasses_the_cooldown() {
    let mut allocator = Allocator::new(1, COOLDOWN_NS).expect("valid limit");
    let weak = vec![demand(
        "051910",
        DemandReason::EntryNearCandidate,
        Some("s_e"),
        100,
    )];
    allocator.allocate(&weak, 1_000).expect("allocates");

    let mut pressured = weak.clone();
    pressured.push(demand(
        "000660",
        DemandReason::OpenPosition,
        Some("s_a"),
        1_500,
    ));
    allocator.allocate(&pressured, 2_000).expect("allocates");
    assert_eq!(
        allocator.cooldown_until(&id("051910")),
        Some(2_000 + COOLDOWN_NS)
    );

    // The candidate filled: it is now an open position, which is protective and
    // therefore exempt from the hold-off it was given as a candidate.
    let promoted = vec![
        demand("051910", DemandReason::OpenPosition, Some("s_e"), 2_400),
        demand("207940", DemandReason::EntryNearCandidate, Some("s_f"), 200),
    ];
    let allocation = allocator.allocate(&promoted, 2_500).expect("allocates");

    assert_eq!(subscribed(&allocation), vec!["051910"]);
    assert_eq!(
        rejected(&allocation),
        vec![("207940".to_string(), RejectReason::LimitExceeded)]
    );
    assert_eq!(allocator.cooldown_until(&id("051910")), None);
}

/// Case 10: protective demand alone outgrows the cap — reported, never quiet.
#[test]
fn case_10_protective_overflow_raises_a_capacity_breach() {
    let mut allocator = Allocator::new(2, COOLDOWN_NS).expect("valid limit");
    let demands = vec![
        demand("000660", DemandReason::OpenPosition, Some("s_a"), 100),
        demand("005930", DemandReason::OpenPosition, Some("s_b"), 110),
        demand("035420", DemandReason::PendingOrder, Some("s_c"), 120),
        demand("051910", DemandReason::EntryNearCandidate, Some("s_e"), 130),
        demand("373220", DemandReason::OnDemandUi, None, 140),
    ];
    let allocation = allocator.allocate(&demands, 1_000).expect("allocates");

    assert_eq!(subscribed(&allocation), vec!["000660", "005930"]);
    assert_eq!(
        allocation.capacity_breach,
        Some(CapacityBreach {
            needed: 3,
            limit: 2,
            unsubscribed: vec![id("035420")],
        })
    );
    assert_eq!(
        degraded(&allocation),
        vec!["035420", "051910"],
        "the unwatched protective instrument is in the degradation list"
    );
    assert!(
        allocation
            .subscribed
            .iter()
            .all(|sub| sub.reasons.iter().all(|reason| reason.is_protective())),
        "no candidate or UI stream survives a protective overflow"
    );
}

/// The adversarial case: a cooldown must never leave a slot for the desk that a
/// trading claim wanted. Limit 1; `P` (working order) is evicted by `Q`, `Q`
/// then closes, and `P` comes back alongside a UI request for `X`.
#[test]
fn a_cooling_trading_claim_outranks_a_ui_request_for_the_freed_slot() {
    let mut allocator = Allocator::new(1, COOLDOWN_NS).expect("valid limit");
    let working_order = demand("068270", DemandReason::PendingOrder, Some("s_p"), 100);
    allocator
        .allocate(std::slice::from_ref(&working_order), 1_000)
        .expect("allocates");

    let position = demand("000660", DemandReason::OpenPosition, Some("s_q"), 1_500);
    let squeezed = allocator
        .allocate(&[working_order.clone(), position], 2_000)
        .expect("allocates");
    assert_eq!(subscribed(&squeezed), vec!["000660"]);
    assert_eq!(
        evicted(&squeezed),
        vec![("068270".to_string(), EvictReason::LimitPressure)]
    );
    assert_eq!(
        allocator.cooldown_until(&id("068270")),
        Some(2_000 + COOLDOWN_NS),
        "the working order is cooling while the position holds the slot"
    );

    // The position closes. The still-cooling working order and a desk request
    // both want the one free slot.
    let ui = demand("035420", DemandReason::OnDemandUi, None, 2_400);
    let allocation = allocator
        .allocate(&[working_order, ui], 2_500)
        .expect("allocates");

    assert_eq!(
        subscribed(&allocation),
        vec!["068270"],
        "a protective claim is exempt from the cooldown; the slot is its"
    );
    assert_eq!(
        rejected(&allocation),
        vec![("035420".to_string(), RejectReason::LimitReservedForTrading)]
    );
    assert_eq!(allocator.cooldown_until(&id("068270")), None);
}

/// Rule 3: if any trading demand went unserved, the desk gets nothing this
/// cycle — even when a slot looks spare because the cooldown emptied it.
#[test]
fn no_ui_is_granted_in_a_cycle_where_a_trading_demand_was_refused() {
    let mut allocator = Allocator::new(2, COOLDOWN_NS).expect("valid limit");
    let candidates = vec![
        demand("051910", DemandReason::EntryNearCandidate, Some("s_e"), 100),
        demand("207940", DemandReason::EntryNearCandidate, Some("s_f"), 110),
    ];
    allocator.allocate(&candidates, 1_000).expect("allocates");

    let mut pressured = candidates.clone();
    pressured.push(demand(
        "000660",
        DemandReason::OpenPosition,
        Some("s_a"),
        1_500,
    ));
    pressured.push(demand(
        "005930",
        DemandReason::OpenPosition,
        Some("s_b"),
        1_600,
    ));
    allocator.allocate(&pressured, 2_000).expect("allocates");

    // Three candidates for two slots: two are cooling, so a slot goes unused —
    // and the desk still may not have it.
    let mut contended = candidates.clone();
    contended.push(demand(
        "035420",
        DemandReason::EntryNearCandidate,
        Some("s_g"),
        2_100,
    ));
    contended.push(demand("373220", DemandReason::OnDemandUi, None, 2_400));
    let allocation = allocator.allocate(&contended, 2_500).expect("allocates");

    assert_eq!(subscribed(&allocation), vec!["035420"]);
    assert_eq!(
        rejected(&allocation),
        vec![
            ("051910".to_string(), RejectReason::Cooldown),
            ("207940".to_string(), RejectReason::Cooldown),
            ("373220".to_string(), RejectReason::LimitReservedForTrading),
        ],
        "the free slot stays free rather than going to the desk"
    );
}

/// A promotion that still loses the race must not launder its cooldown.
#[test]
fn a_promotion_that_wins_no_slot_keeps_its_cooldown() {
    let mut allocator = Allocator::new(1, COOLDOWN_NS).expect("valid limit");
    let candidate = demand("051910", DemandReason::EntryNearCandidate, Some("s_e"), 100);
    allocator
        .allocate(std::slice::from_ref(&candidate), 1_000)
        .expect("allocates");

    let position = demand("000660", DemandReason::OpenPosition, Some("s_a"), 1_500);
    allocator
        .allocate(&[candidate, position.clone()], 2_000)
        .expect("allocates");
    let cooldown_until = allocator.cooldown_until(&id("051910"));
    assert_eq!(cooldown_until, Some(2_000 + COOLDOWN_NS));

    // Promoted, but the incumbent position claimed the only slot earlier.
    let promoted = demand("051910", DemandReason::OpenPosition, Some("s_e"), 2_400);
    let allocation = allocator
        .allocate(&[promoted, position], 2_500)
        .expect("allocates");
    assert_eq!(subscribed(&allocation), vec!["000660"]);
    assert_eq!(
        rejected(&allocation),
        vec![("051910".to_string(), RejectReason::LimitExceeded)]
    );
    assert_eq!(
        allocator.cooldown_until(&id("051910")),
        cooldown_until,
        "only a claim that took a slot clears the hold-off"
    );

    // Back at its original rank, inside the cooldown, under contention.
    let demoted = vec![
        demand("051910", DemandReason::EntryNearCandidate, Some("s_e"), 100),
        demand("207940", DemandReason::EntryNearCandidate, Some("s_f"), 900),
    ];
    let after = allocator.allocate(&demoted, 2_600).expect("allocates");
    assert_eq!(subscribed(&after), vec!["207940"]);
    assert_eq!(
        rejected(&after),
        vec![("051910".to_string(), RejectReason::Cooldown)]
    );
}

/// A desk stream yields the moment a trading claim needs the capacity.
#[test]
fn a_ui_subscription_is_evicted_as_soon_as_trading_needs_the_slot() {
    let mut allocator = Allocator::new(1, COOLDOWN_NS).expect("valid limit");
    let ui = demand("035420", DemandReason::OnDemandUi, None, 100);
    let first = allocator
        .allocate(std::slice::from_ref(&ui), 1_000)
        .expect("allocates");
    assert_eq!(subscribed(&first), vec!["035420"]);

    let candidate = demand(
        "051910",
        DemandReason::EntryNearCandidate,
        Some("s_e"),
        1_500,
    );
    let second = allocator
        .allocate(&[ui, candidate], 2_000)
        .expect("allocates");

    assert_eq!(subscribed(&second), vec!["051910"]);
    assert_eq!(
        evicted(&second),
        vec![("035420".to_string(), EvictReason::LimitPressure)]
    );
    assert_eq!(
        rejected(&second),
        vec![("035420".to_string(), RejectReason::LimitReservedForTrading)]
    );
    assert!(
        allocation_has_no_ui_degradation(&second),
        "losing a desk stream is not a trading capability degradation"
    );
}

fn allocation_has_no_ui_degradation(allocation: &Allocation) -> bool {
    allocation.degraded.is_empty()
}

/// A zero cooldown evicts without any hold-off.
#[test]
fn a_zero_cooldown_allows_immediate_re_entry() {
    let mut allocator = Allocator::new(1, 0).expect("valid limit");
    let candidate = demand("051910", DemandReason::EntryNearCandidate, Some("s_e"), 100);
    let position = demand("000660", DemandReason::OpenPosition, Some("s_a"), 110);
    allocator
        .allocate(std::slice::from_ref(&candidate), 1_000)
        .expect("allocates");
    let squeezed = allocator
        .allocate(&[candidate.clone(), position], 2_000)
        .expect("allocates");
    assert_eq!(
        evicted(&squeezed),
        vec![("051910".to_string(), EvictReason::LimitPressure)]
    );
    assert_eq!(allocator.cooldown_until(&id("051910")), Some(2_000));

    let back = allocator
        .allocate(std::slice::from_ref(&candidate), 2_001)
        .expect("allocates");
    assert_eq!(subscribed(&back), vec!["051910"]);
    assert!(back.rejected.is_empty());
}

/// Inside one rank and one instant, the instrument id breaks the tie.
#[test]
fn equal_rank_and_instant_break_the_tie_lexicographically() {
    let mut allocator = Allocator::new(1, COOLDOWN_NS).expect("valid limit");
    let demands = vec![
        demand("005930", DemandReason::EntryNearCandidate, Some("s_a"), 500),
        demand("000660", DemandReason::EntryNearCandidate, Some("s_b"), 500),
    ];
    let allocation = allocator.allocate(&demands, 1_000).expect("allocates");

    assert_eq!(subscribed(&allocation), vec!["000660"]);
    assert_eq!(
        rejected(&allocation),
        vec![("005930".to_string(), RejectReason::LimitExceeded)]
    );
}

/// Inside one rank, the earlier claim wins before the id is consulted.
#[test]
fn earlier_request_outranks_a_later_one_at_the_same_rank() {
    let mut allocator = Allocator::new(1, COOLDOWN_NS).expect("valid limit");
    let demands = vec![
        demand("000660", DemandReason::EntryNearCandidate, Some("s_a"), 900),
        demand("005930", DemandReason::EntryNearCandidate, Some("s_b"), 100),
    ];
    let allocation = allocator.allocate(&demands, 1_000).expect("allocates");

    assert_eq!(subscribed(&allocation), vec!["005930"]);
}

/// A restored allocator reproduces the next cycle exactly.
#[test]
fn snapshot_restore_reproduces_the_next_cycle() {
    let mut live = Allocator::new(2, COOLDOWN_NS).expect("valid limit");
    let candidates = vec![
        demand("051910", DemandReason::EntryNearCandidate, Some("s_e"), 100),
        demand("207940", DemandReason::EntryNearCandidate, Some("s_f"), 110),
    ];
    live.allocate(&candidates, 1_000).expect("allocates");
    let mut pressured = candidates.clone();
    pressured.push(demand(
        "000660",
        DemandReason::OpenPosition,
        Some("s_a"),
        1_500,
    ));
    live.allocate(&pressured, 2_000).expect("allocates");

    let bytes = live.snapshot().expect("serializable");
    let mut restored = Allocator::restore(&bytes).expect("round trip");

    assert_eq!(restored.limit(), live.limit());
    assert_eq!(restored.cooldown_ns(), live.cooldown_ns());
    assert_eq!(restored.subscribed_ids(), live.subscribed_ids());
    assert_eq!(
        restored.cooldown_until(&id("207940")),
        live.cooldown_until(&id("207940"))
    );
    assert_eq!(
        restored.last_evicted_at(&id("207940")),
        live.last_evicted_at(&id("207940"))
    );
    assert_eq!(
        restored.subscribed_at(&id("051910")),
        live.subscribed_at(&id("051910")),
        "an uninterrupted subscription keeps the instant it started"
    );

    let next_live = live.allocate(&pressured, 2_500).expect("allocates");
    let next_restored = restored.allocate(&pressured, 2_500).expect("allocates");
    assert_eq!(next_live, next_restored);
    assert_eq!(
        rejected(&next_restored),
        vec![("207940".to_string(), RejectReason::Cooldown)],
        "the restored cooldown still decides"
    );
}

/// Every refusal `Allocator::restore` owns, one case each.
#[test]
fn restore_refuses_a_corrupt_snapshot() {
    let mut allocator = Allocator::new(2, COOLDOWN_NS).expect("valid limit");
    allocator
        .allocate(
            &[
                demand("000660", DemandReason::OpenPosition, Some("s_a"), 100),
                demand("005930", DemandReason::OpenPosition, Some("s_b"), 110),
                demand("035420", DemandReason::PendingOrder, Some("s_c"), 120),
            ],
            1_000,
        )
        .expect("allocates");
    let bytes = allocator.snapshot().expect("serializable");
    assert!(
        Allocator::restore(&bytes).is_ok(),
        "the baseline snapshot must restore"
    );

    let corrupt = |mutate: &dyn Fn(&mut serde_json::Value)| -> FeedError {
        let mut wire: serde_json::Value = serde_json::from_slice(&bytes).expect("valid json");
        mutate(&mut wire);
        Allocator::restore(&serde_json::to_vec(&wire).expect("serializable"))
            .expect_err("must be refused")
    };

    assert!(matches!(
        Allocator::restore(b"{not json"),
        Err(FeedError::AllocatorStateCorrupt(_))
    ));
    assert!(matches!(
        corrupt(&|wire| wire["version"] = serde_json::json!(99)),
        FeedError::AllocatorStateCorrupt(_)
    ));
    assert!(matches!(
        corrupt(&|wire| wire["limit"] = serde_json::json!(0)),
        FeedError::AllocatorStateCorrupt(_)
    ));
    assert!(matches!(
        corrupt(&|wire| wire["cooldown_ns"] = serde_json::json!(-1)),
        FeedError::AllocatorStateCorrupt(_)
    ));
    assert!(matches!(
        corrupt(&|wire| wire["limit"] = serde_json::json!(1)),
        FeedError::AllocatorStateCorrupt(_)
    ));
    assert!(
        matches!(
            corrupt(&|wire| wire["held"][0]["rank"] = serde_json::json!(4)),
            FeedError::AllocatorStateCorrupt(_)
        ),
        "a rank that disagrees with its reason is tampering, not a hint"
    );
    assert!(matches!(
        corrupt(&|wire| {
            let first = wire["held"][0].clone();
            wire["held"] = serde_json::json!([first.clone(), first]);
        }),
        FeedError::AllocatorStateCorrupt(_)
    ));
    assert!(matches!(
        corrupt(&|wire| wire["clock_ns"] = serde_json::Value::Null),
        FeedError::AllocatorStateCorrupt(_)
    ));
    assert!(
        matches!(
            corrupt(&|wire| wire["clock_ns"] = serde_json::json!(0)),
            FeedError::AllocatorStateCorrupt(_)
        ),
        "a clock behind the state it describes cannot age it"
    );
    assert!(
        matches!(
            corrupt(&|wire| wire["unexpected"] = serde_json::json!(true)),
            FeedError::AllocatorStateCorrupt(_)
        ),
        "an unknown field means the writer and the reader disagree"
    );
}

/// Cooldown-side refusals of `Allocator::restore`.
#[test]
fn restore_refuses_a_corrupt_cooldown_table() {
    let mut allocator = Allocator::new(1, COOLDOWN_NS).expect("valid limit");
    let candidate = demand("051910", DemandReason::EntryNearCandidate, Some("s_e"), 100);
    allocator
        .allocate(std::slice::from_ref(&candidate), 1_000)
        .expect("allocates");
    allocator
        .allocate(
            &[
                candidate,
                demand("000660", DemandReason::OpenPosition, Some("s_a"), 1_500),
            ],
            2_000,
        )
        .expect("allocates");
    let bytes = allocator.snapshot().expect("serializable");
    assert!(Allocator::restore(&bytes).is_ok());

    let corrupt = |mutate: &dyn Fn(&mut serde_json::Value)| -> FeedError {
        let mut wire: serde_json::Value = serde_json::from_slice(&bytes).expect("valid json");
        mutate(&mut wire);
        Allocator::restore(&serde_json::to_vec(&wire).expect("serializable"))
            .expect_err("must be refused")
    };

    assert!(matches!(
        corrupt(&|wire| wire["cooldowns"][0]["evicted_rank"] = serde_json::json!(0)),
        FeedError::AllocatorStateCorrupt(_)
    ));
    assert!(matches!(
        corrupt(&|wire| wire["cooldowns"][0]["evicted_rank"] = serde_json::json!(9)),
        FeedError::AllocatorStateCorrupt(_)
    ));
    assert!(matches!(
        corrupt(&|wire| wire["cooldowns"][0]["cooldown_until_ns"] = serde_json::json!(0)),
        FeedError::AllocatorStateCorrupt(_)
    ));
    assert!(matches!(
        corrupt(&|wire| {
            let first = wire["cooldowns"][0].clone();
            wire["cooldowns"] = serde_json::json!([first.clone(), first]);
        }),
        FeedError::AllocatorStateCorrupt(_)
    ));
    assert!(
        matches!(
            corrupt(&|wire| {
                let held = wire["held"][0]["instrument_id"].clone();
                wire["cooldowns"][0]["instrument_id"] = held;
            }),
            FeedError::AllocatorStateCorrupt(_)
        ),
        "an instrument cannot be subscribed and cooling at once"
    );
}

/// Construction and input refusals.
#[test]
fn impossible_inputs_are_refused() {
    assert!(matches!(Allocator::new(0, 0), Err(FeedError::InvalidLimit)));
    assert!(matches!(
        Allocator::new(4, -1),
        Err(FeedError::InvalidCooldown(-1))
    ));

    let mut allocator = Allocator::new(4, COOLDOWN_NS).expect("valid limit");
    assert!(matches!(
        allocator.allocate(
            &[demand(
                "000660",
                DemandReason::OpenPosition,
                Some("s_a"),
                2_000
            )],
            1_000
        ),
        Err(FeedError::DemandFromFuture { .. })
    ));
    assert!(matches!(
        allocator.allocate(
            &[demand(
                "000660",
                DemandReason::OpenPosition,
                Some("  "),
                100
            )],
            1_000
        ),
        Err(FeedError::BlankField("Demand::strategy_id"))
    ));
    assert!(
        allocator.subscribed_ids().is_empty(),
        "a refused cycle must not have touched the allocator"
    );

    allocator
        .allocate(&[], 5_000)
        .expect("empty cycle is legal");
    assert!(
        matches!(
            allocator.allocate(&[], 4_999),
            Err(FeedError::ClockWentBackward { .. })
        ),
        "cooldown windows are elapsed-time judgements; a backwards clock is refused"
    );
}

/// The contract strings and the priority ladder are part of the contract.
#[test]
fn contract_codes_and_ranks_are_stable() {
    assert_eq!(
        DemandReason::ALL.map(DemandReason::code),
        [
            "OPEN_POSITION",
            "PENDING_ORDER",
            "ENTRY_NEAR_CANDIDATE",
            "ON_DEMAND_UI",
            "SETUP_WATCH"
        ]
    );
    assert_eq!(DemandReason::ALL.map(DemandReason::rank), [1, 2, 3, 4, 5]);
    assert_eq!(
        DemandReason::ALL.map(DemandReason::is_trading),
        [true, true, true, false, false]
    );
    assert_eq!(
        DemandReason::ALL.map(DemandReason::is_protective),
        [true, true, false, false, false]
    );
    for gone in ["PENDING_ENTRY", "STARTER_ENTRY"] {
        assert!(DemandReason::from_code(gone).is_err(), "{gone}");
    }
    assert_eq!(
        DemandReason::from_code("ON_DEMAND_UI").expect("known code"),
        DemandReason::OnDemandUi
    );
    assert!(matches!(
        DemandReason::from_code("HOT"),
        Err(FeedError::UnknownCode(_))
    ));
    assert_eq!(
        EvictReason::ALL.map(EvictReason::code),
        ["LIMIT_PRESSURE", "DEMAND_CLEARED"]
    );
    assert_eq!(
        RejectReason::ALL.map(RejectReason::code),
        ["LIMIT_EXCEEDED", "LIMIT_RESERVED_FOR_TRADING", "COOLDOWN"]
    );
    assert_eq!(KIS_WS_SUBSCRIPTION_CAP_DEFAULT, 40);
}

// --- wire-unit accounting (GPT-AUTO-CHECK-0002 P0) -------------------------

/// A KIS KR instrument is three subscriptions, so the cap of 40 holds 13 of
/// them and one wire unit is left over. Counting instruments instead would open
/// 120 subscriptions against a 40-subscription connection.
#[test]
fn kr_weight_three_fills_the_forty_unit_cap_with_thirteen_instruments() {
    let mut allocator =
        Allocator::new(KIS_WS_SUBSCRIPTION_CAP_DEFAULT, COOLDOWN_NS).expect("valid limit");
    let demands: Vec<Demand> = (0..20)
        .map(|index| {
            weighted(
                &format!("{:06}", index * 10),
                DemandReason::EntryNearCandidate,
                Some("s_a"),
                100 + i64::from(index),
                3,
            )
        })
        .collect();

    let allocation = allocator.allocate(&demands, 1_000).expect("allocates");
    assert_eq!(allocation.subscribed.len(), 13, "13 x 3 = 39 of 40 units");
    assert_eq!(allocation.granted_weight(), 39);
    assert!(allocation.granted_weight() <= allocator.limit());
    assert_eq!(allocation.rejected.len(), 7);
    assert!(
        allocation
            .rejected
            .iter()
            .all(|rejection| rejection.reason == RejectReason::LimitExceeded)
    );
}

/// US instruments cost two, so the same cap holds twenty of them.
#[test]
fn us_weight_two_fills_the_same_cap_with_twenty_instruments() {
    let mut allocator =
        Allocator::new(KIS_WS_SUBSCRIPTION_CAP_DEFAULT, COOLDOWN_NS).expect("valid limit");
    let demands: Vec<Demand> = (0..25)
        .map(|index| {
            weighted(
                &format!("SYM{index:03}"),
                DemandReason::EntryNearCandidate,
                Some("s_a"),
                100 + i64::from(index),
                2,
            )
        })
        .collect();

    let allocation = allocator.allocate(&demands, 1_000).expect("allocates");
    assert_eq!(allocation.subscribed.len(), 20);
    assert_eq!(allocation.granted_weight(), 40);
}

/// One wire unit cannot carry a three-unit instrument, and the protective claim
/// that fails to fit is a capacity breach measured in wire units — not a
/// provider refusal discovered on the socket.
#[test]
fn a_three_unit_instrument_does_not_fit_a_one_unit_cap() {
    let mut allocator = Allocator::new(1, COOLDOWN_NS).expect("valid limit");
    let allocation = allocator
        .allocate(
            &[weighted(
                "005930",
                DemandReason::OpenPosition,
                Some("s_a"),
                100,
                3,
            )],
            1_000,
        )
        .expect("allocates");

    assert!(allocation.subscribed.is_empty());
    assert_eq!(allocation.granted_weight(), 0);
    let breach = allocation
        .capacity_breach
        .as_ref()
        .expect("capital at risk with no feed");
    assert_eq!(breach.needed, 3, "wire units, not instruments");
    assert_eq!(breach.limit, 1);
    assert_eq!(breach.unsubscribed, vec![id("005930")]);
}

/// A refused heavy claim does not let a lighter, weaker one jump the queue.
#[test]
fn a_lighter_weaker_claim_does_not_pack_in_behind_a_refused_one() {
    let mut allocator = Allocator::new(3, COOLDOWN_NS).expect("valid limit");
    let allocation = allocator
        .allocate(
            &[
                weighted("000660", DemandReason::OpenPosition, Some("s_a"), 100, 2),
                weighted("005930", DemandReason::PendingOrder, Some("s_b"), 110, 2),
                weighted(
                    "035420",
                    DemandReason::EntryNearCandidate,
                    Some("s_c"),
                    120,
                    1,
                ),
            ],
            1_000,
        )
        .expect("allocates");

    assert_eq!(subscribed(&allocation), vec!["000660".to_string()]);
    assert_eq!(allocation.granted_weight(), 2);
    assert_eq!(
        rejected(&allocation),
        vec![
            ("005930".to_string(), RejectReason::LimitExceeded),
            ("035420".to_string(), RejectReason::LimitExceeded),
        ],
        "the spare unit stays unused rather than serving the weakest claim"
    );
}

/// Several strategies wanting one instrument still cost one instrument's worth
/// of wire.
#[test]
fn shared_instrument_costs_its_weight_once() {
    let mut allocator = Allocator::new(3, COOLDOWN_NS).expect("valid limit");
    let allocation = allocator
        .allocate(
            &[
                weighted("005930", DemandReason::OpenPosition, Some("s_a"), 100, 3),
                weighted("005930", DemandReason::PendingOrder, Some("s_b"), 105, 3),
                weighted("005930", DemandReason::OnDemandUi, None, 110, 3),
            ],
            1_000,
        )
        .expect("allocates");
    assert_eq!(allocation.subscribed.len(), 1);
    assert_eq!(allocation.granted_weight(), 3);
    assert_eq!(allocation.subscribed[0].weight, 3);
    assert!(allocation.capacity_breach.is_none());
}

/// The wire cost belongs to the instrument; two callers disagreeing about it is
/// a bug, not something to resolve by taking the larger.
#[test]
fn contradictory_weights_are_refused() {
    let mut allocator = Allocator::new(8, COOLDOWN_NS).expect("valid limit");
    assert!(matches!(
        allocator.allocate(
            &[
                weighted("005930", DemandReason::OpenPosition, Some("s_a"), 100, 3),
                weighted("005930", DemandReason::PendingOrder, Some("s_b"), 105, 2),
            ],
            1_000
        ),
        Err(FeedError::ConflictingDemandWeight { .. })
    ));
    assert!(matches!(
        allocator.allocate(
            &[weighted(
                "005930",
                DemandReason::OpenPosition,
                Some("s_a"),
                100,
                0
            )],
            1_000
        ),
        Err(FeedError::InvalidWeight { .. })
    ));
    assert!(
        allocator.subscribed_ids().is_empty(),
        "a refused cycle must not have touched the allocator"
    );
}

/// The weight survives a restart: a restored allocator knows the connection is
/// already carrying three subscriptions, not one.
#[test]
fn weight_round_trips_through_a_snapshot() {
    let mut allocator = Allocator::new(4, COOLDOWN_NS).expect("valid limit");
    allocator
        .allocate(
            &[weighted(
                "005930",
                DemandReason::OpenPosition,
                Some("s_a"),
                100,
                3,
            )],
            1_000,
        )
        .expect("allocates");
    let bytes = allocator.snapshot().expect("serializable");
    let mut restored = Allocator::restore(&bytes).expect("round trip");

    let next = restored
        .allocate(
            &[
                weighted("005930", DemandReason::OpenPosition, Some("s_a"), 100, 3),
                weighted("000660", DemandReason::OpenPosition, Some("s_b"), 110, 3),
            ],
            2_000,
        )
        .expect("allocates");
    assert_eq!(
        next.granted_weight(),
        3,
        "4 units cannot carry two KR instruments"
    );
    assert!(next.capacity_breach.is_some());

    // A snapshot whose held weights exceed the limit is corrupt, not clamped.
    let mut wire: serde_json::Value = serde_json::from_slice(&bytes).expect("valid json");
    wire["limit"] = serde_json::json!(2);
    assert!(matches!(
        Allocator::restore(&serde_json::to_vec(&wire).expect("serializable")),
        Err(FeedError::AllocatorStateCorrupt(_))
    ));

    let mut wire: serde_json::Value = serde_json::from_slice(&bytes).expect("valid json");
    wire["held"][0]["weight"] = serde_json::json!(0);
    assert!(matches!(
        Allocator::restore(&serde_json::to_vec(&wire).expect("serializable")),
        Err(FeedError::AllocatorStateCorrupt(_))
    ));
}

/// S8 E-5b: a snapshot says which [`IdScheme`] its held set is keyed by, and a
/// snapshot from the other scheme is refused rather than reinterpreted.
///
/// The failure this prevents is silent: the allocator never parses an
/// instrument id, so a raw-symbol snapshot restored into a canonical-id process
/// would load cleanly and then hold subscriptions on `005930` while every
/// demand names `KR-000000001` — capital unwatched with no error anywhere.
#[test]
fn snapshots_carry_their_id_scheme_and_refuse_the_other_one() {
    let mut raw = Allocator::new(12, 0).expect("allocator");
    assert_eq!(raw.id_scheme(), IdScheme::Raw, "raw is today's default");
    raw.allocate(
        &[weighted(
            "005930",
            DemandReason::OpenPosition,
            Some("s"),
            100,
            3,
        )],
        1_000,
    )
    .expect("allocates");
    let raw_bytes = raw.snapshot().expect("serializable");

    let mut canonical = Allocator::with_id_scheme(12, 0, IdScheme::Canonical).expect("allocator");
    assert_eq!(canonical.id_scheme(), IdScheme::Canonical);
    canonical
        .allocate(
            &[weighted(
                "KR-000000001",
                DemandReason::OpenPosition,
                Some("s"),
                100,
                3,
            )],
            1_000,
        )
        .expect("allocates");
    let canonical_bytes = canonical.snapshot().expect("serializable");

    // Each scheme round-trips into its own process.
    assert_eq!(
        Allocator::restore(&raw_bytes)
            .expect("round trip")
            .id_scheme(),
        IdScheme::Raw
    );
    assert_eq!(
        Allocator::restore_as(&canonical_bytes, IdScheme::Canonical)
            .expect("round trip")
            .id_scheme(),
        IdScheme::Canonical
    );

    // Crossed over, neither is readable.
    for (bytes, expected) in [
        (&raw_bytes, IdScheme::Canonical),
        (&canonical_bytes, IdScheme::Raw),
    ] {
        let err = Allocator::restore_as(bytes, expected)
            .expect_err("a foreign id scheme must be refused");
        match err {
            FeedError::AllocatorStateCorrupt(detail) => {
                assert!(detail.contains("id"), "{detail}");
            }
            other => panic!("{other:?}"),
        }
    }

    // The version moved with the field: a v2 snapshot cannot be reinterpreted
    // as a v3 one that merely forgot to say which ids it holds — nor a v3 one,
    // whose ranks 3 and 4 name other reasons since PENDING_ENTRY, as a v4, nor
    // a v4 one, whose ranks 4 and 5 name other reasons since STARTER_ENTRY, nor a v5 one written
    // before SETUP_WATCH's rank 7 existed, nor a v6 one whose ranks 3 to 7 moved when
    // PENDING_ENTRY and STARTER_ENTRY left (FIX-1021).
    assert_eq!(stock_feed::alloc::SNAPSHOT_VERSION, 7);
    for old in [2, 3, 4, 5, 6] {
        let mut wire: serde_json::Value = serde_json::from_slice(&raw_bytes).expect("valid json");
        wire["version"] = serde_json::json!(old);
        assert!(matches!(
            Allocator::restore(&serde_json::to_vec(&wire).expect("serializable")),
            Err(FeedError::AllocatorStateCorrupt(_))
        ));
    }
    // And an unknown scheme name is not a default.
    let mut wire: serde_json::Value = serde_json::from_slice(&raw_bytes).expect("valid json");
    wire["id_scheme"] = serde_json::json!("opaque");
    assert!(matches!(
        Allocator::restore(&serde_json::to_vec(&wire).expect("serializable")),
        Err(FeedError::AllocatorStateCorrupt(_))
    ));
    assert_eq!(IdScheme::ALL.map(IdScheme::code), ["raw", "canonical"]);
}

/// A demand of rank ENTRY_NEAR with a stated urgency (lower = nearer).
fn urgent(symbol: &str, at: i64, urgency: u64) -> Demand {
    Demand {
        urgency,
        ..demand(symbol, DemandReason::EntryNearCandidate, Some("S04"), at)
    }
}

/// Inside one rank a stated urgency orders the claims ahead of their FIFO;
/// an incumbent keeps its slot until a challenger is more urgent by more than
/// the margin, and a demand that states none keeps the old order exactly.
#[test]
fn urgency_orders_a_rank_and_hysteresis_keeps_the_incumbent() {
    // Two slots, three candidates raised at the same instant: without an
    // urgency the codes decide ("A", "B").
    let mut plain = Allocator::new(2, COOLDOWN_NS).expect("allocator");
    let first = plain
        .allocate(
            &[
                demand("C", DemandReason::EntryNearCandidate, Some("S04"), 0),
                demand("B", DemandReason::EntryNearCandidate, Some("S04"), 0),
                demand("A", DemandReason::EntryNearCandidate, Some("S04"), 0),
            ],
            10,
        )
        .expect("allocation");
    assert_eq!(subscribed(&first), ["A", "B"]);

    // Stated urgency: "C" is nearest, then "A"; "B" is far.
    let mut alloc = Allocator::new(2, COOLDOWN_NS)
        .expect("allocator")
        .with_hysteresis(50);
    let cycle = alloc
        .allocate(
            &[
                urgent("A", 0, 200),
                urgent("B", 0, 900),
                urgent("C", 0, 100),
            ],
            10,
        )
        .expect("allocation");
    assert_eq!(subscribed(&cycle), ["C", "A"]);
    assert_eq!(
        rejected(&cycle),
        [("B".to_string(), RejectReason::LimitExceeded)]
    );

    // "B" comes closer than "A", but by less than the margin: "A" holds.
    let cycle = alloc
        .allocate(
            &[
                urgent("A", 0, 200),
                urgent("B", 0, 160),
                urgent("C", 0, 100),
            ],
            20,
        )
        .expect("allocation");
    assert_eq!(subscribed(&cycle), ["C", "A"]);

    // By more than the margin: "B" takes the slot and "A" is evicted under
    // limit pressure (its cooldown then keeps it from flapping straight back).
    let cycle = alloc
        .allocate(
            &[
                urgent("A", 0, 200),
                urgent("B", 0, 140),
                urgent("C", 0, 100),
            ],
            30,
        )
        .expect("allocation");
    assert_eq!(subscribed(&cycle), ["C", "B"]);
    assert_eq!(cycle.evicted.len(), 1);
    assert_eq!(cycle.evicted[0].instrument_id.to_string(), "A");
    assert_eq!(cycle.evicted[0].reason, EvictReason::LimitPressure);

    // A protective claim still outranks every urgency.
    let cycle = alloc
        .allocate(
            &[
                urgent("A", 0, 0),
                urgent("B", 0, 140),
                urgent("C", 0, 100),
                demand("P", DemandReason::OpenPosition, Some("S04"), 25),
            ],
            40,
        )
        .expect("allocation");
    assert_eq!(subscribed(&cycle)[0], "P");
}

// --- FIX-1021 §2-5: positions and orders, then the distance to `E` ------------

/// A candidate claim stating its distance to `E` in thousandths of an ATR as
/// its urgency, on the socket only within one ATR (what `hot_demand` states).
fn near(symbol: &str, milli: u64) -> Demand {
    Demand {
        urgency: milli,
        socket: milli <= 1_000,
        ..demand(symbol, DemandReason::EntryNearCandidate, Some("S03S"), 0)
    }
}

/// A held name: the trade feed and the ten-level book (two wire units).
fn held(symbol: &str) -> Demand {
    weighted(symbol, DemandReason::OpenPosition, Some("S03S"), 0, 2)
}

/// FIX-1021 A7 (10-21 KR: 555 claims on ~403 names, the socket's 80 units):
/// 400 candidates of which 60 are within one ATR of `E`, and 5 held names.
/// The socket carries the 5 held names (book + trade, two units each) and the
/// 60 within one ATR (trade only, one unit each) — 70 units; none beyond one
/// ATR takes a slot, and those are REST only: neither refused nor degraded.
/// With 100 within one ATR the 70 nearest fill the 80 units exactly and the
/// 30 farther ones inside the band wait `LIMIT_EXCEEDED`, degraded.
#[test]
fn the_socket_is_the_held_names_then_the_nearest_within_one_atr() {
    const LIMIT: usize = 80;
    let build = |within: u64| -> Vec<Demand> {
        let mut demands: Vec<Demand> = (0..5).map(|i| held(&format!("H{i}"))).collect();
        for i in 0..400_u64 {
            // Inside the band: 10, 20, … milli-ATR; beyond it: 1,010 and up.
            let milli = if i < within {
                10 + i * 990 / within
            } else {
                1_010 + i
            };
            demands.push(near(&format!("C{i:03}"), milli));
        }
        demands
    };
    let mut alloc = Allocator::new(LIMIT, COOLDOWN_NS)
        .expect("allocator")
        .with_hysteresis(50);
    let cycle = alloc.allocate(&build(60), 10).expect("allocation");
    let granted = subscribed(&cycle);
    assert_eq!(granted.len(), 65, "{granted:?}");
    assert_eq!(&granted[..5], ["H0", "H1", "H2", "H3", "H4"], "held first");
    assert!(
        granted[5..]
            .iter()
            .all(|id| id[1..].parse::<u64>().expect("index") < 60),
        "only names within one ATR: {granted:?}"
    );
    assert_eq!(cycle.granted_weight(), 70);
    assert_eq!(cycle.rest_only.len(), 340, "beyond one ATR: REST only");
    assert!(cycle.rejected.is_empty(), "{:?}", cycle.rejected);
    assert!(cycle.degraded.is_empty(), "REST by design is not degraded");
    assert_eq!(cycle.capacity_breach, None);

    let mut alloc = Allocator::new(LIMIT, COOLDOWN_NS)
        .expect("allocator")
        .with_hysteresis(50);
    let cycle = alloc.allocate(&build(100), 10).expect("allocation");
    let granted = subscribed(&cycle);
    assert_eq!(granted.len(), 75);
    assert_eq!(cycle.granted_weight(), LIMIT);
    let nearest: Vec<String> = (0..70).map(|i| format!("C{i:03}")).collect();
    assert_eq!(&granted[5..], nearest.as_slice(), "nearest first");
    assert_eq!(cycle.rest_only.len(), 300);
    assert_eq!(cycle.rejected.len(), 30);
    assert!(
        cycle
            .rejected
            .iter()
            .all(|rejection| rejection.reason == RejectReason::LimitExceeded)
    );
    assert_eq!(degraded(&cycle).len(), 30);
}

/// A name moving from 1.2 ATR to 0.4 ATR of `E` takes the slot of the farthest
/// one on a full socket (cooled against its own rank as any eviction is); at
/// 1.2 ATR it was REST only. A held slot whose name drifts beyond one ATR is
/// released as cleared, with no cooldown, so it comes straight back when it
/// returns.
#[test]
fn a_name_coming_within_reach_takes_the_slot_of_the_farthest() {
    let mut demands: Vec<Demand> = (0..5).map(|i| held(&format!("H{i}"))).collect();
    // 70 names in the band, 100 … 790 milli-ATR: the socket is full.
    demands.extend((0..70_u64).map(|i| near(&format!("C{i:02}"), 100 + i * 10)));
    let mut alloc = Allocator::new(80, 1_000_000)
        .expect("allocator")
        .with_hysteresis(50);
    let mut far = demands.clone();
    far.push(near("X", 1_200));
    let cycle = alloc.allocate(&far, 10).expect("allocation");
    assert_eq!(cycle.granted_weight(), 80);
    assert_eq!(cycle.rest_only, [id("X")]);

    let mut close = demands.clone();
    close.push(near("X", 400));
    let cycle = alloc.allocate(&close, 20).expect("allocation");
    assert!(subscribed(&cycle).contains(&"X".to_string()));
    assert_eq!(
        evicted(&cycle),
        [("C69".to_string(), EvictReason::LimitPressure)],
        "the farthest gives way"
    );
    assert!(alloc.cooldown_until(&id("C69")).is_some());
    assert!(cycle.rest_only.is_empty());

    // "C00" drifts to 1.5 ATR: released, not cooled.
    let mut drift = close.clone();
    drift[5] = near("C00", 1_500);
    let cycle = alloc.allocate(&drift, 30).expect("allocation");
    assert_eq!(cycle.rest_only, [id("C00")]);
    assert!(
        evicted(&cycle).contains(&("C00".to_string(), EvictReason::DemandCleared)),
        "{:?}",
        cycle.evicted
    );
    assert_eq!(alloc.cooldown_until(&id("C00")), None);
    assert!(!degraded(&cycle).contains(&"C00".to_string()));
}

/// A lot on a name keeps it on the socket whatever its candidates' distance:
/// one eligible demand makes the instrument eligible, and a protective claim
/// is never REST only.
#[test]
fn a_protective_claim_is_never_rest_only() {
    let mut alloc = Allocator::new(4, COOLDOWN_NS).expect("allocator");
    let cycle = alloc
        .allocate(
            &[
                Demand {
                    socket: false,
                    ..weighted("P", DemandReason::OpenPosition, Some("S04"), 0, 2)
                },
                Demand {
                    weight: 2,
                    ..near("P", 5_000)
                },
                Demand {
                    socket: false,
                    ..demand("O", DemandReason::PendingOrder, Some("S04"), 0)
                },
                near("F", 3_000),
            ],
            10,
        )
        .expect("allocation");
    assert_eq!(subscribed(&cycle), ["P", "O"]);
    assert_eq!(cycle.rest_only, [id("F")]);
}

/// A v6 snapshot (before `PENDING_ENTRY` and `STARTER_ENTRY` left the ranks) is
/// refused, never reread: the restarted caller allocates afresh, and its first
/// cycle grants what the demands ask for.
#[test]
fn a_v6_snapshot_is_refused_and_the_restart_allocates_afresh() {
    let demands = [
        demand("P", DemandReason::OpenPosition, Some("S04"), 1),
        near("N", 100),
        demand("UI", DemandReason::OnDemandUi, None, 2),
    ];
    let mut before = Allocator::new(3, COOLDOWN_NS).expect("allocator");
    let held = before.allocate(&demands, 10).expect("allocation");
    let mut wire: serde_json::Value =
        serde_json::from_slice(&before.snapshot().expect("snapshot")).expect("json");
    wire["version"] = serde_json::json!(6);
    match Allocator::restore(&serde_json::to_vec(&wire).expect("bytes")) {
        Err(FeedError::AllocatorStateCorrupt(detail)) => {
            assert!(
                detail.contains(&format!(
                    "version 6 is not {}",
                    stock_feed::alloc::SNAPSHOT_VERSION
                )),
                "{detail}"
            );
        }
        other => panic!("a v6 snapshot must be refused: {other:?}"),
    }
    let mut fresh = Allocator::new(3, COOLDOWN_NS).expect("allocator");
    let again = fresh.allocate(&demands, 20).expect("allocation");
    assert_eq!(subscribed(&again), subscribed(&held));
    assert_eq!(subscribed(&again), ["P", "N", "UI"]);
}
