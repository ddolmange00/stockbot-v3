//! Golden: `investor_flows.v1` bound to the lake — a KR session's trading by
//! investor type for one instrument, keyed by the ticker like the bars
//! (`stock_domain::canonical::INVESTOR_FLOWS_DATASET`, `plan/DAT.md` DAT-29).
//!
//! The rows round-trip through Parquet under `market=KR/period=<session month>`;
//! a restatement is the next revision proven against the committed generation;
//! amounts are KRW, whole multiples of the source's stated unit, the source's
//! net amount within one unit of bought − sold; a US row, a row filed under
//! another year, an id its own fields do not make and an orphan restatement
//! never become a generation.

mod common;

use arrow::array::RecordBatch;
use common::TempRoot;
use stock_domain::canonical::{
    FlowGroup, INVESTOR_FLOW_GROUPS, InvestorFlowRow, investor_flow_id, investor_flows_batch,
    visit_investor_flow_rows,
};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::error::LakeError;
use stock_lake::reader::{Verify, read_partition};
use stock_lake::schema;

const REVISIONS: [String; 0] = [];
/// 2026-09-14 as days since the epoch.
const SESSION: i32 = 20_710;
/// 2026-09-14 15:30 KST, the session's completion.
const CLOSED: i64 = 1_789_367_400_000_000_000;
/// 2026-09-14 18:40 KST, when the response was received (after settlement).
const RECEIVED: i64 = CLOSED + 190 * 60 * 1_000_000_000;
const PARTITION: &str = "market=KR/period=2026-09";
const MILLION: i64 = 1_000_000;

fn commit(
    root: &std::path::Path,
    partition: &str,
    batch: &RecordBatch,
    expected_prev: u64,
) -> Result<u64, LakeError> {
    let batches = [batch.clone()];
    commit_partition(&CommitRequest {
        root,
        dataset: "investor_flows",
        partition,
        batches: &batches,
        schema_version: schema::INVESTOR_FLOWS_V1,
        key_columns: &["flow_id"],
        expected_prev,
        writer_id: "ingest-investor-flows",
        source_revisions: &REVISIONS,
        heartbeat_rows: None,
    })
    .map(|manifest| manifest.generation())
}

fn group(name: &str) -> usize {
    INVESTOR_FLOW_GROUPS
        .iter()
        .position(|g| *g == name)
        .expect("a group")
}

/// Foreign: bought 10,000 / sold 6,000 shares, 52 / 31 million KRW, net 21 million;
/// institution: the source's rounding puts its net one million off bought − sold.
fn groups() -> [FlowGroup; 15] {
    let mut g = [FlowGroup::default(); 15];
    g[group("foreign")] = FlowGroup {
        buy_qty: Some(10_000),
        sell_qty: Some(6_000),
        buy_value: Some(52 * MILLION),
        sell_value: Some(31 * MILLION),
        net_value: Some(21 * MILLION),
    };
    g[group("institution")] = FlowGroup {
        buy_qty: Some(1_000),
        sell_qty: Some(400),
        buy_value: Some(5 * MILLION),
        sell_value: Some(3 * MILLION),
        net_value: Some(3 * MILLION),
    };
    g
}

fn flow<'a>(id: &'a str, revision: u32, supersedes: Option<&'a str>) -> InvestorFlowRow<'a> {
    InvestorFlowRow {
        flow_id: id,
        market: "KR",
        instrument_id: "005930",
        id_scheme: "TICKER",
        permanent_id: None,
        session_date: SESSION,
        source_id: "kis",
        source_request: "FHPTJ04160001",
        source_value_unit: "KRW_MILLION",
        acquisition: "DAILY",
        source_revision: "kis:FHPTJ04160001:005930:20260914:ab12",
        groups: groups(),
        occurred_at_ns: CLOSED,
        available_at_ns: RECEIVED,
        ingested_at_ns: RECEIVED + 1_000_000_000,
        quality: "HEALTHY",
        revision,
        supersedes,
    }
}

fn id(revision: u32) -> String {
    investor_flow_id("kis", "KR", "005930", "2026-09-14", revision)
}

#[test]
fn flows_round_trip_under_their_session_month() {
    let root = TempRoot::new("investor-flows-round-trip");
    let first = id(0);
    assert_eq!(first, "kis:KR:005930:2026-09-14:0");
    let batch = investor_flows_batch(&[flow(&first, 0, None)]).expect("a valid row");
    assert_eq!(batch.num_columns(), 11 + 15 * 5 + 6);
    assert_eq!(
        commit(root.path(), PARTITION, &batch, 0).expect("commit"),
        1
    );
    let outcome =
        read_partition(root.path(), "investor_flows", PARTITION, Verify::Sha256).expect("read");
    assert_eq!(outcome.batches[0], batch);
    let mut seen = Vec::new();
    visit_investor_flow_rows(&outcome.batches[0], |row| {
        let foreign = row.groups[group("foreign")];
        seen.push((
            row.instrument_id.to_owned(),
            foreign.net_qty(),
            foreign.net_value,
            row.groups[group("pension")],
        ));
        Ok(())
    })
    .expect("the reader's rows validate");
    assert_eq!(
        seen,
        [(
            "005930".to_owned(),
            Some(4_000),
            Some(21 * MILLION),
            FlowGroup::default()
        )],
        "net shares derive from bought − sold; a blank group stays blank, never 0"
    );

    // A later collection that states another value is the next revision,
    // proven against the committed generation.
    let second = id(1);
    let mut restated = flow(&second, 1, Some(&first));
    restated.groups[group("foreign")].sell_qty = Some(6_100);
    let both = investor_flows_batch(&[flow(&first, 0, None), restated]).expect("lineage");
    assert_eq!(commit(root.path(), PARTITION, &both, 1).expect("commit"), 2);
}

#[test]
fn a_row_that_is_not_this_datasets_is_refused() {
    let first = id(0);
    let refused = |row: InvestorFlowRow<'_>, field: &str| match investor_flows_batch(&[row]) {
        Err(error) => assert!(error.to_string().contains(field), "{field}: {error}"),
        Ok(_) => panic!("{field} must be refused"),
    };
    let us = investor_flow_id("kis", "US", "NVDA", "2026-09-14", 0);
    refused(
        InvestorFlowRow {
            market: "US",
            instrument_id: "NVDA",
            ..flow(&us, 0, None)
        },
        "market",
    );
    refused(
        InvestorFlowRow {
            id_scheme: "PERMANENT",
            ..flow(&first, 0, None)
        },
        "id_scheme",
    );
    refused(flow("005930-0914", 0, None), "flow_id");
    // Amounts are KRW, whole units of what the source stated.
    let mut odd = flow(&first, 0, None);
    odd.groups[group("foreign")].buy_value = Some(52 * MILLION + 1);
    refused(odd, "foreign_buy_value");
    // The source's net amount is within one unit of bought − sold.
    let mut off = flow(&first, 0, None);
    off.groups[group("foreign")].net_value = Some(23 * MILLION);
    refused(off, "foreign_net_value");
    let mut negative = flow(&first, 0, None);
    negative.groups[group("foreign")].sell_qty = Some(-1);
    refused(negative, "foreign_sell_qty");
    refused(
        InvestorFlowRow {
            source_value_unit: "KRW_THOUSAND",
            ..flow(&first, 0, None)
        },
        "source_value_unit",
    );
    refused(
        InvestorFlowRow {
            acquisition: "SCRAPED",
            ..flow(&first, 0, None)
        },
        "acquisition",
    );
    refused(
        InvestorFlowRow {
            occurred_at_ns: CLOSED + 86_400_000_000_000,
            ..flow(&first, 0, None)
        },
        "occurred_at_ns",
    );
    refused(
        InvestorFlowRow {
            available_at_ns: CLOSED - 1,
            ..flow(&first, 0, None)
        },
        "available_at_ns",
    );
    // A KRW-stated row is exact: one KRW off is still within one unit.
    let mut krw = InvestorFlowRow {
        source_value_unit: "KRW",
        ..flow(&first, 0, None)
    };
    krw.groups[group("institution")].net_value = Some(2 * MILLION + 1);
    investor_flows_batch(&[krw]).expect("one KRW of rounding is one unit");
}

#[test]
fn a_backfilled_row_is_a_row_like_any_other() {
    let first = id(0);
    let backfill = InvestorFlowRow {
        acquisition: "BACKFILL",
        // Fetched years later — still after the session, never before it.
        available_at_ns: RECEIVED + 3 * 365 * 86_400_000_000_000,
        ingested_at_ns: RECEIVED + 3 * 365 * 86_400_000_000_000,
        ..flow(&first, 0, None)
    };
    investor_flows_batch(&[backfill]).expect("a backfilled row validates");
}

#[test]
fn a_misplaced_row_and_an_orphan_restatement_never_commit() {
    let root = TempRoot::new("investor-flows-misplaced");
    let first = id(0);
    let batch = investor_flows_batch(&[flow(&first, 0, None)]).expect("valid");
    assert!(commit(root.path(), "market=KR/period=2026-08", &batch, 0).is_err());
    // The year grain of the other canonical sources is not this dataset's.
    assert!(commit(root.path(), "market=KR/period=2026", &batch, 0).is_err());
    assert!(commit(root.path(), "market=US/period=2026-09", &batch, 0).is_err());
    // A restatement of a row no generation holds.
    let second = id(1);
    let orphan = investor_flows_batch(&[flow(&second, 1, Some(&first))]).expect("in itself valid");
    assert!(commit(root.path(), PARTITION, &orphan, 0).is_err());
}
