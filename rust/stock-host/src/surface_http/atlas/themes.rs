//! Theme baskets — which instruments a theme holds, from the theme ETFs' own holdings
//! (정민님 2026-10-18 05:4x 9: "테마 = 테마 ETF 편입"; `plan/impl/DESK-1018.md` §5.4).
//!
//! ```text
//!  config/theme_etfs.v1.json ──┬── KR codes ──▶ analysis kr_etf_holdings.v1 (latest Seoul day, KIS FHKST121600C0)
//!   (themes, declared by hand) │                  name checked against data/state/kr_etp_master.json
//!                              └── US tickers ─▶ canonical relations source=sec_nport (latest live report)
//!                                                 ticker → fund via the US symbol master
//!                                 ▼
//!                       ThemeSet: theme × member × weight (bp) × ETFs  ──▶ atlas models
//! ```
//!
//! # Rules (no name-rule classification — the table decides which ETF is which theme)
//!
//! * A KR fund is read only when the KIS public master's name of its code contains the table's
//!   `name_contains` (spaces ignored); else its receipt is `NAME_MISMATCH` (or `NOT_IN_MASTER`,
//!   `MASTER_UNREADABLE`), the same rule as `config/kr_sector_etfs.json`. Its components = the
//!   latest committed day's `COMPONENT` rows of a read (`OK`) answer with a component code and a
//!   weight; a fund without a read answer that day is `NOT_READ`.
//! * A US fund is read only when its ticker resolves through the US symbol master to a fund with
//!   N-PORT holdings knowable now ([`stock_analysis::nport_models::load_fund_view`]); else
//!   `NOT_IN_MASTER` / `NOT_IN_NPORT`. Its holdings = the latest report's lines with a resolved
//!   ticker, `EC` (equity) with a weight.
//! * A member's theme weight = the mean of its weights (percent of the fund) over the theme's read
//!   funds **that hold it** — a fund that does not hold it is not a zero — in basis points, rounded;
//!   `etfs` = how many held it. Members order by weight, then code.
//! * As-of: KR = the holdings' Seoul day; US = the newest report date among the theme's read funds
//!   (N-PORT is public about 60 days after the quarter — `nport_models::lag_sentence`).
//!
//! The set is rebuilt when the table, the master file, the latest KR holdings partition or the
//! US relations / master generations move, looked at every [`LAKE_POLL_US`] at most.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::Value;
use stock_domain::canonical::RELATIONS_DATASET;
use stock_domain::lake::LAKE_CANONICAL;
use stock_domain::market::MarketId;
use stock_symbol::{ResolveQuery, Resolver, SymbolMaster};

use super::lake::LAKE_POLL_US;
use super::supply::{generations, us_ticker};

/// The declared table, below the repository root.
pub const THEME_CONFIG: &str = "config/theme_etfs.v1.json";
/// The KIS public ETP master the KR names are checked against (`stockbot_io` `etp_universe.v1`).
pub const ETP_MASTER: &str = "data/state/kr_etp_master.json";
/// The table's schema.
pub const THEME_SCHEMA: &str = "theme_etf_set.v1";
/// Holdings a US fund contributes at most (its largest by weight).
pub const US_TOP_HOLDINGS: usize = 200;

#[derive(Debug, Deserialize)]
struct Table {
    schema: String,
    themes: Vec<TableTheme>,
}

#[derive(Debug, Deserialize)]
struct TableTheme {
    id: String,
    ko: String,
    #[serde(default)]
    kr: Vec<TableKr>,
    #[serde(default)]
    us: Vec<TableUs>,
}

#[derive(Debug, Deserialize)]
struct TableKr {
    code: String,
    name_contains: String,
}

#[derive(Debug, Deserialize)]
struct TableUs {
    ticker: String,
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
#[derive(Clone, Debug, PartialEq, Eq)]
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

/// The themes as last read.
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
}

/// Spaces removed (the name rule ignores them).
fn squash(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// A fixed-point `(raw, scale)` as basis points of a percent (`12.34` % → 1,234 bp).
fn bp_of(raw: i64, scale: u8) -> i64 {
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

/// The KR ETP master's names (`symbols[].symbol → name`), or why not.
fn etp_names(path: &Path) -> Result<BTreeMap<String, String>, String> {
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

/// The newest committed `date=` partition of the KR holdings below `analysis`, as `(label, day)`.
fn latest_kr_day(analysis: &Path) -> Result<Option<(String, i32)>, String> {
    let dir = analysis
        .join(stock_lake::analysis_schema::KR_ETF_HOLDINGS_DATASET)
        .join("market=KR");
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut best: Option<String> = None;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(label) = name.strip_prefix("date=") else {
            continue;
        };
        if stock_lake::layout::read_current(&entry.path())
            .map_err(|e| format!("{name}: {e}"))?
            .is_some()
            && best.as_deref().is_none_or(|b| label > b)
        {
            best = Some(label.to_string());
        }
    }
    best.map(|label| {
        stock_analysis::time::parse_date(&label)
            .map(|day| (label.clone(), day))
            .map_err(|e| format!("date={label}: {e}"))
    })
    .transpose()
}

/// What a read depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    table: Option<(u64, Option<std::time::SystemTime>)>,
    master: Option<(u64, Option<std::time::SystemTime>)>,
    kr_day: Option<(String, u64)>,
    nport: Vec<(String, u64)>,
    us_master: Vec<(String, u64)>,
}

fn stamp(path: &Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

/// Reads the theme set, keeping it until an input moves.
#[derive(Debug)]
pub struct ThemeReader {
    root: PathBuf,
    key: Option<Result<Key, String>>,
    last_poll_us: Option<i64>,
    /// The current set.
    pub set: Arc<ThemeSet>,
}

impl ThemeReader {
    /// A reader over the repository at `root`; nothing is read until [`ThemeReader::poll`].
    pub fn new(root: &Path) -> ThemeReader {
        ThemeReader {
            root: root.to_path_buf(),
            key: None,
            last_poll_us: None,
            set: Arc::new(ThemeSet::default()),
        }
    }

    fn canonical(&self) -> PathBuf {
        self.root.join("data").join(LAKE_CANONICAL)
    }

    fn analysis(&self) -> PathBuf {
        self.root.join("data").join(stock_analysis::ANALYSIS_LAKE)
    }

    fn current_key(&self) -> Result<Key, String> {
        let kr_day = match latest_kr_day(&self.analysis())? {
            Some((label, _)) => {
                let dir = self
                    .analysis()
                    .join(stock_lake::analysis_schema::KR_ETF_HOLDINGS_DATASET)
                    .join("market=KR")
                    .join(format!("date={label}"));
                let generation = stock_lake::layout::read_current(&dir)
                    .map_err(|e| format!("date={label}: {e}"))?
                    .unwrap_or(0);
                Some((label, generation))
            }
            None => None,
        };
        Ok(Key {
            table: stamp(&self.root.join(THEME_CONFIG)),
            master: stamp(&self.root.join(ETP_MASTER)),
            kr_day,
            nport: generations(
                &self
                    .canonical()
                    .join(RELATIONS_DATASET)
                    .join("source=sec_nport"),
            )?,
            us_master: generations(
                &self
                    .canonical()
                    .join(stock_symbol::arrow_io::DATASET)
                    .join("market=US"),
            )?,
        })
    }

    /// Looks at the inputs when due; `true` when the set changed.
    pub fn poll(&mut self, now_us: i64) -> bool {
        let due = self
            .last_poll_us
            .is_none_or(|last| now_us < last || now_us - last >= LAKE_POLL_US);
        if !due {
            return false;
        }
        self.last_poll_us = Some(now_us);
        let key = self.current_key();
        if self.key.as_ref() == Some(&key) {
            return false;
        }
        let set = match &key {
            Err(error) => ThemeSet {
                blank: Some(format!("테마 원천을 읽지 못함 — {error}")),
                ..ThemeSet::default()
            },
            Ok(_) => self.read(now_us.saturating_mul(1_000)),
        };
        self.key = Some(key);
        let changed = *self.set != set;
        self.set = Arc::new(set);
        changed
    }

    fn read(&self, now_ns: i64) -> ThemeSet {
        let table_path = self.root.join(THEME_CONFIG);
        let table: Table = match std::fs::read_to_string(&table_path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Table>(&t).map_err(|e| e.to_string()))
        {
            Ok(table) if table.schema == THEME_SCHEMA => table,
            Ok(table) => {
                return ThemeSet {
                    blank: Some(format!(
                        "{THEME_CONFIG}: schema {} (읽는 판 {THEME_SCHEMA})",
                        table.schema
                    )),
                    ..ThemeSet::default()
                };
            }
            Err(error) => {
                return ThemeSet {
                    blank: Some(format!("{THEME_CONFIG} 를 읽지 못함 — {error}")),
                    ..ThemeSet::default()
                };
            }
        };
        let names = etp_names(&self.root.join(ETP_MASTER));
        let kr_day = latest_kr_day(&self.analysis());
        let kr_rows = match &kr_day {
            Ok(Some((_, day))) => stock_analysis::kr_etf_holdings::read_day(&self.analysis(), *day)
                .map_err(|e| e.to_string()),
            Ok(None) => Err(
                "kr_etf_holdings.v1 에 커밋된 날이 없음(stock-filings kis-etf-holdings 수집 전)"
                    .to_string(),
            ),
            Err(e) => Err(e.clone()),
        };
        let us_master = stock_symbol::arrow_io::load_committed(&self.canonical(), MarketId::Us)
            .map_err(|e| e.to_string());
        let mut receipts = Vec::new();
        let mut themes = Vec::new();
        for theme in &table.themes {
            let (kr, kr_receipts) = self.kr_part(theme, &names, &kr_rows, &kr_day);
            let (us, us_receipts) = self.us_part(theme, &us_master, now_ns);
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

    fn kr_part(
        &self,
        theme: &TableTheme,
        names: &Result<BTreeMap<String, String>, String>,
        rows: &Result<Vec<stock_analysis::kr_etf_holdings::EtfRow>, String>,
        day: &Result<Option<(String, i32)>, String>,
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
                    && r.status.as_deref() == Some(stock_analysis::kr_etf_holdings::OK)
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
                .filter(|r| r.etf_code == declared.code && r.row_kind == "COMPONENT")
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

    fn us_part(
        &self,
        theme: &TableTheme,
        master: &Result<SymbolMaster, String>,
        now_ns: i64,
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
                .resolve(&ResolveQuery::any_venue(
                    crate::composition::runner_inputs::SYMBOL_PROVIDER,
                    &declared.ticker,
                    now_ns,
                ))
                .instrument()
                .map(|id| id.as_str().to_owned())
            else {
                receipts.push(receipt(
                    &declared.ticker,
                    "NOT_IN_MASTER",
                    Some("미장 심볼 마스터가 이 시각의 티커를 모름".to_string()),
                ));
                continue;
            };
            let tickers = |id: &str| us_ticker(master, id);
            let view = stock_analysis::nport_models::load_fund_view(
                &self.canonical(),
                &fund_id,
                &tickers,
                now_ns,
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
}

/// `themes` of `ui.sector_graph.v1` for `market`: every declared theme with its members on the
/// map's roster (`on_roster`), `[code, weight_bp, etfs]` rows, largest weight first.
pub fn graph_json(set: &ThemeSet, market: &str, on_roster: impl Fn(&str) -> bool) -> Value {
    Value::Array(
        set.themes
            .iter()
            .map(|t| {
                let part = t.part(market);
                let members: Vec<Value> = part
                    .members
                    .iter()
                    .filter(|m| on_roster(&m.code))
                    .map(|m| serde_json::json!([m.code, m.weight_bp, m.etfs]))
                    .collect();
                let mut row = serde_json::json!({
                    "id": t.id,
                    "ko": t.ko,
                    "as_of": part.as_of,
                    "funds_read": part.funds_read,
                    "funds_declared": part.funds_declared,
                    "member_columns": ["code", "weight_bp", "etfs"],
                    "members": members,
                });
                crate::surface_http::blank::reason_nulls(&mut row, |key: &str| match key {
                    "as_of" if part.funds_declared == 0 => crate::surface_http::blank::not_applicable(
                        "이 시장에는 이 테마의 선언 ETF 가 없음(config/theme_etfs.v1.json parity)",
                    ),
                    _ => crate::surface_http::blank::unjudgeable(
                        "선언 ETF 를 하나도 읽지 못함 — theme_receipts 참고",
                        "테마 ETF 보유(kr_etf_holdings.v1 · relations sec_nport)",
                        "값 없음",
                    ),
                });
                row
            })
            .collect(),
    )
}

/// `theme_receipts` of the models: status counts and every fund that was not read, with why.
pub fn receipts_json(set: &ThemeSet, market: &str) -> Value {
    let mine: Vec<&Receipt> = set.receipts.iter().filter(|r| r.market == market).collect();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &mine {
        *counts.entry(r.status).or_default() += 1;
    }
    serde_json::json!({
        "counts": counts,
        "not_read": mine
            .iter()
            .filter(|r| r.status != "OK")
            .map(|r| serde_json::json!({"theme": r.theme, "fund": r.fund, "status": r.status, "detail": r.detail}))
            .collect::<Vec<_>>(),
        "blank_reason": set.blank,
    })
}

/// `themes` of `ui.relationship_graph.v1`: the themes `code` is a member of, each with its weight,
/// the funds that hold it and its largest `peers` other members on the roster (`name`).
pub fn focus_json(
    set: &ThemeSet,
    market: &str,
    code: &str,
    peers: usize,
    name: impl Fn(&str) -> Option<String>,
) -> Value {
    Value::Array(
        set.of(market, code)
            .into_iter()
            .map(|(t, m)| {
                let part = t.part(market);
                let peers: Vec<Value> = part
                    .members
                    .iter()
                    .filter(|p| p.code != code)
                    .filter_map(|p| {
                        let n = name(&p.code)?;
                        Some(serde_json::json!({"code": p.code, "name": n, "weight_bp": p.weight_bp, "etfs": p.etfs}))
                    })
                    .take(peers)
                    .collect();
                serde_json::json!({
                    "id": t.id,
                    "ko": t.ko,
                    "weight_bp": m.weight_bp,
                    "etfs": m.etfs,
                    "funds_read": part.funds_read,
                    "as_of": part.as_of,
                    "peers": peers,
                    "members_total": part.members.len(),
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_weight_is_the_mean_over_the_funds_that_hold_it() {
        let funds = vec![
            vec![("005930".to_string(), 2_000), ("000660".to_string(), 1_000)],
            vec![("000660".to_string(), 3_000)],
            vec![],
        ];
        let members = fold(&funds);
        assert_eq!(
            members,
            vec![
                ThemeMember {
                    code: "000660".into(),
                    weight_bp: 2_000,
                    etfs: 2
                },
                ThemeMember {
                    code: "005930".into(),
                    weight_bp: 2_000,
                    etfs: 1
                },
            ]
        );
        // Two lines of one code in a fund are one holding.
        let doubled = fold(&[vec![("A".to_string(), 100), ("A".to_string(), 50)]]);
        assert_eq!(doubled[0].weight_bp, 150);
    }

    #[test]
    fn bp_and_names() {
        assert_eq!(bp_of(1234, 2), 1234);
        assert_eq!(bp_of(5, 0), 500);
        assert_eq!(squash(" KODEX  반도체 "), "KODEX반도체");
        let set = ThemeSet {
            themes: vec![Theme {
                id: "SEMICONDUCTOR".into(),
                ko: "반도체".into(),
                kr: ThemePart {
                    members: vec![ThemeMember {
                        code: "005930".into(),
                        weight_bp: 2_500,
                        etfs: 3,
                    }],
                    funds_read: 3,
                    funds_declared: 4,
                    as_of: Some("2026-10-19".into()),
                },
                us: ThemePart {
                    members: vec![],
                    funds_read: 0,
                    funds_declared: 2,
                    as_of: None,
                },
            }],
            ..ThemeSet::default()
        };
        assert_eq!(set.of("KR", "005930").len(), 1);
        assert!(set.of("US", "005930").is_empty());
    }
}
