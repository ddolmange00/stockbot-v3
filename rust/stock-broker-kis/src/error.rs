//! One error type for the crate.
//!
//! No variant carries a secret, a request URL with its query (the account
//! number travels there), a token, or the text of a `reqwest`/`tungstenite`
//! error (both render URLs and headers). Transport failures collapse into a
//! fixed stage string this crate wrote. `msg1` — KIS's own human message — is
//! kept on API refusals: it names why KIS refused and holds none of our
//! secrets.

/// Everything that can go wrong outside an order outcome.
///
/// An order POST that reached KIS is **not** an error: its result is an
/// [`crate::order::OrderOutcome`]. Only a refusal before anything was sent is.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum KisError {
    /// The env file could not be read.
    #[error("env file {path}: {kind}")]
    EnvIo {
        /// Path of the file.
        path: String,
        /// `std::io::ErrorKind` rendering.
        kind: String,
    },
    /// A line of the env file is malformed. The value is never echoed.
    #[error("env file {path}: line {line}: {reason}")]
    EnvFile {
        /// Path of the file.
        path: String,
        /// 1-based line number.
        line: usize,
        /// What was wrong.
        reason: String,
    },
    /// The boot guard refused the file (keys are named, values never).
    #[error("boot refused: {reason}")]
    BootRefused {
        /// Why.
        reason: String,
    },
    /// A required key is absent or blank.
    #[error("env file {path}: {key} is required and must not be blank")]
    EnvMissing {
        /// Path of the file.
        path: String,
        /// The key.
        key: &'static str,
    },
    /// A key holds a value outside its contract. The value is never echoed.
    #[error("env file {path}: {key} {reason}")]
    EnvInvalid {
        /// Path of the file.
        path: String,
        /// The key.
        key: &'static str,
        /// The contract it broke.
        reason: &'static str,
    },
    /// A request URL is not on the KIS paper host. Scheme, host and port only.
    #[error("refused: {authority} is not the KIS paper {channel} host")]
    HostNotPaper {
        /// `rest` or `websocket`.
        channel: &'static str,
        /// `scheme://host:port` of the refused URL.
        authority: String,
    },
    /// A request field is outside its contract (built locally, never sent).
    #[error("invalid request field {field}: {reason}")]
    InvalidRequest {
        /// Field name, KIS spelling.
        field: &'static str,
        /// Why.
        reason: String,
    },
    /// The access-token exchange failed.
    #[error("token: {reason}")]
    Token {
        /// Fixed reason, HTTP status and `msg_cd` only.
        reason: String,
    },
    /// A new token is needed but KIS allows one issuance per minute per app
    /// key (`EGW00133`); this one was issued too recently.
    #[error("token issuance cooling down for {retry_after_ms} ms (KIS: one per minute)")]
    TokenCooldown {
        /// How long until issuance is allowed again.
        retry_after_ms: u64,
    },
    /// The websocket approval-key exchange failed.
    #[error("approval key: {reason}")]
    Approval {
        /// Fixed reason, HTTP status only.
        reason: String,
    },
    /// The HTTP request could not be completed.
    #[error("{tr_id}: transport failed while {stage}")]
    Transport {
        /// TR id of the call.
        tr_id: &'static str,
        /// Fixed stage name.
        stage: &'static str,
    },
    /// KIS answered a query with a refusal (after the retries the call allows).
    #[error("{tr_id}: HTTP {http_status} rt_cd={rt_cd} msg_cd={msg_cd} msg={msg}")]
    Api {
        /// TR id of the call.
        tr_id: &'static str,
        /// HTTP status.
        http_status: u16,
        /// `rt_cd`, `-` when absent.
        rt_cd: String,
        /// `msg_cd`, `-` when absent.
        msg_cd: String,
        /// `msg1`, trimmed and bounded; `-` when absent.
        msg: String,
    },
    /// A response body did not have the shape the TR documents.
    #[error("{tr_id}: unexpected response shape: {reason}")]
    Shape {
        /// TR id of the call.
        tr_id: &'static str,
        /// What was missing or malformed.
        reason: String,
    },
    /// A continuation query ran past the page cap.
    #[error("{tr_id}: more than {max_pages} pages")]
    TooManyPages {
        /// TR id of the call.
        tr_id: &'static str,
        /// The cap.
        max_pages: usize,
    },
    /// An execution-notice frame could not be decoded.
    #[error("notice: {reason}")]
    Notice {
        /// Fixed reason; never frame content.
        reason: String,
    },
    /// The notice websocket failed.
    #[error("websocket: {stage}")]
    WebSocket {
        /// Fixed stage name.
        stage: &'static str,
    },
    /// The order sender was asked for while `KIS_PAPER_SUBMIT=0`.
    #[error("order submission is off (KIS_PAPER_SUBMIT=0): would-submit only")]
    SubmitDisabled,
    /// The token cache could not be used.
    #[error("token cache {path}: {reason}")]
    TokenCache {
        /// Cache file path.
        path: String,
        /// What failed.
        reason: String,
    },
    /// The system clock is unusable.
    #[error("system clock is before 1970 or out of range")]
    Clock,
}

/// Bounds and trims a KIS `msg1` for an error or an outcome.
pub(crate) fn bounded_msg(raw: &str) -> String {
    const MAX_CHARS: usize = 200;
    let trimmed = raw.trim();
    if trimmed.chars().count() <= MAX_CHARS {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(MAX_CHARS).collect();
    out.push('…');
    out
}
