//! The port against the Python producer: `fixtures/python_parity.json` holds
//! the answers of the Python functions the Toss poller and its consumer call
//! (`make_python_parity.py` regenerates it), for the inputs fed here.

use std::path::Path;

use serde_json::{Value, json};
use stock_broker_view::ledger::{
    self, UsdKrw, capital_flow_row, capital_snapshot, detect_capital_flow, parse_toss_order,
};
use stock_broker_view::py::py_float_repr;
use stock_broker_view::pydec::PyDec;
use stock_broker_view::snapshot::{
    Cash, Receipt, Snapshot, check_stored, diff, parse_accounts, parse_holdings,
    pseudonymous_account_id,
};

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/python_parity.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn decimals_are_pythons() {
    let f = fixture();
    for (text, python) in f["decimals"]["str"].as_object().unwrap() {
        assert_eq!(
            PyDec::parse(text).unwrap().to_string(),
            python.as_str().unwrap(),
            "{text}"
        );
    }
    for op in f["decimals"]["ops"].as_array().unwrap() {
        let [name, a, b, python] = [0, 1, 2, 3].map(|i| op[i].as_str().unwrap());
        let (x, y) = (PyDec::parse(a).unwrap(), PyDec::parse(b).unwrap());
        let got = match name {
            "add" => x.add(&y),
            "sub" => x.sub(&y),
            _ => x.mul(&y),
        };
        assert_eq!(got.to_string(), python, "{name} {a} {b}");
    }
}

/// Snapshot, receipt and daily sample of two syncs, from the raw responses.
#[test]
fn snapshots_receipts_and_samples_are_pythons() {
    let f = fixture();
    let salt = f["salt"].as_str().unwrap().as_bytes().to_vec();
    let accounts = parse_accounts(&f["accounts"]).unwrap();
    let account = accounts.iter().find(|a| a.account_seq == 1).unwrap();
    let account_id = pseudonymous_account_id(&account.account_no, &salt).unwrap();
    let mut previous: Option<Value> = None;
    for sync in f["syncs"].as_array().unwrap() {
        let observed_at = sync["observed_at"].as_str().unwrap();
        let holdings = parse_holdings(&sync["holdings"], &account_id).unwrap();
        let cash = Cash {
            krw: PyDec::parse(sync["buying_power"]["KRW"].as_str().unwrap()).unwrap(),
            usd: PyDec::parse(sync["buying_power"]["USD"].as_str().unwrap()),
        };
        let snapshot = Snapshot::build(&account_id, observed_at, holdings, Some(cash));
        let doc = snapshot.to_value();
        assert_eq!(doc, sync["expected_snapshot"], "snapshot at {observed_at}");
        let events = diff(previous.as_ref(), &snapshot).unwrap();
        let previous_id = previous
            .as_ref()
            .and_then(|p| p["snapshot_id"].as_str())
            .map(str::to_string);
        let receipt = Receipt {
            sync_id: Receipt::sync_id(
                &account_id,
                observed_at,
                previous_id.as_deref(),
                &snapshot.snapshot_id,
            ),
            account_id: account_id.clone(),
            observed_at: observed_at.to_string(),
            previous_snapshot_id: previous_id,
            snapshot_id: snapshot.snapshot_id.clone(),
            events,
        };
        assert_eq!(
            receipt.to_value(),
            sync["expected_receipt"],
            "receipt at {observed_at}"
        );
        let stored = check_stored(&doc).unwrap();
        let (day, sample) = ledger::pnl_sample(&stored).unwrap();
        assert_eq!(sample, sync["expected_pnl_sample"], "sample {day}");
        previous = Some(doc);
    }
}

/// `capital_snapshot.v2` departs from the Python v1 on purpose: the holdings
/// come from the positions (USD ones at the rate), not from Toss's KRW
/// overview, which on the live account is the KRW holdings alone (2a
/// 2026-10-11; the v2 figures of these cases are `tests/capital_v2.rs`).
/// Everything else stays Python's — the day, the identity, the cash, the rate
/// and its verdict — and v1's `holdings_krw` stays as
/// `toss_overview_market_krw`.
#[test]
fn capital_snapshots_keep_pythons_cash_and_rate() {
    let f = fixture();
    for case in f["capital"].as_array().unwrap() {
        let stored = check_stored(&case["snapshot"]).unwrap();
        let fx = case["rate"].as_f64().map(|rate| UsdKrw {
            rate: PyDec::parse(&py_float_repr(rate)).unwrap(),
            as_of: case["as_of"].as_str().map(str::to_string),
        });
        let got = capital_snapshot(&stored, fx.as_ref()).unwrap();
        let python = &case["expected"];
        let name = case["name"].as_str().unwrap();
        assert_eq!(python["schema_version"], "capital_snapshot.v1", "{name}");
        assert_eq!(got["schema_version"], "capital_snapshot.v2", "{name}");
        for key in [
            "kst_date",
            "observed_at",
            "snapshot_id",
            "fx",
            "position_count",
        ] {
            assert_eq!(got[key], python[key], "{name} {key}");
        }
        for key in ["cash_krw", "cash_usd"] {
            assert_eq!(
                got["components"][key], python["components"][key],
                "{name} {key}"
            );
        }
        assert_eq!(
            got["components"]["toss_overview_market_krw"], python["components"]["holdings_krw"],
            "{name}: v1's holdings were the overview"
        );
    }
}

#[test]
fn capital_flows_are_pythons() {
    let f = fixture();
    for case in f["flows"].as_array().unwrap() {
        let previous = Some(&case["previous"]).filter(|p| !p.is_null());
        let orders = case["orders"].as_array().unwrap();
        let (event, reason) = detect_capital_flow(previous, &case["current"], orders);
        assert_eq!(
            reason,
            case["expected_reason"].as_str().unwrap(),
            "{}",
            case["name"]
        );
        assert_eq!(
            event.unwrap_or(Value::Null),
            case["expected_event"],
            "{}",
            case["name"]
        );
    }
    let ledger = &f["flow_ledger"];
    let mut rows: Vec<Value> = Vec::new();
    let mut recorded = Vec::new();
    for event in ledger["events"].as_array().unwrap() {
        match capital_flow_row(event, &rows) {
            Some((_, row)) => {
                rows.push(row);
                recorded.push(true);
            }
            None => recorded.push(false),
        }
    }
    assert_eq!(json!(recorded), ledger["recorded"]);
    assert_eq!(json!(rows), ledger["rows"]);
}

#[test]
fn orders_are_pythons() {
    let f = fixture();
    for case in f["orders"].as_array().unwrap() {
        assert_eq!(
            parse_toss_order(&case["raw"]).unwrap_or(Value::Null),
            case["expected"]
        );
    }
}
