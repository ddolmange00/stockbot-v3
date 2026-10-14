//! One error type for the crate, and the rule that turns a write's failure
//! into UNKNOWN.
//!
//! No variant carries a secret, a token, a request URL or query, a form body
//! or the text of a `reqwest`/`tungstenite` error (both render URLs and
//! headers): transport failures collapse into a fixed stage this crate names.
//! An API error keeps Toss's `code` (the identifier — the spec asks clients to
//! key on it, since `message` may be blank by policy), its `message` (masked:
//! every run of eight or more digits becomes `*`, then bounded), the
//! `requestId` and the `data` hint object.
//!
//! # Which failures are UNKNOWN
//!
//! [`TossError::submit_fate`] is the whole rule for a write (createOrder,
//! modify, cancel, the conditional writes) — callers must not decide UNKNOWN
//! by matching variants:
//!
//! | error | fate | why |
//! |---|---|---|
//! | built locally, refused before sending; a connection never opened | [`SubmitFate::NotSent`] | no byte reached Toss |
//! | 4xx, 429 | [`SubmitFate::Refused`] | Toss answered and placed nothing |
//! | 409 `request-in-progress` | [`SubmitFate::Unknown`] | a request with this `clientOrderId` reached Toss and is still being processed |
//! | 422 `idempotency-key-conflict` | [`SubmitFate::Unknown`] | the key is already bound server-side to a request with another body |
//! | 5xx | [`SubmitFate::Unknown`] | "주문 처리 중 일시적 오류" does not say the order was not taken (the KIS venue's rule) |
//! | timeout, a send cut off, an unreadable answer, a redirect, an undecodable 2xx | [`SubmitFate::Unknown`] | the request may have been processed |

use serde_json::Value;

use crate::endpoint::{Operation, RateGroup};
use crate::pacing::RateHeaders;
use crate::value::TossDecimal;

/// The error codes this crate reads (spec: `ApiError.code`, flat strings).
pub mod codes {
    /// 400 — a field outside its contract; `data` names it (and, for a tick
    /// error, carries `tickSize` and `nearestPrices`).
    pub const INVALID_REQUEST: &str = "invalid-request";
    /// 400 — an order of 1억원 or more without `confirmHighValueOrder: true`.
    pub const CONFIRM_HIGH_VALUE_REQUIRED: &str = "confirm-high-value-required";
    /// 400 — the `X-Tossinvest-Account` header is missing.
    pub const ACCOUNT_HEADER_REQUIRED: &str = "account-header-required";
    /// 400 — a US modify carried a quantity.
    pub const US_MODIFY_QUANTITY_NOT_SUPPORTED: &str = "us-modify-quantity-not-supported";
    /// 401.
    pub const INVALID_TOKEN: &str = "invalid-token";
    /// 401.
    pub const EXPIRED_TOKEN: &str = "expired-token";
    /// 401 — replaced by a newer issuance (one valid token per client).
    pub const TOKEN_REVOKED: &str = "token-revoked";
    /// 401.
    pub const LOGIN_USER_NOT_FOUND: &str = "login-user-not-found";
    /// 403.
    pub const FORBIDDEN: &str = "forbidden";
    /// 404.
    pub const STOCK_NOT_FOUND: &str = "stock-not-found";
    /// 404.
    pub const ORDER_NOT_FOUND: &str = "order-not-found";
    /// 404 (and 400 on some order-info reads).
    pub const ACCOUNT_NOT_FOUND: &str = "account-not-found";
    /// 404.
    pub const CONDITIONAL_ORDER_NOT_FOUND: &str = "conditional-order-not-found";
    /// 409 on create — a request with the same `clientOrderId` is still being
    /// processed: the first request **arrived**.
    pub const REQUEST_IN_PROGRESS: &str = "request-in-progress";
    /// 409 on create — an opposite-side order of the symbol is working.
    pub const OPPOSITE_PENDING_ORDER_EXISTS: &str = "opposite-pending-order-exists";
    /// 409 on modify/cancel.
    pub const ALREADY_FILLED: &str = "already-filled";
    /// 409 on modify/cancel.
    pub const ALREADY_CANCELED: &str = "already-canceled";
    /// 409 on modify/cancel.
    pub const ALREADY_MODIFIED: &str = "already-modified";
    /// 409 on modify/cancel.
    pub const ALREADY_REJECTED: &str = "already-rejected";
    /// 409 on modify/cancel — `data.retryAfterSeconds`.
    pub const ALREADY_PROCESSING: &str = "already-processing";
    /// 422.
    pub const INSUFFICIENT_BUYING_POWER: &str = "insufficient-buying-power";
    /// 422 — `data.retryAfterAt` (KST).
    pub const ORDER_HOURS_CLOSED: &str = "order-hours-closed";
    /// 422.
    pub const STOCK_RESTRICTED: &str = "stock-restricted";
    /// 422.
    pub const PRICE_OUT_OF_RANGE: &str = "price-out-of-range";
    /// 422.
    pub const ORDER_TYPE_NOT_ALLOWED: &str = "order-type-not-allowed";
    /// 422.
    pub const PREREQUISITE_REQUIRED: &str = "prerequisite-required";
    /// 422 (KR).
    pub const MARKET_NOT_SUPPORTED_FOR_STOCK: &str = "market-not-supported-for-stock";
    /// 422 (KR) — the investor's exchange setting must be SOR.
    pub const INVESTOR_EXCHANGE_NOT_INTEGRATED: &str = "investor-exchange-not-integrated";
    /// 422 — an amount order outside regular hours minus the last hour.
    pub const AMOUNT_ORDER_OUTSIDE_REGULAR_HOURS: &str = "amount-order-outside-regular-hours";
    /// 422 — a fractional quantity outside regular hours minus the last hour.
    pub const FRACTIONAL_QUANTITY_OUTSIDE_REGULAR_HOURS: &str =
        "fractional-quantity-outside-regular-hours";
    /// 422.
    pub const ACCOUNT_RESTRICTED: &str = "account-restricted";
    /// 422 — over 30억원 (`data.limits.maxAmount`).
    pub const MAX_ORDER_AMOUNT_EXCEEDED: &str = "max-order-amount-exceeded";
    /// 422 — the `clientOrderId` was used with a different body.
    pub const IDEMPOTENCY_KEY_CONFLICT: &str = "idempotency-key-conflict";
    /// 422 on modify.
    pub const MODIFY_RESTRICTED: &str = "modify-restricted";
    /// 422 on cancel.
    pub const CANCEL_RESTRICTED: &str = "cancel-restricted";
    /// 429.
    pub const RATE_LIMIT_EXCEEDED: &str = "rate-limit-exceeded";
    /// 500 / 503.
    pub const INTERNAL_ERROR: &str = "internal-error";
    /// 500 — `data.retryAfterSeconds`.
    pub const MAINTENANCE: &str = "maintenance";

    /// The 401 codes after which a fresh token may succeed.
    pub const TOKEN_REJECTED: [&str; 3] = [EXPIRED_TOKEN, TOKEN_REVOKED, INVALID_TOKEN];
}

/// Why a request got no usable answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HttpFailure {
    /// The connection was never established (TCP or TLS): nothing was sent.
    Connect,
    /// The connection was not established within the timeout: nothing was
    /// sent (a timeout all the same — the broker view names it
    /// `TimeoutException`, as `httpx.ConnectTimeout` is one).
    ConnectTimeout,
    /// No answer within the timeout — the request may have been sent.
    Timeout,
    /// Sending failed or the connection was cut — the request may have been
    /// sent.
    Send,
    /// The status arrived but the body could not be read.
    ReadBody,
}

impl HttpFailure {
    /// The fixed word of the stage.
    pub const fn as_str(self) -> &'static str {
        match self {
            HttpFailure::Connect => "connecting",
            HttpFailure::ConnectTimeout => "connecting (timed out)",
            HttpFailure::Timeout => "waiting for the reply",
            HttpFailure::Send => "sending",
            HttpFailure::ReadBody => "reading the reply",
        }
    }
}

/// Where certainty about a write was lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AmbiguousStage {
    /// No answer within the timeout.
    Timeout,
    /// Sending failed or the connection was cut after it opened.
    Send,
    /// The status arrived, the body did not.
    ReadBody,
    /// A 2xx whose body is not the documented `{"result": …}`.
    UndecodableAcceptance,
    /// A 2xx that contradicts the request (another `clientOrderId` echoed).
    Inconsistent,
    /// A redirect: never followed, and not proof of anything — a 303 is how a
    /// server that processed a POST points at its result.
    Redirected,
}

impl AmbiguousStage {
    /// The fixed word of the stage.
    pub const fn as_str(self) -> &'static str {
        match self {
            AmbiguousStage::Timeout => "timeout",
            AmbiguousStage::Send => "send",
            AmbiguousStage::ReadBody => "read_body",
            AmbiguousStage::UndecodableAcceptance => "undecodable_acceptance",
            AmbiguousStage::Inconsistent => "inconsistent",
            AmbiguousStage::Redirected => "redirected",
        }
    }
}

/// What a failed write did at the broker ([`TossError::submit_fate`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SubmitFate {
    /// Nothing reached Toss: the request was refused locally or the
    /// connection never opened.
    NotSent,
    /// Toss answered and placed (or changed) nothing.
    Refused,
    /// Toss may have placed (or changed) it: record UNKNOWN and reconcile
    /// ([`crate::reconcile`]). Never resend blindly.
    Unknown,
}

/// Everything that can go wrong.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TossError {
    /// The credential env file was refused (file and key named, never a value).
    #[error("credentials: {reason}")]
    Config {
        /// Why.
        reason: String,
    },
    /// A request URL is not on a Toss host. Scheme, host and port only.
    #[error("refused: {authority} is not a Toss Open API host")]
    HostNotToss {
        /// `scheme://host[:port]` of the refused URL.
        authority: String,
    },
    /// A request field outside its contract, refused before anything was sent.
    #[error("invalid request field {field}: {reason}")]
    InvalidRequest {
        /// The field, spec spelling.
        field: &'static str,
        /// Why.
        reason: String,
    },
    /// The token issuance was refused (`OAuth2ErrorResponse.error`).
    #[error("token issuance refused: HTTP {http_status} error={}", error.as_deref().unwrap_or("-"))]
    Auth {
        /// HTTP status (`200` for an unusable success body).
        http_status: u16,
        /// The OAuth `error` code (`invalid_client`, …) or a fixed reason.
        error: Option<String>,
    },
    /// A new token is needed inside the local issuance cooldown
    /// ([`crate::auth::ISSUE_COOLDOWN`]).
    #[error("token issuance cooling down for {retry_after_ms} ms")]
    TokenCooldown {
        /// How long until issuance is allowed again.
        retry_after_ms: u64,
    },
    /// Another process held the issuance lock for longer than the wait
    /// ([`crate::auth::LOCK_TIMEOUT`]): this process did **not** issue.
    #[error("token issuance lock held by another process; waited {waited_ms} ms")]
    TokenLockBusy {
        /// How long this process waited.
        waited_ms: u64,
    },
    /// The token cache file could not be used.
    #[error("token cache {path}: {reason}")]
    TokenCache {
        /// Cache file path.
        path: String,
        /// What failed (an I/O error kind).
        reason: String,
    },
    /// Toss answered with an `ErrorResponse` (400, 401, 403, 404, 409, 422,
    /// 500, 503, …).
    #[error("{op}: HTTP {status} code={code} request_id={} message={message}", request_id.as_deref().unwrap_or("-"))]
    Http {
        /// The operation.
        op: Operation,
        /// HTTP status.
        status: u16,
        /// `error.code` (`-` when the body had none).
        code: String,
        /// `error.message`, masked and bounded (may be empty by Toss policy).
        message: String,
        /// `error.requestId`, else the `X-Request-Id` header.
        request_id: Option<String>,
        /// `error.data`, the resolution hint.
        data: Option<Box<Value>>,
    },
    /// 429: the group's bucket is empty.
    #[error("{op}: rate limited ({group}) retry_after_s={}", retry_after_s.map_or_else(|| "-".to_string(), |s| s.to_string()))]
    RateLimited {
        /// The operation.
        op: Operation,
        /// Its Rate Limits Group.
        group: RateGroup,
        /// `Retry-After`, seconds.
        retry_after_s: Option<u64>,
        /// `X-RateLimit-Limit` (per second, burst capacity).
        limit: Option<u64>,
        /// `X-RateLimit-Remaining`.
        remaining: Option<u64>,
        /// `X-RateLimit-Reset`: seconds until one token refills.
        reset_s: Option<u64>,
        /// `error.requestId`, else the `X-Request-Id` header.
        request_id: Option<String>,
    },
    /// No answer. For a write this is only [`HttpFailure::Connect`] — nothing
    /// was sent; every other failure of a write is [`TossError::Ambiguous`].
    #[error("{op}: transport failed while {}", stage.as_str())]
    Transport {
        /// The operation.
        op: Operation,
        /// Where it failed.
        stage: HttpFailure,
    },
    /// A write may have reached Toss and what it did is unknown — one of the
    /// UNKNOWN causes; the whole rule is [`TossError::submit_fate`].
    #[error("{op}: ambiguous ({}) http_status={}", stage.as_str(), http_status.map_or_else(|| "-".to_string(), |s| s.to_string()))]
    Ambiguous {
        /// The operation.
        op: Operation,
        /// Where certainty was lost.
        stage: AmbiguousStage,
        /// HTTP status, when one arrived.
        http_status: Option<u16>,
    },
    /// A response body did not have the documented shape.
    #[error("{op}: unexpected response shape: {reason}")]
    Decode {
        /// The operation.
        op: Operation,
        /// What was missing or malformed (never the body).
        reason: String,
    },
    /// A read was answered with a redirect, which is never followed.
    #[error("{op}: redirect (HTTP {http_status}) refused")]
    Redirected {
        /// The operation.
        op: Operation,
        /// The status.
        http_status: u16,
    },
    /// A paged read ran past its page cap.
    #[error("{op}: more than {max_pages} pages")]
    TooManyPages {
        /// The operation.
        op: Operation,
        /// The cap.
        max_pages: usize,
    },
    /// The websocket could not be opened or written.
    #[error("websocket: {stage}")]
    WebSocket {
        /// Fixed stage name.
        stage: &'static str,
    },
    /// The websocket handshake was answered with a status other than `101`
    /// (`401` token, `403` IP not allowed, `503`).
    #[error("websocket handshake refused: HTTP {http_status}")]
    WebSocketHandshake {
        /// The status.
        http_status: u16,
    },
    /// The websocket failed while receiving (failure category, fixed words).
    #[error("websocket: receiving ({kind})")]
    WebSocketReceive {
        /// Failure category.
        kind: String,
    },
    /// A realtime frame could not be read.
    #[error("realtime frame: {reason}")]
    Frame {
        /// Fixed reason; never frame content.
        reason: String,
    },
    /// The system clock is before 1970 or out of range.
    #[error("system clock is before 1970 or out of range")]
    Clock,
    /// A same-key re-request whose idempotency window closed before it could
    /// leave (the token, the pacing): **not sent** — past the window the same
    /// key would be a new order (safety audit HIGH-2).
    #[error("{op}: the idempotency key's window closed before the re-request left - not sent")]
    ResendWindowClosed {
        /// The operation.
        op: Operation,
    },
}

/// A tick-size refusal's hint (`400 invalid-request`, `data.tickSize`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TickHint {
    /// `data.field` (`price`, `first.orderPrice`, …).
    pub field: Option<String>,
    /// `data.tickSize` — the correct tick.
    pub tick_size: TossDecimal,
    /// `data.nearestPrices` — `[lower, upper]` valid prices.
    pub nearest_prices: Vec<TossDecimal>,
}

/// An amount limit (`data.limits`: `threshold` of the 1억원 confirmation,
/// `maxAmount` of the 30억원 cap).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AmountLimit {
    /// `threshold` or `maxAmount`.
    pub amount: TossDecimal,
    /// `currency`.
    pub currency: Option<String>,
}

impl TossError {
    /// What a failed write did at the broker (module doc).
    pub fn submit_fate(&self) -> SubmitFate {
        match self {
            TossError::Config { .. }
            | TossError::HostNotToss { .. }
            | TossError::InvalidRequest { .. }
            | TossError::Auth { .. }
            | TossError::TokenCooldown { .. }
            | TossError::TokenLockBusy { .. }
            | TossError::TokenCache { .. }
            | TossError::TooManyPages { .. }
            | TossError::WebSocket { .. }
            | TossError::WebSocketHandshake { .. }
            | TossError::WebSocketReceive { .. }
            | TossError::Frame { .. }
            | TossError::Clock
            | TossError::ResendWindowClosed { .. } => SubmitFate::NotSent,
            TossError::Transport { stage, .. } => match stage {
                HttpFailure::Connect | HttpFailure::ConnectTimeout => SubmitFate::NotSent,
                HttpFailure::Timeout | HttpFailure::Send | HttpFailure::ReadBody => {
                    SubmitFate::Unknown
                }
            },
            TossError::RateLimited { .. } => SubmitFate::Refused,
            TossError::Http { status, code, .. } => {
                if *status >= 500
                    || (*status == 409 && code == codes::REQUEST_IN_PROGRESS)
                    || (*status == 422 && code == codes::IDEMPOTENCY_KEY_CONFLICT)
                {
                    SubmitFate::Unknown
                } else {
                    SubmitFate::Refused
                }
            }
            TossError::Ambiguous { .. }
            | TossError::Decode { .. }
            | TossError::Redirected { .. } => SubmitFate::Unknown,
        }
    }

    /// The HTTP status, when Toss answered.
    pub const fn http_status(&self) -> Option<u16> {
        match self {
            TossError::Auth { http_status, .. } | TossError::Redirected { http_status, .. } => {
                Some(*http_status)
            }
            TossError::Http { status, .. } => Some(*status),
            TossError::RateLimited { .. } => Some(429),
            TossError::Ambiguous { http_status, .. } => *http_status,
            TossError::WebSocketHandshake { http_status } => Some(*http_status),
            _ => None,
        }
    }

    /// `error.code` of an API error (`rate-limit-exceeded` for a 429).
    pub fn code(&self) -> Option<&str> {
        match self {
            TossError::Http { code, .. } => Some(code.as_str()),
            TossError::RateLimited { .. } => Some(codes::RATE_LIMIT_EXCEEDED),
            TossError::Auth { error, .. } => error.as_deref(),
            _ => None,
        }
    }

    /// Whether this is the API error `status` + `code`.
    pub fn is(&self, status: u16, code: &str) -> bool {
        matches!(self, TossError::Http { status: s, code: c, .. } if *s == status && c == code)
    }

    /// A 401 after which a fresh token may succeed (`expired-token`,
    /// `token-revoked`, `invalid-token`).
    pub fn is_token_rejected(&self) -> bool {
        matches!(self, TossError::Http { status: 401, code, .. } if codes::TOKEN_REJECTED.contains(&code.as_str()))
    }

    /// `error.data`.
    pub fn data(&self) -> Option<&Value> {
        match self {
            TossError::Http { data, .. } => data.as_deref(),
            _ => None,
        }
    }

    /// `data.field`.
    pub fn data_field(&self) -> Option<&str> {
        self.data()?.get("field")?.as_str()
    }

    /// The correct tick of a tick-size refusal.
    pub fn tick_hint(&self) -> Option<TickHint> {
        let data = self.data()?;
        let tick_size = TossDecimal::parse(data.get("tickSize")?.as_str()?)?;
        let nearest_prices = data
            .get("nearestPrices")
            .and_then(Value::as_array)
            .map(|prices| {
                prices
                    .iter()
                    .filter_map(|p| p.as_str().and_then(TossDecimal::parse))
                    .collect()
            })
            .unwrap_or_default();
        Some(TickHint {
            field: data
                .get("field")
                .and_then(Value::as_str)
                .map(str::to_string),
            tick_size,
            nearest_prices,
        })
    }

    /// How long Toss asks to wait: `Retry-After` of a 429, else
    /// `data.retryAfterSeconds` (409 `already-processing`, 500 `maintenance`).
    pub fn retry_after_seconds(&self) -> Option<u64> {
        match self {
            TossError::RateLimited { retry_after_s, .. } => *retry_after_s,
            _ => self.data()?.get("retryAfterSeconds")?.as_u64(),
        }
    }

    /// `data.retryAfterAt` (ISO 8601 with offset, KST) — `order-hours-closed`.
    pub fn retry_after_at(&self) -> Option<&str> {
        self.data()?.get("retryAfterAt")?.as_str()
    }

    /// `data.limits` (`threshold` or `maxAmount`, and `currency`).
    pub fn amount_limit(&self) -> Option<AmountLimit> {
        let limits = self.data()?.get("limits")?;
        let amount = limits
            .get("threshold")
            .or_else(|| limits.get("maxAmount"))?
            .as_str()
            .and_then(TossDecimal::parse)?;
        Some(AmountLimit {
            amount,
            currency: limits
                .get("currency")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }
}

/// The shortest run of ASCII digits [`mask_digit_runs`] masks: eight — an
/// account number is eleven digits (`Account.accountNo` example
/// `12345678901`); a price, a quantity or a six-character code is shorter.
pub const MASKED_DIGIT_RUN: usize = 8;

/// `text` with every run of [`MASKED_DIGIT_RUN`] or more ASCII digits masked,
/// digit for digit (`*`). A broker's free-text message may echo an account
/// number; this crate never reports one unmasked.
pub fn mask_digit_runs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.len() >= MASKED_DIGIT_RUN {
            out.extend(std::iter::repeat_n('*', run.len()));
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for ch in text.chars() {
        if ch.is_ascii_digit() {
            run.push(ch);
        } else {
            flush(&mut run, &mut out);
            out.push(ch);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// Masks ([`mask_digit_runs`]), trims and bounds a broker message to 200
/// characters.
pub fn bounded_msg(raw: &str) -> String {
    const MAX_CHARS: usize = 200;
    let masked = mask_digit_runs(raw);
    let trimmed = masked.trim();
    if trimmed.chars().count() <= MAX_CHARS {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(MAX_CHARS).collect();
    out.push('…');
    out
}

/// Reads a non-2xx answer: a 429 is [`TossError::RateLimited`] (with the
/// rate headers), anything else with an `ErrorResponse` body is
/// [`TossError::Http`]. A body that is not an `ErrorResponse` keeps the status
/// with code `-`.
pub fn error_from_response(
    op: Operation,
    status: u16,
    rate: &RateHeaders,
    request_id_header: Option<&str>,
    body: &[u8],
) -> TossError {
    let error = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|value| value.get("error").filter(|e| e.is_object()).cloned());
    let text = |key: &str| {
        error
            .as_ref()
            .and_then(|e| e.get(key))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let request_id = text("requestId").or_else(|| request_id_header.map(str::to_string));
    if status == 429 {
        return TossError::RateLimited {
            op,
            group: op.group(),
            retry_after_s: rate.retry_after_s,
            limit: rate.limit,
            remaining: rate.remaining,
            reset_s: rate.reset_s,
            request_id,
        };
    }
    TossError::Http {
        op,
        status,
        code: text("code")
            .filter(|code| !code.is_empty())
            .unwrap_or_else(|| "-".to_string()),
        message: text("message").map(|m| bounded_msg(&m)).unwrap_or_default(),
        request_id,
        data: error
            .as_ref()
            .and_then(|e| e.get("data"))
            .filter(|d| d.is_object())
            .cloned()
            .map(Box::new),
    }
}

/// Reads a 2xx body `{"result": T}`.
///
/// # Errors
///
/// [`TossError::Decode`] naming what was wrong (never the body).
pub fn decode_result<T: serde::de::DeserializeOwned>(
    op: Operation,
    body: &[u8],
) -> Result<T, TossError> {
    let value: Value = serde_json::from_slice(body).map_err(|_| TossError::Decode {
        op,
        reason: "body is not JSON".to_string(),
    })?;
    let result = match value {
        Value::Object(mut map) => map.remove("result").ok_or_else(|| TossError::Decode {
            op,
            reason: "no `result` in the success envelope".to_string(),
        })?,
        _ => {
            return Err(TossError::Decode {
                op,
                reason: "body is not a JSON object".to_string(),
            });
        }
    };
    serde_json::from_value(result).map_err(|error| TossError::Decode {
        op,
        // serde_json's message names the field and the expected type; it
        // quotes no value of a string field.
        reason: format!("result: {}", bounded_msg(&error.to_string())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate() -> RateHeaders {
        RateHeaders::default()
    }

    #[test]
    fn the_fate_table() {
        let http = |status: u16, code: &str| TossError::Http {
            op: Operation::CreateOrder,
            status,
            code: code.to_string(),
            message: String::new(),
            request_id: None,
            data: None,
        };
        assert_eq!(
            http(409, codes::REQUEST_IN_PROGRESS).submit_fate(),
            SubmitFate::Unknown
        );
        assert_eq!(
            http(409, codes::OPPOSITE_PENDING_ORDER_EXISTS).submit_fate(),
            SubmitFate::Refused
        );
        assert_eq!(
            http(422, codes::IDEMPOTENCY_KEY_CONFLICT).submit_fate(),
            SubmitFate::Unknown
        );
        assert_eq!(
            http(422, codes::INSUFFICIENT_BUYING_POWER).submit_fate(),
            SubmitFate::Refused
        );
        assert_eq!(
            http(500, codes::INTERNAL_ERROR).submit_fate(),
            SubmitFate::Unknown
        );
        assert_eq!(http(503, "-").submit_fate(), SubmitFate::Unknown);
        assert_eq!(
            http(400, codes::INVALID_REQUEST).submit_fate(),
            SubmitFate::Refused
        );
        assert_eq!(
            http(401, codes::EXPIRED_TOKEN).submit_fate(),
            SubmitFate::Refused
        );
        assert!(http(401, codes::TOKEN_REVOKED).is_token_rejected());
        assert!(!http(401, codes::LOGIN_USER_NOT_FOUND).is_token_rejected());
        let transport = |stage| TossError::Transport {
            op: Operation::CreateOrder,
            stage,
        };
        assert_eq!(
            transport(HttpFailure::Connect).submit_fate(),
            SubmitFate::NotSent
        );
        assert_eq!(
            transport(HttpFailure::ConnectTimeout).submit_fate(),
            SubmitFate::NotSent
        );
        assert_eq!(
            TossError::TokenLockBusy { waited_ms: 15_000 }.submit_fate(),
            SubmitFate::NotSent
        );
        assert_eq!(
            TossError::ResendWindowClosed {
                op: Operation::CreateOrder
            }
            .submit_fate(),
            SubmitFate::NotSent,
            "a re-request held back past its window never left"
        );
        assert_eq!(
            transport(HttpFailure::Timeout).submit_fate(),
            SubmitFate::Unknown
        );
        let ambiguous = TossError::Ambiguous {
            op: Operation::CreateOrder,
            stage: AmbiguousStage::Send,
            http_status: None,
        };
        assert_eq!(ambiguous.submit_fate(), SubmitFate::Unknown);
        let limited = error_from_response(Operation::CreateOrder, 429, &rate(), None, b"{}");
        assert_eq!(limited.submit_fate(), SubmitFate::Refused);
        let local = TossError::InvalidRequest {
            field: "clientOrderId",
            reason: "x".to_string(),
        };
        assert_eq!(local.submit_fate(), SubmitFate::NotSent);
    }

    #[test]
    fn an_error_body_is_read_and_a_garbage_one_keeps_the_status() {
        let body = br#"{"error":{"requestId":"r1","code":"invalid-request","message":"bad","data":{"field":"price","tickSize":"100","nearestPrices":["50100","50200"]}}}"#;
        let error = error_from_response(Operation::CreateOrder, 400, &rate(), Some("hdr"), body);
        assert!(error.is(400, codes::INVALID_REQUEST));
        let hint = error.tick_hint().expect("tick");
        assert_eq!(hint.tick_size.to_string(), "100");
        assert_eq!(hint.field.as_deref(), Some("price"));
        assert_eq!(
            hint.nearest_prices
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["50100", "50200"]
        );
        let text = error.to_string();
        assert!(
            text.contains("request_id=r1") && text.contains("code=invalid-request"),
            "{text}"
        );
        let garbage =
            error_from_response(Operation::GetOrders, 502, &rate(), Some("hdr"), b"<html>");
        assert!(garbage.is(502, "-"));
        assert_eq!(garbage.submit_fate(), SubmitFate::Unknown);
        match garbage {
            TossError::Http { request_id, .. } => assert_eq!(request_id.as_deref(), Some("hdr")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn messages_are_masked_and_bounded() {
        assert_eq!(
            mask_digit_runs("계좌 12345678901 주문 70000"),
            "계좌 *********** 주문 70000"
        );
        assert_eq!(bounded_msg(&"가".repeat(300)).chars().count(), 201);
    }

    #[test]
    fn the_result_envelope_is_required() {
        let ok: crate::model::OrderOperationResponse =
            decode_result(Operation::CancelOrder, br#"{"result":{"orderId":"x"}}"#).expect("ok");
        assert_eq!(ok.order_id, "x");
        for bad in [
            &b"[]"[..],
            &b"{}"[..],
            &b"nope"[..],
            &br#"{"result":{"id":"x"}}"#[..],
        ] {
            assert!(matches!(
                decode_result::<crate::model::OrderOperationResponse>(Operation::CancelOrder, bad),
                Err(TossError::Decode { .. })
            ));
        }
    }
}
