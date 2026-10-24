//! The report engine (`plan/impl/COMPANY-REPORT.md` §3-3): the Claude Messages API over reqwest
//! (async, rustls), **streamed** (SSE). At effort `xhigh` the model's thinking counts toward
//! `max_tokens` and one call runs for minutes, so the answer arrives as events: the stall limit is
//! the idle timeout between bytes, the hard limit the request timeout. Structured output
//! (`output_config.format` json_schema — Opus and Sonnet 5.5 refuse a forced `tool_choice`) at the
//! configured `output_config.effort`. `thinking` is not sent: adaptive is the models' default, and
//! Sonnet 5.5 refuses `disabled` and a token budget; sampling parameters other than the defaults are
//! refused too, so none is sent. The static system block and the bundle block are cached. Only
//! `text` blocks are read — thinking blocks (empty under the default `display`) are skipped.
//!
//! # The key
//!
//! [`load_key`] opens the configured file (`env/llm.env`) through the explicit-path env parser and
//! keeps **only** `ANTHROPIC_API_KEY`; every other name in the file is dropped unread. The value
//! goes into the `x-api-key` header and nowhere else — no log line, error, document or ledger row
//! carries it. What may be said about it is its shape ([`key_shape`]: the prefix family, not the
//! value), so a refused key (401) can be told apart from a console key of another family.
//!
//! # Refusal fallback
//!
//! With `server_side_fallback` a request carries `fallbacks: "default"` under the beta header
//! [`FALLBACK_BETA`] (the scalar form; pairing it with the array form's header is a 400): a policy
//! decline is re-run server-side on Anthropic's recommended model for the decline's category
//! (Sonnet 5.5: `cyber` and `frontier_llm` on Sonnet 5; `bio`, `reasoning_extraction` and
//! `general_harms` stay declined → `REPORT_OUTPUT_REFUSED`). A `fallback` content block marks each
//! switch; `message_start` names the fallback model when the switch came before any output. The
//! call's [`CallUsage`] then names the model that served (`fallback_from` = the one asked) and is
//! priced attempt by attempt (`usage.iterations`, each at its own model's row of the price table;
//! an entry without a `model` is the asked model's for a `message` attempt and the serving model's
//! for a `fallback_message`). A model the table lacks is charged at the table's dearest prices as
//! an upper bound, `cost_note` `UNPRICED_MODEL` — never 0.
//!
//! # Causes
//!
//! Every way a call can fail is a code ([`EngineError`]): `REPORT_ENGINE_NOT_CONFIGURED`,
//! `REPORT_ENGINE_AUTH_FAILED` (401), `REPORT_ENGINE_FORBIDDEN` (403), `REPORT_BILLING` (402),
//! `REPORT_SPEND_LIMIT` (429 `enforced_spend_limit_reached`), `REPORT_RATE_LIMITED` (429, or a
//! `rate_limit_error` event mid-stream), `REPORT_OVERLOADED` (529, or an `overloaded_error` event),
//! `REPORT_API_REJECTED` (another 4xx), `REPORT_API_ERROR` (5xx, or another error event),
//! `REPORT_API_UNREACHABLE` (connection, timeout, or a stream that ends before `message_stop`),
//! `REPORT_OUTPUT_TRUNCATED` (`stop_reason = max_tokens`, thinking included),
//! `REPORT_OUTPUT_REFUSED` (`stop_reason = refusal` — the fallback declined too, or the category
//! has none), `REPORT_OUTPUT_INVALID` (no text, or not the schema). A failed call that was charged
//! carries its usage.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use serde_json::{Map, Value, json};
use stock_analysis::report::contract::CallUsage;
use stock_stream::config::{EnvFile, SecretString};

use super::config::{EngineSettings, ModelPrices, OpinionSettings, PriceTable, cost_usd};
use super::prompt::{
    OPINION_INSTRUCTION, OPINION_SYSTEM, SYSTEM, WRITE_INSTRUCTION, opinion_schema, output_schema,
};

/// The beta header of the scalar `fallbacks: "default"` form.
pub const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

/// Why the engine cannot run, or why a call failed.
#[derive(Clone, Debug, PartialEq)]
pub struct EngineError {
    /// The code.
    pub code: &'static str,
    /// The detail in the desk's words (never the key).
    pub detail: String,
    /// The HTTP status, when an answer came.
    pub http_status: Option<u16>,
    /// The tokens the call was charged, when the answer said (boxed: the error stays small on
    /// every `Result` path, clippy `result_large_err`).
    pub usage: Option<Box<CallUsage>>,
}

fn error(code: &'static str, detail: impl Into<String>) -> EngineError {
    EngineError {
        code,
        detail: detail.into(),
        http_status: None,
        usage: None,
    }
}

/// The key's prefix family — never the value.
pub fn key_shape(key: &str) -> &'static str {
    if key.starts_with("sk-ant-api03-") {
        "sk-ant-api03"
    } else if key.starts_with("sk-ant-") {
        "sk-ant-other"
    } else {
        "other"
    }
}

/// The key from `root/<env_file>`, only `key_name`, with its shape.
pub fn load_key(
    root: &Path,
    settings: &EngineSettings,
) -> Result<(SecretString, &'static str), EngineError> {
    let path = root.join(&settings.env_file);
    if !path.is_file() {
        return Err(error(
            "REPORT_ENGINE_NOT_CONFIGURED",
            format!(
                "{} 없음 — {} 한 줄을 넣어야 함",
                settings.env_file, settings.key_name
            ),
        ));
    }
    let file = EnvFile::read(&path).map_err(|e| {
        error(
            "REPORT_ENGINE_NOT_CONFIGURED",
            format!("{} 를 읽지 못함 — {e}", settings.env_file),
        )
    })?;
    let value = file
        .get(&settings.key_name)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            error(
                "REPORT_ENGINE_NOT_CONFIGURED",
                format!("{} 에 {} 가 없음", settings.env_file, settings.key_name),
            )
        })?;
    let shape = key_shape(value);
    let key = SecretString::new(value.to_owned())
        .map_err(|_| error("REPORT_ENGINE_NOT_CONFIGURED", "키가 비어 있음"))?;
    Ok((key, shape))
}

/// What one call asks for: the system text, the output schema, the effort and the output bound —
/// the company report's ([`Engine::report_ask`]) or the entry opinion's ([`Engine::opinion_ask`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Ask<'a> {
    /// The static system text (cached).
    pub system: &'a str,
    /// The structured output's schema.
    pub schema: Value,
    /// `output_config.effort`.
    pub effort: &'a str,
    /// Output tokens at most (thinking included).
    pub max_tokens: u32,
}

/// The first user turn of an entry opinion: the facts and the instruction.
pub fn opinion_turn(facts_text: &str) -> Value {
    json!({"role": "user", "content": [
        {"type": "text", "text": facts_text},
        {"type": "text", "text": OPINION_INSTRUCTION}
    ]})
}

/// One successful call.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// The output text (the JSON of the schema).
    pub text: String,
    /// Tokens and cost.
    pub usage: CallUsage,
    /// The HTTP status (200).
    pub http_status: u16,
}

/// The engine: one HTTP client, one key, one model.
pub struct Engine {
    http: reqwest::Client,
    endpoint: String,
    version: String,
    model: String,
    effort: String,
    fallback: bool,
    max_tokens: u32,
    key: SecretString,
    key_shape: &'static str,
    prices: PriceTable,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("endpoint", &self.endpoint)
            .field("model", &self.model)
            .field("effort", &self.effort)
            .field("fallback", &self.fallback)
            .field("key", &self.key_shape)
            .finish()
    }
}

/// The first user turn: the bundle (cached) and the write instruction.
pub fn first_turn(bundle_text: &str) -> Value {
    json!({"role": "user", "content": [
        {"type": "text", "text": bundle_text, "cache_control": {"type": "ephemeral"}},
        {"type": "text", "text": WRITE_INSTRUCTION}
    ]})
}

/// The messages of a rewrite: the first turn, the first answer's text, the rewrite instruction —
/// a user turn last (the models refuse an assistant prefill).
pub fn rewrite_turns(bundle_text: &str, first_answer: &str, instruction: &str) -> Vec<Value> {
    vec![
        first_turn(bundle_text),
        json!({"role": "assistant", "content": [{"type": "text", "text": first_answer}]}),
        json!({"role": "user", "content": [{"type": "text", "text": instruction}]}),
    ]
}

/// What a streamed answer said, event by event (`message_start`, `content_block_start`,
/// `content_block_delta`, `message_delta`, `message_stop`, `error`; `ping` and the rest skipped).
#[derive(Debug, Default)]
pub struct Stream {
    /// Bytes of the event not yet complete (`\r` dropped: SSE lines end in `\n` or `\r\n`).
    pending: Vec<u8>,
    /// `message_start`'s model.
    pub model: Option<String>,
    /// Each `fallback` block's `to.model`, in order.
    pub fallback_to: Vec<String>,
    /// The text blocks by index.
    texts: BTreeMap<u64, String>,
    /// `message_start`'s usage, each non-null field of a later `message_delta` usage laid over it.
    pub usage: Map<String, Value>,
    /// `message_delta`'s stop reason.
    pub stop_reason: Option<String>,
    /// The refusal category (`stop_details.category`), when stated.
    pub stop_category: Option<String>,
    /// `message_stop` came.
    pub stopped: bool,
    /// An `error` event: (type, message).
    pub error: Option<(String, String)>,
    /// Events whose data was not JSON.
    pub unreadable: usize,
}

impl Stream {
    /// Takes the next bytes; every event they complete is read.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.pending
            .extend(bytes.iter().copied().filter(|b| *b != b'\r'));
        while let Some(end) = self.pending.windows(2).position(|w| w == b"\n\n") {
            let block: Vec<u8> = self.pending.drain(..end + 2).collect();
            self.event(&String::from_utf8_lossy(&block[..end]));
        }
    }

    /// Reads an event the stream left without its blank line.
    pub fn finish(&mut self) {
        if !self.pending.is_empty() {
            let block = std::mem::take(&mut self.pending);
            self.event(&String::from_utf8_lossy(&block));
        }
    }

    /// The text blocks joined in order (across a fallback switch the partial and its continuation).
    pub fn text(&self) -> String {
        self.texts.values().map(String::as_str).collect()
    }

    fn event(&mut self, block: &str) {
        let data: Vec<&str> = block
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .map(|data| data.strip_prefix(' ').unwrap_or(data))
            .collect();
        if data.is_empty() {
            return;
        }
        let Ok(event) = serde_json::from_str::<Value>(&data.join("\n")) else {
            self.unreadable += 1;
            return;
        };
        let text_at = |pointer: &str| event.pointer(pointer).and_then(Value::as_str);
        let index = event.get("index").and_then(Value::as_u64).unwrap_or(0);
        match text_at("/type").unwrap_or("") {
            "message_start" => {
                self.model = text_at("/message/model").map(str::to_owned);
                if let Some(Value::Object(usage)) = event.pointer("/message/usage") {
                    self.lay_usage(usage);
                }
            }
            "content_block_start" => match text_at("/content_block/type") {
                Some("text") => {
                    let text = text_at("/content_block/text").unwrap_or("").to_owned();
                    self.texts.insert(index, text);
                }
                Some("fallback") => {
                    if let Some(to) = text_at("/content_block/to/model") {
                        self.fallback_to.push(to.to_owned());
                    }
                }
                _ => {}
            },
            "content_block_delta" => {
                if text_at("/delta/type") == Some("text_delta")
                    && let (Some(text), Some(held)) =
                        (text_at("/delta/text"), self.texts.get_mut(&index))
                {
                    held.push_str(text);
                }
            }
            "message_delta" => {
                if let Some(stop) = text_at("/delta/stop_reason") {
                    self.stop_reason = Some(stop.to_owned());
                }
                if let Some(category) = text_at("/delta/stop_details/category")
                    .or_else(|| text_at("/stop_details/category"))
                {
                    self.stop_category = Some(category.to_owned());
                }
                if let Some(Value::Object(usage)) = event.get("usage") {
                    self.lay_usage(usage);
                }
            }
            "message_stop" => self.stopped = true,
            "error" => {
                self.error = Some((
                    text_at("/error/type").unwrap_or("unknown").to_owned(),
                    text_at("/error/message")
                        .unwrap_or("")
                        .chars()
                        .take(200)
                        .collect(),
                ));
            }
            _ => {}
        }
    }

    fn lay_usage(&mut self, usage: &Map<String, Value>) {
        for (field, value) in usage {
            if !value.is_null() {
                self.usage.insert(field.clone(), value.clone());
            }
        }
    }
}

fn count(usage: &Value, field: &str) -> u64 {
    usage.get(field).and_then(Value::as_u64).unwrap_or(0)
}

/// `[input, cache write, cache read, output]` of a usage object.
fn tokens(usage: &Value) -> [u64; 4] {
    [
        count(usage, "input_tokens"),
        count(usage, "cache_creation_input_tokens"),
        count(usage, "cache_read_input_tokens"),
        count(usage, "output_tokens"),
    ]
}

/// The table's dearest price of each kind — the upper bound a model the table lacks is charged at.
fn dearest(prices: &PriceTable) -> ModelPrices {
    prices.usd_per_mtok.values().fold(
        ModelPrices {
            input: 0.0,
            cache_write_5m: 0.0,
            cache_read: 0.0,
            output: 0.0,
        },
        |top, row| ModelPrices {
            input: top.input.max(row.input),
            cache_write_5m: top.cache_write_5m.max(row.cache_write_5m),
            cache_read: top.cache_read.max(row.cache_read),
            output: top.output.max(row.output),
        },
    )
}

/// The usage and cost of a streamed call to `requested` (module doc, "Refusal fallback").
pub fn price_call(
    prices: &PriceTable,
    requested: &str,
    purpose: &str,
    stream: &Stream,
) -> CallUsage {
    let served = stream
        .fallback_to
        .last()
        .or(stream.model.as_ref())
        .cloned()
        .unwrap_or_else(|| requested.to_owned());
    let usage = Value::Object(stream.usage.clone());
    let attempts: Vec<(String, [u64; 4])> = match usage.get("iterations").and_then(Value::as_array)
    {
        Some(list) if !list.is_empty() => list
            .iter()
            .map(|entry| {
                let model = entry
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        if entry.get("type").and_then(Value::as_str) == Some("fallback_message") {
                            served.clone()
                        } else {
                            requested.to_owned()
                        }
                    });
                (model, tokens(entry))
            })
            .collect(),
        _ => vec![(served.clone(), tokens(&usage))],
    };
    let top = dearest(prices);
    let mut unpriced: BTreeSet<&str> = BTreeSet::new();
    let mut total = [0u64; 4];
    let mut cost = 0.0;
    for (model, [input, write, read, output]) in &attempts {
        let row = prices.usd_per_mtok.get(model).copied().unwrap_or_else(|| {
            unpriced.insert(model.as_str());
            top
        });
        cost += cost_usd(&row, *input, *write, *read, *output);
        for (sum, n) in total.iter_mut().zip([input, write, read, output]) {
            *sum += *n;
        }
    }
    CallUsage {
        purpose: purpose.to_owned(),
        model: served.clone(),
        input_tokens: total[0],
        output_tokens: total[3],
        cache_creation_input_tokens: total[1],
        cache_read_input_tokens: total[2],
        cost_usd: cost,
        fallback_from: (served != requested).then(|| requested.to_owned()),
        cost_note: (!unpriced.is_empty()).then(|| {
            format!(
                "UNPRICED_MODEL {} — 단가표에 없는 모델, 표의 최고가로 상한 기록 ({})",
                unpriced.into_iter().collect::<Vec<_>>().join(", "),
                prices.revision
            )
        }),
    }
}

impl Engine {
    /// An engine over `endpoint` with `key`.
    pub fn new(
        settings: &EngineSettings,
        endpoint: &str,
        key: SecretString,
        key_shape: &'static str,
        prices: PriceTable,
    ) -> Result<Engine, EngineError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(settings.request_timeout_s))
            .read_timeout(Duration::from_secs(settings.idle_timeout_s))
            .connect_timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| error("REPORT_API_UNREACHABLE", "HTTP 클라이언트를 만들지 못함"))?;
        Ok(Engine {
            http,
            endpoint: endpoint.to_owned(),
            version: settings.anthropic_version.clone(),
            model: settings.model.clone(),
            effort: settings.effort.clone(),
            fallback: settings.server_side_fallback,
            max_tokens: settings.max_tokens,
            key,
            key_shape,
            prices,
        })
    }

    /// The model asked for.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// The `output_config.effort`.
    pub fn effort(&self) -> &str {
        &self.effort
    }

    /// The company report's output bound.
    pub fn max_tokens(&self) -> u32 {
        self.max_tokens
    }

    /// The company report's ask (the configured effort and output bound).
    pub fn report_ask(&self) -> Ask<'_> {
        Ask {
            system: SYSTEM,
            schema: output_schema(),
            effort: &self.effort,
            max_tokens: self.max_tokens,
        }
    }

    /// The entry opinion's ask (`config.opinion`'s effort and output bound).
    pub fn opinion_ask<'a>(&self, settings: &'a OpinionSettings) -> Ask<'a> {
        Ask {
            system: OPINION_SYSTEM,
            schema: opinion_schema(),
            effort: &settings.effort,
            max_tokens: settings.max_tokens,
        }
    }

    /// The company report's request body of `messages`.
    pub fn body(&self, messages: &[Value]) -> Value {
        self.body_for(&self.report_ask(), messages)
    }

    /// The request body of `messages` for `ask`.
    pub fn body_for(&self, ask: &Ask<'_>, messages: &[Value]) -> Value {
        let mut body = json!({
            "model": self.model,
            "max_tokens": ask.max_tokens,
            "stream": true,
            "system": [{"type": "text", "text": ask.system, "cache_control": {"type": "ephemeral"}}],
            "messages": messages,
            "output_config": {
                "effort": ask.effort,
                "format": {"type": "json_schema", "schema": ask.schema}
            }
        });
        if self.fallback {
            body["fallbacks"] = json!("default");
        }
        body
    }

    /// One company report call (`purpose` = `WRITE` | `REWRITE`).
    pub async fn call(&self, purpose: &str, messages: &[Value]) -> Result<Answer, EngineError> {
        self.call_for(purpose, &self.report_ask(), messages).await
    }

    /// One call of `ask` (`purpose` = the ledger's `WRITE` | `REWRITE`).
    pub async fn call_for(
        &self,
        purpose: &str,
        ask: &Ask<'_>,
        messages: &[Value],
    ) -> Result<Answer, EngineError> {
        let mut request = self
            .http
            .post(&self.endpoint)
            .header("x-api-key", self.key.expose())
            .header("anthropic-version", &self.version)
            .header("content-type", "application/json")
            .header("accept", "text/event-stream");
        if self.fallback {
            request = request.header("anthropic-beta", FALLBACK_BETA);
        }
        let sent = request.json(&self.body_for(ask, messages)).send().await;
        let mut response = sent.map_err(|e| {
            error(
                "REPORT_API_UNREACHABLE",
                if e.is_timeout() {
                    "응답 시간 초과"
                } else if e.is_connect() {
                    "연결 실패"
                } else {
                    "전송 실패"
                },
            )
        })?;
        let status = response.status().as_u16();
        let request_id = response
            .headers()
            .get("request-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        if status != 200 {
            let text = response
                .text()
                .await
                .map_err(|_| error("REPORT_API_UNREACHABLE", "응답 본문을 받지 못함"))?;
            let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            return Err(self.refusal(status, &body, request_id.as_deref()));
        }
        let mut stream = Stream::default();
        let broken = loop {
            match response.chunk().await {
                Ok(Some(bytes)) => stream.feed(&bytes),
                Ok(None) => break None,
                Err(e) => {
                    break Some(if e.is_timeout() {
                        "응답 스트림 시간 초과"
                    } else {
                        "응답 스트림이 끊김"
                    });
                }
            }
            if stream.stopped || stream.error.is_some() {
                break None;
            }
        };
        stream.finish();
        let usage = self.usage_of(purpose, &stream);
        let fail = |code: &'static str, detail: String| EngineError {
            code,
            detail: match &request_id {
                Some(id) => format!("{detail} [request-id {id}]"),
                None => detail,
            },
            http_status: Some(status),
            usage: Some(Box::new(usage.clone())),
        };
        if let Some((kind, message)) = &stream.error {
            let code = match kind.as_str() {
                "overloaded_error" => "REPORT_OVERLOADED",
                "rate_limit_error" => "REPORT_RATE_LIMITED",
                _ => "REPORT_API_ERROR",
            };
            return Err(fail(code, format!("스트림 중 오류 {kind} — {message}")));
        }
        if let Some(why) = broken {
            return Err(fail("REPORT_API_UNREACHABLE", why.to_owned()));
        }
        if !stream.stopped {
            return Err(fail(
                "REPORT_API_UNREACHABLE",
                "응답 스트림이 message_stop 전에 끝남".to_owned(),
            ));
        }
        match stream.stop_reason.as_deref() {
            Some("max_tokens") => {
                return Err(fail(
                    "REPORT_OUTPUT_TRUNCATED",
                    format!(
                        "출력이 max_tokens {} 에서 잘림 (thinking 포함)",
                        ask.max_tokens
                    ),
                ));
            }
            Some("refusal") => {
                let category = match stream.stop_category.as_deref() {
                    Some(category) => format!("분류 {category}"),
                    None => {
                        "거절 분류 없음 — 응답 stop_details 에 category 가 비어 있음".to_owned()
                    }
                };
                let detail = match stream.fallback_to.last() {
                    Some(to) => format!("대체 모델 {to} 도 응답을 거절함 ({category})"),
                    None => format!("모델이 응답을 거절함 ({category})"),
                };
                return Err(fail("REPORT_OUTPUT_REFUSED", detail));
            }
            _ => {}
        }
        let output = stream.text();
        if output.trim().is_empty() {
            let unreadable = stream.unreadable;
            return Err(fail(
                "REPORT_OUTPUT_INVALID",
                format!("출력 문장이 없음 (읽지 못한 이벤트 {unreadable}개)"),
            ));
        }
        Ok(Answer {
            text: output,
            usage,
            http_status: status,
        })
    }

    fn usage_of(&self, purpose: &str, stream: &Stream) -> CallUsage {
        price_call(&self.prices, &self.model, purpose, stream)
    }

    fn refusal(&self, status: u16, body: &Value, request_id: Option<&str>) -> EngineError {
        let kind = body
            .pointer("/error/type")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let message: String = body
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .take(200)
            .collect();
        let spend = body
            .pointer("/error/details/error_code")
            .and_then(Value::as_str)
            == Some("enforced_spend_limit_reached");
        let code = match status {
            401 => "REPORT_ENGINE_AUTH_FAILED",
            402 => "REPORT_BILLING",
            403 => "REPORT_ENGINE_FORBIDDEN",
            429 if spend => "REPORT_SPEND_LIMIT",
            429 => "REPORT_RATE_LIMITED",
            529 => "REPORT_OVERLOADED",
            400..=499 => "REPORT_API_REJECTED",
            _ => "REPORT_API_ERROR",
        };
        let mut detail = format!("HTTP {status} {kind}");
        if code == "REPORT_ENGINE_AUTH_FAILED" {
            detail.push_str(&format!(" (키 형식 {})", self.key_shape));
        }
        if !message.is_empty() {
            detail.push_str(&format!(" — {message}"));
        }
        if let Some(id) = request_id {
            detail.push_str(&format!(" [request-id {id}]"));
        }
        EngineError {
            code,
            detail,
            http_status: Some(status),
            usage: None,
        }
    }
}

/// A rough upper estimate of a company report prompt's input tokens: its bytes over three (Korean
/// text runs about one token per one to two characters of three bytes each; JSON about four
/// bytes a token).
pub fn estimate_input_tokens(texts: &[&str]) -> u64 {
    estimate_tokens_with(SYSTEM, texts)
}

/// [`estimate_input_tokens`] under another system text.
pub fn estimate_tokens_with(system: &str, texts: &[&str]) -> u64 {
    let bytes: usize = texts.iter().map(|t| t.len()).sum::<usize>() + system.len();
    u64::try_from(bytes / 3 + 1).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_shape_names_the_family_not_the_value() {
        assert_eq!(key_shape("sk-ant-api03-abc"), "sk-ant-api03");
        assert_eq!(key_shape("sk-ant-usr-abc"), "sk-ant-other");
        assert_eq!(key_shape("xyz"), "other");
    }

    fn sse(events: &[Value]) -> String {
        events
            .iter()
            .map(|e| {
                format!(
                    "event: {}\r\ndata: {e}\r\n\r\n",
                    e["type"].as_str().unwrap()
                )
            })
            .collect()
    }

    fn table() -> PriceTable {
        let row = |input, write, read, output| ModelPrices {
            input,
            cache_write_5m: write,
            cache_read: read,
            output,
        };
        PriceTable {
            revision: "test".to_owned(),
            usd_per_mtok: BTreeMap::from([
                ("claude-sonnet-5-5".to_owned(), row(2.0, 2.5, 0.1, 10.0)),
                ("claude-sonnet-5".to_owned(), row(2.0, 2.5, 0.2, 10.0)),
                ("claude-opus-5-5".to_owned(), row(4.0, 5.0, 0.2, 20.0)),
            ]),
        }
    }

    #[test]
    fn a_stream_cut_anywhere_reads_its_text_usage_and_stop() {
        let text = "{\"sentences\": [\"매출은 1조 2,346억원이다.\"]}";
        // Split inside the text, after the first Hangul character.
        let mid = text.char_indices().nth(17).map(|(at, _)| at).unwrap();
        let wire = sse(&[
            json!({"type": "message_start", "message": {"model": "claude-sonnet-5-5",
                "usage": {"input_tokens": 1000, "cache_creation_input_tokens": 3000,
                          "cache_read_input_tokens": 0, "output_tokens": 1}}}),
            json!({"type": "content_block_start", "index": 0,
                   "content_block": {"type": "thinking", "thinking": ""}}),
            json!({"type": "content_block_delta", "index": 0,
                   "delta": {"type": "thinking_delta", "thinking": "숨김"}}),
            json!({"type": "content_block_start", "index": 1,
                   "content_block": {"type": "text", "text": ""}}),
            json!({"type": "content_block_delta", "index": 1,
                   "delta": {"type": "text_delta", "text": &text[..mid]}}),
            json!({"type": "ping"}),
            json!({"type": "content_block_delta", "index": 1,
                   "delta": {"type": "text_delta", "text": &text[mid..]}}),
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"},
                   "usage": {"output_tokens": 500, "input_tokens": null}}),
            json!({"type": "message_stop"}),
        ]);
        // Every cut, through the CRLF pairs and inside the three-byte Hangul characters.
        for cut in 1..wire.len() {
            let mut stream = Stream::default();
            stream.feed(&wire.as_bytes()[..cut]);
            stream.feed(&wire.as_bytes()[cut..]);
            stream.finish();
            assert_eq!(stream.text(), text, "cut at {cut}");
            assert!(stream.stopped);
            assert_eq!(stream.stop_reason.as_deref(), Some("end_turn"));
            assert_eq!(stream.unreadable, 0);
        }
        let mut stream = Stream::default();
        stream.feed(wire.as_bytes());
        let usage = price_call(&table(), "claude-sonnet-5-5", "WRITE", &stream);
        // A null input_tokens in message_delta does not erase message_start's 1,000.
        assert_eq!(
            (
                usage.input_tokens,
                usage.cache_creation_input_tokens,
                usage.output_tokens
            ),
            (1000, 3000, 500)
        );
        // 1,000 × $2 + 3,000 × $2.50 + 500 × $10 per MTok.
        assert!((usage.cost_usd - 0.0145).abs() < 1e-12);
        assert_eq!(usage.model, "claude-sonnet-5-5");
        assert_eq!(usage.fallback_from, None);
        assert_eq!(usage.cost_note, None);
    }

    #[test]
    fn each_attempt_is_priced_at_its_model_and_a_model_the_table_lacks_at_its_dearest_row() {
        let mut stream = Stream::default();
        stream.feed(
            sse(&[
                json!({"type": "message_start", "message": {"model": "claude-sonnet-5-5",
                    "usage": {"input_tokens": 1000, "output_tokens": 1}}}),
                json!({"type": "content_block_start", "index": 0,
                       "content_block": {"type": "text", "text": "{\"sen"}}),
                json!({"type": "content_block_start", "index": 1, "content_block":
                       {"type": "fallback", "from": {"model": "claude-sonnet-5-5"},
                        "to": {"model": "claude-sonnet-5"}}}),
                json!({"type": "content_block_start", "index": 2,
                       "content_block": {"type": "text", "text": ""}}),
                json!({"type": "content_block_delta", "index": 2,
                       "delta": {"type": "text_delta", "text": "tences\": []}"}}),
                json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"},
                       "usage": {"output_tokens": 300, "iterations": [
                           {"type": "message", "input_tokens": 1000, "output_tokens": 100},
                           {"type": "fallback_message", "input_tokens": 1000,
                            "cache_read_input_tokens": 2000, "output_tokens": 300}]}}),
                json!({"type": "message_stop"}),
            ])
            .as_bytes(),
        );
        assert_eq!(stream.text(), "{\"sentences\": []}");
        let usage = price_call(&table(), "claude-sonnet-5-5", "WRITE", &stream);
        assert_eq!(usage.model, "claude-sonnet-5");
        assert_eq!(usage.fallback_from.as_deref(), Some("claude-sonnet-5-5"));
        assert_eq!((usage.input_tokens, usage.output_tokens), (2000, 400));
        // Sonnet 5.5: 1,000 × $2 + 100 × $10; Sonnet 5: 1,000 × $2 + 2,000 × $0.20 + 300 × $10.
        let want = (2000.0 + 1000.0 + 2000.0 + 400.0 + 3000.0) / 1e6;
        assert!((usage.cost_usd - want).abs() < 1e-12, "{}", usage.cost_usd);
        assert_eq!(usage.cost_note, None);

        let mut lacking = table();
        lacking.usd_per_mtok.remove("claude-sonnet-5");
        let usage = price_call(&lacking, "claude-sonnet-5-5", "WRITE", &stream);
        // The lacking model at the dearest row (Opus 5.5: $4 in, $0.20 read, $20 out) — never 0.
        let want = (2000.0 + 1000.0 + 4000.0 + 400.0 + 6000.0) / 1e6;
        assert!((usage.cost_usd - want).abs() < 1e-12, "{}", usage.cost_usd);
        assert!(
            usage
                .cost_note
                .as_deref()
                .is_some_and(|note| note.starts_with("UNPRICED_MODEL claude-sonnet-5 ")),
            "{:?}",
            usage.cost_note
        );
    }

    #[test]
    fn an_error_event_and_a_refusal_are_read() {
        let mut stream = Stream::default();
        stream.feed(
            sse(&[
                json!({"type": "message_start", "message": {"model": "claude-sonnet-5-5",
                    "usage": {"input_tokens": 10, "output_tokens": 1}}}),
                json!({"type": "error",
                       "error": {"type": "overloaded_error", "message": "Overloaded"}}),
            ])
            .as_bytes(),
        );
        assert_eq!(
            stream.error,
            Some(("overloaded_error".to_owned(), "Overloaded".to_owned()))
        );
        let mut stream = Stream::default();
        stream.feed(
            sse(&[
                json!({"type": "message_start", "message": {"model": "claude-sonnet-5-5",
                    "usage": {"input_tokens": 10, "output_tokens": 0}}}),
                json!({"type": "message_delta", "delta": {"stop_reason": "refusal",
                       "stop_details": {"type": "refusal", "category": "bio"}},
                       "usage": {"output_tokens": 0}}),
                json!({"type": "message_stop"}),
            ])
            .as_bytes(),
        );
        assert_eq!(stream.stop_reason.as_deref(), Some("refusal"));
        assert_eq!(stream.stop_category.as_deref(), Some("bio"));
        assert_eq!(stream.text(), "");
    }
}
