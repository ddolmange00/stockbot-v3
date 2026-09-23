//! `stock-surface serve` over a real loopback socket: the §14 envelope, the
//! weak `ETag`/`304`, br/gzip negotiation (`Vary`), GET-only routes, the
//! loopback `Host` guard, `ui/desk/dist` static files (SPA fallback, `503`
//! while the build is missing, immutable compressed `/assets/*`), `/ws/v1`
//! `hello` → `invalidate`, a slow WebSocket consumer dropped at the socket
//! level, and the executable's bind refusal and supervised path.

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use std::io::Read as _;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use legacy_repo::LegacyRepo;
use serde_json::{Value, json};
use stock_host::legacy_import::SourceId;
use stock_host::surface_http::envelope::{canonical_json, snapshot_id};
use stock_host::surface_http::{Running, ServeConfig, ServeError, parse_bind, start};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpSocket, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The body with its `Content-Encoding` undone.
    fn decoded(&self) -> Vec<u8> {
        match self.header("content-encoding") {
            None => self.body.clone(),
            Some("br") => {
                let mut out = Vec::new();
                brotli::BrotliDecompress(&mut &self.body[..], &mut out).unwrap();
                out
            }
            Some("gzip") => {
                let mut out = Vec::new();
                flate2::read::GzDecoder::new(&self.body[..])
                    .read_to_end(&mut out)
                    .unwrap();
                out
            }
            Some(other) => panic!("unexpected Content-Encoding {other}"),
        }
    }

    fn json(&self) -> Value {
        let body = self.decoded();
        serde_json::from_slice(&body).unwrap_or_else(|error| {
            panic!(
                "body is not JSON ({error}): {}",
                String::from_utf8_lossy(&body)
            )
        })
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

/// One HTTP/1.1 exchange with `Connection: close`.
async fn http(
    addr: SocketAddr,
    host: &str,
    method: &str,
    path: &str,
    extra: &[(&str, &str)],
) -> Reply {
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    for (name, value) in extra {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    if method != "GET" && method != "HEAD" {
        request.push_str("Content-Length: 0\r\n");
    }
    request.push_str("\r\n");
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut raw))
        .await
        .expect("response within 10 s")
        .unwrap();
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("end of headers");
    let head = String::from_utf8(raw[..split].to_vec()).unwrap();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .expect("status line");
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
        .collect();
    let mut body = raw[split + 4..].to_vec();
    if headers.iter().any(|(key, value)| {
        key.eq_ignore_ascii_case("transfer-encoding") && value.eq_ignore_ascii_case("chunked")
    }) {
        body = dechunk(&body);
    }
    Reply {
        status,
        headers,
        body,
    }
}

async fn get(addr: SocketAddr, path: &str) -> Reply {
    http(addr, &addr.to_string(), "GET", path, &[]).await
}

async fn get_with(addr: SocketAddr, path: &str, extra: &[(&str, &str)]) -> Reply {
    http(addr, &addr.to_string(), "GET", path, extra).await
}

fn dist(repo: &LegacyRepo) -> PathBuf {
    repo.root().join("ui").join("desk").join("dist")
}

async fn serve(repo: &LegacyRepo) -> Running {
    start(ServeConfig {
        bind: parse_bind("127.0.0.1:0").unwrap(),
        repo_root: repo.root().to_path_buf(),
        assets: dist(repo),
        poll: Duration::from_millis(100),
    })
    .await
    .unwrap()
}

/// `snapshot_id` recomputed the way a client can: the canonical JSON of the
/// envelope's `data` and its `source.files` without `mtime`.
fn rehash(body: &Value) -> String {
    let files: Vec<Value> = body["source"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| {
            let mut file = file.clone();
            file.as_object_mut().unwrap().remove("mtime");
            file
        })
        .collect();
    snapshot_id(&canonical_json(
        &json!({"data": body["data"], "files": files}),
    ))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_models_carry_the_envelope_and_answer_304() {
    let repo = LegacyRepo::full("http-etag");
    let running = serve(&repo).await;
    let addr = running.addr;

    let reply = get(addr, "/api/v1/safety").await;
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.header("content-type"),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(reply.header("cache-control"), Some("no-cache"));
    assert_eq!(reply.header("vary"), Some("Accept-Encoding"));
    assert_eq!(reply.header("content-encoding"), None, "not asked for");
    let body = reply.json();
    let id = body["snapshot_id"].as_str().unwrap().to_string();
    assert_eq!(id.len(), 16);
    let weak = format!("W/\"{id}\"");
    assert_eq!(reply.header("etag"), Some(weak.as_str()));
    assert_eq!(body["schema"], "ui.safety.v1");
    assert_eq!(body["source"]["kind"], "LEGACY_IMPORT");
    assert!(body["generated_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(body["data"]["mode"], "shadow");
    assert_eq!(rehash(&body), id);
    let files = body["source"]["files"].as_array().unwrap();
    assert_eq!(files[0]["name"], "surface_snapshot");
    assert_eq!(files[0]["path"], "data/observe/surface_snapshot.json");
    assert!(files[0]["mtime"].as_str().unwrap().ends_with('Z'));

    // Weak comparison: the weak tag and the bare quoted id both match.
    for tag in [weak.clone(), format!("\"{id}\"")] {
        let cached = get_with(addr, "/api/v1/safety", &[("If-None-Match", &tag)]).await;
        assert_eq!(cached.status, 304, "{tag}");
        assert!(cached.body.is_empty());
        assert_eq!(cached.header("etag"), Some(weak.as_str()));
        assert_eq!(cached.header("vary"), Some("Accept-Encoding"));
    }
    let other = get_with(
        addr,
        "/api/v1/safety",
        &[("If-None-Match", "W/\"0000000000000000\"")],
    )
    .await;
    assert_eq!(other.status, 200);

    let strip = get(addr, "/api/v1/index-strip").await.json();
    assert_eq!(strip["schema"], "ui.index_strip.v1");
    assert_eq!(strip["data"]["items"].as_array().unwrap().len(), 12);
    assert_eq!(rehash(&strip), strip["snapshot_id"]);

    let health = get(addr, "/api/v1/health").await.json();
    assert_eq!(health["schema"], "ui.health.v1");
    assert_eq!(health["data"]["bind"], addr.to_string());
    assert_eq!(health["data"]["sources"].as_array().unwrap().len(), 14);
    assert_eq!(health["data"]["assets"]["status"], "MISSING");
    assert_eq!(health["data"]["importer"]["alive"], true);
    assert_eq!(health["data"]["importer"]["blank_reason"], Value::Null);
    assert!(
        health["data"]["importer"]["last_tick_at"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );
    assert_eq!(health["data"]["ws"]["clients"], 0);
    assert!(health["data"]["ws"]["sent"].is_u64());
    assert_eq!(health["data"]["ws"]["dropped"], 0);

    let dictionary = get(addr, "/api/v1/symbols/dictionary").await.json();
    assert_eq!(dictionary["schema"], "ui.symbol_dictionary.v1");
    assert_eq!(dictionary["data"]["universe_count"], 22);
    assert_eq!(
        dictionary["data"]["columns"],
        json!([
            "code",
            "name",
            "name_en",
            "market",
            "analysis_market",
            "name_ko"
        ])
    );
    assert_eq!(dictionary["data"]["rows"].as_array().unwrap().len(), 22);

    // q=삼성&limit=2, percent-encoded as a browser sends it.
    let search = get(addr, "/api/v1/symbols/search?q=%EC%82%BC%EC%84%B1&limit=2").await;
    assert_eq!(search.status, 200);
    let search_body = search.json();
    assert_eq!(search_body["schema"], "ui.symbol_search.v1");
    assert_eq!(search_body["data"]["query"], "삼성");
    let codes: Vec<&str> = search_body["data"]["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["005930", "005935"]);
    let search_etag = search.header("etag").unwrap().to_string();
    let again = get_with(
        addr,
        "/api/v1/symbols/search?q=%EC%82%BC%EC%84%B1&limit=2",
        &[("If-None-Match", &search_etag)],
    )
    .await;
    assert_eq!(again.status, 304);
    // A repeated parameter keeps its last value (Starlette); `+` is a space.
    let last = get(addr, "/api/v1/symbols/search?q=aapl&q=+msft+")
        .await
        .json();
    assert_eq!(last["data"]["query"], "msft");
    assert_eq!(last["data"]["results"][0]["code"], "MSFT");
    let bad = get(addr, "/api/v1/symbols/search?q=a&limit=abc").await;
    assert_eq!(bad.status, 422);
    assert_eq!(bad.json()["error_code"], "INVALID_LIMIT");
    let blank = get(addr, "/api/v1/symbols/search").await.json();
    assert_eq!(blank["data"]["query"], "");
    assert_eq!(blank["data"]["results"], json!([]));

    running.stop().await.unwrap();
}

/// §14: a body over 1 KB goes out br or gzip as `Accept-Encoding` asks, the
/// same bytes a plain request gets once decoded; a smaller one is never encoded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_models_are_compressed_as_the_client_accepts() {
    let repo = LegacyRepo::full("http-compress");
    let running = serve(&repo).await;
    let addr = running.addr;
    for path in ["/api/v1/safety", "/api/v1/index-strip"] {
        let plain = get(addr, path).await;
        assert!(plain.body.len() > 1024, "{path} is over 1 KB");
        assert_eq!(plain.header("content-encoding"), None);
        let tag = plain.header("etag").unwrap().to_string();
        for (accept, coding) in [
            ("br", Some("br")),
            ("gzip", Some("gzip")),
            ("gzip, deflate, br, zstd", Some("br")),
            ("br;q=0.2, gzip;q=0.8", Some("gzip")),
            ("identity", None),
            ("br;q=0, gzip;q=0", None),
        ] {
            let reply = get_with(addr, path, &[("Accept-Encoding", accept)]).await;
            assert_eq!(reply.status, 200, "{path} {accept}");
            assert_eq!(reply.header("content-encoding"), coding, "{path} {accept}");
            assert_eq!(reply.header("vary"), Some("Accept-Encoding"));
            assert_eq!(
                reply.header("etag"),
                Some(tag.as_str()),
                "one id per snapshot"
            );
            assert_eq!(reply.decoded(), plain.body, "{path} {accept}");
            if coding.is_some() {
                assert!(reply.body.len() < plain.body.len(), "{path} {accept}");
            }
        }
        let cached = get_with(
            addr,
            path,
            &[("Accept-Encoding", "br"), ("If-None-Match", &tag)],
        )
        .await;
        assert_eq!(cached.status, 304);
        assert_eq!(cached.header("content-encoding"), None);
        assert_eq!(cached.header("vary"), Some("Accept-Encoding"));
    }
    // A search with no hit is well under 1 KB: sent as is.
    let small = get_with(
        addr,
        "/api/v1/symbols/search?q=zzzz",
        &[("Accept-Encoding", "br, gzip")],
    )
    .await;
    assert!(small.body.len() <= 1024);
    assert_eq!(small.header("content-encoding"), None);
    assert_eq!(small.json()["data"]["results"], json!([]));
    running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn there_is_no_write_route_and_unknown_routes_are_404() {
    let repo = LegacyRepo::full("http-methods");
    let running = serve(&repo).await;
    let addr = running.addr;
    let host = addr.to_string();
    for (method, path) in [
        ("POST", "/api/v1/safety"),
        ("PUT", "/api/v1/index-strip"),
        ("DELETE", "/api/v1/health"),
        ("POST", "/api/v1/symbols/search"),
    ] {
        assert_eq!(
            http(addr, &host, method, path, &[]).await.status,
            405,
            "{method} {path}"
        );
    }
    let fallback = http(addr, &host, "POST", "/", &[]).await;
    assert_eq!(fallback.status, 405);
    assert_eq!(fallback.json()["error_code"], "METHOD_NOT_ALLOWED");
    for (method, path) in [
        ("GET", "/api/v1/nope"),
        ("GET", "/api"),
        ("GET", "/ws"),
        ("GET", "/ws/v2"),
        ("POST", "/api/v1/nope"),
    ] {
        let reply = http(addr, &host, method, path, &[]).await;
        assert_eq!(reply.status, 404, "{method} {path}");
        assert_eq!(reply.json()["error_code"], "NOT_FOUND");
    }
    running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_must_name_a_loopback_host() {
    let repo = LegacyRepo::full("http-host");
    let running = serve(&repo).await;
    let addr = running.addr;
    let refused = http(addr, "evil.example", "GET", "/api/v1/safety", &[]).await;
    assert_eq!(refused.status, 403);
    assert_eq!(refused.json()["error_code"], "HOST_NOT_LOOPBACK");
    let refused = http(addr, "evil.example:9120", "GET", "/", &[]).await;
    assert_eq!(refused.status, 403);
    for host in ["localhost:5173", "127.0.0.1", "[::1]:9120"] {
        assert_eq!(
            http(addr, host, "GET", "/api/v1/safety", &[]).await.status,
            200,
            "{host}"
        );
    }
    running.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn static_files_with_spa_fallback_and_503_without_a_build() {
    let repo = LegacyRepo::full("http-static");
    let running = serve(&repo).await;
    let addr = running.addr;

    for path in ["/", "/brief", "/analysis/KR/005930/overview"] {
        let reply = get(addr, path).await;
        assert_eq!(reply.status, 503, "{path}");
        assert_eq!(reply.json()["error_code"], "ASSETS_MISSING");
    }
    assert_eq!(
        get(addr, "/api/v1/safety").await.status,
        200,
        "the API does not need the build"
    );

    // The UI build lands while the server runs: served from the next request on.
    let root = dist(&repo);
    std::fs::create_dir_all(root.join("assets")).unwrap();
    std::fs::write(
        root.join("index.html"),
        "<!doctype html><title>desk-index</title>",
    )
    .unwrap();
    std::fs::write(
        root.join("assets").join("app-3f2a.js"),
        "export const desk = 1;",
    )
    .unwrap();
    let bundle = "export const row = { symbol: '005930', name: '삼성전자' };\n".repeat(64);
    std::fs::write(root.join("assets").join("index-9c1d.js"), &bundle).unwrap();
    std::fs::write(root.join("favicon.ico"), [0u8, 0, 1, 0]).unwrap();
    std::fs::write(
        repo.root().join("ui").join("desk").join("secret.txt"),
        "outside dist",
    )
    .unwrap();

    let index = get_with(addr, "/", &[("Accept-Encoding", "br, gzip")]).await;
    assert_eq!(index.status, 200);
    assert_eq!(
        index.header("content-type"),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(index.header("cache-control"), Some("no-cache"));
    assert_eq!(index.header("content-encoding"), None, "under 1 KB");
    assert!(String::from_utf8_lossy(&index.body).contains("desk-index"));
    let script = get_with(addr, "/assets/app-3f2a.js", &[("Accept-Encoding", "br")]).await;
    assert_eq!(script.status, 200);
    assert_eq!(
        script.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert_eq!(
        script.header("cache-control"),
        Some("public, max-age=31536000, immutable")
    );
    assert_eq!(script.header("content-encoding"), None, "under 1 KB");
    assert_eq!(script.header("vary"), None, "one representation only");
    // A hashed bundle over 1 KB: compressed once, sent as the client accepts.
    for (accept, coding) in [("br", Some("br")), ("gzip", Some("gzip")), ("", None)] {
        let reply = if accept.is_empty() {
            get(addr, "/assets/index-9c1d.js").await
        } else {
            get_with(
                addr,
                "/assets/index-9c1d.js",
                &[("Accept-Encoding", accept)],
            )
            .await
        };
        assert_eq!(reply.status, 200, "{accept}");
        assert_eq!(reply.header("content-encoding"), coding, "{accept}");
        assert_eq!(reply.header("vary"), Some("Accept-Encoding"));
        assert_eq!(
            reply.header("cache-control"),
            Some("public, max-age=31536000, immutable")
        );
        assert_eq!(reply.decoded(), bundle.as_bytes(), "{accept}");
        if coding.is_some() {
            assert!(reply.body.len() < bundle.len());
        }
    }
    assert_eq!(
        get(addr, "/favicon.ico").await.header("content-type"),
        Some("image/x-icon")
    );
    // A missing hashed asset is 404, never index.html served as JavaScript.
    assert_eq!(get(addr, "/assets/app-0000.js").await.status, 404);
    // SPA routes, including a US ticker with a dot, fall back to index.html.
    for path in ["/brief", "/analysis/US/BRK.B", "/auto/kr?x=1"] {
        let reply = get(addr, path).await;
        assert_eq!(reply.status, 200, "{path}");
        assert!(
            String::from_utf8_lossy(&reply.body).contains("desk-index"),
            "{path}"
        );
    }
    // Nothing outside the build directory is reachable.
    for path in [
        "/assets/%2e%2e/index.html",
        "/%2e%2e/secret.txt",
        "/..%2Fsecret.txt",
        "/assets/..%5Csecret.txt",
        "/.git/config",
    ] {
        let reply = get(addr, path).await;
        assert!(
            !String::from_utf8_lossy(&reply.body).contains("outside dist"),
            "{path} escaped the build directory"
        );
        assert_eq!(reply.status, 404, "{path}");
    }
    running.stop().await.unwrap();
}

async fn next_text<S>(socket: &mut S) -> Value
where
    S: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        let message = tokio::time::timeout(Duration::from_secs(10), socket.next())
            .await
            .expect("a message within 10 s")
            .expect("socket open")
            .expect("frame");
        if let Message::Text(text) = message {
            return serde_json::from_str(text.as_str()).unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_says_hello_then_invalidates_on_change() {
    let repo = LegacyRepo::full("ws");
    let running = serve(&repo).await;
    let addr = running.addr;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws/v1"))
        .await
        .unwrap();
    let hello = next_text(&mut socket).await;
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["topics"], json!(["safety", "index_strip", "symbols"]));
    let seq = hello["seq"].as_u64().unwrap();

    // The operator re-arms the kill switch with a new reason: the safety read
    // model changes and the invalidation names the snapshot a GET then returns.
    // (The fixture's own switch auto-releases on the wall clock, so a reason
    // only this test writes is the change it waits for.)
    repo.write(
        SourceId::KillSwitch,
        "{\"active\": true, \"reason\": \"ws-test\"}",
    );
    let mut last_seq = seq;
    loop {
        let message = next_text(&mut socket).await;
        assert_eq!(message["type"], "invalidate");
        let this_seq = message["seq"].as_u64().unwrap();
        assert_eq!(
            this_seq,
            last_seq + 1,
            "seq has no gap for a client that keeps up"
        );
        last_seq = this_seq;
        if message["topic"] != "safety" {
            continue;
        }
        assert_eq!(message["snapshot_id"].as_str().unwrap().len(), 16);
        let safety = get(addr, "/api/v1/safety").await.json();
        if safety["data"]["kill"]["reason"] == "ws-test" {
            assert_eq!(safety["snapshot_id"], message["snapshot_id"]);
            break;
        }
    }

    // A new universe master invalidates `symbols` with the dictionary's new id.
    repo.write(
        SourceId::UsUniverseMaster,
        "{\"symbols\": [{\"symbol\": \"NVDA\", \"name\": \"NVIDIA\"}]}",
    );
    let symbols = loop {
        let message = next_text(&mut socket).await;
        assert_eq!(message["seq"].as_u64().unwrap(), last_seq + 1);
        last_seq += 1;
        if message["topic"] == "symbols" {
            break message;
        }
    };
    let dictionary = get(addr, "/api/v1/symbols/dictionary").await.json();
    assert_eq!(dictionary["snapshot_id"], symbols["snapshot_id"]);
    assert_eq!(dictionary["data"]["universe_count"], 13);

    running.stop().await.unwrap();
    // Stopping closes the socket.
    let closed = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match socket.next().await {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return,
                Some(Ok(_)) => {}
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "the socket closes when the server stops");
}

/// §14 slow consumer, over real sockets: a client that completes the upgrade
/// and then never reads fills its TCP buffers and its 64-message queue; the
/// hub drops it alone — the next broadcast is never held up — and the server
/// closes its socket, while a client that reads keeps every message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_websocket_client_that_stops_reading_is_dropped_alone() {
    let repo = LegacyRepo::full("ws-slow");
    let running = serve(&repo).await;
    let addr = running.addr;
    let hub = std::sync::Arc::clone(running.hub());

    let (mut healthy, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws/v1"))
        .await
        .unwrap();
    assert_eq!(next_text(&mut healthy).await["type"], "hello");
    let (seen_tx, mut seen) = tokio::sync::mpsc::unbounded_channel::<u64>();
    let reader = tokio::spawn(async move {
        while let Some(Ok(message)) = healthy.next().await {
            if let Message::Text(text) = message {
                let value: Value = serde_json::from_str(text.as_str()).unwrap();
                if let Some(seq) = value["seq"].as_u64() {
                    let _ = seen_tx.send(seq);
                }
            }
        }
    });

    // The slow client: a raw upgrade with a small receive buffer, then silence.
    let socket = TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(4096).unwrap();
    let mut slow = socket.connect(addr).await.unwrap();
    slow.write_all(
        format!(
            "GET /ws/v1 HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0u8; 1];
        tokio::time::timeout(Duration::from_secs(10), slow.read_exact(&mut byte))
            .await
            .expect("upgrade answer within 10 s")
            .unwrap();
        head.push(byte[0]);
    }
    assert!(
        String::from_utf8_lossy(&head).starts_with("HTTP/1.1 101"),
        "{}",
        String::from_utf8_lossy(&head)
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while hub.stats().clients < 2 {
        assert!(Instant::now() < deadline, "the raw client never subscribed");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // Paced bursts: the reading client drains each burst before the next, so
    // only the silent one can fall 64 messages behind.
    let payload = "x".repeat(2048);
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut broadcasts = 0u64;
    while hub.stats().dropped == 0 {
        assert!(
            Instant::now() < deadline,
            "the silent client was never dropped after {broadcasts} broadcasts"
        );
        let mut last = 0;
        for _ in 0..16 {
            last = hub.broadcast("safety", &payload).seq;
            broadcasts += 1;
        }
        wait_for(&mut seen, last).await;
    }
    let stats = hub.stats();
    assert_eq!(stats.dropped, 1, "only the silent client");
    assert_eq!(stats.clients, 1, "the reading client stays");
    let after = hub.broadcast("safety", "after-drop");
    assert_eq!(after.delivered, 1);
    wait_for(&mut seen, after.seq).await;
    let health = get(addr, "/api/v1/health").await.json();
    assert_eq!(health["data"]["ws"]["dropped"], 1);
    assert_eq!(health["data"]["ws"]["clients"], 1);

    // The server closed the silent socket: what was buffered drains, then EOF.
    let closed = tokio::time::timeout(Duration::from_secs(10), async {
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            match slow.read(&mut buffer).await {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "the dropped client's socket is closed");

    running.stop().await.unwrap();
    reader.await.unwrap();
}

/// Waits until the reading client has received `seq`.
async fn wait_for(seen: &mut tokio::sync::mpsc::UnboundedReceiver<u64>, seq: u64) {
    loop {
        let got = tokio::time::timeout(Duration::from_secs(10), seen.recv())
            .await
            .expect("the reading client keeps receiving")
            .expect("the reading client is still connected");
        if got >= seq {
            return;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_websocket_from_a_foreign_origin_is_refused() {
    let repo = LegacyRepo::full("ws-origin");
    let running = serve(&repo).await;
    let addr = running.addr;
    let mut request = format!("ws://{addr}/ws/v1").into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Origin", "http://evil.example".parse().unwrap());
    match tokio_tungstenite::connect_async(request).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => {
            assert_eq!(response.status().as_u16(), 403);
        }
        other => panic!(
            "a foreign origin must be refused, got {:?}",
            other.map(|_| ())
        ),
    }
    let mut request = format!("ws://{addr}/ws/v1").into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Origin", "http://localhost:5173".parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    assert_eq!(next_text(&mut socket).await["type"], "hello");
    running.stop().await.unwrap();
}

#[test]
fn options_refuse_non_loopback_binds_and_bad_arguments() {
    let repo = LegacyRepo::empty("options");
    let root = repo.root().display().to_string();
    let parse = |args: &[&str]| ServeConfig::from_args(args.iter().map(|a| a.to_string()));
    let config = parse(&["--repo-root", &root]).unwrap();
    assert_eq!(config.bind.to_string(), "127.0.0.1:9120");
    assert_eq!(config.poll, Duration::from_millis(1000));
    assert!(
        config
            .assets
            .ends_with(PathBuf::from("ui").join("desk").join("dist"))
    );
    for bind in [
        "0.0.0.0:9120",
        "[::1]:9120",
        "127.0.0.2:9120",
        "10.0.0.5:80",
    ] {
        assert!(
            matches!(
                parse(&["--repo-root", &root, "--bind", bind]),
                Err(ServeError::Bind(_))
            ),
            "{bind}"
        );
    }
    assert!(matches!(parse(&[]), Err(ServeError::Usage(_))));
    assert!(matches!(
        parse(&["--repo-root", &root, "--repo-root", &root]),
        Err(ServeError::Usage(_))
    ));
    assert!(matches!(
        parse(&["--repo-root", &root, "--poll-ms", "5"]),
        Err(ServeError::Usage(_))
    ));
    assert!(matches!(
        parse(&["--repo-root", &root, "--listen", "x"]),
        Err(ServeError::Usage(_))
    ));
}

#[test]
fn the_executable_refuses_a_non_loopback_bind_and_keeps_the_supervised_path() {
    let repo = LegacyRepo::empty("exe");
    let root = repo.root().display().to_string();
    let exe = env!("CARGO_BIN_EXE_stock-surface");
    for bind in ["0.0.0.0:0", "[::1]:0"] {
        let output = Command::new(exe)
            .args(["serve", "--repo-root", &root, "--bind", bind])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{bind}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("bind refused"), "{bind}: {stderr}");
    }
    // Without `serve`, the executable is still the supervised service and asks for its state directory.
    let output = Command::new(exe).output().unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("<state-directory>"), "{stderr}");
    // `serve` without `--repo-root` is a state directory named `serve`: the
    // supervised service, which refuses to start without its deployment.
    let output = Command::new(exe).arg("serve").output().unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--deployment"), "{stderr}");
    assert!(!stderr.contains("stock-surface serve refused"), "{stderr}");
}
