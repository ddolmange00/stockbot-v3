//! The client over a scripted transport (no socket): the token is issued
//! once, shared through the cache file and replaced after a rejection; the
//! read retry rule; the request record. With `order-submit`: every write is
//! sent exactly once and every answer — the spec's error examples, transport
//! failures, odd successes — lands on its fate.

#![cfg(feature = "net")]

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Value, json};
use stock_broker_toss::client::TossClient;
use stock_broker_toss::config::TossCredentials;
use stock_broker_toss::endpoint::Operation;
use stock_broker_toss::error::{HttpFailure, TossError};
use stock_broker_toss::pacing::Spacing;
use stock_broker_toss::read::OrderFilter;
use stock_broker_toss::secret::SecretString;
use stock_broker_toss::transport::{HttpResponse, Transport};

fn fixture(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(format!("{name}.json"));
    serde_json::from_slice(&std::fs::read(&path).expect("fixture")).expect("fixture json")
}

fn entry(name: &str, status: &str, key: &str) -> Value {
    fixture(name)["responses"][status][key].clone()
}

/// The answer of a fixture entry, with its documented headers.
fn answer(status: u16, entry: &Value) -> HttpResponse {
    let headers = entry["headers"]
        .as_object()
        .map(|map| {
            map.iter()
                .map(|(k, v)| {
                    (
                        k.to_ascii_lowercase(),
                        v.as_str().unwrap_or_default().to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    HttpResponse {
        status,
        headers,
        body: if entry["body"].is_null() {
            Vec::new()
        } else {
            serde_json::to_vec(&entry["body"]).expect("body")
        },
    }
}

fn ok(body: &Value) -> HttpResponse {
    HttpResponse {
        status: 200,
        headers: HashMap::new(),
        body: serde_json::to_vec(body).expect("body"),
    }
}

fn token_reply(token: &str) -> HttpResponse {
    ok(&json!({"access_token": token, "token_type": "Bearer", "expires_in": 86_400}))
}

#[derive(Clone, Debug)]
struct Call {
    method: &'static str,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
}

impl Call {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Answers from two queues — the token endpoint's and every other call's —
/// and records every call. Clones share the queues.
#[derive(Clone, Default)]
struct Scripted {
    tokens: Rc<RefCell<VecDeque<Result<HttpResponse, HttpFailure>>>>,
    replies: Rc<RefCell<VecDeque<Result<HttpResponse, HttpFailure>>>>,
    calls: Rc<RefCell<Vec<Call>>>,
}

impl Scripted {
    fn token(&self, token: &str) -> &Scripted {
        self.tokens.borrow_mut().push_back(Ok(token_reply(token)));
        self
    }

    fn reply(&self, reply: Result<HttpResponse, HttpFailure>) -> &Scripted {
        self.replies.borrow_mut().push_back(reply);
        self
    }

    fn api_calls(&self) -> Vec<Call> {
        self.calls
            .borrow()
            .iter()
            .filter(|call| !call.url.ends_with("/oauth2/token"))
            .cloned()
            .collect()
    }

    fn token_posts(&self) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|call| call.url.ends_with("/oauth2/token"))
            .count()
    }

    fn record(
        &self,
        method: &'static str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<String>,
    ) {
        self.calls.borrow_mut().push(Call {
            method,
            url: url.to_string(),
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_string(), v.clone()))
                .collect(),
            body,
        });
    }

    fn scripted_reply(&self, what: &str) -> Result<HttpResponse, HttpFailure> {
        self.replies
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| panic!("unscripted {what}"))
    }
}

impl Transport for Scripted {
    async fn get(
        &self,
        url: &str,
        headers: &[(&str, String)],
    ) -> Result<HttpResponse, HttpFailure> {
        self.record("GET", url, headers, None);
        self.scripted_reply(url)
    }

    async fn post_form(&self, url: &str, body: String) -> Result<HttpResponse, HttpFailure> {
        assert!(body.starts_with("grant_type=client_credentials&client_id="));
        self.record("POST", url, &[], Some(body));
        self.tokens
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| panic!("unscripted token issuance"))
    }
}

#[cfg(feature = "order-submit")]
impl stock_broker_toss::transport::WriteTransport for Scripted {
    async fn post_json(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: String,
    ) -> Result<HttpResponse, HttpFailure> {
        self.record("POST", url, headers, Some(body));
        self.scripted_reply(url)
    }

    async fn delete(
        &self,
        url: &str,
        headers: &[(&str, String)],
    ) -> Result<HttpResponse, HttpFailure> {
        self.record("DELETE", url, headers, None);
        self.scripted_reply(url)
    }
}

fn credentials() -> TossCredentials {
    TossCredentials::from_secrets(
        SecretString::new("tsck_test_id").expect("id"),
        SecretString::new("s_test_secret").expect("secret"),
    )
}

/// A client over `transport`: no spacing and no issuance cooldown (the
/// default cooldown has its own test).
fn client(transport: &Scripted, cache: Option<&Path>) -> TossClient<Scripted> {
    TossClient::new(transport.clone(), credentials(), cache)
        .with_spacing(Spacing::NONE)
        .with_issue_cooldown(Duration::ZERO)
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let path = std::env::temp_dir().join(format!("sbt-net-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn one_token_for_many_reads_and_the_account_header_on_account_reads() {
    let transport = Scripted::default();
    transport.token("tok-1");
    transport
        .reply(Ok(answer(
            200,
            &entry("get_holdings", "200", "withHoldings"),
        )))
        .reply(Ok(answer(200, &entry("get_price_limit", "200", "krStock"))));
    let mut client = client(&transport, None);
    let rt = runtime();
    let holdings = rt.block_on(client.holdings(1, None)).expect("holdings");
    assert_eq!(holdings.items.len(), 2);
    let limit = rt.block_on(client.price_limit("005930")).expect("limit");
    assert_eq!(
        limit.upper_limit_price.map(|p| p.to_string()).as_deref(),
        Some("93000")
    );

    assert_eq!(transport.token_posts(), 1, "the token is held across reads");
    let token_body = transport.calls.borrow()[0].body.clone().expect("form body");
    assert_eq!(
        token_body,
        "grant_type=client_credentials&client_id=tsck_test_id&client_secret=s_test_secret"
    );
    let calls = transport.api_calls();
    assert_eq!(
        calls[0].url,
        "https://openapi.tossinvest.com/api/v1/holdings"
    );
    assert_eq!(calls[0].header("Authorization"), Some("Bearer tok-1"));
    assert_eq!(calls[0].header("X-Tossinvest-Account"), Some("1"));
    assert_eq!(
        calls[1].url,
        "https://openapi.tossinvest.com/api/v1/price-limits?symbol=005930"
    );
    assert_eq!(
        calls[1].header("X-Tossinvest-Account"),
        None,
        "market data has no account"
    );
    assert_eq!(client.writes_sent(), 0);
    let ops: Vec<Operation> = client.requests().iter().map(|r| r.operation).collect();
    assert_eq!(
        ops,
        [
            Operation::IssueOAuth2Token,
            Operation::GetHoldings,
            Operation::GetPriceLimit
        ]
    );
    assert!(
        client.requests().iter().all(|r| !r.path.contains('?')),
        "no query recorded"
    );
}

#[test]
fn a_rejected_token_is_replaced_from_the_shared_cache_before_issuing() {
    let dir = TempDir::new("cache");
    // Process A issues and writes the shared cache.
    let a = Scripted::default();
    a.token("tok-A");
    a.reply(Ok(answer(
        200,
        &entry("get_accounts", "200", "brokerageAccount"),
    )));
    let mut client_a = client(&a, Some(dir.0.as_path()));
    let rt = runtime();
    rt.block_on(client_a.accounts()).expect("accounts");
    assert_eq!(a.token_posts(), 1);
    let cache = client_a.token_cache_path().expect("cache").to_path_buf();
    assert!(cache.exists());

    // Process B reads the same file and issues nothing.
    let b = Scripted::default();
    b.reply(Ok(answer(
        200,
        &entry("get_accounts", "200", "brokerageAccount"),
    )));
    let mut client_b = client(&b, Some(dir.0.as_path()));
    rt.block_on(client_b.accounts()).expect("accounts");
    assert_eq!(b.token_posts(), 0);
    assert_eq!(
        b.api_calls()[0].header("Authorization"),
        Some("Bearer tok-A")
    );

    // A re-issues (tok-A2 in the file); B's held tok-A is revoked.
    write_token(&cache, "tok-A2");
    b.reply(Ok(answer(
        401,
        &entry("get_accounts", "401", "tokenRevoked"),
    )))
    .reply(Ok(answer(
        200,
        &entry("get_accounts", "200", "brokerageAccount"),
    )));
    rt.block_on(client_b.accounts())
        .expect("accounts after the revocation");
    assert_eq!(
        b.token_posts(),
        0,
        "the shared file had the new token: no issuance"
    );
    let calls = b.api_calls();
    assert_eq!(calls[1].header("Authorization"), Some("Bearer tok-A"));
    assert_eq!(calls[2].header("Authorization"), Some("Bearer tok-A2"));
}

#[test]
fn a_rejected_token_with_nothing_newer_is_reissued_once() {
    let transport = Scripted::default();
    transport.token("tok-1").token("tok-2");
    transport
        .reply(Ok(answer(401, &entry("get_orders", "401", "expiredToken"))))
        .reply(Ok(answer(200, &entry("get_orders", "200", "empty"))));
    let mut client = client(&transport, None);
    let rt = runtime();
    let orders = rt
        .block_on(client.open_orders(1, &OrderFilter::default()))
        .expect("orders");
    assert!(orders.is_empty());
    assert_eq!(transport.token_posts(), 2);
    let calls = transport.api_calls();
    assert_eq!(calls[1].header("Authorization"), Some("Bearer tok-2"));
    assert_eq!(
        calls[1].url,
        "https://openapi.tossinvest.com/api/v1/orders?status=OPEN"
    );
}

#[test]
fn the_default_cooldown_refuses_a_second_issuance_within_ten_seconds() {
    let transport = Scripted::default();
    transport.token("tok-1");
    transport.reply(Ok(answer(401, &entry("get_orders", "401", "tokenRevoked"))));
    let mut client =
        TossClient::new(transport.clone(), credentials(), None).with_spacing(Spacing::NONE);
    let error = runtime()
        .block_on(client.open_orders(1, &OrderFilter::default()))
        .expect_err("cooldown");
    assert!(
        matches!(error, TossError::TokenCooldown { .. }),
        "{error:?}"
    );
    assert_eq!(
        transport.token_posts(),
        1,
        "no second issuance inside the cooldown"
    );
    assert_eq!(transport.api_calls().len(), 1);
}

fn write_token(cache: &Path, value: &str) {
    let fingerprint = stock_broker_toss::auth::fingerprint(
        credentials().client_id(),
        credentials().client_secret(),
    );
    let now = stock_broker_toss::wall_clock_ns().expect("clock");
    stock_broker_toss::auth::write_cache(
        cache,
        &fingerprint,
        &stock_broker_toss::auth::AccessToken {
            value: SecretString::new(value).expect("token"),
            expires_at_ns: now + 3_600 * 1_000_000_000,
            issued_at_ns: Some(now),
        },
    )
    .expect("cache");
}

fn read_token(cache: &Path) -> Option<String> {
    let fingerprint = stock_broker_toss::auth::fingerprint(
        credentials().client_id(),
        credentials().client_secret(),
    );
    stock_broker_toss::auth::read_cache(cache, &fingerprint).map(|t| t.value.expose().to_string())
}

#[test]
fn a_waiting_process_adopts_the_token_the_lock_holder_wrote() {
    let dir = TempDir::new("contend");
    let transport = Scripted::default();
    transport.reply(Ok(answer(
        200,
        &entry("get_accounts", "200", "brokerageAccount"),
    )));
    let mut client = client(&transport, Some(dir.0.as_path()));
    let cache = client.token_cache_path().expect("cache").to_path_buf();

    // "Another process" (a thread with its own lock handle) holds the lock,
    // writes a fresh token after 300 ms, then releases.
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let holder_cache = cache.clone();
    let holder = std::thread::spawn(move || {
        let lock = stock_broker_toss::auth::try_issuance_lock(&holder_cache)
            .expect("lock file")
            .expect("free");
        held_tx.send(()).expect("signal");
        std::thread::sleep(Duration::from_millis(300));
        write_token(&holder_cache, "tok-holder");
        drop(lock);
    });
    held_rx.recv().expect("holder has the lock");
    runtime().block_on(client.accounts()).expect("accounts");
    holder.join().expect("holder");

    assert_eq!(
        transport.token_posts(),
        0,
        "waited, re-read, adopted: no issuance"
    );
    assert_eq!(
        transport.api_calls()[0].header("Authorization"),
        Some("Bearer tok-holder")
    );
    assert_eq!(client.stats().tokens_from_cache, 1);
}

#[test]
fn a_lock_held_past_the_wait_is_an_error_and_nothing_is_issued() {
    let dir = TempDir::new("busy");
    let transport = Scripted::default();
    let mut client =
        client(&transport, Some(dir.0.as_path())).with_lock_timeout(Duration::from_millis(300));
    let cache = client.token_cache_path().expect("cache").to_path_buf();
    let held = stock_broker_toss::auth::try_issuance_lock(&cache)
        .expect("lock file")
        .expect("free");
    let rt = runtime();
    let error = rt.block_on(client.accounts()).expect_err("busy");
    assert!(
        matches!(error, TossError::TokenLockBusy { .. }),
        "{error:?}"
    );
    assert_eq!(transport.token_posts(), 0, "never issues without the lock");
    assert!(transport.api_calls().is_empty());

    drop(held);
    transport.token("tok-1");
    transport.reply(Ok(answer(
        200,
        &entry("get_accounts", "200", "brokerageAccount"),
    )));
    rt.block_on(client.accounts()).expect("after the release");
    assert_eq!(transport.token_posts(), 1);
    assert_eq!(
        read_token(&cache).as_deref(),
        Some("tok-1"),
        "written for the others"
    );
}

#[test]
fn a_file_still_holding_the_rejected_token_makes_exactly_one_issuance() {
    let dir = TempDir::new("stale");
    let transport = Scripted::default();
    let mut client = client(&transport, Some(dir.0.as_path()));
    let cache = client.token_cache_path().expect("cache").to_path_buf();
    write_token(&cache, "tok-old");
    transport.token("tok-new");
    transport
        .reply(Ok(answer(
            401,
            &entry("get_accounts", "401", "invalidToken"),
        )))
        .reply(Ok(answer(
            200,
            &entry("get_accounts", "200", "brokerageAccount"),
        )));
    runtime().block_on(client.accounts()).expect("accounts");
    assert_eq!(
        transport.token_posts(),
        1,
        "the file had nothing newer: one issuance"
    );
    let calls = transport.api_calls();
    assert_eq!(calls[0].header("Authorization"), Some("Bearer tok-old"));
    assert_eq!(calls[1].header("Authorization"), Some("Bearer tok-new"));
    assert_eq!(read_token(&cache).as_deref(), Some("tok-new"));
}

#[test]
fn a_corrupt_cache_file_is_absent_and_replaced() {
    let dir = TempDir::new("corrupt");
    let transport = Scripted::default();
    let mut client = client(&transport, Some(dir.0.as_path()));
    let cache = client.token_cache_path().expect("cache").to_path_buf();
    std::fs::write(&cache, b"{\"fingerprint\":\"").expect("partial");
    transport.token("tok-1");
    transport.reply(Ok(answer(
        200,
        &entry("get_accounts", "200", "brokerageAccount"),
    )));
    runtime().block_on(client.accounts()).expect("accounts");
    assert_eq!(transport.token_posts(), 1);
    assert_eq!(read_token(&cache).as_deref(), Some("tok-1"));
}

#[test]
fn a_429_waits_in_its_bucket_and_a_persistent_one_is_rate_limited() {
    let limited = |retry_after: &str| HttpResponse {
        status: 429,
        headers: [
            ("x-ratelimit-limit", "10"),
            ("x-ratelimit-remaining", "0"),
            ("x-ratelimit-reset", "0"),
            ("retry-after", retry_after),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect(),
        body: serde_json::to_vec(&entry("get_buying_power", "429", "example")["body"])
            .expect("body"),
    };
    let transport = Scripted::default();
    transport.token("tok");
    transport
        .reply(Ok(limited("0")))
        .reply(Ok(answer(200, &entry("get_buying_power", "200", "krw"))));
    let mut client = client(&transport, None);
    let rt = runtime();
    let power = rt
        .block_on(client.buying_power(1, &stock_broker_toss::model::Currency::Krw))
        .expect("power");
    assert_eq!(power.cash_buying_power.to_string(), "5000000");
    assert_eq!(
        (client.stats().retries, client.stats().rate_limited),
        (1, 1)
    );
    assert!(
        client
            .rate_headers()
            .contains_key(&stock_broker_toss::endpoint::RateGroup::OrderInfo)
    );

    for _ in 0..3 {
        transport.reply(Ok(limited("0")));
    }
    let error = rt
        .block_on(client.buying_power(1, &stock_broker_toss::model::Currency::Usd))
        .expect_err("limited");
    assert!(
        matches!(
            error,
            TossError::RateLimited {
                retry_after_s: Some(0),
                limit: Some(10),
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(transport.api_calls().len(), 5, "1 + 1, then 3 attempts");
}

#[test]
fn a_read_retries_a_timeout_and_never_follows_a_redirect() {
    let transport = Scripted::default();
    transport.token("tok");
    transport
        .reply(Err(HttpFailure::Timeout))
        .reply(Ok(answer(
            200,
            &entry("get_commissions", "200", "standard"),
        )))
        .reply(Ok(HttpResponse {
            status: 302,
            headers: HashMap::new(),
            body: Vec::new(),
        }));
    let mut client = client(&transport, None);
    let rt = runtime();
    let commissions = rt.block_on(client.commissions(1)).expect("after one retry");
    assert_eq!(commissions.len(), 2);
    let error = rt.block_on(client.commissions(1)).expect_err("redirect");
    assert!(
        matches!(
            error,
            TossError::Redirected {
                http_status: 302,
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(transport.api_calls().len(), 3);
}

#[test]
fn the_order_history_pages_and_open_refuses_a_next_page() {
    let completed = entry("get_orders", "200", "completedWithNextPage");
    let empty = entry("get_orders", "200", "empty");
    let transport = Scripted::default();
    transport.token("tok");
    transport
        .reply(Ok(answer(200, &completed)))
        .reply(Ok(answer(200, &empty)))
        .reply(Ok(answer(200, &completed)));
    let mut client = client(&transport, None);
    let rt = runtime();
    let closed = rt
        .block_on(client.closed_orders(1, &OrderFilter::default(), 5))
        .expect("closed");
    assert_eq!(closed.len(), 1);
    let calls = transport.api_calls();
    assert_eq!(
        calls[0].url,
        "https://openapi.tossinvest.com/api/v1/orders?status=CLOSED&limit=100"
    );
    let cursor = completed["body"]["result"]["nextCursor"]
        .as_str()
        .expect("cursor");
    assert!(calls[1].url.contains("cursor=") && calls[1].url.ends_with("&limit=100"));
    assert!(calls[1].url.contains(&cursor.replace('=', "%3D")));
    let error = rt
        .block_on(client.open_orders(1, &OrderFilter::default()))
        .expect_err("OPEN with hasNext");
    assert!(matches!(error, TossError::Decode { .. }), "{error:?}");
}

#[test]
fn the_read_build_has_no_write_path() {
    // `Scripted` implements only the read trait in a build without
    // `order-submit`; the record shows no write after any read.
    let transport = Scripted::default();
    transport.token("tok");
    transport.reply(Ok(answer(200, &entry("get_order", "200", "krLimitFilled"))));
    let mut client = client(&transport, None);
    let order = runtime()
        .block_on(client.order(
            1,
            "0d5QIHjmtksbsmM-hBRAgP-ExI8iodGm9fAR5txelPfnMM8XQ_swoJdwL5RpGWMo",
        ))
        .expect("order");
    assert_eq!(order.symbol, "005930");
    assert_eq!(client.writes_sent(), 0);
    assert!(
        transport
            .calls
            .borrow()
            .iter()
            .all(|c| c.method != "DELETE")
    );
    assert_eq!(
        stock_broker_toss::ORDER_SUBMIT_COMPILED,
        cfg!(feature = "order-submit")
    );
}

#[cfg(feature = "order-submit")]
mod order_submit {
    use super::*;
    use stock_broker_toss::SubmitFate;
    use stock_broker_toss::error::AmbiguousStage;
    use stock_broker_toss::model::{MarketCountry, OrderType, Side};
    use stock_broker_toss::order::TossOrderSender;
    use stock_broker_toss::request::{ClientOrderId, NewOrder, OrderCreateRequest, OrderSize};
    use stock_broker_toss::value::TossDecimal;

    fn kr_limit_buy() -> OrderCreateRequest {
        OrderCreateRequest::new(&NewOrder {
            market: MarketCountry::Kr,
            client_order_id: ClientOrderId::new("my-order-001").expect("key"),
            symbol: "005930".to_string(),
            side: Side::Buy,
            order_type: OrderType::Limit,
            time_in_force: None,
            size: OrderSize::Quantity(TossDecimal::parse("10").expect("qty")),
            price: TossDecimal::parse("70000"),
            confirm_high_value_order: None,
        })
        .expect("request")
    }

    fn create_once(reply: Result<HttpResponse, HttpFailure>) -> (Scripted, Result<(), TossError>) {
        let transport = Scripted::default();
        transport.token("tok");
        transport.reply(reply);
        let mut client = client(&transport, None);
        let result = runtime()
            .block_on(TossOrderSender::new(&mut client).create_order(1, &kr_limit_buy()))
            .map(|_| ());
        let posts = transport
            .api_calls()
            .iter()
            .filter(|c| c.method == "POST" && c.url.ends_with("/api/v1/orders"))
            .count();
        assert_eq!(
            posts, 1,
            "a write is sent exactly once, whatever the answer"
        );
        assert_eq!(client.writes_sent(), 1);
        (transport, result)
    }

    /// HIGH-2: a same-key re-request whose deadline passed before it could
    /// leave is not sent; one inside it is sent once.
    #[test]
    fn a_re_request_past_its_deadline_is_not_sent() {
        let transport = Scripted::default();
        transport.token("tok");
        let mut client = client(&transport, None);
        let rt = runtime();
        let past = std::time::Instant::now();
        let error = rt
            .block_on(
                TossOrderSender::new(&mut client)
                    .with_deadline(Some(past))
                    .create_order(1, &kr_limit_buy()),
            )
            .expect_err("the window closed");
        assert!(
            matches!(error, TossError::ResendWindowClosed { .. }),
            "{error:?}"
        );
        assert_eq!(error.submit_fate(), SubmitFate::NotSent);
        assert_eq!(client.writes_sent(), 0, "nothing left");
        assert!(
            transport
                .api_calls()
                .iter()
                .all(|c| !c.url.ends_with("/api/v1/orders")),
            "no create reached the transport"
        );
        transport.reply(Ok(answer(200, &entry("create_order", "200", "example"))));
        let later = std::time::Instant::now() + std::time::Duration::from_secs(60);
        rt.block_on(
            TossOrderSender::new(&mut client)
                .with_deadline(Some(later))
                .create_order(1, &kr_limit_buy()),
        )
        .expect("inside the window it leaves");
        assert_eq!(client.writes_sent(), 1);
    }

    #[test]
    fn create_order_sends_the_body_with_the_account_header() {
        let (transport, result) =
            create_once(Ok(answer(200, &entry("create_order", "200", "example"))));
        result.expect("accepted");
        let call = &transport.api_calls()[0];
        assert_eq!(call.header("X-Tossinvest-Account"), Some("1"));
        assert_eq!(call.header("Authorization"), Some("Bearer tok"));
        let body: Value = serde_json::from_str(call.body.as_deref().expect("body")).expect("json");
        assert_eq!(
            body,
            fixture("create_order")["requests"]["krLimitBuy"]["body"]
        );
    }

    #[test]
    fn every_create_error_example_is_sent_once_and_lands_on_its_fate() {
        let doc = fixture("create_order");
        let mut seen = 0;
        for (status_text, entries) in doc["responses"].as_object().expect("responses") {
            let status: u16 = status_text.parse().expect("status");
            if status == 200 {
                continue;
            }
            for (key, entry) in entries.as_object().expect("entries") {
                let (_, result) = create_once(Ok(answer(status, entry)));
                let error = result.expect_err(key);
                let code = entry["body"]["error"]["code"].as_str().expect("code");
                let expected = match (status, code) {
                    (409, "request-in-progress") | (422, "idempotency-key-conflict") => {
                        SubmitFate::Unknown
                    }
                    (500..=599, _) => SubmitFate::Unknown,
                    _ => SubmitFate::Refused,
                };
                assert_eq!(error.submit_fate(), expected, "{status} {key}");
                assert_eq!(error.code(), Some(code), "{status} {key}");
                seen += 1;
            }
        }
        assert!(seen >= 30, "{seen}");
    }

    #[test]
    fn transport_failures_split_on_whether_anything_left() {
        let (_, connect) = create_once(Err(HttpFailure::Connect));
        let connect = connect.expect_err("connect");
        assert!(matches!(
            connect,
            TossError::Transport {
                stage: HttpFailure::Connect,
                ..
            }
        ));
        assert_eq!(connect.submit_fate(), SubmitFate::NotSent);
        for (failure, stage) in [
            (HttpFailure::Timeout, AmbiguousStage::Timeout),
            (HttpFailure::Send, AmbiguousStage::Send),
            (HttpFailure::ReadBody, AmbiguousStage::ReadBody),
        ] {
            let (_, result) = create_once(Err(failure));
            let error = result.expect_err("ambiguous");
            assert!(
                matches!(error, TossError::Ambiguous { stage: s, http_status: None, .. } if s == stage),
                "{error:?}"
            );
            assert_eq!(error.submit_fate(), SubmitFate::Unknown);
        }
    }

    #[test]
    fn odd_successes_are_unknown_not_accepted() {
        let garbage = HttpResponse {
            status: 200,
            headers: HashMap::new(),
            body: b"<html>".to_vec(),
        };
        let (_, result) = create_once(Ok(garbage));
        assert!(matches!(
            result.expect_err("garbage"),
            TossError::Ambiguous {
                stage: AmbiguousStage::UndecodableAcceptance,
                ..
            }
        ));
        let other_key = ok(&json!({"result": {"orderId": "x", "clientOrderId": "someone-else"}}));
        let (_, result) = create_once(Ok(other_key));
        assert!(matches!(
            result.expect_err("echo"),
            TossError::Ambiguous {
                stage: AmbiguousStage::Inconsistent,
                ..
            }
        ));
        let redirect = HttpResponse {
            status: 303,
            headers: HashMap::new(),
            body: Vec::new(),
        };
        let (_, result) = create_once(Ok(redirect));
        let error = result.expect_err("redirect");
        assert!(matches!(
            error,
            TossError::Ambiguous {
                stage: AmbiguousStage::Redirected,
                ..
            }
        ));
        assert_eq!(error.submit_fate(), SubmitFate::Unknown);
    }

    #[test]
    fn a_rejected_token_is_dropped_and_the_next_write_takes_another() {
        let transport = Scripted::default();
        transport.token("tok-1").token("tok-2");
        transport
            .reply(Ok(answer(
                401,
                &entry("create_order", "401", "expiredToken"),
            )))
            .reply(Ok(answer(200, &entry("create_order", "200", "example"))));
        let mut client = client(&transport, None);
        let rt = runtime();
        let request = kr_limit_buy();
        let first = rt
            .block_on(TossOrderSender::new(&mut client).create_order(1, &request))
            .expect_err("401");
        assert_eq!(first.submit_fate(), SubmitFate::Refused);
        assert_eq!(transport.api_calls().len(), 1, "no automatic resend");
        // The caller's decision: send again (same key, inside the window).
        rt.block_on(TossOrderSender::new(&mut client).create_order(1, &request))
            .expect("second");
        assert_eq!(transport.token_posts(), 2);
        assert_eq!(
            transport.api_calls()[1].header("Authorization"),
            Some("Bearer tok-2")
        );
    }

    #[test]
    fn modify_cancel_and_the_conditional_writes() {
        let original = "0d5QIHjmtksbsmM-hBRAgP-ExI8iodGm9fAR5txelPfnMM8XQ_swoJdwL5RpGWMo";
        let transport = Scripted::default();
        transport.token("tok");
        transport
            .reply(Ok(answer(200, &entry("modify_order", "200", "example"))))
            .reply(Ok(answer(200, &entry("cancel_order", "200", "example"))))
            .reply(Ok(answer(
                409,
                &entry("cancel_order", "409", "alreadyFilled"),
            )))
            .reply(Ok(HttpResponse {
                status: 204,
                headers: HashMap::new(),
                body: Vec::new(),
            }));
        let mut client = client(&transport, None);
        let rt = runtime();
        let change = stock_broker_toss::request::OrderModifyRequest::new(
            &stock_broker_toss::request::OrderChange {
                market: MarketCountry::Kr,
                order_type: OrderType::Limit,
                quantity: TossDecimal::parse("15"),
                price: TossDecimal::parse("71000"),
                confirm_high_value_order: None,
            },
        )
        .expect("change");
        let modified = rt
            .block_on(TossOrderSender::new(&mut client).modify_order(1, original, &change))
            .expect("modified");
        assert_ne!(modified.order_id, original, "a new order id for the chain");
        let cancelled = rt
            .block_on(TossOrderSender::new(&mut client).cancel_order(1, &modified.order_id))
            .expect("cancelled");
        assert_ne!(cancelled.order_id, modified.order_id);
        let filled = rt
            .block_on(TossOrderSender::new(&mut client).cancel_order(1, original))
            .expect_err("already filled");
        assert_eq!(filled.submit_fate(), SubmitFate::Refused);
        rt.block_on(
            TossOrderSender::new(&mut client).cancel_conditional_order(1, "gaZIG-dYMWil8AAXyPmlRg"),
        )
        .expect("204");
        let calls = transport.api_calls();
        assert_eq!(
            calls[0].url,
            format!("https://openapi.tossinvest.com/api/v1/orders/{original}/modify")
        );
        assert_eq!(calls[1].body.as_deref(), Some("{}"), "the cancel body");
        assert_eq!(calls[3].method, "DELETE");
        assert_eq!(
            calls[3].url,
            "https://openapi.tossinvest.com/api/v1/conditional-orders/gaZIG-dYMWil8AAXyPmlRg"
        );
        assert_eq!(client.writes_sent(), 4);
        let refused = rt
            .block_on(TossOrderSender::new(&mut client).cancel_order(1, "../accounts"))
            .expect_err("path id");
        assert_eq!(refused.submit_fate(), SubmitFate::NotSent);
        assert_eq!(transport.api_calls().len(), 4, "nothing sent for a bad id");
    }
}

// ── LIVE-3: three holders of one client id (STAGE-BOUNDARIES §9-5) ──────────

/// A fake Toss of one client id, shared by every holder: each issuance revokes the token
/// before it (Toss's rule) and is counted; a read with the one valid token answers, any other
/// is `401 token-revoked` and counted as a dead-token use. The issuance is slow (150 ms), so
/// holders that see the same expiry overlap inside it.
#[derive(Clone, Default)]
struct OneClientToss(std::sync::Arc<std::sync::Mutex<OneClientState>>);

#[derive(Default)]
struct OneClientState {
    issued: u32,
    valid: Option<String>,
    dead_uses: u32,
}

impl OneClientToss {
    fn state(&self) -> std::sync::MutexGuard<'_, OneClientState> {
        self.0.lock().expect("fake toss")
    }
}

impl Transport for OneClientToss {
    async fn get(
        &self,
        _url: &str,
        headers: &[(&str, String)],
    ) -> Result<HttpResponse, HttpFailure> {
        let used = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("Authorization"))
            .map(|(_, value)| value.clone());
        let mut state = self.state();
        let valid = state.valid.as_ref().map(|token| format!("Bearer {token}"));
        if valid.is_some() && used == valid {
            Ok(answer(
                200,
                &entry("get_accounts", "200", "brokerageAccount"),
            ))
        } else {
            state.dead_uses += 1;
            Ok(answer(401, &entry("get_accounts", "401", "tokenRevoked")))
        }
    }

    async fn post_form(&self, _url: &str, body: String) -> Result<HttpResponse, HttpFailure> {
        assert!(body.starts_with("grant_type=client_credentials&client_id="));
        std::thread::sleep(Duration::from_millis(150));
        let mut state = self.state();
        state.issued += 1;
        let token = format!("tok-{}", state.issued);
        state.valid = Some(token.clone());
        Ok(token_reply(&token))
    }
}

#[cfg(feature = "order-submit")]
impl stock_broker_toss::transport::WriteTransport for OneClientToss {
    async fn post_json(
        &self,
        _url: &str,
        _headers: &[(&str, String)],
        _body: String,
    ) -> Result<HttpResponse, HttpFailure> {
        panic!("no write in the token contract")
    }

    async fn delete(
        &self,
        _url: &str,
        _headers: &[(&str, String)],
    ) -> Result<HttpResponse, HttpFailure> {
        panic!("no write in the token contract")
    }
}

/// Writes `value` to the shared cache as Toss's stated token expiring at `expires_at_ns`.
fn write_token_until(cache: &Path, value: &str, expires_at_ns: i64) {
    let fingerprint = stock_broker_toss::auth::fingerprint(
        credentials().client_id(),
        credentials().client_secret(),
    );
    stock_broker_toss::auth::write_cache(
        cache,
        &fingerprint,
        &stock_broker_toss::auth::AccessToken {
            value: SecretString::new(value).expect("token"),
            expires_at_ns,
            issued_at_ns: Some(expires_at_ns - 86_400 * 1_000_000_000),
        },
    )
    .expect("cache");
}

/// The KR live venue's client, the US one's and the broker view's — three holders, each its own
/// `TossClient` (its own token store and lock handle) on its own thread, one cache directory —
/// all read at once, `reads` times each. Returns each holder's client for a last read.
fn three_holders_read_at_once(
    toss: &OneClientToss,
    dir: &Path,
    reads: usize,
) -> Vec<TossClient<OneClientToss>> {
    let start = std::sync::Arc::new(std::sync::Barrier::new(3));
    let holders: Vec<_> = (0..3)
        .map(|_| {
            let toss = toss.clone();
            let dir = dir.to_path_buf();
            let start = std::sync::Arc::clone(&start);
            std::thread::spawn(move || {
                // No issuance cooldown: the lock and the re-read alone keep one issuance.
                let mut client = TossClient::new(toss, credentials(), Some(dir.as_path()))
                    .with_spacing(Spacing::NONE)
                    .with_issue_cooldown(Duration::ZERO);
                let rt = runtime();
                start.wait();
                for _ in 0..reads {
                    rt.block_on(client.accounts()).expect("every read answers");
                }
                client
            })
        })
        .collect();
    holders
        .into_iter()
        .map(|holder| holder.join().expect("holder"))
        .collect()
}

/// §9-5: Toss keeps one valid token per client id and an issuance revokes the one before, so
/// the three holders of the live client id must share one token. When it expires for all three
/// at once — by its stated expiry, and again when Toss refuses it before that (`401`) — exactly
/// one of them issues, under the issuance lock; the others wait, re-read the cache under the
/// lock and adopt it. Nobody ends up holding a dead token: a last read of each answers with no
/// further issuance and no refusal.
#[test]
fn three_holders_of_one_client_id_issue_once_per_expiry_and_none_keeps_a_dead_token() {
    let dir = TempDir::new("three-holders");
    let cache = stock_broker_toss::auth::cache_path(
        &dir.0,
        &stock_broker_toss::auth::fingerprint(
            credentials().client_id(),
            credentials().client_secret(),
        ),
    );
    let now = stock_broker_toss::wall_clock_ns().expect("clock");
    let toss = OneClientToss::default();

    // 1. The cached token's stated expiry has passed for everyone.
    write_token_until(&cache, "tok-0", now - 1_000_000_000);
    let mut holders = three_holders_read_at_once(&toss, &dir.0, 3);
    assert_eq!(toss.state().issued, 1, "one issuance for the expiry");
    assert_eq!(toss.state().dead_uses, 0, "nobody sent the expired token");
    assert_eq!(read_token(&cache).as_deref(), Some("tok-1"));

    // 2. Toss refuses the shared token before its stated expiry: each holder's next read is a
    //    401 at once; one issues, the others take the new token from the file.
    toss.state().valid = None;
    let rt = runtime();
    let refused_before = toss.state().dead_uses;
    let mut refreshed = Vec::new();
    {
        let start = std::sync::Arc::new(std::sync::Barrier::new(holders.len()));
        let threads: Vec<_> = holders
            .drain(..)
            .map(|mut client| {
                let start = std::sync::Arc::clone(&start);
                std::thread::spawn(move || {
                    let rt = runtime();
                    start.wait();
                    rt.block_on(client.accounts())
                        .expect("read after the refusal");
                    client
                })
            })
            .collect();
        for thread in threads {
            refreshed.push(thread.join().expect("holder"));
        }
    }
    assert_eq!(toss.state().issued, 2, "one issuance for the refusal");
    assert_eq!(
        toss.state().dead_uses - refused_before,
        3,
        "each holder met the refusal once"
    );
    assert_eq!(read_token(&cache).as_deref(), Some("tok-2"));

    // 3. Nobody holds a dead token: each holder's last read answers, nothing issued again.
    let dead = toss.state().dead_uses;
    for client in &mut refreshed {
        rt.block_on(client.accounts()).expect("last read");
    }
    assert_eq!(toss.state().issued, 2);
    assert_eq!(
        toss.state().dead_uses,
        dead,
        "no holder kept a revoked token"
    );
}
