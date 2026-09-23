//! Axum routes of `stock-surface serve` (`plan/UI.md` §14).
//!
//! | route | answer |
//! |---|---|
//! | `GET /api/v1/health` | `ui.health.v1` (built per request: `importer`, `ws`) |
//! | `GET /api/v1/safety` | `ui.safety.v1` |
//! | `GET /api/v1/index-strip` | `ui.index_strip.v1` |
//! | `GET /api/v1/symbols/search?q=&limit=` | `ui.symbol_search.v1` |
//! | `GET /api/v1/symbols/dictionary` | `ui.symbol_dictionary.v1` |
//! | `GET /ws/v1` | `hello` then `invalidate` messages |
//! | any method on any other `/api/*` or `/ws/*` path | `404` JSON |
//! | another method on a route above | `405` |
//! | everything else, `GET`/`HEAD` | `ui/desk/dist`: an existing file; `/assets/*` strictly (`404` when missing); other paths fall back to `index.html`; `503` JSON while the directory is missing |
//! | everything else, another method | `405` JSON |
//!
//! There is no write route. Every request must name a loopback `Host`
//! (DNS-rebinding guard) and a WebSocket upgrade from a browser must come
//! from a loopback `Origin`.
//!
//! Responses carry `ETag: W/"<snapshot_id>"`, answer a matching
//! `If-None-Match` with `304`, and send the br or gzip body prepared when the
//! snapshot was built if `Accept-Encoding` allows (`Vary: Accept-Encoding`).
//! A static file in a text format over 1 KB is compressed once when it is read
//! (`/assets/*` at start, anything else on its first request or after it
//! changes). `/assets/*` are served `public, max-age=31536000, immutable`;
//! `index.html` and the other root files `no-cache`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::rejection::QueryRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use serde_json::{Value, json};

use super::envelope::{Effort, Encoded, Published};
use super::hub::Hub;
use super::materializer::{Store, now_us};
use super::models;
use crate::legacy_import::py::rfc3339_micros;
use crate::legacy_import::universe::{self, DEFAULT_LIMIT};

/// Shared by every handler.
#[derive(Clone)]
pub struct AppState {
    /// Published read models.
    pub store: Arc<Store>,
    /// WebSocket fan-out.
    pub hub: Arc<Hub>,
    /// `ui/desk/dist` and its compressed-file cache.
    pub assets: Arc<Assets>,
}

/// The router.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/safety", get(safety))
        .route("/api/v1/index-strip", get(index_strip))
        .route("/api/v1/symbols/search", get(search))
        .route("/api/v1/symbols/dictionary", get(dictionary))
        .route("/ws/v1", get(websocket))
        .fallback(fallback)
        .layer(middleware::from_fn(loopback_host))
        .with_state(state)
}

fn json_error(status: StatusCode, code: &str, message: &str) -> Response {
    let body = json!({"error_code": code, "error": message}).to_string();
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    response
}

/// `If-None-Match` names `id` (quoted or not, weak or strong, in a list, or `*`).
/// Weak comparison: `W/"id"` and `"id"` both match.
fn if_none_match(headers: &HeaderMap, id: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|tag| {
            if tag == "*" {
                return true;
            }
            let tag = tag.strip_prefix("W/").unwrap_or(tag);
            let tag = tag
                .strip_prefix('"')
                .and_then(|inner| inner.strip_suffix('"'))
                .unwrap_or(tag);
            tag == id
        })
}

/// A content coding the client accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coding {
    /// `br`.
    Br,
    /// `gzip`.
    Gzip,
}

/// `Accept-Encoding` → the codings the client accepts, best first (highest
/// `q`, `br` before `gzip` on a tie). `*` covers a coding not listed; `q=0`
/// refuses one.
pub fn accepted_codings(headers: &HeaderMap) -> Vec<Coding> {
    let (mut br, mut gzip, mut star) = (None::<f32>, None::<f32>, None::<f32>);
    for value in headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
    {
        for item in value.split(',') {
            let mut parts = item.split(';');
            let coding = parts.next().unwrap_or("").trim().to_ascii_lowercase();
            let q = parts
                .filter_map(|param| param.trim().strip_prefix("q="))
                .map(|q| q.trim().parse::<f32>().unwrap_or(0.0))
                .next()
                .unwrap_or(1.0);
            match coding.as_str() {
                "br" => br = Some(q),
                "gzip" | "x-gzip" => gzip = Some(q),
                "*" => star = Some(q),
                _ => {}
            }
        }
    }
    let q_br = br.or(star).unwrap_or(0.0);
    let q_gzip = gzip.or(star).unwrap_or(0.0);
    let mut accepted: Vec<(Coding, f32)> = [(Coding::Br, q_br), (Coding::Gzip, q_gzip)]
        .into_iter()
        .filter(|(_, q)| *q > 0.0)
        .collect();
    accepted.sort_by(|a, b| b.1.total_cmp(&a.1));
    accepted.into_iter().map(|(coding, _)| coding).collect()
}

/// The best variant of `body` the client accepts: `(bytes, Content-Encoding)`.
fn pick<'a>(
    identity: &'a Bytes,
    encoded: &'a Encoded,
    headers: &HeaderMap,
) -> (&'a Bytes, Option<&'static str>) {
    for coding in accepted_codings(headers) {
        match coding {
            Coding::Br => {
                if let Some(br) = &encoded.br {
                    return (br, Some("br"));
                }
            }
            Coding::Gzip => {
                if let Some(gzip) = &encoded.gzip {
                    return (gzip, Some("gzip"));
                }
            }
        }
    }
    (identity, None)
}

/// The envelope bytes (compressed when accepted), or `304` when the client
/// already has them.
fn respond(published: &Published, headers: &HeaderMap) -> Response {
    let Ok(etag) = HeaderValue::from_str(&format!("W/\"{}\"", published.snapshot_id)) else {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "ETAG_INVALID",
            "snapshot_id is not a header value",
        );
    };
    let mut response = if if_none_match(headers, &published.snapshot_id) {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        response
    } else {
        let (body, coding) = pick(&published.body, &published.encoded, headers);
        let mut response = Response::new(Body::from(body.clone()));
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        if let Some(coding) = coding {
            headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static(coding));
        }
        response
    };
    let headers = response.headers_mut();
    headers.insert(header::ETAG, etag);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    response
}

/// `ui.health.v1`: the importer's part plus what only the request time
/// knows — whether the importer is still ticking, and the WebSocket counters.
async fn health(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let now = now_us();
    let core = state.store.health();
    let mut data = core.data.clone();
    let (alive, last_tick_us) = state.store.importer_status(now);
    let stats = state.hub.stats();
    let importer_blank = match (alive, last_tick_us) {
        (true, _) => None,
        (false, None) => Some("임포터가 아직 한 번도 틱을 마치지 못함".to_string()),
        (false, Some(at)) => Some(format!(
            "임포터 멈춤 — 마지막 완료 틱 {}초 전(게시된 스냅샷은 그 시점에 동결)",
            (now - at) / 1_000_000
        )),
    };
    if let Value::Object(map) = &mut data {
        map.insert(
            "ws".to_string(),
            json!({"clients": stats.clients, "sent": stats.sent, "dropped": stats.dropped}),
        );
        map.insert(
            "importer".to_string(),
            json!({
                "alive": alive,
                "last_tick_at": last_tick_us.and_then(rfc3339_micros),
                "blank_reason": importer_blank,
            }),
        );
    }
    let published = Published::build(
        models::HEALTH,
        &data,
        &core.files,
        now,
        String::new(),
        Effort::Dynamic,
    );
    respond(&published, &headers)
}

async fn safety(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.safety(), &headers)
}

async fn index_strip(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.index_strip(), &headers)
}

async fn dictionary(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.dictionary(), &headers)
}

/// FastAPI `limit: int`: an integer literal (surrounding whitespace allowed);
/// out-of-range values saturate before the `[1, 50]` clamp.
fn parse_limit(raw: &str) -> Option<i64> {
    let text = raw.trim();
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(match digits.parse::<i64>() {
        Ok(value) if negative => -value,
        Ok(value) => value,
        Err(_) if negative => i64::MIN,
        Err(_) => i64::MAX,
    })
}

async fn search(
    State(state): State<AppState>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
    headers: HeaderMap,
) -> Response {
    let Ok(Query(pairs)) = query else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "INVALID_QUERY",
            "query string is not form-encoded",
        );
    };
    // Starlette keeps the last value of a repeated parameter.
    let last = |key: &str| {
        pairs
            .iter()
            .rev()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    };
    let limit = match last("limit") {
        None => DEFAULT_LIMIT,
        Some(raw) => match parse_limit(raw) {
            Some(limit) => limit,
            None => {
                return json_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "INVALID_LIMIT",
                    "limit must be an integer",
                );
            }
        },
    };
    let universe = state.store.universe();
    let result = universe::search(&universe.kr, &universe.us, last("q").unwrap_or(""), limit);
    let published = Published::build(
        models::SYMBOL_SEARCH,
        &models::search_data(&result),
        &universe.files,
        now_us(),
        String::new(),
        Effort::Dynamic,
    );
    respond(&published, &headers)
}

/// The host part of a `Host`/authority value is `127.0.0.1`, `localhost` or `[::1]`.
fn loopback_authority(authority: &str) -> bool {
    let host = if let Some(rest) = authority.strip_prefix('[') {
        match rest.split_once(']') {
            Some((inner, _)) => inner,
            None => return false,
        }
    } else {
        authority
            .rsplit_once(':')
            .map_or(authority, |(host, _)| host)
    };
    let host = host.to_ascii_lowercase();
    matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1")
}

/// Every request must address this machine by a loopback name: a page on
/// another origin that rebinds its DNS to 127.0.0.1 still sends its own Host.
async fn loopback_host(request: Request, next: Next) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    if !host.is_some_and(loopback_authority) {
        return json_error(
            StatusCode::FORBIDDEN,
            "HOST_NOT_LOOPBACK",
            "Host must be 127.0.0.1, localhost or [::1]",
        );
    }
    next.run(request).await
}

/// `Origin: http(s)://<loopback>[:port]`.
fn loopback_origin(origin: &str) -> bool {
    let Some((scheme, rest)) = origin.split_once("://") else {
        return false;
    };
    matches!(scheme, "http" | "https") && !rest.contains('/') && loopback_authority(rest)
}

async fn websocket(
    State(state): State<AppState>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if let Some(origin) = headers.get(header::ORIGIN)
        && !origin.to_str().is_ok_and(loopback_origin)
    {
        return json_error(
            StatusCode::FORBIDDEN,
            "ORIGIN_NOT_LOOPBACK",
            "WebSocket Origin must be a loopback page",
        );
    }
    let hub = Arc::clone(&state.hub);
    upgrade
        .max_message_size(4096)
        .max_frame_size(4096)
        .on_upgrade(move |socket| client(socket, hub))
}

/// One WebSocket client: `hello`, then its queue, until it closes, errs or
/// the hub drops it as a slow consumer (the kill signal also interrupts a
/// send that the client stopped reading).
async fn client(mut socket: WebSocket, hub: Arc<Hub>) {
    let Some(mut subscription) = hub.subscribe() else {
        let _ = socket.send(Message::Close(None)).await;
        return;
    };
    let hello = Hub::hello(subscription.seq);
    if socket.send(Message::Text(hello.into())).await.is_ok() {
        loop {
            tokio::select! {
                () = subscription.kill.notified() => break,
                message = subscription.receiver.recv() => {
                    let Some(text) = message else { break };
                    tokio::select! {
                        sent = socket.send(Message::Text(text.as_ref().into())) => {
                            if sent.is_err() {
                                break;
                            }
                        }
                        () = subscription.kill.notified() => break,
                    }
                }
                incoming = socket.recv() => match incoming {
                    None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                    // Text/binary from the client carry nothing; pings are answered by the codec.
                    Some(Ok(_)) => {}
                },
            }
        }
    }
    hub.unsubscribe(subscription.id);
}

fn under(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

async fn fallback(
    State(state): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let path = uri.path().to_string();
    if under(&path, "/api") || under(&path, "/ws") {
        return json_error(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "no such read-model route",
        );
    }
    if method != Method::GET && method != Method::HEAD {
        return json_error(
            StatusCode::METHOD_NOT_ALLOWED,
            "METHOD_NOT_ALLOWED",
            "the read model has no write route",
        );
    }
    let assets = Arc::clone(&state.assets);
    match tokio::task::spawn_blocking(move || assets.serve(&path, &headers)).await {
        Ok(response) => response,
        Err(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "STATIC_TASK_FAILED",
            "static file task failed",
        ),
    }
}

/// Percent-decodes one path segment; `None` for a malformed escape or non-UTF-8.
fn decode_segment(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = segment.get(index + 1..index + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The request path as file-name segments, refusing traversal, hidden
/// files, drive/stream syntax and separators smuggled inside a segment.
fn segments(path: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for raw in path.split('/').filter(|segment| !segment.is_empty()) {
        let segment = decode_segment(raw)?;
        if segment.starts_with('.')
            || segment
                .chars()
                .any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control())
        {
            return None;
        }
        out.push(segment);
    }
    Some(out)
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

fn content_type(path: &Path) -> &'static str {
    match extension(path).as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        "xml" => "application/xml",
        "arrow" => "application/vnd.apache.arrow.file",
        _ => "application/octet-stream",
    }
}

/// Formats that are not already compressed.
fn compressible(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "html"
            | "js"
            | "mjs"
            | "css"
            | "json"
            | "map"
            | "webmanifest"
            | "svg"
            | "ttf"
            | "otf"
            | "wasm"
            | "txt"
            | "xml"
            | "arrow"
    )
}

/// One file of `ui/desk/dist`, as last read.
struct Asset {
    len: u64,
    modified: Option<SystemTime>,
    body: Bytes,
    encoded: Encoded,
    content_type: &'static str,
}

/// `ui/desk/dist` with a cache of every file served, `/assets/*` compressed.
pub struct Assets {
    root: PathBuf,
    cache: Mutex<HashMap<PathBuf, Arc<Asset>>>,
}

impl Assets {
    /// The build directory (it may not exist yet).
    pub fn new(root: PathBuf) -> Assets {
        Assets {
            root,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Reads and compresses every file under `<root>/assets` (start-up).
    /// Returns how many files were prepared.
    pub fn warm(&self) -> usize {
        let Ok(root) = self.root.canonicalize() else {
            return 0;
        };
        let mut pending = vec![root.join("assets")];
        let mut prepared = 0;
        while let Some(dir) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => pending.push(path),
                    Ok(kind) if kind.is_file() && self.load(&path).is_some() => prepared += 1,
                    _ => {}
                }
            }
        }
        prepared
    }

    /// The cached file, re-read (and, when compressible and over
    /// [`super::envelope::COMPRESS_MIN_BYTES`], compressed) when its length or
    /// mtime changed.
    fn load(&self, path: &Path) -> Option<Arc<Asset>> {
        let metadata = std::fs::metadata(path).ok()?;
        let (len, modified) = (metadata.len(), metadata.modified().ok());
        let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(asset) = cache.get(path)
            && asset.len == len
            && asset.modified == modified
        {
            return Some(Arc::clone(asset));
        }
        drop(cache);
        let body = std::fs::read(path).ok()?;
        let encoded = if compressible(path) {
            Encoded::of(&body, Effort::Published)
        } else {
            Encoded::default()
        };
        let asset = Arc::new(Asset {
            len,
            modified,
            body: Bytes::from(body),
            encoded,
            content_type: content_type(path),
        });
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.to_path_buf(), Arc::clone(&asset));
        Some(asset)
    }

    fn file_response(&self, path: &Path, immutable: bool, headers: &HeaderMap) -> Response {
        let Some(asset) = self.load(path) else {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "STATIC_UNREADABLE",
                "static file could not be read",
            );
        };
        let (body, coding) = pick(&asset.body, &asset.encoded, headers);
        let mut response = Response::new(Body::from(body.clone()));
        let out = response.headers_mut();
        out.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(asset.content_type),
        );
        out.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(if immutable {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache"
            }),
        );
        out.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        if asset.encoded.br.is_some() || asset.encoded.gzip.is_some() {
            out.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
        }
        if let Some(coding) = coding {
            out.insert(header::CONTENT_ENCODING, HeaderValue::from_static(coding));
        }
        response
    }

    /// An existing file; `/assets/*` strictly (a missing hashed asset is
    /// `404`, never `index.html`); every other path falls back to `index.html`
    /// (SPA routes such as `/analysis/US/BRK.B`).
    fn serve(&self, path: &str, headers: &HeaderMap) -> Response {
        let Ok(canonical_root) = self.root.canonicalize() else {
            return json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "ASSETS_MISSING",
                &format!(
                    "정적 자산 디렉터리 없음: {} — ui/desk 빌드 전",
                    self.root.display()
                ),
            );
        };
        let Some(parts) = segments(path) else {
            return json_error(StatusCode::NOT_FOUND, "NOT_FOUND", "no such file");
        };
        let is_asset = parts.first().is_some_and(|first| first == "assets");
        if !parts.is_empty() {
            let candidate = parts
                .iter()
                .fold(canonical_root.clone(), |acc, part| acc.join(part));
            if let Ok(resolved) = candidate.canonicalize()
                && resolved.starts_with(&canonical_root)
                && resolved.is_file()
            {
                return self.file_response(&resolved, is_asset, headers);
            }
            if is_asset {
                return json_error(StatusCode::NOT_FOUND, "NOT_FOUND", "no such asset");
            }
        }
        let index = canonical_root.join("index.html");
        if index.is_file() {
            return self.file_response(&index, false, headers);
        }
        json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "ASSETS_MISSING",
            &format!(
                "index.html 없음: {} — ui/desk 빌드 전",
                canonical_root.display()
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn etag_matching_accepts_quoted_weak_listed_and_star() {
        let mut headers = HeaderMap::new();
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("W/\"abc\""));
        assert!(if_none_match(&headers, "abc"));
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"abc\""));
        assert!(if_none_match(&headers, "abc"));
        headers.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_static("W/\"x\", abc"),
        );
        assert!(if_none_match(&headers, "abc"));
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("*"));
        assert!(if_none_match(&headers, "abc"));
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"abd\""));
        assert!(!if_none_match(&headers, "abc"));
    }

    #[test]
    fn accept_encoding_negotiation() {
        let accepted = |value: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static(value));
            accepted_codings(&headers)
        };
        assert_eq!(
            accepted("gzip, deflate, br, zstd"),
            [Coding::Br, Coding::Gzip]
        );
        assert_eq!(accepted("gzip"), [Coding::Gzip]);
        assert_eq!(accepted("br;q=0.5, gzip;q=0.9"), [Coding::Gzip, Coding::Br]);
        assert_eq!(accepted("br;q=0, gzip"), [Coding::Gzip]);
        assert_eq!(accepted("identity"), []);
        assert_eq!(accepted("*"), [Coding::Br, Coding::Gzip]);
        assert_eq!(accepted("*;q=0.1, br;q=0"), [Coding::Gzip]);
        assert_eq!(accepted_codings(&HeaderMap::new()), []);
    }

    #[test]
    fn loopback_names_only() {
        for (authority, expected) in [
            ("127.0.0.1:9120", true),
            ("localhost:5173", true),
            ("LOCALHOST", true),
            ("[::1]:9120", true),
            ("127.0.0.2:9120", false),
            ("evil.example:9120", false),
            ("[::2]:1", false),
            ("", false),
        ] {
            assert_eq!(loopback_authority(authority), expected, "{authority}");
        }
        assert!(loopback_origin("http://127.0.0.1:5173"));
        assert!(!loopback_origin("http://evil.example"));
        assert!(!loopback_origin("null"));
    }

    #[test]
    fn limit_parsing_saturates() {
        assert_eq!(parse_limit("30"), Some(30));
        assert_eq!(parse_limit(" -3 "), Some(-3));
        assert_eq!(parse_limit("99999999999999999999"), Some(i64::MAX));
        assert_eq!(parse_limit("3.5"), None);
        assert_eq!(parse_limit(""), None);
    }

    #[test]
    fn traversal_and_hidden_segments_are_refused() {
        assert_eq!(
            segments("/assets/app.js"),
            Some(vec!["assets".into(), "app.js".into()])
        );
        assert_eq!(segments("/assets/%2e%2e/secret"), None);
        assert_eq!(segments("/../x"), None);
        assert_eq!(segments("/a%5Cb"), None);
        assert_eq!(segments("/C:%5Cwindows"), None);
        assert_eq!(segments("/.env"), None);
        assert_eq!(segments("/%zz"), None);
        assert_eq!(
            segments("/analysis/US/BRK.B"),
            Some(vec!["analysis".into(), "US".into(), "BRK.B".into()])
        );
    }
}
