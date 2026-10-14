//! Test seams of the desk axes: recorded public answers and a scripted KIS client, so every axis
//! is checked against the Python axis' output on the same recorded bodies (no network).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::Value;
use stock_stream::error::StreamError;
use stock_stream::public_http::PublicHttpError;
use stock_stream::rest::RestStats;
use stock_stream::tape::QuoteApi;

use super::{DeskContext, PublicJson};

/// Recorded public answers by URL (the query ignored): a body, or the failure's exception name.
#[derive(Clone, Debug, Default)]
pub struct FakeHttp {
    /// URL → answer.
    pub answers: BTreeMap<String, Result<Value, &'static str>>,
    /// URL → POST body → answer (Hyperliquid's info endpoint is one URL).
    pub posts: BTreeMap<(String, String), Result<Value, &'static str>>,
    /// URL → text body (feeds), or the failure's exception name.
    pub texts: BTreeMap<String, Result<String, &'static str>>,
    /// `url?name=value` → a keyed call's answer, matched on the call's parameters in order before
    /// [`FakeHttp::answers`] (one URL answering per symbol or query: Naver, DART, Finnhub).
    pub by_query: BTreeMap<String, Result<Value, &'static str>>,
    /// URL → a keyed binary answer (the DART `corpCode.xml` ZIP), or the failure's exception name.
    pub bytes: BTreeMap<String, Result<Vec<u8>, &'static str>>,
    /// Every call made, `GET url?query` / `POST url body`.
    pub calls: Arc<Mutex<Vec<String>>>,
}

impl FakeHttp {
    fn answer(
        found: Option<&Result<Value, &'static str>>,
        what: &str,
    ) -> Result<Value, PublicHttpError> {
        match found {
            Some(Ok(body)) => Ok(body.clone()),
            Some(Err(kind)) => Err(PublicHttpError {
                kind,
                detail: what.to_owned(),
            }),
            None => Err(PublicHttpError {
                kind: "ConnectError",
                detail: format!("no recorded answer for {what}"),
            }),
        }
    }
}

impl PublicJson for FakeHttp {
    fn get_json(
        &self,
        url: &str,
        params: &[(&str, &str)],
        _timeout: Duration,
    ) -> impl std::future::Future<Output = Result<Value, PublicHttpError>> + Send {
        let query: Vec<String> = params.iter().map(|(k, v)| format!("{k}={v}")).collect();
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(format!("GET {url}?{}", query.join("&")));
        }
        let answer = Self::answer(self.answers.get(url), url);
        async move { answer }
    }

    fn post_json(
        &self,
        url: &str,
        body: &Value,
        _timeout: Duration,
    ) -> impl std::future::Future<Output = Result<Value, PublicHttpError>> + Send {
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(format!("POST {url} {body}"));
        }
        let answer = Self::answer(
            self.posts.get(&(url.to_owned(), body.to_string())),
            &format!("{url} {body}"),
        );
        async move { answer }
    }

    fn get_text(
        &self,
        url: &str,
        params: &[(&str, &str)],
        _timeout: Duration,
    ) -> impl std::future::Future<Output = Result<String, PublicHttpError>> + Send {
        let query: Vec<String> = params.iter().map(|(k, v)| format!("{k}={v}")).collect();
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(format!("TEXT {url}?{}", query.join("&")));
        }
        let answer = match self.texts.get(url) {
            Some(Ok(body)) => Ok(body.clone()),
            Some(Err(kind)) => Err(PublicHttpError {
                kind,
                detail: url.to_owned(),
            }),
            None => Err(PublicHttpError {
                kind: "ConnectError",
                detail: format!("no recorded text for {url}"),
            }),
        };
        async move { answer }
    }

    /// A keyed call answers by URL as [`PublicJson::get_json`]; the recorded call names the
    /// query keys and the header names only (a test can assert no key value is ever echoed).
    fn get_json_keyed(
        &self,
        url: &str,
        params: &[(&str, &str)],
        headers: &[(&str, &str)],
        _timeout: Duration,
    ) -> impl std::future::Future<Output = Result<Value, PublicHttpError>> + Send {
        let keys: Vec<&str> = params.iter().map(|(k, _)| *k).collect();
        let names: Vec<&str> = headers.iter().map(|(k, _)| *k).collect();
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(format!(
                "KEYED {url}?{} [{}]",
                keys.join("&"),
                names.join(",")
            ));
        }
        let found = params
            .iter()
            .find_map(|(name, value)| self.by_query.get(&format!("{url}?{name}={value}")))
            .or_else(|| self.answers.get(url));
        let answer = Self::answer(found, url);
        async move { answer }
    }

    /// A keyed binary call answers from [`FakeHttp::bytes`]; recorded as `BYTES url?keys`.
    fn get_bytes_keyed(
        &self,
        url: &str,
        params: &[(&str, &str)],
        _timeout: Duration,
    ) -> impl std::future::Future<Output = Result<Vec<u8>, PublicHttpError>> + Send {
        let keys: Vec<&str> = params.iter().map(|(k, _)| *k).collect();
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(format!("BYTES {url}?{}", keys.join("&")));
        }
        let answer = match self.bytes.get(url) {
            Some(Ok(body)) => Ok(body.clone()),
            Some(Err(kind)) => Err(PublicHttpError {
                kind,
                detail: url.to_owned(),
            }),
            None => Err(PublicHttpError {
                kind: "ConnectError",
                detail: format!("no recorded bytes for {url}"),
            }),
        };
        async move { answer }
    }
}

/// A KIS client answering recorded bodies by `tr_id` and the params' values joined with `|`
/// (`"FHPUP02140000|U|0001"`); anything else is a provider refusal.
#[derive(Clone, Debug, Default)]
pub struct ScriptedKis {
    /// key → `rt_cd == "0"` body.
    pub answers: BTreeMap<String, Value>,
    /// Every call made, as its key.
    pub calls: Arc<Mutex<Vec<String>>>,
}

impl ScriptedKis {
    /// The key of a call.
    pub fn key(tr_id: &str, params: &[(&str, &str)]) -> String {
        let mut key = tr_id.to_owned();
        for (_, value) in params {
            key.push('|');
            key.push_str(value);
        }
        key
    }
}

impl QuoteApi for ScriptedKis {
    fn get(
        &mut self,
        _path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
        let key = Self::key(tr_id, params);
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(key.clone());
        }
        let answer = self.answers.get(&key).cloned().ok_or(StreamError::Config {
            field: "scripted_kis",
            reason: format!("no recorded answer for {key}"),
        });
        async move { answer }
    }

    fn now_ns(&self) -> Result<i64, StreamError> {
        Ok(0)
    }

    fn stats(&self) -> RestStats {
        RestStats::default()
    }
}

/// A context over `http` and `kis` at the fixed instant `now` (ISO-8601), its state directory
/// `state_dir` (the observe directory `<state_dir>/../observe`, read by the night axis only).
pub fn context(
    http: FakeHttp,
    kis: Result<ScriptedKis, String>,
    state_dir: PathBuf,
    now: &str,
) -> DeskContext<FakeHttp, ScriptedKis> {
    let observe_dir = state_dir
        .parent()
        .map_or_else(|| PathBuf::from("observe"), |root| root.join("observe"));
    context_in(http, kis, (state_dir, observe_dir), now)
}

/// [`context`] with both directories named (`(state_dir, observe_dir)`).
pub fn context_in(
    http: FakeHttp,
    kis: Result<ScriptedKis, String>,
    dirs: (PathBuf, PathBuf),
    now: &str,
) -> DeskContext<FakeHttp, ScriptedKis> {
    let at: DateTime<Utc> = super::clock::parse_iso(now).expect("a fixed instant");
    DeskContext::new(
        http,
        kis,
        dirs,
        stock_data::calendar::UsRuleCalendar::nyse("desk-test").ok(),
        Arc::new(move || at),
    )
}

/// Producer keys holding `pairs`, read from a temporary env file as the CLI reads them
/// ([`super::producer::ProducerKeys::read`]); fake values only.
pub fn producer_keys(pairs: &[(&str, &str)]) -> super::producer::ProducerKeys {
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "stock-host-desk-producer-{}-{}.env",
        std::process::id(),
        SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let text: String = pairs
        .iter()
        .map(|(name, value)| format!("{name}={value}\n"))
        .collect();
    std::fs::write(&path, text).expect("a producer env file");
    let keys = super::producer::ProducerKeys::read(&path);
    let _ = std::fs::remove_file(&path);
    keys
}

/// A fresh directory path below the temporary directory (not created).
pub fn scratch_dir(tag: &str) -> PathBuf {
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "stock-host-desk-{tag}-{}-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ))
}

/// `actual` equals `expected` as JSON values; on a difference, both printed.
pub fn assert_json_eq(actual: &Value, expected: &Value) {
    assert!(
        actual == expected,
        "actual:\n{}\nexpected:\n{}",
        serde_json::to_string_pretty(actual).unwrap_or_default(),
        serde_json::to_string_pretty(expected).unwrap_or_default()
    );
}
