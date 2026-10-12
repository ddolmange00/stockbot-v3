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
    /// The notice websocket failed while receiving. `kind` is the transport's
    /// failure category (`net::notice::receive_error_kind`: the tungstenite
    /// variant, with the I/O kind or the protocol violation named) — fixed
    /// words only, no frame bytes, no key material.
    #[error("websocket: receiving ({kind})")]
    WebSocketReceive {
        /// Failure category.
        kind: String,
    },
    /// The order sender was asked for while submission is off
    /// (`deploy.toml` `[[paper]] submit = false`, SB-38).
    #[error("order submission is off ([[paper]] submit = false): would-submit only")]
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
    /// A query was answered with a redirect, which the client never follows
    /// (the token and the account query never go to another URL).
    #[error("{tr_id}: redirect (HTTP {http_status}) refused")]
    Redirected {
        /// The TR.
        tr_id: &'static str,
        /// The redirect status.
        http_status: u16,
    },
    /// A query gave way to an order waiting for the one REST lane (paper
    /// takes one call a second): abandoned, asked again later.
    #[error("{tr_id}: gave way to an order")]
    Preempted {
        /// The TR.
        tr_id: &'static str,
    },
}

/// Bounds and trims a KIS `msg1` for an error or an outcome, every long digit
/// run masked ([`mask_digit_runs`]).
pub(crate) fn bounded_msg(raw: &str) -> String {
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

/// The shortest run of ASCII digits [`mask_digit_runs`] masks: eight — a
/// paper `CANO` is eight digits, and a shorter run (a price, a quantity, a
/// six-digit product code) carries no account identity.
pub const MASKED_DIGIT_RUN: usize = 8;

/// `text` with every run of [`MASKED_DIGIT_RUN`] or more ASCII digits masked,
/// digit for digit (`*`), everything else as it was. A broker's free-text
/// message (`msg1`) may echo an account number; what this crate reports and
/// what execd writes of such a message goes through here first. Codes
/// (`msg_cd`, eight digits on paper) are not free text and are never passed.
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

#[cfg(test)]
mod mask_tests {
    use super::{bounded_msg, mask_digit_runs};

    #[test]
    fn eight_or_more_digits_are_masked_and_nothing_else_moves() {
        assert_eq!(
            mask_digit_runs("계좌 50123456-01 주문 1234567 건"),
            "계좌 ********-01 주문 1234567 건"
        );
        assert_eq!(mask_digit_runs("5012345601"), "**********");
        assert_eq!(mask_digit_runs("005930 70000원"), "005930 70000원");
        assert_eq!(mask_digit_runs(""), "");
        // A KIS message passes through the same mask on its way out.
        assert_eq!(
            bounded_msg("  모의투자 계좌(50123456) 주문불가  "),
            "모의투자 계좌(********) 주문불가"
        );
    }
}
