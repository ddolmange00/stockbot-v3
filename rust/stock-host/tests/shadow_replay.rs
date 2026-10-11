//! Offline replay of a Shadow session over the production composition — the
//! deployed `shadow_config.v1` (its boot document, lake root, accounts, feeds,
//! tails, bar lanes and derivations), the registered strategy packages, the
//! runner and execd's Shadow venue as the two services run them — in one
//! process, on a scripted clock, against a fresh state directory. Nothing is
//! started: no pipe, no supervisor, no collector; the lake is read only.
//!
//! What it answers is the operating question "how far did the day get": the
//! runner's candidates, scenarios, entry steps, No-Trade reasons, plans and
//! intents, and execd's submissions and Shadow fills, from the tape the
//! collector actually recorded. It never runs in the ordinary suite
//! (`#[ignore]`) and needs the operator's files:
//!
//! | variable | what |
//! |---|---|
//! | `SHADOW_REPLAY_CONFIG` | the deployed `shadow_config.json` (its sha256 is computed) |
//! | `SHADOW_REPLAY_OPERATOR` | the deployed operator file (`deploy.toml`): its `paths.packages` are registered and each source's `strategy_id@version` activated — what `stockctl deploy init` deployed |
//! | `SHADOW_REPLAY_PACKAGES` | instead of the operator file, `ID@VERSION,…` from this repository's `strategies/packages` |
//! | `SHADOW_REPLAY_STATE` | a directory that does not exist yet: the fresh state |
//! | `SHADOW_REPLAY_FROM` / `SHADOW_REPLAY_UNTIL` | RFC 3339 instants (the boot, the last step) |
//! | `SHADOW_REPLAY_STEP_MS` | the scripted clock's step (default 1000) |
//! | `SHADOW_REPLAY_REPORT` | optional JSONL file of every step that did something |
//!
//! Exactly one of `SHADOW_REPLAY_OPERATOR` and `SHADOW_REPLAY_PACKAGES`: the
//! replay runs the deployment's packages, never every version the
//! repository holds — a version the deployment does not run is not the day's
//! decision, and one this build cannot compile yet would refuse the register.
//!
//! ```text
//! SHADOW_REPLAY_CONFIG=C:/stock/deploy/shadow_config.json \
//! SHADOW_REPLAY_OPERATOR=C:/stock/etc/deploy.toml \
//! SHADOW_REPLAY_STATE=C:/stock/tmp/replay-kr \
//! SHADOW_REPLAY_FROM=2026-09-28T08:30:00+09:00 SHADOW_REPLAY_UNTIL=2026-09-28T15:45:00+09:00 \
//! cargo test --release -p stock-host --test shadow_replay -- --ignored --nocapture
//! ```
//!
//! The venue's quotes and prints and the runner's tape are what the lake holds
//! for the day — the collector's actual subscriptions, not what a different
//! deployment would have subscribed. The replay is therefore the recorded
//! day, re-decided by this build.

#[path = "support/world.rs"]
mod world;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use sha2::{Digest, Sha256};
use stock_domain::error::DomainError;
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterId};
use stock_host::composition::hot_set::HotSetPublisher;
use stock_host::composition::runner::Runner;
use stock_host::deploy::OperatorFile;
use stock_host::packages::{self, Member};
use stock_host::service::{Clock, HostService, Result as HostResult, Time};
use stock_host::shadow_config::{ShadowConfig, ShadowExecd};
use stock_runtime::lifecycle::ServiceKind;
use world::{clock_policy, synchronized};

const NS: i64 = 1_000_000_000;
const DAY: i64 = 86_400 * NS;

struct Script(Time);

impl Clock for Script {
    fn sample(&mut self) -> HostResult<Time> {
        Ok(self.0)
    }
}

struct At(i64);

impl LeaseClock for At {
    fn now_ns(&self) -> Result<i64, DomainError> {
        Ok(self.0)
    }
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is required"))
}

fn instant(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text)
        .unwrap_or_else(|error| panic!("{text}: {error}"))
        .timestamp_nanos_opt()
        .expect("in range")
}

/// The deployed strategy sources (module doc): the operator file's
/// `paths.packages`, read as `stockctl deploy init` reads them
/// ([`OperatorFile`]), or the repository's
/// `strategies/packages/<ID>/<VERSION>/strategy.toml` of each listed member.
fn deployed_sources() -> Vec<PathBuf> {
    let operator = std::env::var("SHADOW_REPLAY_OPERATOR").ok();
    let listed = std::env::var("SHADOW_REPLAY_PACKAGES").ok();
    match (operator, listed) {
        (Some(path), None) => {
            let text =
                std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
            let operator: OperatorFile =
                toml::from_str(&text).unwrap_or_else(|error| panic!("{path}: {error}"));
            assert!(
                !operator.paths.packages.is_empty(),
                "{path}: paths.packages names no strategy source"
            );
            operator.paths.packages
        }
        (None, Some(list)) => {
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../strategies/packages");
            let sources: Vec<PathBuf> = list
                .split(',')
                .map(str::trim)
                .filter(|member| !member.is_empty())
                .map(|member| {
                    let (id, version) = member
                        .split_once('@')
                        .unwrap_or_else(|| panic!("{member}: not ID@VERSION"));
                    let source = root.join(id).join(version).join("strategy.toml");
                    assert!(source.exists(), "{member}: no {}", source.display());
                    source
                })
                .collect();
            assert!(
                !sources.is_empty(),
                "SHADOW_REPLAY_PACKAGES names no member"
            );
            sources
        }
        (Some(_), Some(_)) => {
            panic!("SHADOW_REPLAY_OPERATOR and SHADOW_REPLAY_PACKAGES are exclusive")
        }
        (None, None) => panic!(
            "SHADOW_REPLAY_OPERATOR (the deployed deploy.toml) or SHADOW_REPLAY_PACKAGES \
             (ID@VERSION,...) is required: the replay runs the deployment's packages"
        ),
    }
}

/// One member per source, the `strategy_id@version` its `[identity]` states —
/// what deploy init activates for each source it registers. Two versions of
/// one strategy are refused: an active set holds one.
fn members(sources: &[PathBuf]) -> Vec<Member> {
    let mut seen = BTreeSet::new();
    sources
        .iter()
        .map(|source| {
            let text = std::fs::read_to_string(source)
                .unwrap_or_else(|error| panic!("{}: {error}", source.display()));
            let file: toml::Value = toml::from_str(&text)
                .unwrap_or_else(|error| panic!("{}: {error}", source.display()));
            let field = |name: &str| {
                file.get("identity")
                    .and_then(|identity| identity.get(name))
                    .and_then(toml::Value::as_str)
                    .unwrap_or_else(|| panic!("{}: no identity.{name}", source.display()))
                    .to_string()
            };
            let (id, version) = (field("strategy_id"), field("version"));
            assert!(
                seen.insert(id.clone()),
                "{id}: two versions in one deployment"
            );
            Member::parse(&format!("{id}@{version}")).expect("member")
        })
        .collect()
}

/// Every frame both services committed, moved to the other and acknowledged.
fn pump(runtime: &mut HostService, execd: &mut HostService, now: Time) {
    for _ in 0..256 {
        let mut moved = false;
        for frame in runtime.replay(now).expect("runtime replay") {
            moved = true;
            if let Some(ack) = execd.receive_frame(frame, now).expect("execd receives") {
                runtime
                    .receive_frame(ack, now)
                    .expect("runtime takes the ack");
            }
        }
        for frame in execd.replay(now).expect("execd replay") {
            moved = true;
            if let Some(ack) = runtime.receive_frame(frame, now).expect("runtime receives") {
                execd.receive_frame(ack, now).expect("execd takes the ack");
            }
        }
        if !moved {
            return;
        }
    }
    panic!("execution frames never settled");
}

fn count(db: &Connection, sql: &str) -> Vec<(String, i64)> {
    let mut stmt = db.prepare(sql).expect(sql);
    stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })
    .expect(sql)
    .collect::<Result<_, _>>()
    .expect(sql)
}

#[test]
#[ignore = "operator files and a long run; see the module doc"]
fn replay_a_shadow_session() {
    let config_path = PathBuf::from(env("SHADOW_REPLAY_CONFIG"));
    let state = PathBuf::from(env("SHADOW_REPLAY_STATE"));
    let from = instant(&env("SHADOW_REPLAY_FROM"));
    let until = instant(&env("SHADOW_REPLAY_UNTIL"));
    let step = std::env::var("SHADOW_REPLAY_STEP_MS")
        .ok()
        .map_or(1_000, |ms| ms.parse::<i64>().expect("step ms"))
        * 1_000_000;
    let mut report = std::env::var("SHADOW_REPLAY_REPORT")
        .ok()
        .map(|path| std::fs::File::create(path).expect("report file"));
    assert!(!state.exists(), "SHADOW_REPLAY_STATE must not exist yet");
    std::fs::create_dir_all(&state).expect("state dir");
    let sha256 = hex::encode(Sha256::digest(
        std::fs::read(&config_path).expect("shadow config"),
    ));
    // The monotonic frame starts one second before the boot.
    let time = |unix_ns: i64| Time {
        monotonic_ns: unix_ns - from + NS,
        unix_ns,
    };

    // What `stockctl deploy init` and `stockctl packages register/activate`
    // leave behind: runtime.sqlite with the packages deployed.
    sqlite::open_with_wal_at(
        &state.join(packages::RUNTIME_DATABASE),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        sqlite::durability_for(WriterId::StockRuntime),
        from - 60 * NS,
        LeasePolicy::DEFAULT,
    )
    .expect("runtime.sqlite")
    .release_lease()
    .expect("released");
    let sources = deployed_sources();
    let members = members(&sources);
    eprintln!("replaying {members:?}");
    packages::register(&state, &sources, &At(from - 50 * NS), "shadow-replay")
        .expect("packages register");
    packages::activate(&state, &members, 0, &At(from - 40 * NS), "shadow-replay")
        .expect("packages activate");

    let now = time(from);
    let mut execd = HostService::open(
        &state,
        ServiceKind::Execd,
        "replay",
        now,
        LeasePolicy::DEFAULT,
        DAY,
    )
    .expect("execd opens");
    let mut runtime = HostService::open(
        &state,
        ServiceKind::Runtime,
        "replay",
        now,
        LeasePolicy::DEFAULT,
        DAY,
    )
    .expect("runtime opens");
    runtime.note_clock_sync(Ok(synchronized(now)), &clock_policy(), now);
    let hello_runtime = runtime.begin_connection(now).expect("runtime hello");
    let hello_execd = execd.begin_connection(now).expect("execd hello");
    runtime
        .receive_frame(hello_execd, now)
        .expect("runtime takes hello");
    execd
        .receive_frame(hello_runtime, now)
        .expect("execd takes hello");

    let runtime_config = ShadowConfig::load(&config_path, &sha256).expect("shadow config");
    runtime_config
        .initialize_accounts(&mut runtime, now)
        .expect("accounts");
    let budget = runtime_config.budget();
    let boot_started = std::time::Instant::now();
    let mut runner = Runner::boot(
        &mut runtime,
        runtime_config
            .runner_config("shadow-replay", now)
            .expect("runner config"),
        now,
    )
    .expect("the runner boots");
    runner.place_instruments(runtime_config.instrument_markets());
    eprintln!("booted in {:?}", boot_started.elapsed());
    let mut demand = HotSetPublisher::new(&state, "shadow-replay");
    let venue_config = ShadowConfig::load(&config_path, &sha256).expect("shadow config");
    let mut venue = ShadowExecd::new(venue_config, &execd, now)
        .expect("the venue opens")
        .following_demand(&state);

    let mut totals: BTreeMap<&str, i64> = BTreeMap::new();
    // Wall time of each part of a step, ms: the loop-blocking question.
    let mut runner_ms: Vec<u128> = Vec::new();
    let mut venue_ms: Vec<u128> = Vec::new();
    let mut pump_ms: Vec<u128> = Vec::new();
    let mut next_progress = from + 3_600 * NS;
    let mut at = from;
    let mut clock = Script(now);
    let started = std::time::Instant::now();
    let mut last_sync = from;
    while at <= until {
        let now = time(at);
        clock.0 = now;
        if at - last_sync >= 60 * NS {
            runtime.note_clock_sync(Ok(synchronized(now)), &clock_policy(), now);
            last_sync = at;
        }
        let part = std::time::Instant::now();
        let tick = runner
            .tick(&mut runtime, &mut clock, budget)
            .unwrap_or_else(|error| panic!("runner tick at {at}: {error:?}"));
        runner_ms.push(part.elapsed().as_millis());
        if let Some(reason) = demand.publish(&runner, at) {
            eprintln!("{reason}");
        }
        let part = std::time::Instant::now();
        pump(&mut runtime, &mut execd, now);
        let pumped = part.elapsed().as_millis();
        let part = std::time::Instant::now();
        let rolled = venue.roll(&execd, now).expect("venue roll");
        let driven = venue
            .tick(&mut execd, now)
            .unwrap_or_else(|error| panic!("venue tick at {at}: {error:?}"));
        venue_ms.push(part.elapsed().as_millis());
        let part = std::time::Instant::now();
        pump(&mut runtime, &mut execd, now);
        pump_ms.push(pumped + part.elapsed().as_millis());
        if at >= next_progress {
            eprintln!("at {at}: {totals:?}");
            next_progress += 3_600 * NS;
        }

        *totals.entry("inputs").or_default() += tick.inputs as i64;
        *totals.entry("no_trades").or_default() += tick.no_trades as i64;
        *totals.entry("entries").or_default() += tick.entries as i64;
        *totals.entry("exits").or_default() += tick.exits as i64;
        *totals.entry("refusals").or_default() += tick.refusals.len() as i64;
        *totals.entry("skipped").or_default() += tick.skipped.len() as i64;
        *totals.entry("drives").or_default() += driven.drives as i64;
        *totals.entry("submissions").or_default() += driven.submissions as i64;
        *totals.entry("fills").or_default() += driven.fills as i64;
        *totals.entry("drive_refused").or_default() += driven.refused.len() as i64;
        let notable = tick.entries > 0
            || tick.exits > 0
            || !tick.refusals.is_empty()
            || !tick.skipped.is_empty()
            || !tick.candidates_closed.is_empty()
            || tick.refused.is_some()
            || !tick.escalations.is_empty()
            || driven.submissions > 0
            || driven.fills > 0
            || !driven.refused.is_empty()
            || rolled.is_some();
        if notable && let Some(file) = report.as_mut() {
            let line = serde_json::json!({
                "at_ns": at,
                "tick_seq": tick.tick_seq,
                "entries": tick.entries, "exits": tick.exits, "no_trades": tick.no_trades,
                "refused": tick.refused,
                "refusals": tick.refusals,
                "skipped": tick.skipped.iter().map(|s| format!("{} {} {}", s.candidate.as_str(), s.code, s.detail)).collect::<Vec<_>>(),
                "closed": tick.candidates_closed.iter().map(|c| format!("{c:?}")).collect::<Vec<_>>(),
                "escalations": tick.escalations.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>(),
                "admitted": tick.receipt.as_ref().map(|r| r.admitted.clone()),
                "drives": driven.drives, "submissions": driven.submissions, "fills": driven.fills,
                "drive_refused": driven.refused.iter().map(|r| format!("{r:?}")).collect::<Vec<_>>(),
                "rolled": rolled.map(|r| format!("{r:?}")),
            });
            writeln!(file, "{line}").expect("report line");
        }
        at += step;
    }
    eprintln!("replayed in {:?}: {totals:?}", started.elapsed());
    for (label, samples) in [
        ("runner", &mut runner_ms),
        ("venue", &mut venue_ms),
        ("pump", &mut pump_ms),
    ] {
        samples.sort_unstable();
        let n = samples.len().max(1);
        let pick = |q: usize| samples.get((n * q / 1000).min(n - 1)).copied().unwrap_or(0);
        eprintln!(
            "{label} step ms: p50 {} p99 {} p999 {} max {} (>=1000 ms: {})",
            pick(500),
            pick(990),
            pick(999),
            samples.last().copied().unwrap_or(0),
            samples.iter().filter(|ms| **ms >= 1000).count()
        );
    }

    // What common truth holds, at the last step, for every candidate with a
    // scenario: each capability's state, age and observation count.
    let db = Connection::open(state.join("runtime.sqlite")).expect("runtime.sqlite");
    let ready: Vec<String> = {
        let mut stmt = db
            .prepare("SELECT instrument_id FROM candidate_record WHERE state = 'SCENARIO_READY' ORDER BY 1")
            .expect("ready");
        stmt.query_map([], |row| row.get::<_, String>(0))
            .expect("ready")
            .collect::<Result<_, _>>()
            .expect("ready")
    };
    let markets = runtime_config.instrument_markets();
    for instrument in ready.iter().take(12) {
        let Some(market) = markets.get(instrument) else {
            continue;
        };
        let view = runner
            .truth()
            .view(*market, instrument, 0, until)
            .expect("a view");
        let line: Vec<String> = view
            .capabilities
            .iter()
            .filter(|(id, _)| {
                id.0.starts_with("OHLCV.")
                    || id.0.starts_with("STRUCTURE.")
                    || id.0.starts_with("SESSION.")
            })
            .map(|(id, capability)| {
                format!(
                    "{}={:?}/age {}s/n {}",
                    id.0,
                    capability.quality,
                    (until - capability.observed_at_ns) / NS,
                    capability.observations
                )
            })
            .collect();
        eprintln!("{instrument}: {}", line.join(" | "));
    }
    for (label, sql) in [
        (
            "candidates",
            "SELECT state || '/' || coalesce(entry_state,'-') || '/' || coalesce(terminal_reason,'-'), count(*) FROM candidate_record GROUP BY 1",
        ),
        (
            "no-trade reasons",
            "SELECT reason, count(*) FROM no_trade_reason GROUP BY 1",
        ),
        (
            "intents",
            "SELECT account_id, count(*) FROM execution_intents GROUP BY 1",
        ),
        (
            "positions",
            "SELECT account_id || ' ' || instrument_id, qty_raw FROM open_positions",
        ),
    ] {
        eprintln!("{label}: {:?}", count(&db, sql));
    }
    let db = Connection::open(state.join("execution.sqlite")).expect("execution.sqlite");
    for (label, sql) in [
        ("orders", "SELECT state, count(*) FROM orders GROUP BY 1"),
        ("fills", "SELECT side, count(*) FROM fills GROUP BY 1"),
        (
            "shadow results",
            "SELECT arm, count(*) FROM execution_shadow_results GROUP BY 1",
        ),
        (
            "outbox",
            "SELECT channel, count(*) FROM ipc_outbox GROUP BY 1",
        ),
    ] {
        eprintln!("{label}: {:?}", count(&db, sql));
    }
}
