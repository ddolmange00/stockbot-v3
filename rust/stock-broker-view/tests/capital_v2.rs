//! `capital_snapshot.v2` — the holdings from the positions, USD ones at the
//! rate — and the restatement of the stored v1 samples
//! (`stock-broker-view recompute-capital`), on the parity fixture's snapshots
//! (`fixtures/python_parity.json` `capital`: the v1 the Python producer wrote
//! for each, and the rate it was given).

use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use stock_broker_view::ledger::{
    Restatement, UsdKrw, capital_snapshot, needs_usdkrw, restate_capital_sample,
};
use stock_broker_view::py::py_float_repr;
use stock_broker_view::pydec::PyDec;
use stock_broker_view::recompute::{self, Disagreement};
use stock_broker_view::snapshot::check_stored;
use stock_broker_view::store::Store;

const AT: &str = "2026-10-11T08:00:00+00:00";

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/python_parity.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn case(f: &Value, name: &str) -> Value {
    f["capital"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap()
        .clone()
}

/// The rate a case is given (`parity.rs` reads it the same way).
fn rate_of(case: &Value) -> Option<UsdKrw> {
    case["rate"].as_f64().map(|rate| UsdKrw {
        rate: PyDec::parse(&py_float_repr(rate)).unwrap(),
        as_of: case["as_of"].as_str().map(str::to_string),
    })
}

fn v2(snapshot: &Value, fx: Option<&UsdKrw>) -> Value {
    capital_snapshot(&check_stored(snapshot).unwrap(), fx).unwrap()
}

// ── capital_snapshot.v2 ─────────────────────────────────────────────────────

/// `fresh_fx` holds 377,500.00 + 296,000 KRW and 862.20 USD; at 1,387.84 the
/// USD holding is 1,196,595.6480 KRW, so the NAV is 1,500,000.00 +
/// 348,000.8800 (250.75 USD cash) + 673,500.00 + 1,196,595.6480.
#[test]
fn the_us_holding_counts_at_the_rate() {
    let f = fixture();
    let fresh = case(&f, "fresh_fx");
    let got = v2(&fresh["snapshot"], rate_of(&fresh).as_ref());
    assert_eq!(got["schema_version"], "capital_snapshot.v2");
    assert_eq!(got["status"], "OK");
    assert_eq!(got["blank_reason"], Value::Null);
    assert_eq!(got["nav_krw"], "3718096.5280");
    assert_eq!(
        got["components"],
        json!({
            "cash_krw": "1500000.00",
            "cash_usd": "250.75",
            "cash_usd_krw": "348000.8800",
            "holdings_krw": "1870095.6480",
            "holdings_kr_krw": "673500.00",
            "holdings_usd": "862.20",
            "holdings_usd_krw": "1196595.6480",
            "toss_overview_market_krw": "1882000",
        })
    );
    assert_eq!(
        fresh["expected"]["nav_krw"], "3730000.8800",
        "v1 took the overview (1,882,000) for the holdings"
    );
}

#[test]
fn a_us_holding_needs_the_rate_even_without_usd_cash() {
    let f = fixture();
    for name in ["stale_fx", "no_fx", "usd_zero"] {
        let c = case(&f, name);
        let got = v2(&c["snapshot"], rate_of(&c).as_ref());
        assert_eq!(got["status"], "FX_UNUSABLE", "{name}");
        assert_eq!(got["nav_krw"], Value::Null, "{name}");
        assert_eq!(got["components"]["holdings_usd"], "862.20", "{name}");
        assert_eq!(got["components"]["holdings_usd_krw"], Value::Null, "{name}");
        assert_eq!(
            got["components"]["holdings_krw"],
            Value::Null,
            "{name}: not every holding is in KRW"
        );
        assert_eq!(got["components"]["cash_usd_krw"], Value::Null, "{name}");
    }
    let zero = case(&f, "usd_zero");
    assert_eq!(zero["snapshot"]["cash"]["usd"], "0.00");
    assert_eq!(
        zero["expected"]["status"], "OK",
        "v1 left the US holding out and called it OK"
    );
    assert!(
        needs_usdkrw(&check_stored(&zero["snapshot"]).unwrap()),
        "the USD holding asks for the rate"
    );
    let got = v2(&zero["snapshot"], None);
    assert_eq!(got["components"]["holdings_kr_krw"], "604000");
    assert_eq!(got["components"]["toss_overview_market_krw"], "1605000");
}

#[test]
fn a_krw_only_account_needs_no_rate() {
    let f = fixture();
    let mut doc = case(&f, "usd_zero")["snapshot"].clone();
    doc["positions"]
        .as_array_mut()
        .unwrap()
        .retain(|p| p["currency"] == "KRW");
    let stored = check_stored(&doc).unwrap();
    assert!(!needs_usdkrw(&stored));
    let got = capital_snapshot(&stored, None).unwrap();
    assert_eq!(got["status"], "OK");
    assert_eq!(got["nav_krw"], "2304000");
    assert_eq!(got["components"]["holdings_krw"], "604000");
    assert_eq!(got["components"]["holdings_usd"], "0");
    assert_eq!(got["fx"]["status"], "MISSING");
}

#[test]
fn a_holding_in_another_currency_or_unknown_usd_cash_blanks_the_nav() {
    let f = fixture();
    let fresh = case(&f, "fresh_fx");
    let mut doc = fresh["snapshot"].clone();
    doc["positions"][0]["currency"] = json!("JPY");
    let got = v2(&doc, rate_of(&fresh).as_ref());
    assert_eq!(got["status"], "INCOMPLETE");
    assert_eq!(got["nav_krw"], Value::Null);
    assert_eq!(got["components"]["holdings_kr_krw"], Value::Null);
    assert!(
        got["blank_reason"].as_str().unwrap().contains("KRW·USD"),
        "{got}"
    );

    let unknown = case(&f, "usd_unknown");
    let got = v2(&unknown["snapshot"], None);
    assert_eq!(got["status"], "USD_CASH_UNKNOWN");
    assert_eq!(got["nav_krw"], Value::Null);
    assert_eq!(got["components"]["cash_usd"], Value::Null);
    assert_eq!(got["components"]["holdings_kr_krw"], "604000");
    assert_eq!(got["components"]["holdings_krw"], Value::Null);
}

// ── the restatement of a stored v1 sample ───────────────────────────────────

#[test]
fn a_v1_sample_is_restated_from_its_kept_snapshot_at_its_own_time_and_rate() {
    let f = fixture();
    let fresh = case(&f, "fresh_fx");
    let sample = &fresh["expected"];
    // The history keeps the snapshot as first seen, earlier that day.
    let mut history = fresh["snapshot"].clone();
    history["observed_at"] = json!("2026-09-24T01:00:00+00:00");
    let got = restate_capital_sample(sample, Some(&history), AT);
    let Restatement::Restated(doc) = got else {
        panic!("{got:?}")
    };
    let mut bare = doc.clone();
    let restated = bare.as_object_mut().unwrap().remove("restated").unwrap();
    assert_eq!(
        bare,
        v2(&fresh["snapshot"], rate_of(&fresh).as_ref()),
        "the v2 the service writes for that sync"
    );
    assert_eq!(doc["observed_at"], sample["observed_at"]);
    assert_eq!(doc["fx"]["age_sec"], 60.1);
    assert_eq!(
        restated,
        json!({
            "from_schema": "capital_snapshot.v1",
            "source": "snapshot_history",
            "by": "stock-broker-view recompute-capital",
            "at_utc": AT,
            "previous": {
                "status": "OK",
                "blank_reason": null,
                "nav_krw": "3730000.8800",
                "holdings_krw": "1882000",
            },
        })
    );
}

#[test]
fn a_restatement_changes_the_status_only_with_the_holdings() {
    let f = fixture();
    let stale = case(&f, "stale_fx");
    let got = restate_capital_sample(&stale["expected"], Some(&stale["snapshot"]), AT);
    let Restatement::Restated(doc) = got else {
        panic!("{got:?}")
    };
    assert_eq!(doc["status"], "FX_UNUSABLE", "the same stale rate");
    assert_eq!(doc["components"]["holdings_kr_krw"], "673500.00");

    // No USD cash, so v1 read no rate and called the account OK without its
    // US holding; with no recorded rate v2 cannot value it.
    let zero = case(&f, "usd_zero");
    let got = restate_capital_sample(&zero["expected"], Some(&zero["snapshot"]), AT);
    let Restatement::Restated(doc) = got else {
        panic!("{got:?}")
    };
    assert_eq!(doc["status"], "FX_UNUSABLE");
    assert_eq!(doc["nav_krw"], Value::Null);
    assert_eq!(doc["restated"]["previous"]["status"], "OK");
    assert_eq!(doc["restated"]["previous"]["nav_krw"], "3305000");
}

#[test]
fn a_sample_is_kept_unless_its_own_figures_come_back() {
    let f = fixture();
    let fresh = case(&f, "fresh_fx");
    let sample = &fresh["expected"];
    let snapshot = &fresh["snapshot"];
    assert_eq!(
        restate_capital_sample(sample, None, AT),
        Restatement::NoSnapshot
    );
    let current = v2(snapshot, rate_of(&fresh).as_ref());
    assert_eq!(
        restate_capital_sample(&current, Some(snapshot), AT),
        Restatement::Current
    );
    let mut broken = snapshot.clone();
    broken["status"] = json!("STALE");
    assert_eq!(
        restate_capital_sample(sample, Some(&broken), AT),
        Restatement::SnapshotUnreadable
    );
    let mut other_cash = sample.clone();
    other_cash["components"]["cash_krw"] = json!("1500001.00");
    assert_eq!(
        restate_capital_sample(&other_cash, Some(snapshot), AT),
        Restatement::InputsDisagree(vec!["components.cash_krw"])
    );
    // Another sync's snapshot is not this sample's.
    let other = case(&f, "no_fx");
    let got = restate_capital_sample(sample, Some(&other["snapshot"]), AT);
    let Restatement::InputsDisagree(fields) = got else {
        panic!("{got:?}")
    };
    assert!(fields.contains(&"snapshot_id"), "{fields:?}");
}

/// A Saturday sample (2026-09-26) whose Friday-close rate the six-hour rule
/// called STALE; today's verdict holds the close through the FX weekend
/// (2026-10-05). The restatement does not re-judge it: the sample is kept.
#[test]
fn a_restatement_does_not_rejudge_the_rate() {
    let f = fixture();
    let fresh = case(&f, "fresh_fx");
    let mut sample = fresh["expected"].clone();
    sample["kst_date"] = json!("2026-09-26");
    sample["observed_at"] = json!("2026-09-26T07:00:00+00:00");
    sample["status"] = json!("FX_UNUSABLE");
    sample["blank_reason"] =
        json!("USD/KRW 환율이 없거나 6시간을 넘겨 USD 예수금을 원화로 환산하지 않습니다.");
    sample["nav_krw"] = Value::Null;
    sample["components"]["cash_usd_krw"] = Value::Null;
    sample["fx"]["as_of"] = json!("2026-09-25T20:59:00+00:00");
    sample["fx"]["age_sec"] = json!(36060.0);
    sample["fx"]["status"] = json!("STALE");
    assert_eq!(
        restate_capital_sample(&sample, Some(&fresh["snapshot"]), AT),
        Restatement::InputsDisagree(vec!["fx.status"])
    );
}

// ── recompute-capital over a store ──────────────────────────────────────────

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let path = std::env::temp_dir().join(format!("broker-view-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `capital_samples` as stored: `(kst_date, doc, written_at_us)`.
fn rows(db: &Path) -> Vec<(String, String, i64)> {
    let conn = Connection::open(db).unwrap();
    let mut statement = conn
        .prepare("SELECT kst_date, doc, written_at_us FROM capital_samples ORDER BY kst_date")
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn row<'a>(rows: &'a [(String, String, i64)], day: &str) -> &'a (String, String, i64) {
    rows.iter().find(|(key, _, _)| key == day).unwrap()
}

#[test]
fn the_dry_run_writes_nothing_and_the_apply_restates_each_sample_once() {
    let f = fixture();
    let temp = Temp::new("recompute");
    let db = temp.0.join("toss_account.sqlite");
    let fresh = case(&f, "fresh_fx");
    let snapshot = &fresh["snapshot"];
    // The live service keeps the store open while this runs.
    let mut store = Store::open(&db).unwrap();
    store
        .connection()
        .execute(
            "INSERT INTO snapshot_history (snapshot_id, first_observed_at, last_observed_at, doc)
             VALUES (?1, ?2, ?2, ?3)",
            params![
                snapshot["snapshot_id"].as_str().unwrap(),
                snapshot["observed_at"].as_str().unwrap(),
                snapshot.to_string()
            ],
        )
        .unwrap();
    store
        .put_capital_sample("2026-09-24", &fresh["expected"], 1)
        .unwrap();
    // A sample whose figures are not its snapshot's.
    let mut other_cash = fresh["expected"].clone();
    other_cash["components"]["cash_krw"] = json!("1500001.00");
    store
        .put_capital_sample("2026-09-23", &other_cash, 1)
        .unwrap();
    // Its snapshot was never kept (the days before the Rust service).
    store
        .put_capital_sample("2026-09-25", &case(&f, "no_fx")["expected"], 1)
        .unwrap();
    let mut current = v2(snapshot, rate_of(&fresh).as_ref());
    current["kst_date"] = json!("2026-09-27");
    store.put_capital_sample("2026-09-27", &current, 1).unwrap();

    let before = rows(&db);
    let dry = recompute::dry_run(&db, AT).unwrap();
    assert_eq!(rows(&db), before, "the dry run writes nothing");
    assert_eq!(dry.mode, "DRY_RUN");
    assert_eq!(dry.samples, 4);
    assert_eq!(dry.restated.len(), 1, "{dry:?}");
    assert_eq!(dry.restated[0].kst_date, "2026-09-24");
    assert_eq!(dry.restated[0].status_before.as_deref(), Some("OK"));
    assert_eq!(dry.restated[0].status_after.as_deref(), Some("OK"));
    assert_eq!(dry.no_snapshot, ["2026-09-25"]);
    assert_eq!(dry.current, ["2026-09-27"]);
    assert_eq!(
        dry.inputs_disagree,
        [Disagreement {
            kst_date: "2026-09-23".into(),
            fields: vec!["components.cash_krw"],
        }]
    );
    assert!(!dry.complete(), "a kept sample is reported");

    let applied = recompute::apply(&db, AT, 42).unwrap();
    assert_eq!(applied.mode, "APPLIED");
    assert_eq!(applied.restated, dry.restated);
    assert_eq!(applied.no_snapshot, dry.no_snapshot);
    assert_eq!(applied.current, dry.current);
    assert_eq!(applied.inputs_disagree, dry.inputs_disagree);
    let after = rows(&db);
    let restated_row = row(&after, "2026-09-24");
    assert_eq!(restated_row.2, 42, "the restated row is written");
    let restated: Value = serde_json::from_str(&restated_row.1).unwrap();
    assert_eq!(restated["schema_version"], "capital_snapshot.v2");
    assert_eq!(restated["nav_krw"], "3718096.5280");
    assert_eq!(restated["restated"]["previous"]["nav_krw"], "3730000.8800");
    for day in ["2026-09-23", "2026-09-25", "2026-09-27"] {
        assert_eq!(
            row(&after, day),
            row(&before, day),
            "{day} stays as written"
        );
    }

    let again = recompute::apply(&db, AT, 43).unwrap();
    assert!(again.restated.is_empty(), "{again:?}");
    assert_eq!(again.current, ["2026-09-24", "2026-09-27"]);
    assert_eq!(rows(&db), after, "a second apply writes nothing");

    let missing = temp.0.join("absent.sqlite");
    assert!(recompute::dry_run(&missing, AT).is_err());
    assert!(recompute::apply(&missing, AT, 44).is_err());
    assert!(!missing.exists(), "no store is created");

    // A file of another schema is refused before the writer could create
    // this store's tables in it (safety-auditor 2026-10-11).
    let foreign = temp.0.join("foreign.sqlite");
    {
        let conn = Connection::open(&foreign).unwrap();
        conn.execute_batch(
            "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
             INSERT INTO meta (key, value) VALUES ('schema', 'something_else.v1');",
        )
        .unwrap();
    }
    assert!(recompute::dry_run(&foreign, AT).is_err());
    assert!(recompute::apply(&foreign, AT, 45).is_err());
    let tables: i64 = Connection::open(&foreign)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'capital_samples'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(tables, 0, "nothing of this store was created in it");
    drop(store);
}
