//! KIS REST quote calls: the tiered tape's minute bars and book snapshots
//! ([`crate::tape`]).
//!
//! The websocket carries at most 40 wire subscriptions per app key; the REST
//! quotation TRs have no subscription cap, only a per-app-key call rate. This
//! client is the one place the collector calls them, under the same rules as
//! the Python quote client (`python/stockbot_io/providers/kis.py`), because
//! both spend one app key's budget:
//!
//! * **Quote TRs only.** `GET` on a `/uapi/…/quotations/` path with an `FH`
//!   (domestic) or `HH` (overseas) TR id; anything else is refused before a
//!   socket opens. [`crate::config::StreamCredentials`] has no account field,
//!   so no order TR is expressible either.
//! * **One token per app key, shared.** KIS issues an access token at most once
//!   a minute per key (`EGW00133`) and every process of the key must use the
//!   one it issued. The token is read from — and a newly issued one written to
//!   — the Python client's cache file
//!   (`<cache_dir>/kis_token.<env>.<fp16>.json`, `{fingerprint, access_token,
//!   expires_at_iso}`, `fp16` = the first 16 hex of `sha256("<key>:<secret>")`),
//!   issuance under the same `.lock` file (exclusive, byte 0), re-checking the
//!   cache once the lock is held. The file holds a token: it is never logged.
//! * **Paced.** One call at a time, at most [`RestConfig::rate_per_sec`] per
//!   second, and on a rate refusal (`EGW00201`) the pace halves for
//!   [`RATE_PENALTY`] before it recovers. The app key's limit is the **sum**
//!   over every process that uses it (KIS: 20 calls/s per key in production),
//!   and the Python data jobs pace themselves at `0.07` s (≈ 14/s) each; the
//!   default here ([`DEFAULT_REST_RATE_PER_SEC`]) leaves them the rest. No
//!   cross-process bucket exists: a burst of both is absorbed by the refusal
//!   back-off on either side, and counted ([`RestStats::rate_limited`]).
//! * **No provider text.** An error carries the TR id, the HTTP status and
//!   KIS's `msg_cd` (a fixed code) only; a response body, a URL with its query
//!   and a `reqwest` error rendering are never kept.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use sha2::Digest;

use crate::config::{KisEnv, SecretString, StreamCredentials};
use crate::error::StreamError;
use crate::wall_clock_ns;

/// Token issuance endpoint.
pub const TOKEN_PATH: &str = "/oauth2/tokenP";
/// `msg_cd` of an expired or revoked token: re-read the cache or re-issue once.
pub const TOKEN_EXPIRED_CODES: [&str; 2] = ["EGW00121", "EGW00123"];
/// `msg_cd` of a per-second rate refusal.
pub const RATE_LIMIT_CODE: &str = "EGW00201";
/// Calls per second this process spends of the app key's budget. `[U]`: KIS
/// production allows 20 per key in total; the Python data jobs pace at ≈ 14/s
/// each when they run.
pub const DEFAULT_REST_RATE_PER_SEC: u32 = 8;
/// How long a rate refusal halves the pace.
pub const RATE_PENALTY: Duration = Duration::from_secs(30);
/// Per-call timeout.
pub const REST_TIMEOUT: Duration = Duration::from_secs(10);
/// Retries after a rate refusal, a gateway error or a transport failure.
pub const MAX_RETRIES: u32 = 2;
/// A token is re-issued this long before its stated expiry (the Python
/// client's margin, so both read the cache by the same rule).
pub const REFRESH_MARGIN_NS: i64 = 600 * 1_000_000_000;
/// How long issuance waits for another process's issuance lock.
pub const LOCK_TIMEOUT: Duration = Duration::from_secs(15);
/// Default token lifetime when KIS states none.
const DEFAULT_EXPIRES_IN_S: i64 = 86_400;

/// How this process spends the app key.
#[derive(Clone, Debug)]
pub struct RestConfig {
    /// Calls per second at most.
    pub rate_per_sec: u32,
    /// Directory of the shared token cache; `None` holds the token in memory
    /// only (and issues one per process start).
    pub token_cache_dir: Option<PathBuf>,
}

impl Default for RestConfig {
    fn default() -> RestConfig {
        RestConfig {
            rate_per_sec: DEFAULT_REST_RATE_PER_SEC,
            token_cache_dir: None,
        }
    }
}

/// What the client did, for the collector's health.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct RestStats {
    /// Calls sent (retries included).
    pub calls: u64,
    /// Calls answered `rt_cd == "0"`.
    pub ok: u64,
    /// Calls that ended in an error after their retries.
    pub failed: u64,
    /// Rate refusals (`EGW00201`) received.
    pub rate_limited: u64,
    /// Tokens this process issued.
    pub tokens_issued: u64,
    /// Tokens this process took from the shared cache.
    pub tokens_from_cache: u64,
    /// Sum of call latencies, milliseconds.
    pub latency_ms_total: u64,
    /// Slowest call, milliseconds.
    pub latency_ms_max: u64,
}

/// The first 16 hex of `sha256("<key>:<secret>")`: which key a cache file
/// belongs to, without naming the key.
pub fn fingerprint(app_key: &SecretString, app_secret: &SecretString) -> String {
    let digest = sha2::Sha256::digest(format!("{}:{}", app_key.expose(), app_secret.expose()));
    hex::encode(digest)[..16].to_string()
}

/// The shared cache file of a key in an environment.
pub fn token_cache_path(dir: &Path, env: KisEnv, fingerprint: &str) -> PathBuf {
    dir.join(format!("kis_token.{}.{fingerprint}.json", env.code()))
}

/// A held access token and the instant it stops being used.
struct Token {
    value: SecretString,
    use_until_ns: i64,
}

/// Paces calls: one at a time, at most `rate` per second, halved during a
/// rate penalty.
struct Pacer {
    interval: Duration,
    next_at: Option<tokio::time::Instant>,
    penalty_until: Option<tokio::time::Instant>,
}

impl Pacer {
    fn new(rate_per_sec: u32) -> Pacer {
        Pacer {
            interval: Duration::from_secs(1) / rate_per_sec.max(1),
            next_at: None,
            penalty_until: None,
        }
    }

    async fn wait(&mut self) {
        let now = tokio::time::Instant::now();
        let penalized = self.penalty_until.is_some_and(|until| now < until);
        let interval = if penalized {
            self.interval * 2
        } else {
            self.interval
        };
        if let Some(at) = self.next_at
            && at > now
        {
            tokio::time::sleep_until(at).await;
        }
        self.next_at = Some(tokio::time::Instant::now() + interval);
    }

    fn penalize(&mut self) {
        self.penalty_until = Some(tokio::time::Instant::now() + RATE_PENALTY);
    }
}

/// The REST quote client (module doc).
pub struct KisRest {
    http: reqwest::Client,
    base: String,
    env: KisEnv,
    app_key: SecretString,
    app_secret: SecretString,
    fingerprint: String,
    cache: Option<PathBuf>,
    token: Option<Token>,
    pacer: Pacer,
    stats: RestStats,
}

impl std::fmt::Debug for KisRest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KisRest")
            .field("env", &self.env.code())
            .field("cache", &self.cache.is_some())
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

fn rest_error(reason: impl Into<String>) -> StreamError {
    StreamError::Rest {
        reason: reason.into(),
    }
}

impl KisRest {
    /// A client over `credentials`' host and key.
    ///
    /// # Errors
    ///
    /// [`StreamError::Rest`] when the HTTP client cannot be built.
    pub fn new(
        credentials: &StreamCredentials,
        config: &RestConfig,
    ) -> Result<KisRest, StreamError> {
        KisRest::with_base(
            credentials.rest_base(),
            credentials.env(),
            credentials.app_key().clone(),
            credentials.app_secret().clone(),
            config,
        )
    }

    /// A client against an explicit host: the offline goldens' mock server.
    ///
    /// # Errors
    ///
    /// [`StreamError::Rest`] when the HTTP client cannot be built.
    pub fn with_base(
        base: &str,
        env: KisEnv,
        app_key: SecretString,
        app_secret: SecretString,
        config: &RestConfig,
    ) -> Result<KisRest, StreamError> {
        let http = reqwest::Client::builder()
            .timeout(REST_TIMEOUT)
            .build()
            .map_err(|_| rest_error("the http client could not be built"))?;
        let fingerprint = fingerprint(&app_key, &app_secret);
        let cache = config
            .token_cache_dir
            .as_deref()
            .map(|dir| token_cache_path(dir, env, &fingerprint));
        Ok(KisRest {
            http,
            base: base.trim_end_matches('/').to_string(),
            env,
            app_key,
            app_secret,
            fingerprint,
            cache,
            token: None,
            pacer: Pacer::new(config.rate_per_sec),
            stats: RestStats::default(),
        })
    }

    /// What the client did so far.
    pub const fn stats(&self) -> RestStats {
        self.stats
    }

    /// One quotation TR: its `rt_cd == "0"` body.
    ///
    /// # Errors
    ///
    /// [`StreamError::Rest`] for a path or TR id that is not a quotation, a
    /// token that cannot be had, a transport failure, a non-JSON body or a
    /// refusal that outlived its retries — naming the TR, the HTTP status and
    /// the `msg_cd` only.
    pub async fn get(
        &mut self,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> Result<Value, StreamError> {
        if !path.starts_with("/uapi/") || !path.contains("/quotations/") {
            return Err(rest_error(format!("{path} is not a quotation path")));
        }
        if !(tr_id.starts_with("FH") || tr_id.starts_with("HH")) {
            return Err(rest_error(format!("{tr_id} is not a quotation TR")));
        }
        let url = format!("{}{path}?{}", self.base, query(params));
        let mut force = false;
        let mut last = format!("{tr_id}: not attempted");
        for attempt in 0..=MAX_RETRIES {
            let token = self.token(force).await?;
            force = false;
            self.pacer.wait().await;
            self.stats.calls += 1;
            let started = tokio::time::Instant::now();
            let sent = self
                .http
                .get(&url)
                .header("authorization", format!("Bearer {}", token.expose()))
                .header("appkey", self.app_key.expose())
                .header("appsecret", self.app_secret.expose())
                .header("tr_id", tr_id)
                .header("custtype", "P")
                .header("content-type", "application/json; charset=utf-8")
                .send()
                .await;
            let response = match sent {
                Ok(response) => response,
                Err(error) => {
                    last = format!(
                        "{tr_id}: transport failed ({})",
                        if error.is_timeout() {
                            "timeout"
                        } else {
                            "send"
                        }
                    );
                    self.note_latency(started);
                    if attempt < MAX_RETRIES {
                        tokio::time::sleep(backoff(attempt)).await;
                    }
                    continue;
                }
            };
            let status = response.status().as_u16();
            let body = response.bytes().await;
            self.note_latency(started);
            let body: Option<Value> = body
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .filter(Value::is_object);
            let msg_cd = body
                .as_ref()
                .and_then(|body| body.get("msg_cd"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let rt_cd = body
                .as_ref()
                .and_then(|body| body.get("rt_cd"))
                .and_then(Value::as_str)
                .map(str::to_string);
            if status == 200
                && rt_cd.as_deref() == Some("0")
                && let Some(body) = body
            {
                self.stats.ok += 1;
                return Ok(body);
            }
            last = format!(
                "{tr_id}: HTTP {status} rt_cd={} msg_cd={}",
                rt_cd.as_deref().unwrap_or("-"),
                if msg_cd.is_empty() { "-" } else { &msg_cd }
            );
            if msg_cd == RATE_LIMIT_CODE {
                self.stats.rate_limited += 1;
                self.pacer.penalize();
            }
            if attempt == MAX_RETRIES {
                break;
            }
            if TOKEN_EXPIRED_CODES.contains(&msg_cd.as_str()) {
                force = true;
            } else if msg_cd == RATE_LIMIT_CODE || status >= 500 {
                tokio::time::sleep(backoff(attempt)).await;
            } else {
                break;
            }
        }
        self.stats.failed += 1;
        Err(rest_error(last))
    }

    fn note_latency(&mut self, started: tokio::time::Instant) {
        let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.stats.latency_ms_total = self.stats.latency_ms_total.saturating_add(ms);
        self.stats.latency_ms_max = self.stats.latency_ms_max.max(ms);
    }

    /// The token to call with: the held one while it is good, else the shared
    /// cache's, else a new one issued under the cache's lock (module doc).
    /// `force` = the held one was refused as expired.
    async fn token(&mut self, force: bool) -> Result<SecretString, StreamError> {
        let now = wall_clock_ns()?;
        let rejected = if force {
            self.token.take().map(|token| token.value)
        } else {
            None
        };
        if let Some(token) = &self.token
            && now < token.use_until_ns
        {
            return Ok(token.value.clone());
        }
        if let Some(token) = self.load_cache(now, rejected.as_ref()) {
            self.stats.tokens_from_cache += 1;
            let value = token.value.clone();
            self.token = Some(token);
            return Ok(value);
        }
        let lock = self.lock().await;
        // Another process may have issued while this one waited.
        let now = wall_clock_ns()?;
        if let Some(token) = self.load_cache(now, rejected.as_ref()) {
            drop(lock);
            self.stats.tokens_from_cache += 1;
            let value = token.value.clone();
            self.token = Some(token);
            return Ok(value);
        }
        let issued = self.issue(now).await;
        drop(lock);
        let token = issued?;
        let value = token.value.clone();
        self.persist(&token);
        self.stats.tokens_issued += 1;
        self.token = Some(token);
        Ok(value)
    }

    fn load_cache(&self, now: i64, rejected: Option<&SecretString>) -> Option<Token> {
        let bytes = std::fs::read(self.cache.as_ref()?).ok()?;
        let data: Value = serde_json::from_slice(&bytes).ok()?;
        if data.get("fingerprint")?.as_str()? != self.fingerprint {
            return None;
        }
        let token = data.get("access_token")?.as_str()?;
        if token.is_empty() || rejected.is_some_and(|rejected| rejected.expose() == token) {
            return None;
        }
        let expires = chrono::DateTime::parse_from_rfc3339(data.get("expires_at_iso")?.as_str()?)
            .ok()?
            .timestamp_nanos_opt()?;
        if now >= expires {
            return None;
        }
        Some(Token {
            value: SecretString::new(token).ok()?,
            use_until_ns: expires,
        })
    }

    /// The issuance lock (module doc); `None` when the cache is off or the
    /// lock could not be taken in [`LOCK_TIMEOUT`] — issuance then proceeds
    /// unlocked, as the Python client does, rather than stop the tape.
    async fn lock(&self) -> Option<std::fs::File> {
        let path = self.cache.as_ref()?.with_extension("json.lock");
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .read(true)
            .open(&path)
            .ok()?;
        let deadline = tokio::time::Instant::now() + LOCK_TIMEOUT;
        loop {
            if file.try_lock().is_ok() {
                return Some(file);
            }
            if tokio::time::Instant::now() >= deadline {
                tracing::warn!("KIS token issuance lock not taken in time; issuing unlocked");
                return None;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn issue(&self, now: i64) -> Result<Token, StreamError> {
        let body = serde_json::json!({
            "grant_type": "client_credentials",
            "appkey": self.app_key.expose(),
            "appsecret": self.app_secret.expose(),
        });
        let response = self
            .http
            .post(format!("{}{TOKEN_PATH}", self.base))
            .header("content-type", "application/json")
            .json(&body)
            .send()
            .await
            .map_err(|_| rest_error("token issuance: transport failed"))?;
        let status = response.status().as_u16();
        let data: Option<Value> = response
            .bytes()
            .await
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let field = |name: &str| data.as_ref().and_then(|data| data.get(name));
        let msg_cd = field("msg_cd").and_then(Value::as_str).unwrap_or("-");
        let token = field("access_token").and_then(Value::as_str).unwrap_or("");
        if status != 200 || token.is_empty() {
            return Err(rest_error(format!(
                "token issuance refused: HTTP {status} msg_cd={msg_cd}"
            )));
        }
        let expires_in = field("expires_in")
            .and_then(|value| {
                value
                    .as_i64()
                    .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
            })
            .unwrap_or(DEFAULT_EXPIRES_IN_S);
        Ok(Token {
            value: SecretString::new(token)?,
            use_until_ns: now
                .saturating_add(expires_in.saturating_mul(1_000_000_000))
                .saturating_sub(REFRESH_MARGIN_NS),
        })
    }

    /// Writes a newly issued token to the shared cache — temp file, then a
    /// rename, retried briefly while another process has the file open. A
    /// failure is logged by kind and costs only the next process an issuance.
    fn persist(&self, token: &Token) {
        let Some(path) = &self.cache else {
            return;
        };
        let secs = token.use_until_ns.div_euclid(1_000_000_000);
        let nanos = u32::try_from(token.use_until_ns.rem_euclid(1_000_000_000)).unwrap_or(0);
        let Some(expires) = chrono::DateTime::from_timestamp(secs, nanos) else {
            return;
        };
        let document = serde_json::json!({
            "fingerprint": self.fingerprint,
            "access_token": token.value.expose(),
            "expires_at_iso": expires.to_rfc3339_opts(chrono::SecondsFormat::Micros, false),
        });
        let staging = path.with_extension(format!("json.tmp-{}", std::process::id()));
        let written = std::fs::write(&staging, document.to_string().as_bytes());
        if let Err(error) = written {
            tracing::warn!(kind = %error.kind(), "KIS token cache not written");
            return;
        }
        for attempt in 0..3_u64 {
            match std::fs::rename(&staging, path) {
                Ok(()) => return,
                Err(error) if attempt == 2 => {
                    tracing::warn!(kind = %error.kind(), "KIS token cache not replaced");
                }
                Err(_) => std::thread::sleep(Duration::from_millis(50 * (attempt + 1))),
            }
        }
        let _ = std::fs::remove_file(&staging);
    }
}

/// Which class a call of a [`RestTurns`] waits in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnClass {
    /// The VI head's calls (`crate::vi`): every other turn while both classes wait.
    Priority,
    /// Everything else: the tapes, the book, ranking, index and investor polls.
    Normal,
}

/// Turns on one held value for two classes of callers ([`SharedRest`]).
///
/// While both classes wait, the turns alternate one to one; a class waiting
/// alone takes every turn; inside a class the turns go first come, first
/// served. Three fair (FIFO) locks make it: a priority caller queues at
/// `next`, a normal caller at `normal` first and then at `next`, so at most
/// one normal caller ever waits at `next` — between two priority turns goes
/// at most one normal turn, and a normal turn is never more than one priority
/// turn away. Nothing is preempted: a turn runs to its end.
#[derive(Debug)]
pub struct RestTurns<T> {
    value: tokio::sync::Mutex<T>,
    /// The gate of the next turn.
    next: tokio::sync::Mutex<()>,
    /// The normal class's queue before the gate.
    normal: tokio::sync::Mutex<()>,
}

/// One turn of a [`RestTurns`]: the value, until dropped.
#[derive(Debug)]
pub struct Turn<'a, T> {
    // Declared first, dropped first: the value goes to the next turn before
    // this normal caller's place in its queue is given up.
    value: tokio::sync::MutexGuard<'a, T>,
    _normal: Option<tokio::sync::MutexGuard<'a, ()>>,
}

impl<T> std::ops::Deref for Turn<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> std::ops::DerefMut for Turn<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

impl<T> RestTurns<T> {
    /// Turns on `value`.
    pub fn new(value: T) -> RestTurns<T> {
        RestTurns {
            value: tokio::sync::Mutex::new(value),
            next: tokio::sync::Mutex::new(()),
            normal: tokio::sync::Mutex::new(()),
        }
    }

    /// Waits for a turn of `class` (type doc).
    pub async fn take(&self, class: TurnClass) -> Turn<'_, T> {
        let normal = match class {
            TurnClass::Priority => None,
            TurnClass::Normal => Some(self.normal.lock().await),
        };
        let next = self.next.lock().await;
        let value = self.value.lock().await;
        drop(next);
        Turn {
            value,
            _normal: normal,
        }
    }
}

/// One [`KisRest`] shared by the tasks of one process that spend the same
/// budget — a REST tape, the polls beside it (book, ranking, index, investor)
/// and the VI poll (`crate::vi`): every call takes the client in turn, so the
/// client's one pacer ([`RestConfig::rate_per_sec`], its rate-refusal
/// back-off included) bounds the sum of all, and its one held token serves
/// all. The turns are [`RestTurns`]: the VI head's calls
/// ([`SharedRest::get_priority`]) alternate one to one with everyone else's
/// while both wait, and the others share theirs first come, first served.
///
/// Why two classes: one fair queue gave each busy task `1/k` of the turns, and
/// the VI poll, one of three or four tasks on the second key's client, was
/// answered about once a second instead of the 4 its sweep was sized for — on
/// 2026-10-30 its head names were polled 40 s apart (median) and the runner
/// read them stale (`VI_STALE`) 88–95 % of the session. The VI head asks at
/// most `crate::vi::VI_SWEEP_CALLS` per period, so its class never holds more
/// than half the pacer for long.
#[derive(Clone)]
pub struct SharedRest {
    client: std::sync::Arc<RestTurns<KisRest>>,
    /// The client's counters after the last call any holder finished.
    stats: std::sync::Arc<std::sync::Mutex<RestStats>>,
}

impl std::fmt::Debug for SharedRest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedRest")
            .field("stats", &self.stats())
            .finish_non_exhaustive()
    }
}

impl SharedRest {
    /// Shares `client`.
    pub fn new(client: KisRest) -> SharedRest {
        let stats = client.stats();
        SharedRest {
            client: std::sync::Arc::new(RestTurns::new(client)),
            stats: std::sync::Arc::new(std::sync::Mutex::new(stats)),
        }
    }

    /// The shared client's counters as of the last finished call.
    pub fn stats(&self) -> RestStats {
        self.stats
            .lock()
            .map_or_else(|poisoned| *poisoned.into_inner(), |stats| *stats)
    }

    /// [`KisRest::get`] on the shared client, in a normal turn.
    ///
    /// # Errors
    ///
    /// As [`KisRest::get`].
    pub async fn get(
        &self,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> Result<Value, StreamError> {
        self.call(TurnClass::Normal, path, tr_id, params).await
    }

    /// [`KisRest::get`] on the shared client, in a priority turn (the VI
    /// head's, type doc).
    ///
    /// # Errors
    ///
    /// As [`KisRest::get`].
    pub async fn get_priority(
        &self,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> Result<Value, StreamError> {
        self.call(TurnClass::Priority, path, tr_id, params).await
    }

    async fn call(
        &self,
        class: TurnClass,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> Result<Value, StreamError> {
        let mut client = self.client.take(class).await;
        let answer = client.get(path, tr_id, params).await;
        let stats = client.stats();
        drop(client);
        match self.stats.lock() {
            Ok(mut held) => *held = stats,
            Err(poisoned) => *poisoned.into_inner() = stats,
        }
        answer
    }
}

fn backoff(attempt: u32) -> Duration {
    Duration::from_millis(500 * 2_u64.pow(attempt))
}

/// `k=v&…` with every byte outside `[A-Za-z0-9-._~]` percent-encoded.
pub(crate) fn query(params: &[(&str, &str)]) -> String {
    fn encode(text: &str, out: &mut String) {
        for byte in text.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                out.push(char::from(byte));
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    let mut out = String::new();
    for (index, (key, value)) in params.iter().enumerate() {
        if index > 0 {
            out.push('&');
        }
        encode(key, &mut out);
        out.push('=');
        encode(value, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_query_is_encoded_and_ordered_as_given() {
        assert_eq!(
            query(&[
                ("FID_ETC_CLS_CODE", ""),
                ("FID_INPUT_ISCD", "005930"),
                ("K", "a b/c")
            ]),
            "FID_ETC_CLS_CODE=&FID_INPUT_ISCD=005930&K=a%20b%2Fc"
        );
    }

    /// Runs `tasks` (`(class, label, turns)`) against one [`RestTurns`], each
    /// turn 100 ms long, and returns the labels in the order the turns ran.
    async fn turn_order(tasks: &[(TurnClass, char, usize)]) -> String {
        let turns = std::sync::Arc::new(RestTurns::new(String::new()));
        let mut handles = Vec::new();
        for &(class, label, count) in tasks {
            let turns = std::sync::Arc::clone(&turns);
            handles.push(tokio::spawn(async move {
                for _ in 0..count {
                    let mut turn = turns.take(class).await;
                    turn.push(label);
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }));
        }
        for handle in handles {
            handle.await.expect("task");
        }
        let turn = turns.take(TurnClass::Normal).await;
        String::clone(&turn)
    }

    /// While both classes wait the turns alternate one to one, whatever the
    /// number of normal callers; a class alone takes every turn.
    #[tokio::test(start_paused = true)]
    async fn the_two_classes_alternate_and_a_lone_class_takes_every_turn() {
        // The VI head (P) against one tape (T): P T P T …, then the tape's rest alone.
        let order = turn_order(&[(TurnClass::Priority, 'P', 4), (TurnClass::Normal, 'T', 6)]).await;
        assert_eq!(order, "PTPTPTPTTT");
        // Against three normal callers the head still has every other turn, and the
        // three share theirs in turn: one queue gave the head a quarter.
        let order = turn_order(&[
            (TurnClass::Priority, 'P', 4),
            (TurnClass::Normal, 'A', 3),
            (TurnClass::Normal, 'B', 3),
            (TurnClass::Normal, 'C', 3),
        ])
        .await;
        assert_eq!(&order[..8], "PAPBPCPA", "{order}");
        assert_eq!(order.len(), 13);
        // Priority alone, normal alone: nothing waits for the other class.
        let order = turn_order(&[(TurnClass::Priority, 'P', 3)]).await;
        assert_eq!(order, "PPP");
        let order = turn_order(&[(TurnClass::Normal, 'A', 2), (TurnClass::Normal, 'B', 2)]).await;
        assert_eq!(order, "ABAB");
    }

    /// The cache file name is the Python client's for the same key.
    #[test]
    fn the_cache_path_is_the_python_clients() {
        let key = SecretString::new("k").expect("key");
        let secret = SecretString::new("s").expect("secret");
        let fp = fingerprint(&key, &secret);
        assert_eq!(fp.len(), 16);
        // sha256("k:s")
        assert_eq!(fp, &hex::encode(sha2::Sha256::digest(b"k:s"))[..16]);
        assert_eq!(
            token_cache_path(Path::new("state"), KisEnv::Prod, &fp),
            Path::new("state").join(format!("kis_token.prod.{fp}.json"))
        );
    }
}
