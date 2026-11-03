//! Offline tests of the `net` layer against a loopback mock: no KIS server is
//! ever contacted. The mock is a raw `TcpListener` that records each request
//! and answers from a per-path script (`connection: close`, so every request
//! is its own connection and the count is exact).

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;
use crate::config::PaperCredentials;

#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    path: String,
    query: String,
    headers: HashMap<String, String>,
    body: String,
}

#[derive(Clone)]
enum Reply {
    Http {
        status: u16,
        headers: Vec<(&'static str, String)>,
        body: String,
    },
    /// Read the request, then close without a byte of reply.
    #[cfg_attr(not(feature = "order"), allow(dead_code))]
    Drop,
    /// Read the request, wait, then answer.
    #[cfg_attr(not(feature = "order"), allow(dead_code))]
    Delayed(Duration, Box<Reply>),
}

fn json(status: u16, body: &str) -> Reply {
    Reply::Http {
        status,
        headers: Vec::new(),
        body: body.to_string(),
    }
}

type Script = Arc<Mutex<HashMap<String, VecDeque<Reply>>>>;

struct Mock {
    addr: SocketAddr,
    script: Script,
    seen: Arc<Mutex<Vec<Recorded>>>,
}

impl Mock {
    async fn start() -> Mock {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let script: Script = Arc::default();
        let seen: Arc<Mutex<Vec<Recorded>>> = Arc::default();
        let (task_script, task_seen) = (script.clone(), seen.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (script, seen) = (task_script.clone(), task_seen.clone());
                tokio::spawn(async move { serve(stream, script, seen).await });
            }
        });
        Mock { addr, script, seen }
    }

    fn base(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn push(&self, path: &str, reply: Reply) {
        self.script
            .lock()
            .expect("script")
            .entry(path.to_string())
            .or_default()
            .push_back(reply);
    }

    fn requests_to(&self, path: &str) -> Vec<Recorded> {
        self.seen
            .lock()
            .expect("seen")
            .iter()
            .filter(|r| r.path == path)
            .cloned()
            .collect()
    }

    fn token_ok(&self) {
        self.push(
            tr::TOKEN_PATH,
            json(
                200,
                r#"{"access_token":"tok-1","token_type":"Bearer","expires_in":86400}"#,
            ),
        );
    }
}

async fn serve(mut stream: TcpStream, script: Script, seen: Arc<Mutex<Vec<Recorded>>>) {
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 4096];
    let header_end = loop {
        let Ok(read) = stream.read(&mut chunk).await else {
            return;
        };
        if read == 0 {
            return;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(at) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
    };
    let head = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let mut lines = head.lines();
    let mut start = lines.next().unwrap_or_default().split_whitespace();
    let method = start.next().unwrap_or_default().to_string();
    let target = start.next().unwrap_or_default().to_string();
    let headers: HashMap<String, String> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let length: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    while buffer.len() < header_end + length {
        let Ok(read) = stream.read(&mut chunk).await else {
            return;
        };
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    let body = String::from_utf8_lossy(&buffer[header_end..]).to_string();
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.clone(), String::new()),
    };
    seen.lock().expect("seen").push(Recorded {
        method,
        path: path.clone(),
        query,
        headers,
        body,
    });
    let reply = script
        .lock()
        .expect("script")
        .get_mut(&path)
        .and_then(VecDeque::pop_front)
        .unwrap_or_else(|| json(500, r#"{"rt_cd":"1","msg_cd":"MOCK","msg1":"unscripted"}"#));
    let reply = match reply {
        Reply::Delayed(wait, reply) => {
            tokio::time::sleep(wait).await;
            *reply
        }
        reply => reply,
    };
    match reply {
        Reply::Drop | Reply::Delayed(..) => drop(stream),
        Reply::Http {
            status,
            headers,
            body,
        } => {
            let mut text = format!(
                "HTTP/1.1 {status} MOCK\r\ncontent-type: application/json; charset=utf-8\r\n\
                 content-length: {}\r\nconnection: close\r\n",
                body.len()
            );
            for (key, value) in headers {
                text.push_str(&format!("{key}: {value}\r\n"));
            }
            text.push_str("\r\n");
            text.push_str(&body);
            let _ = stream.write_all(text.as_bytes()).await;
            let _ = stream.shutdown().await;
        }
    }
}

fn credentials(submit: &str) -> PaperCredentials {
    PaperCredentials::from_env_text(
        "test.env",
        "KIS_PAPER_APP_KEY=appkey-test\nKIS_PAPER_APP_SECRET=appsecret-test\n\
         KIS_PAPER_ACCOUNT_NO=50123456\nKIS_PAPER_ACCOUNT_PRODUCT_CODE=01\n\
         KIS_PAPER_HTS_ID=testhts01\nKIS_PAPER_ENV=paper\n",
    )
    .expect("credentials")
    // SB-38: the deployment's `[[paper]] submit`, as execd's opener applies it.
    .with_deployment_submit(submit == "1")
}

fn client_for(mock: &Mock, submit: &str, cache: Option<&Path>) -> KisPaperClient {
    let mut client = KisPaperClient::build(
        &credentials(submit),
        cache,
        mock.base(),
        Duration::from_millis(5),
    )
    .expect("client");
    client.loopback = true;
    client
}

#[tokio::test]
async fn every_request_url_is_host_checked_before_it_is_sent() {
    let mut client = KisPaperClient::build(
        &credentials("0"),
        None,
        "https://openapi.koreainvestment.com:9443".to_string(),
        Duration::from_millis(5),
    )
    .expect("client");
    match client.access_token().await {
        Err(KisError::HostNotPaper { channel, authority }) => {
            assert_eq!(channel, "rest");
            assert_eq!(authority, "https://openapi.koreainvestment.com:9443");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        client.approval_key().await,
        Err(KisError::HostNotPaper { .. })
    ));
    assert_eq!(client.stats().requests, 0, "nothing was sent");
    // The production constructor is pinned to the paper host.
    let real = KisPaperClient::new(&credentials("0"), None).expect("client");
    assert_eq!(real.rest_base(), host::PAPER_REST_BASE);
}

#[tokio::test]
async fn a_query_retries_a_rate_refusal_and_sends_the_official_headers() {
    let mock = Mock::start().await;
    mock.token_ok();
    mock.push(
        tr::INQUIRE_PSBL_ORDER_PATH,
        json(
            200,
            include_str!("../../tests/fixtures/order_cash_ratelimited.json"),
        ),
    );
    mock.push(
        tr::INQUIRE_PSBL_ORDER_PATH,
        json(
            200,
            r#"{"rt_cd":"0","msg_cd":"20310000","msg1":"x","output":{"ord_psbl_cash":"100000000","nrcvb_buy_amt":"99000000","nrcvb_buy_qty":"1414","max_buy_amt":"99000000","max_buy_qty":"1414","psbl_qty_calc_unpr":"70000"}}"#,
        ),
    );
    let mut client = client_for(&mock, "0", None);
    let power = client
        .inquire_buying_power(&Pdno::new("005930").expect("pdno"), 70_000)
        .await
        .expect("buying power");
    assert_eq!(power.nrcvb_buy_qty, Some(1414));
    let calls = mock.requests_to(tr::INQUIRE_PSBL_ORDER_PATH);
    assert_eq!(calls.len(), 2, "one rate refusal, one retry");
    let call = &calls[1];
    assert_eq!(call.method, "GET");
    assert_eq!(call.headers["tr_id"], "VTTC8908R");
    assert_eq!(call.headers["custtype"], "P");
    assert_eq!(call.headers["authorization"], "Bearer tok-1");
    assert_eq!(call.headers["appkey"], "appkey-test");
    assert!(
        call.query
            .starts_with("CANO=50123456&ACNT_PRDT_CD=01&PDNO=005930")
    );
    assert_eq!(client.stats().rate_limited, 1);
    assert_eq!(client.stats().retries, 1);
    assert_eq!(mock.requests_to(tr::TOKEN_PATH).len(), 1);
}

#[tokio::test]
async fn a_business_refusal_is_not_retried_and_is_reported_with_its_code() {
    let mock = Mock::start().await;
    mock.token_ok();
    mock.push(
        tr::INQUIRE_BALANCE_PATH,
        json(
            200,
            include_str!("../../tests/fixtures/inquire_psbl_rvsecncl_unavailable_paper.json"),
        ),
    );
    let mut client = client_for(&mock, "0", None);
    match client.inquire_balance().await {
        Err(KisError::Api {
            tr_id, msg_cd, msg, ..
        }) => {
            assert_eq!(tr_id, "VTTC8434R");
            assert_eq!(msg_cd, "90000000");
            assert_eq!(msg, "모의투자에서는 해당업무가 제공되지 않습니다.");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(mock.requests_to(tr::INQUIRE_BALANCE_PATH).len(), 1);
}

#[tokio::test]
async fn balance_pages_follow_the_tr_cont_header() {
    let mock = Mock::start().await;
    mock.token_ok();
    let mut first: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/inquire_balance_with_holding.json"
    ))
    .expect("fixture");
    first["ctx_area_nk100"] = Value::String("NEXTKEY".to_string());
    let first = first.to_string();
    mock.push(
        tr::INQUIRE_BALANCE_PATH,
        Reply::Http {
            status: 200,
            headers: vec![("tr_cont", "M".to_string())],
            body: first,
        },
    );
    mock.push(
        tr::INQUIRE_BALANCE_PATH,
        Reply::Http {
            status: 200,
            headers: vec![("tr_cont", "D".to_string())],
            body: r#"{"rt_cd":"0","msg_cd":"20310000","msg1":"x","ctx_area_fk100":"","ctx_area_nk100":"","output1":[],"output2":[]}"#
                .to_string(),
        },
    );
    let mut client = client_for(&mock, "0", None);
    let balance = client.inquire_balance().await.expect("balance");
    assert_eq!(balance.pages, 2);
    assert_eq!(balance.holdings.len(), 1);
    assert!(balance.summary.is_some());
    let calls = mock.requests_to(tr::INQUIRE_BALANCE_PATH);
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].headers["tr_cont"], "");
    assert_eq!(calls[1].headers["tr_cont"], "N");
    assert!(calls[1].query.contains("CTX_AREA_NK100=NEXTKEY"));
}

/// F-9c: a query answered with a redirect is refused, never followed (the
/// token and the account query go nowhere else) and never retried.
#[tokio::test]
async fn a_redirected_query_is_refused_and_not_followed() {
    let mock = Mock::start().await;
    mock.token_ok();
    mock.push(
        tr::INQUIRE_BALANCE_PATH,
        Reply::Http {
            status: 302,
            headers: vec![("location", "/elsewhere".to_string())],
            body: String::new(),
        },
    );
    let mut client = client_for(&mock, "0", None);
    match client.inquire_balance().await {
        Err(KisError::Redirected { tr_id, http_status }) => {
            assert_eq!((tr_id, http_status), ("VTTC8434R", 302));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(mock.requests_to(tr::INQUIRE_BALANCE_PATH).len(), 1);
    assert!(mock.requests_to("/elsewhere").is_empty());
}

#[tokio::test]
async fn the_order_sender_exists_only_with_submit_on() {
    let mock = Mock::start().await;
    let client = client_for(&mock, "0", None);
    assert_eq!(client.submit_mode(), SubmitMode::WouldSubmitOnly);
    #[cfg(feature = "order")]
    {
        let mut client = client;
        assert!(matches!(
            order::KisPaperOrderSender::new(&mut client),
            Err(KisError::SubmitDisabled)
        ));
        assert_eq!(client.stats().requests, 0);
    }
}

#[cfg(feature = "order")]
mod orders {
    use super::*;
    use crate::order::{AmbiguousStage, CashOrder, OrderOutcome, OrderPrice, OrderSide};

    fn buy() -> CashOrder {
        CashOrder {
            pdno: Pdno::new("005930").expect("pdno"),
            side: OrderSide::Buy,
            qty: 1,
            price: OrderPrice::Limit { won: 70_000 },
        }
    }

    async fn send_once(reply: Reply) -> (OrderOutcome, Mock) {
        let mock = Mock::start().await;
        mock.token_ok();
        mock.push(tr::ORDER_CASH_PATH, reply);
        let mut client = client_for(&mock, "1", None);
        let mut sender = order::KisPaperOrderSender::new(&mut client).expect("submit on");
        let outcome = sender.submit_cash_order(&buy()).await.expect("sent");
        (outcome, mock)
    }

    #[tokio::test]
    async fn an_accepted_order_is_posted_once_with_the_built_body() {
        let (outcome, mock) = send_once(json(
            200,
            include_str!("../../tests/fixtures/order_cash_buy.json"),
        ))
        .await;
        assert!(matches!(
            outcome,
            OrderOutcome::Accepted { ref odno, .. } if odno == "0000032341"
        ));
        let calls = mock.requests_to(tr::ORDER_CASH_PATH);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].method, "POST");
        assert_eq!(calls[0].headers["tr_id"], "VTTC0012U");
        assert_eq!(calls[0].headers["authorization"], "Bearer tok-1");
        assert_eq!(
            calls[0].body,
            r#"{"CANO":"50123456","ACNT_PRDT_CD":"01","PDNO":"005930","ORD_DVSN":"00","ORD_QTY":"1","ORD_UNPR":"70000","EXCG_ID_DVSN_CD":"KRX","SLL_TYPE":"","CNDT_PRIC":""}"#
        );
    }

    /// The contract of the task: an order POST is never retried — not on a
    /// rate refusal, not on a 5xx, not on a dropped connection.
    #[tokio::test]
    async fn an_order_post_is_sent_exactly_once_whatever_comes_back() {
        type Expect = fn(&OrderOutcome) -> bool;
        let cases: Vec<(Reply, Expect)> = vec![
            (
                json(
                    200,
                    include_str!("../../tests/fixtures/order_cash_ratelimited.json"),
                ),
                |o| matches!(o, OrderOutcome::RateLimited { .. }),
            ),
            (json(500, ""), |o| {
                matches!(
                    o,
                    OrderOutcome::AmbiguousSubmit {
                        stage: AmbiguousStage::ServerError,
                        ..
                    }
                )
            }),
            (
                json(500, r#"{"rt_cd":"1","msg_cd":"EGW00215","msg1":"x"}"#),
                |o| {
                    matches!(
                        o,
                        OrderOutcome::AmbiguousSubmit {
                            stage: AmbiguousStage::ServerError,
                            ..
                        }
                    )
                },
            ),
            (Reply::Drop, |o| {
                matches!(
                    o,
                    OrderOutcome::AmbiguousSubmit {
                        stage: AmbiguousStage::Send | AmbiguousStage::ReadBody,
                        http_status: None,
                        ..
                    }
                )
            }),
            (
                json(500, r#"{"rt_cd":"1","msg_cd":"EGW00123","msg1":"x"}"#),
                |o| matches!(o, OrderOutcome::AuthFailed { .. }),
            ),
        ];
        for (reply, expected) in cases {
            let (outcome, mock) = send_once(reply).await;
            assert!(expected(&outcome), "{outcome:?}");
            assert_eq!(
                mock.requests_to(tr::ORDER_CASH_PATH).len(),
                1,
                "{outcome:?}: the order was sent more than once"
            );
        }
    }

    /// F-9c: a redirect answering an order POST is never followed (the body
    /// and the token go nowhere else), and — a 303 being how a server that
    /// processed a POST answers — the order's fate is unknown, not refused.
    #[tokio::test]
    async fn a_redirected_order_post_is_not_followed_and_its_fate_is_unknown() {
        for status in [302_u16, 303, 307, 308] {
            let (outcome, mock) = send_once(Reply::Http {
                status,
                headers: vec![("location", "/elsewhere".to_string())],
                body: String::new(),
            })
            .await;
            assert!(
                matches!(
                    outcome,
                    OrderOutcome::AmbiguousSubmit {
                        stage: AmbiguousStage::Redirected,
                        http_status: Some(code),
                        ..
                    } if code == status
                ),
                "{status}: {outcome:?}"
            );
            assert_eq!(mock.requests_to(tr::ORDER_CASH_PATH).len(), 1);
            assert!(
                mock.requests_to("/elsewhere").is_empty(),
                "{status}: the redirect was followed"
            );
        }
    }

    #[tokio::test]
    async fn a_refused_token_is_dropped_for_the_next_call() {
        let mock = Mock::start().await;
        mock.token_ok();
        mock.push(
            tr::ORDER_CASH_PATH,
            json(500, r#"{"rt_cd":"1","msg_cd":"EGW00123","msg1":"x"}"#),
        );
        let mut client = client_for(&mock, "1", None);
        let outcome = order::KisPaperOrderSender::new(&mut client)
            .expect("submit on")
            .submit_cash_order(&buy())
            .await
            .expect("sent");
        assert!(matches!(outcome, OrderOutcome::AuthFailed { .. }));
        assert!(client.token.is_none());
        // The next issuance is inside the one-per-minute cooldown: refused
        // locally, no second tokenP request.
        assert!(matches!(
            client.access_token().await,
            Err(KisError::TokenCooldown { .. })
        ));
        assert_eq!(mock.requests_to(tr::TOKEN_PATH).len(), 1);
    }
}

#[tokio::test]
async fn the_token_cache_is_shared_between_clients() {
    let mock = Mock::start().await;
    mock.token_ok();
    let dir = std::env::temp_dir().join(format!("sbk-net-cache-{}", std::process::id()));
    let mut first = client_for(&mock, "0", Some(&dir));
    let (_, source) = first.access_token().await.expect("issued");
    assert_eq!(source, TokenSource::Issued);
    let mut second = client_for(&mock, "0", Some(&dir));
    let (token, source) = second.access_token().await.expect("cached");
    assert_eq!(source, TokenSource::Cache);
    assert_eq!(token.expose(), "tok-1");
    assert_eq!(mock.requests_to(tr::TOKEN_PATH).len(), 1);
    let issued = &mock.requests_to(tr::TOKEN_PATH)[0];
    let body: Value = serde_json::from_str(&issued.body).expect("json");
    assert_eq!(body["grant_type"], "client_credentials");
    assert_eq!(body["appsecret"], "appsecret-test");
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[tokio::test]
async fn the_notice_socket_answers_pingpong_and_decodes_a_fill() {
    use crate::notice::tests::{C1, IV, KEY};
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept");
        let mut ws = tokio_tungstenite::accept_async(stream)
            .await
            .expect("handshake");
        let subscribe = match ws.next().await {
            Some(Ok(Message::Text(text))) => text.to_string(),
            other => panic!("{other:?}"),
        };
        let ack = format!(
            r#"{{"header":{{"tr_id":"H0STCNI9","tr_key":"testhts01","encrypt":"N"}},"body":{{"rt_cd":"0","msg_cd":"TEST0000","msg1":"SUBSCRIBE SUCCESS","output":{{"iv":"{IV}","key":"{KEY}"}}}}}}"#
        );
        ws.send(Message::text(ack)).await.expect("ack");
        let ping = r#"{"header":{"tr_id":"PINGPONG","datetime":"20261005090000"}}"#;
        ws.send(Message::text(ping)).await.expect("ping");
        let pong = loop {
            match ws.next().await {
                Some(Ok(Message::Pong(payload))) => break payload.to_vec(),
                Some(Ok(_)) => {}
                other => panic!("{other:?}"),
            }
        };
        ws.send(Message::text(format!("1|H0STCNI9|001|{C1}")))
            .await
            .expect("frame");
        ws.send(Message::Close(None)).await.expect("close");
        (subscribe, pong)
    });
    let approval = ApprovalKey::new("approval-test").expect("approval");
    let hts = SecretString::new("testhts01").expect("hts");
    let watch = notice::watch_at(
        &format!("ws://{addr}"),
        &approval,
        &hts,
        PaperMarket::Kr,
        Duration::from_secs(5),
    )
    .await
    .expect("watch");
    let (subscribe, pong) = server.await.expect("server");
    assert!(subscribe.contains(r#""tr_id":"H0STCNI9","tr_key":"testhts01""#));
    assert!(subscribe.contains(r#""approval_key":"approval-test""#));
    assert_eq!(
        pong,
        br#"{"header":{"tr_id":"PINGPONG","datetime":"20261005090000"}}"#.to_vec()
    );
    assert_eq!(watch.pingpongs, 1);
    assert!(
        watch
            .ack
            .as_ref()
            .is_some_and(|a| a.accepted && a.cipher_received)
    );
    assert_eq!(watch.notices.len(), 1);
    assert_eq!(watch.notices[0].order_no, "0000032811");
    assert!(watch.closed_by_server);
    let rendered = serde_json::to_string(&watch).expect("json");
    assert!(!rendered.contains(KEY) && !rendered.contains("5012345601"));
}

/// What a test notice server does after reading the subscribe message.
#[derive(Clone, Copy)]
enum AfterSubscribe {
    /// Sends the ack, then drops the socket without a close frame.
    AckThenDrop,
    /// Sends one text frame whose bytes are not UTF-8 (`한글` in EUC-KR).
    NonUtf8Text,
    /// Refuses the subscribe as KIS did for a wrong HTS id on 2026-10-12
    /// (`OPSP0017`), then drops the socket without a close frame.
    RefuseThenDrop,
}

async fn notice_server(after: AfterSubscribe) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::protocol::frame::Frame;
    use tokio_tungstenite::tungstenite::protocol::frame::coding::{Data, OpCode};

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept");
        let mut ws = tokio_tungstenite::accept_async(stream)
            .await
            .expect("handshake");
        let _subscribe = ws.next().await;
        match after {
            AfterSubscribe::AckThenDrop => {
                let ack = r#"{"header":{"tr_id":"H0STCNI9","tr_key":"testhts01","encrypt":"N"},"body":{"rt_cd":"0","msg_cd":"TEST0000","msg1":"SUBSCRIBE SUCCESS"}}"#;
                ws.send(Message::text(ack)).await.expect("ack");
                ws.flush().await.expect("flush");
            }
            AfterSubscribe::RefuseThenDrop => {
                let refusal = r#"{"header":{"tr_id":"H0STCNI9","tr_key":"testhts01","encrypt":"N"},"body":{"rt_cd":"1","msg_cd":"OPSP0017","msg1":"ERROR : htsid가잘못되었습니다"}}"#;
                ws.send(Message::text(refusal)).await.expect("refusal");
                ws.flush().await.expect("flush");
            }
            AfterSubscribe::NonUtf8Text => {
                let euc_kr = vec![0xC7_u8, 0xD1, 0xB1, 0xDB];
                ws.send(Message::Frame(Frame::message(
                    euc_kr,
                    OpCode::Data(Data::Text),
                    true,
                )))
                .await
                .expect("frame");
                ws.flush().await.expect("flush");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        drop(ws);
    });
    (addr, server)
}

/// Paper probe 2026-10-12: the notice socket failed right after the
/// subscribe with an unnamed receive error, and the watch threw away what it
/// had seen. A receive failure now comes back inside the watch, with its
/// category and the frames before it.
#[tokio::test]
async fn the_notice_watch_keeps_the_ack_and_names_a_dropped_socket() {
    let (addr, server) = notice_server(AfterSubscribe::AckThenDrop).await;
    let approval = ApprovalKey::new("approval-test").expect("approval");
    let hts = SecretString::new("testhts01").expect("hts");
    let watch = notice::watch_at(
        &format!("ws://{addr}"),
        &approval,
        &hts,
        PaperMarket::Kr,
        Duration::from_secs(5),
    )
    .await
    .expect("a receive failure is part of the watch, not an error");
    server.await.expect("server");
    assert!(watch.ack.as_ref().is_some_and(|ack| ack.accepted));
    assert_eq!(watch.text_frames, 1);
    assert_eq!(
        watch.last_frame.as_ref().map(|frame| frame.kind),
        Some("ack")
    );
    let kind = watch.receive_error.clone().expect("receive error");
    assert!(
        kind == "protocol reset without closing handshake" || kind.starts_with("io "),
        "{kind}"
    );
    assert!(!watch.closed_by_server);
    assert!(watch.ended_after_ms < 5_000);
    let rendered = serde_json::to_string(&watch).expect("json");
    assert!(rendered.contains("receive_error") && !rendered.contains("approval-test"));
}

/// The hypothesis behind the 2026-10-12 failure: a control frame sent as
/// text in a non-UTF-8 encoding. The watch must name it.
#[tokio::test]
async fn the_notice_watch_names_a_non_utf8_text_frame() {
    let (addr, server) = notice_server(AfterSubscribe::NonUtf8Text).await;
    let approval = ApprovalKey::new("approval-test").expect("approval");
    let hts = SecretString::new("testhts01").expect("hts");
    let watch = notice::watch_at(
        &format!("ws://{addr}"),
        &approval,
        &hts,
        PaperMarket::Kr,
        Duration::from_secs(5),
    )
    .await
    .expect("watch");
    server.await.expect("server");
    assert_eq!(watch.receive_error.as_deref(), Some("invalid utf-8"));
    assert_eq!(watch.text_frames, 0);
    assert!(watch.ack.is_none() && watch.last_frame.is_none());
}

/// The 2026-10-12 cause: KIS refused the subscribe (`OPSP0017`, a wrong HTS
/// id) and dropped the socket. execd's session hands the refusal's code and
/// message to its caller before the drop ends it.
#[tokio::test]
async fn the_notice_session_hands_over_a_refused_subscribe() {
    use std::sync::atomic::AtomicBool;

    let (addr, server) = notice_server(AfterSubscribe::RefuseThenDrop).await;
    let approval = ApprovalKey::new("approval-test").expect("approval");
    let hts = SecretString::new("testhts01").expect("hts");
    let stop = AtomicBool::new(false);
    let mut seen = Vec::new();
    let ended = notice::session_at(
        &format!("ws://{addr}"),
        &approval,
        &hts,
        PaperMarket::Kr,
        &stop,
        &mut |event| {
            if let notice::SessionEvent::Subscribed {
                accepted,
                msg_cd,
                msg,
            } = event
            {
                seen.push((accepted, msg_cd, msg));
            }
        },
    )
    .await;
    server.await.expect("server");
    assert_eq!(
        seen,
        vec![(
            false,
            Some("OPSP0017".to_string()),
            Some("ERROR : htsid가잘못되었습니다".to_string())
        )]
    );
    assert!(
        matches!(ended, Err(KisError::WebSocketReceive { .. })),
        "{ended:?}"
    );
}

#[test]
fn a_notice_refusal_describes_itself_by_code_and_message() {
    use crate::net::service::NoticeRefusal;

    let refusal = NoticeRefusal {
        msg_cd: Some("OPSP0017".to_string()),
        msg: Some("ERROR : htsid가잘못되었습니다".to_string()),
    };
    assert_eq!(
        refusal.describe(),
        "OPSP0017: ERROR : htsid가잘못되었습니다"
    );
    let bare = NoticeRefusal {
        msg_cd: None,
        msg: None,
    };
    assert_eq!(bare.describe(), "-: -");
}

/// execd's session reports the same category instead of a bare "receiving".
#[tokio::test]
async fn the_notice_session_names_its_receive_failure() {
    use std::sync::atomic::AtomicBool;

    let (addr, server) = notice_server(AfterSubscribe::NonUtf8Text).await;
    let approval = ApprovalKey::new("approval-test").expect("approval");
    let hts = SecretString::new("testhts01").expect("hts");
    let stop = AtomicBool::new(false);
    let mut events = 0_u32;
    let ended = notice::session_at(
        &format!("ws://{addr}"),
        &approval,
        &hts,
        PaperMarket::Kr,
        &stop,
        &mut |_| {
            events += 1;
        },
    )
    .await;
    server.await.expect("server");
    match ended {
        Err(KisError::WebSocketReceive { kind }) => assert_eq!(kind, "invalid utf-8"),
        other => panic!("{other:?}"),
    }
    assert_eq!(events, 0);
}

/// The threaded service (`net::service`): the send/withdraw race, no resend,
/// late answers kept, the account cache.
#[cfg(feature = "order")]
mod service_tests {
    use super::*;
    use crate::net::service::{BuyingPowerProbe, PaperService, SendAnswer, ServiceConfig};
    use crate::order::{AmbiguousStage, CashOrder, OrderOutcome, OrderPrice, OrderSide};

    fn buy() -> CashOrder {
        CashOrder {
            pdno: Pdno::new("005930").expect("pdno"),
            side: OrderSide::Buy,
            qty: 1,
            price: OrderPrice::Limit { won: 70_000 },
        }
    }

    fn config() -> ServiceConfig {
        ServiceConfig {
            refresh_every: Duration::from_secs(3_600),
            market: PaperMarket::Kr,
            buying_power_probe: Some(BuyingPowerProbe::Kr {
                pdno: Pdno::new("005930").expect("pdno"),
                won: 70_000,
            }),
            notice_backoff: Duration::from_secs(1),
        }
    }

    const BALANCE: &str = include_str!("../../tests/fixtures/inquire_balance_with_holding.json");
    const POWER: &str = r#"{"rt_cd":"0","msg_cd":"20310000","msg1":"x","output":{"ord_psbl_cash":"98765000","nrcvb_buy_amt":"98000000","nrcvb_buy_qty":"1400","max_buy_amt":"98000000","max_buy_qty":"1400","psbl_qty_calc_unpr":"70000"}}"#;

    async fn started(mock: &Mock) -> PaperService {
        mock.token_ok();
        mock.push(tr::INQUIRE_BALANCE_PATH, json(200, BALANCE));
        mock.push(tr::INQUIRE_PSBL_ORDER_PATH, json(200, POWER));
        // The refresh's last read: today's orders, none (an unscripted path answers 500, which
        // the client retries — the order lane would wait behind it).
        mock.push(tr::INQUIRE_DAILY_CCLD_PATH, json(200, NO_ROWS));
        let service =
            PaperService::spawn(client_for(mock, "1", None), None, config()).expect("service");
        // The first refresh runs at start; wait for it so the order lane is free — its last
        // read is today's orders.
        for _ in 0..200 {
            let cache = service.account_cache();
            if cache.buying_power.is_some()
                && (cache.today_orders.is_some() || cache.orders_failed.is_some())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        service
    }

    async fn submit(service: &Arc<PaperService>, wait: Duration) -> SendAnswer {
        let service = service.clone();
        tokio::task::spawn_blocking(move || service.submit_cash(buy(), wait))
            .await
            .expect("join")
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_account_cache_holds_the_first_refresh() {
        let mock = Mock::start().await;
        let service = started(&mock).await;
        let cache = service.account_cache();
        let power = cache.buying_power.expect("buying power");
        assert!(power.value.ord_psbl_cash.is_some());
        assert!(cache.balance.is_some());
        assert!(power.at_ns > 0);
        // One refresh: one balance call, one buying-power call.
        assert_eq!(mock.requests_to(tr::INQUIRE_BALANCE_PATH).len(), 1);
        assert_eq!(mock.requests_to(tr::INQUIRE_PSBL_ORDER_PATH).len(), 1);
        // OVERHAUL-1103: the cache says when the refresh began and when it finished.
        let mut refreshed = service.account_cache();
        for _ in 0..200 {
            if refreshed.refresh_done_ns.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
            refreshed = service.account_cache();
        }
        let began = refreshed.refresh_started_ns.expect("a refresh began");
        let done = refreshed.refresh_done_ns.expect("a refresh finished");
        let balance_at = refreshed.balance.as_ref().expect("the balance").at_ns;
        assert!(
            began <= balance_at && balance_at <= done,
            "{began} {balance_at} {done}"
        );
        assert_eq!(
            refreshed.as_of(&refreshed, began - 1).refresh_started_ns,
            None,
            "as of an instant before it, no refresh began"
        );
        drop(service);
    }

    /// Today's orders with no row.
    const NO_ROWS: &str = r#"{"rt_cd":"0","msg_cd":"20310000","msg1":"x","ctx_area_fk100":"","ctx_area_nk100":"","output1":[],"output2":{"tot_ord_qty":"0","tot_ccld_qty":"0","tot_ccld_amt":"0","prsm_tlex_smtl":"0","pchs_avg_pric":"0"}}"#;

    const TODAY_ROWS: &str = r#"{"rt_cd":"0","msg_cd":"20310000","msg1":"x","ctx_area_fk100":"","ctx_area_nk100":"","output1":[{"odno":"0000032811","pdno":"005930","sll_buy_dvsn_cd":"02","ord_qty":"10","tot_ccld_qty":"4","rmn_qty":"6"}],"output2":{"tot_ord_qty":"10","tot_ccld_qty":"4","tot_ccld_amt":"280000","prsm_tlex_smtl":"39","pchs_avg_pric":"70000"}}"#;

    /// FIX-1025 A5: every refresh ends with today's order rows (the broker's
    /// open-orders read) of the market's local date, and a read that fails is
    /// marked on its own until the next answer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refresh_reads_todays_orders_by_the_markets_date() {
        use crate::market::PaperMarket;
        let mock = Mock::start().await;
        mock.push(tr::INQUIRE_DAILY_CCLD_PATH, json(200, TODAY_ROWS));
        let service = started(&mock).await;
        for _ in 0..300 {
            if service.account_cache().today_orders.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let cache = service.account_cache();
        let today = cache.today_orders.expect("today's orders");
        assert_eq!(
            Some(today.value.0.clone()),
            PaperMarket::Kr.local_date(today.at_ns),
            "asked by the market's local date"
        );
        assert_eq!(
            today.value.1.rows[0]
                .fields
                .get("rmn_qty")
                .map(String::as_str),
            Some("6")
        );
        assert!(cache.orders_failed.is_none());
        assert!(cache.balance_failed.is_none());
        let query = &mock.requests_to(tr::INQUIRE_DAILY_CCLD_PATH)[0].query;
        let date = today.value.0;
        assert!(query.contains(&format!("INQR_STRT_DT={date}")), "{query}");
        assert!(query.contains(&format!("INQR_END_DT={date}")), "{query}");
        drop(service);
    }

    /// FIX-1025 E6: a caller reads the cache as of its own instant. An answer
    /// that landed after it does not hide the one before it.
    #[test]
    fn the_cache_as_of_an_instant_keeps_the_answer_before_a_later_one() {
        use crate::net::service::{AccountCache, Stamped};
        use crate::value::KisDecimal;
        let stamped = |won: i64, at_ns: i64| Stamped {
            value: crate::inquiry::BuyingPower {
                ord_psbl_cash: KisDecimal::from_units(won, 0),
                nrcvb_buy_amt: None,
                nrcvb_buy_qty: None,
                max_buy_amt: None,
                max_buy_qty: None,
                psbl_qty_calc_unpr: None,
                msg_cd: "0".to_string(),
            },
            at_ns,
        };
        let mut latest = AccountCache::default();
        let mut prior = AccountCache::default();
        crate::net::service::put(
            &mut latest.buying_power,
            &mut prior.buying_power,
            stamped(100, 10),
        );
        crate::net::service::put(
            &mut latest.buying_power,
            &mut prior.buying_power,
            stamped(200, 20),
        );
        let won = |cache: AccountCache| {
            cache
                .buying_power
                .and_then(|power| power.value.ord_psbl_cash)
                .and_then(KisDecimal::whole)
        };
        assert_eq!(won(latest.as_of(&prior, 25)), Some(200));
        assert_eq!(
            won(latest.as_of(&prior, 15)),
            Some(100),
            "the later answer hid nothing"
        );
        assert_eq!(won(latest.as_of(&prior, 5)), None, "none received by then");
        latest.orders_failed = Some(Stamped {
            value: "x".to_string(),
            at_ns: 30,
        });
        assert!(latest.as_of(&prior, 25).orders_failed.is_none());
        assert!(latest.as_of(&prior, 30).orders_failed.is_some());
    }

    #[test]
    fn the_local_date_is_the_markets_own() {
        use crate::market::PaperMarket;
        // 2026-10-23 23:30 KST = 2026-10-23 14:30 UTC = 10:30 New York (EDT).
        let at = 1_792_765_800_000_000_000_i64;
        assert_eq!(PaperMarket::Kr.local_date(at).as_deref(), Some("20261023"));
        assert_eq!(PaperMarket::Us.local_date(at).as_deref(), Some("20261023"));
        // 2026-10-24 01:00 KST = 2026-10-23 12:00 New York.
        let late = at + 90 * 60 * 1_000_000_000;
        assert_eq!(
            PaperMarket::Kr.local_date(late).as_deref(),
            Some("20261024")
        );
        assert_eq!(
            PaperMarket::Us.local_date(late).as_deref(),
            Some("20261023")
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_dropped_answer_is_one_post_and_is_never_sent_again() {
        let mock = Mock::start().await;
        mock.push(tr::ORDER_CASH_PATH, Reply::Drop);
        let service = Arc::new(started(&mock).await);
        let answer = submit(&service, Duration::from_secs(10)).await;
        assert!(
            matches!(
                answer,
                SendAnswer::Answered {
                    answer: Ok(OrderOutcome::AmbiguousSubmit {
                        stage: AmbiguousStage::Send | AmbiguousStage::ReadBody,
                        ..
                    }),
                    ..
                }
            ),
            "{answer:?}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(mock.requests_to(tr::ORDER_CASH_PATH).len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_send_withdrawn_before_the_worker_started_it_never_leaves() {
        let mock = Mock::start().await;
        mock.push(
            tr::ORDER_CASH_PATH,
            json(
                200,
                include_str!("../../tests/fixtures/order_cash_buy.json"),
            ),
        );
        let service = Arc::new(started(&mock).await);
        service.hold(true);
        let answer = submit(&service, Duration::from_millis(50)).await;
        assert!(matches!(answer, SendAnswer::Withdrawn { .. }), "{answer:?}");
        service.hold(false);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            mock.requests_to(tr::ORDER_CASH_PATH).is_empty(),
            "a withdrawn request is never sent later"
        );
        assert!(service.take_late_answers().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_answer_after_the_wait_is_kept_for_reconciliation() {
        let mock = Mock::start().await;
        mock.push(
            tr::ORDER_CASH_PATH,
            Reply::Delayed(
                Duration::from_millis(500),
                Box::new(json(
                    200,
                    include_str!("../../tests/fixtures/order_cash_buy.json"),
                )),
            ),
        );
        let service = Arc::new(started(&mock).await);
        let answer = submit(&service, Duration::from_millis(100)).await;
        let SendAnswer::Unanswered { request } = answer else {
            panic!("{answer:?}");
        };
        let mut late = Vec::new();
        for _ in 0..100 {
            late = service.take_late_answers();
            if !late.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(late.len(), 1);
        assert_eq!(late[0].request, request);
        assert!(matches!(
            &late[0].answer,
            Ok(OrderOutcome::Accepted { odno, .. }) if odno == "0000032341"
        ));
        assert_eq!(mock.requests_to(tr::ORDER_CASH_PATH).len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn with_submit_off_nothing_is_sent_and_the_refusal_is_before_sending() {
        let mock = Mock::start().await;
        mock.token_ok();
        mock.push(tr::INQUIRE_BALANCE_PATH, json(200, BALANCE));
        mock.push(tr::INQUIRE_PSBL_ORDER_PATH, json(200, POWER));
        let service = Arc::new(
            PaperService::spawn(client_for(&mock, "0", None), None, config()).expect("service"),
        );
        let answer = submit(&service, Duration::from_secs(5)).await;
        assert!(
            matches!(answer, SendAnswer::Answered { answer: Err(_), .. }),
            "{answer:?}"
        );
        assert!(mock.requests_to(tr::ORDER_CASH_PATH).is_empty());
    }

    fn sell() -> CashOrder {
        CashOrder {
            side: OrderSide::Sell,
            ..buy()
        }
    }

    const ACCEPTED: &str = include_str!("../../tests/fixtures/order_cash_buy.json");

    /// F-8: an order queued while a multi-page balance refresh runs goes
    /// between its pages — it is not withdrawn behind the whole refresh.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_order_goes_between_the_pages_of_a_balance_refresh() {
        let mock = Mock::start().await;
        mock.token_ok();
        let page = |tr_cont: &str| {
            Reply::Delayed(
                Duration::from_millis(400),
                Box::new(Reply::Http {
                    status: 200,
                    headers: vec![("tr_cont", tr_cont.to_string())],
                    body: BALANCE.to_string(),
                }),
            )
        };
        for tr_cont in ["M", "M", "M", "D"] {
            mock.push(tr::INQUIRE_BALANCE_PATH, page(tr_cont));
        }
        // The refresh starts over after the order: its pages answer at once.
        for _ in 0..4 {
            mock.push(
                tr::INQUIRE_BALANCE_PATH,
                Reply::Http {
                    status: 200,
                    headers: vec![("tr_cont", "D".to_string())],
                    body: BALANCE.to_string(),
                },
            );
        }
        mock.push(tr::INQUIRE_PSBL_ORDER_PATH, json(200, POWER));
        mock.push(tr::ORDER_CASH_PATH, json(200, ACCEPTED));
        let service = Arc::new(
            PaperService::spawn(client_for(&mock, "1", None), None, config()).expect("service"),
        );
        // The refresh's first page is in flight.
        tokio::time::sleep(Duration::from_millis(150)).await;
        let answer = submit(&service, Duration::from_millis(900)).await;
        assert!(
            matches!(
                answer,
                SendAnswer::Answered {
                    answer: Ok(OrderOutcome::Accepted { .. }),
                    ..
                }
            ),
            "{answer:?}"
        );
        let seen: Vec<String> = mock
            .seen
            .lock()
            .expect("seen")
            .iter()
            .map(|recorded| recorded.path.clone())
            .collect();
        let order_at = seen
            .iter()
            .position(|path| path == tr::ORDER_CASH_PATH)
            .expect("the order went");
        let pages_before = seen[..order_at]
            .iter()
            .filter(|path| *path == tr::INQUIRE_BALANCE_PATH)
            .count();
        assert_eq!(
            pages_before, 1,
            "the order waited for the page in flight only: {seen:?}"
        );
    }

    /// F-8: a sell (or a cancel) goes ahead of a buy still queued.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sell_goes_ahead_of_a_buy_still_queued() {
        let mock = Mock::start().await;
        mock.push(tr::ORDER_CASH_PATH, json(200, ACCEPTED));
        mock.push(tr::ORDER_CASH_PATH, json(200, ACCEPTED));
        let service = Arc::new(started(&mock).await);
        service.hold(true);
        let queued = |order: CashOrder| {
            let service = service.clone();
            tokio::task::spawn_blocking(move || service.submit_cash(order, Duration::from_secs(5)))
        };
        let buying = queued(buy());
        tokio::time::sleep(Duration::from_millis(50)).await;
        let selling = queued(sell());
        tokio::time::sleep(Duration::from_millis(50)).await;
        service.hold(false);
        let _ = buying.await.expect("join");
        let _ = selling.await.expect("join");
        let calls = mock.requests_to(tr::ORDER_CASH_PATH);
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].headers["tr_id"], tr::TR_ORDER_CASH_SELL);
        assert_eq!(calls[1].headers["tr_id"], tr::TR_ORDER_CASH_BUY);
    }

    /// F-9a: a build with the sender and submission on can send; submission
    /// off says so before anything is queued.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_service_states_whether_it_can_send() {
        let mock = Mock::start().await;
        let on = started(&mock).await;
        assert_eq!(on.order_capable(), Ok(()));
        drop(on);
        let mock = Mock::start().await;
        mock.token_ok();
        mock.push(tr::INQUIRE_BALANCE_PATH, json(200, BALANCE));
        mock.push(tr::INQUIRE_PSBL_ORDER_PATH, json(200, POWER));
        let off =
            PaperService::spawn(client_for(&mock, "0", None), None, config()).expect("service");
        assert!(off.order_capable().is_err());
    }
}

/// F-9a: a build without the order sender (`net` alone) runs the service —
/// account answers, notices — and refuses every send before anything leaves.
#[cfg(not(feature = "order"))]
mod without_the_order_sender {
    use super::*;
    use crate::net::service::{NO_ORDER_SENDER, PaperService, SendAnswer, ServiceConfig};
    use crate::order::{CashOrder, OrderPrice, OrderSide};

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_send_is_refused_before_it_leaves() {
        let mock = Mock::start().await;
        mock.token_ok();
        mock.push(
            tr::INQUIRE_BALANCE_PATH,
            json(
                200,
                include_str!("../../tests/fixtures/inquire_balance_with_holding.json"),
            ),
        );
        let service = Arc::new(
            PaperService::spawn(
                client_for(&mock, "1", None),
                None,
                ServiceConfig {
                    refresh_every: Duration::from_secs(3_600),
                    market: PaperMarket::Kr,
                    buying_power_probe: None,
                    notice_backoff: Duration::from_secs(1),
                },
            )
            .expect("service"),
        );
        assert_eq!(service.order_capable(), Err(NO_ORDER_SENDER.to_string()));
        let order = CashOrder {
            pdno: Pdno::new("005930").expect("pdno"),
            side: OrderSide::Buy,
            qty: 1,
            price: OrderPrice::Limit { won: 70_000 },
        };
        let sending = service.clone();
        let answer =
            tokio::task::spawn_blocking(move || sending.submit_cash(order, Duration::from_secs(5)))
                .await
                .expect("join");
        assert!(
            matches!(&answer, SendAnswer::Answered { answer: Err(reason), .. } if reason == NO_ORDER_SENDER),
            "{answer:?}"
        );
        assert!(mock.requests_to(tr::ORDER_CASH_PATH).is_empty());
    }
}

/// The US paper account through the same service: the three-exchange balance
/// (whole or the previous one kept), the present balance and the buying power
/// in the cache, and the US order lane.
mod us_account {
    use super::*;
    use crate::market::OverseasExchange;
    use crate::net::service::{BuyingPowerProbe, PaperService, ServiceConfig};
    use crate::order::UsSymbol;
    use crate::value::KisDecimal;

    fn us_client(mock: &Mock, submit: &str) -> KisPaperClient {
        client_for(mock, submit, None).with_market(PaperMarket::Us)
    }

    fn us_config() -> ServiceConfig {
        ServiceConfig {
            market: PaperMarket::Us,
            refresh_every: Duration::from_secs(3_600),
            buying_power_probe: Some(
                BuyingPowerProbe::parse(PaperMarket::Us, "NASD:AAPL", 1_500_000, 4).expect("probe"),
            ),
            notice_backoff: Duration::from_secs(1),
        }
    }

    fn balance(symbol: &str, exchange: &str, qty: &str) -> Reply {
        json(
            200,
            &format!(
                r#"{{"rt_cd":"0","msg_cd":"70070000","msg1":"x","ctx_area_fk200":"","ctx_area_nk200":"","output1":[{{"ovrs_pdno":"{symbol}","ovrs_cblc_qty":"{qty}","ord_psbl_qty":"{qty}","ovrs_excg_cd":"{exchange}"}}],"output2":{{}}}}"#
            ),
        )
    }

    const EMPTY: &str = r#"{"rt_cd":"0","msg_cd":"70070000","msg1":"x","output1":[],"output2":{}}"#;
    const PRESENT: &str = r#"{"rt_cd":"0","msg_cd":"x","msg1":"x","output1":[],"output2":[{"crcy_cd":"USD","frcr_dncl_amt_2":"15000.00"}],"output3":{}}"#;
    const POWER: &str = r#"{"rt_cd":"0","msg_cd":"x","msg1":"x","output":{"tr_crcy_cd":"USD","ord_psbl_frcr_amt":"14000.00","max_ord_psbl_qty":"93"}}"#;

    async fn wait_for(service: &PaperService, done: impl Fn(&PaperService) -> bool) {
        for _ in 0..300 {
            if done(service) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[test]
    fn the_probe_parses_per_market() {
        assert_eq!(
            BuyingPowerProbe::parse(PaperMarket::Us, "NYSE:BRK/B", 4_512_300, 4).expect("probe"),
            BuyingPowerProbe::Us {
                exchange: OverseasExchange::Nyse,
                symbol: UsSymbol::new("BRK/B").expect("symbol"),
                price: KisDecimal::from_units(4_512_300, 4).expect("price"),
            }
        );
        for bad in ["AAPL", "NAS:AAPL", "NASD:aapl", ":AAPL"] {
            assert!(
                BuyingPowerProbe::parse(PaperMarket::Us, bad, 1, 4).is_err(),
                "{bad}"
            );
        }
        assert!(BuyingPowerProbe::parse(PaperMarket::Us, "NASD:AAPL", 0, 4).is_err());
        assert!(matches!(
            BuyingPowerProbe::parse(PaperMarket::Kr, "005930", 70_000, 0),
            Ok(BuyingPowerProbe::Kr { won: 70_000, .. })
        ));
        assert!(BuyingPowerProbe::parse(PaperMarket::Kr, "NASD:AAPL", 1, 0).is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_us_refresh_asks_three_exchanges_then_cash() {
        let mock = Mock::start().await;
        mock.token_ok();
        mock.push(tr::US_INQUIRE_BALANCE_PATH, balance("AAPL", "NASD", "3"));
        mock.push(tr::US_INQUIRE_BALANCE_PATH, balance("IBM", "NYSE", "1"));
        mock.push(tr::US_INQUIRE_BALANCE_PATH, json(200, EMPTY));
        mock.push(tr::US_INQUIRE_PRESENT_BALANCE_PATH, json(200, PRESENT));
        mock.push(tr::US_INQUIRE_PSAMOUNT_PATH, json(200, POWER));
        let service =
            PaperService::spawn(us_client(&mock, "0"), None, us_config()).expect("service");
        wait_for(&service, |s| s.account_cache().us_buying_power.is_some()).await;
        let cache = service.account_cache();
        let balance = cache.balance.expect("balance").value;
        assert_eq!(balance.pages, 3);
        let held: Vec<(&str, Option<u64>)> = balance
            .holdings
            .iter()
            .map(|h| (h.pdno.as_str(), h.hldg_qty))
            .collect();
        assert_eq!(held, [("AAPL", Some(3)), ("IBM", Some(1))]);
        let asked: Vec<String> = mock
            .requests_to(tr::US_INQUIRE_BALANCE_PATH)
            .iter()
            .map(|r| {
                assert_eq!(
                    r.headers.get("tr_id").map(String::as_str),
                    Some("VTTS3012R")
                );
                r.query
                    .split('&')
                    .find_map(|kv| kv.strip_prefix("OVRS_EXCG_CD=").map(str::to_string))
                    .expect("exchange")
            })
            .collect();
        assert_eq!(asked, ["NASD", "NYSE", "AMEX"]);
        assert_eq!(
            cache
                .us_present_balance
                .expect("present")
                .value
                .usd_deposit()
                .and_then(|d| d.units_at(4)),
            Some(150_000_000)
        );
        let power = cache.us_buying_power.expect("power").value;
        assert_eq!(
            power.ord_psbl_frcr_amt.and_then(|a| a.units_at(4)),
            Some(140_000_000)
        );
        let psamount = &mock.requests_to(tr::US_INQUIRE_PSAMOUNT_PATH)[0];
        assert_eq!(
            psamount.headers.get("tr_id").map(String::as_str),
            Some("VTTS3007R")
        );
        assert!(psamount.query.contains("OVRS_ORD_UNPR=150.0000"));
        assert!(psamount.query.contains("ITEM_CD=AAPL"));
        assert!(
            cache.buying_power.is_none(),
            "no KR query on the US account"
        );
        assert!(mock.requests_to(tr::INQUIRE_BALANCE_PATH).is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refresh_missing_one_exchange_publishes_no_picture() {
        let mock = Mock::start().await;
        mock.token_ok();
        mock.push(tr::US_INQUIRE_BALANCE_PATH, balance("AAPL", "NASD", "3"));
        mock.push(
            tr::US_INQUIRE_BALANCE_PATH,
            json(200, r#"{"rt_cd":"1","msg_cd":"TESTERR1","msg1":"refused"}"#),
        );
        mock.push(tr::US_INQUIRE_PRESENT_BALANCE_PATH, json(200, PRESENT));
        mock.push(tr::US_INQUIRE_PSAMOUNT_PATH, json(200, POWER));
        let service =
            PaperService::spawn(us_client(&mock, "0"), None, us_config()).expect("service");
        wait_for(&service, |s| s.account_cache().us_buying_power.is_some()).await;
        let cache = service.account_cache();
        assert!(
            cache.balance.is_none(),
            "two exchanges of three are no balance picture"
        );
        assert!(cache.last_error.is_some());
        let asked = mock.requests_to(tr::US_INQUIRE_BALANCE_PATH);
        assert!(asked.len() >= 2, "NASD then NYSE was asked");
        assert!(
            asked.iter().all(|r| !r.query.contains("OVRS_EXCG_CD=AMEX")),
            "the refresh stopped at the failed exchange"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_symbol_under_two_exchanges_is_no_picture() {
        let mock = Mock::start().await;
        mock.token_ok();
        // Blank row exchanges: the NASD answer carries the NYSE name too.
        mock.push(tr::US_INQUIRE_BALANCE_PATH, balance("IBM", "", "1"));
        mock.push(tr::US_INQUIRE_BALANCE_PATH, balance("IBM", "", "1"));
        mock.push(tr::US_INQUIRE_BALANCE_PATH, json(200, EMPTY));
        let mut client = us_client(&mock, "0");
        match client.inquire_balance().await {
            Err(KisError::Shape { reason, .. }) => {
                assert_eq!(reason, "IBM is listed under NASD and NYSE");
            }
            other => panic!("{other:?}"),
        }
        // A KR query on the US account never leaves.
        let pdno = Pdno::new("005930").expect("pdno");
        assert!(matches!(
            client.inquire_buying_power(&pdno, 70_000).await,
            Err(KisError::InvalidRequest { .. })
        ));
        assert!(mock.requests_to(tr::INQUIRE_PSBL_ORDER_PATH).is_empty());
    }

    #[tokio::test]
    async fn a_service_of_mixed_markets_is_refused() {
        let mock = Mock::start().await;
        let kr_client = client_for(&mock, "0", None);
        assert!(PaperService::spawn(kr_client, None, us_config()).is_err());
        let mut kr_config = us_config();
        kr_config.market = PaperMarket::Kr;
        assert!(PaperService::spawn(us_client(&mock, "0"), None, kr_config).is_err());
    }

    #[cfg(feature = "order")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_us_order_goes_to_the_overseas_path_and_a_kr_one_never_leaves() {
        use crate::net::service::SendAnswer;
        use crate::order::{CashOrder, OrderOutcome, OrderPrice, OrderSide, UsOrder};

        let mock = Mock::start().await;
        mock.token_ok();
        for _ in 0..3 {
            mock.push(tr::US_INQUIRE_BALANCE_PATH, json(200, EMPTY));
        }
        mock.push(tr::US_INQUIRE_PRESENT_BALANCE_PATH, json(200, PRESENT));
        mock.push(tr::US_INQUIRE_PSAMOUNT_PATH, json(200, POWER));
        mock.push(
            tr::US_ORDER_PATH,
            json(
                200,
                r#"{"rt_cd":"0","msg_cd":"APBK0013","msg1":"x","output":{"KRX_FWDG_ORD_ORGNO":"01790","ODNO":"0030135009","ORD_TMD":"093105"}}"#,
            ),
        );
        let service = Arc::new(
            PaperService::spawn(us_client(&mock, "1"), None, us_config()).expect("service"),
        );
        wait_for(&service, |s| s.account_cache().us_buying_power.is_some()).await;
        let order = UsOrder {
            exchange: OverseasExchange::Nasd,
            symbol: UsSymbol::new("AAPL").expect("symbol"),
            side: OrderSide::Buy,
            qty: 1,
            limit: KisDecimal::parse("100.00").expect("limit"),
        };
        let sending = service.clone();
        let answer =
            tokio::task::spawn_blocking(move || sending.submit_us(order, Duration::from_secs(10)))
                .await
                .expect("join");
        match answer {
            SendAnswer::Answered {
                answer: Ok(OrderOutcome::Accepted { odno, org_no, .. }),
                ..
            } => {
                assert_eq!(odno, "0030135009");
                assert_eq!(org_no.as_deref(), Some("01790"));
            }
            other => panic!("{other:?}"),
        }
        let sent = &mock.requests_to(tr::US_ORDER_PATH)[0];
        assert_eq!(
            sent.headers.get("tr_id").map(String::as_str),
            Some("VTTT1002U")
        );
        assert!(sent.body.contains(r#""OVRS_EXCG_CD":"NASD","PDNO":"AAPL""#));
        // A KR cash order on the US account is refused before it leaves.
        let kr = CashOrder {
            pdno: Pdno::new("005930").expect("pdno"),
            side: OrderSide::Buy,
            qty: 1,
            price: OrderPrice::Limit { won: 70_000 },
        };
        let sending = service.clone();
        let answer =
            tokio::task::spawn_blocking(move || sending.submit_cash(kr, Duration::from_secs(10)))
                .await
                .expect("join");
        assert!(
            matches!(answer, SendAnswer::Answered { answer: Err(_), .. }),
            "{answer:?}"
        );
        assert!(mock.requests_to(tr::ORDER_CASH_PATH).is_empty());
    }
}
