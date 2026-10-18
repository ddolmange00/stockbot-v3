//! Theme baskets — which instruments a theme holds, from the theme ETFs' own holdings (정민님
//! 2026-10-18 05:4x 9: "테마 = 테마 ETF 편입"; `plan/impl/DESK-1018.md` §5.4). The one reading of
//! the theme table both consumers use: the desk's atlas (`stock-host`
//! `surface_http/atlas/themes.rs`, the latest holdings) and the story inputs' `theme_lead`
//! (`crate::story_inputs`, as of a past session — FLOW-1018 §1-3).
//!
//! ```text
//!  config/theme_etfs.v1.json ──┬── KR codes ──▶ analysis kr_etf_holdings.v1 (the newest Seoul day on or before the as-of, KIS FHKST121600C0)
//!   (themes, declared by hand) │                  name checked against data/state/kr_etp_master.json
//!                              └── US tickers ─▶ canonical relations source=sec_nport (the latest report knowable at the instant)
//!                                                 ticker → fund via the US symbol master
//!                                 ▼
//!                       ThemeSet: theme × member × weight (bp) × ETFs
//! ```
//!
//! # Rules (no name-rule classification — the table decides which ETF is which theme)
//!
//! * A KR fund is read only when the KIS public master's name of its code contains the table's
//!   `name_contains` (spaces ignored); else its receipt is `NAME_MISMATCH` (or `NOT_IN_MASTER`,
//!   `MASTER_UNREADABLE`), the same rule as `config/kr_sector_etfs.json`. Its components = the
//!   chosen day's `COMPONENT` rows of a read (`OK`) answer with a component code and a weight; a
//!   fund without a read answer that day is `NOT_READ`.
//! * A US fund is read only when its ticker resolves through the US symbol master to a fund with
//!   N-PORT holdings knowable at the instant ([`crate::nport_models::load_fund_view`]); else
//!   `NOT_IN_MASTER` / `NOT_IN_NPORT`. Its holdings = the latest report's lines with a resolved
//!   ticker, `EC` (equity) with a weight.
//! * A member's theme weight = the mean of its weights (percent of the fund) over the theme's read
//!   funds **that hold it** — a fund that does not hold it is not a zero — in basis points, rounded;
//!   `etfs` = how many held it. Members order by weight, then code.
//! * As-of: KR = the holdings' Seoul day; US = the newest report date among the theme's read funds
//!   (N-PORT is public about 60 days after the quarter — `nport_models::lag_sentence`).
//!
//! The KIS ETP master is today's file (a name check of the declared codes, not a point-in-time
//! input of the baskets).

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;
use stock_domain::market::MarketId;
use stock_lake::analysis_schema::KR_ETF_HOLDINGS_DATASET;
use stock_symbol::{CanonicalId, ResolveQuery, Resolver, SymbolMaster};

use crate::kr_etf_holdings::{EtfRow, OK};

/// The declared table, below the repository root.
pub const THEME_CONFIG: &str = "config/theme_etfs.v1.json";
/// The KIS public ETP master the KR names are checked against (`stockbot_io` `etp_universe.v1`),
/// below the repository root.
pub const ETP_MASTER: &str = "data/state/kr_etp_master.json";
/// The table's schema.
pub const THEME_SCHEMA: &str = "theme_etf_set.v1";
/// Holdings a US fund contributes at most (its largest by weight).
pub const US_TOP_HOLDINGS: usize = 200;

/// The declared table.
#[derive(Clone, Debug, Deserialize)]
pub struct Table {
    /// [`THEME_SCHEMA`].
    pub schema: String,
    /// The themes, in declared order.
    pub themes: Vec<TableTheme>,
}

/// One declared theme.
#[derive(Clone, Debug, Deserialize)]
pub struct TableTheme {
    /// Its id.
    pub id: String,
    /// Its Korean name.
    pub ko: String,
    /// Its KR funds.
    #[serde(default)]
    pub kr: Vec<TableKr>,
    /// Its US funds.
    #[serde(default)]
    pub us: Vec<TableUs>,
}

/// One declared KR fund.
#[derive(Clone, Debug, Deserialize)]
pub struct TableKr {
    /// Its code.
    pub code: String,
    /// What its master name must contain.
    pub name_contains: String,
}

/// One declared US fund.
#[derive(Clone, Debug, Deserialize)]
pub struct TableUs {
    /// Its ticker.
    pub ticker: String,
}

/// One instrument of a theme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeMember {
    /// KR code / US ticker.
    pub code: String,
    /// Mean weight in the funds that hold it, basis points.
    pub weight_bp: i64,
    /// Funds of the theme that hold it.
    pub etfs: u32,
}

/// One theme of one market.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThemePart {
    /// Members, largest weight first.
    pub members: Vec<ThemeMember>,
    /// Funds read.
    pub funds_read: usize,
    /// Funds the table names.
    pub funds_declared: usize,
    /// KR: the holdings' Seoul day; US: the newest report date read.
    pub as_of: Option<String>,
}

/// One declared theme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    /// The table's id.
    pub id: String,
    /// Its Korean name.
    pub ko: String,
    /// KR part.
    pub kr: ThemePart,
    /// US part.
    pub us: ThemePart,
}

impl Theme {
    /// The part of `market`.
    pub fn part(&self, market: &str) -> &ThemePart {
        if market == "US" { &self.us } else { &self.kr }
    }
}

/// What reading one declared fund gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    /// Theme id.
    pub theme: String,
    /// `KR` · `US`.
    pub market: &'static str,
    /// The fund's code or ticker.
    pub fund: String,
    /// `OK` · `NAME_MISMATCH` · `NOT_IN_MASTER` · `MASTER_UNREADABLE` · `NOT_READ` · `NOT_IN_NPORT`.
    pub status: &'static str,
    /// Why, in words, when not `OK`.
    pub detail: Option<String>,
}

/// The themes as read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThemeSet {
    /// Declared order.
    pub themes: Vec<Theme>,
    /// One per declared fund.
    pub receipts: Vec<Receipt>,
    /// Why nothing could be read (no table, a broken table).
    pub blank: Option<String>,
}

impl ThemeSet {
    /// The themes `code` of `market` is a member of, with its membership, largest weight first.
    pub fn of(&self, market: &str, code: &str) -> Vec<(&Theme, &ThemeMember)> {
        let mut out: Vec<(&Theme, &ThemeMember)> = self
            .themes
            .iter()
            .filter_map(|t| {
                t.part(market)
                    .members
                    .iter()
                    .find(|m| m.code == code)
                    .map(|m| (t, m))
            })
            .collect();
        out.sort_by(|a, b| b.1.weight_bp.cmp(&a.1.weight_bp).then(a.0.id.cmp(&b.0.id)));
        out
    }

    /// Whether any declared fund of `market` was read.
    pub fn read_any(&self, market: &str) -> bool {
        self.themes.iter().any(|t| t.part(market).funds_read > 0)
    }
}

/// Spaces removed (the name rule ignores them).
pub fn squash(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// A fixed-point `(raw, scale)` as basis points of a percent (`12.34` % → 1,234 bp).
pub fn bp_of(raw: i64, scale: u8) -> i64 {
    let scale = i32::from(scale);
    let value = raw as f64 / 10f64.powi(scale);
    (value * 100.0).round() as i64
}

/// Folds `(member, weight_bp)` of each read fund into members: mean over the funds that hold it.
pub fn fold(funds: &[Vec<(String, i64)>]) -> Vec<ThemeMember> {
    let mut sums: BTreeMap<String, (i64, u32)> = BTreeMap::new();
    for fund in funds {
        let mut seen: BTreeMap<&str, i64> = BTreeMap::new();
        for (code, bp) in fund {
            *seen.entry(code.as_str()).or_default() += bp;
        }
        for (code, bp) in seen {
            let slot = sums.entry(code.to_string()).or_default();
            slot.0 += bp;
            slot.1 += 1;
        }
    }
    let mut out: Vec<ThemeMember> = sums
        .into_iter()
        .map(|(code, (sum, n))| ThemeMember {
            code,
            weight_bp: (sum as f64 / f64::from(n)).round() as i64,
            etfs: n,
        })
        .collect();
    out.sort_by(|a, b| b.weight_bp.cmp(&a.weight_bp).then(a.code.cmp(&b.code)));
    out
}

/// The declared table at `path`, or why not.
pub fn read_table(path: &Path) -> Result<Table, String> {
    let table: Table = std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str::<Table>(&t).map_err(|e| e.to_string()))
        .map_err(|e| format!("{THEME_CONFIG} 를 읽지 못함 — {e}"))?;
    if table.schema != THEME_SCHEMA {
        return Err(format!(
            "{THEME_CONFIG}: schema {} (읽는 판 {THEME_SCHEMA})",
            table.schema
        ));
    }
    Ok(table)
}

/// The KR ETP master's names (`symbols[].symbol → name`), or why not.
pub fn etp_names(path: &Path) -> Result<BTreeMap<String, String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let doc: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let symbols = doc["symbols"]
        .as_array()
        .ok_or_else(|| format!("{}: symbols 없음", path.display()))?;
    Ok(symbols
        .iter()
        .filter_map(|s| {
            Some((
                s["symbol"].as_str()?.to_string(),
                s["name"].as_str()?.to_string(),
            ))
        })
        .collect())
}

/// The newest committed `date=` partition of the KR holdings below `analysis` on or before
/// `as_of` (`Date32`; the newest of all when `None`), as `(label, day)`.
pub fn kr_day(analysis: &Path, as_of: Option<i32>) -> Result<Option<(String, i32)>, String> {
    let dir = analysis.join(KR_ETF_HOLDINGS_DATASET).join("market=KR");
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut best: Option<(String, i32)> = None;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(label) = name.strip_prefix("date=") else {
            continue;
        };
        let day = crate::time::parse_date(label).map_err(|e| format!("date={label}: {e}"))?;
        if as_of.is_some_and(|limit| day > limit) {
            continue;
        }
        if stock_lake::layout::read_current(&entry.path())
            .map_err(|e| format!("{name}: {e}"))?
            .is_some()
            && best.as_ref().is_none_or(|(_, held)| day > *held)
        {
            best = Some((label.to_string(), day));
        }
    }
    Ok(best)
}

/// The KR part of `theme` over the day's holdings `rows` (received by `at_ns`).
pub fn kr_part(
    theme: &TableTheme,
    names: &Result<BTreeMap<String, String>, String>,
    rows: &Result<Vec<EtfRow>, String>,
    day: &Result<Option<(String, i32)>, String>,
    at_ns: i64,
) -> (ThemePart, Vec<Receipt>) {
    let mut receipts = Vec::new();
    let mut funds: Vec<Vec<(String, i64)>> = Vec::new();
    let receipt = |fund: &str, status: &'static str, detail: Option<String>| Receipt {
        theme: theme.id.clone(),
        market: "KR",
        fund: fund.to_string(),
        status,
        detail,
    };
    for declared in &theme.kr {
        let name = match names {
            Err(e) => {
                receipts.push(receipt(
                    &declared.code,
                    "MASTER_UNREADABLE",
                    Some(e.clone()),
                ));
                continue;
            }
            Ok(names) => names.get(&declared.code),
        };
        let Some(name) = name else {
            receipts.push(receipt(
                &declared.code,
                "NOT_IN_MASTER",
                Some("KIS 공개 ETP 마스터에 이 코드가 없음(상장폐지·코드 변경)".to_string()),
            ));
            continue;
        };
        if !squash(name).contains(&squash(&declared.name_contains)) {
            receipts.push(receipt(
                &declared.code,
                "NAME_MISMATCH",
                Some(format!(
                    "마스터 이름 '{name}' 에 '{}' 없음",
                    declared.name_contains
                )),
            ));
            continue;
        }
        let rows = match rows {
            Ok(rows) => rows,
            Err(e) => {
                receipts.push(receipt(&declared.code, "NOT_READ", Some(e.clone())));
                continue;
            }
        };
        let read = rows.iter().any(|r| {
            r.etf_code == declared.code
                && r.row_kind == "FUND"
                && r.status.as_deref() == Some(OK)
                && r.available_at_ns <= at_ns
        });
        if !read {
            receipts.push(receipt(
                &declared.code,
                "NOT_READ",
                Some("그날 이 ETF 의 구성 응답이 OK 로 읽히지 않음".to_string()),
            ));
            continue;
        }
        let members: Vec<(String, i64)> = rows
            .iter()
            .filter(|r| {
                r.etf_code == declared.code
                    && r.row_kind == "COMPONENT"
                    && r.available_at_ns <= at_ns
            })
            .filter_map(|r| {
                let code = r.component_code.clone()?;
                let (raw, scale) = r.weight?;
                (raw > 0).then(|| (code, bp_of(raw, scale)))
            })
            .collect();
        receipts.push(receipt(&declared.code, "OK", None));
        funds.push(members);
    }
    let part = ThemePart {
        members: fold(&funds),
        funds_read: funds.len(),
        funds_declared: theme.kr.len(),
        as_of: day
            .as_ref()
            .ok()
            .and_then(|d| d.as_ref().map(|(label, _)| label.clone())),
    };
    (part, receipts)
}

/// The `market` ticker of symbol-master id `id` valid at `at_ns` (a KR id's KRX code).
pub fn ticker_at(master: &SymbolMaster, id: &str, market: MarketId, at_ns: i64) -> Option<String> {
    let canonical = CanonicalId::parse(id).ok()?;
    master
        .listings_of(&canonical)
        .into_iter()
        .filter(|l| l.venue().is_some_and(|v| v.market() == market) && l.is_valid_at(at_ns))
        .max_by_key(|l| l.valid_from_ns())
        .map(|l| l.symbol().to_string())
}

/// The US part of `theme`: each declared fund resolved through `master` (provider `provider`) at
/// `at_ns`, its N-PORT holdings knowable then, their tickers by `ticker_of`.
pub fn us_part(
    theme: &TableTheme,
    master: &Result<SymbolMaster, String>,
    canonical: &Path,
    provider: &str,
    ticker_of: &dyn Fn(&SymbolMaster, &str) -> Option<String>,
    at_ns: i64,
) -> (ThemePart, Vec<Receipt>) {
    let mut receipts = Vec::new();
    let mut funds: Vec<Vec<(String, i64)>> = Vec::new();
    let mut as_of: Option<String> = None;
    let receipt = |fund: &str, status: &'static str, detail: Option<String>| Receipt {
        theme: theme.id.clone(),
        market: "US",
        fund: fund.to_string(),
        status,
        detail,
    };
    for declared in &theme.us {
        let master = match master {
            Ok(master) => master,
            Err(e) => {
                receipts.push(receipt(
                    &declared.ticker,
                    "MASTER_UNREADABLE",
                    Some(e.clone()),
                ));
                continue;
            }
        };
        let Some(fund_id) = master
            .resolve(&ResolveQuery::any_venue(provider, &declared.ticker, at_ns))
            .instrument()
            .map(|id| id.as_str().to_owned())
        else {
            receipts.push(receipt(
                &declared.ticker,
                "NOT_IN_MASTER",
                Some("미장 심볼 마스터에 이 시각의 티커 행 없음".to_string()),
            ));
            continue;
        };
        let tickers = |id: &str| ticker_of(master, id);
        let view = crate::nport_models::load_fund_view(
            canonical,
            &fund_id,
            &tickers,
            at_ns,
            US_TOP_HOLDINGS,
        );
        let view = match view {
            Ok(view) if view.missing.is_none() => view,
            Ok(view) => {
                receipts.push(receipt(
                    &declared.ticker,
                    "NOT_IN_NPORT",
                    view.missing
                        .map(|m| format!("{} — {}", m.missing, m.detail)),
                ));
                continue;
            }
            Err(e) => {
                receipts.push(receipt(
                    &declared.ticker,
                    "NOT_IN_NPORT",
                    Some(e.to_string()),
                ));
                continue;
            }
        };
        if let Some(report) = &view.report {
            let date = report.report_date.clone();
            if as_of.as_deref().is_none_or(|a| date.as_str() > a) {
                as_of = Some(date);
            }
        }
        let members: Vec<(String, i64)> = view
            .top
            .iter()
            .filter(|h| h.asset_cat.as_deref() == Some("EC"))
            .filter_map(|h| {
                let ticker = h.ticker.clone()?;
                let raw = h.weight_pct.raw?;
                (raw > 0).then(|| (ticker, bp_of(raw, h.weight_pct.scale)))
            })
            .collect();
        receipts.push(receipt(&declared.ticker, "OK", None));
        funds.push(members);
    }
    let part = ThemePart {
        members: fold(&funds),
        funds_read: funds.len(),
        funds_declared: theme.us.len(),
        as_of,
    };
    (part, receipts)
}

/// Where a read looks.
#[derive(Clone, Copy, Debug)]
pub struct Sources<'a> {
    /// The declared table ([`THEME_CONFIG`] below the repository root).
    pub table: &'a Path,
    /// The KIS ETP master ([`ETP_MASTER`] below the repository root).
    pub etp_master: &'a Path,
    /// The analysis lake (`kr_etf_holdings`).
    pub analysis: &'a Path,
    /// The canonical lake (N-PORT relations, the US symbol master).
    pub canonical: &'a Path,
}

/// The theme set as of `kr_as_of` (the KR holdings' newest day on or before it; the newest of all
/// when `None`) and `at_ns` (N-PORT reports and the symbol master's windows knowable then; the KR
/// answers received by then): the US funds resolved under `provider`, their holdings' tickers by
/// `ticker_of`.
pub fn read(
    sources: Sources<'_>,
    kr_as_of: Option<i32>,
    at_ns: i64,
    provider: &str,
    ticker_of: &dyn Fn(&SymbolMaster, &str) -> Option<String>,
) -> ThemeSet {
    let table = match read_table(sources.table) {
        Ok(table) => table,
        Err(blank) => {
            return ThemeSet {
                blank: Some(blank),
                ..ThemeSet::default()
            };
        }
    };
    let names = etp_names(sources.etp_master);
    let day = kr_day(sources.analysis, kr_as_of);
    let kr_rows = match &day {
        Ok(Some((_, day))) => {
            crate::kr_etf_holdings::read_day(sources.analysis, *day).map_err(|e| e.to_string())
        }
        Ok(None) => Err(
            "kr_etf_holdings.v1 에 커밋된 날이 없음(stock-filings kis-etf-holdings 수집 전)"
                .to_string(),
        ),
        Err(e) => Err(e.clone()),
    };
    let us_master = stock_symbol::arrow_io::load_committed(sources.canonical, MarketId::Us)
        .map_err(|e| e.to_string());
    let mut receipts = Vec::new();
    let mut themes = Vec::new();
    for theme in &table.themes {
        let (kr, kr_receipts) = kr_part(theme, &names, &kr_rows, &day, at_ns);
        let (us, us_receipts) = us_part(
            theme,
            &us_master,
            sources.canonical,
            provider,
            ticker_of,
            at_ns,
        );
        receipts.extend(kr_receipts);
        receipts.extend(us_receipts);
        themes.push(Theme {
            id: theme.id.clone(),
            ko: theme.ko.clone(),
            kr,
            us,
        });
    }
    ThemeSet {
        themes,
        receipts,
        blank: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_means_over_the_funds_that_hold_a_member() {
        let funds = vec![
            vec![("000660".to_string(), 1_000), ("005930".to_string(), 2_000)],
            vec![("005930".to_string(), 1_000)],
        ];
        let members = fold(&funds);
        assert_eq!(
            members,
            vec![
                ThemeMember {
                    code: "005930".into(),
                    weight_bp: 1_500,
                    etfs: 2
                },
                ThemeMember {
                    code: "000660".into(),
                    weight_bp: 1_000,
                    etfs: 1
                },
            ]
        );
        assert_eq!(bp_of(1_234, 2), 1_234);
        assert_eq!(bp_of(12_345, 3), 1_235);
        assert_eq!(squash(" KODEX  반도체 "), "KODEX반도체");
    }

    #[test]
    fn the_kr_day_is_the_newest_on_or_before_the_as_of() {
        let root = std::env::temp_dir().join(format!(
            "stock-analysis-theme-days-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let market = root.join(KR_ETF_HOLDINGS_DATASET).join("market=KR");
        for (label, committed) in [
            ("2026-10-14", true),
            ("2026-10-16", true),
            ("2026-10-17", false),
        ] {
            let dir = market.join(format!("date={label}"));
            std::fs::create_dir_all(&dir).expect("dir");
            if committed {
                std::fs::write(dir.join("CURRENT"), "1").expect("current");
            }
        }
        let day = |text: &str| crate::time::parse_date(text).expect("a date");
        let at = |limit: Option<i32>| kr_day(&root, limit).expect("read").map(|(label, _)| label);
        assert_eq!(
            at(None).as_deref(),
            Some("2026-10-16"),
            "an uncommitted day is not read"
        );
        assert_eq!(at(Some(day("2026-10-15"))).as_deref(), Some("2026-10-14"));
        assert_eq!(at(Some(day("2026-10-13"))), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
