//! `ui.alert_feed.v1` (DESK-1018 §3.4 C4) over a state directory and a repository the production
//! writers filled — the desk alert centre's rows are derived, so the golden pins what each source
//! turns into.
//!
//! The book is `support/world.rs`'s two in-process services (the runtime owns `runtime.sqlite`,
//! execd owns `execution.sqlite`):
//!
//! * KR — a BUY of 30 `KR:005930` through the whole execution path, then a protective SELL of 20
//!   (`pm:lot-kr-1:PROTECTIVE_STOP:<ns>`, purpose `PROTECTIVE_EXIT`) filled in two prints: ①
//!   placed, ① filled ×2 (one fold);
//! * KR — then a ⑥.5 pyramid BUY of 5 (`pm:lot-kr-1:PYRAMID:<ns>`, ② `PYRAMID_ADD`) and a
//!   reduce SELL of 5 on a reduce-category adverse filing (`pm:lot-kr-1:ADVERSE_REDUCE:<ns>`,
//!   purpose `REDUCE`: ② `ADVERSE_ACTION`, its fill a ② `SELL_FILLED`);
//! * one `commit_tick` with both markets' candidates from the kernel's own `CandidateRegistry`
//!   (a dropped one: `STRUCTURE_LOST`; an open one whose scenario was ready in the window and then
//!   armed — ③ `LIST_WATCH_ADDED` at its readiness), and per lot management's `PM_TP1_GUARD_SET`
//!   record (② `TP1_HALF_STOP_SET`); then per lot a `STOP_RAISE` note of rule `BREAKEVEN_ARM`
//!   (`day_records::record_lot_note`, ② `BREAKEVEN_MOVE`); ③ dropped;
//! * the runner's written alert instants (`day_records::write_alert_event`, FIX-1025 E10): each
//!   open candidate's arm (③ `CANDIDATE_ARMED` — no calendar in this deployment, so the row does
//!   not claim the promotion), KR's open candidate's scenario revision 2 (③ `SCENARIO_REVISED`)
//!   and KR's junk census with half its verdicts unjudged (`junk_filter` `WARN`; US has none —
//!   `MISSING`);
//! * the lake's DART list (`dart_filings::commit`): an adverse title of the held `005930` (②) and
//!   one of the open candidate `000660` (④) and one of `035720` (a dropped candidate, ④ only
//!   through the owner's interest list); the lake's SEC lists (`sec_filings::commit`): an 8-K 3.02
//!   of the open US candidate `MSFT` (④);
//! * the lake's news list (`company_news::commit`): two KR reads of `035720` — the first lists a
//!   중립 headline, the second two 악재 ones — so its news verdict moves 중립 → 악재 at the second
//!   read (④ `NEWS_TONE`); one read of the held `005930` listing a 악재 headline — its first
//!   verdict is 악재 (② `HELD_NEWS_TONE`, information only); the open candidate `000660` has no
//!   news read (named in the `company_news` line, no verdict); US has no news list (`MISSING`);
//! * the collector's KR earnings calendar with `005930` tomorrow (② D-1); the runtime's own
//!   heartbeat.
//!
//! US has no execution path in `support/world.rs` (its plan helper is KR-only), so US ① is not in
//! this world; US carries ②③④ and the US earnings gap.
//!
//! * the desk's mute ledger (`alert_mute::record`): 000660's ④ muted — the group stays, marked;
//!   a second repository root with a ledger file that is no database: nothing muted, one line;
//! * the owner's interest list (`interest_list::record`): 035720 — its filing is ④; the second
//!   root's interest ledger is no database either: nothing listed, its own `interest_list` line;
//! * no bid for the near-stop alert: the minimal deployment declares no quote tolerance and no
//!   collector cache is written, so `sell_slots` states the cause and no line is near.
//!
//! Goldens: `tests/fixtures/runtime/golden/alert_feed_{kr,us}.json` (the desk's fixture reads
//! them) and `interest_list.json` (`ui.interest_list.v1`, [`golden_interest_list`]) —
//! `STOCK_HOST_UPDATE_GOLDEN=1` rewrites them; review the diff by eye.

#[path = "support/world.rs"]
mod world;

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use stock_domain::candidate::{CandidateId, CandidateTerminalReason};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::entry::EntryState;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price};
use stock_domain::scenario::{
    Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
};
use stock_domain::time::Pit4;
use stock_execution::{LotId, OrderEvent};
use stock_host::execution::{CandidateCommit, CrashPoint, HoldRecord, PositionCommit, TickCommit};
use stock_host::surface_http::alert_mute::{self, Action};
use stock_host::surface_http::blank;
use stock_host::surface_http::briefing::NameIndex;
use stock_host::surface_http::interest_list::{self, Command};
use stock_host::surface_http::runtime::alert_feed;
use stock_host::surface_http::runtime::{RuntimeConfig, local_date};
use stock_position::{
    FillId, LadderStage, PlannedLadder, PositionOpen, PositionState, Purpose, Reservation,
    ReservationClass, Sleeve,
};
use stock_strategy::ir::RawIdentity;
use stock_strategy::lifecycle::{CandidateRecordWire, CandidateRegistry, DiscoverySignal};
use world::*;

const HOUR: i64 = 3_600_000_000_000;
/// The feed's clock: just after the world's own instants (`world::BASE_NS`).
const NOW_US: i64 = BASE_NS / 1_000 + 1_000_000;
/// 2023-11-14 (`BASE_NS` is 2023-11-14T22:13:20Z) as `Date32`.
const DAY_2023_11_14: i32 = 19_675;
/// The SEC filer of `MSFT` (its bucket is `789019 mod 64 = 27`).
const MSFT_CIK: i64 = 789_019;

fn pit(at_ns: i64) -> Pit4 {
    Pit4::new(at_ns, at_ns, at_ns, at_ns).unwrap()
}

fn discover(registry: &mut CandidateRegistry, instrument: &str, at_ns: i64) -> CandidateId {
    let signal = DiscoverySignal::new(
        InstrumentId::new(instrument).unwrap(),
        "base-1",
        Horizon::Days,
        pit(at_ns),
    )
    .unwrap();
    registry
        .discover(
            &signal,
            &RawIdentity {
                strategy_id: "W01".into(),
                version: "1.0.0".into(),
            },
            DiscoveryAxis::Structural,
        )
        .unwrap()
        .candidate_id
}

fn scenario(
    id: &CandidateId,
    tag: &str,
    entry: i64,
    stop: i64,
    expiry_ns: i64,
) -> ScenarioEnvelope {
    ScenarioEnvelope::new(
        format!("scn-{tag}"),
        1,
        id.clone(),
        Horizon::Days,
        "돌파 뒤 눌림 확인".into(),
        vec!["BREAKOUT_RETEST".into()],
        ScenarioCoordinates::new(
            Price::new(entry, 0).unwrap(),
            Some(Price::new(stop, 0).unwrap()),
            Some(Price::new(entry * 11 / 10, 0).unwrap()),
            "M15 종가 돌파".into(),
            expiry_ns,
        )
        .unwrap(),
        vec![Invalidation {
            kind: InvalidationKind::PriceStop,
            spec: format!("close < {stop}"),
        }],
        "S04.pm.v1".into(),
        vec![],
    )
    .unwrap()
}

/// `id` made ready at `ready` (its entry begins at `WATCH`) and armed at `armed`.
fn ready_and_armed(
    registry: &mut CandidateRegistry,
    id: &CandidateId,
    tag: &str,
    (ready, armed): (i64, i64),
) {
    registry
        .advance(
            id,
            stock_domain::candidate::CandidateState::Observing,
            ready - 1,
        )
        .unwrap();
    registry
        .attach_scenario(id, scenario(id, tag, 1_050, 980, ready + 72 * HOUR), ready)
        .unwrap();
    registry
        .apply_entry_move(id, EntryState::Watch, EntryState::Armed, armed)
        .unwrap();
}

/// Management's record of a TP1 touch that drew the guarded half's stop on `lot`.
fn tp1_guard(
    account: &str,
    lot: &str,
    instrument: &str,
    candidate: &CandidateId,
    at: i64,
) -> HoldRecord {
    HoldRecord {
        position_id: format!("{account}:{lot}"),
        account_id: account.into(),
        instrument_id: instrument.into(),
        candidate_id: candidate.as_str().into(),
        decided_at_ns: at,
        ordinal: 0,
        cause: "PM_TP1_GUARD_SET".into(),
        reason: "PM_TP1_GUARD_SET".into(),
        detail: json!({"text": "15 of 30 shares guarded at 1040 (TP1 1100)"}),
    }
}

fn record_of(registry: &CandidateRegistry, id: &CandidateId) -> CandidateRecordWire {
    registry
        .records()
        .into_iter()
        .find(|record| &record.id == id)
        .unwrap()
}

fn position_state(instrument: &str, qty_raw: i64, avg: i64, stop: i64) -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin("W01"),
        instrument_id: InstrumentId::new(instrument).unwrap(),
        qty: qty(qty_raw),
        avg_price: price(avg),
        initial_stop: Some(price(stop)),
        initial_risk_1r: money((avg - stop) * qty_raw),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, qty(qty_raw), price(avg))
            .unwrap(),
        opened_at_seq: ordering(1),
        clock_ns: 1_000,
    })
    .unwrap()
}

fn shadow_config(dir: &Path) -> PathBuf {
    let instrument = |id: &str, market: &str, symbol: &str| json!({"instrument_id": id, "venue_symbol": {"market": market, "symbol": symbol, "valid_from_ns": 0, "valid_to_ns": null}});
    let path = dir.join("shadow_config.json");
    std::fs::write(
        &path,
        serde_json::to_vec_pretty(&json!({
            "schema": "shadow_config.v1",
            "instruments": [
                instrument("KR:005930", "KR", "005930"),
                instrument("KR:000660", "KR", "000660"),
                instrument("KR:035720", "KR", "035720"),
                instrument("US:AAPL", "US", "AAPL"),
                instrument("US:MSFT", "US", "MSFT"),
                instrument("US:AMZN", "US", "AMZN"),
            ],
        }))
        .unwrap(),
    )
    .unwrap();
    path
}

/// The lake's KR news list under `<root>/data/lake/analysis`, through its own writer: 035720 read
/// on Seoul 2023-11-14 (a 중립 headline of 11-12) and 2023-11-15 (two 악재 headlines of 11-14); the
/// held 005930 read once on 2023-11-15 (a 악재 headline of 11-14).
fn news(root: &Path) {
    use chrono::NaiveDate;
    use stock_analysis::company_news::{self, OK};
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    std::fs::create_dir_all(&lake).unwrap();
    // BASE_NS is 2023-11-15 07:13:20 in Seoul: the reads arrive at 05:13 on the 14th and 06:13
    // on the 15th (Seoul).
    let first = BASE_NS - 26 * HOUR;
    let second = BASE_NS - HOUR;
    let item = |pub_date: &str, published: i64, title: &str, url: &str, received: i64| {
        company_news::naver_item(
            "035720",
            "KR:035720",
            "카카오",
            pub_date,
            published,
            title,
            "",
            url,
            received,
            received,
        )
    };
    let read = |day: u32, items: i64, received: i64| {
        company_news::naver_read_row(
            "035720",
            Some("KR:035720"),
            Some("카카오"),
            NaiveDate::from_ymd_opt(2023, 11, day).unwrap(),
            Some(items),
            OK,
            received,
            received,
        )
    };
    let rows = vec![
        // 2023-11-12 12:00 Seoul.
        item(
            "Sun, 12 Nov 2023 12:00:00 +0900",
            BASE_NS - 67 * HOUR - 13 * 60_000_000_000 - 20_000_000_000,
            "카카오 본사 방문기",
            "https://news.example/1",
            first,
        ),
        read(14, 1, first),
        // 2023-11-14 10:00 and 15:00 Seoul.
        item(
            "Tue, 14 Nov 2023 10:00:00 +0900",
            BASE_NS - 21 * HOUR - 13 * 60_000_000_000 - 20_000_000_000,
            "카카오 급락…투심 위축",
            "https://news.example/2",
            second,
        ),
        item(
            "Tue, 14 Nov 2023 15:00:00 +0900",
            BASE_NS - 16 * HOUR - 13 * 60_000_000_000 - 20_000_000_000,
            "카카오, 1천억 규모 유상증자 결정",
            "https://news.example/3",
            second,
        ),
        read(15, 2, second),
        // The held 005930: one read, one 악재 headline (2023-11-14 11:00 Seoul).
        company_news::naver_item(
            "005930",
            "KR:005930",
            "삼성전자",
            "Tue, 14 Nov 2023 11:00:00 +0900",
            BASE_NS - 20 * HOUR - 13 * 60_000_000_000 - 20_000_000_000,
            "삼성전자 급락…투심 위축",
            "",
            "https://news.example/4",
            second,
            second,
        ),
        company_news::naver_read_row(
            "005930",
            Some("KR:005930"),
            Some("삼성전자"),
            NaiveDate::from_ymd_opt(2023, 11, 15).unwrap(),
            Some(1),
            OK,
            second,
            second,
        ),
    ];
    company_news::commit(&lake, rows).unwrap();
}

/// The lake's filing lists under `<root>/data/lake/analysis`, through their own writers.
fn filings(root: &Path) {
    use stock_analysis::{dart_filings, sec_filings};
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    std::fs::create_dir_all(&lake).unwrap();
    let entry = |rcept_no: &str, corp: &str, stock: &str, title: &str| {
        json!({"rcept_no": rcept_no, "corp_code": corp, "corp_name": "test", "stock_code": stock,
               "corp_cls": "Y", "report_nm": title, "flr_nm": "test", "rcept_dt": "20231114", "rm": ""})
    };
    let received = BASE_NS - 2 * HOUR;
    let rows = vec![
        // The held 005930: an adverse title (유상증자 — the F4 reduce rule).
        dart_filings::filing(
            &entry("20231114000123", "00126380", "005930", "유상증자결정"),
            received,
            received,
        )
        .unwrap(),
        // The open candidate 000660: a rule-read title (④).
        dart_filings::filing(
            &entry("20231114000456", "00164779", "000660", "유상증자결정"),
            received + 1,
            received + 1,
        )
        .unwrap(),
        // 035720 (a dropped candidate, not held): only the owner's interest list makes it ④.
        dart_filings::filing(
            &entry("20231114000789", "00258801", "035720", "유상증자결정"),
            received + 2,
            received + 2,
        )
        .unwrap(),
    ];
    dart_filings::commit(&lake, rows).unwrap();
    let filing = sec_filings::FilingRow {
        cik: MSFT_CIK,
        accession: "0000789019-23-000123".into(),
        form: "8-K".into(),
        filing_date: DAY_2023_11_14,
        report_date: Some(DAY_2023_11_14),
        accepted_at_ns: Some(BASE_NS - 3 * HOUR),
        primary_document: Some("msft-8k.htm".into()),
        primary_doc_description: Some("8-K".into()),
        items: Some("3.02".into()),
        size: Some(10_000),
        is_xbrl: Some(false),
        is_inline_xbrl: Some(false),
        first_seen_ns: BASE_NS - 2 * HOUR,
        last_seen_ns: BASE_NS - 2 * HOUR,
        collected_at_ns: BASE_NS - 2 * HOUR,
    };
    let filer = sec_filings::FilerRow {
        cik: MSFT_CIK,
        read_at_ns: BASE_NS - 2 * HOUR,
        name: Some("MICROSOFT CORP".into()),
        sic: Some("7372".into()),
        sic_description: Some("Services-Prepackaged Software".into()),
        entity_type: Some("operating".into()),
        category: Some("Large accelerated filer".into()),
        fiscal_year_end: Some("0630".into()),
        state_of_incorporation: Some("WA".into()),
        tickers: vec!["MSFT".into()],
        exchanges: vec!["Nasdaq".into()],
        recent_count: 1,
        pages: 1,
        pages_read: 1,
        covered_from: Some(DAY_2023_11_14 - 60),
        history_complete: true,
        collected_at_ns: BASE_NS - 2 * HOUR,
    };
    sec_filings::commit(
        &lake,
        sec_filings::bucket_of(MSFT_CIK),
        vec![filing],
        vec![filer],
        BASE_NS - 2 * HOUR,
    )
    .unwrap();
}

/// The collector's KR earnings calendar: the held 005930 reports tomorrow (pattern basis).
fn earnings(root: &Path) {
    let today = local_date("KR", NOW_US * 1_000).unwrap();
    let tomorrow = chrono::NaiveDate::parse_from_str(&today, "%Y-%m-%d")
        .unwrap()
        .succ_opt()
        .unwrap()
        .to_string();
    std::fs::write(
        root.join("data/state/kr_earnings_calendar.json"),
        serde_json::to_vec(&json!({
            "schema": "kr_earnings_calendar.v2",
            "kst_date": today, "generated_at_utc": "2023-11-14T21:00:00+00:00", "source": "test",
            "by_symbol": {
                "005930": {"symbol": "005930", "date": tomorrow, "basis": "pattern",
                           "estimated": true, "n_samples": 8, "deadline": "2024-01-14"},
            },
            "unavailable": {},
        }))
        .unwrap(),
    )
    .unwrap();
}

struct Fixture {
    world: World,
    config: RuntimeConfig,
    root: PathBuf,
}

fn fixture() -> Fixture {
    let mut world = World::new();
    world.initialize(&kr());
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_500_000, 2).unwrap(), now)
        .unwrap();
    let mut buy = ScriptAdapter::filling("fill-kr-1");
    world.buy("W01", "i-kr-1", "lot-kr-1", 30, &mut buy, 1);

    // Both markets' candidates and the lots' position states (no decision tape: runtime
    // generation 29).
    let t0 = BASE_NS - 6 * HOUR;
    let mut registry = CandidateRegistry::new();
    let kr_open = discover(&mut registry, "KR:000660", t0);
    ready_and_armed(
        &mut registry,
        &kr_open,
        "kr",
        (t0 + 2 * HOUR, t0 + 3 * HOUR),
    );
    let kr_dropped = discover(&mut registry, "KR:035720", t0 + 10);
    registry
        .close(
            &kr_dropped,
            CandidateTerminalReason::StructureLost,
            t0 + 3 * HOUR,
        )
        .unwrap();
    let us_open = discover(&mut registry, "US:MSFT", t0 + 20);
    ready_and_armed(
        &mut registry,
        &us_open,
        "us",
        (t0 + 2 * HOUR + 20, t0 + 3 * HOUR + 20),
    );
    let us_dropped = discover(&mut registry, "US:AMZN", t0 + 30);
    registry
        .close(
            &us_dropped,
            CandidateTerminalReason::StructureLost,
            t0 + 4 * HOUR,
        )
        .unwrap();
    let candidates: Vec<CandidateCommit> = [&kr_open, &kr_dropped, &us_open, &us_dropped]
        .into_iter()
        .map(|id| CandidateCommit {
            record: record_of(&registry, id),
            expected_row_version: None,
        })
        .collect();
    let seq = world.runtime().runner_state().unwrap().issued_seq;
    let tick = TickCommit {
        tick_seq: 0,
        issued_seq: seq,
        day: Default::default(),
        execution_cursor: None,
        candidates,
        families: Vec::new(),
        allocations: Vec::new(),
        positions: vec![
            PositionCommit {
                position_id: format!("{ACCOUNT_KR}:lot-kr-1"),
                account_id: ACCOUNT_KR.into(),
                lot_id: LotId::new("lot-kr-1").unwrap(),
                state: position_state("KR:005930", 30, 1_000, 950),
                sidecar: manage_sidecar(
                    MarketId::Kr,
                    &kr_open,
                    "i-kr-1",
                    LadderStage::InitialRisk,
                    ("2023-11-14", "2023-11-14", 1),
                ),
                applied_cursor: 0,
                expected_row_version: None,
            },
            PositionCommit {
                position_id: format!("{ACCOUNT_US}:lot-us-1"),
                account_id: ACCOUNT_US.into(),
                lot_id: LotId::new("lot-us-1").unwrap(),
                state: position_state("US:AAPL", 12, 23_000, 22_000),
                sidecar: manage_sidecar(
                    MarketId::Us,
                    &us_open,
                    "i-us-1",
                    LadderStage::Tp1Locked,
                    ("2023-11-13", "2023-11-14", 2),
                ),
                applied_cursor: 0,
                expected_row_version: None,
            },
        ],
        plans: Vec::new(),
        cancels: Vec::new(),
        holds: vec![
            tp1_guard(
                ACCOUNT_KR,
                "lot-kr-1",
                "KR:005930",
                &kr_open,
                BASE_NS - 2 * HOUR,
            ),
            tp1_guard(
                ACCOUNT_US,
                "lot-us-1",
                "US:AAPL",
                &us_open,
                BASE_NS - 2 * HOUR,
            ),
        ],
        human: Vec::new(),
        human_waits: Vec::new(),
        judge_view: Vec::new(),
    };
    let now = world.tick();
    let mut tick = tick;
    tick.tick_seq = u64::try_from(now.monotonic_ns).unwrap();
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .unwrap();

    // ① the protective sell of 20, filled in two prints of one broker answer.
    let mut protect = ScriptAdapter::new(vec![Ok(vec![
        OrderEvent::Ack,
        OrderEvent::Fill {
            fill_id: FillId::new("fill-kr-p1").unwrap(),
            qty: qty(10),
            price: price(960),
            fee: money(20),
        },
        OrderEvent::Fill {
            fill_id: FillId::new("fill-kr-p2").unwrap(),
            qty: qty(10),
            price: price(955),
            fee: money(20),
        },
    ])]);
    world.sell(
        "W01",
        &format!("pm:lot-kr-1:PROTECTIVE_STOP:{}", BASE_NS - HOUR),
        "lot-kr-1",
        20,
        Purpose::ProtectiveExit,
        &mut protect,
        seq + 1,
    );
    // ② a pyramid add of 5 and a reduce of 5 on a reduce-category adverse filing.
    let mut add = ScriptAdapter::filling("fill-kr-add");
    world.buy(
        "W01",
        &format!("pm:lot-kr-1:PYRAMID:{}", BASE_NS - HOUR / 2),
        "lot-kr-1",
        5,
        &mut add,
        seq + 2,
    );
    let mut reduce = ScriptAdapter::filling("fill-kr-reduce");
    world.sell(
        "W01",
        &format!("pm:lot-kr-1:ADVERSE_REDUCE:{}", BASE_NS - HOUR / 4),
        "lot-kr-1",
        5,
        Purpose::Reduce,
        &mut reduce,
        seq + 3,
    );
    // ② management's stop raises to break-even, one per lot (the note's own writer).
    {
        let mut conn = world.db(stock_runtime::lifecycle::ServiceKind::Runtime);
        let tx = conn.transaction().unwrap();
        for (account, lot, market, instrument, from, level) in [
            (ACCOUNT_KR, "lot-kr-1", "KR", "KR:005930", "950", "1000"),
            (ACCOUNT_US, "lot-us-1", "US", "US:AAPL", "220.00", "230.00"),
        ] {
            stock_domain::sqlite::day_records::record_lot_note(
                &tx,
                &stock_domain::sqlite::day_records::LotNote {
                    lot_id: lot.into(),
                    account_id: account.into(),
                    market: market.into(),
                    symbol: instrument.into(),
                    strategy: "W01@1.0.0".into(),
                    kind: "STOP_RAISE".into(),
                    at_ns: BASE_NS - 90 * 60_000_000_000,
                    rule: "BREAKEVEN_ARM".into(),
                    text: format!("손절 {from} → {level} — 본절"),
                    values_json: json!({"from": from, "level": level}).to_string(),
                },
            )
            .unwrap();
        }
        // ③ the runner's written instants (FIX-1025 E10): the arms, a revision, KR's census.
        use stock_domain::sqlite::day_records::{AlertEvent, write_alert_event};
        let event = |market: &str, kind: &str, subject: &str, symbol: Option<&str>, at_ns: i64| {
            AlertEvent {
                market: market.into(),
                kind: kind.into(),
                subject: subject.into(),
                symbol: symbol.map(str::to_string),
                session: "2023-11-14".into(),
                at_ns,
                code: String::new(),
                detail_json: "{}".into(),
            }
        };
        for written in [
            AlertEvent {
                code: "W01".into(),
                detail_json: json!({"strategy": "W01@1.0.0"}).to_string(),
                ..event(
                    "KR",
                    "CANDIDATE_ARMED",
                    kr_open.as_str(),
                    Some("KR:000660"),
                    t0 + 3 * HOUR,
                )
            },
            AlertEvent {
                code: "PULLBACK".into(),
                detail_json: json!({"revision": "2", "words": "E 1050 X 980 revision=2"})
                    .to_string(),
                ..event(
                    "KR",
                    "SCENARIO_REVISED",
                    kr_open.as_str(),
                    Some("KR:000660"),
                    t0 + 4 * HOUR,
                )
            },
            AlertEvent {
                code: "JUNK_RUN_STALE".into(),
                detail_json: json!({"judged": 40, "junk": 2, "pass": 5, "pass_partial": 3,
                    "unjudged": 30, "unjudged_ppm": 750_000, "causes": {"JUNK_RUN_STALE": 30}})
                .to_string(),
                ..event("KR", "JUNK_HEALTH", "KR:2023-11-14", None, BASE_NS - HOUR)
            },
            AlertEvent {
                code: "W01".into(),
                detail_json: json!({"strategy": "W01@1.0.0"}).to_string(),
                ..event(
                    "US",
                    "CANDIDATE_ARMED",
                    us_open.as_str(),
                    Some("US:MSFT"),
                    t0 + 3 * HOUR + 20,
                )
            },
        ] {
            write_alert_event(&tx, &written).unwrap();
        }
        tx.commit().unwrap();
    }
    let now = world.tick();
    world
        .runtime()
        .write_runtime_heartbeat(4101, 7, ExecutionMode::Shadow, now)
        .unwrap();

    let root = world.dir.0.join("repo");
    std::fs::create_dir_all(root.join("data/state")).unwrap();
    filings(&root);
    news(&root);
    earnings(&root);
    // C11: the desk's own mute ledger through its own writer — the open candidate 000660's ④.
    alert_mute::record(
        &root,
        "KR",
        "000660",
        4,
        Action::On,
        "S-1-5-21-0-0-0-1001",
        Some("테스트 끄기"),
        BASE_NS - HOUR,
    )
    .unwrap();
    // C10: the owner's interest list through its own writer — 035720, whose filing is ④ only
    // through it.
    interest_list::record(
        &root,
        &Command::Add {
            market: "KR".into(),
            symbol: "035720".into(),
            note: Some("테스트 관심".into()),
        },
        "S-1-5-21-0-0-0-1001",
        BASE_NS - HOUR,
    )
    .unwrap();
    let config = RuntimeConfig {
        state_dirs: vec![world.dir.0.clone()],
        shadow_configs: vec![shadow_config(&world.dir.0)],
    };
    Fixture {
        world,
        config,
        root,
    }
}

/// `{data, files}` with every temporary path as `<state>` (a golden pins the facts, not this
/// machine), written only under `STOCK_HOST_UPDATE_GOLDEN`.
fn golden(name: &str, fx: &Fixture, market: &str) -> Value {
    let (data, files) = alert_feed::feed(
        &fx.config,
        &NameIndex::default(),
        &fx.root,
        Some(market),
        NOW_US,
    )
    .unwrap();
    let paths = blank::reasonless_nulls(&data);
    assert!(
        paths.is_empty(),
        "{name}: null without a reason at {paths:?}"
    );
    let files: Vec<Value> = files
        .iter()
        .map(|f| json!({"name": f.name, "path": f.path, "status": f.status.code(), "blank_reason": f.blank_reason}))
        .collect();
    let state = fx.world.dir.0.display().to_string();
    let raw = serde_json::to_string(&json!({"data": data, "files": files})).unwrap();
    let raw = raw
        .replace(&state.replace('\\', "\\\\"), "<state>")
        .replace(&state, "<state>")
        .replace("<state>\\\\", "<state>/");
    let actual: Value = serde_json::from_str(&raw).unwrap();
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/runtime/golden")
        .join(format!("{name}.json"));
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(&actual).unwrap() + "\n").unwrap();
        return actual;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} — run with STOCK_HOST_UPDATE_GOLDEN=1 and review it",
            path.display()
        )
    });
    let expected: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(actual, expected, "golden {name} differs");
    actual
}

/// The groups of `feed` as `(tier, kind, count)`, in the feed's order.
fn groups(feed: &Value) -> Vec<(u64, String, u64)> {
    feed["data"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| {
            (
                g["tier"].as_u64().unwrap(),
                g["kind"].as_str().unwrap().to_string(),
                g["count"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn gap_codes(feed: &Value) -> Vec<String> {
    feed["data"]["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["code"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn golden_alert_feed_both_markets() {
    let fx = fixture();
    let kr = golden("alert_feed_kr", &fx, "KR");
    let kr_groups = groups(&kr);
    // Tier order, then the newest first inside a tier: the feed's own order.
    let tiers: Vec<u64> = kr_groups.iter().map(|(t, _, _)| *t).collect();
    let mut sorted = tiers.clone();
    sorted.sort_unstable();
    assert_eq!(tiers, sorted, "{kr_groups:?}");
    for (kind, count) in [
        ("PROTECTIVE_SELL_FILLED", 2),
        ("PROTECTIVE_SELL_PLACED", 1),
        ("TP1_HALF_STOP_SET", 1),
        ("BREAKEVEN_MOVE", 1),
        ("PYRAMID_ADD", 1),
        ("ADVERSE_ACTION", 1),
        ("SELL_FILLED", 1),
        ("ADVERSE_FILING", 1),
        ("HELD_NEWS_TONE", 1),
        ("EARNINGS_D1", 1),
        ("CANDIDATE_DROPPED", 1),
        ("CANDIDATE_ARMED", 1),
        ("SCENARIO_REVISED", 1),
        ("LIST_WATCH_ADDED", 1),
        ("FILING", 1),
    ] {
        assert!(
            kr_groups.iter().any(|(_, k, n)| k == kind && *n == count),
            "KR {kind} ×{count} missing: {kr_groups:?}"
        );
    }
    assert_eq!(kr["data"]["counts"]["HOLDING_PROTECTION"]["rows"], 3);
    // FIX-1025 E10: the arm is the runner's written row; its promotion is no second row.
    assert!(
        !kr_groups.iter().any(|(_, k, _)| k == "LIST_PROMOTED"),
        "{kr_groups:?}"
    );
    let member = |feed: &Value, kind: &str| {
        feed["data"]["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["kind"] == kind)
            .map(|g| g["members"][0].clone())
            .unwrap_or(Value::Null)
    };
    let tp1 = member(&kr, "TP1_HALF_STOP_SET");
    assert_eq!(tp1["at_basis"], "PM_DECISION", "{tp1}");
    assert_eq!(tp1["symbol"], "005930", "{tp1}");
    let breakeven = member(&kr, "BREAKEVEN_MOVE");
    assert_eq!(
        breakeven["text"], "손절선 본절 이동 950원 → 1,000원",
        "{breakeven}"
    );
    assert_eq!(breakeven["at_basis"], "LOT_NOTE");
    let add = member(&kr, "PYRAMID_ADD");
    assert!(
        add["text"]
            .as_str()
            .is_some_and(|t| t.starts_with("불타기 추가 매수 주문 · 5주")),
        "{add}"
    );
    assert_eq!(add["at_basis"], "PM_DECISION");
    let adverse = member(&kr, "ADVERSE_ACTION");
    assert_eq!(adverse["cause"], "ADVERSE_REDUCE", "{adverse}");
    let watch = member(&kr, "LIST_WATCH_ADDED");
    assert_eq!(watch["symbol"], "000660", "{watch}");
    assert_eq!(watch["at_basis"], "SCENARIO_READY", "{watch}");
    // The runner's written instants (FIX-1025 E10): the arm at its tick — no calendar in this
    // deployment, so the row does not claim the promotion — and the revision with its number.
    let armed = member(&kr, "CANDIDATE_ARMED");
    assert_eq!(armed["symbol"], "000660", "{armed}");
    assert_eq!(armed["at_basis"], "RUNNER_TICK", "{armed}");
    assert_eq!(armed["link"]["drawer"], "runtimeCandidate", "{armed}");
    assert!(
        armed["detail"]
            .as_str()
            .is_some_and(|d| d.contains("승급 여부는 말하지 못함")),
        "{armed}"
    );
    let revised = member(&kr, "SCENARIO_REVISED");
    assert_eq!(revised["text"], "시나리오 개정 — 2번째 판", "{revised}");
    assert_eq!(revised["cause"], "PULLBACK", "{revised}");
    let kr_gaps = gap_codes(&kr);
    // The near-stop alert (T2.5) and the mute (C11) are in: no gap line for either.
    assert!(
        !kr_gaps
            .iter()
            .any(|c| c == "NEAR_STOP_T2_5" || c == "MUTE_C11_T2_6"),
        "{kr_gaps:?}"
    );
    // The news alert is the verdict's moves (NEWS_TONE), the list moves and the arm are in (③):
    // the gap left is the interest symbols' price levels.
    assert_eq!(kr_gaps, ["PRICE_LEVEL_C10"], "{kr_gaps:?}");
    assert!(!kr_gaps.iter().any(|c| c == "US_EARNINGS_SOURCE"));
    // The muted ④ group is served, marked and counted — never dropped; ①② are never muted.
    let filing = kr["data"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["kind"] == "FILING" && g["symbol"] == "000660")
        .unwrap();
    assert_eq!(filing["muted"], true, "{filing}");
    assert_eq!(kr["data"]["counts"]["INTEREST"]["muted"], 1);
    // C10: 035720 is neither held nor an open candidate — its filing is ④ through the owner's
    // interest list alone, and not muted.
    let interest = kr["data"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["kind"] == "FILING" && g["symbol"] == "035720")
        .unwrap();
    assert_eq!(interest["muted"], false, "{interest}");
    assert_eq!(kr["data"]["counts"]["HOLDING_PROTECTION"]["muted"], 0);
    // News tone (④): 035720's verdict moved 중립 → 악재 at its second read — one row, the read's
    // instant, the window's counts; the first read's 중립 raised nothing.
    let news = kr["data"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|g| g["kind"] == "NEWS_TONE")
        .collect::<Vec<_>>();
    assert_eq!(news.len(), 1, "{news:?}");
    assert_eq!(news[0]["symbol"], "035720");
    assert_eq!(news[0]["count"], 1, "{}", news[0]);
    let moved = &news[0]["members"][0];
    assert_eq!(
        moved["text"], "뉴스 중립 → 악재 — 최근 3일 호재 0 · 악재 2 · 중립 1",
        "{moved}"
    );
    assert_eq!(moved["at_basis"], "NEWS_READ");
    assert_eq!(moved["state"], "BAD@2023-11-15");
    // The held 005930's first verdict is 악재: ② (information only — the sentence says the runner
    // does not act on it), never also ④.
    let held_news = kr["data"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["kind"] == "HELD_NEWS_TONE")
        .unwrap();
    assert_eq!(held_news["symbol"], "005930");
    assert_eq!(
        held_news["members"][0]["text"],
        "뉴스 악재 — 최근 3일 호재 0 · 악재 1 · 중립 0 · 참고 정보(러너 판단 · 주문과 무관)",
        "{held_news}"
    );
    // The harness places no bid (the minimal deployment has no quote tolerance and no collector
    // cache): the near-stop line says why, nothing is near.
    let source = |feed: &Value, name: &str| {
        feed["data"]["sources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_ne!(source(&kr, "sell_slots")["status"], "OK", "{kr}");
    assert!(
        !kr_groups.iter().any(|(_, k, _)| k == "NEAR_STOP"),
        "{kr_groups:?}"
    );
    assert_eq!(source(&kr, "alert_mutes")["status"], "OK");
    assert_eq!(source(&kr, "interest_list")["status"], "OK");
    // The runner's alert rows read; KR's census warns (half its verdicts unjudged) in words.
    assert_eq!(source(&kr, "runner_alerts")["status"], "OK", "{kr}");
    let junk = source(&kr, "junk_filter");
    assert_eq!(junk["status"], "WARN", "{junk}");
    assert!(
        junk["blank_reason"]
            .as_str()
            .is_some_and(|r| r.contains("판정 못 함 30(75.0%)") && !r.contains("JUNK_")),
        "{junk}"
    );
    // 000660 is watched with no news read: named, no verdict.
    let news_line = source(&kr, "company_news");
    assert_eq!(news_line["status"], "OK", "{news_line}");
    assert!(
        news_line["blank_reason"]
            .as_str()
            .is_some_and(|r| r.contains("000660")),
        "{news_line}"
    );

    let us = golden("alert_feed_us", &fx, "US");
    let us_groups = groups(&us);
    // KR and US the same depth (US ① has no execution path in this world).
    for kind in [
        "CANDIDATE_DROPPED",
        "FILING",
        "TP1_HALF_STOP_SET",
        "BREAKEVEN_MOVE",
        "LIST_WATCH_ADDED",
        "CANDIDATE_ARMED",
    ] {
        assert!(
            us_groups.iter().any(|(_, k, _)| k == kind),
            "US {kind} missing: {us_groups:?}"
        );
    }
    assert_eq!(
        member(&us, "BREAKEVEN_MOVE")["text"],
        "손절선 본절 이동 $220.00 → $230.00"
    );
    assert!(gap_codes(&us).iter().any(|c| c == "US_EARNINGS_SOURCE"));
    // US has no census written: the line says so, never a calm one.
    assert_eq!(source(&us, "junk_filter")["status"], "MISSING", "{us}");
    // No US news list in this world: no news alert, and the line says so (not a calm feed).
    assert_eq!(source(&us, "company_news")["status"], "MISSING", "{us}");
    assert!(!groups(&us).iter().any(|(_, k, _)| k == "NEWS_TONE"));

    // A desk restart replays the same rows: the same sources answer the same feed.
    let again = alert_feed::feed(
        &fx.config,
        &NameIndex::default(),
        &fx.root,
        Some("KR"),
        NOW_US,
    )
    .unwrap()
    .0;
    assert_eq!(groups(&json!({"data": again})), kr_groups);

    // A mute ledger that does not read hides nothing: every group shows, one line says why.
    let broken = fx.world.dir.0.join("repo-broken-mutes");
    std::fs::create_dir_all(broken.join("data/state")).unwrap();
    std::fs::write(broken.join(alert_mute::DB_FILE), b"not a database").unwrap();
    std::fs::write(broken.join(interest_list::DB_FILE), b"not a database").unwrap();
    let unread = alert_feed::feed(
        &fx.config,
        &NameIndex::default(),
        &broken,
        Some("KR"),
        NOW_US,
    )
    .unwrap()
    .0;
    let unread = json!({"data": unread});
    assert_eq!(source(&unread, "alert_mutes")["status"], "UNREADABLE");
    // An interest ledger that does not read lists nothing and says why in its own line.
    let interest_line = source(&unread, "interest_list");
    assert_eq!(interest_line["status"], "UNREADABLE");
    assert!(
        interest_line["blank_reason"]
            .as_str()
            .is_some_and(|why| why.contains("관심 목록")),
        "{interest_line}"
    );
    assert!(
        unread["data"]["groups"]
            .as_array()
            .unwrap()
            .iter()
            .all(|g| g["muted"] == false)
    );
}

/// `ui.interest_list.v1` over a ledger its own writer filled (C10): both markets, an add with a
/// note, a reorder, a remove, a note edit, and the refusals the writer gives. No world needed —
/// the list is the desk's own file.
#[test]
fn golden_interest_list() {
    let root =
        std::env::temp_dir().join(format!("stock-host-interest-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("data/state")).unwrap();
    let actor = "S-1-5-21-0-0-0-1001";
    let kr = |symbol: &str| (String::from("KR"), symbol.to_string());
    let mut at = BASE_NS - 10 * HOUR;
    let mut put = |command: Command| {
        at += HOUR;
        interest_list::record(&root, &command, actor, at)
    };
    for (market, symbol) in [kr("005930"), kr("000660"), kr("035720")] {
        put(Command::Add {
            market,
            symbol,
            note: None,
        })
        .unwrap();
    }
    put(Command::Add {
        market: "US".into(),
        symbol: "MSFT".into(),
        note: Some("클라우드 실적".into()),
    })
    .unwrap();
    put(Command::Reorder {
        market: "KR".into(),
        symbols: vec!["035720".into(), "005930".into(), "000660".into()],
    })
    .unwrap();
    put(Command::Remove {
        market: "KR".into(),
        symbol: "005930".into(),
    })
    .unwrap();
    put(Command::Note {
        market: "KR".into(),
        symbol: "000660".into(),
        note: Some("HBM 공급".into()),
    })
    .unwrap();
    let refused =
        |result: Result<(), String>| result.unwrap_err().split(':').next().map(str::to_string);
    assert_eq!(
        refused(put(Command::Add {
            market: "KR".into(),
            symbol: "000660".into(),
            note: None,
        })),
        Some(interest_list::ALREADY.to_string())
    );
    assert_eq!(
        refused(put(Command::Remove {
            market: "KR".into(),
            symbol: "005930".into(),
        })),
        Some(interest_list::NOT_IN_LIST.to_string())
    );
    assert_eq!(
        refused(put(Command::Reorder {
            market: "KR".into(),
            symbols: vec!["000660".into()],
        })),
        Some(interest_list::RANK_INVALID.to_string())
    );
    let (data, files) = interest_list::model(&root, &NameIndex::default(), "golden-token", None);
    let paths = blank::reasonless_nulls(&data);
    assert!(paths.is_empty(), "null without a reason at {paths:?}");
    let order: Vec<(String, String, u64)> = data["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            (
                i["market"].as_str().unwrap().to_string(),
                i["symbol"].as_str().unwrap().to_string(),
                i["rank"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        order,
        vec![
            ("KR".into(), "035720".into(), 1),
            ("KR".into(), "000660".into(), 2),
            ("US".into(), "MSFT".into(), 1),
        ]
    );
    assert_eq!(data["ledger"]["status"], "OK");
    let files: Vec<Value> = files
        .iter()
        .map(|f| json!({"name": f.name, "path": f.path, "status": f.status.code(), "blank_reason": f.blank_reason}))
        .collect();
    let actual = json!({"data": data, "files": files});
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/runtime/golden/interest_list.json");
    std::fs::remove_dir_all(&root).unwrap();
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(&actual).unwrap() + "\n").unwrap();
        return;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} — run with STOCK_HOST_UPDATE_GOLDEN=1 and review it",
            path.display()
        )
    });
    let expected: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(actual, expected, "golden interest_list differs");
}

/// The US feed at the live deployment's scale — a read-only count of its `runtime.sqlite` on
/// 2026-10-29 (US: 2,469 open candidates ready, 21,016 closed in the window, 8,875 of them listed
/// before they closed, 14,733 of them drops; 76,112 arms) — timed, its parts as the serve log
/// writes them (`SLOW_PARTS`, a read of a second or more). Timing only: `cargo test -p stock-host
/// --test surface_alert_feed -- --ignored --nocapture`.
#[test]
#[ignore = "timing at production scale (--ignored --nocapture)"]
fn us_feed_at_production_scale() {
    const SYMBOLS: usize = 2_500;
    const CLOSES: usize = 8;
    let mut world = World::new();
    world.initialize(&kr());
    let mut registry = CandidateRegistry::new();
    let mut open = Vec::new();
    for s in 0..SYMBOLS {
        let instrument = format!("US:Z{s:04}");
        let mut t = BASE_NS - 6 * 24 * HOUR + i64::try_from(s).unwrap();
        for k in 0..CLOSES {
            let id = discover(&mut registry, &instrument, t);
            // Half listed (a scenario ready, then armed) before they close; a quarter superseded
            // (no drop row), the rest drops.
            if k % 2 == 0 {
                ready_and_armed(
                    &mut registry,
                    &id,
                    &format!("z{s}-{k}"),
                    (t + HOUR, t + 2 * HOUR),
                );
            }
            let why = if k % 4 == 3 {
                CandidateTerminalReason::Superseded
            } else {
                CandidateTerminalReason::StructureLost
            };
            registry.close(&id, why, t + 3 * HOUR).unwrap();
            t += 4 * HOUR;
        }
        let id = discover(&mut registry, &instrument, t);
        ready_and_armed(
            &mut registry,
            &id,
            &format!("z{s}"),
            (t + HOUR, t + 2 * HOUR),
        );
        open.push(id);
    }
    let candidates: Vec<CandidateCommit> = registry
        .records()
        .into_iter()
        .map(|record| CandidateCommit {
            record,
            expected_row_version: None,
        })
        .collect();
    let seq = world.runtime().runner_state().unwrap().issued_seq;
    let now = world.tick();
    let tick = TickCommit {
        tick_seq: u64::try_from(now.monotonic_ns).unwrap(),
        issued_seq: seq,
        day: Default::default(),
        execution_cursor: None,
        candidates,
        families: Vec::new(),
        allocations: Vec::new(),
        positions: Vec::new(),
        plans: Vec::new(),
        cancels: Vec::new(),
        holds: Vec::new(),
        human: Vec::new(),
        human_waits: Vec::new(),
        judge_view: Vec::new(),
    };
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .unwrap();
    // The arms: 76,000 instants six seconds apart over the window, the open candidates in turn.
    {
        use stock_domain::sqlite::day_records::{AlertEvent, write_alert_event};
        let mut conn = world.db(stock_runtime::lifecycle::ServiceKind::Runtime);
        let tx = conn.transaction().unwrap();
        for n in 0..76_000_i64 {
            let id = &open[usize::try_from(n).unwrap() % open.len()];
            write_alert_event(
                &tx,
                &AlertEvent {
                    market: "US".into(),
                    kind: "CANDIDATE_ARMED".into(),
                    subject: id.as_str().into(),
                    symbol: Some(id.instrument_id().to_string()),
                    session: "2023-11-14".into(),
                    at_ns: BASE_NS - 6 * 24 * HOUR + n * 6_000_000_000,
                    code: "W01".into(),
                    detail_json: json!({"strategy": "W01@1.0.0"}).to_string(),
                },
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    let now = world.tick();
    world
        .runtime()
        .write_runtime_heartbeat(4101, 7, ExecutionMode::Shadow, now)
        .unwrap();
    let path = world.dir.0.join("shadow_config.json");
    let instruments: Vec<Value> = (0..SYMBOLS)
        .map(|s| json!({"instrument_id": format!("US:Z{s:04}"), "venue_symbol": {"market": "US", "symbol": format!("Z{s:04}"), "valid_from_ns": 0, "valid_to_ns": null}}))
        .collect();
    std::fs::write(
        &path,
        serde_json::to_vec(&json!({"schema": "shadow_config.v1", "instruments": instruments}))
            .unwrap(),
    )
    .unwrap();
    let root = world.dir.0.join("repo");
    std::fs::create_dir_all(root.join("data/state")).unwrap();
    let logs = world.dir.0.join("logs");
    stock_host::surface_http::blocking::set_log_dir(logs.clone());
    let config = RuntimeConfig {
        state_dirs: vec![world.dir.0.clone()],
        shadow_configs: vec![path],
    };
    let pass = |pass: &str| {
        let started = std::time::Instant::now();
        let (data, _) =
            alert_feed::feed(&config, &NameIndex::default(), &root, Some("US"), NOW_US).unwrap();
        eprintln!(
            "US feed pass {pass}: {} ms · ③ {}",
            started.elapsed().as_millis(),
            data["counts"]["CANDIDATE"]
        );
    };
    pass("1 (nothing kept)");
    pass("2 (the stores as kept)");
    // A runner minute: 40 more arms, a candidate closed, the heartbeat.
    {
        use stock_domain::sqlite::day_records::{AlertEvent, write_alert_event};
        let mut conn = world.db(stock_runtime::lifecycle::ServiceKind::Runtime);
        let tx = conn.transaction().unwrap();
        for n in 0..40_i64 {
            let id = &open[usize::try_from(n).unwrap()];
            write_alert_event(
                &tx,
                &AlertEvent {
                    market: "US".into(),
                    kind: "CANDIDATE_ARMED".into(),
                    subject: id.as_str().into(),
                    symbol: Some(id.instrument_id().to_string()),
                    session: "2023-11-14".into(),
                    at_ns: BASE_NS - HOUR + n * 1_000_000_000,
                    code: "W01".into(),
                    detail_json: json!({"strategy": "W01@1.0.0"}).to_string(),
                },
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    registry
        .close(
            &open[0],
            CandidateTerminalReason::StructureLost,
            BASE_NS - HOUR / 2,
        )
        .unwrap();
    let seq = world.runtime().runner_state().unwrap().issued_seq;
    let now = world.tick();
    let tick = TickCommit {
        tick_seq: u64::try_from(now.monotonic_ns).unwrap(),
        issued_seq: seq,
        day: Default::default(),
        execution_cursor: None,
        candidates: vec![CandidateCommit {
            record: record_of(&registry, &open[0]),
            expected_row_version: Some(1),
        }],
        families: Vec::new(),
        allocations: Vec::new(),
        positions: Vec::new(),
        plans: Vec::new(),
        cancels: Vec::new(),
        holds: Vec::new(),
        human: Vec::new(),
        human_waits: Vec::new(),
        judge_view: Vec::new(),
    };
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .unwrap();
    let now = world.tick();
    world
        .runtime()
        .write_runtime_heartbeat(4101, 7, ExecutionMode::Shadow, now)
        .unwrap();
    pass("3 (a runner minute later)");
    pass("4 (the stores as kept)");
    for entry in std::fs::read_dir(&logs).into_iter().flatten().flatten() {
        eprintln!(
            "{}",
            std::fs::read_to_string(entry.path()).unwrap_or_default()
        );
    }
}

/// FIX-1029 (KR-PAPER-1 006280 · 000080, 10-26–28: 239 refusals of their stop-loss sells, none on
/// the desk): a PM sell refused — by execd's preflight (`QUOTE_STALE`: a book 90 s old against the
/// deployment's 60 s) or by the venue (`Rejected`, KIS paper's `90000000` as `broker_rejection`
/// writes it) — is a ① `EXIT_REJECTED` row through execd's and the runtime's own writers, one per
/// exit and trading day: the stop-loss refused twice is one row of 2 naming preflight, its code and
/// its words (the ages in seconds), the count per code beside it; the protective sell refused by
/// the venue is its own row naming the venue, its code and its message.
#[test]
fn refused_exits_are_one_exit_rejected_row_per_exit_and_day() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut buy = ScriptAdapter::filling("fill-kr-1");
    world.buy("W01", "i-kr-1", "lot-kr-1", 30, &mut buy, 1);
    let seq = world.runtime().runner_state().unwrap().issued_seq;
    let minute = 60_000_000_000;
    let mut first = String::new();
    for (n, at) in [(1, BASE_NS - 2 * minute), (2, BASE_NS - minute)] {
        let mut stale = ScriptAdapter::filling("never-sent");
        stale.quote_age_ns = 90_000_000_000;
        let id = world.sell(
            "W01",
            &format!("pm:lot-kr-1:EXIT_BY_AVG_STOP_LOSS:{at}"),
            "lot-kr-1",
            30,
            Purpose::Exit,
            &mut stale,
            seq + n,
        );
        assert_eq!(world.order_state(&id), "REJECTED");
        assert_eq!(stale.calls, 0, "preflight refused it: nothing left");
        if first.is_empty() {
            first = id;
        }
    }
    let kis = json!({
        "venue": "KIS_PAPER",
        "class": "PERMANENT_REJECT",
        "refusal": "PERMANENT_REJECT",
        "code": "90000000",
        "msg": "모의투자에서는 해당업무가 제공되지 않습니다.",
    })
    .to_string();
    let mut venue = ScriptAdapter::new(vec![Ok(vec![OrderEvent::Rejected { reason: kis }])]);
    let protective = world.sell(
        "W01",
        &format!("pm:lot-kr-1:PROTECTIVE_STOP:{BASE_NS}"),
        "lot-kr-1",
        30,
        Purpose::ProtectiveExit,
        &mut venue,
        seq + 3,
    );
    assert_eq!(world.order_state(&protective), "REJECTED");

    let root = world.dir.0.join("repo");
    std::fs::create_dir_all(root.join("data/state")).unwrap();
    let config = RuntimeConfig {
        state_dirs: vec![world.dir.0.clone()],
        shadow_configs: vec![shadow_config(&world.dir.0)],
    };
    let (data, _) =
        alert_feed::feed(&config, &NameIndex::default(), &root, Some("KR"), NOW_US).unwrap();
    let paths = blank::reasonless_nulls(&data);
    assert!(paths.is_empty(), "null without a reason at {paths:?}");
    let rows: Vec<&Value> = data["groups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|group| group["members"].as_array().unwrap())
        .filter(|row| row["kind"] == "EXIT_REJECTED")
        .collect();
    assert_eq!(rows.len(), 2, "one row per exit: {rows:#?}");
    let stop = rows
        .iter()
        .find(|row| row["cause"] == "EXIT_BY_AVG_STOP_LOSS")
        .expect("the stop-loss's row");
    assert_eq!(stop["tier_code"], "HOLDING_PROTECTION");
    assert_eq!(stop["symbol"], "005930");
    assert_eq!(stop["state"], first.as_str(), "keyed by its first refusal");
    assert_eq!(stop["at_basis"], "ORDER_REFUSED");
    let text = stop["text"].as_str().unwrap();
    assert!(text.starts_with("청산 매도 거부 2회 · "), "{text}");
    assert!(
        text.ends_with(
            " · 마지막 거부: 주문 전 점검(집행기) QUOTE_STALE — quote 90s old, tolerance 60s · \
             30주 · 시장가"
        ),
        "{text}"
    );
    assert_eq!(
        stop["detail"],
        "거부 사유별 QUOTE_STALE 2 · 마지막 거부 원문: quote 90000000000ns old, tolerance \
         60000000000ns"
    );
    // This world commits no runner position row (`position_state`): the symbol's drawer.
    assert_eq!(stop["link"]["drawer"], "symbol");
    let sold = rows
        .iter()
        .find(|row| row["cause"] == "PROTECTIVE_STOP")
        .expect("the protective sell's row");
    let text = sold["text"].as_str().unwrap();
    assert!(text.starts_with("보호 매도 거부 1회 · "), "{text}");
    assert!(
        text.ends_with(
            " · 마지막 거부: 증권사(KIS_PAPER) PERMANENT_REJECT: 90000000 — 모의투자에서는 \
             해당업무가 제공되지 않습니다. · 30주 · 시장가"
        ),
        "{text}"
    );
}

/// Commits `candidates` in one runner tick of `world`.
fn commit_candidates(world: &mut World, candidates: Vec<CandidateCommit>) {
    let seq = world.runtime().runner_state().unwrap().issued_seq;
    let now = world.tick();
    let tick = TickCommit {
        tick_seq: u64::try_from(now.monotonic_ns).unwrap(),
        issued_seq: seq,
        day: Default::default(),
        execution_cursor: None,
        candidates,
        families: Vec::new(),
        allocations: Vec::new(),
        positions: Vec::new(),
        plans: Vec::new(),
        cancels: Vec::new(),
        holds: Vec::new(),
        human: Vec::new(),
        human_waits: Vec::new(),
        judge_view: Vec::new(),
    };
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .unwrap();
}

/// The feed reads the runner's stores through what it keeps of them between reads
/// (`alert_feed::forget_kept` drops it): after each move of the stores — ③ arms written past the
/// tier's cap (some at one instant), a revision, the census written again at a later instant, new
/// candidates (one ready, one closed), the ready one closing, and the window moving on past the
/// oldest rows — each market's feed read on what was kept is the feed read from nothing kept.
#[test]
fn a_feed_read_on_what_was_kept_is_a_read_from_nothing_kept() {
    let mut fx = fixture();
    let read = |fx: &Fixture, now_us: i64, market: &str| -> Value {
        alert_feed::feed(
            &fx.config,
            &NameIndex::default(),
            &fx.root,
            Some(market),
            now_us,
        )
        .unwrap()
        .0
    };
    let same = |fx: &Fixture, now_us: i64, step: &str| -> [Value; 2] {
        ["KR", "US"].map(|market| {
            let kept = read(fx, now_us, market);
            alert_feed::forget_kept();
            let cold = read(fx, now_us, market);
            assert_eq!(kept, cold, "{step}: {market}");
            kept
        })
    };
    same(&fx, NOW_US, "the fixture");

    // ③ arms past the cap, pairs of them at one instant; a revision; KR's census again.
    {
        use stock_domain::sqlite::day_records::{AlertEvent, write_alert_event};
        let conn = &mut fx.world.db(stock_runtime::lifecycle::ServiceKind::Runtime);
        let tx = conn.transaction().unwrap();
        let event = |market: &str, kind: &str, subject: &str, symbol: Option<&str>, at_ns: i64| {
            AlertEvent {
                market: market.into(),
                kind: kind.into(),
                subject: subject.into(),
                symbol: symbol.map(str::to_string),
                session: "2023-11-14".into(),
                at_ns,
                code: "W01".into(),
                detail_json: json!({"strategy": "W01@1.0.0"}).to_string(),
            }
        };
        for n in 0..130_i64 {
            for (market, instrument) in [("KR", "KR:000660"), ("US", "US:MSFT")] {
                write_alert_event(
                    &tx,
                    &event(
                        market,
                        "CANDIDATE_ARMED",
                        &format!("{instrument}:W01@1.0.0:arm:{n}"),
                        Some(instrument),
                        BASE_NS - 5 * HOUR + (n / 2) * 30_000_000_000,
                    ),
                )
                .unwrap();
            }
        }
        write_alert_event(
            &tx,
            &AlertEvent {
                code: "PULLBACK".into(),
                detail_json: json!({"revision": "4", "words": "E 210 X 199 revision=4"})
                    .to_string(),
                ..event(
                    "US",
                    "SCENARIO_REVISED",
                    "US:MSFT:W01@1.0.0:arm:3",
                    Some("US:MSFT"),
                    BASE_NS - 3 * HOUR,
                )
            },
        )
        .unwrap();
        write_alert_event(
            &tx,
            &AlertEvent {
                code: "OK".into(),
                detail_json: json!({"judged": 40, "junk": 2, "pass": 35, "pass_partial": 3,
                    "unjudged": 0, "unjudged_ppm": 0, "causes": {}})
                .to_string(),
                ..event(
                    "KR",
                    "JUNK_HEALTH",
                    "KR:2023-11-14",
                    None,
                    BASE_NS - HOUR / 2,
                )
            },
        )
        .unwrap();
        tx.commit().unwrap();
    }
    let [kr, us] = same(&fx, NOW_US, "arms past the cap");
    for feed in [&kr, &us] {
        assert!(
            feed["counts"]["CANDIDATE"]["cut"].as_u64() > Some(0),
            "{}",
            feed["counts"]
        );
    }
    assert_eq!(
        kr["sources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|line| line["name"] == "junk_filter")
            .map(|line| line["status"].clone()),
        Some(json!("OK")),
        "the census written again"
    );

    // New candidates: one ready (armed), one closed; then the ready one closes.
    let t1 = BASE_NS - 2 * HOUR;
    let mut registry = CandidateRegistry::new();
    let ready = discover(&mut registry, "KR:005930", t1);
    ready_and_armed(
        &mut registry,
        &ready,
        "kr-2",
        (t1 + HOUR / 4, t1 + HOUR / 2),
    );
    let gone = discover(&mut registry, "US:AAPL", t1 + 10);
    ready_and_armed(&mut registry, &gone, "us-2", (t1 + HOUR / 4, t1 + HOUR / 2));
    registry
        .close(&gone, CandidateTerminalReason::StructureLost, t1 + HOUR)
        .unwrap();
    commit_candidates(
        &mut fx.world,
        [&ready, &gone]
            .into_iter()
            .map(|id| CandidateCommit {
                record: record_of(&registry, id),
                expected_row_version: None,
            })
            .collect(),
    );
    same(&fx, NOW_US, "new candidates");
    registry
        .close(
            &ready,
            CandidateTerminalReason::ThesisInvalidated,
            t1 + HOUR + 10,
        )
        .unwrap();
    commit_candidates(
        &mut fx.world,
        vec![CandidateCommit {
            record: record_of(&registry, &ready),
            expected_row_version: Some(1),
        }],
    );
    same(&fx, NOW_US, "the ready one closed");

    // The window moves on: the oldest rows leave it.
    same(&fx, NOW_US + 3 * 24 * 3_600_000_000, "three days on");
    let [kr, us] = same(
        &fx,
        NOW_US + 7 * 24 * 3_600_000_000 - 4 * 3_600_000_000,
        "the arms leaving",
    );
    assert!(
        kr["counts"]["CANDIDATE"]["rows"].as_u64() < Some(100)
            || us["counts"]["CANDIDATE"]["rows"].as_u64() < Some(100),
        "{} {}",
        kr["counts"],
        us["counts"]
    );

    // The runner prunes every arm the feed kept (its newest included) and arms again: the new
    // rows take the freed rowids, the newest kept one's among them — read whole, not above it.
    let later = NOW_US + 7 * 24 * 3_600_000_000 - 4 * 3_600_000_000;
    {
        use stock_domain::sqlite::day_records::{AlertEvent, prune_before, write_alert_event};
        let conn = &mut fx.world.db(stock_runtime::lifecycle::ServiceKind::Runtime);
        let tx = conn.transaction().unwrap();
        prune_before(&tx, BASE_NS).unwrap();
        for n in 0..3_i64 {
            for (market, instrument) in [("KR", "KR:000660"), ("US", "US:MSFT")] {
                write_alert_event(
                    &tx,
                    &AlertEvent {
                        market: market.into(),
                        kind: "CANDIDATE_ARMED".into(),
                        subject: format!("{instrument}:W01@1.0.0:rearm:{n}"),
                        symbol: Some(instrument.to_string()),
                        session: "2023-11-20".into(),
                        at_ns: BASE_NS + 6 * 24 * HOUR + n * 1_000_000_000,
                        code: "W01".into(),
                        detail_json: json!({"strategy": "W01@1.0.0"}).to_string(),
                    },
                )
                .unwrap();
            }
        }
        tx.commit().unwrap();
    }
    let [kr, us] = same(&fx, later, "pruned and armed again");
    for feed in [&kr, &us] {
        assert_eq!(
            feed["counts"]["CANDIDATE"]["cut"],
            json!(0),
            "{}",
            feed["counts"]
        );
    }
}
