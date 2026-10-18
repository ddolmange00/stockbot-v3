//! KIS 해외지수분봉조회 `FHKST03030200` (`/uapi/overseas-price/v1/quotations/inquire-time-indexchartprice`,
//! official example `examples_llm/overseas_stock/inquire_time_indexchartprice`, [해외주식] 기본시세 v1_해외주식-031):
//! an overseas index, exchange rate or won rate's current value, previous close and change, with its
//! minute bars. `FID_COND_MRKT_DIV_CODE` = `N` 해외지수 · `X` 환율 · `KX` 원화환율.
//!
//! It replaces the Yahoo chart reads of `^VIX` and `KRW=X` (Yahoo's terms forbid automated collection,
//! lead 2026-10-18). **Not yet called with a key** — the example shows `N`/`SPX` only: whether `N`/`VIX`
//! and the won rate (`X`/`FX@KRW`, the code the daily `FHKST03030100` answers) come back, and in which
//! clock `stck_bsop_date` / `stck_cntg_hour` are, is confirmed by one quote-key read at install. Until
//! then the minute bar's date and time are kept as the source wrote them, never turned into an instant.
//!
//! Fields read (the example's `COLUMN_MAPPING`): `output1.ovrs_nmix_prpr` 현재가 ·
//! `ovrs_nmix_prdy_clpr` 전일 종가 · `prdy_ctrt` 전일 대비율 · `hts_kor_isnm` 이름; `output2[0]`
//! `stck_bsop_date` · `stck_cntg_hour` (the newest bar). A value that is blank, not a number or not
//! finite is `None` — never zero.

use serde_json::Value;

/// The TR's path.
pub const PATH: &str = "/uapi/overseas-price/v1/quotations/inquire-time-indexchartprice";
/// The TR id.
pub const TR_ID: &str = "FHKST03030200";
/// `FID_COND_MRKT_DIV_CODE` of an overseas index.
pub const INDEX: &str = "N";
/// `FID_COND_MRKT_DIV_CODE` of an exchange rate.
pub const FX: &str = "X";
/// The VIX code (KIS overseas master `frgn_code.mst` row `PVIX`).
pub const VIX_CODE: &str = "VIX";
/// USD/KRW as the daily `FHKST03030100` `X` answers it (`kis_observe` `DEFAULT_FX`).
pub const USDKRW_CODE: &str = "FX@KRW";

/// The request parameters: regular hours (`FID_HOUR_CLS_CODE` 0), no history (`FID_PW_DATA_INCU_YN` N).
pub fn params<'a>(division: &'a str, code: &'a str) -> [(&'static str, &'a str); 4] {
    [
        ("FID_COND_MRKT_DIV_CODE", division),
        ("FID_INPUT_ISCD", code),
        ("FID_HOUR_CLS_CODE", "0"),
        ("FID_PW_DATA_INCU_YN", "N"),
    ]
}

/// One answer, as the source states it.
#[derive(Clone, Debug, PartialEq)]
pub struct IndexQuote {
    /// 현재가.
    pub price: f64,
    /// 전일 종가, when stated.
    pub prev_close: Option<f64>,
    /// 전일 대비율 (%), when stated.
    pub change_pct: Option<f64>,
    /// The source's name of the series.
    pub name: Option<String>,
    /// The newest minute bar's `stck_bsop_date` (YYYYMMDD), as written.
    pub bar_date: Option<String>,
    /// The newest minute bar's `stck_cntg_hour` (HHMMSS), as written — its clock is unconfirmed.
    pub bar_time: Option<String>,
}

fn number(value: Option<&Value>) -> Option<f64> {
    let parsed = match value? {
        Value::Number(n) => n.as_f64()?,
        Value::String(text) => {
            let text = text.replace(',', "");
            let text = text.trim();
            if text.is_empty() || text == "-" {
                return None;
            }
            text.parse::<f64>().ok()?
        }
        _ => return None,
    };
    parsed.is_finite().then_some(parsed)
}

fn text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// The quote of one `rt_cd == "0"` body, or `None` when it states no positive current value.
pub fn parse(body: &Value) -> Option<IndexQuote> {
    let head = body.get("output1")?;
    let price = number(head.get("ovrs_nmix_prpr")).filter(|p| *p > 0.0)?;
    let newest = body
        .get("output2")
        .and_then(Value::as_array)
        .and_then(|rows| rows.first());
    Some(IndexQuote {
        price,
        prev_close: number(head.get("ovrs_nmix_prdy_clpr")).filter(|p| *p > 0.0),
        change_pct: number(head.get("prdy_ctrt")),
        name: text(head.get("hts_kor_isnm")),
        bar_date: newest.and_then(|row| text(row.get("stck_bsop_date"))),
        bar_time: newest.and_then(|row| text(row.get("stck_cntg_hour"))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_head_and_the_newest_bar_are_read_as_written() {
        let body = json!({
            "rt_cd": "0",
            "output1": {"ovrs_nmix_prpr": "1,386.20", "ovrs_nmix_prdy_clpr": "1380.00", "prdy_ctrt": "0.45",
                        "hts_kor_isnm": "원달러"},
            "output2": [{"stck_bsop_date": "20261016", "stck_cntg_hour": "153000"},
                        {"stck_bsop_date": "20261016", "stck_cntg_hour": "152900"}],
        });
        let q = parse(&body).unwrap();
        assert_eq!(q.price, 1386.2);
        assert_eq!(q.prev_close, Some(1380.0));
        assert_eq!(q.change_pct, Some(0.45));
        assert_eq!(q.name.as_deref(), Some("원달러"));
        assert_eq!(
            (q.bar_date.as_deref(), q.bar_time.as_deref()),
            (Some("20261016"), Some("153000"))
        );
        assert_eq!(params(FX, USDKRW_CODE)[0], ("FID_COND_MRKT_DIV_CODE", "X"));
    }

    #[test]
    fn blanks_are_none_and_no_current_value_is_no_quote() {
        let body = json!({"output1": {"ovrs_nmix_prpr": "18.50", "ovrs_nmix_prdy_clpr": "", "prdy_ctrt": "-"},
                          "output2": []});
        let q = parse(&body).unwrap();
        assert_eq!((q.prev_close, q.change_pct, q.bar_date), (None, None, None));
        assert!(parse(&json!({"output1": {"ovrs_nmix_prpr": "0"}})).is_none());
        assert!(parse(&json!({"output1": {"ovrs_nmix_prpr": ""}})).is_none());
        assert!(parse(&json!({"output2": []})).is_none());
    }
}
