//! KIS websocket approval key.
//!
//! `POST <rest_base>/oauth2/Approval` with the app key pair returns the
//! `approval_key` that every subscribe payload carries. The exchange is the
//! only place in this crate where the app secret leaves memory, and the reply
//! is the only other secret we hold.
//!
//! Three rules hold here:
//!
//! * no env read — the caller passes the credentials in, so the library is
//!   testable without touching a process environment;
//! * no provider text in an error — a `reqwest::Error` renders the URL and a
//!   4xx body renders whatever KIS wrote, so failures collapse into
//!   [`StreamError::ApprovalTransport`] / [`StreamError::ApprovalStatus`];
//! * no logging of the response — not even at `trace`.

use serde::{Deserialize, Serialize};

use crate::config::SecretString;
use crate::error::StreamError;

/// Path of the approval endpoint, appended to the REST host.
pub const APPROVAL_PATH: &str = "/oauth2/Approval";

/// The websocket approval key.
///
/// A separate type from [`SecretString`] so a function that wants an approval
/// key cannot be handed an app secret by mistake.
#[derive(Clone, Debug)]
pub struct ApprovalKey(SecretString);

impl ApprovalKey {
    /// Wraps an approval key, refusing a blank one.
    ///
    /// This is the structural form of "no connection without approval": the
    /// session takes an `ApprovalKey` by value, and a blank one cannot be
    /// constructed, so there is no code path that subscribes without a key.
    pub fn new(value: impl Into<String>) -> Result<ApprovalKey, StreamError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(StreamError::ApprovalMissingKey);
        }
        Ok(ApprovalKey(SecretString::new(value)?))
    }

    /// The key itself, for the subscribe payload. The only call site is
    /// [`crate::session::subscribe_payload`].
    pub fn expose(&self) -> &str {
        self.0.expose()
    }
}

/// Request body of `/oauth2/Approval`, field order as the KIS sample posts it.
#[derive(Serialize)]
struct ApprovalRequest<'a> {
    grant_type: &'a str,
    appkey: &'a str,
    secretkey: &'a str,
}

/// Only the one field we consume. Everything else in the reply is ignored and
/// never stored.
#[derive(Deserialize)]
struct ApprovalResponse {
    #[serde(default)]
    approval_key: Option<String>,
}

/// Exchanges the app key pair for a websocket approval key.
///
/// `rest_base` is the environment's host ([`crate::config::KisEnv::rest_base`]);
/// it is never derived from user input inside this function, so the secret
/// cannot be posted to an arbitrary host by config typo — the environment
/// decides.
pub async fn approval_key(
    client: &reqwest::Client,
    rest_base: &str,
    app_key: &SecretString,
    app_secret: &SecretString,
) -> Result<ApprovalKey, StreamError> {
    let url = format!("{}{APPROVAL_PATH}", rest_base.trim_end_matches('/'));
    let body = ApprovalRequest {
        grant_type: "client_credentials",
        appkey: app_key.expose(),
        secretkey: app_secret.expose(),
    };

    let response = client
        .post(&url)
        .header("content-type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|_| StreamError::ApprovalTransport { stage: "sending" })?;

    let status = response.status();
    if !status.is_success() {
        return Err(StreamError::ApprovalStatus {
            status: status.as_u16(),
        });
    }

    let decoded: ApprovalResponse =
        response
            .json()
            .await
            .map_err(|_| StreamError::ApprovalTransport {
                stage: "decoding the response body",
            })?;

    match decoded.approval_key {
        Some(key) if !key.trim().is_empty() => ApprovalKey::new(key),
        _ => Err(StreamError::ApprovalMissingKey),
    }
}
