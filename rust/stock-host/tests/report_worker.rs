//! The report worker's engine steps against a local fake Messages API that streams (SSE) the way
//! the real one does (`plan/impl/COMPANY-REPORT.md` §7): write → check → one rewrite of the failing
//! sentences, the budget refusing before any call, a refused key, a truncated answer, an answer a
//! server-side fallback served, an error event mid-stream, a refusal — every call a ledger row.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use stock_analysis::report::contract::{Bundle, CheckCode, DraftSentence, Report};
use stock_host::report::config::ReportConfig;
use stock_host::report::engine::Engine;
use stock_host::report::queue::{self, Enqueued, State};
use stock_host::report::worker::{assemble, write_report};
use stock_stream::config::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn bundle() -> Bundle {
    serde_json::from_value(json!({
        "schema": "company_report_bundle.v1", "builder_revision": "test",
        "market": "KR", "symbol": "000001", "name": "가상기업",
        "as_of": "2026-10-14T00:00:00.000000Z", "bundle_id": "b-test",
        "inputs": [{"id": "financials_annual", "status": "OK"}],
        "evidence": [
            {"id": "FIN-2025A-REVENUE", "input": "financials_annual", "label": "2025A 매출",
             "value": 1234567000000.0, "unit": "KRW", "decimals": 0, "display": "1조 2,346억원",
             "grade": "A", "source": "DART", "available_at": "2026-03-15T00:00:00.000000Z"},
            {"id": "VAL-PER", "input": "valuation", "label": "PER", "value": 8.46,
             "unit": "multiple", "decimals": 2, "display": "8.46배", "grade": "A",
             "source": "코드 계산", "available_at": "2026-10-14T00:00:00.000000Z"}
        ],
        "tables": [], "context": []
    }))
    .unwrap()
}

fn sentence(
    section: &str,
    index: u32,
    role: &str,
    horizon: Value,
    text: &str,
    ids: &[&str],
) -> Value {
    // A view's stance is the words it opens with.
    let stance = match text.split(" — ").next() {
        Some("매수 관점") if role == "VIEW" => json!("POSITIVE"),
        Some("관망") if role == "VIEW" => json!("NEUTRAL"),
        Some("비중 축소 관점") if role == "VIEW" => json!("NEGATIVE"),
        _ => Value::Null,
    };
    json!({"section": section, "index": index, "role": role, "horizon": horizon,
           "stance": stance, "kind": if role == "VIEW" { "OPINION" } else { "FACT" },
           "text": text, "evidence_ids": ids, "needs": null})
}

fn full_draft(bad_revenue: bool) -> Value {
    let revenue = if bad_revenue {
        "매출은 9조원이다."
    } else {
        "매출은 1조 2,346억원이다."
    };
    let mut sentences = vec![
        sentence(
            "cover",
            0,
            "VIEW",
            json!("SHORT"),
            "관망 — PER 8.46배.",
            &["VAL-PER"],
        ),
        sentence(
            "cover",
            1,
            "VIEW",
            json!("MID"),
            "매수 관점 — PER 8.5배.",
            &["VAL-PER"],
        ),
        sentence(
            "cover",
            2,
            "VIEW",
            json!("LONG"),
            "매수 관점 — 매출 1조 2,346억원.",
            &["FIN-2025A-REVENUE"],
        ),
    ];
    for i in 3..6 {
        sentences.push(sentence(
            "cover",
            i,
            "POINT",
            Value::Null,
            "PER 8.5배.",
            &["VAL-PER"],
        ));
    }
    sentences.push(sentence(
        "earnings",
        0,
        "BODY",
        Value::Null,
        revenue,
        &["FIN-2025A-REVENUE"],
    ));
    json!({"sentences": sentences})
}

/// One reply of the fake API.
struct Reply {
    status: u16,
    content_type: &'static str,
    body: String,
}

/// A 200 event stream of `events`.
fn sse(events: &[Value]) -> Reply {
    Reply {
        status: 200,
        content_type: "text/event-stream",
        body: events
            .iter()
            .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
            .collect(),
    }
}

/// An error answer before any stream.
fn refused(status: u16, body: Value) -> Reply {
    Reply {
        status,
        content_type: "application/json",
        body: body.to_string(),
    }
}

/// The stream of one answer: a thinking block (skipped), the draft's text in two deltas around a
/// ping, the stop reason and the usage (1,000 input, 3,000 cache write, 500 output).
fn answer(draft: &Value, stop: &str) -> Reply {
    let text = draft.to_string();
    let mid = text
        .char_indices()
        .nth(text.chars().count() / 2)
        .map_or(0, |(at, _)| at);
    sse(&[
        json!({"type": "message_start", "message": {"id": "msg", "type": "message",
            "role": "assistant", "model": "claude-sonnet-5-5", "content": [], "stop_reason": null,
            "usage": {"input_tokens": 1000, "output_tokens": 1,
                      "cache_creation_input_tokens": 3000, "cache_read_input_tokens": 0}}}),
        json!({"type": "content_block_start", "index": 0,
               "content_block": {"type": "thinking", "thinking": "", "signature": ""}}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "content_block_start", "index": 1,
               "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 1,
               "delta": {"type": "text_delta", "text": &text[..mid]}}),
        json!({"type": "ping"}),
        json!({"type": "content_block_delta", "index": 1,
               "delta": {"type": "text_delta", "text": &text[mid..]}}),
        json!({"type": "content_block_stop", "index": 1}),
        json!({"type": "message_delta", "delta": {"stop_reason": stop, "stop_sequence": null},
               "usage": {"output_tokens": 500}}),
        json!({"type": "message_stop"}),
    ])
}

/// A fake Messages API: answers its queued replies in order, records each request. A body goes out
/// in two writes cut inside its first multi-byte character, the way a stream may split one.
async fn serve(answers: Vec<Reply>) -> (String, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        for reply in answers {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 65536];
            loop {
                let n = socket.read(&mut chunk).await.unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).to_string();
                if let Some(head_end) = text.find("\r\n\r\n") {
                    let length: usize = text[..head_end]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap())
                        })
                        .unwrap_or(0);
                    if buf.len() >= head_end + 4 + length {
                        let request: Value =
                            serde_json::from_slice(&buf[head_end + 4..head_end + 4 + length])
                                .unwrap();
                        let headers = text[..head_end].to_ascii_lowercase();
                        assert!(headers.contains("x-api-key: test-key"));
                        assert!(headers.contains("anthropic-version: 2023-06-01"));
                        assert!(
                            headers.contains("anthropic-beta: server-side-fallback-2026-07-01"),
                            "the scalar fallback form's header"
                        );
                        log.lock().unwrap().push(request);
                        break;
                    }
                }
            }
            let head = format!(
                "HTTP/1.1 {} X\r\ncontent-type: {}\r\nconnection: close\r\n\r\n",
                reply.status, reply.content_type
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            let body = reply.body.as_bytes();
            let cut = body
                .iter()
                .position(|b| *b >= 0x80)
                .map_or(body.len() / 2, |at| at + 1);
            socket.write_all(&body[..cut]).await.unwrap();
            socket.flush().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            socket.write_all(&body[cut..]).await.unwrap();
            let _ = socket.shutdown().await;
        }
    });
    (format!("http://{addr}/v1/messages"), seen)
}

struct Fixture {
    config: ReportConfig,
    conn: rusqlite::Connection,
    request: queue::Request,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fixture(tag: &str, cap: f64) -> Fixture {
    let mut config = ReportConfig::load(&repo()).unwrap();
    config.budget.request_cap_usd = cap;
    config.budget.monthly_cap_usd = cap;
    let dir = std::env::temp_dir().join(format!(
        "report-worker-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut conn = queue::open_path(&dir.join("q.sqlite"), true)
        .unwrap()
        .unwrap();
    let now = stock_host::report::worker::now_us();
    let Enqueued::Created(id) =
        queue::enqueue(&mut conn, queue::Kind::CompanyReport, "KR", "000001", now).unwrap()
    else {
        panic!("queued");
    };
    let request = queue::next(&conn).unwrap().unwrap();
    assert_eq!(request.request_id, id);
    Fixture {
        config,
        conn,
        request,
        dir,
    }
}

fn make_engine(f: &Fixture, endpoint: &str) -> Engine {
    Engine::new(
        &f.config.engine,
        endpoint,
        SecretString::new("test-key").unwrap(),
        "other",
        f.config.prices.clone(),
    )
    .unwrap()
}

fn calls(f: &Fixture) -> i64 {
    f.conn
        .query_row("SELECT COUNT(*) FROM usage", [], |r| r.get(0))
        .unwrap()
}

#[tokio::test]
async fn a_failing_sentence_is_rewritten_once_and_the_cache_prefix_is_kept() {
    let f = fixture("rewrite", 10.0);
    let rewrite = json!({"sentences": [
        sentence("earnings", 0, "BODY", Value::Null, "매출은 1조 2,346억원이다.", &["FIN-2025A-REVENUE"])
    ]});
    let (endpoint, seen) = serve(vec![
        answer(&full_draft(true), "end_turn"),
        answer(&rewrite, "end_turn"),
    ])
    .await;
    let engine = make_engine(&f, &endpoint);
    let advance = |state: State| queue::advance(&f.conn, &f.request.request_id, state, 1);
    let report = write_report(&f.config, &f.conn, &engine, &bundle(), &f.request, &advance)
        .await
        .unwrap();
    let earnings = report.sections.iter().find(|s| s.id == "earnings").unwrap();
    assert_eq!(earnings.sentences[0].check.code, CheckCode::Pass);
    assert!(earnings.sentences[0].rewritten);
    assert_eq!(report.check.status, "PASS");
    assert_eq!(report.check.rewritten, 1);
    assert_eq!(report.usage.calls.len(), 2);
    assert_eq!(calls(&f), 2);
    // 1,000 input + 3,000 cache write + 500 output on Sonnet 5.5: $0.002 + $0.0075 + $0.005.
    assert!((report.usage.calls[0].cost_usd - 0.0145).abs() < 1e-9);
    assert_eq!(report.usage.calls[0].model, "claude-sonnet-5-5");
    assert_eq!(report.usage.calls[0].fallback_from, None);
    let requests = seen.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    // The same system block and the same first (cached) user turn on both calls.
    assert_eq!(requests[0]["system"], requests[1]["system"]);
    assert_eq!(requests[0]["messages"][0], requests[1]["messages"][0]);
    assert_eq!(requests[0]["output_config"], requests[1]["output_config"]);
    assert!(requests[0].get("tool_choice").is_none());
    // Sonnet 5.5 at effort xhigh (정민님 2026-10-14), streamed, the server-side fallback in its scalar
    // form; no thinking or sampling field (adaptive is the default, the others are refused).
    assert_eq!(requests[0]["model"], "claude-sonnet-5-5");
    assert_eq!(requests[0]["output_config"]["effort"], "xhigh");
    assert_eq!(requests[0]["stream"], true);
    assert_eq!(requests[0]["fallbacks"], "default");
    assert_eq!(requests[0]["max_tokens"], 64000);
    for field in ["thinking", "temperature", "top_p", "top_k"] {
        assert!(requests[0].get(field).is_none(), "{field}");
    }
    // The rewrite ends on a user turn (no assistant prefill).
    assert_eq!(requests[1]["messages"][2]["role"], "user");
    assert_eq!(requests[1]["messages"].as_array().unwrap().len(), 3);
    // Still failing after the rewrite: kept, marked.
    let f = fixture("still", 10.0);
    let (endpoint, _) = serve(vec![
        answer(&full_draft(true), "end_turn"),
        answer(&json!({"sentences": [sentence("earnings", 0, "BODY", Value::Null, "매출은 8조원.", &["FIN-2025A-REVENUE"])]}), "end_turn"),
    ])
    .await;
    let engine = make_engine(&f, &endpoint);
    let advance = |state: State| queue::advance(&f.conn, &f.request.request_id, state, 1);
    let report = write_report(&f.config, &f.conn, &engine, &bundle(), &f.request, &advance)
        .await
        .unwrap();
    let earnings = report.sections.iter().find(|s| s.id == "earnings").unwrap();
    assert_eq!(earnings.sentences[0].check.code, CheckCode::NumberMismatch);
    assert!(earnings.sentences[0].rewritten);
    assert_eq!(report.check.status, "PARTIAL");
}

#[tokio::test]
async fn the_budget_refuses_before_any_call() {
    let f = fixture("budget", 0.0);
    let engine = make_engine(&f, "http://127.0.0.1:9/v1/messages");
    let advance = |state: State| queue::advance(&f.conn, &f.request.request_id, state, 1);
    let error = write_report(&f.config, &f.conn, &engine, &bundle(), &f.request, &advance)
        .await
        .unwrap_err();
    assert_eq!(error.code, "REPORT_BUDGET_EXHAUSTED");
    assert_eq!(calls(&f), 0);
}

#[tokio::test]
async fn a_refused_key_and_a_truncated_answer_are_their_causes() {
    let f = fixture("auth", 10.0);
    let (endpoint, _) = serve(vec![refused(
        401,
        json!({"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}}),
    )])
    .await;
    let engine = make_engine(&f, &endpoint);
    let advance = |state: State| queue::advance(&f.conn, &f.request.request_id, state, 1);
    let error = write_report(&f.config, &f.conn, &engine, &bundle(), &f.request, &advance)
        .await
        .unwrap_err();
    assert_eq!(error.code, "REPORT_ENGINE_AUTH_FAILED");
    assert!(error.detail.contains("authentication_error"));
    assert!(
        !error.detail.contains("test-key"),
        "never the key: {}",
        error.detail
    );
    assert_eq!(calls(&f), 1, "a refused call is a ledger row too");

    let f = fixture("truncated", 10.0);
    let (endpoint, _) = serve(vec![answer(&full_draft(false), "max_tokens")]).await;
    let engine = make_engine(&f, &endpoint);
    let advance = |state: State| queue::advance(&f.conn, &f.request.request_id, state, 1);
    let error = write_report(&f.config, &f.conn, &engine, &bundle(), &f.request, &advance)
        .await
        .unwrap_err();
    assert_eq!(error.code, "REPORT_OUTPUT_TRUNCATED");
    let charged: f64 = f
        .conn
        .query_row("SELECT cost_usd FROM usage", [], |r| r.get(0))
        .unwrap();
    assert!(charged > 0.0, "a truncated call is still charged");
}

#[tokio::test]
async fn a_fallback_served_answer_is_ledgered_by_the_model_that_served_it() {
    let f = fixture("fallback", 10.0);
    let text = full_draft(false).to_string();
    let (endpoint, _) = serve(vec![sse(&[
        json!({"type": "message_start", "message": {"model": "claude-sonnet-5",
            "usage": {"input_tokens": 1000, "output_tokens": 1}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "fallback",
            "from": {"model": "claude-sonnet-5-5"}, "to": {"model": "claude-sonnet-5"}}}),
        json!({"type": "content_block_start", "index": 1,
               "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 1,
               "delta": {"type": "text_delta", "text": text}}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"},
               "usage": {"output_tokens": 500, "iterations": [
                   {"type": "message", "input_tokens": 1000, "output_tokens": 0},
                   {"type": "fallback_message", "input_tokens": 1000, "output_tokens": 500}]}}),
        json!({"type": "message_stop"}),
    ])])
    .await;
    let engine = make_engine(&f, &endpoint);
    let advance = |state: State| queue::advance(&f.conn, &f.request.request_id, state, 1);
    let report = write_report(&f.config, &f.conn, &engine, &bundle(), &f.request, &advance)
        .await
        .unwrap();
    let call = &report.usage.calls[0];
    assert_eq!(call.model, "claude-sonnet-5");
    assert_eq!(call.fallback_from.as_deref(), Some("claude-sonnet-5-5"));
    // Sonnet 5.5 declined before output: 1,000 × $2; Sonnet 5 served: 1,000 × $2 + 500 × $10.
    assert!((call.cost_usd - 0.009).abs() < 1e-9, "{}", call.cost_usd);
    assert_eq!(call.cost_note, None);
    let (model, from): (String, Option<String>) = f
        .conn
        .query_row("SELECT model, fallback_from FROM usage", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(
        (model.as_str(), from.as_deref()),
        ("claude-sonnet-5", Some("claude-sonnet-5-5"))
    );
}

#[tokio::test]
async fn an_error_event_mid_stream_and_a_refusal_are_their_causes_and_charged() {
    let start = json!({"type": "message_start", "message": {"model": "claude-sonnet-5-5",
        "usage": {"input_tokens": 1000, "output_tokens": 1}}});
    let f = fixture("overloaded", 10.0);
    let (endpoint, _) = serve(vec![sse(&[
        start.clone(),
        json!({"type": "content_block_start", "index": 0,
               "content_block": {"type": "text", "text": "{\"sen"}}),
        json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}),
    ])])
    .await;
    let engine = make_engine(&f, &endpoint);
    let advance = |state: State| queue::advance(&f.conn, &f.request.request_id, state, 1);
    let error = write_report(&f.config, &f.conn, &engine, &bundle(), &f.request, &advance)
        .await
        .unwrap_err();
    assert_eq!(error.code, "REPORT_OVERLOADED");
    assert!(
        error.detail.contains("overloaded_error"),
        "{}",
        error.detail
    );
    let charged: f64 = f
        .conn
        .query_row("SELECT cost_usd FROM usage", [], |r| r.get(0))
        .unwrap();
    assert!(charged > 0.0, "the input read before the error is charged");

    let f = fixture("refusal", 10.0);
    let (endpoint, _) = serve(vec![sse(&[
        start,
        json!({"type": "message_delta", "delta": {"stop_reason": "refusal",
               "stop_details": {"type": "refusal", "category": "bio", "explanation": null}},
               "usage": {"output_tokens": 0}}),
        json!({"type": "message_stop"}),
    ])])
    .await;
    let engine = make_engine(&f, &endpoint);
    let advance = |state: State| queue::advance(&f.conn, &f.request.request_id, state, 1);
    let error = write_report(&f.config, &f.conn, &engine, &bundle(), &f.request, &advance)
        .await
        .unwrap_err();
    assert_eq!(error.code, "REPORT_OUTPUT_REFUSED");
    assert!(error.detail.contains("bio"), "{}", error.detail);
    assert_eq!(calls(&f), 1);
}

#[test]
fn the_key_is_read_by_its_name_only_and_a_missing_file_is_its_cause() {
    let dir = std::env::temp_dir().join(format!("report-key-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("env")).unwrap();
    let mut config = ReportConfig::load(&repo()).unwrap();
    config.engine.env_file = "env/llm.env".into();
    let missing = stock_host::report::engine::load_key(&dir, &config.engine).unwrap_err();
    assert_eq!(missing.code, "REPORT_ENGINE_NOT_CONFIGURED");
    std::fs::write(
        dir.join("env/llm.env"),
        "OTHER_SECRET=nope\nANTHROPIC_API_KEY=sk-ant-api03-fake\n",
    )
    .unwrap();
    let (key, shape) = stock_host::report::engine::load_key(&dir, &config.engine).unwrap();
    assert_eq!(key.expose(), "sk-ant-api03-fake");
    assert_eq!(shape, "sk-ant-api03");
    assert!(
        !format!("{key:?}").contains("fake"),
        "Debug never shows the key"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The layout's example documents (`stock-analysis` `tests/fixtures/report`, the desk's
/// contract) are what the worker assembles from their bundle and sentences.
#[test]
fn the_layout_examples_are_what_the_worker_assembles() {
    for name in [
        "company_report.example.kr.json",
        "company_report.example.us.json",
    ] {
        let path = repo()
            .join("rust/stock-analysis/tests/fixtures/report")
            .join(name);
        let report: Report =
            serde_json::from_str(&std::fs::read_to_string(&path).expect(name)).expect(name);
        let bundle: Bundle = serde_json::from_value(report.bundle.clone()).expect("its bundle");
        let sentences = report
            .sections
            .iter()
            .flat_map(|section| {
                section.sentences.iter().map(move |s| {
                    let draft = DraftSentence {
                        section: section.id.clone(),
                        index: s.index,
                        role: s.role,
                        horizon: s.horizon,
                        stance: s.stance,
                        kind: s.kind,
                        text: s.text.clone(),
                        evidence_ids: s.evidence_ids.clone(),
                        needs: s.needs.clone(),
                    };
                    (draft, s.check.clone(), s.rewritten)
                })
            })
            .collect();
        let again = assemble(
            &bundle,
            sentences,
            report.usage.clone(),
            &report.model,
            &report.prompt_revision,
        );
        assert_eq!(again.sections, report.sections, "{name}");
        assert_eq!(again.check, report.check, "{name}");
    }
}
