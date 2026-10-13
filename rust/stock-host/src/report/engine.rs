//! The report engine (`plan/impl/COMPANY-REPORT.md` §3-3): the Claude Messages API over reqwest
//! (async, rustls), structured output (`output_config.format` json_schema — Opus and Sonnet 5.5
//! refuse a forced `tool_choice`), the static system block and the bundle block cached.
//!
//! # The key
//!
//! [`load_key`] opens the configured file (`env/llm.env`) through the explicit-path env parser and
//! keeps **only** `ANTHROPIC_API_KEY`; every other name in the file is dropped unread. The value
//! goes into the `x-api-key` header and nowhere else — no log line, error, document or ledger row
//! carries it. What may be said about it is its shape ([`key_shape`]: the prefix family, not the
//! value), so a refused key (401) can be told apart from a console key of another family.
//!
//! # Causes
//!
//! Every way a call can fail is a code ([`EngineError`]): `REPORT_ENGINE_NOT_CONFIGURED`,
//! `REPORT_ENGINE_AUTH_FAILED` (401), `REPORT_ENGINE_FORBIDDEN` (403), `REPORT_BILLING` (402),
//! `REPORT_SPEND_LIMIT` (429 `enforced_spend_limit_reached`), `REPORT_RATE_LIMITED` (429),
//! `REPORT_OVERLOADED` (529), `REPORT_API_REJECTED` (another 4xx), `REPORT_API_ERROR` (5xx),
//! `REPORT_API_UNREACHABLE` (connection or timeout), `REPORT_OUTPUT_TRUNCATED`
//! (`stop_reason = max_tokens`), `REPORT_OUTPUT_REFUSED` (`stop_reason = refusal`),
//! `REPORT_OUTPUT_INVALID` (no text, or not the schema).

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use stock_analysis::report::contract::CallUsage;
use stock_stream::config::{EnvFile, SecretString};

use super::config::{EngineSettings, ModelPrices, cost_usd};
use super::prompt::{SYSTEM, WRITE_INSTRUCTION, output_schema};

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
    max_tokens: u32,
    key: SecretString,
    key_shape: &'static str,
    prices: ModelPrices,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("endpoint", &self.endpoint)
            .field("model", &self.model)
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

/// The messages of a rewrite: the first turn, the first answer, the rewrite instruction.
pub fn rewrite_turns(bundle_text: &str, first_answer: &str, instruction: &str) -> Vec<Value> {
    vec![
        first_turn(bundle_text),
        json!({"role": "assistant", "content": [{"type": "text", "text": first_answer}]}),
        json!({"role": "user", "content": [{"type": "text", "text": instruction}]}),
    ]
}

fn count(usage: &Value, field: &str) -> u64 {
    usage.get(field).and_then(Value::as_u64).unwrap_or(0)
}

impl Engine {
    /// An engine over `endpoint` with `key`.
    pub fn new(
        settings: &EngineSettings,
        endpoint: &str,
        key: SecretString,
        key_shape: &'static str,
        prices: ModelPrices,
    ) -> Result<Engine, EngineError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(settings.request_timeout_s))
            .connect_timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| error("REPORT_API_UNREACHABLE", "HTTP 클라이언트를 만들지 못함"))?;
        Ok(Engine {
            http,
            endpoint: endpoint.to_owned(),
            version: settings.anthropic_version.clone(),
            model: settings.model.clone(),
            max_tokens: settings.max_tokens,
            key,
            key_shape,
            prices,
        })
    }

    /// The model.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// The request body of `messages`.
    pub fn body(&self, messages: &[Value]) -> Value {
        json!({
            "model": self.model,
            "max_tokens": self.max_tokens,
            "system": [{"type": "text", "text": SYSTEM, "cache_control": {"type": "ephemeral"}}],
            "messages": messages,
            "output_config": {"format": {"type": "json_schema", "schema": output_schema()}}
        })
    }

    fn usage_of(&self, purpose: &str, body: &Value) -> CallUsage {
        let usage = body.get("usage").cloned().unwrap_or(Value::Null);
        let (input, write, read, output) = (
            count(&usage, "input_tokens"),
            count(&usage, "cache_creation_input_tokens"),
            count(&usage, "cache_read_input_tokens"),
            count(&usage, "output_tokens"),
        );
        CallUsage {
            purpose: purpose.to_owned(),
            model: self.model.clone(),
            input_tokens: input,
            output_tokens: output,
            cache_creation_input_tokens: write,
            cache_read_input_tokens: read,
            cost_usd: cost_usd(&self.prices, input, write, read, output),
        }
    }

    /// One call (`purpose` = `WRITE` | `REWRITE`).
    pub async fn call(&self, purpose: &str, messages: &[Value]) -> Result<Answer, EngineError> {
        let sent = self
            .http
            .post(&self.endpoint)
            .header("x-api-key", self.key.expose())
            .header("anthropic-version", &self.version)
            .header("content-type", "application/json")
            .json(&self.body(messages))
            .send()
            .await;
        let response = sent.map_err(|e| {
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
        let text = response
            .text()
            .await
            .map_err(|_| error("REPORT_API_UNREACHABLE", "응답 본문을 받지 못함"))?;
        let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status != 200 {
            return Err(self.refusal(status, &body, request_id.as_deref()));
        }
        let usage = self.usage_of(purpose, &body);
        let stop = body
            .get("stop_reason")
            .and_then(Value::as_str)
            .unwrap_or("");
        let fail = |code: &'static str, detail: String| EngineError {
            code,
            detail,
            http_status: Some(status),
            usage: Some(Box::new(usage.clone())),
        };
        if stop == "max_tokens" {
            return Err(fail(
                "REPORT_OUTPUT_TRUNCATED",
                format!("출력이 max_tokens {} 에서 잘림", self.max_tokens),
            ));
        }
        if stop == "refusal" {
            return Err(fail(
                "REPORT_OUTPUT_REFUSED",
                "모델이 응답을 거절함".to_owned(),
            ));
        }
        let output: String = body
            .get("content")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|b| b.get("text").and_then(Value::as_str))
                    .collect()
            })
            .unwrap_or_default();
        if output.trim().is_empty() {
            return Err(fail("REPORT_OUTPUT_INVALID", "출력 문장이 없음".to_owned()));
        }
        Ok(Answer {
            text: output,
            usage,
            http_status: status,
        })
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

/// A rough upper estimate of a prompt's input tokens: its bytes over three (Korean text runs about
/// one token per one to two characters of three bytes each; JSON about four bytes a token).
pub fn estimate_input_tokens(texts: &[&str]) -> u64 {
    let bytes: usize = texts.iter().map(|t| t.len()).sum::<usize>() + SYSTEM.len();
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
}
