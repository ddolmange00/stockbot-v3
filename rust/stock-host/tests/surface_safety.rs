//! `ui.safety.v1` kill · entry pause · runner liveness from the Rust runner's
//! own state (`surface_http::safety::apply_runtime`), over a `runtime.sqlite`
//! the production writers filled: accounts opened by the runtime, a kill and
//! a pause applied through the audited human-command path (the same reader the
//! runner's new-risk gates use reads them back).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_domain::sqlite::LeasePolicy;
use stock_execution::AccountKey;
use stock_host::human::HumanStore;
use stock_host::legacy_import::SourceStatus;
use stock_host::service::{HostService, Time};
use stock_host::surface_http::blank;
use stock_host::surface_http::envelope::SourceFile;
use stock_host::surface_http::models::ModelOutput;
use stock_host::surface_http::runtime::{RuntimeConfig, RuntimeRead};
use stock_host::surface_http::safety::apply_runtime;
use stock_runtime::human::HumanRequest;
use stock_runtime::lifecycle::ServiceKind;
use stock_surface::*;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "surface-safety-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn now(n: i64) -> Time {
    Time {
        monotonic_ns: n,
        unix_ns: 1_700_000_000_000_000_000 + n,
    }
}

fn policy() -> LeasePolicy {
    LeasePolicy::new(1_000_000, 100_000, 10).unwrap()
}

fn auth() -> ActorAuth {
    ActorAuth::new(
        ActorId::new("test-os-principal").unwrap(),
        AuthMethod::WindowsSid,
        "test-os-principal",
        now(1).unix_ns,
    )
    .unwrap()
}

fn request(id: &str, account: &str, kind: RiskReducing) -> HumanRequest {
    HumanRequest {
        account: AccountId::new(account).unwrap(),
        command: HumanCommand::new(
            CommandId::new(id).unwrap(),
            auth().actor().clone(),
            HumanCommandKind::RiskReducing(kind),
            EntityRef::new(EntityKind::System, EntityId::new(account).unwrap()).unwrap(),
            0,
            now(1).unix_ns,
            now(100).unix_ns,
            HumanPayload::empty(),
        )
        .unwrap(),
        evidence: RiskApproval::none().with_actor_auth(auth()),
        received_at_ns: now(2).unix_ns,
        intake_revision: 0,
    }
}

/// A runtime with a KR and a US account; KR killed, US paused (both through
/// `apply_human`, as the desk's command route hands them over).
fn controlled(temp: &Temp) -> HostService {
    let mut runtime = HostService::open(
        &temp.0,
        ServiceKind::Runtime,
        "safety-test",
        now(1),
        policy(),
        10_000,
    )
    .unwrap();
    for (id, market) in [("KR", MarketId::Kr), ("US", MarketId::Us)] {
        runtime
            .initialize_execution_account(
                &AccountKey::new(id, market).unwrap(),
                Money::new(1_000_000, 0).unwrap(),
                now(2),
            )
            .unwrap();
    }
    let mut store = HumanStore::open(&temp.0, now(1).unix_ns, policy()).unwrap();
    for req in [
        request("kr-kill", "KR", RiskReducing::KillActivate),
        request("us-pause", "US", RiskReducing::PauseNewRisk),
    ] {
        assert!(
            store
                .receive(req.clone(), &auth(), req.received_at_ns)
                .unwrap()
                .is_first()
        );
        let ready = store
            .prepare(req.command.command_id(), now(3).unix_ns, 0)
            .unwrap()
            .unwrap();
        store
            .finish(&runtime.apply_human(&ready, &auth(), now(4)).unwrap())
            .unwrap();
    }
    runtime
}

fn legacy_file(name: &'static str) -> SourceFile {
    SourceFile {
        name,
        path: format!("data/state/{name}.json"),
        mtime: None,
        status: SourceStatus::Ok,
        blank_reason: None,
    }
}

/// What the legacy builder publishes: the retired files' kill and pause, their
/// alerts, one alert about the export, the legacy PID runner block.
fn legacy_safety() -> ModelOutput {
    ModelOutput {
        data: json!({
            "kill": {"active": false, "reason": null, "blank_reason": null},
            "entry": {"paused": true, "reason": "operator:dashboard", "since": "2026-09-25T07:59:50Z", "blank_reason": null},
            "runner": {"alive": false, "pid": null, "last_check_at": null, "heartbeat_age_sec": null, "watchdog_verdict": null, "blank_reason": "PID 파일 없음"},
            "alerts": [
                {"id": "a", "code": "ENTRY_PAUSED", "severity": "info", "detail": "x", "onset": "2026-09-25T07:59:50.000000Z", "onset_basis": "PRODUCER", "as_of": "2026-09-25T08:00:00.000000Z", "as_of_blank_reason": null},
                {"id": "b", "code": "KILL_SWITCH_ON", "severity": "critical", "detail": "x", "onset": "2026-09-25T07:59:50.000000Z", "onset_basis": "PRODUCER", "as_of": "2026-09-25T08:00:00.000000Z", "as_of_blank_reason": null},
                {"id": "c", "code": "DATA_STALE", "severity": "warning", "detail": "x", "onset": "2026-09-25T08:00:00.000000Z", "onset_basis": "FIRST_SEEN", "as_of": "2026-09-25T08:00:00.000000Z", "as_of_blank_reason": null},
            ],
        }),
        files: vec![
            legacy_file("kill_switch"),
            legacy_file("entry_pause"),
            legacy_file("runner_pid"),
        ],
        volatile: &[],
    }
}

/// SB-52: no `null` in the published model without its reason beside it.
fn reasoned(safety: &ModelOutput) {
    let paths = blank::reasonless_nulls(&safety.data);
    assert!(paths.is_empty(), "null without a reason at {paths:?}");
}

fn codes(safety: &ModelOutput) -> Vec<String> {
    safety.data["alerts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["code"].as_str().unwrap().to_string())
        .collect()
}

fn account<'a>(block: &'a Value, id: &str) -> &'a Value {
    block["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["account_id"] == id)
        .unwrap_or_else(|| panic!("account {id} in {block}"))
}

#[test]
fn kill_and_pause_are_the_runners_rows_per_account() {
    let temp = Temp::new();
    let _runtime = controlled(&temp);
    let config = RuntimeConfig {
        state_dirs: vec![temp.0.clone()],
        shadow_configs: Vec::new(),
    };
    let read = RuntimeRead::poll(&config, now(10).unix_ns / 1_000);
    let mut safety = legacy_safety();
    apply_runtime(&mut safety, &read);
    reasoned(&safety);
    let data = &safety.data;

    // KR killed (the runner's reason and actor), US paused with the kill off.
    assert_eq!(data["kill"]["source"], "RUST_RUNTIME");
    // One account per market and no order account declared: each is its market's default
    // account (the headline's scope).
    assert_eq!(data["kill"]["scope"], "ORDER_ACCOUNTS");
    assert_eq!(data["entry"]["scope"], "ORDER_ACCOUNTS");
    assert_eq!(data["kill"]["other_venues"], json!([]));
    assert_eq!(data["kill"]["active"], true, "{}", data["kill"]);
    let kr = account(&data["kill"], "KR");
    assert_eq!(kr["market"], "KR");
    assert_eq!(kr["state"], "ENGAGED");
    assert_eq!(kr["blocks_new_risk"], true);
    assert_eq!(kr["reason"], "HUMAN_COMMAND:kr-kill");
    assert!(kr["engaged_at"].is_string());
    let us = account(&data["kill"], "US");
    assert_eq!(
        (us["state"].as_str(), us["engaged"].as_bool()),
        (Some("CLEAR"), Some(false))
    );
    assert_eq!(data["entry"]["paused"], true);
    assert_eq!(account(&data["entry"], "US")["paused"], true);
    assert_eq!(
        account(&data["entry"], "KR")["paused"],
        true,
        "a kill is a pause"
    );
    assert_eq!(data["entry"]["reason"], Value::Null);
    assert!(
        data["entry"]["blank_reason"]
            .as_str()
            .unwrap()
            .contains("정지 사유·시작 시각이 없음")
    );

    // The retired files' alerts are gone; the runner's own are there.
    assert_eq!(
        codes(&safety),
        ["DATA_STALE", "KILL_SWITCH_ON:KR", "ENTRY_PAUSED:US"]
    );
    let kill_alert = &data["alerts"][1];
    assert_eq!(kill_alert["severity"], "critical");
    assert_eq!(kill_alert["onset_basis"], "PRODUCER");
    assert!(kill_alert["id"].is_string());
    assert_eq!(data["alerts"][2]["onset_basis"], "CONTROL_UPDATED_AT");

    // The runner block keeps the supervisor judgement and adds the heartbeat row.
    assert_eq!(data["runner"]["source"], "RUST_RUNTIME");
    assert_eq!(data["runner"]["heartbeats"][0]["status"], "MISSING");

    // Files: the retired control files are no source; the runner's DB is.
    let names: Vec<&str> = safety.files.iter().map(|f| f.name).collect();
    assert!(
        !names.contains(&"kill_switch") && !names.contains(&"entry_pause"),
        "{names:?}"
    );
    assert!(names.contains(&"runtime_db"), "{names:?}");

    // A control row that contradicts its receipt is unreadable: the runner
    // treats the account as killed and paused, and so does the desk.
    Connection::open(temp.0.join("runtime.sqlite"))
        .unwrap()
        .execute("UPDATE kill_switch SET engaged=0 WHERE account_id='KR'", [])
        .unwrap();
    let read = RuntimeRead::poll(&config, now(11).unix_ns / 1_000);
    let mut safety = legacy_safety();
    apply_runtime(&mut safety, &read);
    reasoned(&safety);
    let kr = account(&safety.data["kill"], "KR");
    assert_eq!(kr["state"], "UNREADABLE");
    assert_eq!(kr["engaged"], Value::Null);
    assert_eq!(kr["blocks_new_risk"], true);
    assert_eq!(safety.data["kill"]["active"], true);
    assert!(
        safety.data["kill"]["reason"]
            .as_str()
            .unwrap()
            .contains("판독 불가")
    );
    assert_eq!(account(&safety.data["entry"], "KR")["paused"], true);
    let alert = &safety.data["alerts"][1];
    assert_eq!(alert["code"], "KILL_SWITCH_ON:KR");
    assert_eq!(
        (alert["id"].clone(), alert["onset"].clone()),
        (Value::Null, Value::Null)
    );
    assert_eq!(alert["blank_reason"]["code"], "ERROR", "{alert}");
}

#[test]
fn an_unread_runner_is_unknown_never_off() {
    // A state directory without a runtime database: the runner's controls are
    // not known — `null` with the reason, not `false`.
    let temp = Temp::new();
    let config = RuntimeConfig {
        state_dirs: vec![temp.0.clone()],
        shadow_configs: Vec::new(),
    };
    let read = RuntimeRead::poll(&config, 1_000_000);
    let mut safety = legacy_safety();
    apply_runtime(&mut safety, &read);
    reasoned(&safety);
    assert_eq!(safety.data["kill"]["active"], Value::Null);
    assert_eq!(safety.data["entry"]["paused"], Value::Null);
    assert!(
        safety.data["kill"]["blank_reason"]
            .as_str()
            .unwrap()
            .contains("러너 상태 DB 를 읽지 못함")
    );
    assert_eq!(codes(&safety), ["DATA_STALE"]);
    assert_eq!(safety.data["runner"]["heartbeats"][0]["status"], "MISSING");

    // No deployment named at all: the retired Python files and PID are not read either.
    let read = RuntimeRead::poll(&RuntimeConfig::default(), 1_000_000);
    let mut safety = legacy_safety();
    apply_runtime(&mut safety, &read);
    reasoned(&safety);
    for block in ["kill", "entry"] {
        assert_eq!(safety.data[block]["source"], "NOT_CONFIGURED");
        assert!(
            safety.data[block]["blank_reason"]
                .as_str()
                .unwrap()
                .contains("러너 상태 폴더가 지정되지 않음")
        );
    }
    assert_eq!(safety.data["kill"]["active"], Value::Null);
    assert_eq!(safety.data["entry"]["paused"], Value::Null);
    assert_eq!(safety.data["runner"]["alive"], Value::Null);
    assert_eq!(safety.data["runner"]["source"], "NOT_CONFIGURED");
    assert_eq!(codes(&safety), ["DATA_STALE"]);
    assert!(safety.files.is_empty(), "{:?}", safety.files);
}

/// A second account of a market (a KIS paper account in the same database) is never
/// folded into the headline: with no paper declaration and two accounts the market has no
/// default account, the headline is unknown with the reason, and the killed account keeps
/// its own row and alert code.
#[test]
fn a_second_undeclared_account_is_not_folded_into_the_headline() {
    let temp = Temp::new();
    let mut runtime = controlled(&temp);
    runtime
        .initialize_execution_account(
            &AccountKey::new("KR-PAPER-1", MarketId::Kr).unwrap(),
            Money::new(1_000_000, 0).unwrap(),
            now(5),
        )
        .unwrap();
    let config = RuntimeConfig {
        state_dirs: vec![temp.0.clone()],
        shadow_configs: Vec::new(),
    };
    let read = RuntimeRead::poll(&config, now(10).unix_ns / 1_000);
    let mut safety = legacy_safety();
    apply_runtime(&mut safety, &read);
    reasoned(&safety);
    let kill = &safety.data["kill"];
    // KR has two accounts and no paper declaration: no KR default account can be named,
    // so the headline is not a merge of the two — it is unknown, and says why.
    assert_eq!(kill["active"], Value::Null, "{kill}");
    assert!(
        kill["blank_reason"]
            .as_str()
            .unwrap()
            .contains("모의 계좌를 정할 수 없음"),
        "{kill}"
    );
    for id in ["KR", "KR-PAPER-1"] {
        let row = account(kill, id);
        assert_eq!(row["order_account"], false, "{id}");
        assert_eq!(row["venue_kind"], "UNKNOWN", "{id}");
    }
    assert_eq!(account(kill, "US")["order_account"], true);
    assert_eq!(kill["other_venues"][0]["venue_kind"], "UNKNOWN");
    assert_eq!(kill["other_venues"][0]["active"], true);
    // The killed KR account's alert names its venue, not the headline.
    assert!(codes(&safety).contains(&"KILL_SWITCH_ON:KR:UNKNOWN".to_string()));
    assert!(codes(&safety).contains(&"ENTRY_PAUSED:US".to_string()));
}
