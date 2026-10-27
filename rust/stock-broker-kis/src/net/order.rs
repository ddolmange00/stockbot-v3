//! The paper order POSTs (feature `order`).
//!
//! [`KisPaperOrderSender`] is the only type in the crate that can send an
//! order, and it exists only when `KIS_PAPER_SUBMIT=1`
//! ([`KisError::SubmitDisabled`] otherwise). Each call sends **once**:
//!
//! * before sending — host check, token, body validation — a failure is an
//!   `Err`: nothing left this process;
//! * after the request may have left — whatever happens is an
//!   [`OrderOutcome`] ([`crate::order::classify_order_response`]), and a lost
//!   or unreadable answer is [`OrderOutcome::AmbiguousSubmit`]. There is no
//!   retry loop (`crate::pacing::decide` answers `Stop` for every
//!   [`crate::pacing::CallKind::OrderPost`]); the caller records UNKNOWN and
//!   reconciles from the balance, the daily orders and the notice channel.
//!
//! A refused token (`AuthFailed`) is dropped so the *next* call — the caller's
//! decision — gets a fresh one.

use crate::config::SubmitMode;
use crate::error::KisError;
use crate::market::PaperMarket;
use crate::order::{
    AmbiguousStage, CashOrder, OrderAnswer, OrderOutcome, OrderRequest, RvseCnclOrder,
    UsCancelOrder, UsOrder, cash_order_request, classify_order_response, order_answer,
    rvsecncl_request, us_cancel_request, us_order_request,
};

use super::KisPaperClient;

/// Sends paper orders through a [`KisPaperClient`] (module doc).
#[derive(Debug)]
pub struct KisPaperOrderSender<'a> {
    client: &'a mut KisPaperClient,
}

impl<'a> KisPaperOrderSender<'a> {
    /// Wraps the client when its credentials allow submission.
    ///
    /// # Errors
    ///
    /// [`KisError::SubmitDisabled`] when `KIS_PAPER_SUBMIT=0`.
    pub fn new(client: &'a mut KisPaperClient) -> Result<KisPaperOrderSender<'a>, KisError> {
        if client.submit_mode() != SubmitMode::Submit {
            return Err(KisError::SubmitDisabled);
        }
        Ok(KisPaperOrderSender { client })
    }

    /// Sends one cash order.
    ///
    /// # Errors
    ///
    /// Pre-send refusals only (module doc).
    pub async fn submit_cash_order(&mut self, order: &CashOrder) -> Result<OrderOutcome, KisError> {
        self.client.require_market(PaperMarket::Kr, "order-cash")?;
        let request = cash_order_request(self.client.account(), order)?;
        self.post(&request).await
    }

    /// Sends one revise/cancel.
    ///
    /// # Errors
    ///
    /// Pre-send refusals only (module doc).
    pub async fn submit_rvsecncl(
        &mut self,
        order: &RvseCnclOrder,
    ) -> Result<OrderOutcome, KisError> {
        self.client
            .require_market(PaperMarket::Kr, "order-rvsecncl")?;
        let request = rvsecncl_request(self.client.account(), order)?;
        self.post(&request).await
    }

    /// Sends one US limit order (the US account only).
    ///
    /// # Errors
    ///
    /// Pre-send refusals only (module doc), and a KR account.
    pub async fn submit_us_order(&mut self, order: &UsOrder) -> Result<OrderOutcome, KisError> {
        self.client
            .require_market(PaperMarket::Us, "overseas order")?;
        let request = us_order_request(self.client.account(), order)?;
        self.post(&request).await
    }

    /// Sends one US cancel (the US account only).
    ///
    /// # Errors
    ///
    /// Pre-send refusals only (module doc), and a KR account.
    pub async fn submit_us_cancel(
        &mut self,
        order: &UsCancelOrder,
    ) -> Result<OrderOutcome, KisError> {
        self.client
            .require_market(PaperMarket::Us, "overseas order-rvsecncl")?;
        let request = us_cancel_request(self.client.account(), order)?;
        self.post(&request).await
    }

    /// [`Self::submit_cash_order`], with KIS's answer as given ([`OrderAnswer`]) beside its
    /// classification — for a probe that reports it verbatim. The same single send.
    ///
    /// # Errors
    ///
    /// Pre-send refusals only (module doc).
    pub async fn submit_cash_order_answered(
        &mut self,
        order: &CashOrder,
    ) -> Result<(OrderOutcome, OrderAnswer), KisError> {
        self.client.require_market(PaperMarket::Kr, "order-cash")?;
        let request = cash_order_request(self.client.account(), order)?;
        self.post_answered(&request).await
    }

    /// [`Self::submit_rvsecncl`], with KIS's answer as given beside its classification.
    ///
    /// # Errors
    ///
    /// Pre-send refusals only (module doc).
    pub async fn submit_rvsecncl_answered(
        &mut self,
        order: &RvseCnclOrder,
    ) -> Result<(OrderOutcome, OrderAnswer), KisError> {
        self.client
            .require_market(PaperMarket::Kr, "order-rvsecncl")?;
        let request = rvsecncl_request(self.client.account(), order)?;
        self.post_answered(&request).await
    }

    async fn post(&mut self, request: &OrderRequest) -> Result<OrderOutcome, KisError> {
        Ok(self.post_answered(request).await?.0)
    }

    async fn post_answered(
        &mut self,
        request: &OrderRequest,
    ) -> Result<(OrderOutcome, OrderAnswer), KisError> {
        let client = &mut *self.client;
        let (token, _) = client.access_token().await?;
        let url = client.url(request.path());
        client.check_url(&url)?;
        client.pace().await;
        client.stats.requests += 1;
        client.stats.order_posts += 1;
        let sent = client
            .http
            .post(&url)
            .header("content-type", "application/json; charset=utf-8")
            .header("authorization", format!("Bearer {}", token.expose()))
            .header("appkey", client.app_key.expose())
            .header("appsecret", client.app_secret.expose())
            .header("tr_id", request.tr_id())
            .header("custtype", "P")
            .header("tr_cont", "")
            .body(request.body().to_string())
            .send()
            .await;
        let (outcome, answer) = match sent {
            Err(error) => (
                OrderOutcome::AmbiguousSubmit {
                    stage: if error.is_connect() {
                        AmbiguousStage::Connect
                    } else if error.is_timeout() {
                        AmbiguousStage::Timeout
                    } else {
                        AmbiguousStage::Send
                    },
                    http_status: None,
                    msg_cd: None,
                },
                OrderAnswer::default(),
            ),
            Ok(response) => {
                let status = response.status().as_u16();
                match response.bytes().await {
                    Ok(bytes) => (
                        classify_order_response(status, &bytes),
                        order_answer(status, &bytes),
                    ),
                    Err(error) => (
                        OrderOutcome::AmbiguousSubmit {
                            stage: if error.is_timeout() {
                                AmbiguousStage::Timeout
                            } else {
                                AmbiguousStage::ReadBody
                            },
                            http_status: Some(status),
                            msg_cd: None,
                        },
                        OrderAnswer {
                            http_status: Some(status),
                            ..OrderAnswer::default()
                        },
                    ),
                }
            }
        };
        match outcome {
            OrderOutcome::AuthFailed { .. } => client.drop_token(),
            OrderOutcome::RateLimited { .. } => client.stats.rate_limited += 1,
            _ => {}
        }
        Ok((outcome, answer))
    }
}
