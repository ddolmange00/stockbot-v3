//! Offline servers for the golden tests.
//!
//! Every test in this crate runs against a loopback socket started here. No
//! test opens a KIS endpoint, reads an env file from the repository, or needs a
//! credential: the approval key is injected and the "provider" is a few hundred
//! lines of tokio. A live smoke test against a real account is an owner-approved
//! action and deliberately has no automated entry point.

// Each golden file uses a subset of these helpers; the module is compiled once
// per test binary, so the unused half is genuinely unused there.
#![allow(dead_code)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::sink::SinkExt;
use futures_util::stream::StreamExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc};
use tokio_tungstenite::tungstenite::Message;

/// Bounded capacity of every test channel — the crate forbids unbounded ones
/// and the tests hold to the same rule.
const TEST_CHANNEL_CAPACITY: usize = 256;

/// What the mock server saw the client send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FromClient {
    /// A text frame (a subscribe or unsubscribe payload).
    Text(String),
    /// A pong, with its payload.
    Pong(Vec<u8>),
}

impl FromClient {
    /// The text of a text frame, or `None`.
    pub fn text(&self) -> Option<&str> {
        match self {
            FromClient::Text(text) => Some(text),
            FromClient::Pong(_) => None,
        }
    }
}

/// A loopback websocket server.
pub struct MockWs {
    url: String,
    from_client: mpsc::Receiver<FromClient>,
    outbound: broadcast::Sender<String>,
    connections: Arc<AtomicUsize>,
}

impl MockWs {
    /// Starts a server that serves every connection.
    pub async fn start() -> MockWs {
        MockWs::with_drops(0).await
    }

    /// Starts a server that closes the first `drop_first` connections without a
    /// handshake, then serves normally. That is what a provider outage looks
    /// like from the client side.
    pub async fn with_drops(drop_first: usize) -> MockWs {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback listener");
        let addr: SocketAddr = listener.local_addr().expect("listener address");
        let (tx, from_client) = mpsc::channel(TEST_CHANNEL_CAPACITY);
        let (outbound, _) = broadcast::channel(TEST_CHANNEL_CAPACITY);
        let connections = Arc::new(AtomicUsize::new(0));

        let accept_connections = Arc::clone(&connections);
        let accept_outbound = outbound.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _peer)) = listener.accept().await else {
                    return;
                };
                let index = accept_connections.fetch_add(1, Ordering::SeqCst);
                if index < drop_first {
                    // Closed before the websocket handshake: `connect_async`
                    // fails and the client's reconnect ladder advances.
                    drop(stream);
                    continue;
                }
                let tx = tx.clone();
                let rx = accept_outbound.subscribe();
                tokio::spawn(serve(stream, tx, rx));
            }
        });

        MockWs {
            url: format!("ws://{addr}"),
            from_client,
            outbound,
            connections,
        }
    }

    /// `ws://127.0.0.1:<port>`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Connections accepted so far, including the dropped ones.
    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    /// Pushes a line to every live connection. A line sent before the client
    /// connects is lost, so tests send after observing a subscribe.
    pub fn push(&self, line: impl Into<String>) {
        // `Err` only means nobody is connected yet, which the caller decides
        // about; the tests always wait for a subscribe first.
        let _ = self.outbound.send(line.into());
    }

    /// Next thing the client sent, or `None` once the server is gone.
    pub async fn next_from_client(&mut self) -> Option<FromClient> {
        self.from_client.recv().await
    }

    /// Next text frame from the client, skipping pongs.
    pub async fn next_text(&mut self) -> Option<String> {
        while let Some(item) = self.from_client.recv().await {
            if let FromClient::Text(text) = item {
                return Some(text);
            }
        }
        None
    }

    /// Waits for `count` text frames.
    pub async fn take_text(&mut self, count: usize) -> Vec<String> {
        let mut out = Vec::with_capacity(count);
        while out.len() < count {
            match self.next_text().await {
                Some(text) => out.push(text),
                None => break,
            }
        }
        out
    }
}

async fn serve(
    stream: TcpStream,
    tx: mpsc::Sender<FromClient>,
    mut outbound: broadcast::Receiver<String>,
) {
    let Ok(socket) = tokio_tungstenite::accept_async(stream).await else {
        return;
    };
    let (mut sink, mut source) = socket.split();
    loop {
        tokio::select! {
            incoming = source.next() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    if tx.send(FromClient::Text(text.to_string())).await.is_err() {
                        return;
                    }
                }
                Some(Ok(Message::Pong(payload))) => {
                    if tx.send(FromClient::Pong(payload.to_vec())).await.is_err() {
                        return;
                    }
                }
                Some(Ok(_)) => {}
                Some(Err(_)) | None => return,
            },
            line = outbound.recv() => match line {
                Ok(line) => {
                    if sink.send(Message::text(line)).await.is_err() {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return,
            },
        }
    }
}

/// A loopback HTTP server that answers one canned response to every request.
pub struct MockHttp {
    base: String,
    requests: mpsc::Receiver<String>,
}

impl MockHttp {
    /// Starts a server answering `status` with `body`.
    pub async fn start(status: u16, body: &'static str) -> MockHttp {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback listener");
        let addr: SocketAddr = listener.local_addr().expect("listener address");
        let (tx, requests) = mpsc::channel(TEST_CHANNEL_CAPACITY);

        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _peer)) = listener.accept().await else {
                    return;
                };
                let tx = tx.clone();
                tokio::spawn(async move {
                    let mut buffer = Vec::new();
                    let mut chunk = [0_u8; 1024];
                    let mut header_end = None;
                    while header_end.is_none() {
                        let Ok(read) = stream.read(&mut chunk).await else {
                            return;
                        };
                        if read == 0 {
                            return;
                        }
                        buffer.extend_from_slice(&chunk[..read]);
                        header_end = find_header_end(&buffer);
                    }
                    let Some(head_len) = header_end else {
                        return;
                    };
                    let head = String::from_utf8_lossy(&buffer[..head_len]).to_string();
                    let content_length = content_length_of(&head);
                    while buffer.len() < head_len + content_length {
                        let Ok(read) = stream.read(&mut chunk).await else {
                            return;
                        };
                        if read == 0 {
                            break;
                        }
                        buffer.extend_from_slice(&chunk[..read]);
                    }
                    let request_body = String::from_utf8_lossy(&buffer[head_len..]).to_string();
                    let _ = tx.send(request_body).await;

                    let reason = if (200..300).contains(&status) {
                        "OK"
                    } else {
                        "ERROR"
                    };
                    let response = format!(
                        "HTTP/1.1 {status} {reason}\r\n\
                         content-type: application/json\r\n\
                         content-length: {}\r\n\
                         connection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.flush().await;
                    let _ = stream.shutdown().await;
                });
            }
        });

        MockHttp {
            base: format!("http://{addr}"),
            requests,
        }
    }

    /// `http://127.0.0.1:<port>`, usable as a `rest_base`.
    pub fn base(&self) -> &str {
        &self.base
    }

    /// Body of the next request the server received.
    pub async fn next_request_body(&mut self) -> Option<String> {
        self.requests.recv().await
    }
}

fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|index| index + 4)
}

fn content_length_of(head: &str) -> usize {
    head.lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            (name.trim().eq_ignore_ascii_case("content-length"))
                .then(|| value.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0)
}

/// Runs `body` with every `tracing` event **from this thread** captured, and
/// returns the text.
///
/// A redaction claim is about what reaches the log, so the goldens assert
/// against the emitted line rather than against the code that writes it.
///
/// The subscriber is installed **globally, once per test binary**, and routes
/// to a per-thread buffer. A thread-local `with_default` looked simpler but is
/// not reliable here: `tracing` short-circuits its macros on a cached global
/// max-level hint, and with the rest of the suite running in parallel that hint
/// can still read `OFF` when the scoped default is entered — the capture then
/// comes back empty at random.
pub fn capture_logs<T>(body: impl FnOnce() -> T) -> (T, String) {
    install_capture_subscriber();
    SINK.with(|sink| {
        *sink.borrow_mut() = Some(Arc::new(std::sync::Mutex::new(Vec::new())));
    });
    let outcome = body();
    let captured = SINK.with(|sink| {
        sink.borrow_mut()
            .take()
            .and_then(|buffer| {
                buffer
                    .lock()
                    .ok()
                    .map(|bytes| String::from_utf8_lossy(&bytes).to_string())
            })
            .unwrap_or_default()
    });
    (outcome, captured)
}

thread_local! {
    /// Where this thread's events go while a capture is active.
    static SINK: std::cell::RefCell<Option<Arc<std::sync::Mutex<Vec<u8>>>>> =
        const { std::cell::RefCell::new(None) };
}

/// Appends to the calling thread's buffer, discarding everything else.
struct ThreadSink;

impl std::io::Write for ThreadSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        SINK.with(|sink| {
            if let Some(buffer) = sink.borrow().as_ref()
                && let Ok(mut bytes) = buffer.lock()
            {
                bytes.extend_from_slice(buf);
            }
        });
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn install_capture_subscriber() {
    static INSTALLED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    INSTALLED.get_or_init(|| {
        let subscriber = tracing_subscriber::fmt()
            .with_writer(|| ThreadSink)
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        // Only one test binary thread reaches here first; a second attempt is
        // impossible behind the `OnceLock`, so a failure would mean something
        // else installed a global subscriber and the capture cannot work.
        tracing::subscriber::set_global_default(subscriber)
            .expect("no other global tracing subscriber in the test binary");
    });
}

/// A self-cleaning temp directory for lake commits.
pub struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    /// Creates `<temp>/stock-stream-tests/<tag>-<pid>-<n>`.
    pub fn new(tag: &str) -> TempRoot {
        static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
        let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir()
            .join("stock-stream-tests")
            .join(format!("{tag}-{}-{seq}", std::process::id()));
        std::fs::create_dir_all(&path).expect("create temp root");
        TempRoot { path }
    }

    /// The lake root.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_dir_all(&self.path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("temp cleanup failed for {}: {err}", self.path.display());
        }
    }
}

/// Fixture lines from the S8 E-3 pack, comments and blank lines removed.
///
/// The files live in `stock-provider/tests/fixtures/feed/` and are read, never
/// copied or modified: one fixture set must not drift into two.
pub fn provider_fixture_lines(name: &str) -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../stock-provider/tests/fixtures/feed")
        .join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("read fixture {}: {err}", path.display()));
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// Waits for a condition, polling on the (possibly virtual) clock.
pub async fn wait_until(mut predicate: impl FnMut() -> bool, limit: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + limit;
    while tokio::time::Instant::now() < deadline {
        if predicate() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    predicate()
}
