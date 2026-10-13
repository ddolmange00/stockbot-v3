//! The US index and sector axis (`live_axes._us_realtime_live` over
//! `stockbot/markets/us/sources/kis_us_realtime.py` `KisUsRealtimeProvider.get_index()` /
//! `get_sectors()`): the index ETFs (SPY, QQQ, DIA) and the eleven sector SPDRs read live through
//! the KIS overseas quotation TR [`US_QUOTE_TR`] — the desk's `us_market.index_live` /
//! `us_market.sectors_live` (`legacy_import::desk_projection` merges them).
//!
//! # One run
//!
//! A fresh process reads both axes every run, the index first: one call per symbol
//! (`AUTH=""`, `EXCD`, `SYMB`, in that order; the exchange is per symbol — QQQ on `NAS`, every
//! other one on `AMS`, as measured on 2026-07-22). A call that fails — a refusal (`rt_cd` not
//! `"0"`), a transport error, no token — is one failure; Python caught every exception there and
//! only counted it, so no exception name enters the value. A good body is one quote when:
//! 1. it is an object whose `output` is an object;
//! 2. `str(output.rsym or "").strip()` is empty (the check is skipped) or `"D" + EXCD + SYMB`
//!    (another instrument's answer is discarded);
//! 3. `last` (current) and `base` (previous close) are finite numbers by `_to_float`
//!    ([`finite_text`]: commas dropped, whitespace stripped, Python `float()`), both `> 0`
//!    (a wrong exchange answers `rt_cd "0"` with every field empty);
//! 4. `last` lies in the symbol's band `[lo, hi]` (another instrument's price).
//!
//! The change is derived from `last - base` (KIS `diff` is unsigned), rounded to 4, its percent
//! of `base` rounded to 2 (Python `round`); `current` and `prev_close` are the parsed floats as
//! they are. Any other body is one failure. An axis with at least one quote is observed now
//! ([`DeskContext::now_iso`] after its calls, as Python's `utc_now_iso()` per axis); an axis with
//! none is the blank `KIS 미국 시세 {n}종목 전부 사용 불가(실패 {n}건).`. Without a quote client
//! both axes are the credential-absent blank ([`us_realtime_blank`]).
//!
//! # Numbers
//!
//! The change percent overflows only for a subnormal previous close (`base` like `"1e-310"`;
//! KIS sends four decimals, so a real answer never does). Python carried that infinity into its
//! row and its store then refused the whole publish (`allow_nan=False`). JSON cannot carry it and
//! a bare `null` would hide it, so here that answer is one failure (its `change` would be the
//! whole price, as wrong) **and** the block's `blank_reason` names it
//! (`등락률 비유한 행 제외: {symbols} — …`: alone when other rows stand, after the counted
//! sentence when none does).
//! Python had no published value in that case, so there is nothing to keep parity with.
//!
//! # Not ported
//!
//! The process caches (the per-axis TTL and the provider's last good snapshot) never hit in a
//! one-shot run; the TTL is `clock::axis_due`'s. The `provider 조립 실패(…)` blank (the provider
//! could not be built) has no Rust counterpart: a client that cannot be built is no client.
//! The `조회 실패(…)` blank is unreachable (the provider fails soft per symbol).

use serde_json::{Map, Value, json};
use stock_stream::tape::QuoteApi;

use super::yahoo::finite_text;
use super::{DeskContext, PublicJson};
use crate::legacy_import::desk_projection::pyv::{float_value, str_or_empty};
use crate::legacy_import::py::{py_round, py_strip};

/// `kis_us_realtime.US_QUOTE_TR`: the overseas stock current-price TR.
pub const US_QUOTE_TR: &str = "HHDFS00000300";
/// `US_QUOTE_PATH`.
pub const US_QUOTE_PATH: &str = "/uapi/overseas-price/v1/quotations/price";
/// `US_MARKET_TAG`: every row and block says its market (the US colour convention).
pub const US_MARKET_TAG: &str = "US";

/// The blocks' `source`.
const SOURCE: &str = "kis";
/// `_us_realtime_live`'s blank without a quote client.
const KIS_ABSENT_REASON: &str = "KIS quote 자격증명 부재 — 실시간 미국 지수·섹터 조회 불가(us_market_brief 는 전일 종가 일 캐시)";

/// `UsSymbolSpec`: one symbol's call and its checks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsSymbolSpec {
    /// `SYMB`.
    pub symb: &'static str,
    /// `EXCD`: the exchange the symbol answers on (measured, module doc).
    pub excd: &'static str,
    /// The row's `label`.
    pub label: &'static str,
    /// `ref`: the 2026-07-22 measurement the band was made from (never used to judge).
    pub reference: f64,
    /// The band's lower end (`lo`, inclusive).
    pub lo: f64,
    /// The band's upper end (`hi`, inclusive).
    pub hi: f64,
}

/// `US_INDEX_SPECS`: the index ETFs, in call order.
pub const US_INDEX_SPECS: &[UsSymbolSpec] = &[
    UsSymbolSpec {
        symb: "SPY",
        excd: "AMS",
        label: "S&P500 (SPY)",
        reference: 748.00,
        lo: 290.0,
        hi: 1950.0,
    },
    UsSymbolSpec {
        symb: "QQQ",
        excd: "NAS",
        label: "나스닥100 (QQQ)",
        reference: 708.56,
        lo: 270.0,
        hi: 1850.0,
    },
    UsSymbolSpec {
        symb: "DIA",
        excd: "AMS",
        label: "다우존스 (DIA)",
        reference: 521.38,
        lo: 200.0,
        hi: 1360.0,
    },
];

/// `US_SECTOR_SPECS`: the eleven sector SPDRs, in call order.
pub const US_SECTOR_SPECS: &[UsSymbolSpec] = &[
    UsSymbolSpec {
        symb: "XLK",
        excd: "AMS",
        label: "기술",
        reference: 180.72,
        lo: 69.0,
        hi: 470.0,
    },
    UsSymbolSpec {
        symb: "XLF",
        excd: "AMS",
        label: "금융",
        reference: 56.04,
        lo: 21.0,
        hi: 146.0,
    },
    UsSymbolSpec {
        symb: "XLE",
        excd: "AMS",
        label: "에너지",
        reference: 58.50,
        lo: 22.0,
        hi: 152.0,
    },
    UsSymbolSpec {
        symb: "XLV",
        excd: "AMS",
        label: "헬스케어",
        reference: 160.25,
        lo: 61.0,
        hi: 417.0,
    },
    UsSymbolSpec {
        symb: "XLI",
        excd: "AMS",
        label: "산업재",
        reference: 178.66,
        lo: 68.0,
        hi: 465.0,
    },
    UsSymbolSpec {
        symb: "XLY",
        excd: "AMS",
        label: "경기소비",
        reference: 114.87,
        lo: 44.0,
        hi: 299.0,
    },
    UsSymbolSpec {
        symb: "XLP",
        excd: "AMS",
        label: "필수소비",
        reference: 84.75,
        lo: 32.0,
        hi: 220.0,
    },
    UsSymbolSpec {
        symb: "XLU",
        excd: "AMS",
        label: "유틸리티",
        reference: 44.95,
        lo: 17.0,
        hi: 117.0,
    },
    UsSymbolSpec {
        symb: "XLRE",
        excd: "AMS",
        label: "리츠",
        reference: 45.20,
        lo: 17.0,
        hi: 118.0,
    },
    UsSymbolSpec {
        symb: "XLB",
        excd: "AMS",
        label: "소재",
        reference: 49.97,
        lo: 19.0,
        hi: 130.0,
    },
    UsSymbolSpec {
        symb: "XLC",
        excd: "AMS",
        label: "커뮤니케이션",
        reference: 110.03,
        lo: 42.0,
        hi: 286.0,
    },
];

/// One axis' block without quotes (the `_us_realtime_blank` block).
fn quotes_blank(reason: &str) -> Value {
    json!({
        "rows": [],
        "fetched_at_utc": null,
        "source": SOURCE,
        "market": US_MARKET_TAG,
        "blank_reason": reason,
    })
}

/// `live_axes._us_realtime_blank(reason)`: both axes' blocks without quotes, saying why.
pub fn us_realtime_blank(reason: &str) -> Value {
    let blank = quotes_blank(reason);
    let mut section = Map::new();
    section.insert("index_live".to_owned(), blank.clone());
    section.insert("sectors_live".to_owned(), blank);
    Value::Object(section)
}

/// `_rsym_matches`: the answer names the instrument asked for, or names none (module doc, step 2).
fn rsym_matches(rsym: Option<&Value>, spec: &UsSymbolSpec) -> bool {
    let text = str_or_empty(rsym);
    let text = py_strip(&text);
    text.is_empty() || text == format!("D{}{}", spec.excd, spec.symb)
}

/// What one answer gave (module doc).
enum Answer {
    /// A quote's row.
    Row(Value),
    /// No quote: the call failed or `parse_us_quote` returned `None`.
    Failed,
    /// A quote whose change percent overflowed (module doc, "Numbers").
    Overflowed,
}

/// `parse_us_quote` and its `_us_quotes_section` row (module doc, steps 1–4 and "Numbers").
fn quote_row(payload: &Value, spec: &UsSymbolSpec) -> Answer {
    let Some(output) = payload
        .as_object()
        .and_then(|payload| payload.get("output"))
        .and_then(Value::as_object)
    else {
        return Answer::Failed;
    };
    if !rsym_matches(output.get("rsym"), spec) {
        return Answer::Failed;
    }
    let (Some(current), Some(prev_close)) = (
        finite_text(output.get("last")),
        finite_text(output.get("base")),
    ) else {
        return Answer::Failed;
    };
    if current <= 0.0 || prev_close <= 0.0 || !(spec.lo..=spec.hi).contains(&current) {
        return Answer::Failed;
    }
    let change = current - prev_close;
    let change_pct = change / prev_close * 100.0;
    if !change_pct.is_finite() {
        return Answer::Overflowed;
    }
    Answer::Row(json!({
        "symbol": spec.symb,
        "label": spec.label,
        "current": float_value(Some(current)),
        "prev_close": float_value(Some(prev_close)),
        "change": float_value(Some(py_round(change, 4))),
        "change_pct": float_value(Some(py_round(change_pct, 2))),
        "market": US_MARKET_TAG,
    }))
}

/// The sentence naming the symbols whose change percent overflowed (module doc, "Numbers").
fn overflow_reason(symbols: &[&str]) -> String {
    format!(
        "등락률 비유한 행 제외: {} — 전일 종가(base)가 0 에 가까워 change_pct 가 유한값이 아님.",
        symbols.join(", ")
    )
}

/// One axis' calls (`fetch_us_quotes`): the rows of the good answers, the number of failures and
/// the symbols whose change percent overflowed (counted among the failures).
async fn fetch_us_quotes<A: QuoteApi>(
    kis: &mut A,
    specs: &[UsSymbolSpec],
) -> (Vec<Value>, usize, Vec<&'static str>) {
    let mut rows = Vec::new();
    let mut failures = 0_usize;
    let mut overflowed = Vec::new();
    for spec in specs {
        let answer = kis
            .get(
                US_QUOTE_PATH,
                US_QUOTE_TR,
                &[("AUTH", ""), ("EXCD", spec.excd), ("SYMB", spec.symb)],
            )
            .await;
        match answer.map_or(Answer::Failed, |payload| quote_row(&payload, spec)) {
            Answer::Row(row) => rows.push(row),
            Answer::Failed => failures += 1,
            Answer::Overflowed => {
                failures += 1;
                overflowed.push(spec.symb);
            }
        }
    }
    (rows, failures, overflowed)
}

/// `live_axes._us_realtime_live` in a fresh process (module doc): `{"index_live": …,
/// "sectors_live": …}`, both axes read.
pub async fn us_realtime_live<H: PublicJson, A: QuoteApi>(ctx: &mut DeskContext<H, A>) -> Value {
    let mut section = Map::new();
    for (key, specs) in [
        ("index_live", US_INDEX_SPECS),
        ("sectors_live", US_SECTOR_SPECS),
    ] {
        // Judged before the first call; the client does not go away between the two axes.
        let Some(kis) = ctx.kis.as_mut() else {
            return us_realtime_blank(KIS_ABSENT_REASON);
        };
        let (rows, failures, overflowed) = fetch_us_quotes(kis, specs).await;
        let named = (!overflowed.is_empty()).then(|| overflow_reason(&overflowed));
        let block = if rows.is_empty() {
            let mut reason = format!(
                "KIS 미국 시세 {}종목 전부 사용 불가(실패 {failures}건).",
                specs.len()
            );
            if let Some(why) = named {
                reason.push(' ');
                reason.push_str(&why);
            }
            quotes_blank(&reason)
        } else {
            json!({
                "rows": Value::Array(rows),
                "fetched_at_utc": ctx.now_iso(),
                "source": SOURCE,
                "market": US_MARKET_TAG,
                "blank_reason": named,
            })
        };
        section.insert(key.to_owned(), block);
    }
    Value::Object(section)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use serde_json::json;
    use stock_stream::error::StreamError;
    use stock_stream::rest::RestStats;

    use super::super::clock::parse_iso;
    use super::super::testing::{FakeHttp, ScriptedKis, assert_json_eq, context};
    use super::*;

    /// The harness' fixed `utc_now` (microseconds kept, as `isoformat()` prints them).
    const NOW: &str = "2026-10-14T14:31:07.250000+00:00";

    /// The 14 calls of a run, as [`ScriptedKis`] keys, in the order the harness recorded them.
    const ALL_CALLS: [&str; 14] = [
        "HHDFS00000300||AMS|SPY",
        "HHDFS00000300||NAS|QQQ",
        "HHDFS00000300||AMS|DIA",
        "HHDFS00000300||AMS|XLK",
        "HHDFS00000300||AMS|XLF",
        "HHDFS00000300||AMS|XLE",
        "HHDFS00000300||AMS|XLV",
        "HHDFS00000300||AMS|XLI",
        "HHDFS00000300||AMS|XLY",
        "HHDFS00000300||AMS|XLP",
        "HHDFS00000300||AMS|XLU",
        "HHDFS00000300||AMS|XLRE",
        "HHDFS00000300||AMS|XLB",
        "HHDFS00000300||AMS|XLC",
    ];

    /// A [`ScriptedKis`] that also records the path and TR each call was sent to (the scripted
    /// client keys on the TR and the values only).
    struct PathKis {
        inner: ScriptedKis,
        sent: Vec<String>,
    }

    impl QuoteApi for PathKis {
        fn get(
            &mut self,
            path: &str,
            tr_id: &str,
            params: &[(&str, &str)],
        ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
            self.sent.push(format!("{path} {tr_id}"));
            self.inner.get(path, tr_id, params)
        }

        fn now_ns(&self) -> Result<i64, StreamError> {
            self.inner.now_ns()
        }

        fn stats(&self) -> RestStats {
            self.inner.stats()
        }
    }

    /// An `rt_cd "0"` envelope around `output` (the 2026-07-22 answers' envelope).
    fn body(output: Value) -> Value {
        json!({"output": output, "rt_cd": "0", "msg_cd": "MCA00000",
               "msg1": "정상처리 되었습니다."})
    }

    /// The harness' `quote(...)`: a full answer of the 2026-07-22 shape; `[sign, diff, rate]`
    /// are carried but never read.
    fn quote(
        excd: &str,
        symb: &str,
        last: &str,
        base: &str,
        [sign, diff, rate]: [&str; 3],
    ) -> Value {
        body(
            json!({"rsym": format!("D{excd}{symb}"), "zdiv": "4", "base": base,
                    "pvol": "1000000", "last": last, "sign": sign, "diff": diff, "rate": rate,
                    "tvol": "500000", "tamt": "90000000", "ordy": "매도불가"}),
        )
    }

    /// `test_kis_us_realtime._SPY_PAYLOAD`: the SPY@AMS answer of 2026-07-22, as received.
    fn spy() -> Value {
        json!({
            "output": {
                "rsym": "DAMSSPY", "zdiv": "4", "base": "742.0900", "pvol": "50422324",
                "last": "748.0000", "sign": "2", "diff": "5.9100", "rate": "+0.80",
                "tvol": "18318811", "tamt": "14070899428", "ordy": "매도불가"
            },
            "rt_cd": "0", "msg_cd": "MCA00000", "msg1": "정상처리 되었습니다."
        })
    }

    /// The key of the call for `symb` on `excd`.
    fn key(excd: &str, symb: &str) -> String {
        ScriptedKis::key(US_QUOTE_TR, &[("AUTH", ""), ("EXCD", excd), ("SYMB", symb)])
    }

    /// The harness' `INDEX_OK`.
    fn index_ok() -> Vec<(String, Value)> {
        vec![
            (key("AMS", "SPY"), spy()),
            (
                key("NAS", "QQQ"),
                quote(
                    "NAS",
                    "QQQ",
                    "708.5600",
                    "703.4100",
                    ["2", "5.1500", "+0.73"],
                ),
            ),
            (
                key("AMS", "DIA"),
                quote(
                    "AMS",
                    "DIA",
                    "521.3800",
                    "519.8800",
                    ["2", "1.5000", "+0.29"],
                ),
            ),
        ]
    }

    /// The harness' `SECTORS_OK`.
    fn sectors_ok() -> Vec<(String, Value)> {
        let up = |symb: &str, last: &str, base: &str, diff: &str, rate: &str| {
            (
                key("AMS", symb),
                quote("AMS", symb, last, base, ["2", diff, rate]),
            )
        };
        let down = |symb: &str, last: &str, base: &str, diff: &str, rate: &str| {
            (
                key("AMS", symb),
                quote("AMS", symb, last, base, ["5", diff, rate]),
            )
        };
        vec![
            up("XLK", "180.7190", "175.7100", "5.0090", "+2.85"),
            up("XLF", "56.0400", "55.8100", "0.2300", "+0.41"),
            down("XLE", "58.5000", "58.9200", "0.4200", "-0.71"),
            up("XLV", "160.2500", "159.1000", "1.1500", "+0.72"),
            up("XLI", "178.6600", "177.0300", "1.6300", "+0.92"),
            down("XLY", "114.8700", "115.6700", "0.8000", "-0.69"),
            up("XLP", "84.7500", "84.5100", "0.2400", "+0.28"),
            up("XLU", "44.9500", "44.8400", "0.1100", "+0.25"),
            // The 2026-07-22 XLRE@AMS shape: sign 5 (down), diff the absolute value.
            (
                key("AMS", "XLRE"),
                body(
                    json!({"rsym": "DAMSXLRE", "last": "45.2000", "base": "45.2300",
                            "diff": "0.0300", "sign": "5", "rate": "-0.07"}),
                ),
            ),
            up("XLB", "49.9700", "49.6200", "0.3500", "+0.71"),
            down("XLC", "110.0300", "110.8000", "0.7700", "-0.69"),
        ]
    }

    /// A scripted client answering `answers`; every other call is a refusal.
    fn kis(answers: Vec<(String, Value)>) -> ScriptedKis {
        ScriptedKis {
            answers: answers.into_iter().collect(),
            ..ScriptedKis::default()
        }
    }

    /// The calls a context's scripted client received.
    fn calls(ctx: &DeskContext<FakeHttp, ScriptedKis>) -> Vec<String> {
        ctx.kis
            .as_ref()
            .and_then(|kis| kis.calls.lock().ok().map(|calls| calls.clone()))
            .unwrap_or_default()
    }

    /// The axis over `answers` at [`NOW`].
    async fn run(answers: Vec<(String, Value)>) -> (Value, Vec<String>) {
        let mut ctx = context(FakeHttp::default(), Ok(kis(answers)), "unused".into(), NOW);
        let value = us_realtime_live(&mut ctx).await;
        (value, calls(&ctx))
    }

    /// The harness' sector rows when all eleven answered (cases `answered`, `refused_index`).
    fn answered_sector_rows() -> Value {
        json!([
            {"symbol": "XLK", "label": "기술", "current": 180.719, "prev_close": 175.71,
             "change": 5.009, "change_pct": 2.85, "market": "US"},
            {"symbol": "XLF", "label": "금융", "current": 56.04, "prev_close": 55.81,
             "change": 0.23, "change_pct": 0.41, "market": "US"},
            {"symbol": "XLE", "label": "에너지", "current": 58.5, "prev_close": 58.92,
             "change": -0.42, "change_pct": -0.71, "market": "US"},
            {"symbol": "XLV", "label": "헬스케어", "current": 160.25, "prev_close": 159.1,
             "change": 1.15, "change_pct": 0.72, "market": "US"},
            {"symbol": "XLI", "label": "산업재", "current": 178.66, "prev_close": 177.03,
             "change": 1.63, "change_pct": 0.92, "market": "US"},
            {"symbol": "XLY", "label": "경기소비", "current": 114.87, "prev_close": 115.67,
             "change": -0.8, "change_pct": -0.69, "market": "US"},
            {"symbol": "XLP", "label": "필수소비", "current": 84.75, "prev_close": 84.51,
             "change": 0.24, "change_pct": 0.28, "market": "US"},
            {"symbol": "XLU", "label": "유틸리티", "current": 44.95, "prev_close": 44.84,
             "change": 0.11, "change_pct": 0.25, "market": "US"},
            {"symbol": "XLRE", "label": "리츠", "current": 45.2, "prev_close": 45.23,
             "change": -0.03, "change_pct": -0.07, "market": "US"},
            {"symbol": "XLB", "label": "소재", "current": 49.97, "prev_close": 49.62,
             "change": 0.35, "change_pct": 0.71, "market": "US"},
            {"symbol": "XLC", "label": "커뮤니케이션", "current": 110.03, "prev_close": 110.8,
             "change": -0.77, "change_pct": -0.69, "market": "US"}
        ])
    }

    /// Harness case `answered`: all 14 symbols answered — the index and sector rows as Python
    /// projected them (floats, `last - base` changes rounded to 4 / 2, a down day negative
    /// although KIS `diff` is unsigned), both blocks observed at the run's instant; the 14 calls
    /// in Python's order, every one `HHDFS00000300` on the overseas quotation path (a path
    /// `KisRest::get` accepts).
    #[tokio::test]
    async fn index_and_sectors_answered_as_python_read_them() {
        let at = parse_iso(NOW).expect("a fixed instant");
        let mut answers = index_ok();
        answers.extend(sectors_ok());
        let mut ctx = DeskContext::new(
            FakeHttp::default(),
            Ok(PathKis {
                inner: kis(answers),
                sent: Vec::new(),
            }),
            (PathBuf::from("unused"), PathBuf::from("unused")),
            None,
            Arc::new(move || at),
        );
        assert_json_eq(
            &us_realtime_live(&mut ctx).await,
            &json!({
                "index_live": {
                    "rows": [
                        {"symbol": "SPY", "label": "S&P500 (SPY)", "current": 748.0,
                         "prev_close": 742.09, "change": 5.91, "change_pct": 0.8, "market": "US"},
                        {"symbol": "QQQ", "label": "나스닥100 (QQQ)", "current": 708.56,
                         "prev_close": 703.41, "change": 5.15, "change_pct": 0.73, "market": "US"},
                        {"symbol": "DIA", "label": "다우존스 (DIA)", "current": 521.38,
                         "prev_close": 519.88, "change": 1.5, "change_pct": 0.29, "market": "US"}
                    ],
                    "fetched_at_utc": "2026-10-14T14:31:07.250000+00:00", "source": "kis",
                    "market": "US", "blank_reason": null
                },
                "sectors_live": {
                    "rows": answered_sector_rows(),
                    "fetched_at_utc": "2026-10-14T14:31:07.250000+00:00", "source": "kis",
                    "market": "US", "blank_reason": null
                }
            }),
        );
        let client = ctx.kis.as_ref().expect("the client");
        let keys = client
            .inner
            .calls
            .lock()
            .map(|calls| calls.clone())
            .unwrap_or_default();
        assert_eq!(keys, ALL_CALLS);
        assert_eq!(client.sent.len(), 14);
        assert!(
            client
                .sent
                .iter()
                .all(|sent| sent == "/uapi/overseas-price/v1/quotations/price HHDFS00000300")
        );
    }

    /// Harness case `refused_index`: every index TR refused (Python: `KisApiError` rt_cd 1 and a
    /// `ReadTimeout`; here the scripted refusal) is the index blank counting the failures, no
    /// exception name; the sectors still answered. Case `refused_all`: both blanks, 3 and 11.
    #[tokio::test]
    async fn a_refused_tr_is_counted_never_named() {
        let (value, made) = run(sectors_ok()).await;
        assert_json_eq(
            &value,
            &json!({
                "index_live": {"rows": [], "fetched_at_utc": null, "source": "kis", "market": "US",
                               "blank_reason": "KIS 미국 시세 3종목 전부 사용 불가(실패 3건)."},
                "sectors_live": {
                    "rows": answered_sector_rows(),
                    "fetched_at_utc": "2026-10-14T14:31:07.250000+00:00", "source": "kis",
                    "market": "US", "blank_reason": null
                }
            }),
        );
        assert_eq!(made, ALL_CALLS);

        let (value, made) = run(Vec::new()).await;
        assert_json_eq(
            &value,
            &json!({
                "index_live": {"rows": [], "fetched_at_utc": null, "source": "kis", "market": "US",
                               "blank_reason": "KIS 미국 시세 3종목 전부 사용 불가(실패 3건)."},
                "sectors_live": {"rows": [], "fetched_at_utc": null, "source": "kis",
                                 "market": "US",
                                 "blank_reason": "KIS 미국 시세 11종목 전부 사용 불가(실패 11건)."}
            }),
        );
        assert_eq!(made, ALL_CALLS);
    }

    /// Harness case `partial`: a partial answer is an observed block of the good rows only —
    /// QQQ's wrong-exchange shape (`rt_cd "0"`, every field empty), DIA answering as SPY
    /// (`rsym` mismatch), SPY's price on XLK (out of band), XLE `last "0"`, XLV refused, an
    /// `output` that is `null`, a list or absent are failures; XLF without `rsym` is kept.
    #[tokio::test]
    async fn a_partial_answer_keeps_the_good_rows() {
        let ok = sectors_ok();
        let sector = |symb: &str| {
            ok.iter()
                .find(|(k, _)| *k == key("AMS", symb))
                .map(|(_, answer)| answer.clone())
                .expect("a recorded sector")
        };
        let answers = vec![
            (key("AMS", "SPY"), spy()),
            (
                key("NAS", "QQQ"),
                json!({"output": {"rsym": "", "last": "", "base": "", "diff": "", "sign": ""},
                       "rt_cd": "0", "msg1": "정상처리 되었습니다."}),
            ),
            (key("AMS", "DIA"), spy()),
            (
                key("AMS", "XLK"),
                body(json!({"rsym": "DAMSXLK", "last": "748.0000", "base": "742.0900"})),
            ),
            (
                key("AMS", "XLF"),
                body(json!({"last": "56.0400", "base": "55.8100"})),
            ),
            (
                key("AMS", "XLE"),
                body(json!({"rsym": "DAMSXLE", "last": "0", "base": "58.9200"})),
            ),
            (key("AMS", "XLI"), sector("XLI")),
            (key("AMS", "XLY"), body(Value::Null)),
            (key("AMS", "XLP"), body(json!([]))),
            (key("AMS", "XLU"), sector("XLU")),
            (key("AMS", "XLRE"), sector("XLRE")),
            // `dict(OK)`: the envelope without an `output`.
            (
                key("AMS", "XLB"),
                json!({"rt_cd": "0", "msg_cd": "MCA00000", "msg1": "정상처리 되었습니다."}),
            ),
            (key("AMS", "XLC"), sector("XLC")),
        ];
        let (value, made) = run(answers).await;
        assert_json_eq(
            &value,
            &json!({
                "index_live": {
                    "rows": [
                        {"symbol": "SPY", "label": "S&P500 (SPY)", "current": 748.0,
                         "prev_close": 742.09, "change": 5.91, "change_pct": 0.8, "market": "US"}
                    ],
                    "fetched_at_utc": "2026-10-14T14:31:07.250000+00:00", "source": "kis",
                    "market": "US", "blank_reason": null
                },
                "sectors_live": {
                    "rows": [
                        {"symbol": "XLF", "label": "금융", "current": 56.04, "prev_close": 55.81,
                         "change": 0.23, "change_pct": 0.41, "market": "US"},
                        {"symbol": "XLI", "label": "산업재", "current": 178.66,
                         "prev_close": 177.03, "change": 1.63, "change_pct": 0.92,
                         "market": "US"},
                        {"symbol": "XLU", "label": "유틸리티", "current": 44.95,
                         "prev_close": 44.84, "change": 0.11, "change_pct": 0.25,
                         "market": "US"},
                        {"symbol": "XLRE", "label": "리츠", "current": 45.2, "prev_close": 45.23,
                         "change": -0.03, "change_pct": -0.07, "market": "US"},
                        {"symbol": "XLC", "label": "커뮤니케이션", "current": 110.03,
                         "prev_close": 110.8, "change": -0.77, "change_pct": -0.69,
                         "market": "US"}
                    ],
                    "fetched_at_utc": "2026-10-14T14:31:07.250000+00:00", "source": "kis",
                    "market": "US", "blank_reason": null
                }
            }),
        );
        assert_eq!(made, ALL_CALLS);
    }

    /// Harness cases `odd` and `odd2`: Python's value rules on odd answers — `rsym` padded,
    /// `0` or blank skips the check, a list is its repr (a mismatch); `last`/`base` by
    /// `_to_float` (a JSON int is a float, a comma is dropped: `"742,09"` is 74209, `_` between
    /// digits, `1e2`, `+84.75`, `4.523e1`; `nan`, `-nan`, `inf`, `Infinity`, `True`, `None`, a
    /// list, a dict, `1__14.87`, absent refused); the band inclusive at both ends; a non-object
    /// body refused; a zero change `0.0`.
    #[tokio::test]
    async fn python_value_rules_on_odd_answers() {
        let at = |excd: &str, symb: &str, output: Value| (key(excd, symb), body(output));
        let odd = vec![
            at(
                "AMS",
                "SPY",
                json!({"rsym": "  DAMSSPY  ", "last": 748, "base": "742,09"}),
            ),
            at(
                "NAS",
                "QQQ",
                json!({"rsym": "DNASQQQ", "last": "nan", "base": "703.41"}),
            ),
            at(
                "AMS",
                "DIA",
                json!({"rsym": "DAMSDIA", "last": "521.38", "base": true}),
            ),
            at(
                "AMS",
                "XLK",
                json!({"rsym": "DAMSXLK", "last": " 1_80.5 ", "base": 175.71}),
            ),
            at(
                "AMS",
                "XLF",
                json!({"rsym": 0, "last": 56.04, "base": "55.81"}),
            ),
            at(
                "AMS",
                "XLE",
                json!({"rsym": "   ", "last": "58.5", "base": "58.92"}),
            ),
            at(
                "AMS",
                "XLV",
                json!({"rsym": "DAMSXLV", "last": "inf", "base": "159.1"}),
            ),
            at(
                "AMS",
                "XLI",
                json!({"rsym": "DAMSXLI", "last": "1e2", "base": "177.03"}),
            ),
            at(
                "AMS",
                "XLY",
                json!({"rsym": "DAMSXLY", "last": "114.87", "base": "-1"}),
            ),
            at(
                "AMS",
                "XLP",
                json!({"rsym": "DAMSXLP", "last": "84.75", "base": "84.75"}),
            ),
            at(
                "AMS",
                "XLU",
                json!({"rsym": "DAMSXLU", "last": "117", "base": "116.9999"}),
            ),
            at(
                "AMS",
                "XLRE",
                json!({"rsym": "DAMSXLRE", "last": "17.0", "base": "17.5"}),
            ),
            at(
                "AMS",
                "XLB",
                json!({"rsym": "DAMSXLB", "last": "16.99", "base": "17.2"}),
            ),
            at(
                "AMS",
                "XLC",
                json!({"rsym": "DNASXLC", "last": "110.03", "base": "110.8"}),
            ),
        ];
        let (value, made) = run(odd).await;
        assert_json_eq(
            &value,
            &json!({
                "index_live": {
                    "rows": [
                        {"symbol": "SPY", "label": "S&P500 (SPY)", "current": 748.0,
                         "prev_close": 74209.0, "change": -73461.0, "change_pct": -98.99,
                         "market": "US"}
                    ],
                    "fetched_at_utc": "2026-10-14T14:31:07.250000+00:00", "source": "kis",
                    "market": "US", "blank_reason": null
                },
                "sectors_live": {
                    "rows": [
                        {"symbol": "XLK", "label": "기술", "current": 180.5, "prev_close": 175.71,
                         "change": 4.79, "change_pct": 2.73, "market": "US"},
                        {"symbol": "XLF", "label": "금융", "current": 56.04, "prev_close": 55.81,
                         "change": 0.23, "change_pct": 0.41, "market": "US"},
                        {"symbol": "XLE", "label": "에너지", "current": 58.5, "prev_close": 58.92,
                         "change": -0.42, "change_pct": -0.71, "market": "US"},
                        {"symbol": "XLI", "label": "산업재", "current": 100.0,
                         "prev_close": 177.03, "change": -77.03, "change_pct": -43.51,
                         "market": "US"},
                        {"symbol": "XLP", "label": "필수소비", "current": 84.75,
                         "prev_close": 84.75, "change": 0.0, "change_pct": 0.0, "market": "US"},
                        {"symbol": "XLU", "label": "유틸리티", "current": 117.0,
                         "prev_close": 116.9999, "change": 0.0001, "change_pct": 0.0,
                         "market": "US"},
                        {"symbol": "XLRE", "label": "리츠", "current": 17.0, "prev_close": 17.5,
                         "change": -0.5, "change_pct": -2.86, "market": "US"}
                    ],
                    "fetched_at_utc": "2026-10-14T14:31:07.250000+00:00", "source": "kis",
                    "market": "US", "blank_reason": null
                }
            }),
        );
        assert_eq!(made, ALL_CALLS);

        let odd2 = vec![
            at(
                "AMS",
                "SPY",
                json!({"rsym": ["DAMSSPY"], "last": "748", "base": "742"}),
            ),
            at(
                "NAS",
                "QQQ",
                json!({"rsym": "DNASQQQ", "last": [708.56], "base": "703.41"}),
            ),
            at(
                "AMS",
                "DIA",
                json!({"rsym": "DAMSDIA", "last": "521.38", "base": {"v": 1}}),
            ),
            (key("AMS", "XLK"), json!("not a dict")),
            (key("AMS", "XLF"), json!([1, 2])),
            at(
                "AMS",
                "XLE",
                json!({"rsym": "DAMSXLE", "last": "58.5000", "base": "  58.92  "}),
            ),
            at(
                "AMS",
                "XLV",
                json!({"rsym": "DAMSXLV", "last": "-nan", "base": "159.1"}),
            ),
            at(
                "AMS",
                "XLI",
                json!({"rsym": "DAMSXLI", "last": "1,78.66", "base": "177.03"}),
            ),
            at(
                "AMS",
                "XLY",
                json!({"rsym": "DAMSXLY", "last": "1__14.87", "base": "115"}),
            ),
            at(
                "AMS",
                "XLP",
                json!({"rsym": "DAMSXLP", "last": "+84.75", "base": "84.51"}),
            ),
            at(
                "AMS",
                "XLU",
                json!({"rsym": "DAMSXLU", "last": "44.95", "base": "Infinity"}),
            ),
            at(
                "AMS",
                "XLRE",
                json!({"rsym": "DAMSXLRE", "last": "45.2", "base": "4.523e1"}),
            ),
            at(
                "AMS",
                "XLB",
                json!({"rsym": "DAMSXLB", "last": "49.97", "base": null}),
            ),
            at("AMS", "XLC", json!({"rsym": "DAMSXLC", "last": "110.03"})),
        ];
        let (value, made) = run(odd2).await;
        assert_json_eq(
            &value,
            &json!({
                "index_live": {"rows": [], "fetched_at_utc": null, "source": "kis", "market": "US",
                               "blank_reason": "KIS 미국 시세 3종목 전부 사용 불가(실패 3건)."},
                "sectors_live": {
                    "rows": [
                        {"symbol": "XLE", "label": "에너지", "current": 58.5, "prev_close": 58.92,
                         "change": -0.42, "change_pct": -0.71, "market": "US"},
                        {"symbol": "XLI", "label": "산업재", "current": 178.66,
                         "prev_close": 177.03, "change": 1.63, "change_pct": 0.92,
                         "market": "US"},
                        {"symbol": "XLP", "label": "필수소비", "current": 84.75,
                         "prev_close": 84.51, "change": 0.24, "change_pct": 0.28,
                         "market": "US"},
                        {"symbol": "XLRE", "label": "리츠", "current": 45.2, "prev_close": 45.23,
                         "change": -0.03, "change_pct": -0.07, "market": "US"}
                    ],
                    "fetched_at_utc": "2026-10-14T14:31:07.250000+00:00", "source": "kis",
                    "market": "US", "blank_reason": null
                }
            }),
        );
        assert_eq!(made, ALL_CALLS);
    }

    /// Harness case `kis_absent`: without a quote client both blocks are Python's
    /// credential-absent blank, whatever the reason the client is missing; nothing is called.
    #[tokio::test]
    async fn without_a_quote_client_the_credential_blank() {
        let mut ctx = context(
            FakeHttp::default(),
            Err("quote credentials not configured (--env-file not given)".into()),
            "unused".into(),
            NOW,
        );
        let reason = "KIS quote 자격증명 부재 — 실시간 미국 지수·섹터 조회 불가(us_market_brief 는 전일 종가 일 캐시)";
        let expected = json!({
            "index_live": {"rows": [], "fetched_at_utc": null, "source": "kis", "market": "US",
                           "blank_reason": reason},
            "sectors_live": {"rows": [], "fetched_at_utc": null, "source": "kis", "market": "US",
                             "blank_reason": reason}
        });
        assert_json_eq(&us_realtime_live(&mut ctx).await, &expected);
        assert_json_eq(&us_realtime_blank(reason), &expected);
        let made = ctx.http.calls.lock().map(|c| c.clone()).unwrap_or_default();
        assert!(made.is_empty());
    }

    /// A subnormal previous close (`"1e-310"`) overflows the change percent: Python put `inf`
    /// in the row and its store refused the whole publish (harness case `nonfinite`); here that
    /// answer is one failure, the other rows stand and the block's reason names the symbol
    /// (module doc, "Numbers") — never a bare `null`. With XLI and XLC the only sectors answered
    /// (both overflowing), the counted blank names them too, in call order.
    #[tokio::test]
    async fn an_overflowed_change_is_named_not_a_null() {
        let tiny = |symb: &str, last: &str| {
            body(json!({"rsym": format!("DAMS{symb}"), "last": last, "base": "1e-310"}))
        };
        let mut answers = index_ok();
        answers.extend(sectors_ok());
        for (k, answer) in &mut answers {
            if *k == key("AMS", "XLI") {
                *answer = tiny("XLI", "178.66");
            }
        }
        let (value, _) = run(answers).await;
        let sectors = value["sectors_live"]["rows"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let symbols: Vec<&str> = sectors
            .iter()
            .filter_map(|row| row["symbol"].as_str())
            .collect();
        assert_eq!(
            symbols,
            [
                "XLK", "XLF", "XLE", "XLV", "XLY", "XLP", "XLU", "XLRE", "XLB", "XLC"
            ]
        );
        assert!(sectors.iter().all(|row| row["change_pct"].is_f64()));
        assert_eq!(
            value["sectors_live"]["fetched_at_utc"],
            "2026-10-14T14:31:07.250000+00:00"
        );
        assert_eq!(
            value["sectors_live"]["blank_reason"],
            "등락률 비유한 행 제외: XLI — 전일 종가(base)가 0 에 가까워 change_pct 가 유한값이 아님."
        );
        assert_eq!(value["index_live"]["blank_reason"], Value::Null);

        let mut only = index_ok();
        only.push((key("AMS", "XLC"), tiny("XLC", "110.03")));
        only.push((key("AMS", "XLI"), tiny("XLI", "178.66")));
        let (value, _) = run(only).await;
        assert_json_eq(
            &value["sectors_live"],
            &json!({"rows": [], "fetched_at_utc": null, "source": "kis", "market": "US",
                    "blank_reason": "KIS 미국 시세 11종목 전부 사용 불가(실패 11건). 등락률 비유한 행 제외: XLI, XLC — 전일 종가(base)가 0 에 가까워 change_pct 가 유한값이 아님."}),
        );
    }

    /// The symbol contract (`test_symbol_specs_declare_verified_excd`,
    /// `test_sector_specs_cover_all_eleven_spdr`, `test_expected_band_contains_its_own_reference_value`):
    /// QQQ alone on `NAS`, the eleven SPDRs, every band holding its own measurement.
    #[test]
    fn the_symbol_contract() {
        let symbols: Vec<&str> = US_INDEX_SPECS.iter().map(|spec| spec.symb).collect();
        assert_eq!(symbols, ["SPY", "QQQ", "DIA"]);
        let symbols: Vec<&str> = US_SECTOR_SPECS.iter().map(|spec| spec.symb).collect();
        assert_eq!(
            symbols,
            [
                "XLK", "XLF", "XLE", "XLV", "XLI", "XLY", "XLP", "XLU", "XLRE", "XLB", "XLC"
            ]
        );
        for spec in US_INDEX_SPECS.iter().chain(US_SECTOR_SPECS) {
            let excd = if spec.symb == "QQQ" { "NAS" } else { "AMS" };
            assert_eq!(spec.excd, excd, "{}", spec.symb);
            assert!(
                spec.lo < spec.reference && spec.reference < spec.hi,
                "{}",
                spec.symb
            );
        }
    }
}
