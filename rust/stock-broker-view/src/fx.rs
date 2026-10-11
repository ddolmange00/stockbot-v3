//! USD/KRW for the capital snapshot — one Yahoo v8 chart read of `KRW=X`,
//! only when the account holds USD cash or a USD holding
//! (`ledger::needs_usdkrw`; the Python `toss_snapshot_consumer._usdkrw_or_none`
//! over `night_market.fetch_yahoo_quotes` asked on USD cash alone). A failure
//! is `None`: the capital snapshot then says why it has no NAV
//! (`FX_UNUSABLE`), never a made-up rate.

use serde_json::Value;

use crate::client::Transport;
use crate::ledger::UsdKrw;
use crate::py::{isoformat_utc, py_float_repr};
use crate::pydec::PyDec;

/// `YAHOO_CHART_URL` for `KRW=X`, `interval=1m&range=1d`.
pub const USDKRW_URL: &str =
    "https://query1.finance.yahoo.com/v8/finance/chart/KRW=X?interval=1m&range=1d";

/// `_finite(_to_float(value))`.
fn finite(value: Option<&Value>) -> Option<f64> {
    let parsed = match value? {
        Value::Number(n) => n.as_f64()?,
        Value::String(text) => text.replace(',', "").trim().parse::<f64>().ok()?,
        _ => return None,
    };
    parsed.is_finite().then_some(parsed)
}

/// Reads the rate out of one chart payload.
pub fn usdkrw_from_chart(payload: &Value) -> Option<UsdKrw> {
    let meta = payload.pointer("/chart/result/0/meta")?;
    let price = finite(meta.get("regularMarketPrice"))?;
    if price <= 0.0 {
        return None;
    }
    let as_of = finite(meta.get("regularMarketTime"))
        .filter(|seconds| *seconds > 0.0)
        .and_then(|seconds| isoformat_utc((seconds * 1_000_000.0).round() as i64));
    Some(UsdKrw {
        rate: PyDec::parse(&py_float_repr(price))?,
        as_of,
    })
}

/// One read; any failure is `None`.
pub async fn read_usdkrw<T: Transport>(transport: &T) -> Option<UsdKrw> {
    let response = transport.get(USDKRW_URL, &[]).await.ok()?;
    if !(200..300).contains(&response.status) {
        return None;
    }
    let payload: Value = serde_json::from_slice(&response.body).ok()?;
    usdkrw_from_chart(&payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_chart_meta_gives_python_decimal_text() {
        let payload = json!({"chart": {"result": [{"meta": {
            "regularMarketPrice": 1390.0, "regularMarketTime": 1790400000}}]}});
        let fx = usdkrw_from_chart(&payload).unwrap();
        assert_eq!(fx.rate.to_string(), "1390.0");
        assert_eq!(fx.as_of.as_deref(), Some("2026-09-26T05:20:00+00:00"));
        assert!(usdkrw_from_chart(&json!({"chart": {"result": []}})).is_none());
    }
}
