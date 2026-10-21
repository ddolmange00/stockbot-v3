//! The paper HTTP client (feature `net`): token, approval key and the
//! read-only account queries. The order POSTs are [`order`] (feature `order`);
//! the notice socket is [`notice`].
//!
//! Every request URL passes [`crate::host::check_paper_rest_url`] immediately
//! before it is sent. Every call waits its turn on one [`Pacer`]
//! ([`crate::pacing::PAPER_MIN_INTERVAL`]). Queries retry by
//! [`crate::pacing::decide`]; credential exchanges never retry.
//!
//! Headers are the official client's (`examples_llm/kis_auth.py:60-65,
//! :235-237, :426-428`): `authorization: Bearer …`, `appkey`, `appsecret`,
//! `tr_id`, `custtype: P`, `tr_cont`. The optional order `hashkey` is not sent
//! (the example leaves it commented out, `:442`).
//!
//! Token issuance is coordinated across processes only through the cache
//! file's `issued_at_iso` (the one-per-minute cooldown); there is no issuance
//! lock file. One process per paper app key is the expected deployment.

pub mod notice;
#[cfg(feature = "order")]
pub mod order;
// The threaded service for execd. Built with `net`: without `order` it holds
// no order sender, and every send is refused before anything leaves
// (`service::PaperService::order_capable`).
pub mod service;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::config::{PaperAccount, PaperCredentials, SubmitMode};
use crate::error::{KisError, bounded_msg};
use crate::inquiry::{
    self, BalancePage, BalanceSummary, BuyingPower, Continuation, DailyCcldRow, DailyCcldSummary,
    Holding, MAX_PAGES, QueryRequest, UsBuyingPower, UsPresentBalance,
};
use crate::market::{OverseasExchange, PaperMarket};
use crate::notice::{ApprovalKey, approval_request_body, parse_approval_response};
use crate::order::{MSG_RATE_LIMITED, MSG_TOKEN_EXPIRED, Pdno, UsSymbol};
use crate::pacing::{CallKind, Decision, Observed, PAPER_MIN_INTERVAL, Pacer, decide};
use crate::secret::SecretString;
use crate::token::{self, AccessToken};
use crate::value::KisDecimal;
use crate::{host, tr, wall_clock_ns};

/// Per-request timeout.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// What the client did, for a probe or a health line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ClientStats {
    /// Requests sent (credential exchanges and retries included).
    pub requests: u64,
    /// Query retries taken.
    pub retries: u64,
    /// Rate refusals (`EGW00201`/429) received.
    pub rate_limited: u64,
    /// Tokens this process issued.
    pub tokens_issued: u64,
    /// Tokens taken from the cache file.
    pub tokens_from_cache: u64,
    /// Cache writes that failed (the token stayed in memory).
    pub token_cache_write_failures: u64,
    /// Order POSTs sent.
    pub order_posts: u64,
}

/// Where the held token came from.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenSource {
    /// Issued by this process.
    Issued,
    /// Read from the cache file.
    Cache,
    /// Already held in memory.
    Held,
}

/// A query's successful reply.
struct QueryReply {
    body: Value,
    tr_cont: Option<String>,
}

/// The paper client (module doc).
pub struct KisPaperClient {
    http: reqwest::Client,
    base: String,
    #[cfg(test)]
    loopback: bool,
    app_key: SecretString,
    app_secret: SecretString,
    account: PaperAccount,
    /// The account's market: which order bodies, queries and notice TR the
    /// client uses ([`KisPaperClient::with_market`]).
    market: PaperMarket,
    submit: SubmitMode,
    fingerprint: String,
    cache: Option<PathBuf>,
    token: Option<AccessToken>,
    rejected: Option<SecretString>,
    last_issued_ns: Option<i64>,
    pacer: Pacer,
    stats: ClientStats,
    /// Whether an order waits for the REST lane (the service's queue): a
    /// query gives way to it between pages and before a retry.
    preempt: Option<std::sync::Arc<dyn Fn() -> bool + Send + Sync>>,
}

impl std::fmt::Debug for KisPaperClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KisPaperClient")
            .field("base", &self.base)
            .field("account", &self.account)
            .field("market", &self.market)
            .field("submit", &self.submit)
            .field("token_cache", &self.cache.is_some())
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

fn transport_stage(error: &reqwest::Error) -> &'static str {
    if error.is_connect() {
        "connecting"
    } else if error.is_timeout() {
        "waiting for the reply"
    } else {
        "sending"
    }
}

/// `k=v&…`, every byte outside `[A-Za-z0-9-._~]` percent-encoded (the same
/// encoder `stock-stream`'s REST client uses; reqwest's `query` feature is
/// not enabled in the workspace).
fn encode_query(params: &[(&'static str, String)]) -> String {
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

impl KisPaperClient {
    /// A client for the credentials' paper account. `token_cache_dir` holds
    /// the token file ([`crate::token`]); `None` keeps the token in memory
    /// (and issues one per process — and sends one 알림톡 per issuance).
    ///
    /// # Errors
    ///
    /// [`KisError::Transport`] when the HTTP client cannot be built.
    pub fn new(
        credentials: &PaperCredentials,
        token_cache_dir: Option<&Path>,
    ) -> Result<KisPaperClient, KisError> {
        KisPaperClient::build(
            credentials,
            token_cache_dir,
            host::PAPER_REST_BASE.to_string(),
            PAPER_MIN_INTERVAL,
        )
    }

    fn build(
        credentials: &PaperCredentials,
        token_cache_dir: Option<&Path>,
        base: String,
        interval: Duration,
    ) -> Result<KisPaperClient, KisError> {
        // Redirects are never followed: the token, the app secret and an order
        // body go to the paper host's own URL or nowhere. A redirect is an
        // answer like any other (a refused query, an unknown order fate).
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| KisError::Transport {
                tr_id: "-",
                stage: "building the http client",
            })?;
        let fingerprint = token::fingerprint(credentials.app_key(), credentials.app_secret());
        Ok(KisPaperClient {
            http,
            base,
            #[cfg(test)]
            loopback: false,
            app_key: credentials.app_key().clone(),
            app_secret: credentials.app_secret().clone(),
            account: credentials.account().clone(),
            market: PaperMarket::Kr,
            submit: credentials.submit(),
            cache: token_cache_dir.map(|dir| token::cache_path(dir, &fingerprint)),
            fingerprint,
            token: None,
            rejected: None,
            last_issued_ns: None,
            pacer: Pacer::new(interval),
            stats: ClientStats::default(),
            preempt: None,
        })
    }

    /// The same client for `market`'s paper account (the KR account unless
    /// said otherwise): the credentials are that account's own env file, and
    /// the market picks the order bodies, the queries and the notice TR. The
    /// token cache is per app key, so the two accounts never share a token.
    #[must_use]
    pub fn with_market(mut self, market: PaperMarket) -> KisPaperClient {
        self.market = market;
        self
    }

    /// The account's market.
    pub const fn market(&self) -> PaperMarket {
        self.market
    }

    /// Refuses a call of `market`'s alone on another market's account: a KR
    /// query or order never goes out under the US account, nor the reverse.
    pub(crate) fn require_market(
        &self,
        market: PaperMarket,
        what: &'static str,
    ) -> Result<(), KisError> {
        if self.market == market {
            return Ok(());
        }
        Err(KisError::InvalidRequest {
            field: what,
            reason: format!(
                "a {} call on the {} paper account",
                market.code(),
                self.market.code()
            ),
        })
    }

    /// Makes the client's queries give way when `waiting` says an order waits
    /// for the lane: between pages and before a retry, a query stops with
    /// [`KisError::Preempted`] (`service`).
    pub(crate) fn set_preempt(&mut self, waiting: std::sync::Arc<dyn Fn() -> bool + Send + Sync>) {
        self.preempt = Some(waiting);
    }

    fn preempted(&self) -> bool {
        self.preempt.as_ref().is_some_and(|waiting| waiting())
    }

    /// The counters so far.
    pub const fn stats(&self) -> ClientStats {
        self.stats
    }

    /// The account the client queries.
    pub const fn account(&self) -> &PaperAccount {
        &self.account
    }

    /// The REST base every URL is built on.
    pub fn rest_base(&self) -> &str {
        &self.base
    }

    /// The token cache file, when one is configured.
    pub fn token_cache_path(&self) -> Option<&Path> {
        self.cache.as_deref()
    }

    /// `KIS_PAPER_SUBMIT` of the credentials the client was built from.
    pub const fn submit_mode(&self) -> SubmitMode {
        self.submit
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// The per-request host check (module doc).
    fn check_url(&self, url: &str) -> Result<(), KisError> {
        #[cfg(test)]
        {
            if self.loopback && url.starts_with("http://127.0.0.1:") {
                return Ok(());
            }
        }
        host::check_paper_rest_url(url)
    }

    async fn pace(&mut self) {
        let wait = self.pacer.reserve(std::time::Instant::now());
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    /// Forgets the held token after KIS refused it, so the next call takes a
    /// different one (never the same value back from the cache).
    pub(crate) fn drop_token(&mut self) {
        if let Some(token) = self.token.take() {
            self.rejected = Some(token.value);
        }
    }

    /// The token to call with, and where it came from: the held one while
    /// usable, else the cache's, else a new issuance — refused locally inside
    /// the one-per-minute cooldown.
    ///
    /// # Errors
    ///
    /// [`KisError::HostNotPaper`], [`KisError::TokenCooldown`],
    /// [`KisError::Token`], [`KisError::Transport`], [`KisError::Clock`].
    pub async fn access_token(&mut self) -> Result<(SecretString, TokenSource), KisError> {
        let now = wall_clock_ns()?;
        if let Some(held) = &self.token
            && held.usable_at(now)
        {
            return Ok((held.value.clone(), TokenSource::Held));
        }
        if let Some(path) = &self.cache
            && let Some(cached) = token::read_cache(path, &self.fingerprint)
        {
            if let Some(issued) = cached.issued_at_ns {
                self.last_issued_ns = Some(self.last_issued_ns.map_or(issued, |l| l.max(issued)));
            }
            let refused_before = self
                .rejected
                .as_ref()
                .is_some_and(|rejected| rejected.same_as(&cached.value));
            if cached.usable_at(now) && !refused_before {
                let value = cached.value.clone();
                self.token = Some(cached);
                self.stats.tokens_from_cache += 1;
                return Ok((value, TokenSource::Cache));
            }
        }
        token::check_issue_allowed(self.last_issued_ns, now)?;
        let url = self.url(tr::TOKEN_PATH);
        self.check_url(&url)?;
        self.pace().await;
        self.last_issued_ns = Some(now);
        self.stats.requests += 1;
        let body = serde_json::json!({
            "grant_type": "client_credentials",
            "appkey": self.app_key.expose(),
            "appsecret": self.app_secret.expose(),
        });
        let response = self
            .http
            .post(&url)
            .header("content-type", "application/json; charset=utf-8")
            .body(body.to_string())
            .send()
            .await
            .map_err(|error| KisError::Transport {
                tr_id: "tokenP",
                stage: transport_stage(&error),
            })?;
        let status = response.status().as_u16();
        let bytes = response.bytes().await.map_err(|_| KisError::Transport {
            tr_id: "tokenP",
            stage: "reading the reply",
        })?;
        let issued = token::parse_issue_response(status, &bytes, now)?;
        if let Some(path) = &self.cache
            && token::write_cache(path, &self.fingerprint, &issued).is_err()
        {
            self.stats.token_cache_write_failures += 1;
        }
        self.stats.tokens_issued += 1;
        let value = issued.value.clone();
        self.token = Some(issued);
        self.rejected = None;
        Ok((value, TokenSource::Issued))
    }

    /// The held token's stated expiry, wall-clock ns.
    pub fn token_expires_at_ns(&self) -> Option<i64> {
        self.token.as_ref().map(|t| t.expires_at_ns)
    }

    /// A websocket approval key (`/oauth2/Approval`). Not retried.
    ///
    /// # Errors
    ///
    /// [`KisError::HostNotPaper`], [`KisError::Approval`], [`KisError::Transport`].
    pub async fn approval_key(&mut self) -> Result<ApprovalKey, KisError> {
        let url = self.url(tr::APPROVAL_PATH);
        self.check_url(&url)?;
        self.pace().await;
        self.stats.requests += 1;
        let response = self
            .http
            .post(&url)
            .header("content-type", "application/json; charset=utf-8")
            .body(approval_request_body(&self.app_key, &self.app_secret))
            .send()
            .await
            .map_err(|error| KisError::Transport {
                tr_id: "Approval",
                stage: transport_stage(&error),
            })?;
        let status = response.status().as_u16();
        let bytes = response.bytes().await.map_err(|_| KisError::Transport {
            tr_id: "Approval",
            stage: "reading the reply",
        })?;
        parse_approval_response(status, &bytes)
    }

    /// One query GET with the retry rule ([`decide`]).
    async fn get(&mut self, request: &QueryRequest, tr_cont: &str) -> Result<QueryReply, KisError> {
        let tr_id = request.tr_id;
        let url = format!(
            "{}?{}",
            self.url(request.path),
            encode_query(&request.params)
        );
        let mut attempt: u32 = 0;
        loop {
            if attempt > 0 && self.preempted() {
                return Err(KisError::Preempted { tr_id });
            }
            let (token, _) = self.access_token().await?;
            self.check_url(&url)?;
            self.pace().await;
            self.stats.requests += 1;
            let sent = self
                .http
                .get(&url)
                .header("content-type", "application/json; charset=utf-8")
                .header("authorization", format!("Bearer {}", token.expose()))
                .header("appkey", self.app_key.expose())
                .header("appsecret", self.app_secret.expose())
                .header("tr_id", tr_id)
                .header("custtype", "P")
                .header("tr_cont", tr_cont)
                .send()
                .await;
            let (observed, failure) = match sent {
                Err(error) => (
                    Observed::Transport,
                    KisError::Transport {
                        tr_id,
                        stage: transport_stage(&error),
                    },
                ),
                Ok(response) => {
                    let status = response.status().as_u16();
                    if (300..400).contains(&status) {
                        // Never followed, never retried.
                        return Err(KisError::Redirected {
                            tr_id,
                            http_status: status,
                        });
                    }
                    let reply_cont = response
                        .headers()
                        .get("tr_cont")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    let body: Option<Value> = response
                        .bytes()
                        .await
                        .ok()
                        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                        .filter(Value::is_object);
                    let field = |key: &str| {
                        body.as_ref()
                            .and_then(|b| b.get(key))
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    };
                    let rt_cd = field("rt_cd");
                    let msg_cd = field("msg_cd").unwrap_or_default();
                    if status == 200
                        && rt_cd.as_deref() == Some("0")
                        && let Some(body) = body
                    {
                        return Ok(QueryReply {
                            body,
                            tr_cont: reply_cont,
                        });
                    }
                    let observed = if status == 429 || msg_cd == MSG_RATE_LIMITED {
                        self.stats.rate_limited += 1;
                        Observed::RateLimited
                    } else if MSG_TOKEN_EXPIRED.contains(&msg_cd.as_str()) {
                        Observed::TokenExpired
                    } else if status >= 500 {
                        Observed::ServerError
                    } else {
                        Observed::Refused
                    };
                    (
                        observed,
                        KisError::Api {
                            tr_id,
                            http_status: status,
                            rt_cd: rt_cd.unwrap_or_else(|| "-".to_string()),
                            msg_cd: if msg_cd.is_empty() {
                                "-".to_string()
                            } else {
                                msg_cd
                            },
                            msg: field("msg1").map_or_else(|| "-".to_string(), |m| bounded_msg(&m)),
                        },
                    )
                }
            };
            match decide(CallKind::Query, observed, attempt) {
                Decision::Stop => return Err(failure),
                Decision::RetryAfter(_) if self.preempted() => {
                    return Err(KisError::Preempted { tr_id });
                }
                Decision::RetryAfter(wait) => {
                    self.stats.retries += 1;
                    tokio::time::sleep(wait).await;
                }
                Decision::RefreshTokenAndRetry => {
                    self.stats.retries += 1;
                    self.drop_token();
                }
            }
            attempt += 1;
        }
    }

    /// The account's whole balance, every page: KR 주식잔고조회; US 해외주식
    /// 잔고 of NASD, NYSE and AMEX in turn — on paper `NASD` is 나스닥 only,
    /// so the picture is whole only when all three answered
    /// ([`KisPaperClient::inquire_us_balance`]).
    ///
    /// # Errors
    ///
    /// Any [`KisError`] of the GET, [`KisError::Shape`] for a malformed page and
    /// [`KisError::TooManyPages`] past [`MAX_PAGES`].
    pub async fn inquire_balance(&mut self) -> Result<Balance, KisError> {
        if self.market == PaperMarket::Us {
            return self.inquire_us_balance().await;
        }
        let mut page: Option<Continuation> = None;
        let mut out = Balance::default();
        loop {
            if out.pages > 0 && self.preempted() {
                return Err(KisError::Preempted {
                    tr_id: tr::TR_INQUIRE_BALANCE,
                });
            }
            page = self.balance_page(&mut out, page.as_ref()).await?;
            if page.is_none() {
                return Ok(out);
            }
        }
    }

    /// One page of the balance added to `out`; the next page's continuation,
    /// `None` after the last. A caller that stops between pages drops `out`:
    /// a balance is whole or not used.
    ///
    /// # Errors
    ///
    /// Any [`KisError`] of the GET, [`KisError::Shape`] for a malformed page and
    /// [`KisError::TooManyPages`] past [`MAX_PAGES`].
    pub async fn balance_page(
        &mut self,
        out: &mut Balance,
        page: Option<&Continuation>,
    ) -> Result<Option<Continuation>, KisError> {
        self.require_market(PaperMarket::Kr, "VTTC8434R")?;
        if out.pages == MAX_PAGES {
            return Err(KisError::TooManyPages {
                tr_id: tr::TR_INQUIRE_BALANCE,
                max_pages: MAX_PAGES,
            });
        }
        let request = inquiry::balance_request(&self.account, page);
        let reply = self.get(&request, inquiry::request_tr_cont(page)).await?;
        let parsed: BalancePage = inquiry::parse_balance(&reply.body)?;
        out.pages += 1;
        out.holdings.extend(parsed.holdings);
        if out.summary.is_none() {
            out.summary = parsed.summary;
        }
        out.msg_cd = parsed.msg_cd;
        out.last_tr_cont = reply.tr_cont.clone();
        Ok(Continuation::next(reply.tr_cont.as_deref(), &reply.body))
    }

    /// 매수가능조회 for `pdno` at `ord_unpr` 원.
    ///
    /// # Errors
    ///
    /// Any [`KisError`] of the GET and [`KisError::Shape`].
    pub async fn inquire_buying_power(
        &mut self,
        pdno: &Pdno,
        ord_unpr: u64,
    ) -> Result<BuyingPower, KisError> {
        self.require_market(PaperMarket::Kr, "VTTC8908R")?;
        let request = inquiry::psbl_order_request(&self.account, pdno, ord_unpr);
        let reply = self.get(&request, "").await?;
        inquiry::parse_buying_power(&reply.body)
    }

    /// 주식현재가 호가 (`FHKST01010200`) for `pdno`: the whole answer, read by
    /// `stock_stream::tape::parse_kr_book` — the parser of the REST tape — so
    /// this crate states no second reading of the book. A query: the retry
    /// rule of every GET ([`decide`]) applies.
    ///
    /// # Errors
    ///
    /// Any [`KisError`] of the GET.
    pub async fn inquire_asking_price(&mut self, pdno: &Pdno) -> Result<Value, KisError> {
        let request = inquiry::asking_price_request(pdno);
        Ok(self.get(&request, "").await?.body)
    }

    /// 주식현재가 시세 (`FHKST01010100`) for `pdno`: the whole answer, read by
    /// `stock_stream::vi::parse_kr_vi` (the VI poll's reader). A query, under
    /// the retry rule of every GET.
    ///
    /// # Errors
    ///
    /// Any [`KisError`] of the GET.
    pub async fn inquire_price(&mut self, pdno: &Pdno) -> Result<Value, KisError> {
        let request = inquiry::price_request(pdno);
        Ok(self.get(&request, "").await?.body)
    }

    /// The account's order rows of `start..=end`, every page: KR
    /// 주식일별주문체결조회 (within three months, KST dates); US 해외주식
    /// 주문체결내역 (`VTTS3035R`, the market's local dates) — the rows keep
    /// their own TR's field names ([`inquiry::US_CCNL_ROW_FIELDS`]).
    ///
    /// # Errors
    ///
    /// [`KisError::InvalidRequest`] for bad dates, any [`KisError`] of the GET,
    /// [`KisError::Shape`] and [`KisError::TooManyPages`].
    pub async fn inquire_daily_ccld(
        &mut self,
        start: &str,
        end: &str,
    ) -> Result<DailyCcld, KisError> {
        if self.market == PaperMarket::Us {
            return self.inquire_us_ccnl(start, end).await;
        }
        let mut page: Option<Continuation> = None;
        let mut out = DailyCcld::default();
        loop {
            if out.pages > 0 && self.preempted() {
                return Err(KisError::Preempted {
                    tr_id: tr::TR_INQUIRE_DAILY_CCLD_INNER,
                });
            }
            if out.pages == MAX_PAGES {
                return Err(KisError::TooManyPages {
                    tr_id: tr::TR_INQUIRE_DAILY_CCLD_INNER,
                    max_pages: MAX_PAGES,
                });
            }
            let request = inquiry::daily_ccld_request(&self.account, start, end, page.as_ref())?;
            let reply = self
                .get(&request, inquiry::request_tr_cont(page.as_ref()))
                .await?;
            let parsed = inquiry::parse_daily_ccld(&reply.body)?;
            out.pages += 1;
            out.rows.extend(parsed.rows);
            if out.summary.is_none() {
                out.summary = parsed.summary;
            }
            out.msg_cd = parsed.msg_cd;
            page = Continuation::next(reply.tr_cont.as_deref(), &reply.body);
            if page.is_none() {
                return Ok(out);
            }
        }
    }

    /// 해외주식 잔고 (`VTTS3012R`) of NASD, NYSE and AMEX, every page of each,
    /// merged into one [`Balance`] (no `summary`: the US cash is the present
    /// balance's and the buying power's). Whole or nothing: any exchange's
    /// failure, a preemption between calls, or one symbol listed under two
    /// exchanges (a row the exchange filter could not place,
    /// [`inquiry::row_exchange_matches`]) is an `Err`, and the caller keeps its
    /// previous picture.
    ///
    /// # Errors
    ///
    /// As [`KisPaperClient::inquire_balance`]; [`KisError::Shape`] for a symbol
    /// under two exchanges.
    pub async fn inquire_us_balance(&mut self) -> Result<Balance, KisError> {
        let tr_id = tr::TR_US_INQUIRE_BALANCE;
        let mut out = Balance::default();
        let mut listed: std::collections::BTreeMap<String, OverseasExchange> =
            std::collections::BTreeMap::new();
        for exchange in OverseasExchange::ALL {
            if out.pages > 0 && self.preempted() {
                return Err(KisError::Preempted { tr_id });
            }
            let one = self.inquire_us_balance_of(exchange).await?;
            out.pages += one.pages;
            for holding in one.holdings {
                if let Some(other) = listed.insert(holding.pdno.clone(), exchange)
                    && other != exchange
                {
                    return Err(KisError::Shape {
                        tr_id,
                        reason: format!(
                            "{} is listed under {} and {}",
                            holding.pdno,
                            other.code(),
                            exchange.code()
                        ),
                    });
                }
                out.holdings.push(holding);
            }
            out.msg_cd = one.msg_cd;
            out.last_tr_cont = one.last_tr_cont;
        }
        Ok(out)
    }

    /// 해외주식 잔고 (`VTTS3012R`) of one exchange, every page — the rows
    /// whose own exchange is another dropped ([`inquiry::parse_us_balance`]).
    /// Part of a picture only: execd reads [`KisPaperClient::inquire_us_balance`].
    ///
    /// # Errors
    ///
    /// Any [`KisError`] of the GET, [`KisError::Shape`] and
    /// [`KisError::TooManyPages`].
    pub async fn inquire_us_balance_of(
        &mut self,
        exchange: OverseasExchange,
    ) -> Result<Balance, KisError> {
        let tr_id = tr::TR_US_INQUIRE_BALANCE;
        self.require_market(PaperMarket::Us, tr_id)?;
        let mut out = Balance::default();
        let mut page: Option<Continuation> = None;
        loop {
            if out.pages > 0 && self.preempted() {
                return Err(KisError::Preempted { tr_id });
            }
            if out.pages == MAX_PAGES {
                return Err(KisError::TooManyPages {
                    tr_id,
                    max_pages: MAX_PAGES,
                });
            }
            let request = inquiry::us_balance_request(&self.account, exchange, page.as_ref());
            let reply = self
                .get(&request, inquiry::request_tr_cont(page.as_ref()))
                .await?;
            let parsed = inquiry::parse_us_balance(&reply.body, exchange)?;
            out.pages += 1;
            out.holdings.extend(parsed.holdings);
            out.msg_cd = parsed.msg_cd;
            out.last_tr_cont = reply.tr_cont.clone();
            page = Continuation::next_200(reply.tr_cont.as_deref(), &reply.body);
            if page.is_none() {
                return Ok(out);
            }
        }
    }

    /// 해외주식 체결기준현재잔고 (`VTRP6504R`), USD, every page: the USD deposit
    /// ([`UsPresentBalance::usd_deposit`]) and a second statement of the
    /// holdings.
    ///
    /// # Errors
    ///
    /// Any [`KisError`] of the GET, [`KisError::Shape`] and
    /// [`KisError::TooManyPages`].
    pub async fn inquire_us_present_balance(&mut self) -> Result<UsPresentBalance, KisError> {
        let tr_id = tr::TR_US_INQUIRE_PRESENT_BALANCE;
        self.require_market(PaperMarket::Us, tr_id)?;
        let mut out = UsPresentBalance::default();
        let mut tr_cont = "";
        loop {
            if out.pages > 0 && self.preempted() {
                return Err(KisError::Preempted { tr_id });
            }
            if out.pages == MAX_PAGES {
                return Err(KisError::TooManyPages {
                    tr_id,
                    max_pages: MAX_PAGES,
                });
            }
            let request = inquiry::us_present_balance_request(&self.account);
            let reply = self.get(&request, tr_cont).await?;
            inquiry::parse_us_present_balance(&reply.body, &mut out)?;
            if !matches!(reply.tr_cont.as_deref().map(str::trim), Some("M" | "F")) {
                return Ok(out);
            }
            tr_cont = "N";
        }
    }

    /// 해외주식 매수가능금액조회 (`VTTS3007R`) for `symbol` on `exchange` at
    /// `price` dollars.
    ///
    /// # Errors
    ///
    /// Any [`KisError`] of the GET and [`KisError::Shape`].
    pub async fn inquire_us_buying_power(
        &mut self,
        exchange: OverseasExchange,
        symbol: &UsSymbol,
        price: KisDecimal,
    ) -> Result<UsBuyingPower, KisError> {
        self.require_market(PaperMarket::Us, tr::TR_US_INQUIRE_PSAMOUNT)?;
        let request = inquiry::us_psamount_request(&self.account, exchange, symbol, price);
        let reply = self.get(&request, "").await?;
        inquiry::parse_us_buying_power(&reply.body)
    }

    /// 해외주식 주문체결내역 (`VTTS3035R`) of the local dates `start..=end`,
    /// every page.
    async fn inquire_us_ccnl(&mut self, start: &str, end: &str) -> Result<DailyCcld, KisError> {
        let tr_id = tr::TR_US_INQUIRE_CCNL;
        let mut page: Option<Continuation> = None;
        let mut out = DailyCcld::default();
        loop {
            if out.pages > 0 && self.preempted() {
                return Err(KisError::Preempted { tr_id });
            }
            if out.pages == MAX_PAGES {
                return Err(KisError::TooManyPages {
                    tr_id,
                    max_pages: MAX_PAGES,
                });
            }
            let request = inquiry::us_ccnl_request(&self.account, start, end, page.as_ref())?;
            let reply = self
                .get(&request, inquiry::request_tr_cont(page.as_ref()))
                .await?;
            let parsed = inquiry::parse_us_ccnl(&reply.body)?;
            out.pages += 1;
            out.rows.extend(parsed.rows);
            out.msg_cd = parsed.msg_cd;
            page = Continuation::next_200(reply.tr_cont.as_deref(), &reply.body);
            if page.is_none() {
                return Ok(out);
            }
        }
    }
}

/// Every page of a balance query.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Balance {
    /// Pages read.
    pub pages: usize,
    /// `output1` of every page.
    pub holdings: Vec<Holding>,
    /// `output2[0]` of the first page.
    pub summary: Option<BalanceSummary>,
    /// `msg_cd` of the last page.
    pub msg_cd: String,
    /// Response-header `tr_cont` of the last page.
    pub last_tr_cont: Option<String>,
}

/// Every page of a daily-order query.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DailyCcld {
    /// Pages read.
    pub pages: usize,
    /// `output1` of every page.
    pub rows: Vec<DailyCcldRow>,
    /// `output2` of the first page.
    pub summary: Option<DailyCcldSummary>,
    /// `msg_cd` of the last page.
    pub msg_cd: String,
}
