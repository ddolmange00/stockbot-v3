//! Theme baskets on the atlas — the desk's reader of [`stock_analysis::theme_baskets`] (정민님
//! 2026-10-18 05:4x 9: "테마 = 테마 ETF 편입"; `plan/impl/DESK-1018.md` §5.4).
//!
//! The reading itself (the declared table `config/theme_etfs.v1.json`, the KR holdings and the US
//! N-PORT reports, the name check, the member weights, the as-of) is the shared one — the story
//! inputs' `theme_lead` reads the same function as of a past session; here it is read for now: the
//! newest committed KR holdings day and the reports and symbol-master windows knowable at the
//! instant of the read (lead 2026-10-18: one calculator, no second copy).
//!
//! The set is rebuilt when the table, the master file, the latest KR holdings partition or the
//! US relations / master generations move, looked at every [`LAKE_POLL_US`] at most; this module
//! keeps that cache and the atlas' JSON views of the set.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use stock_analysis::theme_baskets::{self, Sources};
pub use stock_analysis::theme_baskets::{
    ETP_MASTER, Receipt, THEME_CONFIG, Theme, ThemeMember, ThemePart, ThemeSet,
};
use stock_domain::canonical::RELATIONS_DATASET;
use stock_domain::lake::LAKE_CANONICAL;

use super::lake::LAKE_POLL_US;
use super::supply::{generations, us_ticker};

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
        let kr_day = match theme_baskets::kr_day(&self.analysis(), None)? {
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
                blank: Some(format!(
                    "THEME_SOURCE_UNREADABLE — 테마 원천을 읽지 못함: {error}"
                )),
                ..ThemeSet::default()
            },
            Ok(_) => self.read(now_us.saturating_mul(1_000)),
        };
        self.key = Some(key);
        let changed = *self.set != set;
        self.set = Arc::new(set);
        changed
    }

    /// The shared reading (module doc) for now: the newest KR holdings day, the US funds resolved
    /// under the runner's symbol provider.
    fn read(&self, now_ns: i64) -> ThemeSet {
        let (table, etp_master) = (self.root.join(THEME_CONFIG), self.root.join(ETP_MASTER));
        let (analysis, canonical) = (self.analysis(), self.canonical());
        theme_baskets::read(
            Sources {
                table: &table,
                etp_master: &etp_master,
                analysis: &analysis,
                canonical: &canonical,
            },
            None,
            now_ns,
            crate::composition::runner_inputs::SYMBOL_PROVIDER,
            &us_ticker,
        )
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
