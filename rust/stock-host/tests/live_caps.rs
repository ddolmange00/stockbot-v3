//! A live account's day of new risk as the runtime measures it for its declared daily cap
//! (`HostService::live_new_risk_today`, `execution::live_caps`; `plan/impl/STAGE-BOUNDARIES.md`
//! §9-1, lead 6e 2026-10-14): every live `BUY` it handed off on the KST trade date, at its plan's
//! reservation price for a `MARKET` order — the Toss venue's measure.

#[path = "support/world.rs"]
mod world;

use stock_domain::exec_mode::ExecutionMode;
use stock_position::{Purpose, Side};
use world::*;

const DAY: i64 = 86_400_000_000_000;

/// Hands off one `BUY` of `shares` of the fixture account in `mode`.
fn buy(world: &mut World, intent: &str, shares: i64, mode: ExecutionMode, seq: u64) {
    let revision = world.account_revision(ACCOUNT_KR);
    world
        .submit_as(
            plan(
                "W01",
                intent,
                &format!("lot-{intent}"),
                &kr(),
                Side::Buy,
                shares,
                Purpose::Add,
                revision,
                0,
                seq,
            ),
            mode,
        )
        .unwrap();
    world.pump();
}

/// Two live `MARKET` BUYs handed off today, 10 and 5 shares at the reservation price 1 000, are
/// 15 000 of the day's new risk; a Shadow `BUY` of the same account is none of it. Neither has
/// left yet (nothing drives them here), so on the next KST trade date they still count — a `BUY`
/// that has not left counts on the day of the reading, since it can only leave then or later,
/// and once it leaves it is its send's day's (G3 8th A-2, carry-over 4; the send-dated days are
/// `live_execution.rs` `a_live_buys_day_is_its_sends_across_kst_midnight`).
#[test]
fn the_days_live_new_risk_is_every_live_buy_handed_off_that_day() {
    let lease = stock_domain::sqlite::LeasePolicy::new(4 * DAY, 2 * DAY, 5_000).unwrap();
    let mut world = World::with_lease(lease);
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    world
        .runtime()
        .declare_live_accounts([ACCOUNT_KR.to_string()]);
    let now = world.tick();
    assert_eq!(
        world
            .runtime()
            .live_new_risk_today(ACCOUNT_KR, 0, now)
            .unwrap(),
        0
    );
    buy(&mut world, "l-one", 10, ExecutionMode::LimitedLive, 10);
    buy(&mut world, "l-two", 5, ExecutionMode::LimitedLive, 11);
    buy(&mut world, "s-one", 7, ExecutionMode::Shadow, 12);
    let now = world.tick();
    assert_eq!(
        world
            .runtime()
            .live_new_risk_today(ACCOUNT_KR, 0, now)
            .unwrap(),
        i128::from(15 * PRICE)
    );
    world.step += DAY;
    let tomorrow = world.tick();
    assert_eq!(
        world
            .runtime()
            .live_new_risk_today(ACCOUNT_KR, 0, tomorrow)
            .unwrap(),
        i128::from(15 * PRICE),
        "another KST trade date: the two BUYs that have not left may still leave on it"
    );
}
