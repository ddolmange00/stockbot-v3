//! The order writes (feature `order-submit`): create, modify and cancel an
//! order; create, modify and cancel a conditional order.
//!
//! [`TossOrderSender`] is the only type in the crate that can send a write,
//! and it exists only in the `order-submit` build. Each call sends **once**:
//!
//! * before sending — validation (by the request types), host check, token —
//!   a failure is an `Err` whose [`TossError::submit_fate`] is
//!   [`crate::error::SubmitFate::NotSent`];
//! * after the request may have left, whatever happens is classified by the
//!   same rule (`Refused` for a definitive 4xx/429, `Unknown` for a timeout, a
//!   cut connection, an unreadable or redirected answer, a 5xx, `409
//!   request-in-progress`, `422 idempotency-key-conflict`). There is **no
//!   retry** (`crate::pacing::decide` answers `Stop` for every write): the
//!   caller records UNKNOWN and resolves it by the same-key re-request inside
//!   the window or by the order history ([`crate::reconcile`]).
//!
//! Whether a write may be sent at all — the account's `LIVE_ENABLE` approval,
//! preflight, kill — is execd's (STAGE-BOUNDARIES §9-2); this module only
//! sends what it is handed. A 401 that rejects the token drops it, so the
//! *next* call (the caller's decision) takes another.
//!
//! Modify and cancel answer a **new** `orderId` (`OrderOperationResponse`): the
//! venue's FSM chains it to the original. A conditional modify likewise
//! answers a new `conditionalOrderId` and invalidates the old one.

use serde::de::DeserializeOwned;

use crate::client::{TossClient, request_headers};
use crate::endpoint::{Method, Operation};
use crate::error::{AmbiguousStage, HttpFailure, TossError, decode_result, error_from_response};
use crate::host;
use crate::model::{
    ConditionalOrderCreateResponse, ConditionalOrderResponse, OrderOperationResponse, OrderResponse,
};
use crate::request::{
    CANCEL_BODY, ConditionalOrderCreateRequest, ConditionalOrderModifyRequest, OrderCreateRequest,
    OrderModifyRequest, validate_path_id,
};
use crate::transport::{HttpResponse, WriteTransport};

fn ambiguous_stage(failure: HttpFailure) -> AmbiguousStage {
    match failure {
        // Not reached for Connect / ConnectTimeout (handled before), kept total.
        HttpFailure::Connect | HttpFailure::ConnectTimeout | HttpFailure::Send => {
            AmbiguousStage::Send
        }
        HttpFailure::Timeout => AmbiguousStage::Timeout,
        HttpFailure::ReadBody => AmbiguousStage::ReadBody,
    }
}

/// A 2xx body read as `R`; an unreadable acceptance is UNKNOWN, not an error
/// of the request.
fn accepted<R: DeserializeOwned>(op: Operation, response: &HttpResponse) -> Result<R, TossError> {
    decode_result(op, &response.body).map_err(|_| TossError::Ambiguous {
        op,
        stage: AmbiguousStage::UndecodableAcceptance,
        http_status: Some(response.status),
    })
}

/// Sends writes through a [`TossClient`] (module doc).
#[derive(Debug)]
pub struct TossOrderSender<'a, T: WriteTransport> {
    client: &'a mut TossClient<T>,
    /// The instant a same-key re-request must leave by
    /// ([`TossOrderSender::with_deadline`]).
    deadline: Option<std::time::Instant>,
}

impl<'a, T: WriteTransport> TossOrderSender<'a, T> {
    /// Wraps the client.
    pub fn new(client: &'a mut TossClient<T>) -> TossOrderSender<'a, T> {
        TossOrderSender {
            client,
            deadline: None,
        }
    }

    /// The sender with the instant (monotonic, this process) a same-key
    /// re-request must leave by — [`crate::reconcile::resend_remaining`] from
    /// the moment it was decided. Checked right before the transport, after
    /// the token and the pacing: one that would leave later is not sent
    /// ([`TossError::ResendWindowClosed`], `NotSent`). `None`: a first send.
    #[must_use]
    pub fn with_deadline(mut self, deadline: Option<std::time::Instant>) -> TossOrderSender<'a, T> {
        self.deadline = deadline;
        self
    }

    /// One write, sent once (module doc). `body` `None` is a `DELETE`.
    async fn send(
        &mut self,
        op: Operation,
        path: &str,
        account_seq: i64,
        body: Option<String>,
    ) -> Result<HttpResponse, TossError> {
        if !op.is_write() {
            return Err(TossError::InvalidRequest {
                field: "operation",
                reason: format!("{op} is not a write"),
            });
        }
        let deadline = self.deadline;
        let client = &mut *self.client;
        let url = TossClient::<T>::url(path);
        host::check_rest_url(&url)?;
        let token = client.access_token().await?;
        let headers = request_headers(&token, Some(account_seq));
        client.pace(op.group()).await;
        // A re-request decided inside the key's window leaves inside it, or
        // not at all (HIGH-2): the token and the pacing may have taken the rest.
        if deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline) {
            return Err(TossError::ResendWindowClosed { op });
        }
        client.record(op, path);
        client.stats.writes_sent += 1;
        let sent = match op.method() {
            Method::Delete => client.transport.delete(&url, &headers).await,
            Method::Post | Method::Get => {
                client
                    .transport
                    .post_json(
                        &url,
                        &headers,
                        body.unwrap_or_else(|| CANCEL_BODY.to_string()),
                    )
                    .await
            }
        };
        let response = match sent {
            Ok(response) => response,
            Err(stage @ (HttpFailure::Connect | HttpFailure::ConnectTimeout)) => {
                // The connection never opened: nothing was sent.
                return Err(TossError::Transport { op, stage });
            }
            Err(failure) => {
                return Err(TossError::Ambiguous {
                    op,
                    stage: ambiguous_stage(failure),
                    http_status: None,
                });
            }
        };
        let rate = response.rate_headers();
        client.pacer.observe(
            op.group(),
            std::time::Instant::now(),
            &rate,
            response.status,
        );
        match response.status {
            200..=299 => Ok(response),
            300..=399 => Err(TossError::Ambiguous {
                op,
                stage: AmbiguousStage::Redirected,
                http_status: Some(response.status),
            }),
            status => {
                if status == 429 {
                    client.stats.rate_limited += 1;
                }
                let error = error_from_response(
                    op,
                    status,
                    &rate,
                    response.header("x-request-id"),
                    &response.body,
                );
                if error.is_token_rejected() {
                    client.reject_token(&token);
                }
                Err(error)
            }
        }
    }

    /// `POST /api/v1/orders`. Toss echoes the `clientOrderId`; an echo of
    /// another key is UNKNOWN ([`AmbiguousStage::Inconsistent`]).
    ///
    /// # Errors
    ///
    /// [`TossError`] — classify with [`TossError::submit_fate`].
    pub async fn create_order(
        &mut self,
        account_seq: i64,
        request: &OrderCreateRequest,
    ) -> Result<OrderResponse, TossError> {
        let op = Operation::CreateOrder;
        let response = self
            .send(op, op.path_template(), account_seq, Some(request.body()))
            .await?;
        let result: OrderResponse = accepted(op, &response)?;
        if let Some(echo) = &result.client_order_id
            && echo != request.client_order_id().as_str()
        {
            return Err(TossError::Ambiguous {
                op,
                stage: AmbiguousStage::Inconsistent,
                http_status: Some(response.status),
            });
        }
        Ok(result)
    }

    /// `POST /api/v1/orders/{orderId}/modify` → the replacement order's id.
    ///
    /// # Errors
    ///
    /// [`TossError`] — classify with [`TossError::submit_fate`].
    pub async fn modify_order(
        &mut self,
        account_seq: i64,
        order_id: &str,
        request: &OrderModifyRequest,
    ) -> Result<OrderOperationResponse, TossError> {
        validate_path_id(order_id, "orderId")?;
        let op = Operation::ModifyOrder;
        let path = format!("/api/v1/orders/{order_id}/modify");
        let response = self
            .send(op, &path, account_seq, Some(request.body()))
            .await?;
        accepted(op, &response)
    }

    /// `POST /api/v1/orders/{orderId}/cancel` (body `{}`) → the cancel's own
    /// order id.
    ///
    /// # Errors
    ///
    /// [`TossError`] — classify with [`TossError::submit_fate`].
    pub async fn cancel_order(
        &mut self,
        account_seq: i64,
        order_id: &str,
    ) -> Result<OrderOperationResponse, TossError> {
        validate_path_id(order_id, "orderId")?;
        let op = Operation::CancelOrder;
        let path = format!("/api/v1/orders/{order_id}/cancel");
        let response = self
            .send(op, &path, account_seq, Some(CANCEL_BODY.to_string()))
            .await?;
        accepted(op, &response)
    }

    /// `POST /api/v1/conditional-orders` — the broker-side stop backup of a
    /// live lot (STAGE-BOUNDARIES §9-4 SB-48 C).
    ///
    /// # Errors
    ///
    /// [`TossError`] — classify with [`TossError::submit_fate`].
    pub async fn create_conditional_order(
        &mut self,
        account_seq: i64,
        request: &ConditionalOrderCreateRequest,
    ) -> Result<ConditionalOrderCreateResponse, TossError> {
        let op = Operation::CreateConditionalOrder;
        let response = self
            .send(op, op.path_template(), account_seq, Some(request.body()))
            .await?;
        let result: ConditionalOrderCreateResponse = accepted(op, &response)?;
        if let Some(echo) = &result.client_order_id
            && echo != request.client_order_id().as_str()
        {
            return Err(TossError::Ambiguous {
                op,
                stage: AmbiguousStage::Inconsistent,
                http_status: Some(response.status),
            });
        }
        Ok(result)
    }

    /// `POST /api/v1/conditional-orders/{id}/modify` → the **new** id (the old
    /// one is invalid from now on).
    ///
    /// # Errors
    ///
    /// [`TossError`] — classify with [`TossError::submit_fate`].
    pub async fn modify_conditional_order(
        &mut self,
        account_seq: i64,
        conditional_order_id: &str,
        request: &ConditionalOrderModifyRequest,
    ) -> Result<ConditionalOrderResponse, TossError> {
        validate_path_id(conditional_order_id, "conditionalOrderId")?;
        let op = Operation::ModifyConditionalOrder;
        let path = format!("/api/v1/conditional-orders/{conditional_order_id}/modify");
        let response = self
            .send(op, &path, account_seq, Some(request.body()))
            .await?;
        accepted(op, &response)
    }

    /// `DELETE /api/v1/conditional-orders/{id}` — `204` (any 2xx) is done.
    ///
    /// # Errors
    ///
    /// [`TossError`] — classify with [`TossError::submit_fate`].
    pub async fn cancel_conditional_order(
        &mut self,
        account_seq: i64,
        conditional_order_id: &str,
    ) -> Result<(), TossError> {
        validate_path_id(conditional_order_id, "conditionalOrderId")?;
        let op = Operation::CancelConditionalOrder;
        let path = format!("/api/v1/conditional-orders/{conditional_order_id}");
        self.send(op, &path, account_seq, None).await?;
        Ok(())
    }
}
