//! plan/UI.md §19.1 — `GET|POST /api/v1/analysis/request` of `stock-surface
//! serve`: the desk asks for an analysis and follows it.
//!
//! The queue is one SQLite file shared with the job
//! (`scripts/ops/data_jobs/analysis_requests.py`); the job's side is played
//! here with the statements it runs (claim → `RUNNING`, answer → `DONE` /
//! `FAILED`, its `worker` row). Its schema text is pinned as a golden
//! ([`SCHEMA_GOLDEN`]) that `tests/unit/test_data_jobs.py` compares with the
//! job's own.
//!
//! Goldens live in `tests/fixtures/analysis_request/golden/` (the desk's vitest
//! reads them); `STOCK_HOST_UPDATE_GOLDEN=1` rewrites them. The token becomes
//! `<token>`, instants one fixed instant, request-id stamps one fixed stamp.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use stock_host::human::HumanSubmission;
use stock_host::surface_http::analysis_request::{DB_FILE, DDL, QUEUE_MAX, RATE_MAX};
use stock_host::surface_http::command::{CommandConfig, Gate, HumanDoor, PeerIdentity};
use stock_host::surface_http::{ServeConfig, parse_bind, start_with_commands};
use stock_surface::CommandRecord;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const PRINCIPAL: &str = "S-1-5-21-TEST-OPERATOR";
const FIXED_AT: &str = "2026-09-26T00:00:00.000000Z";
const FIXED_STAMP: &str = "20260926T000000000000Z";
/// The schema text the job's own is compared with.
const SCHEMA_GOLDEN: &str = "analysis_requests_schema.sql";
const SECOND_US: i64 = 1_000_000;

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "surface-analysis-request-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// No command is ever sent here: a door that refuses.
struct NoDoor;

impl HumanDoor for NoDoor {
    fn principal(&self) -> Result<String, String> {
        Ok(PRINCIPAL.to_string())
    }

    fn submit(&self, _submission: &HumanSubmission) -> Result<CommandRecord, String> {
        Err("no command in this test".to_string())
    }
}

/// The OS answer for the client end of a connection, scripted.
struct FakePeer(&'static str);

impl PeerIdentity for FakePeer {
    fn peer_sid(&self, _peer: SocketAddr, _server: SocketAddr) -> Result<String, String> {
        Ok(self.0.to_string())
    }
}

fn now_us() -> i64 {
    chrono::Utc::now().timestamp_micros()
}

struct Fixture {
    repo: Temp,
    state: Temp,
}

impl Fixture {
    fn new(tag: &str) -> Fixture {
        Fixture {
            repo: Temp::new(&format!("{tag}-repo")),
            state: Temp::new(&format!("{tag}-state")),
        }
    }

    fn root(&self) -> &Path {
        &self.repo.0
    }

    /// The queue as the job opens it (schema applied if absent).
    fn db(&self) -> Connection {
        let path = self.root().join(DB_FILE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let conn = Connection::open(path).unwrap();
        conn.busy_timeout(Duration::from_secs(2)).unwrap();
        conn.execute_batch(DDL).unwrap();
        conn
    }

    fn request_ids(&self) -> Vec<String> {
        if !self.root().join(DB_FILE).is_file() {
            return Vec::new();
        }
        let conn = self.db();
        let mut stmt = conn
            .prepare("SELECT request_id FROM requests ORDER BY requested_at_us, request_id")
            .unwrap();
        stmt.query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn state_of(&self, id: &str) -> String {
        self.db()
            .query_row(
                "SELECT state FROM requests WHERE request_id = ?1",
                [id],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn insert(&self, id: &str, market: &str, symbol: &str, state: &str, at_us: i64) {
        self.db()
            .execute(
                "INSERT INTO requests (request_id, market, symbol, state, requested_at_us)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, market, symbol, state, at_us],
            )
            .unwrap();
    }

    /// The job's claim of the next request.
    fn claim(&self, id: &str, at_us: i64) {
        let changed = self
            .db()
            .execute(
                "UPDATE requests SET state = 'RUNNING', started_at_us = ?2
                 WHERE request_id = ?1 AND state = 'QUEUED'",
                params![id, at_us],
            )
            .unwrap();
        assert_eq!(changed, 1);
    }

    /// The job's answer.
    fn answer(&self, id: &str, state: &str, detail: Option<&str>, analysis_id: Option<&str>) {
        let changed = self
            .db()
            .execute(
                "UPDATE requests SET state = ?2, completed_at_us = ?3, detail = ?4, analysis_id = ?5
                 WHERE request_id = ?1 AND state = 'RUNNING'",
                params![id, state, now_us(), detail, analysis_id],
            )
            .unwrap();
        assert_eq!(changed, 1);
    }

    /// The job's last check.
    fn worker(&self, checked_at_us: i64) {
        self.db()
            .execute(
                "INSERT INTO worker (id, checked_at_us, pid) VALUES (1, ?1, 1)
                 ON CONFLICT (id) DO UPDATE SET checked_at_us = excluded.checked_at_us",
                params![checked_at_us],
            )
            .unwrap();
    }

    /// A producer file of the fixture (`KR_005930` · `US_NVDA`) stored as
    /// `symbol`'s analysis with `pit_cutoff`.
    fn install_analysis(&self, source: &str, market: &str, symbol: &str, pit_cutoff: &str) {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/analysis/sources/company_analysis")
            .join(format!("{source}.json"));
        let mut doc: Value = serde_json::from_slice(&std::fs::read(source).unwrap()).unwrap();
        doc["pit_cutoff"] = json!(pit_cutoff);
        doc["identity"]["symbol"] = json!(symbol);
        // Another content is another analysis (the producer's id is its content address).
        doc["analysis_id"] = json!(format!("analysis_{symbol}_{pit_cutoff}"));
        let lake = self.root().join("data").join(stock_analysis::ANALYSIS_LAKE);
        let report =
            stock_analysis::deep::put(&lake, market, vec![doc.to_string()], "fixture", 1).unwrap();
        assert!(report.refused.is_empty(), "{:?}", report.refused);
    }

    fn config(&self) -> CommandConfig {
        CommandConfig {
            state_dir: self.state.0.clone(),
            namespace: "stockbot-test".into(),
            runtime_sid: PRINCIPAL.into(),
            operator_sid: PRINCIPAL.into(),
            accounts: vec!["KR-SHADOW-1".into()],
            markets: vec![("KR".into(), "KR-SHADOW-1".into())],
            markets_blank_reason: None,
            order_accounts: Vec::new(),
            human_exe: PathBuf::from("stock-human.exe"),
        }
    }

    async fn serve_as(&self, peer: &'static str) -> stock_host::surface_http::Running {
        let gate = Gate::new(self.config(), Arc::new(NoDoor), Arc::new(FakePeer(peer)));
        start_with_commands(
            ServeConfig {
                bind: parse_bind("127.0.0.1:0").unwrap(),
                repo_root: self.root().to_path_buf(),
                assets: self.root().join("dist"),
                poll: Duration::from_millis(500),
                runtime: Default::default(),
            },
            gate,
        )
        .await
        .unwrap()
    }
}

fn rfc3339(us: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_micros(us)
        .unwrap()
        .format("%Y-%m-%dT%H:%M:%S%.6fZ")
        .to_string()
}

// ── HTTP ─────────────────────────────────────────────────────────────────────

struct Reply {
    status: u16,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|error| {
            panic!(
                "not JSON ({error}): {}",
                String::from_utf8_lossy(&self.body)
            )
        })
    }

    fn code(&self) -> String {
        self.json()["error_code"].as_str().unwrap_or("").to_string()
    }
}

fn dechunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let end = data.windows(2).position(|w| w == b"\r\n").unwrap();
        let size = std::str::from_utf8(&data[..end]).unwrap();
        let size = usize::from_str_radix(size.split(';').next().unwrap().trim(), 16).unwrap();
        data = &data[end + 2..];
        if size == 0 {
            return out;
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
}

async fn http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Reply {
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    stream.write_all(body).await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut raw))
        .await
        .expect("response within 10 s")
        .unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(raw[..split].to_vec()).unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let mut body = raw[split + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        body = dechunk(&body);
    }
    Reply { status, body }
}

async fn status(addr: SocketAddr, market: &str, symbol: &str) -> Value {
    let reply = http(
        addr,
        "GET",
        &format!("/api/v1/analysis/request?market={market}&symbol={symbol}"),
        &[],
        b"",
    )
    .await;
    assert_eq!(
        reply.status,
        200,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    let envelope = reply.json();
    assert_eq!(envelope["schema"], "ui.analysis_request.v1");
    assert_eq!(envelope["source"]["kind"], "LEGACY_IMPORT");
    envelope
}

fn desk_token(envelope: &Value) -> String {
    envelope["data"]["csrf_token"].as_str().unwrap().to_string()
}

/// A POST as the desk page sends it.
async fn post(addr: SocketAddr, token: &str, body: &Value) -> Reply {
    let origin = format!("http://{addr}");
    http(
        addr,
        "POST",
        "/api/v1/analysis/request",
        &[
            ("Origin", origin.as_str()),
            ("Content-Type", "application/json"),
            ("X-Desk-Token", token),
            ("Sec-Fetch-Site", "same-origin"),
        ],
        body.to_string().as_bytes(),
    )
    .await
}

fn ask(market: &str, symbol: &str) -> Value {
    json!({"market": market, "symbol": symbol})
}

fn request_id_of(reply: &Reply) -> String {
    reply.json()["data"]["request"]["request_id"]
        .as_str()
        .unwrap()
        .to_string()
}

// ── goldens ─────────────────────────────────────────────────────────────────

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/analysis_request/golden")
}

/// `<token>` for the token, one instant for every RFC 3339 value, one stamp
/// for every request id.
fn scrub(value: &mut Value, key: Option<&str>) {
    match value {
        Value::String(text) => {
            if key == Some("csrf_token") {
                *text = "<token>".into();
            } else if key == Some("request_id")
                && let Some((head, _)) = text.rsplit_once('-')
            {
                *text = format!("{head}-{FIXED_STAMP}");
            } else if key.is_some_and(|k| {
                k == "at" || k.ends_with("_at") || k == "pit_cutoff" || k == "mtime"
            }) && text.len() >= 20
                && text.as_bytes()[4] == b'-'
            {
                *text = FIXED_AT.into();
            } else if let Some(at) = text.find(" KST")
                && at >= 19
            {
                // "… 2026-09-26 09:00:00 KST 뒤로 …" — a clock reading in a sentence.
                text.replace_range(at - 19..at, "2026-09-26 09:00:00");
            }
        }
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                scrub(v, Some(k));
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| scrub(item, key)),
        _ => {}
    }
}

fn golden_text(name: &str, actual: &str) {
    let path = golden_dir().join(name);
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} — run with STOCK_HOST_UPDATE_GOLDEN=1 and review it",
            path.display()
        )
    });
    assert_eq!(
        actual.replace("\r\n", "\n"),
        expected.replace("\r\n", "\n"),
        "golden {name} differs"
    );
}

fn golden(name: &str, envelope: &Value) {
    // SB-52: every blank of the model says why.
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&envelope["data"]);
    assert!(
        unreasoned.is_empty(),
        "{name}: null without a reason at {unreasoned:?}"
    );
    let mut actual = json!({"data": envelope["data"], "files": envelope["source"]["files"]});
    scrub(&mut actual, None);
    golden_text(
        &format!("{name}.json"),
        &(serde_json::to_string_pretty(&actual).unwrap() + "\n"),
    );
}

// ── the contract ────────────────────────────────────────────────────────────

/// An instrument without an analysis: the desk is told it needs one, gets the
/// token, and one POST queues one request; the same instrument again is
/// merged into it, another one queues behind it; the job's claim and answer
/// show as running and done.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_analysis_is_requested_once_queued_and_followed_to_done() {
    let fx = Fixture::new("queue");
    let running = fx.serve_as(PRINCIPAL).await;
    let addr = running.addr;

    let before = status(addr, "US", "intc").await;
    let data = &before["data"];
    assert_eq!(data["symbol"], "INTC");
    assert_eq!(data["requestable"], true);
    assert_eq!(data["stored"]["status"], "MISSING");
    assert_eq!(data["stored"]["needs_request"], true);
    assert_eq!(data["request"], Value::Null);
    // A GET creates nothing.
    assert!(!fx.root().join(DB_FILE).exists());
    golden("analysis_request_missing", &before);

    let token = desk_token(&before);
    let reply = post(addr, &token, &ask("US", "intc")).await;
    assert_eq!(
        reply.status,
        202,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    let created = reply.json();
    assert_eq!(created["data"]["answer"], "CREATED");
    assert_eq!(created["data"]["request"]["state"], "QUEUED");
    assert_eq!(created["data"]["request"]["queue_position"], 1);
    let id = request_id_of(&reply);
    assert!(id.starts_with("desk-analyze-us-INTC-"), "{id}");
    assert_eq!(fx.request_ids(), vec![id.clone()]);
    let mode: String = fx
        .db()
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    fx.worker(now_us() - 30 * SECOND_US);
    golden("analysis_request_queued", &status(addr, "US", "INTC").await);
    golden_text(SCHEMA_GOLDEN, DDL);

    // The same instrument again (another tab, a revisit): the same request.
    let again = post(addr, &token, &ask("US", "INTC")).await;
    assert_eq!(again.status, 200);
    assert_eq!(again.json()["data"]["answer"], "MERGED");
    assert_eq!(request_id_of(&again), id);
    assert_eq!(fx.request_ids().len(), 1);

    // Another instrument waits behind it; KR speaks the KR grammar.
    let second = post(addr, &token, &ask("KR", "005930")).await;
    assert_eq!(second.status, 202);
    assert_eq!(second.json()["data"]["request"]["queue_position"], 2);
    assert_eq!(second.json()["data"]["queue"]["queued"], 2);

    // The job claims the first: running (still merged), the second moves up.
    fx.claim(&id, now_us() - 5 * SECOND_US);
    let running_view = status(addr, "US", "INTC").await;
    assert_eq!(running_view["data"]["request"]["state"], "RUNNING");
    assert_eq!(
        running_view["data"]["request"]["queue_position"],
        Value::Null
    );
    assert_eq!(
        status(addr, "KR", "005930").await["data"]["request"]["queue_position"],
        1
    );
    assert_eq!(
        post(addr, &token, &ask("US", "INTC")).await.json()["data"]["answer"],
        "MERGED"
    );
    // … and answers it: done, and the analysis it stored is fresh.
    fx.answer(&id, "DONE", None, Some("analysis-us-intc-1"));
    fx.install_analysis("US_NVDA", "US", "INTC", &rfc3339(now_us() - 60 * SECOND_US));
    let done = status(addr, "US", "INTC").await;
    assert_eq!(done["data"]["request"]["state"], "DONE");
    assert_eq!(done["data"]["stored"]["status"], "FRESH");
    assert_eq!(done["data"]["stored"]["needs_request"], false);
    golden("analysis_request_done", &done);
    running.stop().await.unwrap();
}

/// A failure carries the job's reason, and a new request may follow it; a
/// request not finished within the window is expired and asked again; an old
/// analysis needs a new one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_or_expired_request_says_why_and_can_be_asked_again() {
    let fx = Fixture::new("failed");
    let running = fx.serve_as(PRINCIPAL).await;
    let addr = running.addr;
    let token = desk_token(&status(addr, "US", "INTC").await);
    let id = request_id_of(&post(addr, &token, &ask("US", "INTC")).await);
    fx.claim(&id, now_us() - 20 * SECOND_US);
    fx.answer(
        &id,
        "FAILED",
        Some("원천 조회·저장 중 멈춤(HTTPStatusError)"),
        None,
    );
    let failed = status(addr, "US", "INTC").await;
    assert_eq!(failed["data"]["request"]["state"], "FAILED");
    assert_eq!(
        failed["data"]["request"]["failure_reason"],
        "원천 조회·저장 중 멈춤(HTTPStatusError)"
    );
    // No worker row: the job was never seen.
    assert_eq!(failed["data"]["worker"]["silent"], true);
    golden("analysis_request_failed", &failed);
    // [다시 요청]: a new request after a failure.
    let retry = post(addr, &token, &ask("US", "INTC")).await;
    assert_eq!(retry.status, 202);
    assert_ne!(request_id_of(&retry), id);

    // A request queued four days ago and never taken: expired; asking again
    // marks it and queues a new one.
    let old = "desk-analyze-kr-000660-20260901T000000000000Z";
    fx.insert(
        old,
        "KR",
        "000660",
        "QUEUED",
        now_us() - 96 * 3_600 * SECOND_US,
    );
    let expired = status(addr, "KR", "000660").await;
    assert_eq!(expired["data"]["request"]["state"], "EXPIRED");
    assert_eq!(
        expired["data"]["queue"]["queued"], 1,
        "only in-window requests wait"
    );
    let again = post(addr, &token, &ask("KR", "000660")).await;
    assert_eq!(again.status, 202);
    assert_eq!(again.json()["data"]["request"]["state"], "QUEUED");
    assert_eq!(fx.state_of(old), "EXPIRED");

    // An analysis older than 20 hours needs a new one.
    fx.install_analysis("KR_005930", "KR", "005930", "2026-09-01T00:00:00+00:00");
    let stale = status(addr, "KR", "005930").await;
    assert_eq!(stale["data"]["stored"]["status"], "STALE");
    assert_eq!(stale["data"]["stored"]["needs_request"], true);
    running.stop().await.unwrap();
}

/// The command route's own checks guard this write: origin, content type,
/// token, the desk user's process, body size and shape, the producer grammar,
/// the rate and the queue bound. A refused POST writes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_foreign_malformed_or_excess_post_writes_nothing() {
    let fx = Fixture::new("refuse");
    let running = fx.serve_as(PRINCIPAL).await;
    let addr = running.addr;
    let token = desk_token(&status(addr, "US", "INTC").await);
    let origin = format!("http://{addr}");
    let body = ask("US", "INTC").to_string().into_bytes();
    let send = |headers: Vec<(&'static str, String)>| {
        let body = body.clone();
        async move {
            let pairs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            http(addr, "POST", "/api/v1/analysis/request", &pairs, &body).await
        }
    };
    let base = |origin: &str, kind: &str, token: &str| {
        vec![
            ("Origin", origin.to_string()),
            ("Content-Type", kind.to_string()),
            ("X-Desk-Token", token.to_string()),
        ]
    };
    for other in ["http://evil.example", "http://127.0.0.1:1", "null"] {
        let reply = send(base(other, "application/json", &token)).await;
        assert_eq!(
            (reply.status, reply.code().as_str()),
            (403, "ORIGIN_REFUSED"),
            "{other}"
        );
    }
    let reply = send(base(&origin, "text/plain", &token)).await;
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (415, "CONTENT_TYPE_REFUSED")
    );
    let reply = send(base(&origin, "application/json", "0000")).await;
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (403, "TOKEN_REFUSED")
    );

    // Past the headers — each counts toward the rate.
    let reply = post(
        addr,
        &token,
        &json!({"market": "US", "symbol": "x".repeat(600)}),
    )
    .await;
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (413, "BODY_TOO_LARGE")
    );
    let reply = post(
        addr,
        &token,
        &json!({"market": "US", "symbol": "INTC", "qty": 1}),
    )
    .await;
    assert_eq!((reply.status, reply.code().as_str()), (422, "INVALID_BODY"));
    for (market, symbol) in [
        ("US", "../X"),
        // A KRX short code may carry uppercase letters (`0009K0`); a lowercase one is not one.
        ("KR", "0059a0"),
        ("JP", "7203"),
        ("US", "TOOLONG"),
    ] {
        let reply = post(addr, &token, &ask(market, symbol)).await;
        assert_eq!(
            (reply.status, reply.code().as_str()),
            (422, "INVALID_SYMBOL"),
            "{market}:{symbol}"
        );
    }
    assert!(!fx.root().join(DB_FILE).exists(), "nothing written yet");

    // The rate: RATE_MAX POSTs a minute (six counted above), then 429.
    for _ in 6..RATE_MAX {
        let reply = post(addr, &token, &ask("US", "INTC")).await;
        assert!(matches!(reply.status, 200 | 202), "{}", reply.status);
    }
    let reply = post(addr, &token, &ask("US", "INTC")).await;
    assert_eq!((reply.status, reply.code().as_str()), (429, "RATE_LIMITED"));
    assert_eq!(fx.request_ids().len(), 1, "one request, merged");
    running.stop().await.unwrap();

    // A connection owned by another account (the tailnet proxy that carries the
    // owner's phone) is not refused: an analysis request is no operator
    // command (lead decision 2026-09-27) — the token, Origin, rate and queue
    // bound limit it.
    let fx = Fixture::new("peer");
    let running = fx.serve_as("S-1-5-21-SOMEONE-ELSE").await;
    let addr = running.addr;
    let token = desk_token(&status(addr, "US", "INTC").await);
    let reply = post(addr, &token, &ask("US", "INTC")).await;
    assert_eq!(reply.status, 202);
    assert_eq!(fx.request_ids().len(), 1);
    running.stop().await.unwrap();

    // The queue bound: QUEUE_MAX requests waiting refuse one more.
    let fx = Fixture::new("full");
    let at = now_us() - 60 * SECOND_US;
    for n in 0..QUEUE_MAX {
        let symbol = format!("{:06}", n + 1);
        fx.insert(
            &format!("desk-analyze-kr-{symbol}-{FIXED_STAMP}"),
            "KR",
            &symbol,
            "QUEUED",
            at,
        );
    }
    let running = fx.serve_as(PRINCIPAL).await;
    let addr = running.addr;
    let token = desk_token(&status(addr, "US", "INTC").await);
    let reply = post(addr, &token, &ask("US", "INTC")).await;
    assert_eq!((reply.status, reply.code().as_str()), (429, "QUEUE_FULL"));
    assert_eq!(fx.request_ids().len(), QUEUE_MAX);
    running.stop().await.unwrap();
}

/// A symbol outside the producer grammar is answered with why it cannot be
/// requested (and no token); a job that stopped checking is named.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_cannot_be_requested_or_is_not_being_processed_says_why() {
    let fx = Fixture::new("why");
    fx.worker(1_790_380_800 * SECOND_US); // 2026-09-26T00:00:00Z
    let running = fx.serve_as(PRINCIPAL).await;
    let addr = running.addr;
    // Five characters: the query's symbol is uppercased before the grammar, so a lowercase code
    // would read as `0059A0`, a valid KRX short code.
    let odd = status(addr, "KR", "00593").await;
    assert_eq!(odd["data"]["requestable"], false);
    assert_eq!(odd["data"]["csrf_token"], Value::Null);
    assert!(
        odd["data"]["blank_reason"]
            .as_str()
            .unwrap()
            .contains("숫자·영문 대문자 6자")
    );
    let silent = status(addr, "US", "INTC").await;
    assert_eq!(silent["data"]["worker"]["silent"], true);
    assert!(
        silent["data"]["worker"]["blank_reason"]
            .as_str()
            .unwrap()
            .contains("확인되지 않음")
    );
    golden("analysis_request_worker_silent", &silent);
    running.stop().await.unwrap();
}
