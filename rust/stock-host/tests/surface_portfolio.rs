//! `plan/UI.md` §18 — the portfolio read model over a state directory the production writers
//! filled (the review, measure and attribution models went with FIX-1025 E8).
//!
//! The fixture is `support/world.rs`'s two in-process services: a KR and a US Shadow account;
//! on KR one lot bought and sold through the whole execution path (a closed trade with a
//! realized outcome), then a second lot bought and left open with its position state (no
//! decision run is sealed: runtime generation 29). US is opened and
//! left flat: the same depth with nothing in it, stated as zero rows rather than as a missing
//! section.
//!
//! Goldens live in `tests/fixtures/runtime/golden/` beside the §16 ones (the
//! desk's vitest and FIXTURE mode read them); `STOCK_HOST_UPDATE_GOLDEN=1`
//! rewrites them.

#[path = "support/world.rs"]
mod world;

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use stock_domain::candidate::CandidateId;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_domain::scenario::Horizon;
use stock_execution::LotId;
use stock_host::execution::{CrashPoint, PositionCommit, TickCommit};
use stock_host::legacy_import::Importer;
use stock_host::surface_http::briefing::NameIndex;
use stock_host::surface_http::runtime::portfolio;
use stock_host::surface_http::runtime::{self, RuntimeConfig};
use stock_host::surface_http::{ServeConfig, parse_bind, start};
use stock_position::{
    LadderStage, PlannedLadder, PositionOpen, PositionState, Purpose, Reservation,
    ReservationClass, Sleeve,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use world::*;

const EXIT: i64 = 1_100;
const EXIT_FEE: i64 = 60;

/// One runner tick that carries `positions` (no decision run: runtime generation 29).
fn commit_positions(world: &mut World, positions: Vec<PositionCommit>) {
    let seq = world.runtime().runner_state().unwrap().issued_seq;
    let now = world.tick();
    let tick = TickCommit {
        tick_seq: u64::try_from(now.monotonic_ns).unwrap(),
        issued_seq: seq,
        positions,
        ..TickCommit::default()
    };
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .unwrap();
}

fn open_state(shares: i64, stop: i64) -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin("W01"),
        instrument_id: instrument(),
        qty: qty(shares),
        avg_price: price(PRICE),
        initial_stop: Some(price(stop)),
        initial_risk_1r: money((PRICE - stop) * shares),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, qty(shares), price(PRICE))
            .unwrap(),
        opened_at_seq: ordering(1),
        clock_ns: 1_000,
    })
    .unwrap()
}

fn shadow_config(dir: &Path) -> PathBuf {
    let instrument = |id: &str, market: &str, symbol: &str| json!({"instrument_id": id, "venue_symbol": {"market": market, "symbol": symbol, "valid_from_ns": 0, "valid_to_ns": null}});
    let document = json!({
        "schema": "shadow_config.v1",
        "instruments": [instrument("KR:005930", "KR", "005930"), instrument("US:AAPL", "US", "AAPL")],
    });
    let path = dir.join("shadow_config.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    path
}

struct Fixture {
    world: World,
    config: RuntimeConfig,
    names: NameIndex,
    _repo: legacy_repo::LegacyRepo,
}

fn fixture() -> Fixture {
    let mut world = World::new();
    world.initialize(&kr());
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_500_000, 2).unwrap(), now)
        .unwrap();

    // Session 1: a round trip, flat at its end.
    let mut entry = ScriptAdapter::filling("fill-in-1");
    world.buy("W01", "i-in-1", "lot-kr-1", 30, &mut entry, 1);
    let mut exit = ScriptAdapter::filling_at("fill-out-1", EXIT, EXIT_FEE);
    world.sell(
        "W01",
        "i-out-1",
        "lot-kr-1",
        30,
        Purpose::Exit,
        &mut exit,
        20,
    );

    // Session 2: a lot bought and held, its position state and management memory (the
    // entry's stage, X 960 over H 950, the zone machine not yet judged), the run open.
    let mut entry = ScriptAdapter::filling("fill-in-2");
    world.buy("W01", "i-in-2", "lot-kr-2", 20, &mut entry, 30);
    let lot = CandidateId::new("KR:005930", "W01", "1.0.0", "SWING", Horizon::Weeks, 1).unwrap();
    let mut memory = manage_sidecar(
        MarketId::Kr,
        &lot,
        "i-in-2",
        LadderStage::InitialRisk,
        ("2023-11-16", "2023-11-16", 1),
    );
    memory["entry_structure_lo"] = json!(price(960));
    commit_positions(
        &mut world,
        vec![PositionCommit {
            position_id: format!("{ACCOUNT_KR}:lot-kr-2"),
            account_id: ACCOUNT_KR.into(),
            lot_id: LotId::new("lot-kr-2").unwrap(),
            state: open_state(20, 950),
            sidecar: memory,
            applied_cursor: 0,
            expected_row_version: None,
        }],
    );

    let repo = legacy_repo::LegacyRepo::full("review-names");
    let mut importer = Importer::new(repo.root());
    importer.poll_at(legacy_repo::now_a());
    let names = NameIndex::build(
        &importer.sources.kr_master.outcome,
        &importer.sources.us_master.outcome,
    );
    let config = RuntimeConfig {
        state_dirs: vec![world.dir.0.clone()],
        shadow_configs: vec![shadow_config(&world.dir.0)],
    };
    Fixture {
        world,
        config,
        names,
        _repo: repo,
    }
}

/// The poll's clock: just after the world's own instants.
const NOW_US: i64 = BASE_NS / 1_000 + 1_000_000;

fn normalized(value: &Value, state: &Path) -> Value {
    let text = state.display().to_string();
    let escaped = text.replace('\\', "\\\\");
    let raw = serde_json::to_string(value).unwrap();
    let raw = raw.replace(&escaped, "<state>").replace(&text, "<state>");
    serde_json::from_str(&raw).unwrap()
}

fn golden(name: &str, answer: runtime::Answer, state: &Path) -> Value {
    let (data, files) = answer.unwrap();
    // A golden pins the file, not this platform's separator.
    let text = state.display().to_string();
    let files: Vec<Value> = files
        .iter()
        .map(|f| {
            let path = f.path.replace(&text, "<state>").replace('\\', "/");
            json!({"name": f.name, "path": path, "status": f.status.code(), "blank_reason": f.blank_reason})
        })
        .collect();
    let actual = normalized(&json!({"data": data, "files": files}), state);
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

#[test]
fn golden_portfolio_for_both_markets() {
    let fx = fixture();
    let state = fx.world.dir.0.clone();
    let kr = golden(
        "runtime_portfolio_kr",
        portfolio::portfolio(&fx.config, &fx.names, Some("KR"), NOW_US),
        &state,
    );
    let us = golden(
        "runtime_portfolio_us",
        portfolio::portfolio(&fx.config, &fx.names, Some("US"), NOW_US),
        &state,
    );
    // SB-52: no `null` of the two models without its reason beside it.
    for (name, model) in [("runtime_portfolio_kr", &kr), ("runtime_portfolio_us", &us)] {
        let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&model["data"]);
        assert!(
            unreasoned.is_empty(),
            "{name}: null without a reason at {unreasoned:?}"
        );
        // FIX-1025 E8: the session curve, the per-name attribution and the gap notes are gone.
        for gone in ["sessions", "nav_history", "attribution", "gaps"] {
            assert!(model["data"].get(gone).is_none(), "{name}: {gone}");
        }
    }

    // The held lot: one SWING position whose cost is the account's deployed.
    assert_eq!(kr["data"]["holdings"].as_array().unwrap().len(), 1);
    assert_eq!(kr["data"]["allocation"]["sleeves_match_deployed"], true);
    let shares: i64 = kr["data"]["allocation"]["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["share_bp"].as_i64().unwrap())
        .sum();
    assert!(shares <= 10_000 && shares > 9_990, "{shares}");
    // The closed trade's realized P&L is the account's own: 30 × (1,100 − 1,000) less the 50
    // entry and the 60 exit fee.
    let realized = (30 * (EXIT - PRICE) - FEE - EXIT_FEE).to_string();
    assert_eq!(kr["data"]["account"]["realized_pnl"], realized, "{}", kr["data"]["account"]);

    // US: the same model at the same depth, empty as a fact, not missing.
    assert_eq!(us["data"]["account"]["currency"], "USD");
    assert_eq!(us["data"]["holdings"], json!([]));

    // P4's holding states its management memory: the runner's record of the lot.
    let thesis = &kr["data"]["holdings"][0]["thesis"];
    assert_eq!(thesis["basis"], "MANAGE_MEMORY");
    assert_eq!(thesis["memory"]["stage"], "INITIAL_RISK", "{thesis}");
    assert_eq!(thesis["memory"]["entry_structure_lo"], "960", "{thesis}");
    assert_eq!(kr["data"]["risk_budget"]["positions"], 1);
}

/// 2026-10-28 (01:30 KST, US session): 24 of 26 held rows were marked at the 10-26 close while
/// the broker's rows in the same answer were seconds old. A held row's mark now takes the
/// broker's 현재가 on the account's holding row of the balance answer the portfolio shows
/// (`broker_holdings`, the same read): fresh = `BROKER_ROW` LIVE; five minutes old (no fresher
/// quote, no newer close) = `BROKER_ROW` STALE with its own why; no row of the symbol, or no
/// positive price on it = the chain as before.
#[test]
fn a_held_row_is_marked_by_the_brokers_holding_row() {
    let fx = fixture();
    let state = fx.world.dir.0.clone();
    let now_ns = NOW_US * 1_000;
    let read = || {
        let (data, _) =
            portfolio::portfolio(&fx.config, &fx.names, Some("KR"), NOW_US).expect("portfolio");
        data
    };
    let answer = |rows: Value, as_of: i64| {
        let doc = json!({
            "schema": stock_host::shadow_config::PAPER_STATUS_SCHEMA,
            "venues": [{
                "account_id": ACCOUNT_KR,
                "broker_cash": {"balance": {
                    "source_tr": "VTTC8434R", "as_of_ns": as_of, "holdings": rows,
                }},
            }],
        });
        std::fs::write(
            state.join(stock_host::shadow_config::PAPER_STATUS_FILE),
            serde_json::to_vec(&doc).unwrap(),
        )
        .unwrap();
        read()
    };
    let held = |price: &str| {
        json!([{"symbol": "005930", "instrument_id": "KR:005930", "qty": 20, "price": price,
                "purchase_amount": "20000"}])
    };
    // Before: no broker answer — the chain's own (no quote, no lake read: no mark).
    let before = read();
    let before_mark = before["holdings"][0]["valuation"]["mark"].clone();
    assert_eq!(before_mark["status"], "MISSING", "{before_mark}");

    // Fresh (2 s): the broker's row, live, and the lot valued at it (20 × 1 015).
    let fresh = answer(held("1015"), now_ns - 2_000_000_000);
    let lot = &fresh["holdings"][0]["valuation"];
    assert_eq!(lot["mark"]["source"], "BROKER_ROW", "{lot}");
    assert_eq!(lot["mark"]["price"], "1015", "{lot}");
    assert_eq!(lot["mark"]["status"], "LIVE", "{lot}");
    assert_eq!(lot["market_value"], "20300", "{lot}");
    // The row the table shows beside the lot is that same answer's.
    assert_eq!(fresh["broker_holdings"]["status"], "READY");
    assert_eq!(fresh["holdings"][0]["broker"]["price"], "1015");

    // Five minutes old: still the broker's row (nothing newer), marked stale, said so.
    let stale = answer(held("1015"), now_ns - 300_000_000_000);
    let mark = &stale["holdings"][0]["valuation"]["mark"];
    assert_eq!(mark["source"], "BROKER_ROW", "{mark}");
    assert_eq!(mark["status"], "STALE", "{mark}");
    assert!(
        mark["blank_reason"]
            .as_str()
            .is_some_and(|why| why.starts_with("증권사 잔고 현재가 기준(")),
        "{mark}"
    );

    // No row of the symbol, or a row with no positive price: the chain as before — never 0.
    for rows in [
        json!([{"symbol": "000660", "qty": 5, "price": "200000", "purchase_amount": "1000000"}]),
        held("0"),
    ] {
        let none = answer(rows, now_ns - 2_000_000_000);
        let mark = &none["holdings"][0]["valuation"]["mark"];
        assert_eq!(mark["source"], before_mark["source"], "{mark}");
        assert_eq!(mark["price"], before_mark["price"], "{mark}");
        assert_eq!(mark["status"], "MISSING", "{mark}");
    }
}

#[test]
fn an_unconfigured_or_unknown_market_is_said_not_emptied() {
    let names = NameIndex::default();
    let empty = RuntimeConfig::default();
    let (data, _) = portfolio::portfolio(&empty, &names, Some("KR"), NOW_US).unwrap();
    assert!(data["account"].is_null());
    assert!(data["holdings"].is_null());
    assert!(data["blank_reason"].is_string());
    assert!(matches!(
        portfolio::portfolio(&empty, &names, Some("JP"), NOW_US),
        Err(runtime::Refused::Invalid(..))
    ));
    assert!(matches!(
        portfolio::portfolio(&empty, &names, None, NOW_US),
        Err(runtime::Refused::Invalid(..))
    ));
}

// ── HTTP ────────────────────────────────────────────────────────────────────

async fn get(addr: SocketAddr, path: &str) -> (u16, Value) {
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut raw))
        .await
        .expect("response within 10 s")
        .unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(raw[..split].to_vec()).unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let mut body = raw[split + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        let mut out = Vec::new();
        let mut data = &body[..];
        loop {
            let end = data.windows(2).position(|w| w == b"\r\n").unwrap();
            let size = usize::from_str_radix(std::str::from_utf8(&data[..end]).unwrap().trim(), 16)
                .unwrap();
            data = &data[end + 2..];
            if size == 0 {
                break;
            }
            out.extend_from_slice(&data[..size]);
            data = &data[size + 2..];
        }
        body = out;
    }
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_server_serves_the_portfolio_as_runtime_source() {
    let fx = fixture();
    let repo = legacy_repo::LegacyRepo::full("review-http");
    let running = start(ServeConfig {
        bind: parse_bind("127.0.0.1:0").unwrap(),
        repo_root: repo.root().to_path_buf(),
        assets: repo.root().join("dist"),
        poll: Duration::from_millis(100),
        runtime: fx.config.clone(),
    })
    .await
    .unwrap();
    let addr = running.addr;
    for market in ["KR", "US"] {
        for (path, schema) in [("portfolio", "ui.runtime_portfolio.v1")] {
            let (status, body) =
                get(addr, &format!("/api/v1/runtime/{path}?market={market}")).await;
            assert_eq!(status, 200, "{path} {market}: {body}");
            assert_eq!(body["schema"], schema);
            assert_eq!(body["source"]["kind"], "RUNTIME");
            assert_eq!(body["data"]["market"], market);
        }
    }
    let (status, _) = get(addr, "/api/v1/runtime/portfolio?market=JP").await;
    assert_eq!(status, 422);
    // FIX-1025 E8: the measurement routes are gone.
    for gone in ["review", "measure", "setup-performance", "observations", "no-trade"] {
        let (status, _) = get(addr, &format!("/api/v1/runtime/{gone}?market=KR")).await;
        assert_eq!(status, 404, "{gone}");
    }
    // `account=`: the named account, unknown 404, blank 422 (the account models' rule).
    for path in ["portfolio"] {
        let (status, body) = get(
            addr,
            &format!("/api/v1/runtime/{path}?market=KR&account={ACCOUNT_KR}"),
        )
        .await;
        assert_eq!(status, 200, "{path}: {body}");
        assert_eq!(
            body["data"]["account"]["account_id"], ACCOUNT_KR,
            "{path}: {body}"
        );
        let (status, body) = get(
            addr,
            &format!("/api/v1/runtime/{path}?market=KR&account=KR-NOBODY"),
        )
        .await;
        assert_eq!(status, 404, "{path}: {body}");
        let (status, body) = get(addr, &format!("/api/v1/runtime/{path}?market=KR&account=")).await;
        assert_eq!(status, 422, "{path}: {body}");
    }
    running.stop().await.unwrap();
}

/// The default account of the portfolio tab is the market's
/// declared paper (모의투자) account (정민님 2026-10-21 — no Shadow account; the
/// account models' rule, `RuntimeRead::select_account`), `account=` names
/// another, and a market with several accounts but no paper declaration says
/// so instead of guessing.
#[test]
fn the_declared_paper_account_is_the_default_and_account_names_another() {
    let mut fx = fixture();
    let declared = fx.world.dir.0.join("paper_shadow_config.json");
    std::fs::write(
        &declared,
        serde_json::to_vec_pretty(&json!({
            "schema": "shadow_config.v1",
            "instruments": [],
            "paper": [{"account_id": "KR-PAPER-1", "market": "KR"}],
        }))
        .unwrap(),
    )
    .unwrap();
    fx.config.shadow_configs.push(declared);
    let now = fx.world.tick();
    let paper_kr =
        stock_execution::AccountKey::new("KR-PAPER-1", stock_domain::market::MarketId::Kr).unwrap();
    let paper_us =
        stock_execution::AccountKey::new("US-PAPER-1", stock_domain::market::MarketId::Us).unwrap();
    fx.world
        .runtime()
        .initialize_execution_account(&paper_kr, Money::new(100_000_000, 0).unwrap(), now)
        .unwrap();
    fx.world
        .runtime()
        .initialize_execution_account(&paper_us, Money::new(1_500_000, 2).unwrap(), now)
        .unwrap();

    // KR: the declared paper account is the default; `account=` names the other.
    let (data, _) = portfolio::portfolio(&fx.config, &fx.names, Some("KR"), NOW_US).unwrap();
    assert_eq!(data["account"]["account_id"], "KR-PAPER-1", "{data}");
    let (data, _) =
        portfolio::portfolio_for(&fx.config, &fx.names, Some("KR"), Some(ACCOUNT_KR), NOW_US).unwrap();
    assert_eq!(data["account"]["account_id"], ACCOUNT_KR, "{data}");
    // `account=` as the account models take it: unknown is nothing by that
    // id (404), blank is out of contract (422).
    {
        let read = portfolio::portfolio_for;
        match read(&fx.config, &fx.names, Some("KR"), Some("KR-NOBODY"), NOW_US) {
            Err(runtime::Refused::NotFound(reason)) => {
                assert!(reason.contains("KR-NOBODY"), "{reason}");
            }
            other => panic!("unknown account: {other:?}"),
        }
        assert!(matches!(
            read(&fx.config, &fx.names, Some("KR"), Some(""), NOW_US),
            Err(runtime::Refused::Invalid("INVALID_ACCOUNT", _))
        ));
    }

    // US: two accounts and no paper declaration — no default, and the reason
    // says how to name one.
    let (data, _) = portfolio::portfolio(&fx.config, &fx.names, Some("US"), NOW_US).unwrap();
    assert!(data["account"].is_null(), "{data}");
    assert!(
        data["blank_reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("account=")),
        "{data}"
    );
    let (data, _) =
        portfolio::portfolio_for(&fx.config, &fx.names, Some("US"), Some(ACCOUNT_US), NOW_US)
            .unwrap();
    assert_eq!(data["account"]["account_id"], ACCOUNT_US, "{data}");
}

/// DESK-1101-RUN P0-9: the KR portfolio answer over a runner database shaped as the desk's on
/// 2026-11-01 (`pre-deploy-20261101a` runtime.sqlite, read with `immutable=1`): 13 open lots and
/// 54,708 `manage_hold_record` rows, 21,392 of them the open lots' — interleaved by tick, as the
/// runner appends them — and no capital-action (rebase) note among them. The serve log of
/// 2026-11-01 put the answer's `notes` part (the lots' rebase-note reads) at 1.8–3.2 s a read.
/// Prints the answer's first and later times, and what the per-lot rebase-note query of the
/// 2026-10 reader costs on the same rows (the rows it visits and its time) for comparison.
#[test]
#[ignore = "writes ~54 k hold rows into a temp runner database and times the portfolio answer"]
fn bench_portfolio_over_a_months_hold_records() {
    const LOTS: usize = 13;
    const GONE: usize = 20;
    const TICKS: i64 = 1_650;
    let mut fx = fixture();
    // 12 more lots bought through the execution path beside the fixture's open `lot-kr-2`.
    let lot_ids: Vec<String> = (3..LOTS + 2).map(|n| format!("lot-kr-{n}")).collect();
    for (n, lot) in lot_ids.iter().enumerate() {
        let seq = 40 + u64::try_from(n).unwrap();
        let mut entry = ScriptAdapter::filling(&format!("fill-in-b{n}"));
        fx.world
            .buy("W01", &format!("i-in-b{n}"), lot, 20, &mut entry, seq);
    }
    let candidate =
        CandidateId::new("KR:005930", "W01", "1.0.0", "SWING", Horizon::Weeks, 1).unwrap();
    let commits = lot_ids
        .iter()
        .map(|lot| PositionCommit {
            position_id: format!("{ACCOUNT_KR}:{lot}"),
            account_id: ACCOUNT_KR.into(),
            lot_id: LotId::new(lot).unwrap(),
            state: open_state(20, 950),
            sidecar: manage_sidecar(
                MarketId::Kr,
                &candidate,
                "i-in-2",
                LadderStage::InitialRisk,
                ("2023-11-16", "2023-11-16", 1),
            ),
            applied_cursor: 0,
            expected_row_version: None,
        })
        .collect();
    commit_positions(&mut fx.world, commits);

    // The hold rows: one per lot per tick (open lots and lots long closed), no rebase note.
    let open: Vec<String> = std::iter::once("lot-kr-2".to_string())
        .chain(lot_ids.iter().cloned())
        .map(|lot| format!("{ACCOUNT_KR}:{lot}"))
        .collect();
    let gone: Vec<String> = (0..GONE)
        .map(|n| format!("{ACCOUNT_KR}:lot:gone-{n}:S04_SWING_BREAKOUT@1.10.0:D1_SETUP_A6_T2"))
        .collect();
    let path = fx.world.dir.0.join("runtime.sqlite");
    let started = Instant::now();
    {
        let mut conn = rusqlite::Connection::open(&path).unwrap();
        conn.busy_timeout(Duration::from_secs(10)).unwrap();
        let tx = conn.transaction().unwrap();
        {
            let mut insert = tx
                .prepare(
                    "INSERT INTO manage_hold_record (position_id, account_id, instrument_id, \
                     candidate_id, decided_at_ns, ordinal, cause, reason, detail_json) \
                     VALUES (?1, ?2, 'KR:005930', 'KR:005930|W01|1.0.0|SWING|WEEKS|1', ?3, 0, \
                     'LATTICE', 'UNKNOWN_PASSED', ?4)",
                )
                .unwrap();
            for tick in 0..TICKS {
                let at = BASE_NS + tick * 1_000_000_000;
                let text = format!("tick {tick}: the band's verdict is not known yet — kept");
                let detail = json!({ "text": text }).to_string();
                for id in open.iter().chain(&gone) {
                    insert
                        .execute(rusqlite::params![id, ACCOUNT_KR, at, detail])
                        .unwrap();
                }
            }
        }
        tx.commit().unwrap();
    }
    let seeded_ms = started.elapsed().as_millis();
    let reader = rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .unwrap();
    let total: i64 = reader
        .query_row("SELECT count(*) FROM manage_hold_record", [], |r| r.get(0))
        .unwrap();
    let mut visited = 0_i64;
    for id in &open {
        visited += reader
            .query_row(
                "SELECT count(*) FROM manage_hold_record WHERE position_id = ?1",
                [id],
                |r| r.get::<_, i64>(0),
            )
            .unwrap();
    }

    let read = || {
        let started = Instant::now();
        let (data, _) = portfolio::portfolio(&fx.config, &fx.names, Some("KR"), NOW_US).unwrap();
        (started.elapsed().as_secs_f64() * 1_000.0, data)
    };
    let (cold_ms, data) = read();
    let holdings = data["holdings"].as_array().unwrap();
    assert_eq!(holdings.len(), LOTS, "{data}");
    for row in holdings {
        assert_eq!(row["rebase_notes"], json!([]), "{row}");
    }
    let mut warm: Vec<f64> = (0..15).map(|_| read().0).collect();
    warm.sort_by(f64::total_cmp);

    // The 2026-10 reader's per-lot query on the same rows (a fresh read-only connection, as each
    // desk answer opens one).
    let old = rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .unwrap();
    let started = Instant::now();
    for id in &open {
        let mut statement = old
            .prepare(
                "SELECT reason, decided_at_ns, detail_json FROM manage_hold_record \
                 WHERE position_id = ?1 AND reason IN ('HUMAN_TP_REBASED', 'PM_REBASE_MEMORY_DROPPED') \
                 ORDER BY decided_at_ns DESC, ordinal DESC LIMIT 20",
            )
            .unwrap();
        let found = statement
            .query_map([id], |r| r.get::<_, String>(0))
            .unwrap()
            .count();
        assert_eq!(found, 0);
    }
    let old_ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "BENCH portfolio KR: lots={LOTS} hold_rows={total} (the open lots' {visited}; seeded in \
         {seeded_ms} ms) | answer cold {cold_ms:.1} ms, warm p50 {:.1} ms p95 {:.1} ms max {:.1} ms \
         | the 2026-10 per-lot rebase query over these lots: {old_ms:.1} ms, {visited} rows visited",
        warm[warm.len() / 2],
        warm[warm.len() * 95 / 100],
        warm[warm.len() - 1],
    );
}
