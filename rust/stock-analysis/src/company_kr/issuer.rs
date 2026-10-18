//! Which company's filings a KR instrument's document reads (정민님 2026-10-06, KR map §0): OpenDART
//! knows the common share's code only, so a preferred or other class share reads its issuer's
//! filings and statements — the issuer found through the KRX listing history's ISIN issuer
//! (`<state>/symbol_master/kr_listing_history.json`, `stockbot_io.jobs.ingest_acc_inputs.
//! issuer_links`, ported here) — while its prices stay its own. No link, or no OpenDART corp code
//! for the filer, and the document is not assembled (`PreferredShareNotAnalyzed`).
//!
//! `issuer_links` rule: the snapshot = the last sample day on or before the day; the rows listed
//! then (first ≤ snapshot ≤ last sample) with a 12-character ISIN; a share (`주권`) whose kind is
//! not `보통주` links to the one `보통주` row sharing its ISIN's first eight characters (`KR7` + the
//! issuer's five); none or several = unlinked, with why.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

/// The listing history's schema.
pub const LISTING_HISTORY_SCHEMA: &str = "kr_listing_history.v1";
/// The file under the state root.
pub const LISTING_HISTORY_FILE: &str = "symbol_master/kr_listing_history.json";

/// The links of one day (`issuer_links`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Links {
    /// Preferred (or other class) share → its issuer's common share.
    pub links: BTreeMap<String, String>,
    /// Class shares with no single common share, and why.
    pub unlinked: BTreeMap<String, String>,
    /// The sample day used (`YYYY-MM-DD`).
    pub base: Option<String>,
    /// The document's `source_revision`.
    pub revision: Option<String>,
}

impl Links {
    /// The class shares of `common` (its preferreds), code ascending.
    pub fn preferreds_of(&self, common: &str) -> Vec<String> {
        self.links
            .iter()
            .filter(|(_, issuer)| issuer.as_str() == common)
            .map(|(code, _)| code.clone())
            .collect()
    }
}

/// `issuer_links(doc, day)` (module doc).
///
/// # Errors
///
/// Not a listing history, or no sample on or before `day` (`YYYY-MM-DD`).
pub fn links(doc: &Value, day: &str) -> Result<Links, String> {
    if doc["schema_version"].as_str() != Some(LISTING_HISTORY_SCHEMA) {
        return Err(format!("{LISTING_HISTORY_SCHEMA} 문서가 아니다"));
    }
    let base = doc["snapshots"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| *s <= day)
        .max()
        .ok_or_else(|| format!("{day} 이전 표본이 없다"))?
        .to_string();
    // Python's `str(row.get(key) or default)`: an absent or empty string takes the default.
    let text = |row: &Value, key: &str| {
        row[key]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let listed: Vec<&Value> = doc["observations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| {
            row["isin"]
                .as_str()
                .is_some_and(|isin| isin.chars().count() == 12)
                && row["symbol"].is_string()
                && text(row, "first_snapshot").unwrap_or_else(|| "9999".into()) <= base
                && base <= text(row, "last_snapshot").unwrap_or_default()
        })
        .collect();
    let head = |row: &Value| -> String {
        row["isin"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(8)
            .collect()
    };
    let mut commons: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in &listed {
        if row["security_group"].as_str() == Some("주권")
            && row["share_kind"].as_str() == Some("보통주")
        {
            commons
                .entry(head(row))
                .or_default()
                .push(text(row, "symbol").unwrap_or_default());
        }
    }
    let mut out = Links {
        base: Some(base),
        revision: text(doc, "source_revision"),
        ..Links::default()
    };
    for row in &listed {
        let kind = row["share_kind"].as_str().unwrap_or_default();
        if row["security_group"].as_str() != Some("주권") || kind.is_empty() || kind == "보통주"
        {
            continue;
        }
        let symbol = text(row, "symbol").unwrap_or_default();
        let mut found = commons.get(&head(row)).cloned().unwrap_or_default();
        found.sort();
        found.dedup();
        if found.len() == 1 {
            out.links.insert(symbol, found.remove(0));
        } else {
            let issuer: String = head(row).chars().skip(3).collect();
            out.unlinked.insert(
                symbol,
                format!("표준코드 발행체 {issuer} 의 보통주 {}개", found.len()),
            );
        }
    }
    Ok(out)
}

/// The links of `day` from the state root's listing history.
///
/// # Errors
///
/// The file cannot be read or is not a listing history with a sample by `day`.
pub fn read(state: &Path, day: &str) -> Result<Links, String> {
    let path = state.join(LISTING_HISTORY_FILE);
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("{LISTING_HISTORY_FILE} 읽기 실패({})", e.kind()))?;
    let doc: Value =
        serde_json::from_str(&text).map_err(|_| format!("{LISTING_HISTORY_FILE} JSON 아님"))?;
    links(&doc, day)
}

/// Whose filings a document reads (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filer {
    /// The OpenDART corp code.
    pub corp_code: String,
    /// The code whose filings and statements it is: the instrument itself, or its issuer's
    /// common share.
    pub code: String,
    /// The issuer's common share when the instrument is a class share.
    pub issuer_of: Option<String>,
}

/// The filer of `symbol` given each code's corp code `corp_of` and the day's `links`; `Err` =
/// why the document is not assembled (the Python's `PreferredShareNotAnalyzed` / `LookupError`).
pub fn filer(
    symbol: &str,
    corp_of: &dyn Fn(&str) -> Option<String>,
    links: Option<&Links>,
) -> Result<Filer, String> {
    if let Some(corp_code) = corp_of(symbol) {
        return Ok(Filer {
            corp_code,
            code: symbol.to_string(),
            issuer_of: None,
        });
    }
    let issuer = links.and_then(|l| l.links.get(symbol));
    match issuer {
        Some(issuer) => match corp_of(issuer) {
            Some(corp_code) => Ok(Filer {
                corp_code,
                code: issuer.clone(),
                issuer_of: Some(issuer.clone()),
            }),
            None => Err(format!(
                "PreferredShareNotAnalyzed: 우선주 {symbol}: 발행사 보통주 {issuer} 의 공시로 잇지 못함 — \
                 OpenDART 고유번호 없음(instrument_reference opendart_corp_code)"
            )),
        },
        None => match links.and_then(|l| l.unlinked.get(symbol)) {
            Some(why) => Err(format!(
                "PreferredShareNotAnalyzed: 우선주 {symbol}: KRX 상장 이력 발행체 연결 없음 — {why}"
            )),
            None => Err(format!(
                "OpenDART listed-company mapping has no symbol {symbol} (instrument_reference \
                 opendart_corp_code 행 없음, KRX 상장 이력 발행체 연결 없음)"
            )),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preferred_share_links_to_its_one_common_share() {
        let doc = serde_json::json!({
            "schema_version": "kr_listing_history.v1", "source_revision": "r1",
            "snapshots": ["2026-10-01", "2026-10-15", "2026-11-01"],
            "observations": [
                {"isin": "KR7005930003", "symbol": "005930", "security_group": "주권",
                 "share_kind": "보통주", "first_snapshot": "2026-10-01", "last_snapshot": "2026-11-01"},
                {"isin": "KR7005931001", "symbol": "005935", "security_group": "주권",
                 "share_kind": "우선주", "first_snapshot": "2026-10-01", "last_snapshot": "2026-11-01"},
                {"isin": "KR7999990009", "symbol": "999995", "security_group": "주권",
                 "share_kind": "우선주", "first_snapshot": "2026-10-01", "last_snapshot": "2026-11-01"},
            ],
        });
        let links = links(&doc, "2026-10-18").expect("links");
        assert_eq!(links.base.as_deref(), Some("2026-10-15"));
        assert_eq!(
            links.links.get("005935").map(String::as_str),
            Some("005930")
        );
        assert_eq!(links.preferreds_of("005930"), vec!["005935".to_string()]);
        assert!(
            links
                .unlinked
                .get("999995")
                .is_some_and(|w| w.contains("99999"))
        );
        let corp = |code: &str| (code == "005930").then(|| "00126380".to_string());
        let pref = filer("005935", &corp, Some(&links)).expect("filer");
        assert_eq!(
            (pref.code.as_str(), pref.issuer_of.as_deref()),
            ("005930", Some("005930"))
        );
        assert!(filer("999995", &corp, Some(&links)).is_err());
        assert!(links_err_for_early_day(&doc));
    }

    fn links_err_for_early_day(doc: &Value) -> bool {
        links(doc, "2026-09-01").is_err()
    }
}
