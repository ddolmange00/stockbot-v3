//! Two whole cycles over a scripted Toss (no socket): the committed rows are
//! the Python producer's for the same responses, the follow-up opens and
//! scales the entry reviews, queues the analysis jobs, writes the day's
//! samples, the order limits are read beside the snapshot (commissions and
//! price limits once a KST day, the sellable quantity every sync), and nothing
//! but the allowlisted calls is ever made.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};
use stock_broker_view::client::{HttpFailure, HttpResponse, TossClient, Transport};
use stock_broker_view::service::{Paths, Service};
use stock_broker_view::store::{Reader, Store};

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/python_parity.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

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

/// Writes a credential file as the operator must: `env::load` refuses one whose mode is not
/// 0600 on Unix (`read_private`), and `std::fs::write` leaves the umask's mode.
fn write_private(path: &Path, contents: &str) {
    std::fs::write(path, contents).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}

#[derive(Clone)]
struct Scripted {
    fixture: Rc<Value>,
    sync: Rc<Cell<usize>>,
    calls: Rc<RefCell<Vec<(String, String)>>>,
    /// The closed-order history answers 500 (every other read succeeds).
    fail_history: Rc<Cell<bool>>,
}

fn ok(body: &Value) -> Result<HttpResponse, HttpFailure> {
    Ok(HttpResponse {
        status: 200,
        headers: HashMap::new(),
        body: serde_json::to_vec(body).unwrap(),
    })
}

impl Transport for Scripted {
    async fn get(
        &self,
        url: &str,
        headers: &[(&str, String)],
    ) -> Result<HttpResponse, HttpFailure> {
        self.calls
            .borrow_mut()
            .push(("GET".into(), url.to_string()));
        assert!(
            headers
                .iter()
                .any(|(k, v)| *k == "Authorization" && v == "Bearer tok"),
            "every read carries the bearer token"
        );
        let sync = &self.fixture["syncs"][self.sync.get()];
        let path = url.trim_start_matches("https://toss.test");
        match path {
            "/api/v1/accounts" => ok(&self.fixture["accounts"]),
            "/api/v1/holdings" => ok(&sync["holdings"]),
            "/api/v1/buying-power?currency=KRW" => {
                ok(&json!({"result": {"cashBuyingPower": sync["buying_power"]["KRW"]}}))
            }
            "/api/v1/buying-power?currency=USD" => {
                ok(&json!({"result": {"cashBuyingPower": sync["buying_power"]["USD"]}}))
            }
            "/api/v1/orders?status=OPEN&limit=100" => {
                ok(&json!({"result": {"orders": [], "hasNext": false}}))
            }
            "/api/v1/orders?status=CLOSED&limit=100" if self.fail_history.get() => {
                Ok(HttpResponse {
                    status: 500,
                    headers: HashMap::new(),
                    body: b"{}".to_vec(),
                })
            }
            "/api/v1/orders?status=CLOSED&limit=100" => ok(&json!({"result": {
                "orders": [self.fixture["orders"][0]["raw"]], "hasNext": true, "nextCursor": "c2"}})),
            "/api/v1/orders?status=CLOSED&limit=100&cursor=c2" => ok(&json!({"result": {
                "orders": [self.fixture["orders"][1]["raw"]], "hasNext": false}})),
            // The order limits (the spec's examples' shapes).
            "/api/v1/commissions" => ok(&json!({"result": [
                {"marketCountry": "KR", "commissionRate": "0.00015", "startDate": "2026-01-01", "endDate": null},
                {"marketCountry": "US", "commissionRate": "0.001", "startDate": null, "endDate": null},
            ]})),
            other if other.starts_with("/api/v1/sellable-quantity?symbol=") => {
                assert!(
                    headers.iter().any(|(k, _)| *k == "X-Tossinvest-Account"),
                    "the sellable quantity is the account's"
                );
                ok(&json!({"result": {"sellableQuantity": "7"}}))
            }
            // The spec's example (`usdToKrwUp`) — its window is March 2026: stale against the fixture's run.
            "/api/v1/exchange-rate?baseCurrency=USD&quoteCurrency=KRW" => {
                assert!(
                    !headers.iter().any(|(k, _)| *k == "X-Tossinvest-Account"),
                    "the exchange rate is not the account's"
                );
                ok(
                    &json!({"result": {"baseCurrency": "USD", "quoteCurrency": "KRW", "rate": "1380.5",
                    "midRate": "1375", "basisPoint": "40", "rateChangeType": "UP",
                    "validFrom": "2026-03-25T09:30:00+09:00", "validUntil": "2026-03-25T09:31:00+09:00"}}),
                )
            }
            "/api/v1/price-limits?symbol=AAPL" => ok(&json!({"result": {
                "timestamp": "2026-10-14T09:00:00-04:00", "upperLimitPrice": null,
                "lowerLimitPrice": null, "currency": "USD"}})),
            other if other.starts_with("/api/v1/price-limits?symbol=") => {
                assert!(
                    !headers.iter().any(|(k, _)| *k == "X-Tossinvest-Account"),
                    "a price limit is no account's"
                );
                ok(&json!({"result": {
                    "timestamp": "2026-10-14T09:00:00+09:00", "upperLimitPrice": "91000",
                    "lowerLimitPrice": "49000", "currency": "KRW"}}))
            }
            other => panic!("unexpected read {other}"),
        }
    }

    async fn post_form(&self, url: &str, body: String) -> Result<HttpResponse, HttpFailure> {
        self.calls
            .borrow_mut()
            .push(("POST".into(), url.to_string()));
        assert_eq!(url, "https://toss.test/oauth2/token");
        assert!(body.starts_with("grant_type=client_credentials&client_id="));
        ok(&json!({"access_token": "tok", "token_type": "Bearer", "expires_in": 3600}))
    }
}

#[test]
fn two_cycles_commit_the_python_rows_and_run_the_follow_up() {
    let f = Rc::new(fixture());
    let temp = Temp::new("cycle");
    let env_file = temp.0.join("toss.env");
    let salt_file = temp.0.join("toss.salt");
    write_private(&env_file, "TOSS_CLIENT_ID=id\nTOSS_CLIENT_SECRET=secret\n");
    write_private(&salt_file, &format!("{}\n", f["salt"].as_str().unwrap()));
    let credentials = stock_broker_view::env::load(&env_file, &salt_file).unwrap();
    let repo = temp.0.join("repo");
    let paths = Paths {
        repo_root: repo.clone(),
    };
    let transport = Scripted {
        fixture: Rc::clone(&f),
        sync: Rc::new(Cell::new(0)),
        calls: Rc::new(RefCell::new(Vec::new())),
        fail_history: Rc::new(Cell::new(false)),
    };
    let client = TossClient::new(
        transport.clone(),
        "https://toss.test",
        credentials.client_id.clone(),
        credentials.client_secret.clone(),
    );
    let store = Store::open(&paths.store()).unwrap();
    let mut service = Service::new(store, client, &credentials, 1, paths.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    let first = runtime.block_on(service.cycle());
    assert_eq!(first.status, "SUCCEEDED", "{first:?}");
    assert_eq!(first.events, 3);
    assert_eq!(first.orders_upserted, Some(2));
    let follow = first.follow_up.as_ref().unwrap();
    assert_eq!(follow.status, "APPLIED", "{follow:?}");
    assert_eq!((follow.reviews_updated, follow.analysis_jobs), (3, 3));
    assert_eq!(
        follow.capital["status"], "FX_UNUSABLE",
        "the broker's rate is from March (the spec example): stale, no KRW NAV"
    );
    assert_eq!(
        first.snapshot_id.as_deref(),
        f["syncs"][0]["expected_snapshot"]["snapshot_id"].as_str(),
        "the Python snapshot identity"
    );
    transport.sync.set(1);
    let second = runtime.block_on(service.cycle());
    assert_eq!(second.status, "SUCCEEDED", "{second:?}");
    assert_eq!(
        second.snapshot_id.as_deref(),
        f["syncs"][1]["expected_snapshot"]["snapshot_id"].as_str()
    );
    assert_eq!(second.events, 3, "CLOSED, INCREASED, AVG_PRICE_CHANGED");

    // Only the token POST and allowlisted GETs; no order endpoint besides history.
    for (method, url) in transport.calls.borrow().iter() {
        assert!(
            (method == "POST" && url.ends_with("/oauth2/token"))
                || (method == "GET"
                    && (url.contains("/api/v1/accounts")
                        || url.contains("/api/v1/holdings")
                        || url.contains("/api/v1/buying-power")
                        || url.contains("/api/v1/orders?status=")
                        || url.contains("/api/v1/sellable-quantity?symbol=")
                        || url.contains("/api/v1/commissions")
                        || url.contains("/api/v1/price-limits?symbol=")
                        || url
                            .contains("/api/v1/exchange-rate?baseCurrency=USD&quoteCurrency=KRW"))),
            "{method} {url}"
        );
    }
    // Commissions and price limits are read once a KST day (both cycles ran today); the
    // sellable quantity every sync.
    let count = |needle: &str| {
        transport
            .calls
            .borrow()
            .iter()
            .filter(|(_, url)| url.contains(needle))
            .count()
    };
    assert_eq!(count("/api/v1/commissions"), 1);
    let limit_reads: std::collections::BTreeSet<String> = transport
        .calls
        .borrow()
        .iter()
        .filter(|(_, url)| url.contains("/api/v1/price-limits?symbol="))
        .map(|(_, url)| url.clone())
        .collect();
    assert_eq!(
        limit_reads.len(),
        count("/api/v1/price-limits?symbol="),
        "one price-limit read per symbol per day"
    );
    assert!(count("/api/v1/sellable-quantity?symbol=") > limit_reads.len());
    let token_posts = transport
        .calls
        .borrow()
        .iter()
        .filter(|(m, _)| m == "POST")
        .count();
    assert_eq!(token_posts, 1, "the token is cached across cycles");

    // What the desk reads.
    let mut reader = Reader::open(&paths.store()).unwrap().unwrap();
    let (limits, _) = reader.order_limits().unwrap().expect("the limits row");
    assert_eq!(limits["schema"], "toss_order_limits.v1");
    assert_eq!(limits["stopped"], Value::Null);
    assert_eq!(limits["commissions"]["rows"][0]["market"], "KR");
    assert_eq!(limits["commissions"]["rows"][0]["rate"], "0.00015");
    let held = limits["symbols"].as_object().unwrap();
    assert!(!held.is_empty());
    for (symbol, entry) in held {
        assert_eq!(entry["sellable_quantity"], "7", "{symbol}");
        if symbol == "AAPL" {
            assert_eq!(
                entry["price_limit"]["upper"],
                Value::Null,
                "US has no limit"
            );
        } else {
            assert_eq!(entry["price_limit"]["upper"], "91000", "{symbol}");
            assert_eq!(entry["price_limit"]["currency"], "KRW");
        }
    }
    let read = reader.read().unwrap();
    // The account the snapshot was read from, as its fingerprint only (accountSeq 1 —
    // `stock_broker_toss::model::account_fingerprint`, the function the live execd calls too).
    assert_eq!(
        read.account_fingerprint.as_deref(),
        Some("6b86b273ff34fce1")
    );
    let (snapshot, _) = read.snapshot.unwrap();
    let mut expected = f["syncs"][1]["expected_snapshot"].clone();
    expected["observed_at"] = snapshot["observed_at"].clone();
    assert_eq!(
        snapshot, expected,
        "the second snapshot, the wall clock aside"
    );
    assert_eq!(read.orders.rows.len(), 2);
    assert_eq!(read.orders.rows[0].1, f["orders"][0]["expected"]);
    assert_eq!(read.reviews.rows.len(), 3);
    let samsung = read
        .reviews
        .rows
        .iter()
        .find(|(_, r)| r["symbol"] == "005930")
        .unwrap();
    assert_eq!(samsung.1["scale_in_count"], 1);
    assert_eq!(samsung.1["last_scale_in_qty"], "8");
    assert_eq!(samsung.1["entry_qty"], "5");
    assert_eq!(
        samsung.1["entry_style"], "UNKNOWN",
        "no analysis in this repo"
    );
    let apple = read
        .reviews
        .rows
        .iter()
        .find(|(_, r)| r["symbol"] == "AAPL")
        .unwrap();
    assert_eq!(apple.1["market"], "US");
    assert_eq!(
        read.pnl.rows.len(),
        1,
        "both cycles ran today: one sample per KST day"
    );
    assert_eq!(read.capital.rows.len(), 1);
    let jobs: Vec<Value> = std::fs::read_dir(repo.join("data/state/analysis_jobs"))
        .unwrap()
        .map(|e| serde_json::from_slice(&std::fs::read(e.unwrap().path()).unwrap()).unwrap())
        .collect();
    assert_eq!(jobs.len(), 3);
    assert!(
        jobs.iter()
            .all(|j| j["status"] == "PENDING" && j["actor"] == "stock-broker-view")
    );
    let mut symbols: Vec<&str> = jobs.iter().map(|j| j["symbol"].as_str().unwrap()).collect();
    symbols.sort_unstable();
    assert_eq!(symbols, ["000660", "005930", "AAPL"]);
}

/// A cycle whose order-history read fails still commits the snapshot, but the
/// capital-flow test does not run on the stale stored history (a trade it
/// missed would be booked as a deposit or withdrawal) and the store records
/// no successful history read; the next good read stamps it.
#[test]
fn a_failed_order_history_read_skips_the_flow_test_and_leaves_no_read_stamp() {
    let f = Rc::new(fixture());
    let temp = Temp::new("history-fail");
    let env_file = temp.0.join("toss.env");
    let salt_file = temp.0.join("toss.salt");
    write_private(&env_file, "TOSS_CLIENT_ID=id\nTOSS_CLIENT_SECRET=secret\n");
    write_private(&salt_file, &format!("{}\n", f["salt"].as_str().unwrap()));
    let credentials = stock_broker_view::env::load(&env_file, &salt_file).unwrap();
    let paths = Paths {
        repo_root: temp.0.join("repo"),
    };
    let transport = Scripted {
        fixture: Rc::clone(&f),
        sync: Rc::new(Cell::new(0)),
        calls: Rc::new(RefCell::new(Vec::new())),
        fail_history: Rc::new(Cell::new(true)),
    };
    let client = TossClient::new(
        transport.clone(),
        "https://toss.test",
        credentials.client_id.clone(),
        credentials.client_secret.clone(),
    );
    let store = Store::open(&paths.store()).unwrap();
    let mut service = Service::new(store, client, &credentials, 1, paths.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    let failed = runtime.block_on(service.cycle());
    assert_eq!(failed.status, "SUCCEEDED", "{failed:?}");
    assert_eq!(failed.orders_upserted, None);
    let capital = &failed.follow_up.as_ref().unwrap().capital;
    assert_eq!(capital["flow_reason"], "orders_unavailable", "{capital}");
    assert_eq!(capital["flow"], Value::Null);
    let read = Reader::open(&paths.store())
        .unwrap()
        .unwrap()
        .read()
        .unwrap();
    assert!(read.snapshot.is_some(), "the snapshot is still committed");
    assert_eq!(read.orders_pulled_us, None, "no history read succeeded");

    transport.fail_history.set(false);
    transport.sync.set(1);
    let good = runtime.block_on(service.cycle());
    assert_eq!(good.orders_upserted, Some(2), "{good:?}");
    let read = Reader::open(&paths.store())
        .unwrap()
        .unwrap()
        .read()
        .unwrap();
    let (_, snapshot_at) = read.snapshot.unwrap();
    let pulled = read.orders_pulled_us.expect("the good read is stamped");
    assert!(
        pulled >= snapshot_at,
        "the history is read after the snapshot commits"
    );
}
