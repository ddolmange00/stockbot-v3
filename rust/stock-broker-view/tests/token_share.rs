//! The broker view and the live venue's client hold the Toss client id's one
//! token through one cache directory (lead decision 2026-10-14): the view
//! adopts a token the venue wrote, replaces a revoked one from the file
//! without issuing, writes the token it issues for the venue, and never issues
//! while the venue holds the issuance lock.

#![cfg(feature = "net")]

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Value, json};
use stock_broker_toss::auth;
use stock_broker_toss::config::TossCredentials;
use stock_broker_toss::pacing::Spacing;
use stock_broker_toss::secret::SecretString;
use stock_broker_view::client::{HttpFailure, HttpResponse, TossClient, TossError, Transport};

const ENV: &str = "TOSS_CLIENT_ID=tsck_test_id\nTOSS_CLIENT_SECRET=s_test_secret\n";

fn respond(status: u16, body: &Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: HashMap::new(),
        body: serde_json::to_vec(body).expect("body"),
    }
}

fn accounts_reply() -> HttpResponse {
    respond(
        200,
        &json!({"result": [{"accountNo": "12345678901", "accountSeq": 1, "accountType": "BROKERAGE"}]}),
    )
}

/// One call's `(method, url, authorization)`.
type Call = (String, String, Option<String>);

/// Scripted answers; records `(method, url, authorization)` of every call.
#[derive(Clone, Default)]
struct Scripted {
    tokens: Rc<RefCell<VecDeque<HttpResponse>>>,
    replies: Rc<RefCell<VecDeque<HttpResponse>>>,
    calls: Rc<RefCell<Vec<Call>>>,
}

impl Scripted {
    fn authorizations(&self) -> Vec<Option<String>> {
        self.calls
            .borrow()
            .iter()
            .filter(|(method, _, _)| method == "GET")
            .map(|(_, _, auth)| auth.clone())
            .collect()
    }

    fn token_posts(&self) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|(method, _, _)| method == "POST")
            .count()
    }
}

impl Transport for Scripted {
    async fn get(
        &self,
        url: &str,
        headers: &[(&str, String)],
    ) -> Result<HttpResponse, HttpFailure> {
        let authorization = headers
            .iter()
            .find(|(name, _)| *name == "Authorization")
            .map(|(_, value)| value.clone());
        self.calls
            .borrow_mut()
            .push(("GET".to_string(), url.to_string(), authorization));
        Ok(self
            .replies
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| panic!("unscripted GET {url}")))
    }

    async fn post_form(&self, url: &str, _body: String) -> Result<HttpResponse, HttpFailure> {
        self.calls
            .borrow_mut()
            .push(("POST".to_string(), url.to_string(), None));
        Ok(self
            .tokens
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| panic!("unscripted token issuance")))
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let path =
            std::env::temp_dir().join(format!("broker-view-token-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn view(transport: &Scripted, dir: &Path) -> TossClient<Scripted> {
    let (id, secret) = stock_broker_view::env::parse_toss_env("t", ENV).expect("env");
    TossClient::new(transport.clone(), "https://toss.test", id, secret).with_token_cache_dir(dir)
}

fn fingerprint() -> String {
    auth::fingerprint_of("tsck_test_id", "s_test_secret")
}

fn cache_of(dir: &Path) -> PathBuf {
    auth::cache_path(dir, &fingerprint())
}

fn write_token(dir: &Path, value: &str) {
    let now = stock_broker_toss::wall_clock_ns().expect("clock");
    auth::write_cache(
        &cache_of(dir),
        &fingerprint(),
        &auth::AccessToken {
            value: SecretString::new(value).expect("token"),
            expires_at_ns: now + 3_600 * 1_000_000_000,
            issued_at_ns: Some(now),
        },
    )
    .expect("cache");
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

#[test]
fn the_view_adopts_a_token_the_venue_wrote_and_records_no_issuance() {
    let dir = TempDir::new("adopt");
    write_token(&dir.0, "tok-venue");
    let transport = Scripted::default();
    transport.replies.borrow_mut().push_back(accounts_reply());
    let mut client = view(&transport, &dir.0);
    assert_eq!(client.token_cache_path(), Some(cache_of(&dir.0).as_path()));
    runtime().block_on(client.accounts()).expect("accounts");
    assert_eq!(transport.token_posts(), 0);
    assert_eq!(
        transport.authorizations(),
        [Some("Bearer tok-venue".to_string())]
    );
    assert_eq!(
        client.requests,
        [("GET".to_string(), "/api/v1/accounts".to_string())],
        "the receipt records the read only"
    );
}

#[test]
fn a_revoked_token_is_replaced_from_the_file_without_issuing() {
    let dir = TempDir::new("revoked");
    write_token(&dir.0, "tok-1");
    let transport = Scripted::default();
    transport.replies.borrow_mut().push_back(accounts_reply());
    let mut client = view(&transport, &dir.0);
    let rt = runtime();
    rt.block_on(client.accounts()).expect("first");
    // The venue re-issued: tok-1 is revoked, tok-2 is in the file.
    write_token(&dir.0, "tok-2");
    transport.replies.borrow_mut().extend([
        respond(
            401,
            &json!({"error": {"requestId": "r", "code": "token-revoked", "message": ""}}),
        ),
        accounts_reply(),
    ]);
    rt.block_on(client.accounts())
        .expect("after the revocation");
    assert_eq!(transport.token_posts(), 0, "the file had the new token");
    assert_eq!(
        transport.authorizations(),
        [
            Some("Bearer tok-1".to_string()),
            Some("Bearer tok-1".to_string()),
            Some("Bearer tok-2".to_string())
        ]
    );
}

#[test]
fn a_token_the_view_issues_is_the_one_the_venue_uses() {
    let dir = TempDir::new("issue");
    let transport = Scripted::default();
    transport.tokens.borrow_mut().push_back(respond(
        200,
        &json!({"access_token": "tok-view", "token_type": "Bearer", "expires_in": 86_400}),
    ));
    transport.replies.borrow_mut().push_back(accounts_reply());
    let mut client = view(&transport, &dir.0);
    let rt = runtime();
    rt.block_on(client.accounts()).expect("accounts");
    assert_eq!(
        client.requests,
        [
            ("POST".to_string(), "/oauth2/token".to_string()),
            ("GET".to_string(), "/api/v1/accounts".to_string())
        ]
    );
    let cached = auth::read_cache(&cache_of(&dir.0), &fingerprint()).expect("written");
    assert_eq!(cached.value.expose(), "tok-view");

    // The live venue's client, same client id, same directory: no issuance.
    let venue_transport = Scripted::default();
    venue_transport
        .replies
        .borrow_mut()
        .push_back(accounts_reply());
    let credentials = TossCredentials::from_env_text("t", ENV).expect("credentials");
    let mut venue = stock_broker_toss::client::TossClient::new(
        venue_transport.clone(),
        credentials,
        Some(dir.0.as_path()),
    )
    .with_spacing(Spacing::NONE);
    rt.block_on(venue.accounts()).expect("venue accounts");
    assert_eq!(venue_transport.token_posts(), 0);
    assert_eq!(
        venue_transport.authorizations(),
        [Some("Bearer tok-view".to_string())]
    );
}

#[test]
fn the_view_never_issues_while_the_venue_holds_the_lock() {
    let dir = TempDir::new("locked");
    let held = auth::try_issuance_lock(&cache_of(&dir.0))
        .expect("lock file")
        .expect("free");
    let transport = Scripted::default();
    let mut client = view(&transport, &dir.0).with_lock_timeout(Duration::from_millis(200));
    let error = runtime().block_on(client.accounts()).expect_err("busy");
    assert_eq!(
        error,
        TossError::Token {
            code: "token-lock-busy".to_string()
        }
    );
    assert_eq!(error.failure_kind(), "TossTokenError");
    assert_eq!(transport.token_posts(), 0);
    assert!(client.requests.is_empty());
    drop(held);
}
