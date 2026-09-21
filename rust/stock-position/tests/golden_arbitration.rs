//! Deterministic capital arbitration goldens (`plan/impl/IMP-70-VALIDATION.md`
//! §8, acceptance "shared-capital permutation test").
//!
//! The batch used by most of these tests is built by [`batch`] and is shaped so
//! that all four [`DenialReason`] axes and both concentration boundaries occur
//! in a single allocation:
//!
//! ```text
//! capital base = cash 1_000_000 + pending 200_000 + positions 800_000 = 2_000_000
//! per instrument 200_000 ppm -> 400_000
//! per sector     400_000 ppm -> 800_000
//! pending        500_000 ppm -> 1_000_000
//!
//! R1 AAA/TECH  100_000  granted   (AAA lands exactly on 400_000)
//! R2 AAA/TECH   50_000  denied    INSTRUMENT_CONCENTRATION
//! R3 CCC/TECH  400_000  granted   (TECH lands exactly on 800_000)
//! R4 DDD/TECH   10_000  denied    SECTOR_CONCENTRATION
//! R5 EEE/ENERGY 600_000 denied    INSUFFICIENT_CASH (500_000 left)
//! ```

use stock_domain::capital::{CapitalRequest, CapitalRequestBody};
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::Money;
use stock_domain::scenario::Horizon;
use stock_domain::time::OrderingKey;
use stock_position::arbitration::{
    CAPITAL_ALLOCATION_HASH_RULE_ID, CAPITAL_ARBITRATION_INPUT_RULE_ID, PPM_DENOMINATOR,
};
use stock_position::{
    AccountId, AccountSnapshot, Allocation, AllocationRecord, ArbitrationRequest,
    ConcentrationLimits, DenialReason, PositionError, PositionExposure, RequestId, SectorId,
    arbitrate,
};

const SCALE: u8 = 2;

fn money(raw: i64) -> Money {
    Money::new(raw, SCALE).expect("money")
}

fn instrument(id: &str) -> InstrumentId {
    InstrumentId::new(id).expect("instrument")
}

fn sector(id: &str) -> SectorId {
    SectorId::new(id).expect("sector")
}

fn exposure(id: &str, sector_id: &str, notional: i64) -> PositionExposure {
    PositionExposure::new(instrument(id), sector(sector_id), money(notional)).expect("exposure")
}

fn key(seq: u64, stable: &str) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: seq,
        priority_class: 1,
        source_seq: seq,
        stable_id: stable.to_string(),
    }
}

fn capital_request(requested: i64, exposure_notional: i64) -> CapitalRequest {
    CapitalRequest::new(
        "SCN-1".to_string(),
        7,
        Horizon::Days,
        money(requested),
        money(exposure_notional),
        CapitalRequestBody::risk_based(Some(money(10_000)), 3).expect("body"),
    )
    .expect("capital request")
}

fn request(
    id: &str,
    seq: u64,
    instrument_id: &str,
    sector_id: &str,
    requested: i64,
) -> ArbitrationRequest {
    ArbitrationRequest::new(
        RequestId::new(id).expect("request id"),
        key(seq, id),
        instrument(instrument_id),
        sector(sector_id),
        capital_request(requested, requested),
    )
    .expect("arbitration request")
}

fn snapshot() -> AccountSnapshot {
    AccountSnapshot::new(
        AccountId::new("KR-MAIN").expect("account"),
        42,
        money(1_000_000),
        money(200_000),
        vec![
            exposure("KRX:AAA", "TECH", 300_000),
            exposure("KRX:BBB", "BIO", 500_000),
        ],
    )
    .expect("snapshot")
}

fn limits() -> ConcentrationLimits {
    ConcentrationLimits::new(200_000, 400_000, 500_000).expect("limits")
}

fn batch() -> Vec<ArbitrationRequest> {
    vec![
        request("R1", 1, "KRX:AAA", "TECH", 100_000),
        request("R2", 2, "KRX:AAA", "TECH", 50_000),
        request("R3", 3, "KRX:CCC", "TECH", 400_000),
        request("R4", 4, "KRX:DDD", "TECH", 10_000),
        request("R5", 5, "KRX:EEE", "ENERGY", 600_000),
    ]
}

/// `(request_id, granted raw, denial code)` for readable assertions.
fn outcome(allocation: &Allocation) -> Vec<(String, i64, &'static str)> {
    allocation
        .grants()
        .iter()
        .map(|grant| {
            (
                grant.request_id().as_str().to_string(),
                grant.granted().raw(),
                grant.denial().map_or("-", DenialReason::code),
            )
        })
        .collect()
}

/// Every permutation of `items`, in a fixed recursive order.
fn permutations<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    let mut out = Vec::new();
    for index in 0..items.len() {
        let mut rest = items.to_vec();
        let head = rest.remove(index);
        for mut tail in permutations(&rest) {
            let mut one = vec![head.clone()];
            one.append(&mut tail);
            out.push(one);
        }
    }
    out
}

// ── contract identity ────────────────────────────────────────────────────────

/// The hash rule id and the ppm denominator are contract values, not tuning
/// knobs: moving either silently re-bases every stored allocation hash.
#[test]
fn the_hash_rule_and_denominator_are_pinned() {
    assert_eq!(
        CAPITAL_ALLOCATION_HASH_RULE_ID,
        "capital_allocation_hash.v1"
    );
    assert_eq!(PPM_DENOMINATOR, 1_000_000);
    assert_eq!(
        CAPITAL_ARBITRATION_INPUT_RULE_ID,
        "capital_arbitration_input.v1"
    );
}

/// IMP-70 §15 freezes the No-Trade vocabulary; all four arbitration causes map
/// onto its single capital reason rather than adding a ninth code.
#[test]
fn every_denial_reports_the_no_trade_capital_reason() {
    assert_eq!(DenialReason::ALL.len(), 4);
    for reason in DenialReason::ALL {
        assert_eq!(reason.no_trade_reason(), "CAPITAL_DENY");
    }
    assert_eq!(
        DenialReason::InstrumentConcentration.code(),
        "INSTRUMENT_CONCENTRATION"
    );
}

// ── §8 permutation test ──────────────────────────────────────────────────────

/// The acceptance test: all 120 input orders of the same five requests produce
/// the same grants **and** the same `allocation_hash`.
#[test]
fn every_permutation_of_five_requests_allocates_identically() {
    let snapshot = snapshot();
    let limits = limits();
    let orders = permutations(&batch());
    assert_eq!(orders.len(), 120);

    let expected = arbitrate(&snapshot, &batch(), &limits).expect("baseline");
    assert_eq!(
        outcome(&expected),
        vec![
            ("R1".to_string(), 100_000, "-"),
            ("R2".to_string(), 0, "INSTRUMENT_CONCENTRATION"),
            ("R3".to_string(), 400_000, "-"),
            ("R4".to_string(), 0, "SECTOR_CONCENTRATION"),
            ("R5".to_string(), 0, "INSUFFICIENT_CASH"),
        ]
    );
    assert_eq!(
        expected.total_granted(SCALE).expect("total"),
        money(500_000)
    );

    for order in orders {
        let allocation = arbitrate(&snapshot, &order, &limits).expect("permutation");
        assert_eq!(allocation.allocation_hash(), expected.allocation_hash());
        assert_eq!(allocation.grants(), expected.grants());
    }
}

/// The decided order is the `OrderingKey` order, not the caller's — the same
/// property the permutation test relies on, stated directly.
#[test]
fn grants_come_back_in_ordering_key_order() {
    let reversed: Vec<_> = batch().into_iter().rev().collect();
    let allocation = arbitrate(&snapshot(), &reversed, &limits()).expect("allocation");

    let ids: Vec<&str> = allocation
        .grants()
        .iter()
        .map(|grant| grant.request_id().as_str())
        .collect();
    assert_eq!(ids, vec!["R1", "R2", "R3", "R4", "R5"]);
}

/// `IN-0021` leaves no second ordering axis, so a shared key is a refusal of the
/// whole batch rather than a tie broken on `request_id`.
#[test]
fn two_requests_sharing_an_ordering_key_are_refused() {
    let mut requests = vec![
        request("R1", 1, "KRX:AAA", "TECH", 10_000),
        request("R2", 2, "KRX:BBB", "BIO", 10_000),
    ];
    requests[1] = ArbitrationRequest::new(
        RequestId::new("R2").expect("id"),
        key(1, "R1"),
        instrument("KRX:BBB"),
        sector("BIO"),
        capital_request(10_000, 10_000),
    )
    .expect("request");

    assert_eq!(
        arbitrate(&snapshot(), &requests, &limits()).expect_err("ambiguous"),
        PositionError::AmbiguousOrdering {
            stable_id: "R1".to_string(),
        }
    );
}

// ── the ceilings ─────────────────────────────────────────────────────────────

/// Cash is spent in decided order: the first request takes it all and the next
/// one is denied, which is the `CAPITAL_DENY` case IMP-70 §15 records.
#[test]
fn cash_is_consumed_in_decided_order() {
    let snapshot = AccountSnapshot::new(
        AccountId::new("KR-MAIN").expect("account"),
        1,
        money(100_000),
        money(0),
        vec![],
    )
    .expect("snapshot");
    let limits = ConcentrationLimits::new(PPM_DENOMINATOR, PPM_DENOMINATOR, PPM_DENOMINATOR)
        .expect("limits");
    let requests = vec![
        request("FIRST", 1, "KRX:AAA", "TECH", 100_000),
        request("SECOND", 2, "KRX:BBB", "BIO", 1),
    ];

    let allocation = arbitrate(&snapshot, &requests, &limits).expect("allocation");
    assert_eq!(
        outcome(&allocation),
        vec![
            ("FIRST".to_string(), 100_000, "-"),
            ("SECOND".to_string(), 0, "INSUFFICIENT_CASH"),
        ]
    );
}

/// The pending-exposure ceiling binds on the running total of reservations, not
/// on cash: cash is plentiful here and the request is still denied.
#[test]
fn the_pending_exposure_ceiling_denies_the_request_that_crosses_it() {
    let snapshot = AccountSnapshot::new(
        AccountId::new("KR-MAIN").expect("account"),
        1,
        money(1_000_000),
        money(100_000),
        vec![],
    )
    .expect("snapshot");
    // base 1_100_000; 200_000 ppm -> 220_000 pending ceiling.
    let limits =
        ConcentrationLimits::new(PPM_DENOMINATOR, PPM_DENOMINATOR, 200_000).expect("limits");
    let requests = vec![
        request("ON_LIMIT", 1, "KRX:AAA", "TECH", 120_000),
        request("OVER_LIMIT", 2, "KRX:BBB", "BIO", 1),
    ];

    let allocation = arbitrate(&snapshot, &requests, &limits).expect("allocation");
    assert_eq!(
        outcome(&allocation),
        vec![
            ("ON_LIMIT".to_string(), 120_000, "-"),
            ("OVER_LIMIT".to_string(), 0, "PENDING_EXPOSURE_LIMIT"),
        ]
    );
}

/// The per-instrument ceiling is inclusive at the boundary and refuses one unit
/// past it — `STRATEGY.md` §6's "포지션 notional 캡" is a cap, not a band.
#[test]
fn the_instrument_ceiling_allows_the_boundary_and_refuses_one_more() {
    let snapshot = snapshot();
    let limits = limits();

    // Base 2_000_000, 20% -> 400_000. AAA already holds 300_000.
    let on_limit = arbitrate(
        &snapshot,
        &[request("ON", 1, "KRX:AAA", "TECH", 100_000)],
        &limits,
    )
    .expect("on limit");
    assert_eq!(outcome(&on_limit), vec![("ON".to_string(), 100_000, "-")]);

    let over_limit = arbitrate(
        &snapshot,
        &[request("OVER", 1, "KRX:AAA", "TECH", 100_001)],
        &limits,
    )
    .expect("over limit");
    assert_eq!(
        outcome(&over_limit),
        vec![("OVER".to_string(), 0, "INSTRUMENT_CONCENTRATION")]
    );
}

/// Same boundary rule on the sector axis.
#[test]
fn the_sector_ceiling_allows_the_boundary_and_refuses_one_more() {
    let snapshot = snapshot();
    // Base 2_000_000, sector 40% -> 800_000. TECH already holds 300_000 (AAA).
    // A fresh instrument keeps the per-instrument axis out of the way.
    let limits =
        ConcentrationLimits::new(PPM_DENOMINATOR, 400_000, PPM_DENOMINATOR).expect("limits");

    let on_limit = arbitrate(
        &snapshot,
        &[request("ON", 1, "KRX:CCC", "TECH", 500_000)],
        &limits,
    )
    .expect("on limit");
    assert_eq!(outcome(&on_limit), vec![("ON".to_string(), 500_000, "-")]);

    let over_limit = arbitrate(
        &snapshot,
        &[request("OVER", 1, "KRX:CCC", "TECH", 500_001)],
        &limits,
    )
    .expect("over limit");
    assert_eq!(
        outcome(&over_limit),
        vec![("OVER".to_string(), 0, "SECTOR_CONCENTRATION")]
    );
}

/// A denial is all-or-nothing: no partial figure is ever written, which is the
/// module's recorded SPEC_CONFLICT resolution.
#[test]
fn a_denied_request_is_granted_nothing_rather_than_a_remainder() {
    let snapshot = AccountSnapshot::new(
        AccountId::new("KR-MAIN").expect("account"),
        1,
        money(99_999),
        money(0),
        vec![],
    )
    .expect("snapshot");
    let limits = ConcentrationLimits::new(PPM_DENOMINATOR, PPM_DENOMINATOR, PPM_DENOMINATOR)
        .expect("limits");

    // 99_999 of the 100_000 asked for is available; nothing is granted.
    let allocation = arbitrate(
        &snapshot,
        &[request("ONLY", 1, "KRX:AAA", "TECH", 100_000)],
        &limits,
    )
    .expect("allocation");
    assert_eq!(
        outcome(&allocation),
        vec![("ONLY".to_string(), 0, "INSUFFICIENT_CASH")]
    );
    assert_eq!(allocation.total_granted(SCALE).expect("total"), money(0));
}

// ── one snapshot ─────────────────────────────────────────────────────────────

/// IMP-70's 금지 "independent strategy equity 합산": the denominator is the one
/// snapshot's capital base, fixed before the first grant. Granting R1 does not
/// enlarge the base R3 is measured against — if it did, R4 would fit inside the
/// sector ceiling instead of being denied.
#[test]
fn every_request_is_measured_against_the_one_capital_base() {
    let book = snapshot();
    assert_eq!(book.capital_base().expect("base"), money(2_000_000));

    let allocation = arbitrate(&book, &batch(), &limits()).expect("allocation");
    assert_eq!(
        outcome(&allocation)[3],
        ("R4".to_string(), 0, "SECTOR_CONCENTRATION")
    );
    // The snapshot the batch borrowed is the same value afterwards.
    assert_eq!(book, snapshot());
}

/// Two rows for one instrument would be two answers to "how much do we hold",
/// so a snapshot refuses them instead of summing them into a larger base.
#[test]
fn a_snapshot_holds_one_row_per_instrument() {
    let err = AccountSnapshot::new(
        AccountId::new("KR-MAIN").expect("account"),
        1,
        money(0),
        money(0),
        vec![
            exposure("KRX:AAA", "TECH", 100),
            exposure("KRX:AAA", "BIO", 100),
        ],
    )
    .expect_err("duplicate instrument");
    assert!(matches!(err, PositionError::InvalidField { .. }), "{err:?}");
}

/// Every amount in a snapshot shares one money scale; a mixed scale is refused
/// rather than silently rescaled.
#[test]
fn a_snapshot_refuses_a_mixed_money_scale() {
    let err = AccountSnapshot::new(
        AccountId::new("KR-MAIN").expect("account"),
        1,
        money(1_000),
        Money::new(1_000, SCALE + 1).expect("money"),
        vec![],
    )
    .expect_err("mixed scale");
    assert_eq!(
        err,
        PositionError::ScaleMismatch("account_snapshot.pending_exposure")
    );
}

/// A request whose money is expressed at a different scale from the account is
/// refused; comparing raw integers across scales would be off by a factor of ten.
#[test]
fn a_request_at_a_foreign_scale_is_refused() {
    let foreign = ArbitrationRequest::new(
        RequestId::new("FOREIGN").expect("id"),
        key(1, "FOREIGN"),
        instrument("KRX:AAA"),
        sector("TECH"),
        CapitalRequest::new(
            "SCN-1".to_string(),
            1,
            Horizon::Days,
            Money::new(10_000, SCALE + 1).expect("money"),
            Money::new(10_000, SCALE + 1).expect("money"),
            CapitalRequestBody::risk_based(Some(Money::new(100, SCALE + 1).expect("money")), 1)
                .expect("body"),
        )
        .expect("capital request"),
    )
    .expect("request");

    assert_eq!(
        arbitrate(&snapshot(), &[foreign], &limits()).expect_err("scale"),
        PositionError::ScaleMismatch("arbitrate.request.money_scale")
    );
}

/// A batch is a set: the same `request_id` twice is a caller bug, not a double
/// allocation.
#[test]
fn a_duplicate_request_id_refuses_the_batch() {
    let requests = vec![
        request("SAME", 1, "KRX:AAA", "TECH", 1_000),
        request("SAME", 2, "KRX:BBB", "BIO", 1_000),
    ];
    let err = arbitrate(&snapshot(), &requests, &limits()).expect_err("duplicate id");
    assert!(matches!(err, PositionError::InvalidField { .. }), "{err:?}");
}

/// A blank `stable_id` removes `IN-0021`'s final determinism guarantee, so it
/// never reaches a batch.
#[test]
fn a_blank_stable_id_is_refused_at_construction() {
    let err = ArbitrationRequest::new(
        RequestId::new("R1").expect("id"),
        key(1, "   "),
        instrument("KRX:AAA"),
        sector("TECH"),
        capital_request(1_000, 1_000),
    )
    .expect_err("blank stable id");
    assert!(matches!(err, PositionError::InvalidField { .. }), "{err:?}");
}

// ── the hash ─────────────────────────────────────────────────────────────────

/// An empty batch is a valid, atomic, deterministic allocation — not an error
/// and not an absent hash.
#[test]
fn an_empty_batch_allocates_nothing_with_a_stable_hash() {
    let first = arbitrate(&snapshot(), &[], &limits()).expect("empty");
    let second = arbitrate(&snapshot(), &[], &limits()).expect("empty again");

    assert!(first.grants().is_empty());
    assert_eq!(first.total_granted(SCALE).expect("total"), money(0));
    assert_eq!(first.allocation_hash(), second.allocation_hash());
    assert_eq!(first.allocation_hash().len(), 64);
}

/// The snapshot revision is part of the allocation's identity: the same
/// decisions taken against a different account picture hash differently.
#[test]
fn a_different_snapshot_revision_changes_the_hash() {
    let other = AccountSnapshot::new(
        AccountId::new("KR-MAIN").expect("account"),
        43,
        money(1_000_000),
        money(200_000),
        vec![
            exposure("KRX:AAA", "TECH", 300_000),
            exposure("KRX:BBB", "BIO", 500_000),
        ],
    )
    .expect("snapshot");

    let baseline = arbitrate(&snapshot(), &batch(), &limits()).expect("baseline");
    let moved = arbitrate(&other, &batch(), &limits()).expect("moved");

    assert_eq!(outcome(&baseline), outcome(&moved));
    assert_ne!(baseline.allocation_hash(), moved.allocation_hash());
    assert_eq!(moved.snapshot_revision(), 43);
}

/// The limits are inputs to the decision, so they are inputs to its hash too.
#[test]
fn different_limits_change_the_hash() {
    let baseline = arbitrate(&snapshot(), &[], &limits()).expect("baseline");
    let other = arbitrate(
        &snapshot(),
        &[],
        &ConcentrationLimits::new(200_001, 400_000, 500_000).expect("limits"),
    )
    .expect("other");

    assert_ne!(baseline.allocation_hash(), other.allocation_hash());
}

/// A limit above the whole capital base is not a limit; feeding basis points
/// into a ppm field is caught here rather than becoming a silent no-op.
#[test]
fn a_limit_above_one_hundred_percent_is_refused() {
    let err = ConcentrationLimits::new(PPM_DENOMINATOR + 1, 1, 1).expect_err("over 100%");
    assert!(matches!(err, PositionError::InvalidField { .. }), "{err:?}");
}

// ── wire ─────────────────────────────────────────────────────────────────────

/// A record and the inputs round-trip through serde; only verification restores
/// an authoritative allocation, equal to the original on repeated verification.
#[test]
fn the_inputs_and_the_allocation_round_trip_through_serde() {
    let snapshot = snapshot();
    let allocation = arbitrate(&snapshot, &batch(), &limits()).expect("allocation");

    let snapshot_json = serde_json::to_string(&snapshot).expect("snapshot json");
    let restored_snapshot: AccountSnapshot =
        serde_json::from_str(&snapshot_json).expect("snapshot back");
    assert_eq!(restored_snapshot, snapshot);

    let request_json = serde_json::to_string(&batch()[0]).expect("request json");
    let restored_request: ArbitrationRequest =
        serde_json::from_str(&request_json).expect("request back");
    assert_eq!(restored_request, batch()[0]);

    let limits_json = serde_json::to_string(&limits()).expect("limits json");
    let restored_limits: ConcentrationLimits =
        serde_json::from_str(&limits_json).expect("limits back");
    assert_eq!(restored_limits, limits());

    let allocation_json = serde_json::to_string(&allocation.record()).expect("record json");
    assert_eq!(
        allocation_json,
        serde_json::to_string(&allocation).expect("allocation json")
    );
    let record: AllocationRecord = serde_json::from_str(&allocation_json).expect("record back");
    record.validate().expect("shape only");
    assert_eq!(record, allocation.record());
    for _ in 0..2 {
        let restored = Allocation::verify(
            record.clone(),
            &restored_snapshot,
            &batch(),
            &restored_limits,
        )
        .expect("verified allocation");
        assert_eq!(restored, allocation);
    }
}

/// A stored record that grants a denied request fails the shape-only check.
#[test]
fn a_wire_allocation_that_grants_a_denied_request_is_refused() {
    let document = r#"{
        "account_id": "KR-MAIN",
        "snapshot_revision": 1,
        "grants": [
            {"request_id": "R1", "granted": {"raw": 10, "scale": 2},
             "denial": "INSUFFICIENT_CASH"}
        ],
        "allocation_hash": "0000000000000000000000000000000000000000000000000000000000000000",
        "input_digest": "0000000000000000000000000000000000000000000000000000000000000000"
    }"#;
    let record: AllocationRecord = serde_json::from_str(document).expect("record");
    let err = record.validate().expect_err("granted denial");
    assert!(err.to_string().contains("granted nothing"), "{err}");
}

/// A malformed digest cannot masquerade as an allocation hash.
#[test]
fn a_wire_allocation_with_a_malformed_hash_is_refused() {
    for hash in ["", "NOTHEX", &"F".repeat(64)] {
        let document = format!(
            r#"{{"account_id":"KR-MAIN","snapshot_revision":1,"grants":[],
                 "allocation_hash":"{hash}","input_digest":"{}"}}"#,
            "a".repeat(64)
        );
        let record: AllocationRecord = serde_json::from_str(&document).expect("record");
        let err = record.validate().expect_err("bad hash");
        assert!(err.to_string().contains("sha256 hex digest"), "{err}");
    }
}

/// The same `request_id` twice in a stored allocation is two answers for one
/// request.
#[test]
fn a_wire_allocation_with_a_repeated_request_is_refused() {
    let document = format!(
        r#"{{"account_id":"KR-MAIN","snapshot_revision":1,
             "grants":[
               {{"request_id":"R1","granted":{{"raw":0,"scale":2}},"denial":null}},
               {{"request_id":"R1","granted":{{"raw":0,"scale":2}},"denial":null}}
             ],
             "allocation_hash":"{}","input_digest":"{}"}}"#,
        "a".repeat(64),
        "a".repeat(64)
    );
    let record: AllocationRecord = serde_json::from_str(&document).expect("record");
    let err = record.validate().expect_err("repeated request");
    assert!(err.to_string().contains("once per allocation"), "{err}");
}

/// Every wire shape rejects unknown fields; a field nobody reads is a silent
/// contract drift.
#[test]
fn the_wire_shapes_reject_unknown_fields() {
    let snapshot_json = r#"{"account_id":"KR-MAIN","snapshot_revision":1,
        "cash_available":{"raw":0,"scale":2},"pending_exposure":{"raw":0,"scale":2},
        "positions":[],"strategy_equity":{"raw":1,"scale":2}}"#;
    assert!(serde_json::from_str::<AccountSnapshot>(snapshot_json).is_err());

    let limits_json = r#"{"per_instrument_ppm":1,"per_sector_ppm":1,
        "pending_exposure_ppm":1,"per_cluster_ppm":1}"#;
    assert!(serde_json::from_str::<ConcentrationLimits>(limits_json).is_err());

    let grant_json = format!(
        r#"{{"account_id":"KR-MAIN","snapshot_revision":1,
             "grants":[{{"request_id":"R1","granted":{{"raw":0,"scale":2}},
                        "denial":null,"partial":true}}],
             "allocation_hash":"{}","input_digest":"{}"}}"#,
        "a".repeat(64),
        "a".repeat(64)
    );
    assert!(serde_json::from_str::<AllocationRecord>(&grant_json).is_err());
    let mut record = serde_json::to_value(
        arbitrate(&snapshot(), &batch(), &limits())
            .expect("allocation")
            .record(),
    )
    .expect("record json");
    record["verified"] = serde_json::json!(true);
    let err = serde_json::from_value::<AllocationRecord>(record).expect_err("unknown field");
    assert!(err.to_string().contains("unknown field"), "{err}");
}

// ── atomicity ────────────────────────────────────────────────────────────────

/// A refusal is total: no partial allocation escapes and the borrowed snapshot
/// is byte-identical to the one that went in, so the caller's ledger has nothing
/// to roll back.
#[test]
fn a_refused_batch_yields_no_allocation_and_leaves_the_snapshot_alone() {
    let book = snapshot();
    let before = serde_json::to_string(&book).expect("before");

    let mut requests = batch();
    requests.push(
        ArbitrationRequest::new(
            RequestId::new("CLASH").expect("id"),
            key(1, "R1"),
            instrument("KRX:FFF"),
            sector("TECH"),
            capital_request(1_000, 1_000),
        )
        .expect("request"),
    );

    let result = arbitrate(&book, &requests, &limits());
    assert!(result.is_err(), "{result:?}");
    assert_eq!(serde_json::to_string(&book).expect("after"), before);
}

// ── verified restore (GPT-AUTO-CHECK-0025 P0) ─────────────────────────────────

fn baseline_record() -> AllocationRecord {
    arbitrate(&snapshot(), &batch(), &limits())
        .expect("allocation")
        .record()
}

fn assert_forged(result: Result<Allocation, PositionError>, axis: &'static str) {
    assert_eq!(
        result.expect_err("forged document"),
        PositionError::AllocationForged { axis }
    );
}

#[test]
fn gpt_probe_forged_grant_and_zero_hash_are_refused() {
    let document = serde_json::json!({
        "account_id": "KR-MAIN",
        "snapshot_revision": 42,
        "grants": [{"request_id": "R1", "granted": {"raw": 12345, "scale": 2}, "denial": null}],
        "allocation_hash": "0".repeat(64),
        "input_digest": baseline_record().input_digest,
    });
    let record: AllocationRecord = serde_json::from_value(document).expect("untrusted record");
    record
        .validate()
        .expect("a plausible shape is not authority");
    assert_forged(
        Allocation::verify(record, &snapshot(), &batch(), &limits()),
        "allocation_hash",
    );
}

#[test]
fn altered_grants_are_refused_on_the_grants_axis() {
    let original = baseline_record();
    for (path, value) in [
        ("/grants/0/granted/raw", serde_json::json!(12345)),
        ("/grants/0/granted/scale", serde_json::json!(3)),
        ("/grants/0/request_id", serde_json::json!("FORGED")),
        ("/grants/1/denial", serde_json::json!("INSUFFICIENT_CASH")),
        ("/grants/1/denial", serde_json::Value::Null),
    ] {
        let mut document = serde_json::to_value(&original).expect("document");
        *document.pointer_mut(path).expect("existing field") = value;
        let record: AllocationRecord = serde_json::from_value(document).expect("record");
        assert_forged(
            Allocation::verify(record, &snapshot(), &batch(), &limits()),
            "grants",
        );
    }
    let mut reordered = original.clone();
    reordered.grants.swap(0, 1);
    let mut removed = original.clone();
    removed.grants.pop();
    let mut added = original.clone();
    added.grants.push(original.grants[0].clone());
    for record in [reordered, removed, added] {
        assert_forged(
            Allocation::verify(record, &snapshot(), &batch(), &limits()),
            "grants",
        );
    }
}

#[test]
fn an_altered_hash_is_refused_on_the_allocation_hash_axis() {
    for hash in ["0".repeat(64), "f".repeat(64), "NOTHEX".to_string()] {
        let mut record = baseline_record();
        record.allocation_hash = hash;
        assert_forged(
            Allocation::verify(record, &snapshot(), &batch(), &limits()),
            "allocation_hash",
        );
    }
}

#[test]
fn an_altered_input_digest_is_refused_on_the_input_digest_axis() {
    for digest in ["0".repeat(64), "f".repeat(64), "NOTHEX".to_string()] {
        let mut record = baseline_record();
        record.input_digest = digest;
        assert_forged(
            Allocation::verify(record, &snapshot(), &batch(), &limits()),
            "input_digest",
        );
    }
}

#[test]
fn every_snapshot_field_is_bound_to_the_input_digest() {
    let original = snapshot();
    for (path, value) in [
        ("/snapshot_revision", serde_json::json!(43)),
        ("/account_id", serde_json::json!("KR-OTHER")),
        ("/cash_available/raw", serde_json::json!(1_000_001)),
        ("/pending_exposure/raw", serde_json::json!(200_001)),
        ("/positions/0/instrument", serde_json::json!("KRX:ZZZ")),
        ("/positions/0/sector", serde_json::json!("ENERGY")),
        ("/positions/0/notional/raw", serde_json::json!(300_001)),
        ("/positions", serde_json::json!([])),
    ] {
        let mut document = serde_json::to_value(&original).expect("snapshot json");
        *document.pointer_mut(path).expect("existing field") = value;
        let changed: AccountSnapshot = serde_json::from_value(document).expect("valid snapshot");
        assert_forged(
            Allocation::verify(baseline_record(), &changed, &batch(), &limits()),
            "input_digest",
        );
    }
    let scaled = AccountSnapshot::new(
        original.account_id().clone(),
        original.snapshot_revision(),
        Money::new(original.cash_available().raw(), SCALE + 1).expect("cash"),
        Money::new(original.pending_exposure().raw(), SCALE + 1).expect("pending"),
        original
            .positions()
            .iter()
            .map(|row| {
                PositionExposure::new(
                    row.instrument().clone(),
                    row.sector().clone(),
                    Money::new(row.notional().raw(), SCALE + 1).expect("notional"),
                )
                .expect("exposure")
            })
            .collect(),
    )
    .expect("scaled snapshot");
    let record = arbitrate(&original, &[], &limits())
        .expect("empty allocation")
        .record();
    assert_forged(
        Allocation::verify(record, &scaled, &[], &limits()),
        "input_digest",
    );
}

#[test]
fn different_limits_are_refused_on_the_input_digest_axis() {
    for changed in [
        ConcentrationLimits::new(200_001, 400_000, 500_000),
        ConcentrationLimits::new(200_000, 400_001, 500_000),
        ConcentrationLimits::new(200_000, 400_000, 500_001),
    ] {
        let changed = changed.expect("limits");
        assert_forged(
            Allocation::verify(baseline_record(), &snapshot(), &batch(), &changed),
            "input_digest",
        );
    }
}

#[test]
fn every_request_field_is_bound_to_the_input_digest() {
    let original = batch();
    for (path, value) in [
        ("/request_id", serde_json::json!("OTHER")),
        ("/ordering_key/engine_delivery_seq", serde_json::json!(9)),
        ("/ordering_key/priority_class", serde_json::json!(2)),
        ("/ordering_key/source_seq", serde_json::json!(9)),
        ("/ordering_key/stable_id", serde_json::json!("OTHER")),
        ("/instrument", serde_json::json!("KRX:ZZZ")),
        ("/sector", serde_json::json!("ENERGY")),
        ("/request/scenario_id", serde_json::json!("SCN-OTHER")),
        ("/request/scenario_revision", serde_json::json!(8)),
        ("/request/horizon", serde_json::json!("WEEKS")),
        ("/request/requested_capital/raw", serde_json::json!(100_001)),
        ("/request/exposure_notional/raw", serde_json::json!(100_001)),
    ] {
        let mut document = serde_json::to_value(&original[0]).expect("request json");
        *document.pointer_mut(path).expect("existing field") = value;
        let mut changed = original.clone();
        changed[0] = serde_json::from_value(document).expect("valid request");
        assert_forged(
            Allocation::verify(baseline_record(), &snapshot(), &changed, &limits()),
            "input_digest",
        );
    }
}

/// Even body changes that do not change grants must invalidate the input pin.
#[test]
fn every_sizing_body_field_is_bound_to_the_input_digest() {
    let bodies = [
        serde_json::json!({"kind": "RISK_BASED", "loss_at_invalidation": {"raw": 10000, "scale": 2}, "planned_tranches": 3}),
        serde_json::json!({"kind": "TARGET_WEIGHT", "target_weight_bps": 2000, "accumulation_plan": "PLAN-1", "remaining_bps": 1000, "pending_qty": {"raw": 5, "scale": 0}}),
        serde_json::json!({"kind": "FIXED_NOTIONAL", "notional": {"raw": 10000, "scale": 2}}),
    ];
    for (body_index, path, value) in [
        (0, "/loss_at_invalidation/raw", serde_json::json!(10001)),
        (0, "/loss_at_invalidation/scale", serde_json::json!(3)),
        (0, "/planned_tranches", serde_json::json!(4)),
        (1, "/target_weight_bps", serde_json::json!(2001)),
        (1, "/accumulation_plan", serde_json::json!("PLAN-2=\n한글")),
        (1, "/remaining_bps", serde_json::json!(999)),
        (1, "/pending_qty/raw", serde_json::json!(6)),
        (1, "/pending_qty/scale", serde_json::json!(1)),
        (2, "/notional/raw", serde_json::json!(10001)),
        (2, "/notional/scale", serde_json::json!(3)),
        (0, "", bodies[1].clone()),
        (0, "", bodies[2].clone()),
    ] {
        let mut document = serde_json::to_value(&batch()[0]).expect("request json");
        document["request"]["body"] = bodies[body_index].clone();
        let original: ArbitrationRequest =
            serde_json::from_value(document.clone()).expect("request");
        *document["request"]["body"]
            .pointer_mut(path)
            .expect("body field") = value;
        let changed: ArbitrationRequest =
            serde_json::from_value(document).expect("changed request");
        let allocation = arbitrate(&snapshot(), &[original], &limits()).expect("original");
        let changed_allocation =
            arbitrate(&snapshot(), std::slice::from_ref(&changed), &limits()).expect("changed");
        assert_eq!(allocation.grants(), changed_allocation.grants());
        assert_ne!(
            allocation.allocation_hash(),
            changed_allocation.allocation_hash()
        );
        assert_forged(
            Allocation::verify(allocation.record(), &snapshot(), &[changed], &limits()),
            "input_digest",
        );
    }
}

#[test]
fn a_removed_request_is_refused_on_the_input_digest_axis() {
    // Removing a denied request still changes the complete input set.
    let mut requests = batch();
    requests.pop();
    assert_forged(
        Allocation::verify(baseline_record(), &snapshot(), &requests, &limits()),
        "input_digest",
    );
}

#[test]
fn an_added_request_is_refused_on_the_input_digest_axis() {
    let mut requests = batch();
    requests.push(request("R6", 6, "KRX:FFF", "BIO", 1));
    assert_forged(
        Allocation::verify(baseline_record(), &snapshot(), &requests, &limits()),
        "input_digest",
    );
}

#[test]
fn every_request_permutation_verifies_the_same_record() {
    let expected = arbitrate(&snapshot(), &batch(), &limits()).expect("allocation");
    for requests in permutations(&batch()) {
        let actual = Allocation::verify(expected.record(), &snapshot(), &requests, &limits())
            .expect("permutation verifies");
        assert_eq!(actual, expected);
    }
}

#[test]
fn snapshot_position_permutation_verifies_the_same_record() {
    let original = snapshot();
    let reversed = AccountSnapshot::new(
        original.account_id().clone(),
        original.snapshot_revision(),
        original.cash_available(),
        original.pending_exposure(),
        original.positions().iter().rev().cloned().collect(),
    )
    .expect("reversed snapshot");
    let expected = arbitrate(&original, &batch(), &limits()).expect("allocation");
    assert_eq!(
        Allocation::verify(expected.record(), &reversed, &batch(), &limits()).expect("verify"),
        expected
    );
}

#[test]
fn forged_record_account_and_revision_are_refused() {
    let mut account = baseline_record();
    account.account_id = AccountId::new("OTHER").expect("account");
    let mut revision = baseline_record();
    revision.snapshot_revision += 1;
    for record in [account, revision] {
        record.validate().expect("plausible shape");
        assert_forged(
            Allocation::verify(record, &snapshot(), &batch(), &limits()),
            "input_digest",
        );
    }
}

#[test]
fn a_wire_record_requires_a_well_formed_input_digest() {
    let mut document = serde_json::to_value(baseline_record()).expect("document");
    document
        .as_object_mut()
        .expect("object")
        .remove("input_digest");
    let err = serde_json::from_value::<AllocationRecord>(document).expect_err("missing digest");
    assert!(
        err.to_string().contains("missing field `input_digest`"),
        "{err}"
    );
    for digest in ["", "NOTHEX", &"F".repeat(64)] {
        let mut record = baseline_record();
        record.input_digest = digest.to_string();
        assert_eq!(
            record.validate().expect_err("malformed digest"),
            PositionError::invalid_field(
                "allocation.input_digest",
                "must be a lower-case sha256 hex digest"
            )
        );
    }
}

#[test]
fn an_allocation_hash_cannot_be_transplanted_between_inputs() {
    let original = baseline_record();
    let changed_limits = ConcentrationLimits::new(200_001, 400_000, 500_000).expect("limits");
    let changed = arbitrate(&snapshot(), &batch(), &changed_limits)
        .expect("allocation")
        .record();
    assert_eq!(original.grants, changed.grants);
    assert_ne!(original.input_digest, changed.input_digest);
    let mut transplanted = changed.clone();
    transplanted.allocation_hash = original.allocation_hash;
    assert_forged(
        Allocation::verify(transplanted, &snapshot(), &batch(), &changed_limits),
        "allocation_hash",
    );
}

#[test]
fn a_forged_record_yields_no_allocation_and_leaves_inputs_alone() {
    let book = snapshot();
    let requests = batch();
    let limits = limits();
    let expected = arbitrate(&book, &requests, &limits).expect("allocation");
    let before = serde_json::to_string(&(&book, &requests, limits, &expected)).expect("before");
    let mut digest = expected.record();
    digest.input_digest = "0".repeat(64);
    let mut hash = expected.record();
    hash.allocation_hash = "0".repeat(64);
    let mut grants = expected.record();
    grants.grants.pop();
    for (record, axis) in [
        (digest, "input_digest"),
        (hash, "allocation_hash"),
        (grants, "grants"),
    ] {
        assert_forged(Allocation::verify(record, &book, &requests, &limits), axis);
        assert_eq!(
            serde_json::to_string(&(&book, &requests, limits, &expected)).expect("after"),
            before
        );
        assert_eq!(
            Allocation::verify(expected.record(), &book, &requests, &limits).expect("valid replay"),
            expected
        );
    }
}

#[test]
fn verification_preserves_arbitration_input_errors() {
    let first = batch()[0].clone();
    let clash = ArbitrationRequest::new(
        RequestId::new("CLASH").expect("id"),
        first.ordering_key().clone(),
        instrument("KRX:FFF"),
        sector("TECH"),
        capital_request(1, 1),
    )
    .expect("request");
    for requests in [vec![first.clone(), first.clone()], vec![first, clash]] {
        let expected = arbitrate(&snapshot(), &requests, &limits()).expect_err("invalid batch");
        assert_eq!(
            Allocation::verify(baseline_record(), &snapshot(), &requests, &limits())
                .expect_err("invalid replay"),
            expected
        );
    }
}

#[test]
fn an_empty_record_round_trip_is_verified() {
    let expected = arbitrate(&snapshot(), &[], &limits()).expect("empty batch");
    let document = serde_json::to_string(&expected.record()).expect("record json");
    let record: AllocationRecord = serde_json::from_str(&document).expect("record");
    record.validate().expect("shape");
    assert_eq!(
        Allocation::verify(record, &snapshot(), &[], &limits()).expect("verified"),
        expected
    );
}
