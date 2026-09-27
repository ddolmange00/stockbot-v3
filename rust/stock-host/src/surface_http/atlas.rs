//! 지도·자료실 read models (`plan/UI.md` §5.7, §21): "무엇이 무엇과 연결돼
//! 있고, 봇은 무엇을 아는가".
//!
//! | model | route | what |
//! |---|---|---|
//! | `ui.market_map.v1` | `GET /api/v1/atlas/map?market=KR\|US` | every listed instrument of a market, its group memberships, coordinates, what the runner holds on it |
//! | `ui.relationship_graph.v1` | `GET /api/v1/atlas/relations?market=&code=&depth=1\|2` | one instrument, its groups and links (and at depth 2 their members), what the lake and the runner know of it |
//! | `ui.knowledge.v1` | `GET /api/v1/atlas/knowledge` | knowledge items |
//! | `ui.report_library.v1` | `GET /api/v1/atlas/library` | broker-report records, inbox |
//!
//! **Connections are memberships a producer published, never a score.** Two
//! instruments are connected when they share a group the producer assigned —
//! the KIS index-industry axis (KR), the NASDAQ screener sector and industry
//! (US), the sector-fund holdings (US SPDR · KR TIGER 200 sectors, observation only, decision weight
//! 0) — or when the linked-asset producer published an active link between
//! them. Which of those are connections, and why, is stated once per model in
//! `link_kinds`; the desk only matches those columns. There is no relation
//! strength, correlation or transmission anywhere: those producers do not
//! exist, and the models say so in `gaps`. A group the producer did not assign
//! (`UNASSIGNED` — no KIS classification, no screener sector) is placed on the
//! map but connects nothing (`connects: false`): not having a sector is not a
//! relation.
//!
//! **What the bot knows** comes from two read-only sources: the committed
//! `D1` bars in the lake ([`lake`]) and the Rust runner (§16 adapter — the
//! instruments a deployment names, open candidates, open positions).
//!
//! The members, groups and layout are rebuilt only when a member source
//! changes; the runner facts are compared every tick and a market's map is
//! republished only when they moved.

pub mod lake;
pub mod layout;
pub mod library;
pub mod sources;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use self::lake::LakeCoverage;
use self::layout::Layout;
use self::library::{Knowledge, Library};
use self::sources::{
    Holdings, KrMaster, Links, Screener, SectorNames, Stamp, UsUniverse, ValueMaster, Watched,
};
use super::briefing::NameIndex;
use super::envelope::SourceFile;
use super::models::ModelOutput;
use super::runtime::RuntimeRead;
use crate::legacy_import::SourceStatus;

/// `ui.market_map.v1`.
pub const MARKET_MAP: &str = "ui.market_map.v1";
/// `ui.relationship_graph.v1`.
pub const RELATIONSHIP_GRAPH: &str = "ui.relationship_graph.v1";
/// `ui.knowledge.v1`.
pub const KNOWLEDGE: &str = "ui.knowledge.v1";
/// `ui.report_library.v1`.
pub const REPORT_LIBRARY: &str = "ui.report_library.v1";
/// Members of one group a depth-2 answer carries (cap descending, then code).
pub const PEER_CAP: usize = 20;
/// The map's row columns, in order.
pub const COLUMNS: [&str; 11] = [
    "code", "name", "board", "sector", "industry", "fund", "mcap", "x", "y", "r", "bot",
];

const UNASSIGNED: &str = "UNASSIGNED";

/// The contract gaps both markets state (same fields, same sentences).
fn gaps() -> Vec<Value> {
    [
        ("day_change", "오늘 등락 — 전 종목 등락을 내는 생산자가 없음(수집기는 관심 종목만 받고, 일봉 등락 값은 게시되지 않음)"),
        ("business_relations", "사업 관계(고객·공급·경쟁·지분) — 관계 그래프를 만드는 생산자가 없음"),
        ("market_transmission", "시장 반응 전파 강도 — 일봉 원장 기반 전파를 산출하는 생산자가 없음"),
        ("theme_exposure", "테마·키워드 노출도 — 테마 분류 생산자가 없음"),
        ("instrument_capability", "종목별 데이터 능력 상태 — 러너가 종목 단위로 게시하지 않음(서비스 단위 누락 목록은 시스템 페이지)"),
    ]
    .into_iter()
    .map(|(field, reason)| json!({"field": field, "reason": reason}))
    .collect()
}

/// Which group a membership is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
    /// KIS index industry (KR) · NASDAQ sector (US).
    Sector,
    /// NASDAQ industry (US).
    Industry,
    /// Sector fund (US SPDR Select Sector · KR TIGER 200 sector ETF).
    Fund,
}

impl GroupKind {
    /// `SECTOR` · `INDUSTRY` · `SECTOR_ETF`.
    pub const fn code(self) -> &'static str {
        match self {
            GroupKind::Sector => "SECTOR",
            GroupKind::Industry => "INDUSTRY",
            GroupKind::Fund => "SECTOR_ETF",
        }
    }
}

/// One group of a market.
#[derive(Clone, Debug)]
pub struct Group {
    /// Stable id (`KR:0013`, `US:Technology`, `US:I:Semiconductors`, `XLK`).
    pub id: String,
    /// Producer code (KIS code, label, fund ticker).
    pub code: String,
    /// Display name (`None` when the producer gave none).
    pub name: Option<String>,
    /// `OK` · `UNRESOLVED` (a code without a published name) · `UNASSIGNED`.
    pub name_status: &'static str,
    /// Whether sharing it is a connection.
    pub connects: bool,
    /// Member node indices, cap descending then code.
    pub members: Vec<usize>,
    /// The fund's own as-of date.
    pub as_of: Option<String>,
}

/// One instrument of a market.
#[derive(Clone, Debug)]
pub struct Node {
    /// KR code / US ticker.
    pub code: String,
    /// Name.
    pub name: String,
    /// Board / exchange.
    pub board: String,
    /// Market cap (KR 억원, US whole USD).
    pub cap: Option<i64>,
    /// Sector group index.
    pub sector: usize,
    /// Industry group index.
    pub industry: Option<usize>,
    /// Fund group index.
    pub fund: Option<usize>,
}

/// One market's members, groups and layout.
#[derive(Clone, Debug)]
pub struct MarketGraph {
    /// `KR` / `US`.
    pub market: &'static str,
    /// Nodes, code order.
    pub nodes: Vec<Node>,
    /// Code → node index.
    pub by_code: HashMap<String, usize>,
    /// Sector groups.
    pub sectors: Vec<Group>,
    /// Industry groups (US).
    pub industries: Vec<Group>,
    /// Fund groups (US SPDR · KR sector ETFs).
    pub funds: Vec<Group>,
    /// Coordinates (groups = sectors).
    pub layout: Layout,
    /// `KRW_100M` · `USD`.
    pub mcap_unit: &'static str,
    /// Why the market has no members (`None` = it has).
    pub blank_reason: Option<String>,
    /// Why `industries` is empty.
    pub industries_blank_reason: Option<String>,
    /// Why `funds` is empty.
    pub funds_blank_reason: Option<String>,
    /// `link_kinds`.
    pub link_kinds: Vec<Value>,
    /// `sources_as_of`.
    pub sources_as_of: Vec<Value>,
    /// Member-source `source.files`.
    pub files: Vec<SourceFile>,
    /// Rows the member sources refused.
    pub defects: Vec<Value>,
}

impl MarketGraph {
    fn group(&self, kind: GroupKind, index: usize) -> &Group {
        match kind {
            GroupKind::Sector => &self.sectors[index],
            GroupKind::Industry => &self.industries[index],
            GroupKind::Fund => &self.funds[index],
        }
    }

    fn groups_of(&self, node: &Node) -> Vec<(GroupKind, usize)> {
        let mut out = vec![(GroupKind::Sector, node.sector)];
        out.extend(node.industry.map(|i| (GroupKind::Industry, i)));
        out.extend(node.fund.map(|i| (GroupKind::Fund, i)));
        out
    }
}

fn stamp_json(source: &str, stamp: Option<&Stamp>, blank: Option<String>) -> Value {
    json!({
        "source": source,
        "as_of": stamp.and_then(|s| s.as_of.clone()),
        "fetched_at": stamp.and_then(|s| s.fetched_at.clone()),
        "blank_reason": blank,
    })
}

/// Sorts member indices cap descending (unknown last), then code.
fn sort_members(nodes: &[Node], members: &mut [usize]) {
    members.sort_by(|&a, &b| {
        let (na, nb) = (&nodes[a], &nodes[b]);
        match (na.cap, nb.cap) {
            (Some(x), Some(y)) if x != y => y.cmp(&x),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            _ => na.code.cmp(&nb.code),
        }
    });
}

fn cap_sum(nodes: &[Node], members: &[usize]) -> (usize, Option<i64>) {
    let known: Vec<i64> = members.iter().filter_map(|&i| nodes[i].cap).collect();
    let sum = (!known.is_empty()).then(|| known.iter().fold(0i64, |a, b| a.saturating_add(*b)));
    (known.len(), sum)
}

/// Orders groups for publication: cap sum descending, then id; unassigned last.
fn order_groups(nodes: &[Node], groups: &mut Vec<Group>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..groups.len()).collect();
    order.sort_by(|&a, &b| {
        let (ga, gb) = (&groups[a], &groups[b]);
        let key = |g: &Group| {
            (
                g.name_status == UNASSIGNED,
                std::cmp::Reverse(cap_sum(nodes, &g.members).1.unwrap_or(0)),
            )
        };
        key(ga).cmp(&key(gb)).then(ga.id.cmp(&gb.id))
    });
    let mut remap = vec![0usize; groups.len()];
    for (new, &old) in order.iter().enumerate() {
        remap[old] = new;
    }
    let mut taken: Vec<Option<Group>> = groups.drain(..).map(Some).collect();
    for &old in &order {
        groups.extend(taken[old].take());
    }
    remap
}

fn link_kind(
    kind: &str,
    column: Option<&str>,
    label: &str,
    status: &str,
    basis: &str,
    blank: Option<String>,
) -> Value {
    json!({"kind": kind, "column": column, "label": label, "status": status, "basis": basis, "blank_reason": blank})
}

/// One fund group per published fund (ticker order, as the file lists them).
fn fund_groups(held: Option<&Holdings>) -> Vec<Group> {
    held.map(|h| {
        h.funds
            .iter()
            .map(|f| Group {
                id: f.ticker.clone(),
                code: f.ticker.clone(),
                name: Some(f.name.clone()).filter(|n| !n.is_empty()),
                name_status: if f.name.is_empty() {
                    "UNRESOLVED"
                } else {
                    "OK"
                },
                connects: true,
                members: Vec::new(),
                as_of: f.as_of.clone(),
            })
            .collect()
    })
    .unwrap_or_default()
}

/// The KR graph from the KIS masters and the KR sector-ETF holdings.
fn kr_graph(
    master: &Watched<KrMaster>,
    names: &Watched<SectorNames>,
    values: &Watched<ValueMaster>,
    holdings: &Watched<Holdings>,
    links: &Watched<Links>,
) -> MarketGraph {
    let master_missing =
        "KR 종목 마스터 캐시 없음(kis_sector_master.json — 스캔/앱 최초 기동 후 생성)";
    let names_missing = "KR 업종명 캐시 없음(kis_sector_names.json) — 업종은 코드로만 보임";
    let values_missing = "KR 밸류 마스터 없음(kis_value_master.json) — KR 시총 전부 비어 있음";
    let holdings_missing = "국장 섹터 ETF 편입 관측 없음(kr_sector_etf_holdings.json — sector_etf_holdings 작업 미가동)";
    let mut defects = Vec::new();
    let mut nodes = Vec::new();
    let mut sector_index: BTreeMap<String, usize> = BTreeMap::new();
    let mut sectors: Vec<Group> = Vec::new();
    let names_map = names.outcome.loaded().map(|n| &n.names);
    let caps = values.outcome.loaded().map(|v| &v.caps);
    let held = holdings.outcome.loaded();
    let mut funds = fund_groups(held);
    if let Some(master) = master.outcome.loaded() {
        for (code, reason) in &master.defects {
            defects.push(json!({"code": code, "reason": reason}));
        }
        for member in &master.members {
            let (key, name, status, connects) = match &member.sector {
                None => (UNASSIGNED.to_string(), None, UNASSIGNED, false),
                Some(code) => match names_map.and_then(|n| n.get(code)) {
                    Some(name) => (code.clone(), Some(name.clone()), "OK", true),
                    None => (code.clone(), None, "UNRESOLVED", true),
                },
            };
            let index = *sector_index.entry(key.clone()).or_insert_with(|| {
                sectors.push(Group {
                    id: format!("KR:{key}"),
                    code: key.clone(),
                    name,
                    name_status: status,
                    connects,
                    members: Vec::new(),
                    as_of: None,
                });
                sectors.len() - 1
            });
            let fund = held.and_then(|h| h.member_of.get(&member.code)).copied();
            if let Some(f) = fund {
                funds[f].members.push(nodes.len());
            }
            sectors[index].members.push(nodes.len());
            nodes.push(Node {
                code: member.code.clone(),
                name: member.name.clone(),
                board: member.board.clone(),
                cap: caps.and_then(|c| c.get(&member.code)).copied(),
                sector: index,
                industry: None,
                fund,
            });
        }
    }
    let sources_as_of = vec![
        stamp_json(
            "kis_sector_master",
            master.outcome.loaded().map(|m| &m.stamp),
            master.blank(master_missing),
        ),
        stamp_json(
            "kis_sector_names",
            names.outcome.loaded().map(|m| &m.stamp),
            names.blank(names_missing),
        ),
        stamp_json(
            "kis_value_master",
            values.outcome.loaded().map(|m| &m.stamp),
            values.blank(values_missing),
        ),
        stamp_json(
            "kr_sector_etf_holdings",
            held.map(|m| &m.stamp),
            holdings.blank(holdings_missing),
        ),
    ];
    let ambiguous = held.map_or(0, |h| h.ambiguous.len());
    let sector_status = if master.outcome.loaded().is_some() {
        "OK"
    } else {
        "NOT_READY"
    };
    let link_kinds = vec![
        link_kind(
            "SECTOR",
            Some("sector"),
            "같은 업종",
            sector_status,
            "KIS 지수업종 중분류(중분류가 없으면 대분류) — 업종이 없는 종목은 잇지 않음",
            master.blank(master_missing),
        ),
        link_kind(
            "INDUSTRY",
            Some("industry"),
            "같은 세부 업종",
            "UNSUPPORTED",
            "국장 업종 원천은 한 층(KIS 지수업종)뿐",
            Some("국장 세부 업종 원천 없음".to_string()),
        ),
        link_kind(
            "SECTOR_ETF",
            Some("fund"),
            "같은 섹터 ETF",
            if held.is_some() { "OK" } else { "NOT_READY" },
            "KRX 200 섹터 ETF(TIGER 200 섹터 계열) 편입 — 관측 전용 · 판단 가중 0 · 코스피200 구성 종목만(두 펀드에 든 종목은 잇지 않음)",
            holdings.blank(holdings_missing).or_else(|| {
                (ambiguous > 0)
                    .then(|| format!("두 펀드에 든 종목 {ambiguous}개는 어느 펀드에도 잇지 않음"))
            }),
        ),
        links_kind(links),
    ];
    let funds_blank = holdings.blank(holdings_missing);
    finish(
        "KR",
        nodes,
        sectors,
        Vec::new(),
        funds,
        "KRW_100M",
        master.blank(master_missing),
        Some("국장 세부 업종 원천 없음 — 업종은 KIS 지수업종 한 층".to_string()),
        funds_blank,
        link_kinds,
        sources_as_of,
        vec![
            master.file(master_missing),
            names.file(names_missing),
            values.file(values_missing),
            holdings.file(holdings_missing),
            links.file(LINKS_MISSING),
        ],
        defects,
    )
}

const LINKS_MISSING: &str =
    "연계 자산 관계 파일 없음(linked_ideas.json — 데스크 시장 데이터 갱신이 만듦)";

fn links_kind(links: &Watched<Links>) -> Value {
    let (status, blank) = match links.outcome.loaded() {
        Some(l) if !l.rows.is_empty() => ("OK", None),
        Some(l) => (
            "EMPTY",
            l.blank_reason
                .clone()
                .or_else(|| Some("활성 연계 관계 없음".to_string())),
        ),
        None => ("NOT_READY", links.blank(LINKS_MISSING)),
    };
    link_kind(
        "LINKED",
        None,
        "연계 자산",
        status,
        "연계 자산 등록 — 1차 근거로 활성화된 관계만",
        blank,
    )
}

/// The US graph from the universe master, the screener and the SPDR holdings.
fn us_graph(
    universe: &Watched<UsUniverse>,
    screener: &Watched<Screener>,
    holdings: &Watched<Holdings>,
    links: &Watched<Links>,
) -> MarketGraph {
    let universe_missing =
        "미장 유니버스 마스터 없음(us_universe_master.json — 분석 워커 기동 후 생성)";
    let screener_missing = "NASDAQ 스크리너 캐시 없음(nasdaq_screener.json — 미장 스캔이 만듦) — 미장 섹터·시총 비어 있음";
    let holdings_missing = "SPDR 섹터 ETF 보유 관측 없음(us_sector_etf_holdings.json — 수집 슬롯 미가동 또는 약관 확인 전 OFF)";
    let rows = screener.outcome.loaded().map(|s| &s.rows);
    let held = holdings.outcome.loaded();
    let mut nodes = Vec::new();
    let mut sectors: Vec<Group> = Vec::new();
    let mut industries: Vec<Group> = Vec::new();
    let mut funds: Vec<Group> = fund_groups(held);
    let mut sector_index: BTreeMap<String, usize> = BTreeMap::new();
    let mut industry_index: BTreeMap<String, usize> = BTreeMap::new();
    if let Some(universe) = universe.outcome.loaded() {
        for member in &universe.members {
            let row = rows.and_then(|r| r.get(&member.code));
            let sector_label = row.and_then(|r| r.sector.clone());
            let key = sector_label
                .clone()
                .unwrap_or_else(|| UNASSIGNED.to_string());
            let sector = *sector_index.entry(key.clone()).or_insert_with(|| {
                sectors.push(Group {
                    id: format!("US:{key}"),
                    code: key.clone(),
                    name: sector_label.clone(),
                    name_status: if sector_label.is_some() {
                        "OK"
                    } else {
                        UNASSIGNED
                    },
                    connects: sector_label.is_some(),
                    members: Vec::new(),
                    as_of: None,
                });
                sectors.len() - 1
            });
            let industry = row.and_then(|r| r.industry.clone()).map(|label| {
                *industry_index.entry(label.clone()).or_insert_with(|| {
                    industries.push(Group {
                        id: format!("US:I:{label}"),
                        code: label.clone(),
                        name: Some(label.clone()),
                        name_status: "OK",
                        connects: true,
                        members: Vec::new(),
                        as_of: None,
                    });
                    industries.len() - 1
                })
            });
            let fund = held.and_then(|h| h.member_of.get(&member.code)).copied();
            let index = nodes.len();
            sectors[sector].members.push(index);
            if let Some(i) = industry {
                industries[i].members.push(index);
            }
            if let Some(f) = fund {
                funds[f].members.push(index);
            }
            nodes.push(Node {
                code: member.code.clone(),
                name: member.name.clone(),
                board: member.board.clone(),
                cap: row.and_then(|r| r.market_cap_usd),
                sector,
                industry,
                fund,
            });
        }
    }
    let screener_ok = screener.outcome.loaded().is_some();
    let sources_as_of = vec![
        stamp_json(
            "us_universe_master",
            universe.outcome.loaded().map(|m| &m.stamp),
            universe.blank(universe_missing),
        ),
        stamp_json(
            "nasdaq_screener",
            screener.outcome.loaded().map(|m| &m.stamp),
            screener.blank(screener_missing),
        ),
        stamp_json(
            "us_sector_etf_holdings",
            held.map(|m| &m.stamp),
            holdings.blank(holdings_missing),
        ),
    ];
    let ambiguous = held.map_or(0, |h| h.ambiguous.len());
    let link_kinds = vec![
        link_kind(
            "SECTOR",
            Some("sector"),
            "같은 섹터",
            if screener_ok { "OK" } else { "NOT_READY" },
            "NASDAQ 스크리너 섹터(12분류, 미장 섹터 정본) — 섹터가 없는 종목은 잇지 않음",
            screener.blank(screener_missing),
        ),
        link_kind(
            "INDUSTRY",
            Some("industry"),
            "같은 세부 업종",
            if screener_ok { "OK" } else { "NOT_READY" },
            "NASDAQ 스크리너 세부 업종",
            screener.blank(screener_missing),
        ),
        link_kind(
            "SECTOR_ETF",
            Some("fund"),
            "같은 섹터 ETF",
            if held.is_some() { "OK" } else { "NOT_READY" },
            "SPDR 섹터 ETF 편입 — 관측 전용 · 판단 가중 0 · S&P 500 구성 종목만(두 펀드에 든 종목은 잇지 않음)",
            holdings.blank(holdings_missing).or_else(|| {
                (ambiguous > 0)
                    .then(|| format!("두 펀드에 든 종목 {ambiguous}개는 어느 펀드에도 잇지 않음"))
            }),
        ),
        links_kind(links),
    ];
    let industries_blank = (!screener_ok).then(|| screener_missing.to_string());
    let funds_blank = holdings.blank(holdings_missing);
    finish(
        "US",
        nodes,
        sectors,
        industries,
        funds,
        "USD",
        universe.blank(universe_missing),
        industries_blank,
        funds_blank,
        link_kinds,
        sources_as_of,
        vec![
            universe.file(universe_missing),
            screener.file(screener_missing),
            holdings.file(holdings_missing),
            links.file(LINKS_MISSING),
        ],
        Vec::new(),
    )
}

#[allow(clippy::too_many_arguments)]
fn finish(
    market: &'static str,
    nodes: Vec<Node>,
    mut sectors: Vec<Group>,
    mut industries: Vec<Group>,
    mut funds: Vec<Group>,
    mcap_unit: &'static str,
    blank_reason: Option<String>,
    industries_blank_reason: Option<String>,
    funds_blank_reason: Option<String>,
    link_kinds: Vec<Value>,
    sources_as_of: Vec<Value>,
    files: Vec<SourceFile>,
    defects: Vec<Value>,
) -> MarketGraph {
    let mut nodes = nodes;
    for group in sectors
        .iter_mut()
        .chain(industries.iter_mut())
        .chain(funds.iter_mut())
    {
        sort_members(&nodes, &mut group.members);
    }
    let sector_map = order_groups(&nodes, &mut sectors);
    let industry_map = order_groups(&nodes, &mut industries);
    for node in &mut nodes {
        node.sector = sector_map[node.sector];
        node.industry = node.industry.map(|i| industry_map[i]);
    }
    // Funds keep ticker order (their ids are the tickers).
    let radii = layout::radii(&nodes.iter().map(|n| n.cap).collect::<Vec<_>>());
    let members: Vec<Vec<usize>> = sectors.iter().map(|g| g.members.clone()).collect();
    let layout = layout::layout(&members, &radii);
    let by_code = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.code.clone(), i))
        .collect();
    MarketGraph {
        market,
        nodes,
        by_code,
        sectors,
        industries,
        funds,
        layout,
        mcap_unit,
        blank_reason,
        industries_blank_reason,
        funds_blank_reason,
        link_kinds,
        sources_as_of,
        files,
        defects,
    }
}

/// What the runner holds on one instrument.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct BotState {
    /// A deployment's shadow config names it.
    pub bound: bool,
    /// Open candidates: `(candidate_id, state, entry_state, strategy_id)`.
    pub candidates: Vec<(String, String, Option<String>, String)>,
    /// Open positions.
    pub held: u32,
}

/// The runner facts of one market.
#[derive(Clone, Debug, PartialEq)]
pub struct BotFacts {
    /// `runtime_source` (§16 header).
    pub source: Value,
    /// `READY` · `NOT_READY` · `NOT_CONFIGURED`.
    pub status: &'static str,
    /// Venue symbol → state.
    pub per_code: BTreeMap<String, BotState>,
    /// The runner's `source.files`.
    pub files: Vec<SourceFile>,
}

fn bot_facts(read: &RuntimeRead, market: &str) -> BotFacts {
    let (source, status) = read.source_block(Some(market));
    let mut per_code: BTreeMap<String, BotState> = BTreeMap::new();
    for (_, m, symbol) in read.instruments.entries() {
        if m == market {
            per_code.entry(symbol.to_string()).or_default().bound = true;
        }
    }
    for facts in read.deployments.iter().filter_map(|d| d.facts.as_ref()) {
        for candidate in &facts.open {
            if read.instruments.market(&candidate.instrument_id) != Some(market) {
                continue;
            }
            let Some(symbol) = read.instruments.symbol(&candidate.instrument_id) else {
                continue;
            };
            let record = &candidate.record;
            per_code
                .entry(symbol.to_string())
                .or_default()
                .candidates
                .push((
                    record.id.as_str().to_string(),
                    record.state.code().to_string(),
                    record.entry.map(|e| e.code().to_string()),
                    record.id.strategy_id().to_string(),
                ));
        }
        for position in &facts.positions {
            if read.instruments.market(&position.instrument_id) != Some(market) {
                continue;
            }
            if let Some(symbol) = read.instruments.symbol(&position.instrument_id) {
                per_code.entry(symbol.to_string()).or_default().held += 1;
            }
        }
    }
    for state in per_code.values_mut() {
        state.candidates.sort();
    }
    BotFacts {
        source,
        status,
        per_code,
        files: read.files(),
    }
}

/// Resolved link ends: which market a code belongs to.
fn resolve_end(kr: &MarketGraph, us: &MarketGraph, code: &str) -> Result<&'static str, String> {
    match (kr.by_code.contains_key(code), us.by_code.contains_key(code)) {
        (true, false) => Ok("KR"),
        (false, true) => Ok("US"),
        (true, true) => Err(format!(
            "{code} 가 국장·미장 명부에 모두 있어 시장을 정할 수 없음"
        )),
        (false, false) => Err(format!("{code} 가 국장·미장 명부에 없음")),
    }
}

/// Everything a relations request reads, rebuilt by the importer thread.
#[derive(Debug)]
pub struct AtlasIndex {
    /// KR graph.
    pub kr: Arc<MarketGraph>,
    /// US graph.
    pub us: Arc<MarketGraph>,
    /// KR runner facts.
    pub bot_kr: BotFacts,
    /// US runner facts.
    pub bot_us: BotFacts,
    /// Lake coverage per market.
    pub lake: BTreeMap<String, lake::MarketCoverage>,
    /// `source.files` of the lake.
    pub lake_file: SourceFile,
    /// The published links and why there are none.
    pub links: Option<Links>,
    /// Why the links are absent.
    pub links_blank: Option<String>,
    /// The links' `source.files` entry.
    pub links_file: SourceFile,
}

impl AtlasIndex {
    fn empty() -> AtlasIndex {
        let empty = |market| {
            Arc::new(finish(
                market,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                "",
                Some("임포터가 아직 한 번도 틱을 마치지 못함".to_string()),
                None,
                None,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            ))
        };
        let bot = BotFacts {
            source: Value::Null,
            status: "NOT_READY",
            per_code: BTreeMap::new(),
            files: Vec::new(),
        };
        AtlasIndex {
            kr: empty("KR"),
            us: empty("US"),
            bot_kr: bot.clone(),
            bot_us: bot,
            lake: BTreeMap::new(),
            lake_file: lake_file(&BTreeMap::new(), "data/lake/canonical/bars"),
            links: None,
            links_blank: None,
            links_file: SourceFile {
                name: "linked_ideas",
                path: "data/state/linked_ideas.json".to_string(),
                mtime: None,
                status: SourceStatus::Missing,
                blank_reason: None,
            },
        }
    }

    fn graph(&self, market: &str) -> Option<&MarketGraph> {
        match market {
            "KR" => Some(&self.kr),
            "US" => Some(&self.us),
            _ => None,
        }
    }

    fn bot(&self, market: &str) -> &BotFacts {
        if market == "KR" {
            &self.bot_kr
        } else {
            &self.bot_us
        }
    }

    /// The links touching `market`, each end resolved.
    fn links_json(&self, market: &str) -> Vec<Value> {
        let Some(links) = &self.links else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for link in &links.rows {
            let a = resolve_end(&self.kr, &self.us, &link.kr_symbol);
            let b = resolve_end(&self.kr, &self.us, &link.linked_symbol);
            let touches =
                matches!(&a, Ok(m) if *m == market) || matches!(&b, Ok(m) if *m == market);
            if !touches {
                continue;
            }
            let end = |code: &str, resolved: &Result<&'static str, String>| match resolved {
                Ok(m) => json!({"market": m, "code": code, "blank_reason": null}),
                Err(reason) => json!({"market": null, "code": code, "blank_reason": reason}),
            };
            out.push(json!({
                "relation_id": link.relation_id,
                "relation_type": link.relation_type,
                "label": link.label,
                "verified_at": link.verified_at,
                "evidence_url": link.evidence_url,
                "a": end(&link.kr_symbol, &a),
                "b": end(&link.linked_symbol, &b),
            }));
        }
        out
    }
}

fn lake_file(markets: &BTreeMap<String, lake::MarketCoverage>, rel: &str) -> SourceFile {
    let reasons: Vec<String> = markets.values().flat_map(|m| m.reasons.clone()).collect();
    let present = markets.values().any(|m| m.present);
    let (status, blank) = if !reasons.is_empty() {
        (SourceStatus::Unreadable, Some(reasons.join("; ")))
    } else if !present {
        (
            SourceStatus::Missing,
            Some("레이크 일봉 폴더 없음(데이터 이관·수집기가 만듦)".to_string()),
        )
    } else {
        (SourceStatus::Ok, None)
    };
    SourceFile {
        name: "lake_d1",
        path: rel.to_string(),
        mtime: None,
        status,
        blank_reason: blank,
    }
}

/// What one atlas tick produced (`None` = unchanged, nothing to publish).
#[derive(Debug, Default)]
pub struct AtlasTick {
    /// `ui.market_map.v1`, KR.
    pub map_kr: Option<ModelOutput>,
    /// `ui.market_map.v1`, US.
    pub map_us: Option<ModelOutput>,
    /// `ui.knowledge.v1`.
    pub knowledge: Option<ModelOutput>,
    /// `ui.report_library.v1`.
    pub library: Option<ModelOutput>,
}

/// The atlas' sources and last build (owned by the importer thread).
#[derive(Debug)]
pub struct Atlas {
    root: PathBuf,
    kr_master: Watched<KrMaster>,
    sector_names: Watched<SectorNames>,
    values: Watched<ValueMaster>,
    kr_holdings: Watched<Holdings>,
    us_universe: Watched<UsUniverse>,
    screener: Watched<Screener>,
    holdings: Watched<Holdings>,
    links: Watched<Links>,
    lake: LakeCoverage,
    knowledge: Knowledge,
    library: Library,
    index: Arc<AtlasIndex>,
    names: Option<Arc<NameIndex>>,
    first: bool,
}

impl Atlas {
    /// An atlas over the repository at `root`; nothing is read until [`Atlas::tick`].
    pub fn new(root: &Path) -> Atlas {
        Atlas {
            root: root.to_path_buf(),
            kr_master: Watched::new("kis_sector_master", "data/state/kis_sector_master.json"),
            sector_names: Watched::new("kis_sector_names", "data/state/kis_sector_names.json"),
            values: Watched::new("kis_value_master", "data/state/kis_value_master.json"),
            kr_holdings: Watched::new(
                "kr_sector_etf_holdings",
                "data/state/kr_sector_etf_holdings.json",
            ),
            us_universe: Watched::new("us_universe_master", "data/state/us_universe_master.json"),
            screener: Watched::new(
                "nasdaq_screener",
                "data/us/observe/universe/nasdaq_screener.json",
            ),
            holdings: Watched::new(
                "us_sector_etf_holdings",
                "data/us/state/us_sector_etf_holdings.json",
            ),
            links: Watched::new("linked_ideas", "data/state/linked_ideas.json"),
            lake: LakeCoverage::new(root),
            knowledge: Knowledge::default(),
            library: Library::default(),
            index: Arc::new(AtlasIndex::empty()),
            names: None,
            first: true,
        }
    }

    /// The index relations requests read.
    pub fn index(&self) -> Arc<AtlasIndex> {
        Arc::clone(&self.index)
    }

    /// One poll: re-import changed sources, rebuild what moved.
    pub fn tick(
        &mut self,
        now_us: i64,
        runtime: &RuntimeRead,
        names: &Arc<NameIndex>,
    ) -> AtlasTick {
        let root = self.root.clone();
        let kr_changed = self.kr_master.poll(&root, sources::parse_kr_master)
            | self.sector_names.poll(&root, sources::parse_sector_names)
            | self.values.poll(&root, sources::parse_value_master)
            | self.kr_holdings.poll(&root, sources::parse_kr_holdings);
        let us_changed = self.us_universe.poll(&root, sources::parse_us_universe)
            | self.screener.poll(&root, sources::parse_screener)
            | self.holdings.poll(&root, sources::parse_holdings);
        let links_changed = self.links.poll(&root, sources::parse_links);
        let lake_changed = self.lake.refresh(now_us);
        let names_changed = self
            .names
            .as_ref()
            .is_none_or(|known| !Arc::ptr_eq(known, names));
        self.names = Some(Arc::clone(names));
        let knowledge_changed = self.knowledge.refresh(&root) | names_changed;
        let library_changed = self.library.refresh(&root) | names_changed;
        let first = std::mem::replace(&mut self.first, false);

        let old = Arc::clone(&self.index);
        let kr = if first || kr_changed || links_changed {
            Arc::new(kr_graph(
                &self.kr_master,
                &self.sector_names,
                &self.values,
                &self.kr_holdings,
                &self.links,
            ))
        } else {
            Arc::clone(&old.kr)
        };
        let us = if first || us_changed || links_changed {
            Arc::new(us_graph(
                &self.us_universe,
                &self.screener,
                &self.holdings,
                &self.links,
            ))
        } else {
            Arc::clone(&old.us)
        };
        let bot_kr = bot_facts(runtime, "KR");
        let bot_us = bot_facts(runtime, "US");
        let index = AtlasIndex {
            kr: Arc::clone(&kr),
            us: Arc::clone(&us),
            lake: self.lake.markets.clone(),
            lake_file: lake_file(&self.lake.markets, self.lake.rel),
            links: self.links.outcome.loaded().cloned(),
            links_blank: self.links.blank(LINKS_MISSING),
            links_file: self.links.file(LINKS_MISSING),
            bot_kr,
            bot_us,
        };
        let map_changed = |market: &str| {
            first
                || links_changed
                || lake_changed
                || (market == "KR" && (kr_changed || index.bot_kr != old.bot_kr))
                || (market == "US" && (us_changed || index.bot_us != old.bot_us))
        };
        let mut tick = AtlasTick::default();
        if map_changed("KR") {
            tick.map_kr = Some(map_model(&index, "KR"));
        }
        if map_changed("US") {
            tick.map_us = Some(map_model(&index, "US"));
        }
        if first || knowledge_changed {
            let (data, files) = self.knowledge.model(names);
            tick.knowledge = Some(ModelOutput {
                data,
                files,
                volatile: &[],
            });
        }
        if first || library_changed {
            let (data, files) = self.library.model(names);
            tick.library = Some(ModelOutput {
                data,
                files,
                volatile: &[],
            });
        }
        self.index = Arc::new(index);
        tick
    }
}

fn group_json(nodes: &[Node], group: &Group, placed: Option<layout::Placed>) -> Value {
    let (known, sum) = cap_sum(nodes, &group.members);
    let mut out = json!({
        "id": group.id,
        "code": group.code,
        "name": group.name,
        "name_status": group.name_status,
        "connects": group.connects,
        "count": group.members.len(),
        "mcap_known": known,
        "mcap_sum": sum,
    });
    if let Some(p) = placed {
        out["x"] = json!(p.x);
        out["y"] = json!(p.y);
        out["r"] = json!(p.r);
    }
    if group.as_of.is_some() {
        out["as_of"] = json!(group.as_of);
    }
    out
}

fn bot_state_json(state: &BotState) -> Value {
    let states: BTreeSet<&str> = state.candidates.iter().map(|c| c.1.as_str()).collect();
    let entries: BTreeSet<&str> = state
        .candidates
        .iter()
        .filter_map(|c| c.2.as_deref())
        .collect();
    json!({
        "bound": state.bound,
        "candidates": state.candidates.len(),
        "candidate_states": states.into_iter().collect::<Vec<_>>(),
        "entry_states": entries.into_iter().collect::<Vec<_>>(),
        "held": state.held,
    })
}

/// `ui.market_map.v1` of `market`.
fn map_model(index: &AtlasIndex, market: &str) -> ModelOutput {
    let graph: &MarketGraph = if market == "KR" { &index.kr } else { &index.us };
    let bot = index.bot(market);
    // Distinct runner states, as a table the rows point into.
    let mut states: Vec<Value> = Vec::new();
    let mut state_of: BTreeMap<String, usize> = BTreeMap::new();
    let mut unmapped: Vec<String> = Vec::new();
    for (code, state) in &bot.per_code {
        if !graph.by_code.contains_key(code) {
            unmapped.push(code.clone());
        }
        let value = bot_state_json(state);
        if let std::collections::btree_map::Entry::Vacant(slot) = state_of.entry(value.to_string())
        {
            slot.insert(states.len());
            states.push(value);
        }
    }
    let rows: Vec<Value> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let p = graph.layout.nodes.get(i).copied();
            let bot_index = bot
                .per_code
                .get(&node.code)
                .and_then(|state| state_of.get(&bot_state_json(state).to_string()).copied());
            json!([
                node.code,
                node.name,
                node.board,
                node.sector,
                node.industry,
                node.fund,
                node.cap,
                p.map(|p| p.x),
                p.map(|p| p.y),
                p.map(|p| p.r),
                bot_index,
            ])
        })
        .collect();
    let coverage = index.lake.get(market);
    let with_bars = coverage.map_or(0, |c| {
        graph
            .nodes
            .iter()
            .filter(|n| c.instruments.contains_key(&n.code))
            .count()
    });
    let lake_status = index.lake_file.status.code();
    let bound = bot.per_code.values().filter(|s| s.bound).count();
    let candidates: usize = bot.per_code.values().map(|s| s.candidates.len()).sum();
    let held: u32 = bot.per_code.values().map(|s| s.held).sum();
    let status = if graph.nodes.is_empty() {
        "NOT_READY"
    } else {
        "READY"
    };
    let links = index.links_json(market);
    let data = json!({
        "market": market,
        "status": status,
        "blank_reason": graph.blank_reason,
        "sources_as_of": graph.sources_as_of,
        "counts": {
            "nodes": graph.nodes.len(),
            "sectors": graph.sectors.len(),
            "sector_assigned": graph.nodes.iter().filter(|n| graph.sectors[n.sector].connects).count(),
            "mcap_known": graph.nodes.iter().filter(|n| n.cap.is_some()).count(),
        },
        "mcap_unit": graph.mcap_unit,
        "layout": {"scale": layout::SCALE as i64, "bounds": graph.layout.bounds},
        "sectors": graph.sectors.iter().enumerate().map(|(i, g)| group_json(&graph.nodes, g, graph.layout.groups.get(i).copied())).collect::<Vec<_>>(),
        "industries": graph.industries.iter().map(|g| group_json(&graph.nodes, g, None)).collect::<Vec<_>>(),
        "industries_blank_reason": graph.industries_blank_reason,
        "funds": graph.funds.iter().map(|g| group_json(&graph.nodes, g, None)).collect::<Vec<_>>(),
        "funds_blank_reason": graph.funds_blank_reason,
        "columns": COLUMNS,
        "rows": rows,
        "bot_states": states,
        "bot": {
            "runtime_source": bot.source,
            "bound_count": bound,
            "candidate_count": candidates,
            "held_count": held,
            "not_on_map": unmapped,
            "lake": {
                "status": lake_status,
                "blank_reason": index.lake_file.blank_reason,
                "partitions": coverage.map(|c| c.partitions),
                "instruments": coverage.map(|c| c.instruments.len()),
                "nodes_with_bars": with_bars,
            },
        },
        "link_kinds": graph.link_kinds,
        "links": links,
        "links_blank_reason": if links.is_empty() { index.links_blank.clone().or_else(|| index.links.as_ref().and_then(|l| l.blank_reason.clone())).or_else(|| Some("이 시장에 닿는 활성 연계 관계 없음".to_string())) } else { None },
        "row_defects": graph.defects,
        "gaps": gaps(),
    });
    let mut files = graph.files.clone();
    files.push(index.lake_file.clone());
    files.extend(bot.files.iter().cloned());
    ModelOutput {
        data,
        files,
        volatile: &[],
    }
}

/// Why a relations request is refused.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// `422` — a malformed parameter.
    Invalid(&'static str, String),
    /// `404` — no such instrument in the market.
    NotFound(String),
}

fn member_json(graph: &MarketGraph, index: usize) -> Value {
    let node = &graph.nodes[index];
    json!({"code": node.code, "name": node.name, "mcap": node.cap})
}

fn basis_of(graph: &MarketGraph, kind: GroupKind) -> Value {
    graph
        .link_kinds
        .iter()
        .find(|k| k["kind"] == kind.code())
        .map(|k| k["basis"].clone())
        .unwrap_or(Value::Null)
}

/// `ui.relationship_graph.v1` for `?market=&code=&depth=`.
pub fn relations(
    index: &AtlasIndex,
    market: Option<&str>,
    code: Option<&str>,
    depth: Option<&str>,
) -> Result<(Value, Vec<SourceFile>), Refused> {
    let market = market
        .filter(|m| matches!(*m, "KR" | "US"))
        .ok_or_else(|| Refused::Invalid("INVALID_MARKET", "market must be KR or US".to_string()))?;
    let depth = match depth {
        None | Some("1") => 1,
        Some("2") => 2,
        Some(_) => {
            return Err(Refused::Invalid(
                "INVALID_DEPTH",
                "depth must be 1 or 2".to_string(),
            ));
        }
    };
    let code = code
        .map(str::trim)
        .filter(|c| !c.is_empty() && c.len() <= 32)
        .ok_or_else(|| Refused::Invalid("INVALID_CODE", "code is required".to_string()))?;
    let graph = index
        .graph(market)
        .ok_or_else(|| Refused::Invalid("INVALID_MARKET", "market must be KR or US".to_string()))?;
    let code = if market == "US" {
        code.to_uppercase()
    } else {
        code.to_string()
    };
    let &at = graph
        .by_code
        .get(&code)
        .ok_or_else(|| Refused::NotFound(format!("{market} 명부에 {code} 없음")))?;
    let node = &graph.nodes[at];
    let group_ref = |kind: GroupKind, i: usize| {
        let g = graph.group(kind, i);
        json!({"kind": kind.code(), "id": g.id, "code": g.code, "name": g.name, "name_status": g.name_status, "connects": g.connects})
    };
    let groups: Vec<Value> = graph
        .groups_of(node)
        .into_iter()
        .map(|(kind, i)| {
            let g = graph.group(kind, i);
            let peers: Vec<usize> = g.members.iter().copied().filter(|&m| m != at).collect();
            let shown: Vec<Value> = if depth == 2 && g.connects {
                peers
                    .iter()
                    .take(PEER_CAP)
                    .map(|&m| member_json(graph, m))
                    .collect()
            } else {
                Vec::new()
            };
            json!({
                "kind": kind.code(),
                "id": g.id,
                "code": g.code,
                "name": g.name,
                "name_status": g.name_status,
                "connects": g.connects,
                "as_of": g.as_of,
                "basis": basis_of(graph, kind),
                "peer_count": peers.len(),
                "members": shown,
                "members_truncated": depth == 2 && g.connects && peers.len() > PEER_CAP,
                "blank_reason": (!g.connects).then_some("분류가 없는 종목끼리는 잇지 않음"),
            })
        })
        .collect();
    let links: Vec<Value> = index
        .links_json(market)
        .into_iter()
        .filter(|l| {
            (l["a"]["code"] == code && l["a"]["market"] == market)
                || (l["b"]["code"] == code && l["b"]["market"] == market)
        })
        .map(|mut l| {
            let other = if l["a"]["code"] == code && l["a"]["market"] == market {
                "b"
            } else {
                "a"
            };
            let mut end = l[other].take();
            if let (Some(m), Some(c)) = (end["market"].as_str(), end["code"].as_str())
                && let Some(g) = index.graph(m)
                && let Some(&i) = g.by_code.get(c)
            {
                end["name"] = json!(g.nodes[i].name);
                if depth == 2 {
                    end["sector"] = {
                        let s = &g.sectors[g.nodes[i].sector];
                        json!({"id": s.id, "name": s.name, "name_status": s.name_status})
                    };
                }
            }
            l["other"] = end;
            if let Some(object) = l.as_object_mut() {
                object.remove("a");
                object.remove("b");
            }
            l
        })
        .collect();
    let bot = index.bot(market);
    let state = bot.per_code.get(&code);
    let coverage = index.lake.get(market);
    let lake = match (coverage, index.lake_file.status) {
        (Some(c), _) if c.instruments.contains_key(&code) => {
            let cov = &c.instruments[&code];
            json!({"status": "OK", "first_date": cov.first, "last_date": cov.last, "sessions": cov.sessions, "blank_reason": null})
        }
        (_, SourceStatus::Ok) => {
            json!({"status": "NO_BARS", "first_date": null, "last_date": null, "sessions": 0, "blank_reason": "레이크에 이 종목의 일봉이 없음"})
        }
        (_, status) => {
            json!({"status": status.code(), "first_date": null, "last_date": null, "sessions": null, "blank_reason": index.lake_file.blank_reason})
        }
    };
    let runtime = json!({
        "status": bot.status,
        "blank_reason": bot.source.get("blank_reason").cloned().unwrap_or(Value::Null),
        "as_of": bot.source.get("as_of").cloned().unwrap_or(Value::Null),
        "bound": (bot.status != "NOT_CONFIGURED").then(|| state.is_some_and(|s| s.bound)),
        "candidates": state.map(|s| s.candidates.iter().map(|(id, st, entry, strategy)| json!({
            "candidate_id": id, "state": st, "entry_state": entry, "strategy_id": strategy,
        })).collect::<Vec<_>>()).unwrap_or_default(),
        "held": (bot.status != "NOT_CONFIGURED").then(|| state.map_or(0, |s| s.held)),
    });
    let links_blank = links.is_empty().then(|| {
        index
            .links_blank
            .clone()
            .or_else(|| index.links.as_ref().and_then(|l| l.blank_reason.clone()))
            .unwrap_or_else(|| "이 종목에 닿는 활성 연계 관계 없음".to_string())
    });
    let data = json!({
        "market": market,
        "code": code,
        "depth": depth,
        "center": {
            "code": node.code,
            "name": node.name,
            "board": node.board,
            "mcap": node.cap,
            "mcap_unit": graph.mcap_unit,
            "sector": group_ref(GroupKind::Sector, node.sector),
            "industry": node.industry.map(|i| group_ref(GroupKind::Industry, i)),
            "industry_blank_reason": node.industry.is_none().then(|| graph.industries_blank_reason.clone().unwrap_or_else(|| "이 종목의 세부 업종 없음".to_string())),
            "fund": node.fund.map(|i| group_ref(GroupKind::Fund, i)),
            "fund_blank_reason": node.fund.is_none().then(|| graph.funds_blank_reason.clone().unwrap_or_else(|| "어느 섹터 ETF 에도 (단독으로) 편입되지 않음".to_string())),
        },
        "bot": {"lake": lake, "runtime": runtime},
        "groups": groups,
        "links": links,
        "links_blank_reason": links_blank,
        "link_kinds": graph.link_kinds,
        "gaps": gaps(),
    });
    let mut files = graph.files.clone();
    files.push(index.lake_file.clone());
    files.extend(bot.files.iter().cloned());
    Ok((data, files))
}
