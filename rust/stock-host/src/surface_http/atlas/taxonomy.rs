//! The declared files of the 관계망 hierarchy (`plan/UI.md` §21.1), each read
//! through a [`super::sources::Watched`] slot:
//!
//! * `config/atlas_taxonomy.v1.json` — the **declared mapping** (not a model
//!   score): the twelve sectors (NASDAQ screener sectors one to one), which
//!   KIS index-industry codes form each KR field and under which sector, the
//!   sector of each sector ETF, the KR field ↔ US (sector, industry) pairs
//!   with their basis sentence, and the Korean name of each NASDAQ screener
//!   industry label (`us_industries`, G10 — the KR side's names are KIS's own). The file is curated by hand and carries its
//!   review state, so a malformed file is refused **whole**
//!   (`UNREADABLE`) — a reviewer fixes it rather than the desk trusting part
//!   of it.
//! * `python/stockbot_io/universe/benchmarks.v1.json` — each market's
//!   benchmark instrument (the registry `BENCHMARK.MA50_MA200` reads): the
//!   session axis and the "market" of relative strength.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

/// `atlas_taxonomy.v1`.
pub const TAXONOMY_SCHEMA: &str = "atlas_taxonomy.v1";
/// `stockbot_benchmarks.v1`.
pub const BENCHMARKS_SCHEMA: &str = "stockbot_benchmarks.v1";

/// Who proposed the mapping and whether it was reviewed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    /// `PROPOSED` · `REVIEWED`.
    pub state: String,
    /// Proposer.
    pub proposed_by: Option<String>,
    /// Proposal date.
    pub proposed_at: Option<String>,
    /// Reviewer (required when `REVIEWED`).
    pub reviewed_by: Option<String>,
    /// Review date (required when `REVIEWED`).
    pub reviewed_at: Option<String>,
    /// Free note.
    pub note: Option<String>,
}

/// One declared sector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectorDecl {
    /// `TECH` …
    pub id: String,
    /// Korean name.
    pub name: String,
    /// The NASDAQ screener sector label it stands for.
    pub us_sector: String,
}

/// One declared KR field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KrFieldDecl {
    /// `KR:ELEC` …
    pub id: String,
    /// Name.
    pub name: String,
    /// Index into `sectors`.
    pub sector: usize,
    /// KIS axis codes it gathers.
    pub kis_codes: Vec<String>,
    /// Reviewer note.
    pub note: Option<String>,
}

/// One KR field ↔ US fields declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairDecl {
    /// Index into `kr_fields`.
    pub kr: usize,
    /// `(screener sector, industry)` pairs.
    pub us: Vec<(String, String)>,
    /// Why they correspond.
    pub basis: String,
}

/// One declared KR share ↔ US listing of the same issuer (a depositary receipt).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssuerDecl {
    /// KR code (6 digits).
    pub kr: String,
    /// US ticker (upper case).
    pub us: String,
    /// Why they are the same issuer.
    pub basis: String,
    /// Primary evidence (https only).
    pub evidence_url: Option<String>,
}

/// `config/atlas_taxonomy.v1.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taxonomy {
    /// `version`.
    pub version: String,
    /// Review state.
    pub review: Review,
    /// The rule sentence.
    pub rule: String,
    /// Sectors, declared order.
    pub sectors: Vec<SectorDecl>,
    /// KR fields, declared order.
    pub kr_fields: Vec<KrFieldDecl>,
    /// Fund ticker → sector index.
    pub fund_sectors: BTreeMap<String, usize>,
    /// KR ↔ US field pairs.
    pub pairs: Vec<PairDecl>,
    /// KR ↔ US listings of the same issuer (optional key; absent = none declared).
    pub issuers: Vec<IssuerDecl>,
    /// NASDAQ screener industry label (trimmed) → Korean name (optional key; absent = none).
    pub us_industries: BTreeMap<String, String>,
}

impl Taxonomy {
    /// The sector whose `us_sector` is `label`.
    pub fn us_sector(&self, label: &str) -> Option<usize> {
        self.sectors.iter().position(|s| s.us_sector == label)
    }

    /// The Korean name of the declared sector whose screener label is `label`.
    pub fn us_sector_name(&self, label: &str) -> Option<&str> {
        self.us_sector(label.trim())
            .map(|i| self.sectors[i].name.as_str())
    }

    /// The Korean name of a NASDAQ screener industry label (the screener pads some labels
    /// with spaces; the lookup trims).
    pub fn us_industry_name(&self, label: &str) -> Option<&str> {
        self.us_industries.get(label.trim()).map(String::as_str)
    }

    /// The KR field that gathers KIS axis code `code`.
    pub fn kr_field(&self, code: &str) -> Option<usize> {
        self.kr_fields
            .iter()
            .position(|f| f.kis_codes.iter().any(|c| c == code))
    }
}

fn text(object: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

fn required(
    object: &serde_json::Map<String, Value>,
    key: &str,
    at: &str,
) -> Result<String, String> {
    text(object, key).ok_or_else(|| format!("{at}.{key} 가 비었거나 문자열이 아님"))
}

fn objects<'a>(
    object: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Result<Vec<&'a serde_json::Map<String, Value>>, String> {
    let list = object
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{key} 가 배열이 아님"))?;
    list.iter()
        .enumerate()
        .map(|(i, v)| {
            v.as_object()
                .ok_or_else(|| format!("{key}[{i}] 가 객체가 아님"))
        })
        .collect()
}

/// Parses the declared taxonomy; any defect refuses the whole file.
pub fn parse_taxonomy(bytes: &[u8]) -> Result<Taxonomy, String> {
    let document: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let root = document
        .as_object()
        .ok_or_else(|| "문서가 객체가 아님".to_string())?;
    if root.get("schema").and_then(Value::as_str) != Some(TAXONOMY_SCHEMA) {
        return Err(format!("schema 가 {TAXONOMY_SCHEMA} 이 아님"));
    }
    let version = required(root, "version", "taxonomy")?;
    let rule = required(root, "rule", "taxonomy")?;
    let review_object = root
        .get("review")
        .and_then(Value::as_object)
        .ok_or_else(|| "review 가 객체가 아님".to_string())?;
    let review = Review {
        state: required(review_object, "state", "review")?,
        proposed_by: text(review_object, "proposed_by"),
        proposed_at: text(review_object, "proposed_at"),
        reviewed_by: text(review_object, "reviewed_by"),
        reviewed_at: text(review_object, "reviewed_at"),
        note: text(review_object, "note"),
    };
    match review.state.as_str() {
        "PROPOSED" => {}
        "REVIEWED" if review.reviewed_by.is_some() && review.reviewed_at.is_some() => {}
        "REVIEWED" => {
            return Err(
                "review.state = REVIEWED 인데 reviewed_by·reviewed_at 이 비었음".to_string(),
            );
        }
        other => {
            return Err(format!(
                "review.state 가 PROPOSED·REVIEWED 가 아님({other})"
            ));
        }
    }

    let mut sectors: Vec<SectorDecl> = Vec::new();
    for (i, s) in objects(root, "sectors")?.into_iter().enumerate() {
        let at = format!("sectors[{i}]");
        let decl = SectorDecl {
            id: required(s, "id", &at)?,
            name: required(s, "name", &at)?,
            us_sector: required(s, "us_sector", &at)?,
        };
        if sectors.iter().any(|k| k.id == decl.id) {
            return Err(format!("섹터 id {} 가 두 번 선언됨", decl.id));
        }
        if sectors.iter().any(|k| k.us_sector == decl.us_sector) {
            return Err(format!(
                "미장 섹터 라벨 {} 가 두 섹터에 선언됨",
                decl.us_sector
            ));
        }
        sectors.push(decl);
    }
    let sector_of = |id: &str, at: &str| -> Result<usize, String> {
        sectors
            .iter()
            .position(|s| s.id == id)
            .ok_or_else(|| format!("{at} 가 모르는 섹터 {id} 를 가리킴"))
    };

    let mut kr_fields: Vec<KrFieldDecl> = Vec::new();
    let mut codes_seen: BTreeMap<String, String> = BTreeMap::new();
    for (i, f) in objects(root, "kr_fields")?.into_iter().enumerate() {
        let at = format!("kr_fields[{i}]");
        let id = required(f, "id", &at)?;
        if kr_fields.iter().any(|k| k.id == id) {
            return Err(format!("국장 분야 id {id} 가 두 번 선언됨"));
        }
        let sector = sector_of(&required(f, "sector", &at)?, &at)?;
        let codes = f
            .get("kis_codes")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{at}.kis_codes 가 배열이 아님"))?;
        let mut kis_codes = Vec::new();
        for code in codes {
            let code = code
                .as_str()
                .map(str::trim)
                .filter(|c| c.len() == 4 && c.bytes().all(|b| b.is_ascii_alphanumeric()))
                .ok_or_else(|| format!("{at}.kis_codes 에 4자리 코드가 아닌 값"))?;
            if let Some(owner) = codes_seen.insert(code.to_string(), id.clone()) {
                return Err(format!(
                    "KIS 코드 {code} 가 두 분야({owner}, {id})에 선언됨"
                ));
            }
            kis_codes.push(code.to_string());
        }
        if kis_codes.is_empty() {
            return Err(format!("{at}.kis_codes 가 비었음"));
        }
        kr_fields.push(KrFieldDecl {
            id,
            name: required(f, "name", &at)?,
            sector,
            kis_codes,
            note: text(f, "note"),
        });
    }

    let mut fund_sectors = BTreeMap::new();
    for (i, f) in objects(root, "fund_sectors")?.into_iter().enumerate() {
        let at = format!("fund_sectors[{i}]");
        let fund = required(f, "fund", &at)?.to_uppercase();
        let sector = sector_of(&required(f, "sector", &at)?, &at)?;
        if fund_sectors.insert(fund.clone(), sector).is_some() {
            return Err(format!("펀드 {fund} 가 두 번 선언됨"));
        }
    }

    let mut pairs: Vec<PairDecl> = Vec::new();
    let mut paired: BTreeSet<usize> = BTreeSet::new();
    for (i, p) in objects(root, "field_pairs")?.into_iter().enumerate() {
        let at = format!("field_pairs[{i}]");
        let kr_id = required(p, "kr", &at)?;
        let kr = kr_fields
            .iter()
            .position(|f| f.id == kr_id)
            .ok_or_else(|| format!("{at}.kr 가 모르는 국장 분야 {kr_id} 를 가리킴"))?;
        if !paired.insert(kr) {
            return Err(format!("국장 분야 {kr_id} 의 대응이 두 번 선언됨"));
        }
        let list = p
            .get("us")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{at}.us 가 배열이 아님"))?;
        let mut us = Vec::new();
        for (j, pair) in list.iter().enumerate() {
            let parts: Vec<&str> = pair
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let [sector, industry] = parts.as_slice() else {
                return Err(format!(
                    "{at}.us[{j}] 가 [섹터, 세부 업종] 두 문자열이 아님"
                ));
            };
            if !sectors.iter().any(|s| s.us_sector == *sector) {
                return Err(format!(
                    "{at}.us[{j}] 의 미장 섹터 {sector} 가 선언 섹터에 없음"
                ));
            }
            let entry = (sector.to_string(), industry.to_string());
            if us.contains(&entry) {
                return Err(format!("{at}.us[{j}] 가 같은 목록에 두 번"));
            }
            us.push(entry);
        }
        if us.is_empty() {
            return Err(format!("{at}.us 가 비었음"));
        }
        pairs.push(PairDecl {
            kr,
            us,
            basis: required(p, "basis", &at)?,
        });
    }

    let mut issuers: Vec<IssuerDecl> = Vec::new();
    if root.contains_key("issuer_pairs") {
        for (i, p) in objects(root, "issuer_pairs")?.into_iter().enumerate() {
            let at = format!("issuer_pairs[{i}]");
            let kr = required(p, "kr", &at)?;
            if kr.len() != 6 || !kr.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Err(format!("{at}.kr 가 6자리 국장 코드가 아님({kr})"));
            }
            let us = required(p, "us", &at)?.to_uppercase();
            if us.len() > 12
                || !us
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
            {
                return Err(format!("{at}.us 가 미장 티커 형식이 아님({us})"));
            }
            let evidence_url = text(p, "evidence_url");
            if evidence_url
                .as_deref()
                .is_some_and(|u| !u.starts_with("https://"))
            {
                return Err(format!("{at}.evidence_url 이 https 주소가 아님"));
            }
            if issuers.iter().any(|d| d.kr == kr || d.us == us) {
                return Err(format!("{at} 의 {kr}·{us} 가 다른 선언과 겹침"));
            }
            issuers.push(IssuerDecl {
                kr,
                us,
                basis: required(p, "basis", &at)?,
                evidence_url,
            });
        }
    }

    let mut us_industries = BTreeMap::new();
    if root.contains_key("us_industries") {
        for (i, d) in objects(root, "us_industries")?.into_iter().enumerate() {
            let at = format!("us_industries[{i}]");
            let label = required(d, "label", &at)?;
            let name = required(d, "name", &at)?;
            if !name.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c)) {
                return Err(format!("{at}.name 이 한국어 이름이 아님({name})"));
            }
            if us_industries.insert(label.clone(), name).is_some() {
                return Err(format!("미장 세부 업종 {label} 의 이름이 두 번 선언됨"));
            }
        }
    }

    Ok(Taxonomy {
        version,
        review,
        rule,
        sectors,
        kr_fields,
        fund_sectors,
        pairs,
        issuers,
        us_industries,
    })
}

/// One market's benchmark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Benchmark {
    /// Lake instrument id (`KOSPI`, `SPY`).
    pub instrument_id: String,
    /// Name.
    pub name: String,
    /// The KIS index code it is asked by (KR `kis_index_code` — KOSPI `0001`).
    pub kis_index_code: Option<String>,
    /// The KIS exchange it is quoted on (US `kis_excd` — SPY `AMS`).
    pub kis_excd: Option<String>,
}

/// `benchmarks.v1.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Benchmarks {
    /// Market → benchmark.
    pub by_market: BTreeMap<String, Benchmark>,
}

/// Parses the benchmark registry (a market named twice refuses the file).
pub fn parse_benchmarks(bytes: &[u8]) -> Result<Benchmarks, String> {
    let document: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let root = document
        .as_object()
        .ok_or_else(|| "문서가 객체가 아님".to_string())?;
    if root.get("schema").and_then(Value::as_str) != Some(BENCHMARKS_SCHEMA) {
        return Err(format!("schema 가 {BENCHMARKS_SCHEMA} 이 아님"));
    }
    let mut by_market = BTreeMap::new();
    for (i, b) in objects(root, "benchmarks")?.into_iter().enumerate() {
        let at = format!("benchmarks[{i}]");
        let market = required(b, "market", &at)?;
        let bench = Benchmark {
            instrument_id: required(b, "instrument_id", &at)?,
            name: text(b, "name").unwrap_or_default(),
            kis_index_code: text(b, "kis_index_code"),
            kis_excd: text(b, "kis_excd"),
        };
        if by_market.insert(market.clone(), bench).is_some() {
            return Err(format!("시장 {market} 기준이 두 번 선언됨"));
        }
    }
    Ok(Benchmarks { by_market })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"{"schema":"atlas_taxonomy.v1","version":"1","rule":"r",
      "review":{"state":"PROPOSED"},
      "sectors":[{"id":"TECH","name":"정보기술","us_sector":"Technology"},{"id":"FIN","name":"금융","us_sector":"Finance"}],
      "kr_fields":[{"id":"KR:ELEC","name":"전기·전자","sector":"TECH","kis_codes":["0013","1028"]}],
      "fund_sectors":[{"fund":"xlk","sector":"TECH"}],
      "field_pairs":[{"kr":"KR:ELEC","us":[["Technology","Semiconductors"]],"basis":"b"}]}"#;

    #[test]
    fn the_declared_file_is_read_as_written() {
        let t = parse_taxonomy(GOOD.as_bytes()).unwrap();
        assert_eq!(t.kr_field("1028"), Some(0));
        assert_eq!(t.us_sector("Finance"), Some(1));
        assert_eq!(t.fund_sectors["XLK"], 0);
        assert_eq!(t.pairs[0].us[0].1, "Semiconductors");
        assert!(t.issuers.is_empty(), "the key is optional");
        assert!(t.us_industries.is_empty(), "the key is optional");
        assert_eq!(t.us_sector_name("Finance"), Some("금융"));
        let named = GOOD.replace(
            r#""field_pairs""#,
            r#""us_industries":[{"label":"Semiconductors","name":"반도체"}],"field_pairs""#,
        );
        let t = parse_taxonomy(named.as_bytes()).unwrap();
        assert_eq!(t.us_industry_name(" Semiconductors "), Some("반도체"));
        assert_eq!(t.us_industry_name("Banks"), None);
        for (to, needle) in [
            (r#"{"label":"Semiconductors","name":"Semis"}"#, "한국어"),
            (
                r#"{"label":"Semiconductors","name":"반도체"},{"label":"Semiconductors","name":"반도체2"}"#,
                "두 번",
            ),
        ] {
            let broken = named.replace(r#"{"label":"Semiconductors","name":"반도체"}"#, to);
            let error = parse_taxonomy(broken.as_bytes()).unwrap_err();
            assert!(error.contains(needle), "{error}");
        }
        let with = GOOD.replace(
            r#""field_pairs""#,
            r#""issuer_pairs":[{"kr":"105560","us":"kb","basis":"ADR","evidence_url":"https://www.sec.gov/x"}],"field_pairs""#,
        );
        let t = parse_taxonomy(with.as_bytes()).unwrap();
        assert_eq!(
            (t.issuers[0].kr.as_str(), t.issuers[0].us.as_str()),
            ("105560", "KB")
        );
        for (bad, needle) in [
            (r#""evidence_url":"https://www.sec.gov/x""#, "https"),
            (r#""kr":"105560""#, "6자리"),
        ] {
            let broken = with.replace(
                bad,
                if needle == "https" {
                    r#""evidence_url":"http://x""#
                } else {
                    r#""kr":"KB""#
                },
            );
            let error = parse_taxonomy(broken.as_bytes()).unwrap_err();
            assert!(error.contains(needle), "{error}");
        }
    }

    #[test]
    fn a_defect_anywhere_refuses_the_whole_file() {
        for (from, to, needle) in [
            (
                r#""kis_codes":["0013","1028"]"#,
                r#""kis_codes":["0013","0013"]"#,
                "두 분야",
            ),
            (
                r#""sector":"TECH","kis"#,
                r#""sector":"NOPE","kis"#,
                "모르는 섹터",
            ),
            (
                r#"["Technology","Semiconductors"]"#,
                r#"["Tech","Semiconductors"]"#,
                "선언 섹터에 없음",
            ),
            (r#""kr":"KR:ELEC""#, r#""kr":"KR:X""#, "모르는 국장 분야"),
            (
                r#""state":"PROPOSED""#,
                r#""state":"REVIEWED""#,
                "reviewed_by",
            ),
            (
                r#""state":"PROPOSED""#,
                r#""state":"MAYBE""#,
                "PROPOSED·REVIEWED",
            ),
            (
                r#""us_sector":"Finance""#,
                r#""us_sector":"Technology""#,
                "두 섹터",
            ),
        ] {
            let broken = GOOD.replace(from, to);
            let error = parse_taxonomy(broken.as_bytes()).unwrap_err();
            assert!(error.contains(needle), "{to}: {error}");
        }
    }

    #[test]
    fn the_benchmark_registry_names_one_instrument_per_market() {
        let bytes = br#"{"schema":"stockbot_benchmarks.v1","benchmarks":[
            {"market":"KR","instrument_id":"KOSPI","name":"KOSPI composite index","kis_index_code":"0001"},
            {"market":"US","instrument_id":"SPY","name":"SPDR S&P 500 ETF Trust","kis_excd":"AMS"}]}"#;
        let b = parse_benchmarks(bytes).unwrap();
        assert_eq!(b.by_market["US"].instrument_id, "SPY");
        assert_eq!(b.by_market["KR"].kis_index_code.as_deref(), Some("0001"));
        assert_eq!(b.by_market["US"].kis_excd.as_deref(), Some("AMS"));
        assert_eq!(b.by_market["US"].kis_index_code, None);
        let twice = br#"{"schema":"stockbot_benchmarks.v1","benchmarks":[
            {"market":"KR","instrument_id":"A"},{"market":"KR","instrument_id":"B"}]}"#;
        assert!(parse_benchmarks(twice).is_err());
    }
}
