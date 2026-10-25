//! Stage 6 read models (`plan/UI.md` §20): the Toss account
//! (`ui.account.v1`), the system page's data and log models
//! (`ui.data_health.v1`, `ui.log_tail.v1`) and the platform's serving verdict
//! as an HTTP status (`GET /api/v1/stack/health`).
//!
//! Sources are written here into a throw-away repository root (the repository
//! ignores every `data/` directory, so they cannot live as fixture files in
//! their real layout); the models' output is compared with the goldens in
//! `tests/fixtures/stage6/golden/` — set `STOCK_HOST_UPDATE_GOLDEN=1` to
//! rewrite them, then review the diff by eye. The UI's vitest reads the same
//! goldens.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use stock_host::legacy_import::Importer;
use stock_host::surface_http::account_toss::{
    self, Dec, Order, STORE_REL, TossReader, annotate_fifo, order_stamp,
};
use stock_host::surface_http::briefing::NameIndex;
use stock_host::surface_http::envelope::SourceFile;
use stock_host::surface_http::models::ModelOutput;
use stock_host::surface_http::runtime::{RuntimeConfig, RuntimeRead};
use stock_host::surface_http::system_ext::{self, SystemReader};
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter};

/// 2026-09-25 15:00 KST · 02:00 ET (Friday in both markets).
const NOW_A: &str = "2026-09-25T06:00:00Z";
/// Ten minutes later: the Toss snapshot is past its 300 s budget.
const NOW_B: &str = "2026-09-25T06:10:00Z";

fn micros(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text)
        .unwrap()
        .timestamp_micros()
}

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stage6-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Temp(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn write(&self, rel: &str, text: &str) -> PathBuf {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn json(&self, rel: &str, value: &Value) -> PathBuf {
        self.write(rel, &serde_json::to_string_pretty(value).unwrap())
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Pins a file's mtime (the models publish some as `modified_at`).
fn pin_mtime(path: &Path, rfc3339: &str) {
    let at = UNIX_EPOCH + Duration::from_micros(u64::try_from(micros(rfc3339)).unwrap());
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stage6/golden")
}

fn golden(name: &str, actual: &Value) {
    let path = golden_dir().join(format!("{name}.json"));
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, serde_json::to_string_pretty(actual).unwrap() + "\n").unwrap();
        return;
    }
    let text = fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} — run with STOCK_HOST_UPDATE_GOLDEN=1 and review it",
            path.display()
        )
    });
    let expected: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(actual, &expected, "golden {name} differs");
}

fn files_json(files: &[SourceFile]) -> Value {
    Value::Array(
        files
            .iter()
            .map(|file| {
                json!({
                    "name": file.name, "path": file.path,
                    "status": file.status.code(), "blank_reason": file.blank_reason,
                })
            })
            .collect(),
    )
}

/// `data` + `files`, with the runner state directory as `<state>` and path
/// separators as `/` (the goldens are shared by every platform).
fn output_json(output: &ModelOutput, state: Option<&Path>) -> Value {
    let raw =
        serde_json::to_string(&json!({"data": output.data, "files": files_json(&output.files)}))
            .unwrap();
    let raw = match state {
        Some(state) => {
            let text = state.display().to_string();
            raw.replace(&text.replace('\\', "\\\\"), "<state>")
                .replace(&text, "<state>")
        }
        None => raw,
    };
    serde_json::from_str(&raw.replace("\\\\", "/")).unwrap()
}

// ── the Toss account ────────────────────────────────────────────────────────

fn position(
    symbol: &str,
    name: &str,
    market: &str,
    currency: &str,
    numbers: [&str; 13],
    tax: Value,
) -> Value {
    let [
        qty,
        price,
        avg,
        purchase,
        amount,
        after,
        pnl,
        pnl_after,
        rate,
        rate_after,
        daily,
        daily_rate,
        commission,
    ] = numbers;
    json!({
        "position_id": format!("external_pos_{symbol}"),
        "symbol": symbol, "name": name, "market": market, "currency": currency,
        "quantity": qty, "current_price": price, "actual_avg_entry": avg,
        "market_value": {"purchase_amount": purchase, "amount": amount, "amount_after_cost": after},
        "profit_loss": {"amount": pnl, "amount_after_cost": pnl_after, "rate": rate, "rate_after_cost": rate_after},
        "daily_profit_loss": {"amount": daily, "rate": daily_rate},
        "cost": {"commission": commission, "tax": tax},
        "ownership": "MANUAL_EXTERNAL", "execution_authority": "ADVISORY_ONLY",
    })
}

fn snapshot() -> Value {
    json!({
        "schema_version": "external_broker_snapshot.v1",
        "snapshot_id": "external_snapshot_0123456789abcdef01234567",
        "broker": "TOSS",
        "account_id": "toss_acct_00112233445566778899aabb",
        "observed_at": "2026-09-25T05:58:30+00:00",
        "status": "LIVE",
        "positions": [
            position("005930", "삼성전자", "KR", "KRW",
                ["5", "75500", "72000", "360000", "377500", "377200", "17500", "17200", "0.0486", "0.0478", "2500", "0.0067", "300"], Value::Null),
            position("000660", "SK하이닉스", "KR", "KRW",
                ["2", "148000", "150000", "300000", "296000", "295800", "-4000", "-4200", "-0.0133", "-0.014", "-1000", "-0.0034", "200"], Value::Null),
            position("AAPL", "Apple", "US", "USD",
                ["4", "215.55", "210.10", "840.40", "862.20", "862.10", "21.80", "21.70", "0.0259", "0.0258", "3.20", "0.0037", "0.10"], json!("0.02")),
            position("7203", "Toyota", "JP", "JPY",
                ["100", "2600", "2500", "250000", "260000", "259900", "10000", "9900", "0.04", "0.0396", "500", "0.0019", "100"], Value::Null),
        ],
        "cash": {"krw": "1500000", "usd": "250.75"},
        "totals": {
            "purchase_krw": "1841000", "market_krw": "1882000", "pnl_krw": "41000",
            "pnl_rate": "0.0222", "daily_pnl_krw": "5900", "daily_pnl_rate": "0.0031",
        },
    })
}

/// One `toss_order.v1` row, every field of the fixture table spelled out.
#[allow(clippy::too_many_arguments)]
fn order(
    id: &str,
    symbol: &str,
    side: &str,
    qty: &str,
    price: &str,
    currency: &str,
    at: &str,
    fees: [&str; 2],
    status: &str,
    filled: Option<&str>,
) -> Value {
    json!({
        "schema_version": "toss_order.v1", "order_id": id, "symbol": symbol, "side": side,
        "order_type": "LIMIT", "time_in_force": "DAY", "status": status, "price": price,
        "quantity": qty, "currency": currency, "ordered_at": at, "canceled_at": null,
        "filled_quantity": filled.unwrap_or(qty), "average_filled_price": price,
        "filled_amount": null, "commission": fees[0], "tax": fees[1], "filled_at": at,
        "settlement_date": null,
    })
}

/// The orders of `scratchpad` parity run (`toss_account_ledger.annotate_realized_order_pnl`).
fn orders() -> Vec<Value> {
    vec![
        order(
            "o1",
            "005930",
            "BUY",
            "10",
            "70000",
            "KRW",
            "2026-09-21T10:00:00+09:00",
            ["100", "0"],
            "FILLED",
            None,
        ),
        order(
            "o2",
            "005930",
            "BUY",
            "10",
            "72000",
            "KRW",
            "2026-09-22T10:00:00+09:00",
            ["110", "0"],
            "FILLED",
            None,
        ),
        order(
            "o3",
            "005930",
            "SELL",
            "15",
            "75000",
            "KRW",
            "2026-09-25T14:00:00+09:00",
            ["150", "300"],
            "FILLED",
            None,
        ),
        order(
            "o4",
            "005930",
            "SELL",
            "5",
            "71000",
            "KRW",
            "2026-08-29T10:00:00+09:00",
            ["50", "100"],
            "FILLED",
            None,
        ),
        order(
            "o5",
            "005930",
            "BUY",
            "3",
            "69000",
            "KRW",
            "2026-09-23T10:00:00+09:00",
            ["0", "0"],
            "CANCELED",
            Some("0"),
        ),
        // No offset: KST, as `order_stamp` reads it.
        order(
            "o6",
            "000660",
            "BUY",
            "2",
            "150000",
            "KRW",
            "2026-09-24T09:30:00",
            ["200", "0"],
            "FILLED",
            None,
        ),
        order(
            "u1",
            "NVDA",
            "BUY",
            "3",
            "120.50",
            "USD",
            "2026-09-23T23:00:00+09:00",
            ["0.05", "0"],
            "FILLED",
            None,
        ),
        // 2026-09-25 KST but 2026-09-24 in New York.
        order(
            "u2",
            "NVDA",
            "SELL",
            "1",
            "130.25",
            "USD",
            "2026-09-25T00:30:00+09:00",
            ["0.03", "0.01"],
            "FILLED",
            None,
        ),
        order(
            "u3",
            "NVDA",
            "SELL",
            "2",
            "140",
            "USD",
            "2026-09-25T01:00:00-04:00",
            ["0.06", "0"],
            "FILLED",
            None,
        ),
        order(
            "u4",
            "NVDA",
            "BUY",
            "1",
            "118",
            "USD",
            "2026-09-25T09:00:00+09:00",
            ["0", "0"],
            "OPEN",
            Some("0"),
        ),
        order(
            "x1",
            "7203",
            "BUY",
            "100",
            "2500",
            "JPY",
            "2026-09-24T10:00:00+09:00",
            ["0", "0"],
            "FILLED",
            None,
        ),
    ]
}

fn toss_repo() -> Temp {
    let repo = Temp::new("toss");
    repo.json("data/state/external_broker_snapshot.json", &snapshot());
    for row in orders() {
        let id = row["order_id"].as_str().unwrap().to_string();
        repo.json(&format!("data/state/toss_orders/{id}.json"), &row);
    }
    // A file in the order folder that is not an order row.
    repo.json(
        "data/state/toss_orders/zz_stray.json",
        &json!({"note": "not an order"}),
    );
    repo.json(
        "data/state/toss_entry_reviews/external_pos_005930.json",
        &json!({
            "schema_version": "toss_entry_review.v1", "position_id": "external_pos_005930",
            "symbol": "005930", "market": "KR", "first_seen_at": "2026-09-21T01:00:00+00:00",
            "entry_qty": "10", "entry_avg": "70000", "scale_in_count": 1, "buy_score": 71.5,
            "buy_score_status": "FROZEN", "buy_score_frozen_at": "2026-09-21T01:00:05+00:00",
            "execution_authority": "ADVISORY_ONLY", "stock_score": 64.0, "stock_score_status": "SCORED",
            "stock_score_grade": "B", "buy_score_grade": "B+", "buy_score_horizon": "SWING",
            "entry_style": "BREAKOUT",
        }),
    );
    repo.json(
        "data/learning/capital_samples/2026-09-24.json",
        &json!({
            "schema_version": "capital_snapshot.v1", "kst_date": "2026-09-24",
            "observed_at": "2026-09-24T07:00:00+00:00", "snapshot_id": "external_snapshot_a",
            "status": "OK", "blank_reason": null, "nav_krw": "3700000.50",
            "components": {"cash_krw": "1500000", "cash_usd": "250.75", "cash_usd_krw": "348000.50", "holdings_krw": "1852000"},
            "fx": {"pair": "USD/KRW", "rate": "1387.84", "as_of": "2026-09-24T06:59:00+00:00", "age_sec": 60.0, "status": "OK"},
            "position_count": 4,
        }),
    );
    repo.json(
        "data/learning/capital_samples/2026-09-25.json",
        &json!({
            "schema_version": "capital_snapshot.v1", "kst_date": "2026-09-25",
            "observed_at": "2026-09-25T05:58:30+00:00", "snapshot_id": "external_snapshot_b",
            "status": "FX_UNUSABLE",
            "blank_reason": "USD/KRW 환율이 없거나 6시간을 넘겨 USD 예수금을 원화로 환산하지 않습니다.",
            "nav_krw": null,
            "components": {"cash_krw": "1500000", "cash_usd": "250.75", "cash_usd_krw": null, "holdings_krw": "1882000"},
            "fx": {"pair": "USD/KRW", "rate": "1390.10", "as_of": "2026-09-24T20:00:00+00:00", "age_sec": 35910.0, "status": "STALE"},
            "position_count": 4,
        }),
    );
    // Daily Toss samples: one with each market's own NAV (`market_values`), two older ones
    // without it — one whose positions touch both markets, one with US positions only.
    repo.json(
        "data/learning/toss_pnl_samples/2026-09-22.json",
        &json!({
            "schema_version": "toss_pnl_sample.v1", "kst_date": "2026-09-22",
            "cash": {"krw": "1500000", "usd": null}, "markets": ["KR", "US"],
            "market_values": {
                "KR": {"currency": "KRW", "cash": "1500000", "holdings": "500000", "nav": "2000000", "blank_reason": null},
                "US": {"currency": "USD", "cash": null, "holdings": "850", "nav": null,
                       "blank_reason": "USD 예수금 판독 실패 — 0 으로 강등하지 않고 NAV 를 만들지 않습니다."},
            },
        }),
    );
    repo.json(
        "data/learning/toss_pnl_samples/2026-09-23.json",
        &json!({"schema_version": "toss_pnl_sample.v1", "kst_date": "2026-09-23",
                "cash": {"krw": "1450000", "usd": "250"}, "markets": ["KR", "US"]}),
    );
    repo.json(
        "data/learning/toss_pnl_samples/2026-09-24.json",
        &json!({"schema_version": "toss_pnl_sample.v1", "kst_date": "2026-09-24",
                "cash": {"krw": "1400000", "usd": "240"}, "markets": ["US"]}),
    );
    repo.json(
        "data/learning/toss_pnl_samples/2026-09-25.json",
        &json!({"schema_version": "toss_pnl_sample.v1", "kst_date": "2026-09-25",
                "cash": {"krw": "1", "usd": "1"}, "markets": ["US"]}),
    );
    let flow = |revision: i64, amount: &str| {
        serde_json::to_string(&json!({
            "at_utc": "2026-09-25T05:58:31+00:00", "schema_version": "capital_flow.v1",
            "flow_key": "2026-09-24->2026-09-25", "flow_id": format!("2026-09-24->2026-09-25#{revision}"),
            "revision": revision, "kind": "CAPITAL_DEPOSIT", "amount_krw": amount,
            "from_date": "2026-09-24", "to_date": "2026-09-25", "attribution_basis": "settlement_date",
        }))
        .unwrap()
    };
    repo.write(
        "data/learning/capital_flows-2026-09-25.jsonl",
        &format!("{}\n{{broken\n{}\n", flow(1, "100000"), flow(2, "150000")),
    );
    to_store(&repo);
    // A row the store holds that is not an order row: a defect, not a fill.
    let conn = rusqlite::Connection::open(repo.path().join(STORE_REL)).unwrap();
    conn.execute(
        "INSERT INTO orders (order_id, sort_stamp, doc, written_at_us) VALUES ('', '', ?1, 0)",
        [r#"{"order_id":"","note":"not an order"}"#],
    )
    .unwrap();
    repo
}

/// The legacy files written above → the account store the page reads, through
/// the same migration the deployment runs (every accepted document hashed
/// equal on the way in).
fn to_store(repo: &Temp) {
    let report =
        stock_broker_view::migrate::migrate(repo.path(), &repo.path().join(STORE_REL)).unwrap();
    assert!(report.equal, "{report:?}");
    stamp_history_read(repo, 0);
}

/// Stamps the store's last whole order-history read at the snapshot's write
/// time plus `offset_us` — the service reads the history right after it
/// commits the snapshot; a migration alone records no read.
fn stamp_history_read(repo: &Temp, offset_us: i64) {
    let path = repo.path().join(STORE_REL);
    let Some(mut reader) = stock_broker_view::store::Reader::open(&path).unwrap() else {
        return;
    };
    let Some((_, snapshot_at)) = reader.read().unwrap().snapshot else {
        return;
    };
    drop(reader);
    let mut store = stock_broker_view::store::Store::open(&path).unwrap();
    store.upsert_orders(&[], snapshot_at + offset_us).unwrap();
}

fn account_at(repo: &Temp, now: &str) -> ModelOutput {
    let mut reader = TossReader::new(repo.path());
    reader.poll();
    account_toss::account(&reader, &NameIndex::default(), micros(now))
}

#[test]
fn golden_account_now_a() {
    let repo = toss_repo();
    let output = account_at(&repo, NOW_A);
    golden("account_now_a", &output_json(&output, None));
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&output.data);
    assert!(
        unreasoned.is_empty(),
        "account: null without a reason at {unreasoned:?}"
    );
    let d = &output.data;
    assert_eq!(d["broker"]["status"], "LIVE");
    assert_eq!(d["broker"]["account_ref"], "toss_acct_…aabb", "masked");
    // Each market is its own account: its holdings, its currency's cash, its NAV.
    let kr = &d["markets"]["KR"];
    let us = &d["markets"]["US"];
    assert_eq!(kr["cash"]["amount"], "1500000");
    assert_eq!(us["cash"]["amount"], "250.75");
    assert_eq!(kr["totals"]["nav"], "2173500", "1500000 + 377500 + 296000");
    assert_eq!(
        us["totals"]["nav"], "1112.95",
        "250.75 + 862.20 — no KRW anywhere"
    );
    assert_eq!(kr["holdings"].as_array().unwrap().len(), 2);
    assert_eq!(us["holdings"][0]["weight"], "0.774698");
    assert_eq!(d["other_holdings"][0]["market"], "JP");
    // Realized, per market, by the market's own date.
    assert_eq!(kr["realized"]["periods"]["today"]["amount"], "64395");
    assert_eq!(kr["realized"]["periods"]["year"]["unmatched_sells"], 1);
    assert_eq!(us["realized"]["today"], "2026-09-25");
    assert_eq!(
        us["realized"]["periods"]["today"]["amount"],
        "38.906666666667"
    );
    assert_eq!(us["realized"]["periods"]["week"]["amount"], "48.6");
    assert_eq!(
        d["fills_total_count"], 9,
        "cancelled, open and zero fills are not fills"
    );
    // Latest first; o3 (14:00 KST) and u3 (01:00 ET) are the same instant, then id order.
    assert_eq!(d["fills"][0]["order_id"], "u3");
    assert_eq!(d["fills"][1]["order_id"], "o3");
    assert_eq!(d["row_defects"].as_array().unwrap().len(), 1);
    assert_eq!(
        d["curve"]["flows"][0]["amount_krw"], "150000",
        "latest revision only"
    );
    assert_eq!(d["combined"]["capital"]["status"], "FX_UNUSABLE");
    assert_eq!(d["combined"]["basis"], "DISPLAY_ONLY");
}

/// Every KRW-converted point and the latest sample carry the sample's own schema: a
/// `capital_snapshot.v1` day (the US holdings left out) stays v1, a day `recompute-capital`
/// restated says it came from v1 — the desk marks the v1 days by this field alone.
#[test]
fn capital_points_carry_their_schema() {
    let repo = toss_repo();
    let mut store = stock_broker_view::store::Store::open(&repo.path().join(STORE_REL)).unwrap();
    store
        .put_capital_sample(
            "2026-09-25",
            &json!({
                "schema_version": "capital_snapshot.v2", "kst_date": "2026-09-25",
                "observed_at": "2026-09-25T05:58:30+00:00", "snapshot_id": "external_snapshot_b",
                "status": "FX_UNUSABLE",
                "blank_reason": "USD/KRW 환율이 없거나 6시간을 넘겨 USD 예수금을 원화로 환산하지 않습니다.",
                "nav_krw": null,
                "components": {"cash_krw": "1500000", "cash_usd": "250.75", "cash_usd_krw": null, "holdings_krw": null},
                "fx": {"pair": "USD/KRW", "rate": "1390.10", "as_of": "2026-09-24T20:00:00+00:00", "age_sec": 35910.0, "status": "STALE"},
                "position_count": 4,
                "restated": {
                    "from_schema": "capital_snapshot.v1", "source": "snapshot_history",
                    "by": "stock-broker-view recompute-capital", "at_utc": "2026-10-11T08:00:00Z",
                    "previous": {"status": "FX_UNUSABLE", "nav_krw": null, "holdings_krw": "1882000"},
                },
            }),
            micros(NOW_A),
        )
        .unwrap();
    drop(store);
    let output = account_at(&repo, NOW_A);
    let points = output.data["curve"]["points"].as_array().unwrap();
    let schema: Vec<(&str, &Value, &Value)> = points
        .iter()
        .map(|p| {
            (
                p["date"].as_str().unwrap(),
                &p["schema_version"],
                &p["restated_from"],
            )
        })
        .collect();
    assert_eq!(
        schema,
        vec![
            ("2026-09-24", &json!("capital_snapshot.v1"), &Value::Null),
            (
                "2026-09-25",
                &json!("capital_snapshot.v2"),
                &json!("capital_snapshot.v1")
            ),
        ]
    );
    let latest = &output.data["combined"]["capital"];
    assert_eq!(latest["schema_version"], "capital_snapshot.v2");
    assert_eq!(latest["restated_from"], "capital_snapshot.v1");
}

/// Each market's own curve, in its currency: a recorded market NAV, a day with no holding
/// in the market (its cash alone), a day whose holdings value was never written (a gap,
/// not a zero) and the live snapshot's own day; statistics over the valued days only.
#[test]
fn each_market_has_its_own_curve() {
    let repo = toss_repo();
    let output = account_at(&repo, NOW_A);
    let kr = &output.data["curve"]["markets"]["KR"];
    let us = &output.data["curve"]["markets"]["US"];
    let values = |curve: &Value| -> Vec<(String, Value, Value)> {
        curve["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["date"].as_str().unwrap().to_string(),
                    p["value"].clone(),
                    p["basis"].clone(),
                )
            })
            .collect()
    };
    assert_eq!(
        values(kr),
        vec![
            (
                "2026-09-22".into(),
                json!("2000000"),
                json!("MARKET_SAMPLE")
            ),
            ("2026-09-23".into(), Value::Null, json!("NOT_RECORDED")),
            ("2026-09-24".into(), json!("1400000"), json!("CASH_ONLY")),
            (
                "2026-09-25".into(),
                json!("2173500"),
                json!("LIVE_SNAPSHOT")
            ),
        ]
    );
    assert_eq!(kr["currency"], "KRW");
    assert_eq!(
        kr["points"][2]["change"], "-600000",
        "from the previous valued day"
    );
    assert_eq!(kr["points"][1]["change"], Value::Null);
    assert!(
        kr["points"][1]["blank_reason"]
            .as_str()
            .unwrap()
            .contains("국장 보유 평가액이 없음")
    );
    assert_eq!(
        kr["stats"]["start"],
        json!({"date": "2026-09-22", "value": "2000000"})
    );
    assert_eq!(
        kr["stats"]["high"],
        json!({"date": "2026-09-25", "value": "2173500"})
    );
    assert_eq!(
        kr["stats"]["low"],
        json!({"date": "2026-09-24", "value": "1400000"})
    );
    assert_eq!(kr["stats"]["change"], "173500");
    assert_eq!(kr["stats"]["change_pct"], "0.08675");
    // US: the recorded day without cash is a gap with the producer's reason; only the live day has a value.
    assert_eq!(us["currency"], "USD");
    assert_eq!(us["points"][0]["value"], Value::Null);
    assert!(
        us["points"][0]["blank_reason"]
            .as_str()
            .unwrap()
            .contains("USD 예수금 판독 실패")
    );
    assert_eq!(
        us["points"][2]["basis"], "NOT_RECORDED",
        "US positions that day, value not written"
    );
    assert_eq!(us["points"][3]["value"], "1112.95");
    assert_eq!(us["stats"]["count"], 1);
    assert_eq!(us["stats"]["change"], "0");
    assert!(
        output.data["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .all(|g| g["field"] != "per_market_curve"),
        "no gap while a market has a valued day"
    );
    // The converted curve carries its own changes and statistics.
    let converted = &output.data["curve"];
    assert_eq!(converted["points"][1]["nav_krw"], Value::Null);
    assert_eq!(converted["points"][1]["fx_status"], "STALE");
    assert_eq!(converted["stats"]["count"], 1);
}

/// The FIFO port against the legacy rule: the values
/// `toss_account_ledger.annotate_realized_order_pnl` computes for the same
/// orders (Python `Decimal`, 28 digits; the port keeps 12 fractional digits).
#[test]
fn the_fifo_matches_the_legacy_rule() {
    let orders: Vec<Order> = orders()
        .into_iter()
        .map(|raw| Order {
            order_id: raw["order_id"].as_str().unwrap().to_string(),
            stamp_us: order_stamp(&raw),
            raw,
        })
        .collect();
    let verdicts = annotate_fifo(&orders);
    let python = [
        ("o1", "OPEN_LOT", None),
        ("o2", "OPEN_LOT", None),
        ("o3", "REALIZED", Some("64395")),
        ("o4", "UNMATCHED", None),
        ("o5", "NOT_APPLICABLE", None),
        ("o6", "OPEN_LOT", None),
        ("u1", "OPEN_LOT", None),
        ("u2", "REALIZED", Some("9.693333333333333333333333333")),
        ("u3", "REALIZED", Some("38.90666666666666666666666667")),
        ("u4", "NOT_APPLICABLE", None),
        ("x1", "OPEN_LOT", None),
    ];
    let tolerance = Dec::parse("0.000000000002").unwrap();
    for (id, status, pnl) in python {
        let verdict = &verdicts[id];
        assert_eq!(verdict.status, status, "{id}");
        match (pnl, verdict.pnl) {
            (None, None) => {}
            (Some(expected), Some(actual)) => {
                let diff = Dec::parse(expected).unwrap().checked_sub(actual).unwrap();
                let magnitude = if diff.text().starts_with('-') {
                    Dec::ZERO.checked_sub(diff).unwrap()
                } else {
                    diff
                };
                assert_eq!(
                    magnitude.min(tolerance).unwrap(),
                    magnitude,
                    "{id}: {expected} vs {}",
                    actual.text()
                );
            }
            other => panic!("{id}: {other:?}"),
        }
    }
    // A naive time is KST.
    assert_eq!(
        order_stamp(&json!({"filled_at": "2026-09-24T09:30:00"})),
        Some(micros("2026-09-24T00:30:00Z"))
    );
}

#[test]
fn a_stale_or_absent_snapshot_says_so() {
    let repo = toss_repo();
    let output = account_at(&repo, NOW_B);
    assert_eq!(output.data["broker"]["status"], "STALE");
    assert!(
        output.data["broker"]["blank_reason"]
            .as_str()
            .unwrap()
            .contains("300초")
    );
    assert_eq!(output.files[0].status.code(), "STALE");
    assert_eq!(
        output.data["markets"]["KR"]["holdings"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "stale rows stay visible for diagnosis"
    );

    let empty = Temp::new("toss-empty");
    let output = account_at(&empty, NOW_A);
    let d = &output.data;
    assert_eq!(d["broker"]["status"], "NOT_WIRED");
    assert_eq!(
        d["markets"]["KR"]["holdings"],
        Value::Null,
        "unknown is not an empty list"
    );
    assert!(
        d["markets"]["KR"]["holdings_blank_reason"]
            .as_str()
            .unwrap()
            .contains("스냅샷")
    );
    assert_eq!(d["markets"]["US"]["realized"]["periods"], Value::Null);
    assert!(
        d["fills_blank_reason"]
            .as_str()
            .unwrap()
            .contains("주문 원장")
    );
    assert_eq!(d["curve"]["points"], json!([]));
    assert!(d["curve"]["blank_reason"].is_string());

    // A snapshot that breaks the producer's contract is BROKEN, not partly read.
    let broken = Temp::new("toss-broken");
    let mut doc = snapshot();
    doc["positions"][1]["ownership"] = json!("BOT_SHADOW");
    broken.json("data/state/external_broker_snapshot.json", &doc);
    to_store(&broken);
    let output = account_at(&broken, NOW_A);
    assert_eq!(output.data["broker"]["status"], "BROKEN");
    assert_eq!(output.data["markets"]["KR"]["holdings"], Value::Null);

    // A store without a snapshot row yet is NOT_WIRED, its tables read as empty.
    let fresh = Temp::new("toss-fresh");
    drop(stock_broker_view::store::Store::open(&fresh.path().join(STORE_REL)).unwrap());
    let output = account_at(&fresh, NOW_A);
    assert_eq!(output.data["broker"]["status"], "NOT_WIRED");
    assert_eq!(output.data["fills"], json!([]));
    assert_eq!(output.data["fills_blank_reason"], Value::Null);
    assert_eq!(output.files[0].status.code(), "MISSING");
    assert_eq!(
        output.files[1].status.code(),
        "STALE",
        "no order-history read recorded yet"
    );
}

/// The Toss account reader's health row (`stockctl health`, `/api/v1/stack/health`):
/// green only while it is up and its last sync committed; its own verdict is the status.
#[test]
fn the_account_reader_row_is_green_only_after_a_committed_sync() {
    use stock_host::supervisor::health::{self, Child};
    use stock_host::supervisor::stack::child_row;

    let state = Temp::new("broker-row");
    let now_ns = micros(NOW_A) * 1_000;
    let publish = |broker_state: &str| {
        state.json(
            &format!("health/{}", health::BROKER_VIEW_FILE),
            &json!({
                "service": health::BROKER_VIEW_CODE,
                "supervisor": {"running": true, "health_stale": false, "restarts": 0,
                               "observed_at_ns": now_ns, "fault": null},
                "snapshot": {"service": "STOCK_BROKER_VIEW", "lifecycle_state": "STARTING",
                             "execution_connected": false, "broker_write_capable": false,
                             "broker_state": broker_state},
            }),
        );
    };
    for (broker_state, green) in [
        ("SYNCED", true),
        ("PENDING", false),
        ("SYNC_FAILED", false),
        ("CREDENTIALS_REFUSED", false),
    ] {
        publish(broker_state);
        let (row, _, ok) = child_row(state.path(), Child::BrokerView, now_ns);
        assert_eq!((row.status.as_str(), ok), (broker_state, green));
        assert!(row.detail.contains(&format!("broker={broker_state}")));
    }
    assert!(!Child::BrokerView.owns_execution_state());
}

/// Realized sums need the order history current: an unchanged order row keeps
/// its old write time, so only the service's read stamp says the history was
/// read after the snapshot. A stale sync, a failed latest read or no recorded
/// read blanks the sums with the reason; the fills stay listed.
#[test]
fn realized_sums_need_a_current_order_history() {
    let repo = toss_repo();
    let output = account_at(&repo, NOW_A);
    assert!(output.data["markets"]["KR"]["realized"]["periods"].is_object());

    // The sync went stale: the history after it is unknown.
    let output = account_at(&repo, NOW_B);
    let kr = &output.data["markets"]["KR"]["realized"];
    assert_eq!(kr["periods"], Value::Null);
    assert!(
        kr["blank_reason"].as_str().unwrap().contains("STALE"),
        "{kr}"
    );
    assert_eq!(output.data["fills_total_count"], 9, "the fills stay listed");
    assert_eq!(output.files[1].status.code(), "STALE");

    // The latest cycle's history read failed: the stamp predates the snapshot.
    stamp_history_read(&repo, -1);
    let output = account_at(&repo, NOW_A);
    let us = &output.data["markets"]["US"]["realized"];
    assert_eq!(us["periods"], Value::Null);
    assert!(
        us["blank_reason"].as_str().unwrap().contains("실패"),
        "{us}"
    );

    // A store only migrated records no read at all.
    let migrated = Temp::new("toss-no-read");
    let report =
        stock_broker_view::migrate::migrate(repo.path(), &migrated.path().join(STORE_REL)).unwrap();
    assert!(report.equal, "{report:?}");
    let output = account_at(&migrated, NOW_A);
    let kr = &output.data["markets"]["KR"]["realized"];
    assert_eq!(kr["periods"], Value::Null);
    assert!(
        kr["blank_reason"]
            .as_str()
            .unwrap()
            .contains("기록되지 않음"),
        "{kr}"
    );
}

/// The page follows the store: a commit by the writer is read on the next
/// poll (`PRAGMA data_version`), nothing else is re-read.
#[test]
fn a_commit_is_read_on_the_next_poll() {
    let repo = toss_repo();
    let mut reader = TossReader::new(repo.path());
    reader.poll();
    let before = account_toss::account(&reader, &NameIndex::default(), micros(NOW_A));
    let mut store = stock_broker_view::store::Store::open(&repo.path().join(STORE_REL)).unwrap();
    let mut row = orders()[0].clone();
    row["order_id"] = json!("o9");
    row["filled_at"] = json!("2026-09-25T14:30:00+09:00");
    store.upsert_orders(&[row], micros(NOW_A)).unwrap();
    reader.poll();
    let after = account_toss::account(&reader, &NameIndex::default(), micros(NOW_A));
    assert_eq!(before.data["fills_total_count"], 9);
    assert_eq!(after.data["fills_total_count"], 10);
    assert_eq!(after.data["fills"][0]["order_id"], "o9");
}

// ── the system page ─────────────────────────────────────────────────────────

fn kr_row(instrument: &str, day: &str, close: i64) -> BarRow {
    let open = micros(&format!("{day}T00:00:00Z")) * 1_000; // 09:00 KST
    let received = open + 7 * 3_600 * 1_000_000_000 + 5 * 60 * 1_000_000_000;
    BarRow {
        instrument_id: instrument.to_string(),
        market: "KR".to_string(),
        ts_ns: open,
        open: close - 100,
        high: close + 200,
        low: close - 300,
        close,
        price_scale: 0,
        volume: 1_000,
        turnover: Some(close * 1_000),
        pit_available_at_ns: received,
        quality: "HEALTHY".to_string(),
        source_id: "krx_openapi".to_string(),
        revision: 0,
        ingested_at_ns: Some(received + 1_000_000_000),
    }
}

fn system_repo() -> (Temp, Temp) {
    let repo = Temp::new("system");
    let mut writer = LakeWriter::new(repo.path().join("data/lake/canonical"), "fixture-ingest");
    writer
        .commit(&CommitUnit {
            partition: "market=KR/tf=D1/period=2026-09".to_string(),
            rows: vec![
                kr_row("KR:005930", "2026-09-23", 70_000),
                kr_row("KR:000660", "2026-09-23", 150_000),
                kr_row("KR:005930", "2026-09-24", 71_000),
            ],
            source_revisions: vec![
                "coverage:D1:2026-09-23:krx_openapi:ALL".to_string(),
                "coverage:D1:2026-09-24:krx_openapi:ALL".to_string(),
                "bar-status:D1:2026-09-24:NO_TRADE:KR:000660".to_string(),
                "bar-status:D1:2026-09-24:MISSING:KR:068270".to_string(),
            ],
        })
        .unwrap();
    let log = repo.write(
        "data/state/logs/ingest_daily/KR-2026-09-24.log",
        "2026-09-24T07:05:00Z [ingest_daily] start market=KR lake=data/lake/canonical catch_up=False\n\
         2026-09-24T07:05:01Z [ingest_daily] env-file 에서 가져온 이름: ['KIS_QUOTE_APP_KEY']\n\
         2026-09-24T07:06:10Z [ingest_daily] 2026-09-24 bars exit=0\n\
         2026-09-24T07:06:11Z [ingest_daily] done market=KR exit=0 results={\"2026-09-24\": 0}\n",
    );
    pin_mtime(&log, "2026-09-24T07:06:11Z");
    let log = repo.write(
        "data/state/logs/ingest_daily/KR-2026-09-25.log",
        "2026-09-25T05:40:00Z [ingest_daily] start market=KR lake=data/lake/canonical catch_up=False\n\
         2026-09-25T05:40:02Z [ingest_daily] token=abcdefghij 로 요청\n",
    );
    pin_mtime(&log, "2026-09-25T05:40:02Z");
    repo.json(
        "data/learning/data_completeness/KR_2026-09-24.json",
        &json!({
            "schema_version": "data_completeness.v1",
            "generated_at_utc": "2026-09-24T10:00:00+00:00",
            "market": "KR",
            "window": {"sessions_requested": 5, "sessions_observed": ["2026-09-23", "2026-09-24"],
                       "calendar_latest_session": "2026-09-24", "baseline_session": "2026-09-24"},
            "requirements": {"axis_count": 2, "axes_without_producer": ["scan.us_screener_layer"]},
            "axes": [
                {"id": "scan.universe_daily_bars", "stage": "scan", "producer": "p", "source": "pykrx archive",
                 "status": "ok", "reason": null, "fill_rate": 1.0, "attempted": 10, "filled": 10,
                 "freshness_status": "fresh", "last_seen_at": "2026-09-24", "per_date": {"2026-09-24": {}}},
                {"id": "scan.turnover", "stage": "scan", "producer": "p", "source": "krx",
                 "status": "gap", "reason": "partial_fill", "fill_rate": 0.4, "attempted": 10, "filled": 4,
                 "freshness_status": "fresh", "last_seen_at": "2026-09-24"},
            ],
            "summary": {"total_axes": 2, "ok": 1, "gaps": 1, "by_reason": {"partial_fill": 1}},
            "errors": [],
        }),
    );
    // The US report in its own folder (`US_DATA_LEARNING_DIR`); a stray US file in the KR
    // folder is not the US report.
    repo.json(
        "data/us/learning/data_completeness/US_2026-09-24.json",
        &json!({
            "schema_version": "data_completeness.v1",
            "generated_at_utc": "2026-09-24T22:00:00+00:00",
            "market": "US",
            "window": {"sessions_requested": 5, "sessions_observed": ["2026-09-23"],
                       "calendar_latest_session": "2026-09-23", "baseline_session": "2026-09-23"},
            "requirements": {"axis_count": 1, "axes_without_producer": []},
            "axes": [
                {"id": "scan.us_daily_bars", "stage": "scan", "producer": "p", "source": "kis",
                 "status": "ok", "reason": null, "fill_rate": 1.0, "attempted": 5, "filled": 5,
                 "freshness_status": "fresh", "last_seen_at": "2026-09-23"},
            ],
            "summary": {"total_axes": 1, "ok": 1, "gaps": 0, "by_reason": {}},
            "errors": [],
        }),
    );
    repo.json(
        "data/learning/data_completeness/US_2026-09-30.json",
        &json!({"schema_version": "data_completeness.v1", "market": "US", "axes": [], "stray": true}),
    );
    repo.json(
        "data/state/symbol_master/us_daily/2026-09-24.json",
        &json!({
            "schema_version": "symbols_us_daily_report.v2",
            "date": "2026-09-24", "dry_run": false, "result": "APPLIED",
            "generation_before": 5, "generation": 6,
            "counts": {"events": 3, "DELISTED": 1, "LISTED": 1, "still_listed": 2, "pending_absence": 0},
            "items": [
                {"kind": "DELISTED", "ticker": "OLDCO", "instrument": "US-000000003", "venue": "NAS",
                 "new_ticker": null, "new_venue": null, "effective": "2026-09-24", "basis": "MASSIVE",
                 "evidence": "massive:2026-09-24", "closes_window": true},
                {"kind": "LISTED", "ticker": "NEWCO", "instrument": "US-000000009", "venue": "NAS",
                 "new_ticker": null, "new_venue": null, "effective": "2026-09-24", "basis": "ROSTER",
                 "evidence": "roster:STOCK day", "closes_window": false},
            ],
            "gates": [{"id": 1, "name": "positive evidence per close", "ok": true, "detail": "1 closes"}],
            "pending_absence": [], "still_listed": ["PFDA US-000000004", "CEFB US-000000005"],
            "still_listed_delta": 0, "disagreements": [], "unresolved": [],
            "inactive_source": "lists/date=2026-09-24/inactive.parquet",
            "approval": "fixture standing approval", "closes_definition": "every listing window the day closes",
            "events_sha256": "x", "changes": []
        }),
    );
    repo.json(
        "data/state/symbol_master/us_daily/2026-09-23.json",
        &json!({"schema_version": "symbols_us_daily_report.v2", "date": "2026-09-23", "result": "GATE_HOLD",
                "counts": {"events": 0}, "gates": [], "items": [], "still_listed": []}),
    );
    // `stock-analysis pending-breaks` (the 2026-10-11 repository file's shape); a KR
    // count without its numbers is unreadable, never zero.
    repo.json(
        "data/state/break_verification/US.pending.count.json",
        &json!({
            "allow_file": "C:\\stock\\data\\state\\us_universe\\US_LIQUIDITY_FLOOR@2026-10-06.json",
            "as_of": "2026-10-10", "market": "US", "pending": 1, "pending_all_sessions": 1090,
            "flagged_by_reason": {"ACTION_NOT_IN_LEDGER": 3, "PENDING_VERIFICATION": 1090},
            "price_policy_rule": "price-policy.2026-10-10.6",
            "queue": "C:\\stock\\data\\state\\break_verification\\US.pending.parquet",
            "rule": "adjust-breaks.2026-10-10.2", "series": 6259, "since": null, "verdict_rows": 93,
            "verdicts_applied": {"DATA_ERROR": 1, "OTHER_ACTION": 3, "REAL_MOVE": 59},
        }),
    );
    repo.json(
        "data/state/break_verification/KR.pending.count.json",
        &json!({"market": "KR", "as_of": "2026-10-10"}),
    );
    repo.json(
        "data/state/active_runtime.json",
        &json!({
            "schema": "active_runtime.v2", "mode": "shadow", "boot_id": "boot-7", "pid": 4242,
            "process_started_at_utc": "2026-09-20T00:00:00+00:00", "started_at_utc": "2026-09-20T00:00:01+00:00",
            "desired_state": "stopped", "expected_loops": [], "expected_threads": [], "generation": 3,
            "updated_at_utc": "2026-09-24T12:00:00+00:00", "identity": {},
        }),
    );
    repo.json(
        "data/observe/surface_snapshot.json",
        &json!({
            "schema_version": "surface_snapshot.v1",
            "generated_at_utc": "2026-09-25T05:59:00+00:00",
            "section_health": {"system": "LIVE", "positions": "STALE", "candidates": "BROKEN"},
            "system": {"health": "LIVE", "as_of": "2026-09-25T05:59:00+00:00", "blank_reason": null},
            "positions": {"health": "STALE", "as_of": "2026-09-24T07:00:00+00:00", "blank_reason": "원장 낡음"},
            "candidates": {"health": "BROKEN", "as_of": "어제", "error_code": "SECTION_BROKEN", "blank_reason": null},
        }),
    );
    // The retired legacy runner's record and log are no source any more: written here, never
    // read (2026-10-26).
    repo.write(
        "logs/trade_runner.log",
        "2026-09-25 14:00:00 INFO legacy tick",
    );
    let discord_log = repo.write(
        "logs/discord_bot.log",
        &(0..260)
            .map(|n| {
                format!(
                    "2026-09-25 14:{:02}:00 INFO tick {n} appkey=SECRETVALUE1 price=71000",
                    n % 60
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
    );
    pin_mtime(&discord_log, "2026-09-25T05:59:59Z");

    let state = Temp::new("system-state");
    let now_ns = micros(NOW_A) * 1_000;
    state.json(
        "health/stockctl.json",
        &json!({
            "pid": 5150, "start_time_ns": now_ns - 3_600_000_000_000, "started_at_ns": now_ns - 3_600_000_000_000,
            "observed_at_ns": now_ns - 1_000_000_000, "phase": "SERVING", "state_dir": state.path(),
            "health_stale_after_ms": 5_000, "legacy_daemon_detected": false,
            "legacy_autostart_detected": false, "legacy_scan_incomplete": false,
            "legacy": {"daemons": [], "candidates": [], "autostart": [], "autostart_dirs": [],
                       "attested": {"status": "MATCHED", "path": "C:/stock/state/legacy_attestation.v1.json",
                                    "attested_at_ns": now_ns - 86_400_000_000_000, "files": 63},
                       "errors": []},
            "services": ["STOCK_RUNTIME", "STOCK_EXECD", "STOCK_SURFACE", "STOCK_STREAM"], "fault": null,
        }),
    );
    // Batch jobs' last runs (FIX-1025 E14): one finished, one still running, one broken.
    state.json(
        "health/jobs/STOCK Data ingest_daily KR.json",
        &json!({"schema_version": "job_run.v1", "task": "STOCK Data ingest_daily KR",
                "label": "국장 일봉 적재", "started_at": "2026-09-25T07:00:00+09:00",
                "finished_at": "2026-09-25T07:04:30+09:00", "exit_code": 0}),
    );
    state.json(
        "health/jobs/STOCK Data desk_sections.json",
        &json!({"schema_version": "job_run.v1", "task": "STOCK Data desk_sections",
                "label": "데스크 구획 갱신", "started_at": "2026-09-25T14:55:00+09:00",
                "finished_at": null, "exit_code": null}),
    );
    state.write(
        "health/jobs/STOCK Data broken.json",
        "{\"schema_version\": \"job_run.v1\"",
    );
    state.json(
        "health/stock-stream.json",
        &json!({
            "service": "STOCK_STREAM",
            "supervisor": {"supervisor_pid": 5150, "pid": 5155, "running": true, "restarts": 0,
                           "started_at_ns": now_ns - 3_000_000_000_000, "last_snapshot_ns": now_ns - 2_000_000_000,
                           "observed_at_ns": now_ns - 1_000_000_000, "health_stale": false, "drain_observed": false,
                           "unrecognised_output": 0, "start_time_ns": now_ns - 3_000_000_000_000,
                           "exit_code": null, "fault": null},
            "snapshot": {
                "service": "STOCK_STREAM", "lifecycle_state": "STARTING", "readiness_declared": false,
                "execution_connected": false, "broker_write_capable": false, "collector_state": "IDLE",
                "markets": ["KR", "US"], "session": null,
                "next_session": {"market": "KR", "date": "2026-09-28"},
                "overlapping_session": null, "calendar_unknown": [], "demand": {"instruments": 25},
                "hot": null, "wire": {"state": "DISCONNECTED"}, "rows_committed": 0,
                "quote_rows_committed": 0, "fault": null,
            },
        }),
    );
    (repo, state)
}

fn system_outputs(repo: &Temp, state: &Temp) -> (ModelOutput, ModelOutput) {
    let now = micros(NOW_A);
    let mut importer = Importer::new(repo.path());
    importer.poll_at(now);
    let config = RuntimeConfig {
        state_dirs: vec![state.path().to_path_buf()],
        shadow_configs: Vec::new(),
    };
    let read = RuntimeRead::poll(&config, now);
    let mut reader = SystemReader::new(repo.path());
    reader.poll(now);
    (
        system_ext::data_health(&reader, &importer, &read),
        system_ext::log_tail(&reader),
    )
}

/// The lake's commit instant is the writer's wall clock.
fn pin_commit(value: &mut Value) {
    if let Some(markets) = value.pointer_mut("/data/lake/markets") {
        for market in markets.as_object_mut().unwrap().values_mut() {
            if market["committed_at"].is_string() {
                market["committed_at"] = json!("<commit instant>");
            }
        }
    }
}

#[test]
fn golden_data_health_and_log_tail() {
    let (repo, state) = system_repo();
    let (data, logs) = system_outputs(&repo, &state);
    let mut value = output_json(&data, Some(state.path()));
    pin_commit(&mut value);
    golden("data_health_now_a", &value);
    golden("log_tail_now_a", &output_json(&logs, None));
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&data.data);
    assert!(
        unreasoned.is_empty(),
        "data_health: null without a reason at {unreasoned:?}"
    );

    let d = &data.data;
    // Batch jobs (FIX-1025 E14): records in name order, each state as the wrapper wrote it.
    let jobs: Vec<(&str, &str)> = d["jobs"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["status"].as_str().unwrap(),
                row["state"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(
        jobs,
        [("UNREADABLE", ""), ("OK", "RUNNING"), ("OK", "SUCCEEDED")]
    );
    assert_eq!(d["jobs"]["dirs"][0]["status"], "OK");
    let kr = &d["lake"]["markets"]["KR"];
    assert_eq!(kr["latest_date"], "2026-09-24");
    assert_eq!(kr["latest_instruments"], 1);
    assert_eq!(kr["coverage"][0]["date"], "2026-09-24");
    assert_eq!(kr["coverage"][0]["no_trade"], 1);
    assert_eq!(kr["coverage"][0]["missing"], 1);
    assert_eq!(d["lake"]["markets"]["US"]["status"], "MISSING");
    assert_eq!(
        d["lake"]["freshness"],
        Value::Null,
        "the runner judges D1 freshness"
    );
    let ingest = &d["ingest"]["markets"]["KR"];
    assert_eq!(ingest["latest_file"], "KR-2026-09-25.log");
    assert_eq!(ingest["unfinished"], true);
    assert_eq!(
        ingest["last_line"], "[ingest_daily] token=*** 로 요청",
        "masked"
    );
    assert!(d["ingest"]["markets"]["US"]["blank_reason"].is_string());
    let daily = &d["symbol_master_daily"];
    assert_eq!(daily["latest"]["file"], "2026-09-24.json", "the newest day");
    assert_eq!(daily["latest"]["report"]["result"], "APPLIED");
    assert_eq!(daily["latest"]["report"]["items"][0]["basis"], "MASSIVE");
    assert_eq!(
        daily["latest"]["report"]["still_listed"], 2,
        "names become their count"
    );
    assert_eq!(daily["recent"][1]["result"], "GATE_HOLD", "newest first");
    let breaks = &d["break_verification"]["markets"];
    assert_eq!(
        breaks["US"]["queue_pending"], 1,
        "the runner-universe queue"
    );
    assert_eq!(
        breaks["US"]["queue_universe"], "US_LIQUIDITY_FLOOR@2026-10-06.json",
        "which universe the queue is"
    );
    assert_eq!(breaks["US"]["all_pending"], 1090, "every lane");
    assert_eq!(breaks["US"]["as_of"], "2026-10-10");
    assert_eq!(breaks["US"]["flagged_by_reason"]["ACTION_NOT_IN_LEDGER"], 3);
    assert_eq!(breaks["US"]["verdicts_applied"]["REAL_MOVE"], 59);
    assert_eq!(
        breaks["KR"]["queue_pending"],
        Value::Null,
        "never read as zero"
    );
    assert!(breaks["KR"]["blank_reason"].is_string());
    assert_eq!(d["collector"]["rows"][0]["collector_state"], "IDLE");
    assert_eq!(d["authority"]["fence"], "PYTHON_LEGACY");
    assert_eq!(
        d["authority"]["supervisors"][0]["attestation"],
        "matched(63)"
    );
    // Problems first, then LIVE. The fixture's stale `positions` and the damaged `candidates`
    // the export still lists are retired sections — no section any more: no row, not counted
    // (lead tri2 2026-10-18, FIX-1021 B6, `desk_projection::RETIRED`).
    let rows = d["sections"]["rows"].as_array().unwrap();
    let healths: Vec<(&str, &str)> = rows
        .iter()
        .map(|r| (r["name"].as_str().unwrap(), r["health"].as_str().unwrap()))
        .collect();
    assert_eq!(healths, [("system", "LIVE")]);
    assert_eq!(d["sections"]["counts"], json!({"LIVE": 1}));
    assert_eq!(
        d["completeness"]["markets"]["KR"]["report"]["axes"][1]["reason"],
        "partial_fill"
    );
    // US from its own folder, not the stray newer file in the KR folder.
    let us = &d["completeness"]["markets"]["US"];
    assert_eq!(us["file"], "US_2026-09-24.json");
    assert_eq!(us["dir"], system_ext::COMPLETENESS_US_REL);
    assert_eq!(us["report"]["axes"][0]["id"], "scan.us_daily_bars");
    assert_eq!(
        d["completeness"]["markets"]["KR"]["dir"],
        system_ext::COMPLETENESS_REL
    );

    // The retired legacy runner: no log tail, no authority record, no source line.
    assert!(d["authority"].get("legacy_manifest").is_none());
    let ids: Vec<&str> = logs.data["logs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|log| log["id"].as_str())
        .collect();
    assert!(!ids.contains(&"trade_runner"), "{ids:?}");
    let names: Vec<&str> = data
        .files
        .iter()
        .chain(&logs.files)
        .map(|file| file.name)
        .collect();
    assert!(
        !names.contains(&"legacy_runtime_manifest") && !names.contains(&"trade_runner_log"),
        "{names:?}"
    );
    let discord = &logs.data["logs"][0];
    assert_eq!(discord["id"], "discord_bot");
    let lines = discord["lines"].as_array().unwrap();
    assert_eq!(lines.len(), system_ext::TAIL_LINES);
    assert!(
        lines
            .iter()
            .all(|line| line.as_str().unwrap().contains("appkey=***"))
    );
    assert!(
        lines
            .iter()
            .all(|line| !line.as_str().unwrap().contains("SECRETVALUE1"))
    );
}

#[test]
fn a_rust_authority_artifact_fences_the_legacy_path() {
    let (repo, state) = system_repo();
    repo.write(
        "data/state/rust-authority.v1",
        "stockbot.rust-authority.v1\nNO_PYTHON_FALLBACK\nstate_directory=C:/stock/state\n",
    );
    let (data, _) = system_outputs(&repo, &state);
    let authority = &data.data["authority"];
    assert_eq!(authority["fence"], "RUST");
    assert_eq!(authority["rust_marker"]["valid"], true);
    assert_eq!(
        authority["rust_marker"]["state_directory"],
        "C:/stock/state"
    );
}

// ── routes ──────────────────────────────────────────────────────────────────

mod http {
    use std::net::SocketAddr;
    use std::time::Duration;

    use serde_json::Value;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    /// `GET path` with `Connection: close` → `(status, body JSON)` (bodies
    /// under 1 KB are sent uncompressed without `Accept-Encoding`).
    pub async fn get(addr: SocketAddr, path: &str) -> (u16, Value) {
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
        let status = head
            .split(' ')
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap();
        let mut body = raw[split + 4..].to_vec();
        if head
            .to_ascii_lowercase()
            .contains("transfer-encoding: chunked")
        {
            let mut out = Vec::new();
            let mut data = &body[..];
            loop {
                let end = data.windows(2).position(|w| w == b"\r\n").unwrap();
                let size =
                    usize::from_str_radix(std::str::from_utf8(&data[..end]).unwrap().trim(), 16)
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
}

async fn serve(root: &Path, runtime: RuntimeConfig) -> stock_host::surface_http::Running {
    stock_host::surface_http::start(stock_host::surface_http::ServeConfig {
        bind: stock_host::surface_http::parse_bind("127.0.0.1:0").unwrap(),
        repo_root: root.to_path_buf(),
        assets: root.join("ui/desk/dist"),
        poll: Duration::from_millis(100),
        runtime,
    })
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_stage6_routes_answer_and_an_unconfigured_stack_is_503() {
    let repo = toss_repo();
    let running = serve(repo.path(), RuntimeConfig::default()).await;
    let addr = running.addr;
    let (status, body) = http::get(addr, "/api/v1/account").await;
    assert_eq!(status, 200);
    assert_eq!(body["schema"], "ui.account.v1");
    assert_eq!(body["source"]["kind"], "LEGACY_IMPORT");
    let (status, body) = http::get(addr, "/api/v1/system/data").await;
    assert_eq!(
        (status, body["schema"].as_str()),
        (200, Some("ui.data_health.v1"))
    );
    let (status, body) = http::get(addr, "/api/v1/system/logs").await;
    assert_eq!(
        (status, body["schema"].as_str()),
        (200, Some("ui.log_tail.v1"))
    );
    let (status, body) = http::get(addr, "/api/v1/stack/health").await;
    assert_eq!(status, 503, "no deployment named is never green: {body}");
    assert_eq!(body["ok"], false);
    assert!(body["reason"].as_str().unwrap().contains("--runtime-state"));
    running.stop().await.unwrap();
}

/// `GET /api/v1/stack/health` is `stockctl health`'s verdict: 200 only while
/// every supervised child serves; a child draining, a stale supervisor
/// document or a missing one is 503. The supervisor record is this test
/// process's own (`Lock::acquire`), so its liveness is real — Windows only,
/// like every process-identity path.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stack_health_is_200_only_while_every_child_serves() {
    use stock_host::supervisor::lock::Lock;

    let repo = Temp::new("stack-repo");
    let state = Temp::new("stack-state");
    let now_ns = || {
        i64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        )
        .unwrap()
    };
    let (lock, _) = Lock::acquire(state.path(), now_ns()).unwrap();
    let publish = |name: &str, body: &Value| {
        state.json(&format!("health/{name}"), body);
    };
    let supervisor = |observed_at_ns: i64| {
        json!({
            "pid": std::process::id(), "start_time_ns": lock.record().start_time_ns,
            "started_at_ns": observed_at_ns, "observed_at_ns": observed_at_ns, "phase": "SERVING",
            "state_dir": state.path(), "health_stale_after_ms": 60_000,
            "legacy_daemon_detected": false, "legacy_autostart_detected": false,
            "legacy_scan_incomplete": false, "legacy": {"attested": {"status": "NOT_NEEDED", "files": 0}},
            "services": ["STOCK_RUNTIME", "STOCK_EXECD", "STOCK_SURFACE", "STOCK_STREAM"], "fault": null,
        })
    };
    let child = |service: &str, snapshot: Value| {
        json!({
            "service": service,
            "supervisor": {"running": true, "health_stale": false, "restarts": 0,
                           "observed_at_ns": now_ns(), "fault": null},
            "snapshot": snapshot,
        })
    };
    let green = || {
        publish("stockctl.json", &supervisor(now_ns()));
        publish(
            "stock-runtime.json",
            &child(
                "STOCK_RUNTIME",
                json!({"lifecycle_state": "RECOVERING", "execution_connected": true}),
            ),
        );
        publish(
            "stock-execd.json",
            &child(
                "STOCK_EXECD",
                json!({"lifecycle_state": "STARTING", "execution_connected": true}),
            ),
        );
        publish(
            "stock-surface.json",
            &child(
                "STOCK_SURFACE",
                json!({"lifecycle_state": "STARTING", "execution_connected": false}),
            ),
        );
        publish(
            "stock-stream.json",
            &child(
                "STOCK_STREAM",
                json!({"lifecycle_state": "STARTING", "execution_connected": false, "collector_state": "IDLE"}),
            ),
        );
    };
    let config = RuntimeConfig {
        state_dirs: vec![state.path().to_path_buf()],
        shadow_configs: Vec::new(),
    };
    let running = serve(repo.path(), config).await;
    let addr = running.addr;
    let projection = |status: u16, body: &Value| {
        json!({
            "http": status,
            "ok": body["ok"],
            "rows": body["deployments"][0]["rows"].as_array().unwrap().iter()
                .map(|row| json!([row["document"], row["status"]])).collect::<Vec<_>>(),
        })
    };
    let mut cases = serde_json::Map::new();

    green();
    let (status, body) = http::get(addr, "/api/v1/stack/health").await;
    assert_eq!(status, 200, "{body:#}");
    cases.insert("serving".into(), projection(status, &body));

    publish(
        "stock-runtime.json",
        &child(
            "STOCK_RUNTIME",
            json!({"lifecycle_state": "DRAINING", "execution_connected": true}),
        ),
    );
    let (status, body) = http::get(addr, "/api/v1/stack/health").await;
    assert_eq!(status, 503, "{body:#}");
    assert!(
        body["reason"]
            .as_str()
            .unwrap()
            .contains("stock-runtime.json DRAINING")
    );
    cases.insert("runtime_draining".into(), projection(status, &body));

    green();
    publish("stockctl.json", &supervisor(now_ns() - 120_000_000_000));
    let (status, body) = http::get(addr, "/api/v1/stack/health").await;
    assert_eq!(status, 503, "{body:#}");
    cases.insert("supervisor_stale".into(), projection(status, &body));

    green();
    fs::remove_file(state.path().join("health/stock-stream.json")).unwrap();
    let (status, body) = http::get(addr, "/api/v1/stack/health").await;
    assert_eq!(status, 503, "a missing document is never a pass: {body:#}");
    cases.insert("collector_missing".into(), projection(status, &body));

    // Execd's driver failing tick after tick (lead 46 2026-10-13): red even
    // while its lifecycle reads as serving.
    green();
    publish(
        "stock-execd.json",
        &child(
            "STOCK_EXECD",
            json!({"lifecycle_state": "STARTING", "execution_connected": true,
                   "driver_stall": {"code": "EXECUTION_TRANSPORT_FAILED", "detail": "frame of 71994 bytes exceeds 65536",
                                    "since_unix_ns": 1, "failed_ticks": 20, "stalled": true}}),
        ),
    );
    let (status, body) = http::get(addr, "/api/v1/stack/health").await;
    assert_eq!(status, 503, "{body:#}");
    assert!(
        body["reason"]
            .as_str()
            .unwrap()
            .contains("stock-execd.json DRIVER_STALLED"),
        "{body:#}"
    );
    cases.insert("execd_driver_stalled".into(), projection(status, &body));

    // The adopted live execd not up (b3ebd4b07: stockctl health's UNAVAILABLE row, its report not ok) is
    // not a stack failure on the desk (lead 2026-10-14): alone it stays 200 and says so; with any
    // other child down it is 503 for that child, never hidden behind the live one.
    green();
    let mut with_live = supervisor(now_ns());
    with_live["services"]
        .as_array_mut()
        .unwrap()
        .push(json!("STOCK_EXECD_LIVE"));
    publish("stockctl.json", &with_live);
    publish(
        "stock-execd-live.json",
        &json!({
            "service": "STOCK_EXECD_LIVE",
            "supervisor": {"running": false, "health_stale": false, "restarts": 0,
                           "observed_at_ns": now_ns(),
                           "fault": "LIVE_EXECD_NOT_ADOPTED: no control pipe within 30000 ms",
                           "adopted": {"task": "STOCK-Live-execd", "control_connected": false,
                                       "status_file_age_ms": null}},
            "snapshot": null,
        }),
    );
    let (status, body) = http::get(addr, "/api/v1/stack/health").await;
    assert_eq!(
        status, 200,
        "the live execd alone is not a stack failure: {body:#}"
    );
    assert_eq!(
        body["deployments"][0]["live_execd"]["status"], "UNAVAILABLE",
        "{body:#}"
    );
    assert!(
        body["deployments"][0]["live_execd"]["detail"]
            .as_str()
            .unwrap()
            .contains("LIVE_EXECD_NOT_ADOPTED"),
        "{body:#}"
    );
    cases.insert("live_execd_unavailable".into(), projection(status, &body));
    publish(
        "stock-runtime.json",
        &child(
            "STOCK_RUNTIME",
            json!({"lifecycle_state": "DRAINING", "execution_connected": true}),
        ),
    );
    let (status, body) = http::get(addr, "/api/v1/stack/health").await;
    assert_eq!(status, 503, "{body:#}");
    let reason = body["reason"].as_str().unwrap();
    assert!(reason.contains("stock-runtime.json DRAINING"), "{body:#}");
    assert!(!reason.contains("stock-execd-live.json"), "{body:#}");
    cases.insert(
        "live_execd_unavailable_runtime_draining".into(),
        projection(status, &body),
    );

    golden("stack_health_cases", &Value::Object(cases));
    running.stop().await.unwrap();
    lock.release().unwrap();
}
