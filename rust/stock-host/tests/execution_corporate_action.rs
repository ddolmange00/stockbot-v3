//! A capital action on the runtime's execution lots (`plan/LIVE.md` LIVE-12), through the
//! public `HostService` seam: the lot book re-bases by the share factor, the open position
//! row takes the new quantity and average, capital is unchanged (no fraction here) and the
//! action is recorded once; a live order on the pair refuses it, writing nothing.

#[path = "support/world.rs"]
mod world;

use std::collections::BTreeMap;
use std::sync::Arc;

use stock_domain::canonical::{CorporateActionRow, corporate_actions_batch};
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_execution::corporate::CaSettlementProfile;
use stock_execution::{ApprovalEvidence, BrokerVenue, OrderEvent, OrderIntent, OrderRecord};
use stock_host::execution::share_actions::AccountSettlement;
use stock_host::execution::{
    BrokerAdapter, BrokerCancelOutcome, BrokerSubmitOutcome, CrashPoint, LotActionOutcome,
    VenueDeny,
};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_position::{FillId, OrderId, Purpose, QtyFactor, Side};
use stock_runtime::lifecycle::ServiceKind as K;
use stock_symbol::arrow_io::{self, CommitLedger};
use stock_symbol::{Alias, EventKind, ListingEvent, NewListingEvent, SymbolMaster, Venue};
use world::*;

const ACTION: &str = "kis_ksd:split:005930:e0";

fn split() -> QtyFactor {
    QtyFactor::new(2, 1).unwrap()
}

/// 10 shares bought and filled whole, then a 2:1 split: 20 shares at half the average,
/// the money untouched, one recorded action; the same action again writes nothing.
#[test]
fn a_split_rebases_the_lot_and_the_position_row_once() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit(plan(
            "W01",
            "i-buy",
            "lot-1",
            &kr(),
            Side::Buy,
            10,
            Purpose::Add,
            revision,
            0,
            10,
        ))
        .unwrap();
    world.pump();
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![
        OrderEvent::Ack,
        OrderEvent::Fill {
            fill_id: FillId::new("F-1").unwrap(),
            qty: qty(10),
            price: price(PRICE),
            fee: money(FEE),
        },
    ])]);
    world.drive(&id, &mut adapter).unwrap();
    world.pump();
    let before = world.account(ACCOUNT_KR);
    assert_eq!(world.local_qty(), 10);

    let now = world.tick();
    let outcome = world
        .runtime()
        .apply_corporate_action(
            ACCOUNT_KR,
            &instrument(),
            ACTION,
            0,
            "2026-10-12",
            split(),
            now.unix_ns,
        )
        .unwrap();
    assert_eq!(outcome, LotActionOutcome::Applied { lots: 1 });
    assert_eq!(world.local_qty(), 20);
    let avg: i64 = world
        .db(K::Runtime)
        .query_row(
            "SELECT avg_price_raw FROM open_positions WHERE account_id=?1",
            [ACCOUNT_KR],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(avg, PRICE / 2);
    let after = world.account(ACCOUNT_KR);
    assert_eq!(after.deployed, before.deployed, "the money the lot cost");
    assert_eq!(after.cash, before.cash);
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM execution_lot_actions"),
        1
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM execution_lot_events"),
        1,
        "the fill stays as the broker stated it"
    );

    let now = world.tick();
    let again = world
        .runtime()
        .apply_corporate_action(
            ACCOUNT_KR,
            &instrument(),
            ACTION,
            0,
            "2026-10-12",
            split(),
            now.unix_ns,
        )
        .unwrap();
    assert_eq!(again, LotActionOutcome::Replayed);
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM execution_lot_actions"),
        1
    );
    assert_eq!(world.local_qty(), 20);
}

/// A buy still working on the pair would straddle the ex-date: refused, nothing written.
#[test]
fn a_live_order_refuses_the_action() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit(plan(
            "W01",
            "i-buy",
            "lot-1",
            &kr(),
            Side::Buy,
            10,
            Purpose::Add,
            revision,
            0,
            10,
        ))
        .unwrap();
    world.pump();
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![
        OrderEvent::Ack,
        OrderEvent::Fill {
            fill_id: FillId::new("F-1").unwrap(),
            qty: qty(4),
            price: price(PRICE),
            fee: money(FEE),
        },
    ])]);
    world.drive(&id, &mut adapter).unwrap();
    world.pump();
    let now = world.tick();
    let outcome = world
        .runtime()
        .apply_corporate_action(
            ACCOUNT_KR,
            &instrument(),
            ACTION,
            0,
            "2026-10-12",
            split(),
            now.unix_ns,
        )
        .unwrap();
    assert!(
        matches!(outcome, LotActionOutcome::Refused(_)),
        "{outcome:?}"
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM execution_lot_actions"),
        0
    );
    assert_eq!(world.local_qty(), 4);
}

// ── execd: broker holdings reconciled across the lake's capital actions ─────

const DAY: i64 = 86_400_000_000_000;
/// KST midnight of 2023-11-16: the ex-date of every fixture action, the day after the
/// world's buy (`BASE_NS` is 2023-11-15 07:13 KST).
const EX_MIDNIGHT: i64 = 1_700_060_400_000_000_000;
/// 2023-11-16 as days since 1970-01-01.
const EX_DATE: i32 = 19_677;

/// One split row of the fixture's id: `ratio` new shares for old, public at
/// `known_ns`, correcting `supersedes`.
struct Stated {
    row_id: &'static str,
    ratio: (i64, i64),
    known_ns: i64,
    revision: u32,
    supersedes: Option<&'static str>,
}

/// A canonical lake at `root`: the symbol master lists the world's instrument on KRX
/// from a year before the buy, and `corporate_actions` holds `rows`.
fn ledger_lake(root: &std::path::Path, rows: &[Stated]) {
    ledger_lake_ex(root, rows, EX_DATE);
}

/// [`ledger_lake`] with the rows ex `ex_date` (days since 1970-01-01).
fn ledger_lake_ex(root: &std::path::Path, rows: &[Stated], ex_date: i32) {
    let from_ns = BASE_NS - 365 * DAY;
    let mut master = SymbolMaster::new();
    let id = master
        .mint(MarketId::Kr, "fixture", "fixture-rev")
        .expect("mint");
    let event = ListingEvent::new(NewListingEvent {
        event_id: "krx-005930".into(),
        revision: 0,
        kind: EventKind::Listed,
        instrument: id.clone(),
        provider_id: "kis".into(),
        alias: Alias::Venue {
            venue: Venue::Krx,
            provider_symbol: instrument().as_str().into(),
        },
        valid_from_ns: from_ns,
        valid_to_ns: None,
        source_id: "symbol-master-fixture".into(),
        source_revision: "universe-1".into(),
        occurred_at_ns: from_ns,
        available_at_ns: from_ns,
        ingested_at_ns: from_ns,
        supersedes: None,
    })
    .expect("listing");
    arrow_io::commit(&CommitLedger {
        root,
        market: MarketId::Kr,
        period: "2023",
        events: &[event],
        writer_id: "execution-corporate-action",
        source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
        expected_prev: 0,
    })
    .expect("symbol master committed");
    let source_revisions: Vec<String> = rows
        .iter()
        .map(|stated| format!("kis_ksd:fixture:{}", stated.revision))
        .collect();
    let batch_rows: Vec<CorporateActionRow<'_>> = rows
        .iter()
        .zip(&source_revisions)
        .map(|(stated, source_revision)| CorporateActionRow {
            action_row_id: stated.row_id,
            action_id: "kis_ksd:fixture",
            record_kind: "RAW_EVENT",
            instrument_id: id.as_str(),
            action_kind: "SPLIT",
            ex_date: Some(ex_date),
            record_date: None,
            pay_date: None,
            ratio_num: Some(stated.ratio.0),
            ratio_den: Some(stated.ratio.1),
            cash_amount_raw: None,
            cash_amount_scale: None,
            currency: None,
            announced_at_ns: None,
            effective_at_ns: None,
            available_at_ns: Some(stated.known_ns),
            available_date: None,
            availability_policy: "EXACT",
            ingested_at_ns: stated.known_ns,
            factor_price_num: None,
            factor_price_den: None,
            factor_qty_num: None,
            factor_qty_den: None,
            factor_policy_version: None,
            derived_from_action_id: None,
            source_id: "kis_ksd",
            source_revision: source_revision.as_str(),
            revision: stated.revision,
            supersedes: stated.supersedes,
            quality: "HEALTHY",
        })
        .collect();
    commit_partition(&CommitRequest {
        root,
        dataset: "corporate_actions",
        partition: "market=KR/period=2023",
        batches: &[corporate_actions_batch(&batch_rows).expect("batch")],
        schema_version: stock_lake::schema::CORPORATE_ACTIONS_V1,
        key_columns: &["action_row_id"],
        expected_prev: 0,
        writer_id: "execution-corporate-action",
        source_revisions: &["fixture".to_string()],
        heartbeat_rows: None,
    })
    .expect("corporate actions committed");
}

/// The plain 2:1 split, public the day before the buy.
fn split_row() -> Stated {
    Stated {
        row_id: "kis_ksd:fixture:r0",
        ratio: (2, 1),
        known_ns: BASE_NS - DAY,
        revision: 0,
        supersedes: None,
    }
}

/// A world whose execd reconciles across the ledger `rows` (a lease and heartbeat
/// interval that outlive the day the clock moves — a missed heartbeat is age over the
/// interval), with 10 shares bought and filled before the ex-date; the clock is then a
/// day on — past the ex-date's KST midnight. The lake drops after the world.
fn bought_across(rows: &[Stated]) -> (World, Temp) {
    let lake = Temp::new();
    ledger_lake(&lake.0, rows);
    let lease = stock_domain::sqlite::LeasePolicy::new(4 * DAY, 2 * DAY, 5_000);
    let mut world = World::with_lease(lease.unwrap());
    world
        .execd()
        .enable_share_actions(lake.0.clone(), BTreeMap::new());
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::filling("F-1");
    world.buy("W01", "i-buy", "lot-1", 10, &mut adapter, 10);
    assert_eq!(world.local_qty(), 10);
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM orders WHERE submitted_at_ns IS NOT NULL"
        ),
        1,
        "the buy's submission instant is what places it before the ex-date"
    );
    assert!(world.now().unix_ns < EX_MIDNIGHT);
    world.step += DAY;
    assert!(world.now().unix_ns > EX_MIDNIGHT);
    (world, lake)
}

/// The position-level finding the last reconcile wrote: (state, detail).
fn last_reconcile(world: &World) -> (String, String) {
    world
        .db(K::Execd)
        .query_row(
            "SELECT state, detail FROM execution_reconcile WHERE order_id IS NULL \
             ORDER BY opened_at_ns DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

/// The broker shows 20 after a 2:1 split of 10 bought before it: matched, and the
/// finding names the ledger row it was judged across.
#[test]
fn execd_matches_a_holding_the_split_doubled() {
    let (mut world, _lake) = bought_across(&[split_row()]);
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, 20, orders);
    let (state, detail) = last_reconcile(&world);
    assert_eq!(state, "MATCHED", "{detail}");
    assert!(detail.contains("kis_ksd:fixture:r0"), "{detail}");
    assert!(detail.contains("2023-11-16"), "{detail}");
}

/// The broker still shows 10: diverged (fail-closed), and the finding says the broker
/// has not re-based yet rather than reading as an unexplained divergence.
#[test]
fn execd_names_a_broker_that_has_not_rebased_yet() {
    let (mut world, _lake) = bought_across(&[split_row()]);
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, 10, orders);
    let (state, detail) = last_reconcile(&world);
    assert_eq!(state, "DIVERGED_UNKNOWN", "{detail}");
    assert!(detail.starts_with("CA_NOT_YET_REBASED"), "{detail}");
}

/// The 2:1 row corrected to 3:1 after the ex-date: the broker on 2:1 (20) is a skew
/// between the ledger revisions, diverged and named; the broker on 3:1 (30) matches.
#[test]
fn execd_names_a_holding_on_the_factor_before_its_correction() {
    let corrected = || {
        [
            split_row(),
            Stated {
                row_id: "kis_ksd:fixture:r1",
                ratio: (3, 1),
                known_ns: EX_MIDNIGHT + DAY / 4,
                revision: 1,
                supersedes: Some("kis_ksd:fixture:r0"),
            },
        ]
    };
    let (mut world, _lake) = bought_across(&corrected());
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, 20, orders);
    let (state, detail) = last_reconcile(&world);
    assert_eq!(state, "DIVERGED_UNKNOWN", "{detail}");
    assert!(detail.starts_with("CA_REVISION_SKEW"), "{detail}");
    assert!(detail.contains("kis_ksd:fixture:r1"), "{detail}");

    let (mut world, _lake) = bought_across(&corrected());
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, 30, orders);
    let (state, detail) = last_reconcile(&world);
    assert_eq!(state, "MATCHED", "{detail}");
}

/// Overwrites every committed `corporate_actions` file of the lake at `root` with bytes
/// that are not parquet.
fn spoil_ledger(root: &std::path::Path) {
    let mut corrupted = 0;
    let mut pending = vec![root.join("corporate_actions")];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|e| e == "parquet") {
                std::fs::write(&path, b"not a parquet file").unwrap();
                corrupted += 1;
            }
        }
    }
    assert!(corrupted > 0, "the committed ledger file");
}

/// A ledger whose committed file cannot be read: the holding is judged without capital
/// actions — the broker's post-split 20 diverges (fail-closed) and the finding says why.
#[test]
fn execd_fails_closed_on_an_unreadable_ledger() {
    let (mut world, lake) = bought_across(&[split_row()]);
    spoil_ledger(&lake.0);
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, 20, orders);
    let (state, detail) = last_reconcile(&world);
    assert_eq!(state, "DIVERGED_UNKNOWN", "{detail}");
    assert!(detail.starts_with("CA_LEDGER_UNREADABLE"), "{detail}");
}

// ── a paper contest account's settlement profile (readiness follow-up ⑥) ────

/// 2023-11-20, a Monday, as days since 1970-01-01: the ex-date of the paper fixture's
/// split. The session before it is Friday 11-17, across a weekend.
const MONDAY_EX_DATE: i32 = 19_681;
/// KST midnight of Friday 2023-11-17.
const FRIDAY_MIDNIGHT: i64 = EX_MIDNIGHT + DAY;

/// The world's account on the 2026 paper contest's profile, by a KR table open on the
/// weekdays of 2023-11 (no KR holiday that month).
fn paper_account() -> BTreeMap<String, AccountSettlement> {
    let date = |iso| chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d").unwrap();
    let (from, to) = (date("2023-11-01"), date("2023-11-30"));
    let open = from
        .iter_days()
        .take_while(|day| *day <= to)
        .filter(|day| {
            !matches!(
                chrono::Datelike::weekday(day),
                chrono::Weekday::Sat | chrono::Weekday::Sun
            )
        })
        .collect();
    let calendar = stock_data::calendar::TradingDaySet::kr(open, (from, to), "fixture").unwrap();
    BTreeMap::from([(
        ACCOUNT_KR.to_string(),
        AccountSettlement {
            profile: CaSettlementProfile::KisPaperContest2026,
            calendar: Arc::new(calendar),
        },
    )])
}

/// A world whose execd reconciles across the plain 2:1 split ex Monday 2023-11-20 on
/// `settlements`, with 10 shares bought and filled Wednesday; the clock is then Saturday
/// 07:13 KST — past Friday's midnight, before Monday's (a lease and heartbeat interval
/// that outlive the three days the clock moves).
fn bought_before_a_weekend(settlements: BTreeMap<String, AccountSettlement>) -> (World, Temp) {
    let lake = Temp::new();
    ledger_lake_ex(&lake.0, &[split_row()], MONDAY_EX_DATE);
    let lease = stock_domain::sqlite::LeasePolicy::new(8 * DAY, 4 * DAY, 5_000);
    let mut world = World::with_lease(lease.unwrap());
    world
        .execd()
        .enable_share_actions(lake.0.clone(), settlements);
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::filling("F-1");
    world.buy("W01", "i-buy", "lot-1", 10, &mut adapter, 10);
    assert_eq!(world.local_qty(), 10);
    assert!(world.now().unix_ns < FRIDAY_MIDNIGHT);
    world.step += 3 * DAY;
    assert!(world.now().unix_ns > FRIDAY_MIDNIGHT);
    assert!(
        world.now().unix_ns < FRIDAY_MIDNIGHT + 3 * DAY,
        "before Monday's midnight"
    );
    (world, lake)
}

/// The broker shows 20 on Saturday, before a 2:1 split ex Monday: the paper contest
/// account (KIS 모의투자 moves the holding the business day before trading opens on the
/// new basis) matches, the finding naming the ledger row and the profile. A Shadow
/// account at the same instant still expects 10: diverged on 20, matched on 10.
#[test]
fn execd_matches_a_paper_holding_the_split_moved_the_session_before() {
    let (mut world, _lake) = bought_before_a_weekend(paper_account());
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, 20, orders);
    let (state, detail) = last_reconcile(&world);
    assert_eq!(state, "MATCHED", "{detail}");
    assert!(detail.contains("kis_ksd:fixture:r0"), "{detail}");
    assert!(detail.contains("2023-11-20"), "{detail}");
    assert!(detail.contains("KIS_PAPER_CONTEST_2026"), "{detail}");

    let (mut world, _lake) = bought_before_a_weekend(BTreeMap::new());
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, 20, orders);
    let (state, detail) = last_reconcile(&world);
    assert_eq!(state, "DIVERGED_UNKNOWN", "{detail}");

    let (mut world, _lake) = bought_before_a_weekend(BTreeMap::new());
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, 10, orders);
    let (state, detail) = last_reconcile(&world);
    assert_eq!(state, "MATCHED", "{detail}");
}

// ── a live account's OFF carve-out across a split (STAGE-BOUNDARIES §9-2) ───

/// A Toss venue that accepts each send as `order_id` (scripted data: no network, no
/// credential).
struct TossAccepting {
    order_id: &'static str,
    sends: usize,
}

impl BrokerAdapter for TossAccepting {
    fn venue(&self) -> BrokerVenue {
        BrokerVenue::Toss
    }

    fn admit(&self, _order: &OrderIntent, _purpose: Purpose) -> Result<(), VenueDeny> {
        Ok(())
    }

    fn payload(&mut self, order: &OrderIntent) -> Result<serde_json::Value, String> {
        Ok(serde_json::json!({
            "path": "/api/v1/orders",
            "body": {"quantity": order.qty().raw().to_string()},
        }))
    }

    fn submit(&mut self, _order: &OrderIntent, _now_ns: i64) -> BrokerSubmitOutcome {
        self.sends += 1;
        BrokerSubmitOutcome::Accepted {
            broker_order_id: OrderId::new(self.order_id).unwrap(),
            msg_cd: String::new(),
            broker_org_no: None,
        }
    }

    fn cancel(&mut self, record: &OrderRecord, _now_ns: i64) -> BrokerCancelOutcome {
        BrokerCancelOutcome::Answered(vec![OrderEvent::CancelAck {
            cancelled_qty: record.remaining(),
        }])
    }
}

/// Drives `intent` to `broker` under `approval`; a live order is never simulated.
fn drive_toss(
    world: &mut World,
    intent: &str,
    broker: &mut TossAccepting,
    approval: &ApprovalEvidence,
) {
    let mut preflight = ScriptAdapter::new(vec![Err("a live order is never simulated".into())]);
    let now = world.tick();
    world
        .execd()
        .drive_live_execution(
            intent,
            &mut preflight,
            broker,
            approval,
            now,
            CrashPoint::None,
        )
        .unwrap();
    assert_eq!(preflight.calls, 0);
    world.pump();
}

/// The fixture account declared live (`TOSS`), its execd reading the lake's 2:1 split (the
/// ledger first spoiled when `spoiled`): 10 shares bought live under the account's ON and
/// filled before the ex-date; then the clock a day on and the runtime's lot re-based to 20.
fn held_live_across_the_split(spoiled: bool) -> (World, Temp) {
    let lake = Temp::new();
    ledger_lake(&lake.0, &[split_row()]);
    if spoiled {
        spoil_ledger(&lake.0);
    }
    let lease = stock_domain::sqlite::LeasePolicy::new(4 * DAY, 2 * DAY, 5_000);
    let mut world = World::with_lease(lease.unwrap());
    world
        .execd()
        .enable_share_actions(lake.0.clone(), BTreeMap::new());
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    world
        .runtime()
        .declare_live_accounts([ACCOUNT_KR.to_string()]);
    let revision = world.account_revision(ACCOUNT_KR);
    let buy = world
        .submit_as(
            plan(
                "W01",
                "l-buy",
                "lot-1",
                &kr(),
                Side::Buy,
                10,
                Purpose::Add,
                revision,
                0,
                10,
            ),
            ExecutionMode::LimitedLive,
        )
        .unwrap();
    world.pump();
    let on = ApprovalEvidence::new(true, true, Some("owner")).for_account(ACCOUNT_KR);
    let mut broker = TossAccepting {
        order_id: "toss-order-1",
        sends: 0,
    };
    drive_toss(&mut world, &buy, &mut broker, &on);
    world.intake(
        &buy,
        "toss-fill-1",
        OrderEvent::Fill {
            fill_id: FillId::new("toss-order-1:10").unwrap(),
            qty: qty(10),
            price: price(PRICE),
            fee: money(FEE),
        },
    );
    assert_eq!(world.order_state(&buy), "FILLED");
    assert!(
        world.now().unix_ns < EX_MIDNIGHT,
        "bought before the ex-date"
    );
    world.step += DAY;
    let now = world.tick();
    let outcome = world
        .runtime()
        .apply_corporate_action(
            ACCOUNT_KR,
            &instrument(),
            ACTION,
            0,
            "2023-11-16",
            split(),
            now.unix_ns,
        )
        .unwrap();
    assert_eq!(outcome, LotActionOutcome::Applied { lots: 1 });
    assert_eq!(world.local_qty(), 20);
    (world, lake)
}

/// The broker shows `held`; the held lot's protective SELL of its 20 shares is handed off
/// and driven while the account is OFF (declared, its ON off): the venue's sends and the
/// order's events.
fn protect_while_off(world: &mut World, held: i64) -> (usize, Vec<String>) {
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, held, orders);
    let revision = world.account_revision(ACCOUNT_KR);
    let sell = world
        .submit_as(
            plan(
                "W01",
                "l-protect",
                "lot-1",
                &kr(),
                Side::Sell,
                20,
                Purpose::ProtectiveExit,
                revision,
                0,
                11,
            ),
            ExecutionMode::LimitedLive,
        )
        .unwrap();
    world.pump();
    let off = ApprovalEvidence::new(true, false, None).for_account(ACCOUNT_KR);
    let mut broker = TossAccepting {
        order_id: "toss-order-2",
        sends: 0,
    };
    drive_toss(world, &sell, &mut broker, &off);
    let db = world.db(K::Execd);
    let mut stmt = db
        .prepare("SELECT event_json FROM execution_events WHERE intent_id=?1 ORDER BY causal_seq")
        .unwrap();
    let events = stmt
        .query_map([sell.as_str()], |r| r.get(0))
        .unwrap()
        .collect::<Result<Vec<String>, _>>()
        .unwrap();
    (broker.sends, events)
}

/// OFF stops new risk, never the protection of a held lot (`AGENTS.md` §2) — across a
/// split too: the 10 shares bought live before a 2:1 split are the 20 the re-based lot
/// holds and the broker shows (matched across the split), and the lot's protective SELL
/// of 20 goes while the account is OFF, carrying the carve-out. The open quantity the
/// carve-out bounds it by is the live fills across the pair's share actions (LIVE-12, the
/// reconcile's rule) — not their bare sum, 10, which refused it `APPROVAL_MISSING`.
#[test]
fn off_sends_a_live_lots_protective_sell_of_the_shares_a_split_doubled() {
    let (mut world, _lake) = held_live_across_the_split(false);
    let (sends, events) = protect_while_off(&mut world, 20);
    let (state, detail) = last_reconcile(&world);
    assert_eq!(state, "MATCHED", "{detail}");
    assert_eq!(sends, 1, "OFF never holds the lot's protection: {events:?}");
    assert!(
        events.iter().any(|event| event.contains("PreflightPassed")
            && event.contains("LIVE_APPROVAL_RISK_REDUCING_ONLY")),
        "{events:?}"
    );
}

/// The share actions cannot be stated (the ledger unreadable): the carve-out's bound is
/// the bare sum of the live fills, as before — never a looser one. The broker, judged
/// without capital actions, shows its 10 (matched); the protective SELL of the 20 the
/// lot holds is refused `APPROVAL_MISSING` while the account is OFF, and nothing is sent.
#[test]
fn off_keeps_the_bare_bound_when_the_share_actions_cannot_be_stated() {
    let (mut world, _lake) = held_live_across_the_split(true);
    let (sends, events) = protect_while_off(&mut world, 10);
    let (state, detail) = last_reconcile(&world);
    assert_eq!(state, "MATCHED", "{detail}");
    assert_eq!(sends, 0, "{events:?}");
    assert!(
        events
            .iter()
            .any(|event| event.contains("PreflightDenied") && event.contains("APPROVAL_MISSING")),
        "{events:?}"
    );
}

// ── T2.4: OFF after a live execd reset (lead 10-18) ─────────────────────────

/// A lot of 10 the runtime holds whose fills no live order of execd's own booked — what a
/// reset `state\live-execd` leaves (here the buy a Shadow one, so execd's book holds no
/// live fill of the pair) — the account then declared live and the broker's 10 matched;
/// the lot's protective SELL of 10 handed off `LIMITED_LIVE` and driven while the account
/// is OFF under `approval`: the venue's sends and the order's events.
fn protect_after_a_reset(approval: &ApprovalEvidence) -> (usize, Vec<String>) {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let buy = world
        .submit(plan(
            "W01",
            "r-buy",
            "lot-1",
            &kr(),
            Side::Buy,
            10,
            Purpose::Add,
            revision,
            0,
            10,
        ))
        .unwrap();
    world.pump();
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![
        OrderEvent::Ack,
        OrderEvent::Fill {
            fill_id: FillId::new("F-r1").unwrap(),
            qty: qty(10),
            price: price(PRICE),
            fee: money(FEE),
        },
    ])]);
    world.drive(&buy, &mut adapter).unwrap();
    world.pump();
    assert_eq!(world.local_qty(), 10);
    world
        .runtime()
        .declare_live_accounts([ACCOUNT_KR.to_string()]);
    assert!(
        !world
            .execd()
            .live_pair_filled(ACCOUNT_KR, instrument().as_str())
            .unwrap(),
        "no live fill of execd's own: the reset state"
    );
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, 10, orders);
    let revision = world.account_revision(ACCOUNT_KR);
    let sell = world
        .submit_as(
            plan(
                "W01",
                "r-protect",
                "lot-1",
                &kr(),
                Side::Sell,
                10,
                Purpose::ProtectiveExit,
                revision,
                0,
                11,
            ),
            ExecutionMode::LimitedLive,
        )
        .unwrap();
    world.pump();
    let mut broker = TossAccepting {
        order_id: "toss-order-r",
        sends: 0,
    };
    drive_toss(&mut world, &sell, &mut broker, approval);
    let db = world.db(K::Execd);
    let mut stmt = db
        .prepare("SELECT event_json FROM execution_events WHERE intent_id=?1 ORDER BY causal_seq")
        .unwrap();
    let events = stmt
        .query_map([sell.as_str()], |r| r.get(0))
        .unwrap()
        .collect::<Result<Vec<String>, _>>()
        .unwrap();
    (broker.sends, events)
}

/// T2.4: after a reset, the protective SELL goes while the account is OFF on the holding
/// the driver proved from a fresh broker answer bounded by the runtime's lots
/// (`driver::live_holding_evidence`: the open quantity the OFF evidence carries) — the
/// chain keeps that evidence when the pair has no own live fill, and the carve-out passes
/// it (`LIVE_APPROVAL_RISK_REDUCING_ONLY`).
#[test]
fn off_after_a_reset_sells_on_the_holding_a_fresh_broker_answer_proves() {
    let off = ApprovalEvidence::new(true, false, None)
        .for_account(ACCOUNT_KR)
        .with_live_open_qty(qty(10));
    let (sends, events) = protect_after_a_reset(&off);
    assert_eq!(
        sends, 1,
        "OFF never holds a held lot's protection: {events:?}"
    );
    assert!(
        events.iter().any(|event| event.contains("PreflightPassed")
            && event.contains("LIVE_APPROVAL_RISK_REDUCING_ONLY")),
        "{events:?}"
    );
}

/// T2.4: after a reset with no holding proved (the driver states none — its broker answer
/// missing or stale, the order then refused `LIVE_HOLDING_UNPROVEN` before the chain), the
/// chain alone still refuses the carve-out: nothing is sent while the account is OFF.
#[test]
fn off_after_a_reset_sends_nothing_without_a_proved_holding() {
    let off = ApprovalEvidence::new(true, false, None).for_account(ACCOUNT_KR);
    let (sends, events) = protect_after_a_reset(&off);
    assert_eq!(sends, 0, "{events:?}");
    assert!(
        events
            .iter()
            .any(|event| event.contains("PreflightDenied") && event.contains("APPROVAL_MISSING")),
        "{events:?}"
    );
}
