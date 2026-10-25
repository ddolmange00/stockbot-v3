use rusqlite::{Connection, params};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use stock_domain::{human::HumanCommandState as State, numeric::Fixed, sqlite::LeasePolicy};
use stock_host::{
    execution::live_approval::{
        HumanApprovalReader, LIVE_APPROVAL_UNPROVEN, LiveApprovalRead, LiveApprovalSource,
    },
    human::{HumanStore, HumanTransport, Settled, recover_pending, settle},
    human_ipc::{HumanMessage, HumanResponse, answer},
    live_on::LiveDeclared,
    service::{HostError, HostService, Time},
};
use stock_runtime::{
    human::{
        HumanEffect, HumanHandoff, HumanOrder, HumanOrderType, HumanPlaybook, HumanRequest,
        HumanTif,
    },
    lifecycle::{ServiceKind, ServiceState},
};
use stock_surface::*;

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "human-control-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn surface(&self, t: i64) -> HumanStore {
        HumanStore::open(&self.0, now(t).unix_ns, policy()).unwrap()
    }
    fn runtime(&self, t: i64) -> HostService {
        HostService::open(
            &self.0,
            ServiceKind::Runtime,
            "human-test",
            now(t),
            policy(),
            10_000,
        )
        .unwrap()
    }
    fn db(&self, file: &str) -> Connection {
        Connection::open(self.0.join(file)).unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
fn now(n: i64) -> Time {
    Time {
        monotonic_ns: n,
        unix_ns: 1_000_000_000 + n,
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
fn request(id: &str, account: &str, kind: HumanCommandKind, revision: u64) -> HumanRequest {
    HumanRequest {
        account: AccountId::new(account).unwrap(),
        command: HumanCommand::new(
            CommandId::new(id).unwrap(),
            auth().actor().clone(),
            kind,
            EntityRef::new(EntityKind::System, EntityId::new(account).unwrap()).unwrap(),
            revision,
            now(1).unix_ns,
            now(100).unix_ns,
            HumanPayload::empty(),
        )
        .unwrap(),
        evidence: RiskApproval::none().with_actor_auth(auth()),
        received_at_ns: now(2).unix_ns,
        intake_revision: revision,
    }
}
fn reducing(kind: RiskReducing) -> HumanCommandKind {
    HumanCommandKind::RiskReducing(kind)
}
fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}
fn persist(store: &mut HumanStore, req: &HumanRequest) {
    assert!(
        store
            .receive(req.clone(), &auth(), req.received_at_ns)
            .unwrap()
            .is_first()
    );
}
fn dispatch(store: &mut HumanStore, req: &HumanRequest, t: i64) -> HumanRequest {
    store
        .prepare(
            req.command.command_id(),
            now(t).unix_ns,
            req.intake_revision,
        )
        .unwrap()
        .unwrap()
}

#[test]
fn durable_restarts_cover_receive_dispatch_and_lost_apply_ack() {
    for crash in [State::Received, State::Dispatched, State::Applied] {
        let temp = Temp::new();
        let req = request("kill", "KR", reducing(RiskReducing::KillActivate), 0);
        let mut surface = temp.surface(1);
        let mut runtime = temp.runtime(1);
        persist(&mut surface, &req);
        if crash != State::Received {
            dispatch(&mut surface, &req, 3);
        }
        let first = if crash == State::Applied {
            Some(runtime.apply_human(&req, &auth(), now(4)).unwrap())
        } else {
            None
        };
        drop(surface);
        drop(runtime);
        let mut surface = temp.surface(5);
        let mut runtime = temp.runtime(5);
        let at = if first.is_some() { 200 } else { 6 };
        let resend = dispatch(&mut surface, &req, at);
        let receipt = runtime.apply_human(&resend, &auth(), now(at)).unwrap();
        if let Some(first) = first {
            assert_eq!(receipt, first);
        }
        surface.finish(&receipt).unwrap();
        surface.finish(&receipt).unwrap();
        assert_eq!(
            surface
                .record(req.command.command_id())
                .unwrap()
                .unwrap()
                .state(),
            State::Applied
        );
        let repeat = surface
            .receive(req.clone(), &auth(), now(at + 1).unix_ns)
            .unwrap();
        assert!(!repeat.is_first());
        assert_eq!(repeat.state(), State::Received);
        assert_eq!(surface.audit(req.command.command_id()).unwrap().len(), 3);
        assert_eq!(
            count(&temp.db("runtime.sqlite"), "human_runtime_receipts"),
            1
        );
        assert!(
            runtime
                .account_control(&req.account, now(at + 1))
                .unwrap()
                .kill_engaged
        );
        assert_eq!(
            runtime
                .account_control(&req.account, now(at + 1))
                .unwrap()
                .revision,
            1
        );
    }
}

#[test]
fn expired_commands_are_rejected_at_each_unperformed_boundary() {
    for stage in [0, 1, 2] {
        let temp = Temp::new();
        let mut surface = temp.surface(1);
        let mut runtime = temp.runtime(1);
        let mut req = request("expired", "KR", reducing(RiskReducing::KillActivate), 0);
        if stage == 0 {
            req.received_at_ns = now(101).unix_ns;
        }
        persist(&mut surface, &req);
        if stage == 1 {
            assert!(
                surface
                    .prepare(req.command.command_id(), now(101).unix_ns, 0)
                    .unwrap()
                    .is_none()
            );
        }
        if stage == 2 {
            dispatch(&mut surface, &req, 3);
            drop(surface);
            surface = temp.surface(4);
            let receipt = runtime
                .apply_human(&dispatch(&mut surface, &req, 101), &auth(), now(101))
                .unwrap();
            assert_eq!(
                receipt.result.as_ref().unwrap_err().reason(),
                RejectReason::Expired
            );
            surface.finish(&receipt).unwrap();
        }
        assert_eq!(
            surface
                .record(req.command.command_id())
                .unwrap()
                .unwrap()
                .rejection()
                .unwrap()
                .reason(),
            RejectReason::Expired
        );
        assert_eq!(count(&temp.db("runtime.sqlite"), "kill_switch"), 0);
    }
}

#[test]
fn ttl_boundary_is_inclusive_and_stale_protection_is_audited() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let mut req = request("stale", "KR", reducing(RiskReducing::KillActivate), 99);
    req.intake_revision = 0;
    persist(&mut surface, &req);
    surface
        .prepare(req.command.command_id(), now(3).unix_ns, 4)
        .unwrap();
    let receipt = runtime.apply_human(&req, &auth(), now(100)).unwrap();
    assert!(receipt.result.is_ok());
    assert!(receipt.dispatch.stale().is_some());
    surface.finish(&receipt).unwrap();
    assert_eq!(
        surface
            .record(req.command.command_id())
            .unwrap()
            .unwrap()
            .stale_observed()
            .len(),
        2
    );
    assert_eq!(
        surface.audit(req.command.command_id()).unwrap()[2]["receipt"]["dispatch"]["AcceptedStale"]
            ["stale"]["current_revision"],
        0
    );
}

#[test]
fn forged_actor_and_changed_command_cannot_gain_authority() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let req = request("actor", "KR", reducing(RiskReducing::KillActivate), 0);
    let mut wire = serde_json::to_value(&req).unwrap();
    wire["command"]["actor"] = "forged".into();
    let forged: HumanRequest = serde_json::from_value(wire).unwrap();
    persist(&mut surface, &forged);
    assert!(
        surface
            .prepare(forged.command.command_id(), now(3).unix_ns, 0)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        surface
            .record(forged.command.command_id())
            .unwrap()
            .unwrap()
            .rejection()
            .unwrap()
            .reason(),
        RejectReason::ActorMismatch
    );
    assert!(
        surface
            .receive(req.clone(), &auth(), now(4).unix_ns)
            .is_err()
    );
    let peer = ActorAuth::new(
        ActorId::new("attacker").unwrap(),
        AuthMethod::WindowsSid,
        "attacker",
        now(1).unix_ns,
    )
    .unwrap();
    assert!(runtime.apply_human(&req, &peer, now(4)).is_err());
    assert_eq!(
        count(&temp.db("runtime.sqlite"), "human_runtime_receipts"),
        0
    );
}

#[test]
fn stale_neutral_and_risk_increase_refuse_and_approval_never_enables_live() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    // A release of a kill that is not on is refused like the commands this runtime never
    // takes: no control row appears for nothing. (A resume while not paused is the desk's
    // 자동매매 ON, owner 2026-10-21: it is applied — it acknowledges a daily loss hold.)
    for kind in [
        HumanCommandKind::Neutral(NeutralCommand::Note),
        HumanCommandKind::RiskIncreasing(RiskIncreasing::KillRelease),
        HumanCommandKind::RiskIncreasing(RiskIncreasing::LiveEnable),
    ] {
        let mut stale = request(&format!("stale-{}", kind.code()), "KR", kind, 2);
        stale.intake_revision = 0;
        persist(&mut surface, &stale);
        assert_eq!(
            surface
                .record(stale.command.command_id())
                .unwrap()
                .unwrap()
                .rejection()
                .unwrap()
                .reason(),
            RejectReason::StaleCommand
        );
        let mut req = request(kind.code(), "KR", kind, 0);
        req.evidence = req
            .evidence
            .with_state_refresh(StateRefresh::new(0, now(1).unix_ns).unwrap())
            .with_expected_revision(0)
            .with_confirm(ExplicitConfirm::new(auth().actor().clone(), now(1).unix_ns).unwrap())
            .with_approval(
                ApprovalEvent::new(
                    ApprovalId::new(kind.code()).unwrap(),
                    auth().actor().clone(),
                    now(1).unix_ns,
                )
                .unwrap(),
            );
        persist(&mut surface, &req);
        dispatch(&mut surface, &req, 3);
        let receipt = runtime.apply_human(&req, &auth(), now(4)).unwrap();
        assert_eq!(
            receipt.result.as_ref().unwrap_err().reason(),
            RejectReason::RuntimeRefused
        );
        surface.finish(&receipt).unwrap();
    }
    assert_eq!(count(&temp.db("runtime.sqlite"), "kill_switch"), 0);
    assert!(runtime.snapshot().new_risk_blocked);
    assert!(!runtime.snapshot().broker_write_capable);
}

/// A risk-increasing command `id` of `kind` with all five `IMP-60` §4 axes bound to it at
/// revision 0.
fn increasing(id: &str, kind: RiskIncreasing) -> HumanRequest {
    let mut req = request(id, "KR", HumanCommandKind::RiskIncreasing(kind), 0);
    req.evidence = req
        .evidence
        .with_state_refresh(StateRefresh::new(0, now(1).unix_ns).unwrap())
        .with_expected_revision(0)
        .with_confirm(ExplicitConfirm::new(auth().actor().clone(), now(1).unix_ns).unwrap())
        .with_approval(
            ApprovalEvent::new(
                ApprovalId::new(id).unwrap(),
                auth().actor().clone(),
                now(1).unix_ns,
            )
            .unwrap(),
        );
    req
}

/// §9-2 (lead 6e decision 1, 2026-10-14): ON and OFF of a declared live account, end to end.
/// A `LIVE_ENABLE` — its five axes bound, its revision unmoved — is refused while the live
/// execd's status file is absent (`LIVE_STATUS_ABSENT`) or states an ON prerequisite blocked
/// (the file's own code, passed through), and APPLIED once it states the venue opened, current
/// and unblocked: stock-human appends the ON row for the declaration in the receipt's
/// transaction, and execd's approval reader reads it ON for that declaration only. A refused ON
/// writes no row. A `LIVE_DISABLE` never reads the file and passes on a moved revision (a
/// brake): the OFF row follows and the reader reads OFF.
#[test]
fn live_enable_and_disable_write_the_approval_rows_execd_reads() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let digest = "a".repeat(64);
    runtime.declare_live_on([(
        "KR".to_owned(),
        LiveDeclared {
            venue: "TOSS".to_owned(),
            declaration_sha256: digest.clone(),
            cash_validity_ns: 60_000_000_000,
            market: stock_domain::market::MarketId::Kr,
        },
    )]);
    let status_dir = temp.0.join("live-execd");
    let status = |blockers: &[&str]| {
        std::fs::create_dir_all(&status_dir).unwrap();
        let document = serde_json::json!({
            "schema": "live_venue_status.v1", "produced_at_ns": now(3).unix_ns,
            "producer": "stock-execd-live:1",
            "venues": [{
                "account_id": "KR", "venue": "TOSS", "state": "ENABLED", "reason_code": null,
                "on_blockers": blockers,
            }],
        });
        std::fs::write(
            status_dir.join("live_venue_status.json"),
            serde_json::to_vec(&document).unwrap(),
        )
        .unwrap();
    };
    let apply = |surface: &mut HumanStore, runtime: &mut HostService, req: &HumanRequest, t| {
        persist(surface, req);
        dispatch(surface, req, t);
        let receipt = runtime.apply_human(req, &auth(), now(t + 1)).unwrap();
        surface.finish(&receipt).unwrap();
        receipt
    };
    let refused = |receipt: &stock_runtime::human::HumanReceipt| {
        let rejection = receipt.result.as_ref().unwrap_err();
        assert_eq!(rejection.reason(), RejectReason::RuntimeRefused);
        rejection.detail().to_owned()
    };
    let rows = || count(&temp.db("human.sqlite"), "live_account_approvals");
    let reader = |declared: &str| {
        HumanApprovalReader::in_state_dir(&temp.0)
            .with_declarations([("KR".to_owned(), declared.to_owned())])
            .approval("KR", stock_execution::BrokerVenue::Toss)
            .is_on()
    };

    // No status file: the live execd is not running — refused, no row.
    let absent = apply(
        &mut surface,
        &mut runtime,
        &increasing("on-absent", RiskIncreasing::LiveEnable),
        3,
    );
    assert!(
        refused(&absent).starts_with("LIVE_STATUS_ABSENT"),
        "{absent:?}"
    );
    // A prerequisite blocked: refused with the live execd's own code.
    status(&["LIVE_RECONCILE_OPEN"]);
    let blocked = apply(
        &mut surface,
        &mut runtime,
        &increasing("on-blocked", RiskIncreasing::LiveEnable),
        5,
    );
    assert!(
        refused(&blocked).starts_with("LIVE_RECONCILE_OPEN"),
        "{blocked:?}"
    );
    assert_eq!(rows(), 0, "a refused ON writes no row");
    assert!(!reader(&digest));

    // Opened, current, unblocked: ON for the declaration.
    status(&[]);
    let on = apply(
        &mut surface,
        &mut runtime,
        &increasing("on", RiskIncreasing::LiveEnable),
        7,
    );
    assert_eq!(
        on.result,
        Ok(HumanEffect::LiveEnable {
            venue: "TOSS".to_owned(),
            declaration_sha256: digest.clone(),
        })
    );
    let row: (
        String,
        String,
        String,
        Option<String>,
        Option<i64>,
        Option<i64>,
    ) = temp
        .db("human.sqlite")
        .query_row(
            "SELECT command_id, venue, event, declaration_sha256, approved_at_ns, revoked_at_ns \
             FROM live_account_approvals ORDER BY sequence DESC LIMIT 1",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        row,
        (
            "on".to_owned(),
            "TOSS".to_owned(),
            "LIVE_ENABLE".to_owned(),
            Some(digest.clone()),
            Some(on.evaluated_at_ns),
            None
        )
    );
    assert!(reader(&digest), "execd reads the ON for its declaration");
    assert!(!reader(&"b".repeat(64)), "and for no other");
    // F25 LIVE-5: an ON row is ON only with the receipts the audited path writes. The same
    // journal copied into a state directory whose runtime never took the command (no
    // runtime.sqlite receipt beside it) is unproven, and so is a bare ON row inserted beside the
    // real one under a command nobody sent.
    let unproven = |read: LiveApprovalRead| {
        assert!(
            matches!(&read, LiveApprovalRead::Unreadable { reason }
                if reason.starts_with(LIVE_APPROVAL_UNPROVEN)),
            "{read:?}"
        );
    };
    let copied = temp.0.join("copied");
    std::fs::create_dir_all(&copied).unwrap();
    temp.db("human.sqlite")
        .execute(
            "VACUUM INTO ?1",
            [copied.join("human.sqlite").to_str().unwrap()],
        )
        .unwrap();
    unproven(
        HumanApprovalReader::in_state_dir(&copied)
            .with_declarations([("KR".to_owned(), digest.clone())])
            .approval("KR", stock_execution::BrokerVenue::Toss),
    );
    {
        let forged = Connection::open(copied.join("human.sqlite")).unwrap();
        forged
            .execute(
                "INSERT INTO human_commands (command_id, kind, issued_by, payload_json, state, \
                 issued_at_ns) VALUES ('forged', 'LIVE_ENABLE', 'test-os-principal', '{}', \
                 'APPLIED', 1)",
                [],
            )
            .unwrap();
        forged
            .execute(
                "INSERT INTO live_account_approvals (account_id, venue, event, command_id, actor, \
                 approved_at_ns, revoked_at_ns, recorded_at_ns, declaration_sha256) \
                 VALUES ('KR', 'TOSS', 'LIVE_ENABLE', 'forged', 'test-os-principal', ?1, NULL, \
                 ?1, ?2)",
                params![on.evaluated_at_ns + 1, digest],
            )
            .unwrap();
    }
    // Copied beside the real runtime.sqlite: the forged command has no receipt there either.
    std::fs::copy(temp.0.join("runtime.sqlite"), copied.join("runtime.sqlite")).ok();
    unproven(
        HumanApprovalReader::in_state_dir(&copied)
            .with_declarations([("KR".to_owned(), digest.clone())])
            .approval("KR", stock_execution::BrokerVenue::Toss),
    );
    std::fs::remove_dir_all(&copied).unwrap();

    // OFF: the file gone and the revision moved — a brake reads neither.
    std::fs::remove_dir_all(&status_dir).unwrap();
    let mut off = request(
        "off",
        "KR",
        HumanCommandKind::RiskReducing(RiskReducing::LiveDisable),
        2,
    );
    off.intake_revision = 0;
    let off = apply(&mut surface, &mut runtime, &off, 9);
    assert_eq!(
        off.result,
        Ok(HumanEffect::LiveDisable {
            venue: "TOSS".to_owned()
        })
    );
    let event: (String, Option<String>, Option<i64>) = temp
        .db("human.sqlite")
        .query_row(
            "SELECT event, declaration_sha256, revoked_at_ns FROM live_account_approvals \
             ORDER BY sequence DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        event,
        ("LIVE_DISABLE".to_owned(), None, Some(off.evaluated_at_ns))
    );
    assert_eq!(rows(), 2);
    assert!(!reader(&digest), "OFF");
    // F25 LIVE-5: each accepted ON and OFF is an alert row in the account's market, written with
    // the runtime's receipt, its provenance beside it; the refused ONs wrote none.
    let alerts: Vec<(String, String, String, i64, String)> = {
        let conn = temp.db("runtime.sqlite");
        let mut stmt = conn
            .prepare(
                "SELECT market, subject, code, at_ns, detail_json FROM alert_event \
                 WHERE kind = 'LIVE_APPROVAL_CHANGED' ORDER BY at_ns",
            )
            .unwrap();
        stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    };
    assert_eq!(
        alerts
            .iter()
            .map(|(market, subject, code, at, _)| (
                market.as_str(),
                subject.as_str(),
                code.as_str(),
                *at
            ))
            .collect::<Vec<_>>(),
        [
            ("KR", "KR", "ON", on.evaluated_at_ns),
            ("KR", "KR", "OFF", off.evaluated_at_ns)
        ]
    );
    let on_detail: serde_json::Value = serde_json::from_str(&alerts[0].4).unwrap();
    assert_eq!(on_detail["command_id"], "on");
    assert_eq!(on_detail["operator_sid"], auth().principal());
    assert_eq!(on_detail["declaration_sha256"], digest.as_str());
    assert_eq!(on_detail["venue"], "TOSS");
    assert_eq!(on_detail["request_sha256"].as_str().map(str::len), Some(64));
    let off_detail: serde_json::Value = serde_json::from_str(&alerts[1].4).unwrap();
    assert_eq!(off_detail["command_id"], "off");
    assert!(off_detail["declaration_sha256"].is_null());
    // Neither moved an account control row.
    assert_eq!(
        count(&temp.db("runtime.sqlite"), "human_account_control"),
        0
    );
    // An OFF of an account the runtime declares no longer (stock-human's door; the desk sends
    // none) is accepted and is one alert row, in the market of the account's last one.
    runtime.declare_live_on(std::iter::empty());
    let mut undeclared = request(
        "off-undeclared",
        "KR",
        HumanCommandKind::RiskReducing(RiskReducing::LiveDisable),
        3,
    );
    undeclared.intake_revision = 0;
    let undeclared = apply(&mut surface, &mut runtime, &undeclared, 11);
    assert!(
        matches!(undeclared.result, Ok(HumanEffect::LiveDisable { .. })),
        "{undeclared:?}"
    );
    let (market, code, detail): (String, String, String) = temp
        .db("runtime.sqlite")
        .query_row(
            "SELECT market, code, detail_json FROM alert_event              WHERE kind = 'LIVE_APPROVAL_CHANGED' AND at_ns = ?1",
            [undeclared.evaluated_at_ns],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((market.as_str(), code.as_str()), ("KR", "OFF"));
    let detail: serde_json::Value = serde_json::from_str(&detail).unwrap();
    assert_eq!(detail["command_id"], "off-undeclared");
    assert_eq!(detail["market_declared"], false);
}

/// §9-2 (lead 6e 10-14): an ON for an account already ON for its current declaration is refused
/// `LIVE_ALREADY_ON` and writes no row — the ON's "since" (the desk's ON time, the first hour's
/// check) stands. Once the declaration changes — execd then reads the ON as not approved — an ON
/// is a re-approval, accepted with its own row for the new declaration.
#[test]
fn a_second_on_for_the_same_declaration_is_refused_and_a_changed_one_re_approves() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let declare = |runtime: &mut HostService, digest: &str| {
        runtime.declare_live_on([(
            "KR".to_owned(),
            LiveDeclared {
                venue: "TOSS".to_owned(),
                declaration_sha256: digest.to_owned(),
                cash_validity_ns: 60_000_000_000,
                market: stock_domain::market::MarketId::Kr,
            },
        )]);
    };
    let status_dir = temp.0.join("live-execd");
    std::fs::create_dir_all(&status_dir).unwrap();
    let document = serde_json::json!({
        "schema": "live_venue_status.v1", "produced_at_ns": now(3).unix_ns,
        "producer": "stock-execd-live:1",
        "venues": [{
            "account_id": "KR", "venue": "TOSS", "state": "ENABLED", "reason_code": null,
            "on_blockers": [],
        }],
    });
    std::fs::write(
        status_dir.join("live_venue_status.json"),
        serde_json::to_vec(&document).unwrap(),
    )
    .unwrap();
    let apply = |surface: &mut HumanStore, runtime: &mut HostService, id: &str, t| {
        let req = increasing(id, RiskIncreasing::LiveEnable);
        persist(surface, &req);
        dispatch(surface, &req, t);
        let receipt = runtime.apply_human(&req, &auth(), now(t + 1)).unwrap();
        surface.finish(&receipt).unwrap();
        receipt
    };
    let rows = || count(&temp.db("human.sqlite"), "live_account_approvals");

    declare(&mut runtime, &"a".repeat(64));
    let on = apply(&mut surface, &mut runtime, "on", 3);
    assert!(on.result.is_ok(), "{on:?}");
    assert_eq!(rows(), 1);

    let again = apply(&mut surface, &mut runtime, "on-again", 5);
    let rejection = again.result.as_ref().unwrap_err();
    assert_eq!(rejection.reason(), RejectReason::RuntimeRefused);
    assert!(
        rejection.detail().starts_with("LIVE_ALREADY_ON"),
        "{}",
        rejection.detail()
    );
    assert_eq!(rows(), 1, "the ON's since stands");

    // The declaration changes: the ON is not approved for it any more — a re-approval.
    declare(&mut runtime, &"c".repeat(64));
    let re_on = apply(&mut surface, &mut runtime, "re-on", 7);
    assert_eq!(
        re_on.result,
        Ok(HumanEffect::LiveEnable {
            venue: "TOSS".to_owned(),
            declaration_sha256: "c".repeat(64),
        })
    );
    assert_eq!(rows(), 2);

    // The credential changes under the same approval: execd reads the ON as not approved
    // (`LIVE_CREDENTIAL_CHANGED`), so an ON for the unchanged declaration re-approves it; so
    // does one whose credential binding is lost (`LIVE_CREDENTIAL_BINDING_LOST`, the bindings
    // file deleted — lead 6e 10-15). Any other approval code the file states leaves the ON
    // standing (lead 6e 10-14).
    let approval_code = |code: &str| {
        let mut stated = document.clone();
        stated["produced_at_ns"] = serde_json::json!(now(9).unix_ns);
        stated["venues"][0]["approval_code"] = serde_json::json!(code);
        std::fs::write(
            status_dir.join("live_venue_status.json"),
            serde_json::to_vec(&stated).unwrap(),
        )
        .unwrap();
    };
    approval_code("LIVE_APPROVAL_UNREADABLE");
    let standing = apply(&mut surface, &mut runtime, "on-unreadable", 9);
    let rejection = standing.result.as_ref().unwrap_err();
    assert!(
        rejection.detail().starts_with("LIVE_ALREADY_ON"),
        "{}",
        rejection.detail()
    );
    assert_eq!(rows(), 2);
    approval_code("LIVE_CREDENTIAL_CHANGED");
    let re_credential = apply(&mut surface, &mut runtime, "re-on-credential", 11);
    assert_eq!(
        re_credential.result,
        Ok(HumanEffect::LiveEnable {
            venue: "TOSS".to_owned(),
            declaration_sha256: "c".repeat(64),
        })
    );
    assert_eq!(rows(), 3);
    approval_code("LIVE_CREDENTIAL_BINDING_LOST");
    let re_binding = apply(&mut surface, &mut runtime, "re-on-binding", 13);
    assert_eq!(
        re_binding.result,
        Ok(HumanEffect::LiveEnable {
            venue: "TOSS".to_owned(),
            declaration_sha256: "c".repeat(64),
        })
    );
    assert_eq!(rows(), 4);
}

/// IN-0093: a controlled shutdown is an authenticated operator command on the
/// same ledger as every other one. The lifecycle moves, and nothing about the
/// account's control state does.
#[test]
fn drain_and_stop_move_the_lifecycle_and_leave_control_state_alone() {
    for (id, kind, expected) in [
        ("drain", RiskReducing::Drain, HumanEffect::Drain),
        ("stop", RiskReducing::Stop, HumanEffect::Stop),
    ] {
        let temp = Temp::new();
        let mut surface = temp.surface(1);
        let mut runtime = temp.runtime(1);
        assert_eq!(runtime.snapshot().lifecycle_state, ServiceState::Recovering);
        let req = request(id, "KR", reducing(kind), 0);
        persist(&mut surface, &req);
        let req = dispatch(&mut surface, &req, 2);
        let receipt = runtime.apply_human(&req, &auth(), now(3)).unwrap();

        assert_eq!(receipt.result.as_ref().unwrap(), &expected);
        assert_eq!(runtime.snapshot().lifecycle_state, ServiceState::Draining);
        // Durable before action: the receipt is the evidence of who asked.
        let db = temp.db("runtime.sqlite");
        assert_eq!(count(&db, "human_runtime_receipts"), 1);
        // A shutdown is not account control state. Nothing was latched that a
        // later boot would inherit, and no execution handoff was invented.
        assert!(receipt.control_after.is_none());
        assert_eq!(count(&db, "kill_switch"), 0);
        assert_eq!(count(&db, "human_account_control"), 0);
        assert_eq!(count(&db, "human_execution_handoffs"), 0);

        surface.finish(&receipt).unwrap();
        assert_eq!(
            surface
                .record(req.command.command_id())
                .unwrap()
                .unwrap()
                .state(),
            State::Applied
        );

        // The ledger stays the only way in: a second command against a runtime
        // that is already draining is refused, not applied twice.
        let again = request(&format!("{id}-again"), "KR", reducing(kind), 0);
        persist(&mut surface, &again);
        let again = dispatch(&mut surface, &again, 4);
        assert!(runtime.apply_human(&again, &auth(), now(5)).is_err());
        assert_eq!(count(&db, "human_runtime_receipts"), 1);
    }
}

/// The hazard a request file had and a command does not: a shutdown that was
/// durably dispatched before a crash must not stop whatever boots next.
#[test]
fn a_stop_that_outlived_its_ttl_cannot_shut_a_later_boot_down() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let req = request("stale-stop", "KR", reducing(RiskReducing::Stop), 0);
    persist(&mut surface, &req);
    let req = dispatch(&mut surface, &req, 3);
    // The TTL (now(100)) elapses while nothing is running; the next boot is the
    // first process to see this command.
    let mut runtime = temp.runtime(200);
    let receipt = runtime.apply_human(&req, &auth(), now(201)).unwrap();

    assert_eq!(
        receipt.result.as_ref().unwrap_err().reason(),
        RejectReason::Expired
    );
    assert_eq!(runtime.snapshot().lifecycle_state, ServiceState::Recovering);
    surface.finish(&receipt).unwrap();
    assert_eq!(
        surface
            .record(req.command.command_id())
            .unwrap()
            .unwrap()
            .state(),
        State::Rejected
    );
}

#[test]
fn kill_is_account_scoped_persistent_and_files_cannot_override_it() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let kr = request("kr", "KR", reducing(RiskReducing::KillActivate), 0);
    let us = request("us", "US", reducing(RiskReducing::PauseNewRisk), 0);
    persist(&mut surface, &kr);
    let kr = dispatch(&mut surface, &kr, 3);
    persist(&mut surface, &us);
    let us = dispatch(&mut surface, &us, 3);
    surface
        .finish(&runtime.apply_human(&kr, &auth(), now(4)).unwrap())
        .unwrap();
    surface
        .finish(&runtime.apply_human(&us, &auth(), now(5)).unwrap())
        .unwrap();
    std::fs::write(
        temp.0.join("kill_switch.json"),
        r#"{"engaged":false,"active":false}"#,
    )
    .unwrap();
    drop(runtime);
    let mut runtime = temp.runtime(6);
    assert!(
        runtime
            .account_control(&kr.account, now(7))
            .unwrap()
            .kill_engaged
    );
    assert_eq!(
        runtime.account_control(&kr.account, now(7)).unwrap().reason,
        "HUMAN_COMMAND:kr"
    );
    // STRATEGY.md §8 부재=inactive: US's first control starts from the
    // account's open state, so its pause is a pause and nothing more — the
    // kill stays off (it used to be engaged fail-closed by any first command).
    let us_control = runtime.account_control(&us.account, now(7)).unwrap();
    assert_eq!(us_control.reason, "ACCOUNT_OPEN");
    assert_eq!((us_control.kill_engaged, us_control.paused), (false, true));
    assert!(
        runtime
            .account_control(&AccountId::new("missing").unwrap(), now(7))
            .is_err()
    );
    // A conflicting SQLite edit also fails closed rather than consulting file OFF.
    temp.db("runtime.sqlite")
        .execute("UPDATE kill_switch SET engaged=0 WHERE account_id='KR'", [])
        .unwrap();
    assert!(runtime.account_control(&kr.account, now(8)).is_err());
    let us_control = runtime.account_control(&us.account, now(8)).unwrap();
    assert_eq!((us_control.kill_engaged, us_control.paused), (false, true));
}

#[test]
fn failed_runtime_commit_rolls_back_kill_and_retry_applies_once() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let req = request("atomic", "KR", reducing(RiskReducing::KillActivate), 0);
    persist(&mut surface, &req);
    let req = dispatch(&mut surface, &req, 2);
    let conn = temp.db("runtime.sqlite");
    conn.execute_batch("CREATE TRIGGER fail_receipt BEFORE INSERT ON human_runtime_receipts BEGIN SELECT RAISE(ABORT,'injected crash before commit'); END;").unwrap();
    assert!(runtime.apply_human(&req, &auth(), now(3)).is_err());
    assert_eq!(count(&conn, "kill_switch"), 0);
    assert_eq!(count(&conn, "human_account_control"), 0);
    conn.execute_batch("DROP TRIGGER fail_receipt").unwrap();
    drop(conn);
    drop(runtime);
    let mut runtime = temp.runtime(4);
    assert!(
        runtime
            .apply_human(&req, &auth(), now(5))
            .unwrap()
            .result
            .is_ok()
    );
    assert_eq!(
        count(&temp.db("runtime.sqlite"), "human_runtime_receipts"),
        1
    );
}

#[test]
fn human_intake_rollback_and_append_only_audit_are_enforced() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let req = request("atomic", "KR", reducing(RiskReducing::KillActivate), 0);
    let conn = temp.db("human.sqlite");
    conn.execute_batch("CREATE TRIGGER fail_journal BEFORE INSERT ON human_command_journal BEGIN SELECT RAISE(ABORT,'injected journal failure'); END;").unwrap();
    assert!(
        surface
            .receive(req.clone(), &auth(), req.received_at_ns)
            .is_err()
    );
    assert_eq!(count(&conn, "human_commands"), 0);
    conn.execute_batch("DROP TRIGGER fail_journal").unwrap();
    persist(&mut surface, &req);
    assert!(
        conn.execute("DELETE FROM human_command_journal", [])
            .is_err()
    );
    assert!(
        conn.execute("UPDATE human_command_journal SET entry_json='{}'", [])
            .is_err()
    );
    assert!(conn.execute("DELETE FROM human_commands", []).is_err());
    conn.execute("UPDATE human_commands SET state='APPLIED'", [])
        .unwrap();
    drop(surface);
    assert!(HumanStore::open(&temp.0, now(4).unix_ns, policy()).is_err());
}

fn seed_position(conn: &Connection) {
    conn.execute("INSERT INTO open_positions VALUES ('lot','KR','KR','005930',10,0,100,0,'owner','pkg','hash','v1','scenario',1,'policy','entry',1,7,1)",[]).unwrap();
}
fn protective(id: &str, kind: RiskReducing, qty: i64) -> HumanRequest {
    protective_until(id, kind, qty, 100)
}
/// Same protective command with a stated TTL, so a test can let one lapse.
fn protective_until(id: &str, kind: RiskReducing, qty: i64, expires: i64) -> HumanRequest {
    let mut req = request(id, "KR", reducing(kind), 1);
    let payload = if kind == RiskReducing::Reduce {
        HumanPayload::new(
            [(
                String::from("qty"),
                PayloadValue::Amount(Fixed::new(qty, 0).unwrap()),
            )]
            .into(),
        )
        .unwrap()
    } else {
        HumanPayload::empty()
    };
    req.command = HumanCommand::new(
        req.command.command_id().clone(),
        auth().actor().clone(),
        reducing(kind),
        EntityRef::new(EntityKind::Position, EntityId::new("lot").unwrap()).unwrap(),
        1,
        now(1).unix_ns,
        now(expires).unix_ns,
        payload,
    )
    .unwrap();
    req
}

#[test]
fn stale_reduce_exit_are_bounded_and_handed_to_dry_execution_once() {
    for kind in [RiskReducing::Reduce, RiskReducing::Exit] {
        let temp = Temp::new();
        let mut surface = temp.surface(1);
        let mut runtime = temp.runtime(1);
        seed_position(&temp.db("runtime.sqlite"));
        let mut execd = HostService::open(
            &temp.0,
            ServiceKind::Execd,
            "human-test",
            now(1),
            policy(),
            10_000,
        )
        .unwrap();
        let req = protective("protect", kind, 3);
        persist(&mut surface, &req);
        let req = dispatch(&mut surface, &req, 2);
        let receipt = runtime.apply_human(&req, &auth(), now(3)).unwrap();
        let HumanEffect::Handoff(HumanHandoff::Protect {
            quantity, position, ..
        }) = receipt.result.unwrap()
        else {
            panic!("protective handoff")
        };
        assert_eq!(
            quantity.raw(),
            if kind == RiskReducing::Exit { 10 } else { 3 }
        );
        assert_eq!(position.management_owner, "owner");
        drop(runtime);
        runtime = temp.runtime(4); // crash before outbox enqueue
        let rh = runtime.begin_connection(now(5)).unwrap();
        let eh = execd.begin_connection(now(5)).unwrap();
        runtime.receive_frame(eh, now(5)).unwrap();
        execd.receive_frame(rh, now(5)).unwrap();
        runtime.tick(now(6), vec![], false).unwrap();
        let frames = runtime.replay(now(7)).unwrap();
        assert_eq!(frames.len(), 1);
        for _ in 0..2 {
            let reply = execd
                .receive_frame(frames[0].clone(), now(8))
                .unwrap()
                .unwrap();
            runtime.receive_frame(reply, now(8)).unwrap();
        }
        let conn = temp.db("execution.sqlite");
        assert_eq!(count(&conn, "orders"), 0);
        assert_eq!(count(&conn, "idempotency_keys"), 1);
        assert_eq!(
            conn.query_row("SELECT outcome FROM idempotency_keys", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "HUMAN_PROTECTION_DRY_HANDOFF"
        );
        let second = protective("second", kind, 3);
        persist(&mut surface, &second);
        let second = dispatch(&mut surface, &second, 8);
        assert!(
            runtime
                .apply_human(&second, &auth(), now(9))
                .unwrap()
                .result
                .is_err()
        );
        assert_eq!(
            temp.db("runtime.sqlite")
                .query_row("SELECT qty_raw FROM open_positions", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            10
        );
    }
}

/// `IN-0060` / `GPT-AUTO-CHECK-0056` P0-2: a lot that has ever been protected
/// can be protected again.
///
/// The handoff history is append-only and stays that way. What decides whether
/// a lot is already spoken for is the *terminal* fact beside it: while the
/// first handoff can still be acted on, a second reduction is refused; once it
/// can no longer be acted on, the next protective command is judged on its own
/// merits. This exercise uses the TTL, which is the resolution the runtime can
/// establish without the broker; the execution side is covered by
/// `a_fill_that_discharges_a_protective_handoff_releases_its_claim`.
#[test]
fn protect_after_prior_protect_terminal_resolution_is_allowed() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    seed_position(&temp.db("runtime.sqlite"));

    // A is accepted and takes the lot.
    let first = protective_until("protect-a", RiskReducing::Reduce, 3, 50);
    persist(&mut surface, &first);
    let first = dispatch(&mut surface, &first, 2);
    let accepted = runtime.apply_human(&first, &auth(), now(3)).unwrap();
    assert!(accepted.result.is_ok(), "{accepted:?}");

    // B, while A can still be acted on, is refused — unchanged behaviour.
    let second = protective_until("protect-b", RiskReducing::Reduce, 3, 200);
    persist(&mut surface, &second);
    let second = dispatch(&mut surface, &second, 4);
    let refused = runtime.apply_human(&second, &auth(), now(5)).unwrap();
    assert!(refused.result.is_err(), "an unresolved handoff still holds");

    // Past A's TTL nobody can act on it, so C is judged on its own merits.
    let third = protective_until("protect-c", RiskReducing::Reduce, 3, 200);
    persist(&mut surface, &third);
    let third = dispatch(&mut surface, &third, 60);
    let reopened = runtime.apply_human(&third, &auth(), now(60)).unwrap();
    assert!(
        reopened.result.is_ok(),
        "a resolved handoff must not refuse the next protection: {reopened:?}"
    );

    let conn = temp.db("runtime.sqlite");
    assert_eq!(count(&conn, "human_execution_handoffs"), 2, "A and C");
    let (command, resolution, cause): (String, String, String) = conn
        .query_row(
            "SELECT command_id,resolution,cause FROM human_handoff_resolutions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        (command.as_str(), resolution.as_str()),
        ("protect-a", "EXPIRY")
    );
    assert_eq!(cause, "protect-a", "the fact names what ended the claim");

    // Replaying A returns the identical receipt and writes nothing new.
    let replay = runtime.apply_human(&first, &auth(), now(61)).unwrap();
    assert_eq!(replay, accepted);
    assert_eq!(count(&conn, "human_execution_handoffs"), 2);
    assert_eq!(count(&conn, "human_handoff_resolutions"), 1);

    // And the terminal fact is not editable by anyone.
    assert!(
        conn.execute("UPDATE human_handoff_resolutions SET resolution='FILL'", [])
            .is_err()
    );
    assert!(
        conn.execute("DELETE FROM human_handoff_resolutions", [])
            .is_err()
    );
}

/// Lead 6e 10-14: an expired protective handoff is resolved by the runner's sweep
/// (`HostService::expire_protect_handoffs`, every tick), not only when the account's next
/// protective command arrives. At its TTL nothing is resolved; past it one `EXPIRY` row names
/// the command, the handoff is no longer listed, and a later sweep writes nothing.
#[test]
fn an_expired_protective_handoff_is_resolved_by_the_sweep_without_a_later_command() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    seed_position(&temp.db("runtime.sqlite"));
    let first = protective_until("protect-a", RiskReducing::Reduce, 3, 50);
    persist(&mut surface, &first);
    let first = dispatch(&mut surface, &first, 2);
    let accepted = runtime.apply_human(&first, &auth(), now(3)).unwrap();
    assert!(accepted.result.is_ok(), "{accepted:?}");

    assert_eq!(
        runtime.expire_protect_handoffs(now(50)).unwrap(),
        0,
        "not past its TTL"
    );
    assert_eq!(runtime.unresolved_protect_handoffs().unwrap().len(), 1);

    assert_eq!(runtime.expire_protect_handoffs(now(51)).unwrap(), 1);
    assert!(runtime.unresolved_protect_handoffs().unwrap().is_empty());
    let conn = temp.db("runtime.sqlite");
    let resolved: (String, String, String) = conn
        .query_row(
            "SELECT command_id,resolution,cause FROM human_handoff_resolutions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        resolved,
        (
            "protect-a".to_owned(),
            "EXPIRY".to_owned(),
            "protect-a".to_owned()
        )
    );

    assert_eq!(runtime.expire_protect_handoffs(now(60)).unwrap(), 0);
    assert_eq!(count(&conn, "human_handoff_resolutions"), 1);
}

/// Lead 6e 10-15 (the receipt gap, 84): a person's protective handoff whose sell was refused
/// waits (`human_handoff_waits`, which the runner's tick states), and the resolution that ends
/// the handoff deletes that wait in its own transaction (`execution::resolve_protect_handoffs`,
/// every `FILL` · `RECONCILE` · `EXPIRY`) — here the sweep past its TTL.
#[test]
fn a_protective_handoffs_wait_goes_with_its_resolution() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    seed_position(&temp.db("runtime.sqlite"));
    let exit = protective_until("protect-w", RiskReducing::Exit, 0, 50);
    persist(&mut surface, &exit);
    let exit = dispatch(&mut surface, &exit, 2);
    let accepted = runtime.apply_human(&exit, &auth(), now(3)).unwrap();
    assert!(accepted.result.is_ok(), "{accepted:?}");
    let conn = temp.db("runtime.sqlite");
    conn.execute(
        "INSERT INTO human_handoff_waits \
         (command_id, account_id, code, cause, since_ns, updated_at_ns) \
         VALUES ('protect-w', 'KR', 'OPPOSITE_ORDER_PENDING', 'OPPOSITE_BUY_KEPT: pm:x', ?1, ?1)",
        params![now(4).unix_ns],
    )
    .unwrap();
    assert_eq!(runtime.human_handoff_waits().unwrap().len(), 1);

    assert_eq!(runtime.expire_protect_handoffs(now(51)).unwrap(), 1);
    assert_eq!(
        count(&conn, "human_handoff_waits"),
        0,
        "resolved: it waits on nothing"
    );
    assert!(runtime.human_handoff_waits().unwrap().is_empty());
}

/// `GPT-AUTO-CHECK-0056` P0-3: the position revision is a counter, not a clock.
///
/// Two states written inside the same nanosecond, and a state written after the
/// wall clock stepped backwards, must not be able to quote the same — or an
/// earlier — revision than the state they replaced. Reusing one is refused by
/// the storage layer, not by the writer's good manners.
#[test]
fn position_revision_does_not_alias_equal_or_backward_wall_time() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let conn = temp.db("runtime.sqlite");
    seed_position(&conn);

    let req = protective("read-revision", RiskReducing::Reduce, 1);
    persist(&mut surface, &req);
    let req = dispatch(&mut surface, &req, 2);
    let first = runtime.human_revision(&req, now(3)).unwrap();

    // Same `updated_at_ns` as the state it replaces.
    conn.execute(
        "UPDATE open_positions SET qty_raw=9,updated_at_ns=7,state_revision=state_revision+1 \
         WHERE position_id='lot'",
        [],
    )
    .unwrap();
    let second = runtime.human_revision(&req, now(4)).unwrap();
    assert_eq!(second, first + 1, "an equal instant is still a new state");

    // And now the wall clock runs backwards.
    conn.execute(
        "UPDATE open_positions SET qty_raw=8,updated_at_ns=3,state_revision=state_revision+1 \
         WHERE position_id='lot'",
        [],
    )
    .unwrap();
    let third = runtime.human_revision(&req, now(5)).unwrap();
    assert!(third > second, "{third} must follow {second}");
    let stamp: i64 = conn
        .query_row("SELECT updated_at_ns FROM open_positions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(stamp, 3, "the clock really did go backwards");

    // A mutation that leaves the revision alone publishes two states under one
    // identity, so it is refused.
    assert!(
        conn.execute(
            "UPDATE open_positions SET qty_raw=7 WHERE position_id='lot'",
            []
        )
        .is_err()
    );
    assert!(
        conn.execute(
            "UPDATE open_positions SET qty_raw=7,state_revision=1 WHERE position_id='lot'",
            []
        )
        .is_err(),
        "a revision may not go backwards either"
    );
}

#[test]
fn oversize_reduce_and_cross_account_position_are_refused() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    seed_position(&temp.db("runtime.sqlite"));
    let req = protective("too-much", RiskReducing::Reduce, 11);
    persist(&mut surface, &req);
    let req = dispatch(&mut surface, &req, 2);
    assert!(
        runtime
            .apply_human(&req, &auth(), now(3))
            .unwrap()
            .result
            .is_err()
    );
    let mut wrong = protective("other-account", RiskReducing::Exit, 0);
    wrong.account = AccountId::new("US").unwrap();
    persist(&mut surface, &wrong);
    let wrong = dispatch(&mut surface, &wrong, 3);
    assert!(runtime.human_revision(&wrong, now(4)).is_err());
    assert!(
        runtime
            .apply_human(&wrong, &auth(), now(4))
            .unwrap()
            .result
            .is_err()
    );
    assert_eq!(
        count(&temp.db("runtime.sqlite"), "human_execution_handoffs"),
        0
    );
}

#[test]
fn human_decision_roundtrip_is_exact_idempotent_and_append_only() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let row = HumanDecisionRow {
        event_id: "decision".into(),
        account_id: "KR".into(),
        instrument_id: "005930".into(),
        human_action: HumanAction::Sell,
        brain_intent: BrainIntent::Hold,
        divergence: 1,
        qty_raw: Some(2),
        qty_scale: Some(0),
        price_raw: None,
        price_scale: None,
        scenario_id: None,
        scenario_revision: None,
        brain_context_json: "{\"snapshot\":\"fixture\"}".into(),
        note: None,
        occurred_at_ns: now(2).unix_ns,
        ingested_at_ns: now(3).unix_ns,
    };
    let event = HumanDecisionEvent::from_row(row.clone()).unwrap();
    assert!(surface.append_decision(&event).unwrap());
    assert!(!surface.append_decision(&event).unwrap());
    assert_eq!(surface.decision("decision").unwrap(), Some(event));
    let mut changed = row;
    changed.note = Some("changed".into());
    assert!(
        surface
            .append_decision(&HumanDecisionEvent::from_row(changed).unwrap())
            .is_err()
    );
    let conn = temp.db("human.sqlite");
    assert!(
        conn.execute("UPDATE human_decision_events SET divergence=0", [])
            .is_err()
    );
    assert!(
        conn.execute("DELETE FROM human_decision_events", [])
            .is_err()
    );
    let reason: String = conn
        .query_row(
            "SELECT brain_intent FROM human_decision_events WHERE event_id=?1",
            params!["decision"],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(reason, "HOLD");
}

// ── manual release and resume (STRATEGY.md §8: 해제 수동) ─────────────────────

/// A brake release as the operator sends it: all five `IMP-60` §4 axes, bound
/// to this command and to the control revision `revision` the screen showed.
fn release(id: &str, account: &str, kind: RiskIncreasing, revision: u64) -> HumanRequest {
    let mut req = request(
        id,
        account,
        HumanCommandKind::RiskIncreasing(kind),
        revision,
    );
    req.evidence = req
        .evidence
        .with_state_refresh(StateRefresh::new(revision, now(1).unix_ns).unwrap())
        .with_expected_revision(revision)
        .with_confirm(ExplicitConfirm::new(auth().actor().clone(), now(1).unix_ns).unwrap())
        .with_approval(
            ApprovalEvent::new(
                ApprovalId::new(format!("approval-{id}")).unwrap(),
                auth().actor().clone(),
                now(1).unix_ns,
            )
            .unwrap(),
        );
    req
}

/// Takes `req` in, dispatches it against the revision it was taken in at,
/// applies it and finishes the ledger row from the runtime's receipt.
fn apply(
    surface: &mut HumanStore,
    runtime: &mut HostService,
    req: &HumanRequest,
    t: i64,
) -> stock_runtime::human::HumanReceipt {
    persist(surface, req);
    let req = dispatch(surface, req, t);
    let receipt = runtime.apply_human(&req, &auth(), now(t)).unwrap();
    surface.finish(&receipt).unwrap();
    receipt
}

fn refused_by_runtime(receipt: &stock_runtime::human::HumanReceipt) -> String {
    let rejection = receipt.result.as_ref().unwrap_err();
    assert_eq!(rejection.reason(), RejectReason::RuntimeRefused);
    rejection.detail().to_string()
}

/// Kill then release, pause then resume: each brake comes off only by its own
/// manual command, at the revision it names, recorded with the actor and the
/// revision it produced. The release leaves the pause the kill carried.
#[test]
fn a_kill_and_a_pause_come_off_only_by_their_own_manual_command() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let kr = AccountId::new("KR").unwrap();
    let control = |runtime: &mut HostService, t: i64| runtime.account_control(&kr, now(t)).unwrap();

    // Pause (rev 0 → 1), then resume naming rev 1 (→ 2).
    let pause = request("pause", "KR", reducing(RiskReducing::PauseNewRisk), 0);
    assert!(apply(&mut surface, &mut runtime, &pause, 3).result.is_ok());
    assert_eq!(control(&mut runtime, 3).revision, 1);
    let resume = release("resume", "KR", RiskIncreasing::ResumeNewRisk, 1);
    let receipt = apply(&mut surface, &mut runtime, &resume, 4);
    assert_eq!(receipt.result, Ok(HumanEffect::ResumeNewRisk));
    let after = receipt.control_after.clone().unwrap();
    assert_eq!(
        (after.kill_engaged, after.paused, after.revision),
        (false, false, 2)
    );
    assert_eq!(control(&mut runtime, 4), after);
    assert_eq!(
        surface
            .record(resume.command.command_id())
            .unwrap()
            .unwrap()
            .state(),
        State::Applied
    );

    // Kill (rev 2 → 3). A resume under the kill is refused and writes nothing.
    let kill = request("kill", "KR", reducing(RiskReducing::KillActivate), 2);
    assert!(apply(&mut surface, &mut runtime, &kill, 5).result.is_ok());
    let early = release("resume-under-kill", "KR", RiskIncreasing::ResumeNewRisk, 3);
    let receipt = apply(&mut surface, &mut runtime, &early, 6);
    assert!(refused_by_runtime(&receipt).contains("release it before resuming"));
    assert!(receipt.control_after.is_none());
    let killed = control(&mut runtime, 6);
    assert_eq!(
        (killed.kill_engaged, killed.paused, killed.revision),
        (true, true, 3)
    );

    // Release naming rev 3 (→ 4): the kill goes off, its pause stays, and the
    // row says who released it and by which command.
    let off = release("release", "KR", RiskIncreasing::KillRelease, 3);
    let receipt = apply(&mut surface, &mut runtime, &off, 7);
    assert_eq!(receipt.result, Ok(HumanEffect::KillRelease));
    assert_eq!(receipt.revision, 3, "judged against the revision it named");
    let released = control(&mut runtime, 7);
    assert_eq!(
        (released.kill_engaged, released.paused, released.revision),
        (false, true, 4)
    );
    assert_eq!(released.reason, "HUMAN_COMMAND:release");
    assert_eq!(released.actor, auth().principal());
    assert_eq!(released.engaged_at_unix_s, 0);

    // A second release has nothing to release; the resume that follows does.
    let again = release("release-again", "KR", RiskIncreasing::KillRelease, 4);
    let receipt = apply(&mut surface, &mut runtime, &again, 8);
    assert!(refused_by_runtime(&receipt).contains("not engaged"));
    let resume = release(
        "resume-after-release",
        "KR",
        RiskIncreasing::ResumeNewRisk,
        4,
    );
    assert!(apply(&mut surface, &mut runtime, &resume, 9).result.is_ok());
    let open = control(&mut runtime, 9);
    assert_eq!(
        (open.kill_engaged, open.paused, open.revision),
        (false, false, 5)
    );

    // Every command is on the runtime's receipt book, refusals included, and
    // nothing here reached execution.
    let db = temp.db("runtime.sqlite");
    assert_eq!(count(&db, "human_runtime_receipts"), 7);
    assert_eq!(count(&db, "human_execution_handoffs"), 0);
    assert!(!runtime.snapshot().broker_write_capable);
}

/// `req` naming the scope `kind`:`id` in its payload (a scoped kill's arguments).
fn scoped(mut req: HumanRequest, kind: &str, id: &str) -> HumanRequest {
    let command = &req.command;
    req.command = HumanCommand::new(
        command.command_id().clone(),
        command.actor().clone(),
        command.kind(),
        command.target().clone(),
        command.expected_revision(),
        command.issued_at_ns(),
        command.expires_at_ns(),
        HumanPayload::new(std::collections::BTreeMap::from([
            ("scope_id".to_owned(), PayloadValue::Text(id.to_owned())),
            ("scope_kind".to_owned(), PayloadValue::Text(kind.to_owned())),
        ]))
        .unwrap(),
    )
    .unwrap();
    req
}

/// Lead 46 2026-10-13: a scoped kill — one strategy or one instrument of the
/// account — comes on by a protective command and off only by its own manual
/// release at the revision it names, each one moving the account's control
/// revision; a release of a scope not engaged is refused and writes nothing,
/// and the account's own kill and pause are untouched.
#[test]
fn a_scoped_kill_comes_off_only_by_its_own_manual_release() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let kr = AccountId::new("KR").unwrap();
    let control = |runtime: &mut HostService, t: i64| runtime.account_control(&kr, now(t)).unwrap();
    let db = temp.db("runtime.sqlite");
    let row = |db: &Connection, kind: &str, id: &str| -> Option<(bool, String)> {
        db.query_row(
            "SELECT engaged, reason FROM kill_scopes WHERE account_id='KR' AND scope_kind=?1 AND scope_id=?2",
            [kind, id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok()
    };

    // Engage S04 (rev 0 → 1): the scope's row, the account's revision; no kill, no pause.
    let on = scoped(
        request(
            "scope-on",
            "KR",
            reducing(RiskReducing::KillScopeActivate),
            0,
        ),
        "STRATEGY",
        "S04",
    );
    let receipt = apply(&mut surface, &mut runtime, &on, 3);
    assert!(matches!(
        receipt.result,
        Ok(HumanEffect::KillScopeActivate { .. })
    ));
    let after = control(&mut runtime, 3);
    assert_eq!(
        (after.kill_engaged, after.paused, after.revision),
        (false, false, 1)
    );
    assert_eq!(
        row(&db, "STRATEGY", "S04"),
        Some((true, "HUMAN_COMMAND:scope-on".to_owned()))
    );

    // A release of a scope not engaged: refused, nothing written.
    let other = scoped(
        release("scope-off-other", "KR", RiskIncreasing::KillScopeRelease, 1),
        "INSTRUMENT",
        "005930",
    );
    let receipt = apply(&mut surface, &mut runtime, &other, 4);
    assert!(refused_by_runtime(&receipt).contains("not engaged"));
    assert_eq!(control(&mut runtime, 4).revision, 1);
    assert_eq!(row(&db, "INSTRUMENT", "005930"), None);

    // Its own release naming rev 1 (→ 2).
    let off = scoped(
        release("scope-off", "KR", RiskIncreasing::KillScopeRelease, 1),
        "STRATEGY",
        "S04",
    );
    let receipt = apply(&mut surface, &mut runtime, &off, 5);
    assert!(matches!(
        receipt.result,
        Ok(HumanEffect::KillScopeRelease { .. })
    ));
    assert_eq!(control(&mut runtime, 5).revision, 2);
    assert_eq!(
        row(&db, "STRATEGY", "S04"),
        Some((false, "HUMAN_COMMAND:scope-off".to_owned()))
    );

    // A payload that names no valid scope is refused.
    let blank = scoped(
        request(
            "scope-bad",
            "KR",
            reducing(RiskReducing::KillScopeActivate),
            2,
        ),
        "SECTOR",
        "IT",
    );
    let receipt = apply(&mut surface, &mut runtime, &blank, 6);
    assert!(receipt.result.is_err());
    assert_eq!(control(&mut runtime, 6).revision, 2);
}

/// A release is not a protective command: a revision that moved under the
/// operator refuses it (`STALE_COMMAND`) at intake and again at the runtime,
/// where a brake would have been waived.
#[test]
fn a_release_naming_a_stale_revision_is_refused_at_intake_and_at_the_runtime() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let kill = request("kill", "KR", reducing(RiskReducing::KillActivate), 0);
    assert!(apply(&mut surface, &mut runtime, &kill, 3).result.is_ok());

    // Intake: the screen showed rev 0, the runtime is at rev 1.
    let mut stale = release("stale-at-intake", "KR", RiskIncreasing::KillRelease, 0);
    stale.intake_revision = 1;
    persist(&mut surface, &stale);
    assert_eq!(
        surface
            .record(stale.command.command_id())
            .unwrap()
            .unwrap()
            .rejection()
            .unwrap()
            .reason(),
        RejectReason::StaleCommand
    );

    // Runtime: current at intake and at the surface's dispatch, then a pause
    // lands (rev 1 → 2) before the runtime applies it.
    let late = release("stale-at-runtime", "KR", RiskIncreasing::KillRelease, 1);
    persist(&mut surface, &late);
    let late = dispatch(&mut surface, &late, 4);
    let pause = request("pause", "KR", reducing(RiskReducing::PauseNewRisk), 1);
    assert!(apply(&mut surface, &mut runtime, &pause, 5).result.is_ok());
    let receipt = runtime.apply_human(&late, &auth(), now(6)).unwrap();
    assert_eq!(
        receipt.result.as_ref().unwrap_err().reason(),
        RejectReason::StaleCommand
    );
    surface.finish(&receipt).unwrap();
    let control = runtime
        .account_control(&AccountId::new("KR").unwrap(), now(7))
        .unwrap();
    assert!(control.kill_engaged, "a stale release releases nothing");
    assert_eq!(control.revision, 2);
}

/// Only the operator's own verified principal releases anything: a peer that
/// is not the command's actor is refused before any receipt, and a
/// confirmation clicked by someone else is refused by the kernel.
#[test]
fn a_release_by_anyone_but_the_operator_is_refused() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let kill = request("kill", "KR", reducing(RiskReducing::KillActivate), 0);
    assert!(apply(&mut surface, &mut runtime, &kill, 3).result.is_ok());

    let off = release("release", "KR", RiskIncreasing::KillRelease, 1);
    persist(&mut surface, &off);
    let off = dispatch(&mut surface, &off, 4);
    let attacker = ActorAuth::new(
        ActorId::new("attacker").unwrap(),
        AuthMethod::WindowsSid,
        "attacker",
        now(1).unix_ns,
    )
    .unwrap();
    assert!(runtime.apply_human(&off, &attacker, now(5)).is_err());
    assert_eq!(
        count(&temp.db("runtime.sqlite"), "human_runtime_receipts"),
        1,
        "only the kill"
    );

    let mut other = release(
        "release-confirmed-by-other",
        "KR",
        RiskIncreasing::KillRelease,
        1,
    );
    other.evidence = RiskApproval::none()
        .with_actor_auth(auth())
        .with_state_refresh(StateRefresh::new(1, now(1).unix_ns).unwrap())
        .with_expected_revision(1)
        .with_confirm(
            ExplicitConfirm::new(ActorId::new("someone-else").unwrap(), now(1).unix_ns).unwrap(),
        )
        .with_approval(
            ApprovalEvent::new(
                ApprovalId::new("approval-other").unwrap(),
                auth().actor().clone(),
                now(1).unix_ns,
            )
            .unwrap(),
        );
    persist(&mut surface, &other);
    assert!(
        surface
            .prepare(other.command.command_id(), now(6).unix_ns, 1)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        surface
            .record(other.command.command_id())
            .unwrap()
            .unwrap()
            .rejection()
            .unwrap()
            .reason(),
        RejectReason::ActorMismatch
    );
    assert!(
        runtime
            .account_control(&AccountId::new("KR").unwrap(), now(7))
            .unwrap()
            .kill_engaged
    );
}

/// Each market's account is addressed on its own: a kill on US leaves KR at
/// its open state, a release sent to KR has nothing to release, a release
/// whose target names the other account is refused, and only the release
/// sent to US clears US.
#[test]
fn us_and_kr_controls_are_addressed_to_their_own_accounts() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let (kr, us) = (
        AccountId::new("KR-SHADOW-1").unwrap(),
        AccountId::new("US-SHADOW-1").unwrap(),
    );
    let kill = request(
        "kill-us",
        us.as_str(),
        reducing(RiskReducing::KillActivate),
        0,
    );
    assert!(apply(&mut surface, &mut runtime, &kill, 3).result.is_ok());
    assert!(runtime.account_control(&us, now(3)).unwrap().kill_engaged);
    assert!(
        runtime.account_control(&kr, now(3)).is_err(),
        "KR has no row"
    );

    let wrong = release("release-kr", kr.as_str(), RiskIncreasing::KillRelease, 0);
    let receipt = apply(&mut surface, &mut runtime, &wrong, 4);
    assert!(refused_by_runtime(&receipt).contains("not engaged"));
    assert!(runtime.account_control(&us, now(4)).unwrap().kill_engaged);
    assert_eq!(
        count(&temp.db("runtime.sqlite"), "human_account_control"),
        1
    );

    let mut crossed = release(
        "release-crossed",
        us.as_str(),
        RiskIncreasing::KillRelease,
        1,
    );
    crossed.command = HumanCommand::new(
        crossed.command.command_id().clone(),
        auth().actor().clone(),
        HumanCommandKind::RiskIncreasing(RiskIncreasing::KillRelease),
        EntityRef::new(EntityKind::System, EntityId::new(kr.as_str()).unwrap()).unwrap(),
        1,
        now(1).unix_ns,
        now(100).unix_ns,
        HumanPayload::empty(),
    )
    .unwrap();
    let receipt = apply(&mut surface, &mut runtime, &crossed, 5);
    assert!(refused_by_runtime(&receipt).contains("SYSTEM target"));
    assert!(runtime.account_control(&us, now(5)).unwrap().kill_engaged);

    let right = release("release-us", us.as_str(), RiskIncreasing::KillRelease, 1);
    assert!(apply(&mut surface, &mut runtime, &right, 6).result.is_ok());
    assert!(!runtime.account_control(&us, now(6)).unwrap().kill_engaged);
    assert!(
        runtime.account_control(&kr, now(6)).is_err(),
        "KR untouched"
    );
}

/// A control row that contradicts its receipt is unreadable: nothing can be
/// released from it (the kill it may hide stays ACTIVE for every gate).
#[test]
fn a_corrupt_control_row_cannot_be_released() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let kill = request("kill", "KR", reducing(RiskReducing::KillActivate), 0);
    assert!(apply(&mut surface, &mut runtime, &kill, 3).result.is_ok());
    temp.db("runtime.sqlite")
        .execute("UPDATE human_account_control SET paused=0", [])
        .unwrap();
    let kr = AccountId::new("KR").unwrap();
    assert!(runtime.account_control(&kr, now(4)).is_err());
    let off = release("release", "KR", RiskIncreasing::KillRelease, 1);
    persist(&mut surface, &off);
    let off = dispatch(&mut surface, &off, 5);
    assert!(runtime.apply_human(&off, &auth(), now(6)).is_err());
    let db = temp.db("runtime.sqlite");
    assert_eq!(count(&db, "human_runtime_receipts"), 1, "only the kill");
    let engaged: i64 = db
        .query_row("SELECT engaged FROM kill_switch", [], |r| r.get(0))
        .unwrap();
    assert_eq!(engaged, 1);
}

// ── console recovery: each pending command is settled on its own ─────────────

/// The runtime's human pipe in-process: the pipe server's own decision
/// (`human_ipc::answer`) over `accounts`, with exchanges about `unreachable`
/// failing as a dead pipe would.
struct Pipe<'a> {
    host: &'a mut HostService,
    accounts: BTreeSet<AccountId>,
    at: i64,
    unreachable: Option<&'static str>,
    exchanges: usize,
}
impl<'a> Pipe<'a> {
    fn new(host: &'a mut HostService, accounts: &[&str], at: i64) -> Self {
        Self {
            host,
            accounts: accounts
                .iter()
                .map(|a| AccountId::new(*a).unwrap())
                .collect(),
            at,
            unreachable: None,
            exchanges: 0,
        }
    }
}
impl HumanTransport for Pipe<'_> {
    fn exchange(&mut self, message: &HumanMessage) -> stock_host::service::Result<HumanResponse> {
        self.exchanges += 1;
        let (HumanMessage::Inspect { request } | HumanMessage::Apply { request }) = message;
        if self.unreachable == Some(request.command.command_id().as_str()) {
            return Err(HostError::Contract("human runtime pipe unavailable"));
        }
        self.at += 1;
        answer(
            self.host,
            &self.accounts,
            message,
            auth().principal(),
            now(self.at),
        )
    }
}
fn clock_from(start: i64) -> impl FnMut() -> stock_host::service::Result<i64> {
    let mut t = start;
    move || {
        t += 1;
        Ok(now(t).unix_ns)
    }
}
fn rejection_of(surface: &HumanStore, id: &str) -> (RejectReason, String) {
    let record = surface
        .record(&CommandId::new(id).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(record.state(), State::Rejected, "{id}");
    let rejection = record.rejection().unwrap();
    (rejection.reason(), rejection.detail().to_string())
}
fn state_of(surface: &HumanStore, id: &str) -> State {
    surface
        .record(&CommandId::new(id).unwrap())
        .unwrap()
        .unwrap()
        .state()
}

/// A KR command the runtime will never take (its account is not served) and a
/// US command whose pipe exchange fails are left behind by earlier consoles.
/// Neither holds back the US kill: the KR ones end REJECTED with the runtime's
/// reason, the unreachable one stays recoverable, and the kill is applied.
#[test]
fn a_stuck_kr_command_does_not_block_a_us_kill() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let kr_pause = request(
        "kr-pause",
        "KR-SHADOW-1",
        reducing(RiskReducing::PauseNewRisk),
        0,
    );
    persist(&mut surface, &kr_pause);
    dispatch(&mut surface, &kr_pause, 3);
    let kr_reconcile = request(
        "kr-reconcile",
        "KR-SHADOW-1",
        reducing(RiskReducing::RequestReconcile),
        0,
    );
    persist(&mut surface, &kr_reconcile);
    let us_unreached = request(
        "us-pause-unreached",
        "US-SHADOW-1",
        reducing(RiskReducing::PauseNewRisk),
        0,
    );
    persist(&mut surface, &us_unreached);
    let us_kill = request(
        "us-kill",
        "US-SHADOW-1",
        reducing(RiskReducing::KillActivate),
        0,
    );
    persist(&mut surface, &us_kill);

    let mut pipe = Pipe::new(&mut runtime, &["US-SHADOW-1"], 10);
    pipe.unreachable = Some("us-pause-unreached");
    let outcomes = recover_pending(
        &mut surface,
        auth().principal(),
        &mut pipe,
        &mut clock_from(10),
    )
    .unwrap();
    drop(pipe);
    let outcome = |id: &str| {
        outcomes
            .iter()
            .find(|(done, _)| done.as_str() == id)
            .map(|(_, settled)| settled.clone())
            .unwrap()
    };
    assert_eq!(outcome("kr-pause"), Settled::Terminal);
    assert_eq!(outcome("kr-reconcile"), Settled::Terminal);
    assert_eq!(outcome("us-kill"), Settled::Terminal);
    assert!(matches!(outcome("us-pause-unreached"), Settled::Retry(_)));

    for id in ["kr-pause", "kr-reconcile"] {
        let (reason, detail) = rejection_of(&surface, id);
        assert_eq!(reason, RejectReason::RuntimeRefused);
        assert!(detail.contains("not served"), "{detail}");
    }
    assert_eq!(state_of(&surface, "us-kill"), State::Applied);
    assert_eq!(state_of(&surface, "us-pause-unreached"), State::Received);
    assert!(
        runtime
            .account_control(&AccountId::new("US-SHADOW-1").unwrap(), now(20))
            .unwrap()
            .kill_engaged
    );
    // The KR commands never reached the runtime's book.
    assert_eq!(
        count(&temp.db("runtime.sqlite"), "human_runtime_receipts"),
        1
    );
}

/// A RECEIVED command whose TTL ran out is expired by the console itself: the
/// kernel's own dispatch check, no runtime exchange at all.
#[test]
fn an_expired_received_command_is_expired_locally() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let req = request("stale-kill", "KR", reducing(RiskReducing::KillActivate), 0);
    persist(&mut surface, &req);
    let mut pipe = Pipe::new(&mut runtime, &["KR"], 200);
    let settled = settle(
        &mut surface,
        req.command.command_id(),
        auth().principal(),
        &mut pipe,
        &mut clock_from(150),
    )
    .unwrap();
    assert_eq!(settled, Settled::Terminal);
    assert_eq!(pipe.exchanges, 0, "the runtime was not asked");
    drop(pipe);
    assert_eq!(
        rejection_of(&surface, "stale-kill").0,
        RejectReason::Expired
    );
    assert_eq!(count(&temp.db("runtime.sqlite"), "kill_switch"), 0);
}

/// A draining runtime refuses a command it never took — which then ends
/// REJECTED — but returns the receipt of one it already applied (a lost ACK is
/// not a refusal). The next boot takes a later STOP.
#[test]
fn a_draining_runtime_refuses_a_queued_command_and_a_later_stop_goes_through() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let drain = request("drain", "KR", reducing(RiskReducing::Drain), 0);
    persist(&mut surface, &drain);
    let drain = dispatch(&mut surface, &drain, 3);
    let kill = request("queued-kill", "KR", reducing(RiskReducing::KillActivate), 0);
    persist(&mut surface, &kill);
    dispatch(&mut surface, &kill, 3);
    // The DRAIN reached the runtime; its ACK did not reach the console.
    let drained = runtime.apply_human(&drain, &auth(), now(4)).unwrap();
    assert_eq!(drained.result, Ok(HumanEffect::Drain));
    assert_eq!(runtime.snapshot().lifecycle_state, ServiceState::Draining);

    let mut pipe = Pipe::new(&mut runtime, &["KR"], 10);
    let outcomes = recover_pending(
        &mut surface,
        auth().principal(),
        &mut pipe,
        &mut clock_from(10),
    )
    .unwrap();
    drop(pipe);
    assert!(outcomes.iter().all(|(_, s)| *s == Settled::Terminal));
    assert_eq!(state_of(&surface, "drain"), State::Applied);
    let (reason, detail) = rejection_of(&surface, "queued-kill");
    assert_eq!(reason, RejectReason::RuntimeRefused);
    assert_eq!(detail, "runtime is draining");
    assert_eq!(count(&temp.db("runtime.sqlite"), "kill_switch"), 0);

    drop(runtime);
    let mut runtime = temp.runtime(20);
    let stop = request("stop", "KR", reducing(RiskReducing::Stop), 0);
    persist(&mut surface, &stop);
    let mut pipe = Pipe::new(&mut runtime, &["KR"], 30);
    let settled = settle(
        &mut surface,
        stop.command.command_id(),
        auth().principal(),
        &mut pipe,
        &mut clock_from(30),
    )
    .unwrap();
    drop(pipe);
    assert_eq!(settled, Settled::Terminal);
    assert_eq!(state_of(&surface, "stop"), State::Applied);
    assert_eq!(runtime.snapshot().lifecycle_state, ServiceState::Draining);
}

// ── §9-3 a person's orders: the runtime's evaluate ──────────────────────────

fn payload(entries: &[(&str, PayloadValue)]) -> HumanPayload {
    HumanPayload::new(
        entries
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect(),
    )
    .unwrap()
}

fn amount(raw: i64) -> PayloadValue {
    PayloadValue::Amount(Fixed::new(raw, 0).unwrap())
}

fn word(text: &str) -> PayloadValue {
    PayloadValue::Text(text.to_owned())
}

/// A §9-3 order command of `kind` on `target` against `revision`, with `entries`: the five
/// `IMP-60` §4 axes bound for a risk increase (as [`increasing`]), the audit anchor alone for a
/// reduction.
fn order_command(
    id: &str,
    kind: HumanCommandKind,
    target: EntityRef,
    revision: u64,
    entries: &[(&str, PayloadValue)],
) -> HumanRequest {
    let mut req = request(id, "KR", kind, revision);
    if kind.risk_class() == RiskClass::Increasing {
        req.evidence = req
            .evidence
            .with_state_refresh(StateRefresh::new(revision, now(1).unix_ns).unwrap())
            .with_expected_revision(revision)
            .with_confirm(ExplicitConfirm::new(auth().actor().clone(), now(1).unix_ns).unwrap())
            .with_approval(
                ApprovalEvent::new(
                    ApprovalId::new(id).unwrap(),
                    auth().actor().clone(),
                    now(1).unix_ns,
                )
                .unwrap(),
            );
    }
    req.command = HumanCommand::new(
        req.command.command_id().clone(),
        auth().actor().clone(),
        kind,
        target,
        revision,
        now(1).unix_ns,
        now(100).unix_ns,
        payload(entries),
    )
    .unwrap();
    req
}

fn account_target() -> EntityRef {
    EntityRef::new(EntityKind::System, EntityId::new("KR").unwrap()).unwrap()
}

fn lot_target() -> EntityRef {
    EntityRef::new(EntityKind::Position, EntityId::new("lot").unwrap()).unwrap()
}

/// `req` taken in, dispatched and applied by `runtime` at `t`: its receipt.
fn applied(
    surface: &mut HumanStore,
    runtime: &mut HostService,
    req: &HumanRequest,
    t: i64,
) -> stock_runtime::human::HumanReceipt {
    persist(surface, req);
    let req = dispatch(surface, req, t);
    runtime.apply_human(&req, &auth(), now(t + 1)).unwrap()
}

/// The `NEW_ENTRY` of a `LIMIT` buy at 70,000 with its stop at 66,000.
fn entry_fields() -> Vec<(&'static str, PayloadValue)> {
    vec![
        ("instrument_id", word("KR:005930")),
        ("side", word("BUY")),
        ("order_type", word("LIMIT")),
        ("qty", amount(10)),
        ("limit_price", amount(70_000)),
        ("tif", word("DAY")),
        ("stop_line", amount(66_000)),
    ]
}

/// §9-3 (lead 6e 10-14): a `NEW_ENTRY` with its five axes and its fields is an `Entry` handoff —
/// the order as asked, the stop line, the take-profit, the playbook the person chose (on the zone
/// the runner states of the instrument, X3) and the popup's amount confirmation — recorded for
/// the runner and as execd's evidence, and it moves no account control row. What its fields
/// cannot say is refused, nothing reinterpreted.
#[test]
fn a_new_entry_is_handed_to_the_runner_as_asked_and_moves_no_control_row() {
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let mut fields = entry_fields();
    fields.extend([
        ("tp_line", amount(80_000)),
        ("playbook", word("PB_PULL")),
        ("confirm_high_value", PayloadValue::Count(1)),
    ]);
    let entry = order_command(
        "entry",
        HumanCommandKind::RiskIncreasing(RiskIncreasing::NewEntry),
        account_target(),
        0,
        &fields,
    );
    runtime.state_playbook_bands([("KR:005930".to_owned(), Some(zone(67_000)))]);
    let receipt = applied(&mut surface, &mut runtime, &entry, 3);
    let Ok(HumanEffect::Handoff(HumanHandoff::Entry {
        instrument_id,
        quantity,
        order,
        stop_line,
        tp_line,
        playbook,
        confirm_high_value,
        ..
    })) = &receipt.result
    else {
        panic!("an Entry handoff: {receipt:?}");
    };
    assert_eq!(instrument_id, "KR:005930");
    assert_eq!(*quantity, Fixed::new(10, 0).unwrap());
    assert_eq!(
        *order,
        HumanOrder {
            order_type: HumanOrderType::Limit,
            limit_price: Some(Fixed::new(70_000, 0).unwrap()),
            tif: HumanTif::Day,
        }
    );
    assert_eq!(*stop_line, Fixed::new(66_000, 0).unwrap());
    assert_eq!(*tp_line, Some(Fixed::new(80_000, 0).unwrap()));
    assert_eq!(*playbook, Some(HumanPlaybook::Pull));
    assert!(*confirm_high_value);
    assert_eq!(receipt.control_after, None, "no control row moves");
    let runtime_db = temp.db("runtime.sqlite");
    assert_eq!(count(&runtime_db, "human_execution_handoffs"), 1);
    assert_eq!(count(&runtime_db, "human_account_control"), 0);

    let refused = |id: &str, fields: Vec<(&'static str, PayloadValue)>| {
        let temp = Temp::new();
        let mut surface = temp.surface(1);
        let mut runtime = temp.runtime(1);
        let req = order_command(
            id,
            HumanCommandKind::RiskIncreasing(RiskIncreasing::NewEntry),
            account_target(),
            0,
            &fields,
        );
        let receipt = applied(&mut surface, &mut runtime, &req, 3);
        let rejection = receipt.result.unwrap_err();
        assert_eq!(rejection.reason(), RejectReason::RuntimeRefused, "{id}");
        assert_eq!(
            count(&temp.db("runtime.sqlite"), "human_execution_handoffs"),
            0,
            "{id}"
        );
        rejection.detail().to_owned()
    };
    let without = |key: &str| {
        entry_fields()
            .into_iter()
            .filter(|(field, _)| *field != key)
            .collect::<Vec<_>>()
    };
    let with = |key: &'static str, value: PayloadValue| {
        let mut fields = without(key);
        fields.push((key, value));
        fields
    };
    assert!(refused("no-stop", without("stop_line")).contains("stop line"));
    assert!(refused("stop-above", with("stop_line", amount(71_000))).contains("stop line"));
    assert!(
        refused("tp-below", {
            let mut fields = entry_fields();
            fields.push(("tp_line", amount(69_000)));
            fields
        })
        .contains("take-profit")
    );
    assert!(
        refused("hyphen", {
            let mut fields = entry_fields();
            fields.push(("playbook", word("PB-PULL")));
            fields
        })
        .contains("playbook")
    );
    // T2.6: a person's order is a LIMIT order — MARKET is refused by the runtime too, whoever
    // sends it.
    assert!(refused("market-priced", with("order_type", word("MARKET"))).contains("LIMIT order"));
    assert!(refused("sell", with("side", word("SELL"))).contains("BUY"));
    assert!(
        refused("stranger", {
            let mut fields = entry_fields();
            fields.push(("reason", word("why not")));
            fields
        })
        .contains("key")
    );
}

/// T2.6 (lead): an `ORDER_MODIFY` of a person's working `MARKET` order is refused whatever it
/// corrects — a correction is a cancel and a new order of the same type, so it would place a new
/// `MARKET` order; the same correction of a `LIMIT` order is a `Modify` handoff.
#[test]
fn a_market_order_is_never_corrected() {
    use stock_runtime::human::{HumanSide, OrderControl};

    let target = EntityRef::new(EntityKind::Order, EntityId::new("buy:CMD-1").unwrap()).unwrap();
    let control = |order_type: HumanOrderType, limit_price: Option<i64>| OrderControl {
        intent_id: "buy:CMD-1".to_owned(),
        account: AccountId::new("KR").unwrap(),
        instrument_id: "KR:005930".to_owned(),
        position_id: "KR:lot".to_owned(),
        side: HumanSide::Buy,
        order_type,
        limit_price: limit_price.map(|raw| Fixed::new(raw, 0).unwrap()),
        quantity: Fixed::new(10, 0).unwrap(),
        filled: Fixed::new(0, 0).unwrap(),
        working: true,
        human: true,
        take_profit: false,
    };
    let judged = |id: &str, order: &OrderControl, entries: &[(&str, PayloadValue)]| {
        let temp = Temp::new();
        let mut surface = temp.surface(1);
        let req = order_command(
            id,
            HumanCommandKind::RiskIncreasing(RiskIncreasing::OrderModify),
            target.clone(),
            0,
            entries,
        );
        persist(&mut surface, &req);
        let req = dispatch(&mut surface, &req, 3);
        stock_runtime::human::evaluate(&req, &auth(), now(4).unix_ns, 0, None, Some(order), None)
            .unwrap()
            .result
    };
    let market = control(HumanOrderType::Market, None);
    for (id, entries) in [
        ("market-qty", vec![("qty", amount(5))]),
        ("market-price", vec![("limit_price", amount(70_000))]),
    ] {
        let refused = judged(id, &market, &entries).unwrap_err();
        assert_eq!(refused.reason(), RejectReason::RuntimeRefused, "{id}");
        assert!(
            refused.detail().contains("MARKET order is not corrected"),
            "{id}: {}",
            refused.detail()
        );
    }
    let limit = control(HumanOrderType::Limit, Some(71_000));
    let Ok(HumanEffect::Handoff(HumanHandoff::Modify { quantity, .. })) =
        judged("limit-qty", &limit, &[("qty", amount(5))])
    else {
        panic!("a LIMIT order's correction is a Modify handoff");
    };
    assert_eq!(quantity, Some(Fixed::new(5, 0).unwrap()));
}

/// §9-3: an `ADD` on an open lot is an `Add` handoff for its quantity and order; `REDUCE` and
/// `EXIT` carry the person's order fields on their protective handoff — a `LIMIT` reduce its
/// price, an `EXIT` at the opening auction its time in force — and without them are the
/// marketable protective sell they always were (the break-glass console's; the desk door sends
/// none since T2.6). A `MARKET` order is refused (T2.6). An `ORDER_CANCEL` of an id the runtime
/// holds no order of is refused.
#[test]
fn an_add_and_priced_sells_carry_the_persons_order_fields() {
    let add = |kind: HumanCommandKind, id: &str, entries: &[(&str, PayloadValue)]| {
        let temp = Temp::new();
        let mut surface = temp.surface(1);
        let mut runtime = temp.runtime(1);
        seed_position(&temp.db("runtime.sqlite"));
        // An ORDER target is judged against the account's control revision (0, no row), a
        // POSITION target against the lot's (1).
        let (target, revision) = if kind
            == HumanCommandKind::RiskIncreasing(RiskIncreasing::OrderCancel)
        {
            (
                EntityRef::new(EntityKind::Order, EntityId::new("buy:nobody").unwrap()).unwrap(),
                0,
            )
        } else {
            (lot_target(), 1)
        };
        let req = order_command(id, kind, target, revision, entries);
        applied(&mut surface, &mut runtime, &req, 3).result
    };
    let Ok(HumanEffect::Handoff(HumanHandoff::Add {
        quantity, order, ..
    })) = add(
        HumanCommandKind::RiskIncreasing(RiskIncreasing::Add),
        "add",
        &[
            ("order_type", word("LIMIT")),
            ("qty", amount(5)),
            ("limit_price", amount(110)),
            ("tif", word("DAY")),
        ],
    )
    else {
        panic!("an Add handoff");
    };
    assert_eq!(quantity, Fixed::new(5, 0).unwrap());
    assert_eq!(order.order_type, HumanOrderType::Limit);
    for (id, kind, entries) in [
        (
            "add-market",
            HumanCommandKind::RiskIncreasing(RiskIncreasing::Add),
            vec![
                ("order_type", word("MARKET")),
                ("qty", amount(5)),
                ("tif", word("DAY")),
            ],
        ),
        (
            "exit-market",
            reducing(RiskReducing::Exit),
            vec![("order_type", word("MARKET"))],
        ),
    ] {
        let market = add(kind, id, &entries).unwrap_err();
        assert_eq!(market.reason(), RejectReason::RuntimeRefused, "{id}");
        assert!(
            market.detail().contains("LIMIT order"),
            "{}",
            market.detail()
        );
    }

    let Ok(HumanEffect::Handoff(HumanHandoff::Protect {
        quantity, order, ..
    })) = add(
        reducing(RiskReducing::Reduce),
        "reduce",
        &[
            ("qty", amount(3)),
            ("order_type", word("LIMIT")),
            ("limit_price", amount(120)),
        ],
    )
    else {
        panic!("a priced reduce");
    };
    assert_eq!(quantity, Fixed::new(3, 0).unwrap());
    assert_eq!(
        order,
        Some(HumanOrder {
            order_type: HumanOrderType::Limit,
            limit_price: Some(Fixed::new(120, 0).unwrap()),
            tif: HumanTif::Day,
        })
    );
    let Ok(HumanEffect::Handoff(HumanHandoff::Protect {
        quantity, order, ..
    })) = add(
        reducing(RiskReducing::Exit),
        "exit",
        &[
            ("order_type", word("LIMIT")),
            ("limit_price", amount(100)),
            ("tif", word("OPG")),
        ],
    )
    else {
        panic!("an auction exit");
    };
    assert_eq!(quantity, Fixed::new(10, 0).unwrap(), "the whole lot");
    assert_eq!(order.map(|order| order.tif), Some(HumanTif::Opg));
    let Ok(HumanEffect::Handoff(HumanHandoff::Protect { order, .. })) =
        add(reducing(RiskReducing::Exit), "exit-plain", &[])
    else {
        panic!("a plain exit");
    };
    assert_eq!(order, None, "the marketable protective sell");

    let cancel = add(
        HumanCommandKind::RiskIncreasing(RiskIncreasing::OrderCancel),
        "cancel",
        &[],
    )
    .unwrap_err();
    assert_eq!(cancel.reason(), RejectReason::RuntimeRefused);
    assert!(cancel.detail().contains("no order"), "{}", cancel.detail());
}

/// The zone the runner states of an instrument with its low at `lo` won (§9-3 X3).
fn zone(lo: i64) -> stock_host::composition::human::PlaybookBand {
    stock_host::composition::human::PlaybookBand {
        market: stock_domain::market::MarketId::Kr,
        lo: Fixed::new(lo, 0).unwrap(),
        hi: Fixed::new(lo + 1_000, 0).unwrap(),
        holds_price: true,
        observed_at_ns: now(1).unix_ns,
    }
}

/// §9-3 X3 (lead 6e 10-14): a `NEW_ENTRY` that chose a playbook is evaluated against the zone the
/// runner states of its instrument. None stated — never, withdrawn since, or only another
/// instrument's — is `HUMAN_PLAYBOOK_ZONES_UNREAD`; a zone whose `X`, its low floored onto the tick
/// grid, is not above the stop line 66,000 (66,000; 66,050 → 66,000) is
/// `HUMAN_PLAYBOOK_X_NOT_ABOVE_STOP` — refused at evaluate, nothing handed off. A zone with `X`
/// above it hands the entry off, and an entry without a playbook reads no zone.
#[test]
fn a_playbook_entry_is_refused_at_evaluate_without_the_runners_zone() {
    let outcome = |id: &str, zones: &[(&str, Option<i64>)], playbook: Option<&str>| {
        let temp = Temp::new();
        let mut surface = temp.surface(1);
        let mut runtime = temp.runtime(1);
        runtime.state_playbook_bands(
            zones
                .iter()
                .map(|(instrument, lo)| ((*instrument).to_owned(), lo.map(zone))),
        );
        let mut fields = entry_fields();
        if let Some(playbook) = playbook {
            fields.push(("playbook", word(playbook)));
        }
        let req = order_command(
            id,
            HumanCommandKind::RiskIncreasing(RiskIncreasing::NewEntry),
            account_target(),
            0,
            &fields,
        );
        let receipt = applied(&mut surface, &mut runtime, &req, 3);
        let result = receipt
            .result
            .map(|_| ())
            .map_err(|rejection| (rejection.reason(), rejection.detail().to_owned()));
        let handoffs = count(&temp.db("runtime.sqlite"), "human_execution_handoffs");
        (result, handoffs)
    };
    let refused = |id: &str, zones: &[(&str, Option<i64>)], prefix: &str| {
        let (result, handoffs) = outcome(id, zones, Some("PB_BRK"));
        let (reason, detail) = result.expect_err(id);
        assert_eq!(reason, RejectReason::RuntimeRefused, "{id}");
        assert!(detail.starts_with(prefix), "{id}: {detail}");
        assert_eq!(handoffs, 0, "{id}");
    };
    let unread = "HUMAN_PLAYBOOK_ZONES_UNREAD: PB_BRK: ";
    refused("never", &[], unread);
    refused(
        "withdrawn",
        &[("KR:005930", Some(67_000)), ("KR:005930", None)],
        unread,
    );
    refused("another", &[("KR:000660", Some(67_000))], unread);
    let low = "HUMAN_PLAYBOOK_X_NOT_ABOVE_STOP: PB_BRK: ";
    refused("on-stop", &[("KR:005930", Some(66_000))], low);
    refused("floored-on-stop", &[("KR:005930", Some(66_050))], low);

    assert_eq!(
        outcome("above", &[("KR:005930", Some(67_000))], Some("PB_BRK")),
        (Ok(()), 1)
    );
    assert_eq!(outcome("plain", &[], None), (Ok(()), 1));
}

/// The runtime spells a person's playbook as the strategy layer does (`Playbook::code`): the
/// runtime cannot depend on `stock-strategy`, the desk's door reads its codes, so the two
/// spellings are pinned together here.
#[test]
fn a_persons_playbook_is_spelled_as_the_strategy_layers() {
    use stock_strategy::playbook::Playbook;
    for (mine, theirs) in [
        (HumanPlaybook::Pull, Playbook::Pull),
        (HumanPlaybook::Brk, Playbook::Brk),
    ] {
        assert_eq!(mine.code(), theirs.code());
        assert_eq!(HumanPlaybook::from_code(theirs.code()), Some(mine));
    }
    assert_eq!(HumanPlaybook::from_code("PB-PULL"), None);
}

/// §9-3 U8 (lead 6e 10-15): a person's `STOP_RAISE` of a held lot is a `StopRaise` handoff — the
/// lot as read and the new stop — taken at a moved revision as every brake is (a stop only rises),
/// recorded for the runner, and it moves no account control row. A stop that is not positive, a
/// key beside `stop`, or no stop at all is refused, nothing handed off.
#[test]
fn a_stop_raise_is_handed_to_the_runner_at_a_moved_revision() {
    let stop_raise = |id: &str, revision: u64, entries: &[(&str, PayloadValue)]| {
        let mut req = request(id, "KR", reducing(RiskReducing::StopRaise), revision);
        req.command = HumanCommand::new(
            req.command.command_id().clone(),
            auth().actor().clone(),
            reducing(RiskReducing::StopRaise),
            EntityRef::new(EntityKind::Position, EntityId::new("lot").unwrap()).unwrap(),
            revision,
            now(1).unix_ns,
            now(100).unix_ns,
            payload(entries),
        )
        .unwrap();
        req
    };
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    seed_position(&temp.db("runtime.sqlite"));
    // The lot is at revision 1; the person's screen read 0.
    let raise = stop_raise("raise", 0, &[("stop", amount(9_500))]);
    let receipt = applied(&mut surface, &mut runtime, &raise, 3);
    let Ok(HumanEffect::Handoff(HumanHandoff::StopRaise { position, stop, .. })) = &receipt.result
    else {
        panic!("a StopRaise handoff: {receipt:?}");
    };
    assert_eq!(position.position_id, "lot");
    assert_eq!(*stop, Fixed::new(9_500, 0).unwrap());
    assert_eq!(receipt.control_after, None, "no control row moves");
    let runtime_db = temp.db("runtime.sqlite");
    assert_eq!(count(&runtime_db, "human_execution_handoffs"), 1);
    assert_eq!(count(&runtime_db, "human_account_control"), 0);

    for (id, entries) in [
        ("zero", vec![("stop", amount(0))]),
        ("beside", vec![("stop", amount(9_500)), ("qty", amount(1))]),
        ("none", Vec::new()),
    ] {
        let req = stop_raise(id, 1, &entries);
        let receipt = applied(&mut surface, &mut runtime, &req, 5);
        let rejection = receipt.result.expect_err(id);
        assert_eq!(rejection.reason(), RejectReason::RuntimeRefused, "{id}");
    }
    assert_eq!(
        count(&runtime_db, "human_execution_handoffs"),
        1,
        "nothing more handed off"
    );
}

/// §9-3 (audit #5 HIGH-2, lead 6e 10-15): a person's `TP_LINE` of a held lot is a `TpLine`
/// handoff — the lot as read and the line, or none to retire it — taken at a moved revision as
/// every reduction is, and it moves no account control row. A line that is not positive or a key
/// beside `tp` is refused, nothing handed off.
#[test]
fn a_tp_line_is_handed_to_the_runner_at_a_moved_revision() {
    let tp_line = |id: &str, revision: u64, entries: &[(&str, PayloadValue)]| {
        let mut req = request(id, "KR", reducing(RiskReducing::TpLine), revision);
        req.command = HumanCommand::new(
            req.command.command_id().clone(),
            auth().actor().clone(),
            reducing(RiskReducing::TpLine),
            EntityRef::new(EntityKind::Position, EntityId::new("lot").unwrap()).unwrap(),
            revision,
            now(1).unix_ns,
            now(100).unix_ns,
            payload(entries),
        )
        .unwrap();
        req
    };
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    seed_position(&temp.db("runtime.sqlite"));
    // The lot is at revision 1; the person's screen read 0.
    let set = tp_line("set", 0, &[("tp", amount(11_000))]);
    let receipt = applied(&mut surface, &mut runtime, &set, 3);
    let Ok(HumanEffect::Handoff(HumanHandoff::TpLine { position, line, .. })) = &receipt.result
    else {
        panic!("a TpLine handoff: {receipt:?}");
    };
    assert_eq!(position.position_id, "lot");
    assert_eq!(*line, Some(Fixed::new(11_000, 0).unwrap()));
    assert_eq!(receipt.control_after, None, "no control row moves");

    let retire = tp_line("retire", 1, &[]);
    let receipt = applied(&mut surface, &mut runtime, &retire, 4);
    let Ok(HumanEffect::Handoff(HumanHandoff::TpLine { line, .. })) = &receipt.result else {
        panic!("a TpLine handoff: {receipt:?}");
    };
    assert_eq!(*line, None, "no line retires it");
    let runtime_db = temp.db("runtime.sqlite");
    assert_eq!(count(&runtime_db, "human_execution_handoffs"), 2);
    assert_eq!(count(&runtime_db, "human_account_control"), 0);

    for (id, entries) in [
        ("zero", vec![("tp", amount(0))]),
        ("beside", vec![("tp", amount(11_000)), ("qty", amount(1))]),
    ] {
        let req = tp_line(id, 1, &entries);
        let receipt = applied(&mut surface, &mut runtime, &req, 5);
        let rejection = receipt.result.expect_err(id);
        assert_eq!(rejection.reason(), RejectReason::RuntimeRefused, "{id}");
    }
    assert_eq!(
        count(&runtime_db, "human_execution_handoffs"),
        2,
        "nothing more handed off"
    );
}

/// Owner ticket design 2026-10-19 (lead 10-19): the `NEW_ENTRY` of a ticket — 10 shares at
/// 70,000, then 10 at 69,000 and 20 at 68,000; stop lines 15 at 67,000 and 25 at 65,000;
/// take-profit lines 20 at 75,000 and 10 at 80,000; an invalidation line at 66,000.
fn ticket_fields() -> Vec<(&'static str, PayloadValue)> {
    let mut fields: Vec<_> = entry_fields()
        .into_iter()
        .filter(|(key, _)| *key != "stop_line")
        .collect();
    fields.extend([
        ("legs", PayloadValue::Count(3)),
        ("leg_2_price", amount(69_000)),
        ("leg_2_qty", amount(10)),
        ("leg_3_price", amount(68_000)),
        ("leg_3_qty", amount(20)),
        ("stop_lines", PayloadValue::Count(2)),
        ("stop_1_price", amount(65_000)),
        ("stop_1_qty", amount(25)),
        ("stop_2_price", amount(67_000)),
        ("stop_2_qty", amount(15)),
        ("tp_lines", PayloadValue::Count(2)),
        ("tp_1_price", amount(80_000)),
        ("tp_1_qty", amount(10)),
        ("tp_2_price", amount(75_000)),
        ("tp_2_qty", amount(20)),
        ("invalidation", amount(66_000)),
    ]);
    fields
}

/// Owner ticket design 2026-10-19 (lead 10-19): a ticket's `NEW_ENTRY` is an `Entry` handoff with
/// its legs and lines — the first leg the order itself, the lowest stop line its `stop_line` (the
/// lot's stop: 1R, x3 and `BELOW_INVALIDATION` read it), the stop lines highest first and the
/// take-profit lines lowest first — and each rule of the ticket refuses what breaks it, nothing
/// handed off: legs strictly descending, every leg above the highest stop line, the stop lines'
/// shares every leg's, the take-profit lines' at most that, the invalidation line between the
/// lowest stop line and the first leg, one stop line on a playbook lot, one form of each line,
/// no line past its count.
#[test]
fn a_ticket_entry_carries_its_legs_and_lines_and_each_rule_refuses() {
    let line = |price: i64, qty: i64| stock_runtime::human::HumanLine {
        price: Fixed::new(price, 0).unwrap(),
        qty: Fixed::new(qty, 0).unwrap(),
    };
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    let entry = order_command(
        "ticket",
        HumanCommandKind::RiskIncreasing(RiskIncreasing::NewEntry),
        account_target(),
        0,
        &ticket_fields(),
    );
    let receipt = applied(&mut surface, &mut runtime, &entry, 3);
    let Ok(HumanEffect::Handoff(HumanHandoff::Entry {
        quantity,
        order,
        stop_line,
        tp_line,
        legs,
        stop_lines,
        tp_lines,
        invalidation,
        ..
    })) = &receipt.result
    else {
        panic!("an Entry handoff: {receipt:?}");
    };
    assert_eq!(*quantity, Fixed::new(10, 0).unwrap());
    assert_eq!(order.limit_price, Some(Fixed::new(70_000, 0).unwrap()));
    assert_eq!(
        *stop_line,
        Fixed::new(65_000, 0).unwrap(),
        "the lowest line is the lot's stop"
    );
    assert_eq!(*tp_line, None);
    assert_eq!(*legs, vec![line(69_000, 10), line(68_000, 20)]);
    assert_eq!(*stop_lines, vec![line(67_000, 15), line(65_000, 25)]);
    assert_eq!(*tp_lines, vec![line(75_000, 20), line(80_000, 10)]);
    assert_eq!(*invalidation, Some(Fixed::new(66_000, 0).unwrap()));

    let refused = |id: &str, fields: Vec<(&'static str, PayloadValue)>| {
        let temp = Temp::new();
        let mut surface = temp.surface(1);
        let mut runtime = temp.runtime(1);
        let req = order_command(
            id,
            HumanCommandKind::RiskIncreasing(RiskIncreasing::NewEntry),
            account_target(),
            0,
            &fields,
        );
        let receipt = applied(&mut surface, &mut runtime, &req, 3);
        let rejection = receipt.result.expect_err(id);
        assert_eq!(rejection.reason(), RejectReason::RuntimeRefused, "{id}");
        assert_eq!(
            count(&temp.db("runtime.sqlite"), "human_execution_handoffs"),
            0,
            "{id}"
        );
        rejection.detail().to_owned()
    };
    let with = |key: &'static str, value: PayloadValue| {
        let mut fields: Vec<_> = ticket_fields()
            .into_iter()
            .filter(|(field, _)| *field != key)
            .collect();
        fields.push((key, value));
        fields
    };
    for (id, fields, says) in [
        (
            "legs-up",
            with("leg_2_price", amount(71_000)),
            "EXEC_LEGS_NOT_DESCENDING",
        ),
        (
            "leg-at-a-stop",
            with("stop_2_price", amount(68_000)),
            "BELOW_INVALIDATION",
        ),
        (
            "stop-shares",
            with("stop_1_qty", amount(24)),
            "EXEC_LINE_QTY_MISMATCH",
        ),
        (
            "tp-shares",
            with("tp_2_qty", amount(31)),
            "EXEC_TP_QTY_OVER",
        ),
        (
            "invalidation-under",
            with("invalidation", amount(65_000)),
            "EXEC_INVALIDATION_OUT_OF_RANGE",
        ),
        (
            "invalidation-over",
            with("invalidation", amount(70_000)),
            "EXEC_INVALIDATION_OUT_OF_RANGE",
        ),
        (
            "playbook-two-stops",
            with("playbook", word("PB_PULL")),
            "EXEC_PLAYBOOK_ONE_STOP_LINE",
        ),
        ("both-stops", with("stop_line", amount(65_000)), "not both"),
        ("both-tps", with("tp_line", amount(80_000)), "not both"),
        (
            "six-legs",
            with("legs", PayloadValue::Count(6)),
            "five legs",
        ),
        (
            "line-past-count",
            with("stop_lines", PayloadValue::Count(1)),
            "past its count",
        ),
        (
            "same-price",
            with("stop_1_price", amount(67_000)),
            "its own price",
        ),
    ] {
        let detail = refused(id, fields);
        assert!(detail.contains(says), "{id}: {detail}");
    }
}

/// Owner ticket design 2026-10-19: an `ADD` buys in legs as an entry does — its later legs on the
/// `Add` handoff, strictly below the leg before it (above the lot's stop lines is the runner's to
/// judge against the lot as it is).
#[test]
fn an_add_buys_in_legs_as_an_entry_does() {
    let add = |id: &str, entries: &[(&str, PayloadValue)]| {
        let temp = Temp::new();
        let mut surface = temp.surface(1);
        let mut runtime = temp.runtime(1);
        seed_position(&temp.db("runtime.sqlite"));
        let req = order_command(
            id,
            HumanCommandKind::RiskIncreasing(RiskIncreasing::Add),
            lot_target(),
            1,
            entries,
        );
        applied(&mut surface, &mut runtime, &req, 3).result
    };
    let fields = |second: i64| {
        vec![
            ("order_type", word("LIMIT")),
            ("qty", amount(5)),
            ("limit_price", amount(110)),
            ("tif", word("DAY")),
            ("legs", PayloadValue::Count(2)),
            ("leg_2_price", amount(second)),
            ("leg_2_qty", amount(3)),
        ]
    };
    let Ok(HumanEffect::Handoff(HumanHandoff::Add { quantity, legs, .. })) =
        add("add-legs", &fields(105))
    else {
        panic!("an Add handoff with its legs");
    };
    assert_eq!(quantity, Fixed::new(5, 0).unwrap());
    assert_eq!(
        legs,
        vec![stock_runtime::human::HumanLine {
            price: Fixed::new(105, 0).unwrap(),
            qty: Fixed::new(3, 0).unwrap(),
        }]
    );
    let refused = add("add-up", &fields(110)).unwrap_err();
    assert!(
        refused.detail().contains("EXEC_LEGS_NOT_DESCENDING"),
        "{}",
        refused.detail()
    );
}

/// Owner ticket design 2026-10-19 (lead 10-19): a held lot's `LOT_LINES` is one `LotLines`
/// handoff — its stop lines highest first, its take-profit lines (none removes them), its
/// invalidation line set or cleared, each section absent left unchanged — taken at a moved
/// revision as every brake is, and it moves no account control row. No section, a line count
/// outside its range, the invalidation line both set and cleared, or a key it does not take is
/// refused, nothing handed off.
#[test]
fn lot_lines_are_one_batch_handed_to_the_runner_at_a_moved_revision() {
    use stock_runtime::human::{HumanLine, InvalidationEdit};

    let lot_lines = |id: &str, revision: u64, entries: &[(&str, PayloadValue)]| {
        let mut req = request(id, "KR", reducing(RiskReducing::LotLines), revision);
        req.command = HumanCommand::new(
            req.command.command_id().clone(),
            auth().actor().clone(),
            reducing(RiskReducing::LotLines),
            EntityRef::new(EntityKind::Position, EntityId::new("lot").unwrap()).unwrap(),
            revision,
            now(1).unix_ns,
            now(100).unix_ns,
            payload(entries),
        )
        .unwrap();
        req
    };
    let line = |price: i64, qty: i64| HumanLine {
        price: Fixed::new(price, 0).unwrap(),
        qty: Fixed::new(qty, 0).unwrap(),
    };
    let temp = Temp::new();
    let mut surface = temp.surface(1);
    let mut runtime = temp.runtime(1);
    seed_position(&temp.db("runtime.sqlite"));
    // The lot is at revision 1; the person's screen read 0.
    let set = lot_lines(
        "lines",
        0,
        &[
            ("stop_lines", PayloadValue::Count(2)),
            ("stop_1_price", amount(90)),
            ("stop_1_qty", amount(6)),
            ("stop_2_price", amount(95)),
            ("stop_2_qty", amount(4)),
            ("tp_lines", PayloadValue::Count(0)),
            ("invalidation", amount(97)),
        ],
    );
    let receipt = applied(&mut surface, &mut runtime, &set, 3);
    let Ok(HumanEffect::Handoff(HumanHandoff::LotLines {
        position,
        stop_lines,
        tp_lines,
        invalidation,
        ..
    })) = &receipt.result
    else {
        panic!("a LotLines handoff: {receipt:?}");
    };
    assert_eq!(position.position_id, "lot");
    assert_eq!(*stop_lines, Some(vec![line(95, 4), line(90, 6)]));
    assert_eq!(*tp_lines, Some(Vec::new()), "none removes them");
    assert_eq!(
        *invalidation,
        Some(InvalidationEdit::Set(Fixed::new(97, 0).unwrap()))
    );
    assert_eq!(receipt.control_after, None, "no control row moves");

    let clear = lot_lines(
        "clear",
        1,
        &[("invalidation_clear", PayloadValue::Count(1))],
    );
    let receipt = applied(&mut surface, &mut runtime, &clear, 4);
    let Ok(HumanEffect::Handoff(HumanHandoff::LotLines {
        stop_lines,
        tp_lines,
        invalidation,
        ..
    })) = &receipt.result
    else {
        panic!("a LotLines handoff: {receipt:?}");
    };
    assert_eq!(
        (stop_lines, tp_lines, invalidation),
        (&None, &None, &Some(InvalidationEdit::Clear)),
        "the sections absent are unchanged"
    );
    let runtime_db = temp.db("runtime.sqlite");
    assert_eq!(count(&runtime_db, "human_execution_handoffs"), 2);
    assert_eq!(count(&runtime_db, "human_account_control"), 0);

    // Lead decision 2 (10-19): the legs kept, alone a section.
    let keep = lot_lines(
        "keep",
        1,
        &[
            ("keep_legs", PayloadValue::Count(1)),
            ("keep_1_price", amount(95)),
            ("keep_1_qty", amount(3)),
        ],
    );
    let receipt = applied(&mut surface, &mut runtime, &keep, 4);
    let Ok(HumanEffect::Handoff(HumanHandoff::LotLines { keep_legs, .. })) = &receipt.result else {
        panic!("a LotLines handoff: {receipt:?}");
    };
    assert_eq!(*keep_legs, Some(vec![line(95, 3)]));
    for (id, entries) in [
        ("nothing", Vec::new()),
        ("no-stop-line", vec![("stop_lines", PayloadValue::Count(0))]),
        ("four-tps", vec![("tp_lines", PayloadValue::Count(4))]),
        (
            "set-and-clear",
            vec![
                ("invalidation", amount(97)),
                ("invalidation_clear", PayloadValue::Count(1)),
            ],
        ),
        (
            "stray",
            vec![("invalidation", amount(97)), ("qty", amount(1))],
        ),
    ] {
        let req = lot_lines(id, 1, &entries);
        let receipt = applied(&mut surface, &mut runtime, &req, 5);
        let rejection = receipt.result.expect_err(id);
        assert_eq!(rejection.reason(), RejectReason::RuntimeRefused, "{id}");
    }
    assert_eq!(
        count(&runtime_db, "human_execution_handoffs"),
        3,
        "the legs kept is the third; nothing more handed off"
    );
}
