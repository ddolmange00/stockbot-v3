//! Universe masters and search — port of
//! `stockbot/surface/dashboard/universe_reader.py` (`UniverseReader`).
//!
//! * KR = `data/state/kis_sector_master.json`: `markets.<MARKET>.<code> = [name, …]`.
//! * US = `data/state/us_universe_master.json`: `symbols[] = {symbol, name, name_ko, name_en, exchange}`.
//!
//! The index is built exactly as the Python one — JSON object order is the
//! row order (KR market order, then code order), duplicate keys keep the first
//! position and the last value, rows are skipped by the same truthiness tests
//! — so [`search`] returns the same rows in the same order. Lower/upper-cased
//! keys are computed once per import instead of once per query; the values are
//! the same `str.lower()`/`str.upper()` results.

use std::collections::HashMap;
use std::fmt;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

use super::Outcome;
use super::py::{py_clip, py_str, py_strip, truthy};

/// `_MAX_LIMIT`.
pub const MAX_LIMIT: i64 = 50;
/// FastAPI's default `limit` for `/api/universe/search`.
pub const DEFAULT_LIMIT: i64 = 30;

/// One searchable instrument (a Python index row).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UniverseItem {
    /// KR 6-character code or US ticker.
    pub code: String,
    /// Display name.
    pub name: String,
    /// US only: the Korean name (`""` when the master has none).
    pub name_ko: Option<String>,
    /// US only: the English name.
    pub name_en: Option<String>,
    /// KR board (`KOSPI`/`KOSDAQ`) or US exchange.
    pub market: String,
    /// `KR` or `US` — the market axis an analysis request carries.
    pub analysis_market: &'static str,
    code_upper: String,
    search_names: Vec<String>,
}

impl UniverseItem {
    fn new(
        code: String,
        name: String,
        aliases: Option<(String, String)>,
        market: String,
        analysis_market: &'static str,
    ) -> UniverseItem {
        let (name_ko, name_en) = match aliases {
            Some((ko, en)) => (Some(ko), Some(en)),
            None => (None, None),
        };
        // (item.get("name"), item.get("name_ko"), item.get("name_en")) — non-empty strings, lowered.
        let search_names = [Some(&name), name_ko.as_ref(), name_en.as_ref()]
            .into_iter()
            .flatten()
            .filter(|value| !value.is_empty())
            .map(|value| value.to_lowercase())
            .collect();
        UniverseItem {
            code_upper: code.to_uppercase(),
            code,
            name,
            name_ko,
            name_en,
            market,
            analysis_market,
            search_names,
        }
    }
}

/// Parses `kis_sector_master.json` into index rows (Python `UniverseReader._load`).
pub fn parse_kr(bytes: &[u8]) -> Result<Vec<UniverseItem>, String> {
    let document: KrDocument = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut index = Vec::new();
    for (market, rows) in document.markets {
        let Some(rows) = rows else { continue };
        for (code, first) in rows {
            // name = row[0] if isinstance(row, list) and row else "";  `not name` skips.
            let Some(name) = first.filter(truthy) else {
                continue;
            };
            index.push(UniverseItem::new(
                code,
                py_str(&name),
                None,
                market.clone(),
                "KR",
            ));
        }
    }
    Ok(index)
}

/// Parses `us_universe_master.json` into index rows (Python `UniverseReader._load_us`).
pub fn parse_us(bytes: &[u8]) -> Result<Vec<UniverseItem>, String> {
    let document: UsDocument = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut index = Vec::new();
    for row in document.symbols.into_iter().flatten() {
        // str(row.get(k) or "").strip()
        let text = |key: &str| -> String {
            match row.get(key) {
                Some(value) if truthy(value) => py_strip(&py_str(value)).to_string(),
                _ => String::new(),
            }
        };
        let symbol = text("symbol").to_uppercase();
        let source_name = text("name");
        let name_ko = text("name_ko");
        // str(row.get("name_en") or source_name).strip()
        let name_en = match row.get("name_en") {
            Some(value) if truthy(value) => py_strip(&py_str(value)).to_string(),
            _ => source_name.clone(),
        };
        if symbol.is_empty() {
            continue;
        }
        let name = [&name_ko, &source_name, &symbol]
            .into_iter()
            .find(|value| !value.is_empty())
            .cloned()
            .unwrap_or_default();
        let market = match row.get("exchange") {
            Some(value) if truthy(value) => py_str(value),
            _ => "US".to_string(),
        };
        index.push(UniverseItem::new(
            symbol,
            name,
            Some((name_ko, name_en)),
            market,
            "US",
        ));
    }
    Ok(index)
}

/// Why the KR axis is blank (`self._blank_reason`), or `None` when it has rows.
pub fn kr_blank_reason(outcome: &Outcome<Vec<UniverseItem>>) -> Option<String> {
    match outcome {
        Outcome::Missing => Some(
            "종목 마스터 캐시 없음(kis_sector_master.json — 스캔/앱 최초 기동 후 생성)."
                .to_string(),
        ),
        Outcome::Unreadable(error) => Some(py_clip(&format!("종목 마스터 손상: {error}"), 200)),
        Outcome::Loaded(index) if index.is_empty() => Some("종목 마스터가 비어 있음.".to_string()),
        Outcome::Loaded(_) => None,
    }
}

/// Why the US axis is blank (`self._us_blank_reason`), or `None` when it has rows.
pub fn us_blank_reason(outcome: &Outcome<Vec<UniverseItem>>) -> Option<String> {
    match outcome {
        Outcome::Missing => Some(
            "미장 유니버스 마스터 없음(us_universe_master.json — 분석 워커 기동 후 생성)."
                .to_string(),
        ),
        Outcome::Unreadable(error) => {
            Some(py_clip(&format!("미장 유니버스 마스터 손상: {error}"), 200))
        }
        Outcome::Loaded(index) if index.is_empty() => {
            Some("미장 유니버스 마스터가 비어 있음.".to_string())
        }
        Outcome::Loaded(_) => None,
    }
}

fn rows(outcome: &Outcome<Vec<UniverseItem>>) -> &[UniverseItem] {
    match outcome {
        Outcome::Loaded(index) => index,
        Outcome::Missing | Outcome::Unreadable(_) => &[],
    }
}

/// The result of one search (`UniverseReader.search`).
#[derive(Debug)]
pub struct SearchResult<'a> {
    /// The stripped query.
    pub query: String,
    /// Ranked rows, at most the clamped limit.
    pub results: Vec<&'a UniverseItem>,
    /// KR + US index size.
    pub universe_count: usize,
    /// Why the result is blank, `None` when it is not.
    pub blank_reason: Option<String>,
}

/// `UniverseReader.search`: exact code > code prefix > name start > name
/// contains; within a rank KR before US, each in index order.
pub fn search<'a>(
    kr: &'a Outcome<Vec<UniverseItem>>,
    us: &'a Outcome<Vec<UniverseItem>>,
    query: &str,
    limit: i64,
) -> SearchResult<'a> {
    let q = py_strip(query).to_string();
    let limit = usize::try_from(limit.clamp(1, MAX_LIMIT)).unwrap_or(1);
    let (kr_rows, us_rows) = (rows(kr), rows(us));
    let universe_count = kr_rows.len() + us_rows.len();
    let blank_reasons: Vec<String> = [kr_blank_reason(kr), us_blank_reason(us)]
        .into_iter()
        .flatten()
        .collect();
    if q.is_empty() {
        return SearchResult {
            query: q,
            results: Vec::new(),
            universe_count,
            blank_reason: (!blank_reasons.is_empty()).then(|| blank_reasons.join("; ")),
        };
    }
    let lower = q.to_lowercase();
    let upper = q.to_uppercase();
    let (mut exact, mut prefix, mut starts, mut contains) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for item in kr_rows.iter().chain(us_rows) {
        if item.code_upper == upper {
            exact.push(item);
        } else if item.code_upper.starts_with(&upper) {
            prefix.push(item);
        } else if item
            .search_names
            .iter()
            .any(|name| name.starts_with(&lower))
        {
            starts.push(item);
        } else if item.search_names.iter().any(|name| name.contains(&lower)) {
            contains.push(item);
        }
    }
    let mut results = exact;
    results.extend(prefix);
    results.extend(starts);
    results.extend(contains);
    results.truncate(limit);
    let blank_reason = if results.is_empty() {
        let mut reasons = blank_reasons;
        reasons.push(format!("'{q}' 일치 종목 없음"));
        Some(reasons.join("; "))
    } else {
        None
    };
    SearchResult {
        query: q,
        results,
        universe_count,
        blank_reason,
    }
}

// ---------------------------------------------------------------- parsing

/// An ordered JSON object with Python `dict` semantics: a repeated key keeps
/// its first position and takes the last value.
struct Ordered<T>(Vec<(String, T)>);

impl<T> Ordered<T> {
    fn insert(&mut self, seen: &mut HashMap<String, usize>, key: String, value: T) {
        match seen.get(&key) {
            Some(&index) => self.0[index].1 = value,
            None => {
                seen.insert(key.clone(), self.0.len());
                self.0.push((key, value));
            }
        }
    }
}

impl<T> IntoIterator for Ordered<T> {
    type Item = (String, T);
    type IntoIter = std::vec::IntoIter<(String, T)>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// `{ "markets": { MARKET: { code: [name, …] } } }` — anything else is empty.
struct KrDocument {
    markets: Ordered<Option<Ordered<Option<Value>>>>,
}

impl<'de> Deserialize<'de> for KrDocument {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(KrDocumentVisitor)
    }
}

/// Every non-map `visit_*` = "consume, then `$other`".
macro_rules! other_values {
    ($other:expr) => {
        fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
            Ok($other)
        }
        fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
            Ok($other)
        }
        fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
            Ok($other)
        }
        fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
            Ok($other)
        }
        fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
            Ok($other)
        }
        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok($other)
        }
    };
}

struct KrDocumentVisitor;

impl<'de> Visitor<'de> for KrDocumentVisitor {
    type Value = KrDocument;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a KIS sector master")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<KrDocument, A::Error> {
        let mut markets = Ordered(Vec::new());
        while let Some(key) = map.next_key::<String>()? {
            if key == "markets" {
                markets = map.next_value::<MarketsValue>()?.0;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(KrDocument { markets })
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<KrDocument, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(KrDocument {
            markets: Ordered(Vec::new()),
        })
    }

    other_values!(KrDocument {
        markets: Ordered(Vec::new())
    });
}

/// `markets`: an object of boards (a non-object reads as no boards).
struct MarketsValue(Ordered<Option<Ordered<Option<Value>>>>);

impl<'de> Deserialize<'de> for MarketsValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(MarketsVisitor)
    }
}

struct MarketsVisitor;

impl<'de> Visitor<'de> for MarketsVisitor {
    type Value = MarketsValue;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("markets")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<MarketsValue, A::Error> {
        let mut markets = Ordered(Vec::new());
        let mut seen = HashMap::new();
        while let Some(key) = map.next_key::<String>()? {
            let rows = map.next_value::<BoardValue>()?.0;
            markets.insert(&mut seen, key, rows);
        }
        Ok(MarketsValue(markets))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<MarketsValue, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(MarketsValue(Ordered(Vec::new())))
    }

    other_values!(MarketsValue(Ordered(Vec::new())));
}

/// One board: `{code: row}`; `None` when the board value is not an object.
/// Each row keeps only `row[0]` (`None` when the row is not a non-empty list).
struct BoardValue(Option<Ordered<Option<Value>>>);

impl<'de> Deserialize<'de> for BoardValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(BoardVisitor)
    }
}

struct BoardVisitor;

impl<'de> Visitor<'de> for BoardVisitor {
    type Value = BoardValue;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a board")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<BoardValue, A::Error> {
        let mut rows = Ordered(Vec::new());
        let mut seen = HashMap::new();
        while let Some(code) = map.next_key::<String>()? {
            let first = map.next_value_seed(FirstElement)?;
            rows.insert(&mut seen, code, first);
        }
        Ok(BoardValue(Some(rows)))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<BoardValue, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(BoardValue(None))
    }

    other_values!(BoardValue(None));
}

/// `row[0] if isinstance(row, list) and row else None`.
struct FirstElement;

impl<'de> DeserializeSeed<'de> for FirstElement {
    type Value = Option<Value>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Option<Value>, D::Error> {
        deserializer.deserialize_any(FirstElementVisitor)
    }
}

struct FirstElementVisitor;

impl<'de> Visitor<'de> for FirstElementVisitor {
    type Value = Option<Value>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a master row")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Option<Value>, A::Error> {
        let first = seq.next_element::<Value>()?;
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(first)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Option<Value>, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(None)
    }

    other_values!(None);
}

/// `{ "symbols": [ {…}, … ] }` — only object rows, only the five read keys.
struct UsDocument {
    symbols: Vec<Option<HashMap<&'static str, Value>>>,
}

impl<'de> Deserialize<'de> for UsDocument {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(UsDocumentVisitor)
    }
}

struct UsDocumentVisitor;

impl<'de> Visitor<'de> for UsDocumentVisitor {
    type Value = UsDocument;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a US universe master")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<UsDocument, A::Error> {
        let mut symbols = Vec::new();
        while let Some(key) = map.next_key::<String>()? {
            if key == "symbols" {
                symbols = map.next_value::<UsRows>()?.0;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(UsDocument { symbols })
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<UsDocument, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(UsDocument {
            symbols: Vec::new(),
        })
    }

    other_values!(UsDocument {
        symbols: Vec::new()
    });
}

struct UsRows(Vec<Option<HashMap<&'static str, Value>>>);

impl<'de> Deserialize<'de> for UsRows {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(UsRowsVisitor)
    }
}

struct UsRowsVisitor;

const US_FIELDS: [&str; 5] = ["symbol", "name", "name_ko", "name_en", "exchange"];

impl<'de> Visitor<'de> for UsRowsVisitor {
    type Value = UsRows;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("US symbol rows")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<UsRows, A::Error> {
        let mut rows = Vec::new();
        while let Some(row) = seq.next_element::<UsRow>()? {
            rows.push(row.0);
        }
        Ok(UsRows(rows))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<UsRows, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(UsRows(Vec::new()))
    }

    other_values!(UsRows(Vec::new()));
}

struct UsRow(Option<HashMap<&'static str, Value>>);

impl<'de> Deserialize<'de> for UsRow {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(UsRowVisitor)
    }
}

struct UsRowVisitor;

impl<'de> Visitor<'de> for UsRowVisitor {
    type Value = UsRow;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a US symbol row")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<UsRow, A::Error> {
        let mut row = HashMap::new();
        while let Some(key) = map.next_key::<String>()? {
            match US_FIELDS.iter().find(|field| **field == key) {
                Some(field) => {
                    row.insert(*field, map.next_value::<Value>()?);
                }
                None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(UsRow(Some(row)))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<UsRow, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(UsRow(None))
    }

    other_values!(UsRow(None));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kr(bytes: &[u8]) -> Outcome<Vec<UniverseItem>> {
        Outcome::Loaded(parse_kr(bytes).unwrap())
    }

    #[test]
    fn kr_rows_follow_python_dict_semantics() {
        let index = parse_kr(
            br#"{"markets": {"KOSPI": {"000020": ["A"], "000030": [], "000040": [""], "000050": [7],
                                        "000020": ["A2"]},
                             "KOSDAQ": ["not", "a", "dict"],
                             "KONEX": {"100": {"x": 1}}}}"#,
        )
        .unwrap();
        let rows: Vec<(&str, &str)> = index
            .iter()
            .map(|item| (item.code.as_str(), item.name.as_str()))
            .collect();
        assert_eq!(rows, vec![("000020", "A2"), ("000050", "7")]);
    }

    #[test]
    fn us_rows_follow_python_rules() {
        let index = parse_us(
            r#"{"symbols": [{"symbol": " aapl ", "name": "Apple Inc", "name_ko": "", "exchange": null},
                             {"symbol": "", "name": "skipped"},
                             "not a row",
                             {"symbol": "MSFT", "name_ko": " 마이크로소프트 ", "name_en": "MICROSOFT", "exchange": "NASDAQ"}]}"#
                .as_bytes(),
        )
        .unwrap();
        assert_eq!(index.len(), 2);
        assert_eq!(index[0].code, "AAPL");
        assert_eq!(index[0].name, "Apple Inc");
        assert_eq!(index[0].name_en.as_deref(), Some("Apple Inc"));
        assert_eq!(index[0].market, "US");
        assert_eq!(index[1].name, "마이크로소프트");
        assert_eq!(index[1].market, "NASDAQ");
    }

    #[test]
    fn ranking_and_blank_reasons() {
        let kr = kr(
            r#"{"markets": {"KOSPI": {"005930": ["삼성전자"], "005935": ["삼성전자우"]}}}"#
                .as_bytes(),
        );
        let us = Outcome::Missing;
        let result = search(&kr, &us, " 005930 ", 30);
        assert_eq!(result.query, "005930");
        assert_eq!(result.results.len(), 1);
        assert!(result.blank_reason.is_none());
        let result = search(&kr, &us, "삼성", 1);
        assert_eq!(result.results.len(), 1);
        assert_eq!(result.results[0].code, "005930");
        let result = search(&kr, &us, "없는", 30);
        assert_eq!(
            result.blank_reason.as_deref(),
            Some(
                "미장 유니버스 마스터 없음(us_universe_master.json — 분석 워커 기동 후 생성).; '없는' 일치 종목 없음"
            )
        );
        let result = search(&kr, &us, "   ", 30);
        assert!(result.results.is_empty());
        assert_eq!(result.universe_count, 2);
    }
}
