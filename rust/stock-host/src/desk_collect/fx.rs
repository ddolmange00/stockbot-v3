//! USD/KRW (`fx_live`) and the overseas index levels the night axis reads (VIX), from KIS
//! 해외지수분봉조회 `FHKST03030200` ([`overseas_index`]) through the account-less quote client.
//!
//! It replaces the Yahoo chart reads (`KRW=X`, `^VIX`): Yahoo's Terms of Service §4 item 9 forbid
//! automated collection (lead decision 2026-10-18). Whether the TR answers `X`/`FX@KRW` and
//! `N`/`VIX`, and in which clock its minute bars are dated, is confirmed by one quote-key read at
//! install; until then the newest bar's date and time are published as the source wrote them
//! (`bar_date`, `bar_time`) and never turned into an instant — `market_time_utc` stays blank and
//! says why.
//!
//! A read has three ways to come back without a quote ([`ReadFailure`]): no KIS client in this
//! run, a failed call, an answer without a positive current value. Each names what was asked
//! (TR, division, code); `fx_live` publishes the first two as `UNAVAILABLE`, the third as `EMPTY`.

use serde_json::{Value, json};
use stock_stream::overseas_index::{self, IndexQuote};
use stock_stream::tape::QuoteApi;

use super::DeskContext;
use super::kr_index::kis_error_name;
use crate::legacy_import::desk_projection::pyv::float_value;
use crate::legacy_import::py::py_round;

/// `live_axes._FX_TTL_SEC`.
pub const FX_TTL_SECS: f64 = 90.0;
/// `fx_live`'s `source`: the TR, the division and the code asked.
pub const FX_SOURCE: &str = "kis:FHKST03030200:X:FX@KRW";
/// Why an observed `fx_live` carries no `market_time_utc`.
const MARKET_TIME_BLANK: &str =
    "KIS 분봉 시각의 시간대 미확인 — 설치 때 키 1회 읽기로 확인 전에는 시각으로 쓰지 않음";

/// `night_market._to_float` → `_finite`: `str(value).replace(",", "").strip()` parsed by
/// `float()`, kept when finite. A JSON number is itself; a `bool` is refused (`float("True")`
/// fails); `null` is none.
pub fn finite_text(value: Option<&Value>) -> Option<f64> {
    let number = match value? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => {
            let cleaned = text.replace(',', "");
            crate::legacy_import::desk_projection::pyv::float_py(Some(&Value::String(cleaned)))
        }
        _ => None,
    }?;
    number.is_finite().then_some(number)
}

/// Why one overseas index read has no quote (module doc); each carries its sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadFailure {
    /// No KIS quote client in this run.
    NoClient(String),
    /// The call failed.
    CallFailed(String),
    /// The answer stated no positive current value.
    NoValue(String),
}

impl ReadFailure {
    /// The sentence that stands for the missing value.
    pub fn reason(&self) -> &str {
        match self {
            ReadFailure::NoClient(reason)
            | ReadFailure::CallFailed(reason)
            | ReadFailure::NoValue(reason) => reason,
        }
    }

    /// The `fx_live` status of this failure: `EMPTY` for an answer without a value, else
    /// `UNAVAILABLE`.
    pub fn status(&self) -> &'static str {
        match self {
            ReadFailure::NoValue(_) => "EMPTY",
            ReadFailure::NoClient(_) | ReadFailure::CallFailed(_) => "UNAVAILABLE",
        }
    }
}

/// One `FHKST03030200` read of `division` / `code` ([`overseas_index::INDEX`] or
/// [`overseas_index::FX`]) through `ctx.kis`.
///
/// # Errors
///
/// No client, a failed call, or an answer without a positive current value ([`ReadFailure`]).
pub async fn read_index<H, A: QuoteApi>(
    ctx: &mut DeskContext<H, A>,
    division: &str,
    code: &str,
) -> Result<IndexQuote, ReadFailure> {
    let asked = format!("{}({division}/{code})", overseas_index::TR_ID);
    let Some(kis) = ctx.kis.as_mut() else {
        return Err(ReadFailure::NoClient(format!(
            "KIS quote 자격증명 부재 — 해외지수분봉 {asked} 조회 불가."
        )));
    };
    let body = kis
        .get(
            overseas_index::PATH,
            overseas_index::TR_ID,
            &overseas_index::params(division, code),
        )
        .await
        .map_err(|error| {
            ReadFailure::CallFailed(format!(
                "KIS 해외지수분봉 {asked} 조회 실패({}).",
                kis_error_name(&error)
            ))
        })?;
    overseas_index::parse(&body).ok_or_else(|| {
        ReadFailure::NoValue(format!(
            "KIS 해외지수분봉 {asked} 응답에 양수 현재가(ovrs_nmix_prpr) 없음."
        ))
    })
}

/// USD/KRW: [`read_index`] of [`overseas_index::FX`] / [`overseas_index::USDKRW_CODE`].
///
/// # Errors
///
/// As [`read_index`].
pub async fn read_usdkrw<H, A: QuoteApi>(
    ctx: &mut DeskContext<H, A>,
) -> Result<IndexQuote, ReadFailure> {
    read_index(ctx, overseas_index::FX, overseas_index::USDKRW_CODE).await
}

/// `live_axes._fx_blank`: no rate, `reason` and `status` say why.
pub fn fx_blank(reason: &str, status: &str) -> Value {
    json!({
        "schema": "fx_live.v1",
        "status": status,
        "symbol": overseas_index::USDKRW_CODE,
        "usdkrw": null,
        "prev_close": null,
        "change": null,
        "change_pct": null,
        "market_time_utc": null,
        "market_time_blank_reason": null,
        "bar_date": null,
        "bar_time": null,
        "fetched_at_utc": null,
        "source": FX_SOURCE,
        "blank_reason": reason,
    })
}

/// `live_axes._fx_live`: USD/KRW, its previous close and the change, or why not (module doc).
/// The change is against the source's previous close (`ovrs_nmix_prdy_clpr`), rounded as before
/// (change 4, percent 2); the newest bar's date and time are kept as written.
pub async fn fx_live<H, A: QuoteApi>(ctx: &mut DeskContext<H, A>) -> Value {
    let quote = match read_usdkrw(ctx).await {
        Ok(quote) => quote,
        Err(failure) => return fx_blank(failure.reason(), failure.status()),
    };
    let rate = quote.price;
    // `overseas_index::parse` keeps only a positive previous close.
    let prev = quote.prev_close;
    let change = prev.map(|prev| py_round(rate - prev, 4));
    let change_pct = prev.map(|prev| py_round((rate - prev) / prev * 100.0, 2));
    json!({
        "schema": "fx_live.v1",
        "status": "OBSERVED",
        "symbol": overseas_index::USDKRW_CODE,
        "usdkrw": float_value(Some(rate)),
        "prev_close": float_value(prev),
        "change": float_value(change),
        "change_pct": float_value(change_pct),
        "market_time_utc": null,
        "market_time_blank_reason": MARKET_TIME_BLANK,
        "bar_date": quote.bar_date,
        "bar_time": quote.bar_time,
        "fetched_at_utc": ctx.now_iso(),
        "source": FX_SOURCE,
        "blank_reason": if prev.is_some() {
            Value::Null
        } else {
            json!("전일 종가 없음 — 원천이 ovrs_nmix_prdy_clpr 를 싣지 않음(등락 미표기).")
        },
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::testing::{FakeHttp, ScriptedKis, assert_json_eq, context};
    use super::*;

    const NOW: &str = "2026-10-14T00:00:30+00:00";
    const FX_KEY: &str = "FHKST03030200|X|FX@KRW|0|N";

    fn kis_answering(body: Value) -> ScriptedKis {
        let mut kis = ScriptedKis::default();
        kis.answers.insert(FX_KEY.to_owned(), body);
        kis
    }

    fn calls(kis: &ScriptedKis) -> Vec<String> {
        kis.calls
            .lock()
            .map(|calls| calls.clone())
            .unwrap_or_default()
    }

    /// The source names the TR, the division and the code asked, and the request is the one
    /// `ScriptedKis` keys.
    #[test]
    fn the_source_names_what_is_asked() {
        assert_eq!(
            FX_SOURCE,
            format!(
                "kis:{}:{}:{}",
                overseas_index::TR_ID,
                overseas_index::FX,
                overseas_index::USDKRW_CODE
            )
        );
        assert_eq!(
            ScriptedKis::key(
                overseas_index::TR_ID,
                &overseas_index::params(overseas_index::FX, overseas_index::USDKRW_CODE)
            ),
            FX_KEY
        );
    }

    /// An answering KIS: the rate, its previous close and the change (rounded as before), the
    /// newest bar as written, no `market_time_utc` (its clock unconfirmed); without a previous
    /// close the rate stands and the change is blank with its reason.
    #[tokio::test]
    async fn an_answering_kis_is_the_observed_rate() {
        let kis = kis_answering(json!({
            "rt_cd": "0",
            "output1": {"ovrs_nmix_prpr": "1426.719970703125", "ovrs_nmix_prdy_clpr": "1421.5",
                        "prdy_ctrt": "0.37", "hts_kor_isnm": "원달러"},
            "output2": [{"stck_bsop_date": "20261014", "stck_cntg_hour": "090000"},
                        {"stck_bsop_date": "20261014", "stck_cntg_hour": "085900"}]
        }));
        let mut ctx = context(FakeHttp::default(), Ok(kis.clone()), "unused".into(), NOW);
        assert_json_eq(
            &fx_live(&mut ctx).await,
            &json!({"schema": "fx_live.v1", "status": "OBSERVED", "symbol": "FX@KRW",
                    "usdkrw": 1426.719970703125, "prev_close": 1421.5, "change": 5.22,
                    "change_pct": 0.37, "market_time_utc": null,
                    "market_time_blank_reason": MARKET_TIME_BLANK,
                    "bar_date": "20261014", "bar_time": "090000",
                    "fetched_at_utc": NOW, "source": "kis:FHKST03030200:X:FX@KRW",
                    "blank_reason": null}),
        );
        assert_eq!(calls(&kis), vec![FX_KEY]);

        let bare = kis_answering(json!({"rt_cd": "0", "output1": {"ovrs_nmix_prpr": "1426.7"}}));
        let mut ctx = context(FakeHttp::default(), Ok(bare), "unused".into(), NOW);
        assert_json_eq(
            &fx_live(&mut ctx).await,
            &json!({"schema": "fx_live.v1", "status": "OBSERVED", "symbol": "FX@KRW",
                    "usdkrw": 1426.7, "prev_close": null, "change": null, "change_pct": null,
                    "market_time_utc": null, "market_time_blank_reason": MARKET_TIME_BLANK,
                    "bar_date": null, "bar_time": null, "fetched_at_utc": NOW,
                    "source": "kis:FHKST03030200:X:FX@KRW",
                    "blank_reason": "전일 종가 없음 — 원천이 ovrs_nmix_prdy_clpr 를 싣지 않음(등락 미표기)."}),
        );
    }

    /// No KIS client and a refused call are `UNAVAILABLE`; an answer without a positive current
    /// value is `EMPTY` — each sentence names the TR, the division and the code.
    #[tokio::test]
    async fn without_a_rate_the_blank_says_why() {
        let mut ctx = context(
            FakeHttp::default(),
            Err("quote credentials not configured (--env-file not given)".into()),
            "unused".into(),
            NOW,
        );
        assert_json_eq(
            &fx_live(&mut ctx).await,
            &fx_blank(
                "KIS quote 자격증명 부재 — 해외지수분봉 FHKST03030200(X/FX@KRW) 조회 불가.",
                "UNAVAILABLE",
            ),
        );

        let refusing = ScriptedKis::default();
        let mut ctx = context(
            FakeHttp::default(),
            Ok(refusing.clone()),
            "unused".into(),
            NOW,
        );
        assert_json_eq(
            &fx_live(&mut ctx).await,
            &fx_blank(
                "KIS 해외지수분봉 FHKST03030200(X/FX@KRW) 조회 실패(KisApiError).",
                "UNAVAILABLE",
            ),
        );
        assert_eq!(calls(&refusing), vec![FX_KEY]);

        let empty = kis_answering(json!({"rt_cd": "0", "output1": {"ovrs_nmix_prpr": ""},
                                         "output2": []}));
        let mut ctx = context(FakeHttp::default(), Ok(empty), "unused".into(), NOW);
        let blank = fx_live(&mut ctx).await;
        assert_json_eq(
            &blank,
            &fx_blank(
                "KIS 해외지수분봉 FHKST03030200(X/FX@KRW) 응답에 양수 현재가(ovrs_nmix_prpr) 없음.",
                "EMPTY",
            ),
        );
        assert_eq!(blank["source"], "kis:FHKST03030200:X:FX@KRW");
        assert_eq!(blank["symbol"], "FX@KRW");
    }
}
