//! 지도·자료실 read models (`plan/UI.md` §5.7, §21): "무엇이 무엇과 연결돼
//! 있고, 봇은 무엇을 아는가".
//!
//! | model | route | what |
//! |---|---|---|
//! | `ui.market_map.v1` | `GET /api/v1/atlas/map?market=KR\|US` | every listed instrument of a market, its group memberships, coordinates, what the runner holds on it |
//! | `ui.relationship_graph.v1` | `GET /api/v1/atlas/relations?market=&code=&depth=1\|2` | one instrument, its groups and links (and at depth 2 their members), what the lake and the runner know of it |
//! | `ui.sector_tree.v1` | `GET /api/v1/atlas/sectors` | both markets' sector → field hierarchy, field leaders, relative strength, cross-market field edges (§21.1) |
//! | `ui.field_members.v1` | `GET /api/v1/atlas/field?market=&id=&offset=&limit=` | one field's members with their relative strength, a page at a time (§21.1) |
//! | `ui.rs_rotation.v1` | `GET /api/v1/atlas/rotation?market=&parent=MARKET\|SECTOR:<id>\|FIELD:<id>[&days=40..120][&limit=]` | relative trend and its change against the parent, per session (§21.3, [`rotation`]) |
//! | `ui.knowledge.v1` | `GET /api/v1/atlas/knowledge` | knowledge items |
//! | `ui.report_library.v1` | `GET /api/v1/atlas/library` | broker-report records, inbox |
//!
//! **The 관계망 hierarchy** ([`tree`], §21.1) is sector → field → instrument
//! from the producers' classifications and the declared taxonomy
//! ([`taxonomy`] — a reviewed mapping file, not a score), with relative
//! strength over the lake's completed daily closes. The relationship graph
//! carries each instrument's path, memberships, strength, field peers and the
//! other market's corresponding fields on top of its §21 groups and links.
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

pub mod caps;
pub mod graph;
pub mod intraday;
pub mod lake;
pub mod layout;
pub mod library;
pub mod logos;
pub mod rotation;
pub mod sources;
pub mod supply;
pub mod taxonomy;
pub mod tree;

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
use self::taxonomy::{Benchmarks, Taxonomy};
use self::tree::Tree;
use super::briefing::NameIndex;
use super::envelope::SourceFile;
use super::models::ModelOutput;
use super::runtime::RuntimeRead;
use super::runtime::read::RunnerMember;
use crate::legacy_import::SourceStatus;
use stock_strategy::runner_facts::RunnerSectorRsDoc;

/// `ui.market_map.v1`.
pub const MARKET_MAP: &str = "ui.market_map.v1";
/// `ui.relationship_graph.v1`.
pub const RELATIONSHIP_GRAPH: &str = "ui.relationship_graph.v1";
/// `ui.knowledge.v1`.
pub const KNOWLEDGE: &str = "ui.knowledge.v1";
/// `ui.report_library.v1`.
pub const REPORT_LIBRARY: &str = "ui.report_library.v1";
/// `ui.sector_tree.v1` (§21.1).
pub const SECTOR_TREE: &str = "ui.sector_tree.v1";
/// `ui.field_members.v1` (§21.1).
pub const FIELD_MEMBERS: &str = "ui.field_members.v1";
/// Instruments under the leaders a depth-2 answer carries (cap order).
pub const BELOW_CAP: usize = 12;
/// Default and largest page of `ui.field_members.v1`.
pub const FIELD_PAGE: (usize, usize) = (30, 100);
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
pub(crate) fn sort_members(nodes: &[Node], members: &mut [usize]) {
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
    let holdings_missing = "국장 섹터 ETF 편입 자료 없음(섹터 ETF 편입 수집 작업이 아직 돌지 않음)";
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
    /// Its row in the runner's published sector cross-section of its market
    /// (generation 17): its sector or why the section left it out.
    pub runner: Option<RunnerMember>,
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
    /// The runner's published sector cross-section of the market (generation
    /// 17): the newest publication among the deployments.
    pub runner: Option<RunnerSectorRsDoc>,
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
    // The runner's sector cross-section of the market (generation 17): the
    // newest publication among the deployments, with its members.
    let mut section: Option<(&RunnerSectorRsDoc, &super::runtime::read::RunnerSections)> = None;
    for facts in read.deployments.iter().filter_map(|d| d.facts.as_ref()) {
        if let Some(doc) = facts.runner.sections.get(market)
            && section.is_none_or(|(held, _)| doc.published_at_ns > held.published_at_ns)
        {
            section = Some((doc, &facts.runner));
        }
    }
    if let Some((_, runner)) = section {
        for ((of, instrument), member) in &runner.members {
            if of != market {
                continue;
            }
            if let Some(symbol) = read.instruments.symbol(instrument) {
                per_code.entry(symbol.to_string()).or_default().runner = Some(member.clone());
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
        runner: section.map(|(doc, _)| doc.clone()),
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
    /// The 관계망 hierarchy and its relative strength (§21.1).
    pub tree: Arc<Tree>,
    /// `source.files` of the declared taxonomy and the benchmark registry.
    pub tree_files: Vec<SourceFile>,
    /// Standing, weights, spans and layout of every classified instrument (§21.2).
    pub facts: Arc<graph::Facts>,
    /// Stage-1 analysis snapshots (KR, US) the facts read — verdicts on request.
    pub analysis: [Option<Arc<stock_analysis::read::Snapshot>>; 2],
    /// Instruments with a stored logo.
    pub logos: Arc<logos::LogoSet>,
    /// Why there are no logos.
    pub logos_blank: Option<String>,
    /// Customer·supplier edges of the lake (`relations` source=sampoq_sc), both ends US tickers.
    pub supply: Arc<supply::SupplySet>,
    /// KR daily caps of the KRX boards (analysis lake) — the rotation's point-in-time weights.
    pub caps_kr: Arc<caps::CapSet>,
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
            runner: None,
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
            tree: Arc::new(Tree::empty()),
            tree_files: Vec::new(),
            facts: Arc::new(graph::Facts::default()),
            analysis: [None, None],
            logos: Arc::new(logos::LogoSet::new()),
            logos_blank: None,
            supply: Arc::new(supply::SupplySet::default()),
            caps_kr: Arc::new(caps::CapSet::default()),
        }
    }

    /// The lake's customer·supplier edges whose both ends are on `market`'s
    /// roster (`US` only — no KR producer), with the two node indices. A
    /// ticker the master spells `BRK.B` is the roster's `BRK/B` (and back).
    pub fn supply_on_roster(&self, market: &str) -> Vec<(&supply::SupplyEdge, usize, usize)> {
        if market != "US" {
            return Vec::new();
        }
        let g = &self.us;
        let find = |t: &str| {
            g.by_code
                .get(t)
                .or_else(|| g.by_code.get(&t.replace('.', "/")))
                .or_else(|| g.by_code.get(&t.replace('/', ".")))
                .copied()
        };
        self.supply
            .edges
            .iter()
            .filter_map(|e| Some((e, find(&e.seller)?, find(&e.buyer)?)))
            .collect()
    }

    /// The stage-1 snapshot of `market`.
    fn analysis_of(&self, market: &str) -> Option<&stock_analysis::read::Snapshot> {
        self.analysis[usize::from(market == "US")].as_deref()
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
    /// `ui.sector_tree.v1` (§21.1).
    pub sectors: Option<ModelOutput>,
    /// `ui.sector_graph.v1`, KR (§21.2).
    pub graph_kr: Option<ModelOutput>,
    /// `ui.sector_graph.v1`, US (§21.2).
    pub graph_us: Option<ModelOutput>,
}

/// How often the stage-1 analysis partitions are looked at (µs).
const ANALYSIS_POLL_US: i64 = 60_000_000;

const TAXONOMY_MISSING: &str = "선언 매핑 파일 없음(config/atlas_taxonomy.v1.json) — 섹터 계층·국장↔미장 대응 분야를 만들 수 없음";
const BENCHMARKS_MISSING: &str = "기준 종목 등록부 없음(python/stockbot_io/universe/benchmarks.v1.json) — 상대강도의 세션 축·시장 수익률을 만들 수 없음";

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
    taxonomy: Watched<Taxonomy>,
    benchmarks: Watched<Benchmarks>,
    lake: LakeCoverage,
    supply: supply::SupplyReader,
    caps: caps::CapReader,
    knowledge: Knowledge,
    library: Library,
    logos: logos::LogoStore,
    analysis: [(Option<Arc<stock_analysis::read::Snapshot>>, Option<String>); 2],
    analysis_poll_us: Option<i64>,
    index: Arc<AtlasIndex>,
    names: Option<Arc<NameIndex>>,
    first: bool,
}

/// The stage-1 snapshot of `market` under `root`, or why there is none.
fn read_analysis(
    root: &Path,
    market: &str,
) -> (Option<Arc<stock_analysis::read::Snapshot>>, Option<String>) {
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    match stock_analysis::read::UniverseCache::global().snapshot(&lake, market) {
        Ok(Some(snapshot)) => (Some(snapshot), None),
        Ok(None) => (
            None,
            Some(format!(
                "1단 전 종목 분석이 {market} 에 아직 없음(data/lake/analysis/analysis_universe)"
            )),
        ),
        Err(error) => (
            None,
            Some(format!("1단 전 종목 분석을 읽지 못함 — {error}")),
        ),
    }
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
            taxonomy: Watched::new("atlas_taxonomy", "config/atlas_taxonomy.v1.json"),
            benchmarks: Watched::new(
                "benchmarks",
                "python/stockbot_io/universe/benchmarks.v1.json",
            ),
            lake: LakeCoverage::new(root),
            supply: supply::SupplyReader::new(root),
            caps: caps::CapReader::new(root),
            knowledge: Knowledge::default(),
            library: Library::default(),
            logos: logos::LogoStore::new(root),
            analysis: [(None, None), (None, None)],
            analysis_poll_us: None,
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
        let declared_changed = self.taxonomy.poll(&root, taxonomy::parse_taxonomy)
            | self.benchmarks.poll(&root, taxonomy::parse_benchmarks);
        let us_changed = self.us_universe.poll(&root, sources::parse_us_universe)
            | self.screener.poll(&root, sources::parse_screener)
            | self.holdings.poll(&root, sources::parse_holdings);
        let links_changed = self.links.poll(&root, sources::parse_links);
        let lake_changed = self.lake.refresh(now_us);
        let supply_changed = self.supply.poll(now_us);
        // Read by the rotation as of the tree's instant: a new set rebuilds the tree so that instant
        // is not older than the caps just received (no published model reads the caps).
        let caps_changed = self.caps.poll(now_us);
        let logos_changed = self.logos.refresh(now_us);
        let analysis_due = self
            .analysis_poll_us
            .is_none_or(|last| now_us < last || now_us - last >= ANALYSIS_POLL_US);
        let mut analysis_changed = false;
        if analysis_due {
            self.analysis_poll_us = Some(now_us);
            for (slot, market) in self.analysis.iter_mut().zip(["KR", "US"]) {
                let fresh = read_analysis(&root, market);
                let same = match (&slot.0, &fresh.0) {
                    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                    (None, None) => slot.1 == fresh.1,
                    _ => false,
                };
                if !same {
                    analysis_changed = true;
                    *slot = fresh;
                }
            }
        }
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
        let lake_file = lake_file(&self.lake.markets, self.lake.rel);
        let now_ns = now_us.saturating_mul(1_000);
        let pit_passed = old
            .tree
            .pending_pit_ns
            .is_some_and(|pending| pending <= now_ns);
        let tree_changed = first
            || kr_changed
            || us_changed
            || lake_changed
            || declared_changed
            || pit_passed
            || caps_changed;
        let tree = if tree_changed {
            Arc::new(Tree::build(&tree::Inputs {
                kr: &kr,
                us: &us,
                taxonomy: match self.taxonomy.outcome.loaded() {
                    Some(t) => Ok(Arc::new(t.clone())),
                    None => Err(self
                        .taxonomy
                        .blank(TAXONOMY_MISSING)
                        .unwrap_or_else(|| TAXONOMY_MISSING.to_string())),
                },
                taxonomy_json: taxonomy_json(&self.taxonomy),
                benchmarks: self.benchmarks.outcome.loaded().ok_or_else(|| {
                    self.benchmarks
                        .blank(BENCHMARKS_MISSING)
                        .unwrap_or_else(|| BENCHMARKS_MISSING.to_string())
                }),
                series: &self.lake.series,
                lake_blank: (lake_file.status != SourceStatus::Ok)
                    .then(|| lake_file.blank_reason.clone())
                    .flatten(),
                now_ns,
            }))
        } else {
            Arc::clone(&old.tree)
        };
        let facts_changed = tree_changed || analysis_changed;
        let facts = if facts_changed {
            Arc::new(graph::build(&graph::FactInputs {
                tree: &tree,
                kr: &kr,
                us: &us,
                analysis: self.analysis.clone(),
            }))
        } else {
            Arc::clone(&old.facts)
        };
        let index = AtlasIndex {
            kr: Arc::clone(&kr),
            us: Arc::clone(&us),
            lake: self.lake.markets.clone(),
            lake_file,
            links: self.links.outcome.loaded().cloned(),
            links_blank: self.links.blank(LINKS_MISSING),
            links_file: self.links.file(LINKS_MISSING),
            bot_kr,
            bot_us,
            tree,
            tree_files: vec![
                self.taxonomy.file(TAXONOMY_MISSING),
                self.benchmarks.file(BENCHMARKS_MISSING),
            ],
            facts,
            analysis: [self.analysis[0].0.clone(), self.analysis[1].0.clone()],
            logos: Arc::clone(&self.logos.set),
            logos_blank: self.logos.blank_reason.clone(),
            supply: Arc::clone(&self.supply.set),
            caps_kr: Arc::clone(&self.caps.set),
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
        // The runner's sections (and whether the runner could be read) are
        // in the tree and the graphs (`rs_runner`).
        let runner_changed = |market: &str| {
            let (new, was) = (index.bot(market), old.bot(market));
            new.runner != was.runner || new.status != was.status
        };
        if tree_changed
            || links_changed
            || supply_changed
            || runner_changed("KR")
            || runner_changed("US")
        {
            tick.sectors = Some(sectors_model(&index));
        }
        if facts_changed
            || links_changed
            || supply_changed
            || logos_changed
            || runner_changed("KR")
            || runner_changed("US")
        {
            tick.graph_kr = Some(graph_model(&index, "KR"));
            tick.graph_us = Some(graph_model(&index, "US"));
        }
        self.index = Arc::new(index);
        tick
    }
}

/// `taxonomy{…}` of the §21.1 models.
fn taxonomy_json(slot: &Watched<Taxonomy>) -> Value {
    let loaded = slot.outcome.loaded();
    let status = match &slot.outcome {
        crate::legacy_import::Outcome::Loaded(_) => "OK",
        crate::legacy_import::Outcome::Missing => "MISSING",
        crate::legacy_import::Outcome::Unreadable(_) => "UNREADABLE",
    };
    json!({
        "schema": taxonomy::TAXONOMY_SCHEMA,
        "version": loaded.map(|t| t.version.clone()),
        "review": loaded.map(|t| json!({
            "state": t.review.state,
            "proposed_by": t.review.proposed_by,
            "proposed_at": t.review.proposed_at,
            "reviewed_by": t.review.reviewed_by,
            "reviewed_at": t.review.reviewed_at,
            "note": t.review.note,
        })),
        "rule": loaded.map(|t| t.rule.clone()),
        "path": slot.rel,
        "status": status,
        "blank_reason": slot.blank(TAXONOMY_MISSING),
    })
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

/// `edge_kinds[]` (§21.1): each relation-line kind, its level, its source and
/// its status per market.
fn edge_kinds(index: &AtlasIndex) -> Value {
    let t = &index.tree;
    let declared = t.taxonomy.is_some();
    let per_market = |f: &dyn Fn(&MarketGraph) -> (String, Option<String>)| -> Value {
        Value::Array(
            [&index.kr, &index.us]
                .iter()
                .map(|g| {
                    let (status, blank) = f(g);
                    json!({"market": g.market, "status": status, "blank_reason": blank})
                })
                .collect(),
        )
    };
    let from_link = |kind: &'static str| {
        move |g: &MarketGraph| -> (String, Option<String>) {
            g.link_kinds.iter().find(|k| k["kind"] == kind).map_or(
                ("NOT_READY".to_string(), None),
                |k| {
                    (
                        k["status"].as_str().unwrap_or("NOT_READY").to_string(),
                        k["blank_reason"].as_str().map(str::to_string),
                    )
                },
            )
        }
    };
    let tax_blank = t.taxonomy_json["blank_reason"].as_str().map(str::to_string);
    let fields_of = |g: &MarketGraph| t.fields.iter().filter(|f| f.market == g.market).count();
    let no_producer = |why: &'static str| {
        move |_: &MarketGraph| ("NO_PRODUCER".to_string(), Some(why.to_string()))
    };
    // 공급·고객: 레이크 관계 원천(미장 Sampoq)의 간선이 그 시장 명단에 있으면 OK, 없으면 생산자 없음 사유 그대로(4f 2026-10-08).
    let supply_kind = |kind: &'static str, why: &'static str| {
        move |g: &MarketGraph| -> (String, Option<String>) {
            if index
                .supply_on_roster(g.market)
                .iter()
                .any(|(e, ..)| e.kind == kind)
            {
                return ("OK".to_string(), None);
            }
            let blank = match (g.market, index.supply.blank.as_deref()) {
                ("US", Some(b)) => format!("{why} — {b}"),
                _ => why.to_string(),
            };
            ("NO_PRODUCER".to_string(), Some(blank))
        }
    };
    let rows = [
        (
            "IN_SECTOR",
            "SECTOR",
            "섹터에 속함",
            "atlas_taxonomy(국장 분야 → 섹터) · NASDAQ 스크리너 섹터(미장)",
            "선언 매핑 파일과 스크리너 섹터 라벨",
            per_market(&|_| {
                if declared {
                    ("OK".to_string(), None)
                } else {
                    ("NOT_READY".to_string(), tax_blank.clone())
                }
            }),
        ),
        (
            "IN_FIELD",
            "FIELD",
            "분야에 속함",
            "KIS 지수업종(국장) · NASDAQ 스크리너 (섹터, 세부 업종)(미장)",
            "생산자가 준 가장 좁은 분류",
            per_market(&|g| {
                if fields_of(g) > 0 {
                    ("OK".to_string(), None)
                } else {
                    ("NOT_READY".to_string(), g.blank_reason.clone())
                }
            }),
        ),
        (
            "CROSS_MARKET_FIELD",
            "FIELD",
            "국장·미장 대응 분야",
            "atlas_taxonomy.field_pairs",
            "선언 매핑의 대응 목록과 근거 문장(모델 점수 아님)",
            per_market(&|_| {
                if !declared {
                    ("NOT_READY".to_string(), tax_blank.clone())
                } else if t.edges.is_empty() {
                    (
                        "EMPTY".to_string(),
                        Some("양쪽 명부에 모두 있는 대응 분야 없음".to_string()),
                    )
                } else {
                    ("OK".to_string(), None)
                }
            }),
        ),
        (
            "SECTOR_ETF",
            "INSTRUMENT",
            "같은 섹터 ETF",
            "SPDR Select Sector(미장) · TIGER 200 섹터(국장)",
            "관측 전용 · 판단 가중 0 — 두 펀드에 든 종목은 잇지 않음",
            per_market(&from_link("SECTOR_ETF")),
        ),
        (
            "LINKED",
            "INSTRUMENT",
            "연계 자산",
            "linked_ideas(1차 근거 https 로 활성화된 행)",
            "연계 자산 등록 — 1차 근거로 활성화된 관계만",
            per_market(&from_link("LINKED")),
        ),
        (
            "SAME_ISSUER",
            "INSTRUMENT",
            "동일 발행사(국장 원주 ↔ 미장 예탁증서)",
            "atlas_taxonomy.issuer_pairs(SEC EDGAR 발행사 근거 주소)",
            "선언 매핑 — 같은 회사가 두 시장에 상장(ADR), 양쪽 명부에 모두 있을 때만",
            per_market(&|g| {
                let pairs = t.taxonomy.as_deref().map_or(0, |x| {
                    x.issuers
                        .iter()
                        .filter(|p| {
                            index.kr.by_code.contains_key(&p.kr)
                                && index.us.by_code.contains_key(&p.us)
                        })
                        .count()
                });
                if !declared {
                    ("NOT_READY".to_string(), tax_blank.clone())
                } else if pairs == 0 {
                    (
                        "EMPTY".to_string(),
                        Some(format!(
                            "{} 명부 양쪽에 모두 있는 동일 발행사 선언 없음",
                            g.market
                        )),
                    )
                } else {
                    ("OK".to_string(), None)
                }
            }),
        ),
        (
            "SUPPLY_CHAIN",
            "INSTRUMENT",
            "공급망",
            "DART 사업보고서·SEC 10-K 원문의 거래 상대 추출 — 지금은 미장만: Sampoq 공급망 데이터셋(10-K 의 제3자 언어모델 추출 · DEGRADED · 표시 전용)",
            "공시가 밝힌 공급 관계(a = 파는 쪽, b = 사는 쪽, disclosed_by = 밝힌 쪽)",
            per_market(&supply_kind(
                supply::SUPPLY_CHAIN,
                "공시 원문에서 공급 관계를 뽑는 생산자가 없음",
            )),
        ),
        (
            "CUSTOMER",
            "INSTRUMENT",
            "주요 고객",
            "DART 사업보고서 주요 매출처·SEC 10-K major customers — 지금은 미장만: Sampoq 공급망 데이터셋(10-K 의 제3자 언어모델 추출 · DEGRADED · 표시 전용)",
            "공시가 밝힌 고객 관계(a = 파는 쪽, b = 사는 쪽, disclosed_by = 밝힌 쪽)",
            per_market(&supply_kind(
                supply::CUSTOMER,
                "공시 원문에서 주요 고객을 뽑는 생산자가 없음",
            )),
        ),
        (
            "THEME",
            "INSTRUMENT",
            "같은 테마",
            "테마 분류 생산자",
            "선언된 테마 소속",
            per_market(&no_producer("테마 분류 생산자가 없음")),
        ),
    ];
    Value::Array(
        rows.into_iter()
            .map(|(kind, level, label, source, basis, markets)| {
                json!({"kind": kind, "level": level, "label": label, "source": source, "basis": basis, "markets": markets})
            })
            .collect(),
    )
}

/// The market of a published graph.
fn graph_of<'a>(index: &'a AtlasIndex, market: &str) -> &'a MarketGraph {
    if market == "KR" { &index.kr } else { &index.us }
}

/// `ui.sector_tree.v1` (§21.1).
fn sectors_model(index: &AtlasIndex) -> ModelOutput {
    let t = &index.tree;
    let markets: Vec<Value> = t
        .markets
        .iter()
        .map(|m| {
            let graph = graph_of(index, m.market);
            let fields = t.fields.iter().filter(|f| f.market == m.market).count();
            json!({
                "market": m.market,
                "status": if fields > 0 { "READY" } else { "NOT_READY" },
                "blank_reason": if fields > 0 { None } else { m.blank.clone().or_else(|| Some("분야를 만들 분류가 없음".to_string())) },
                "mcap_unit": graph.mcap_unit,
                "counts": {
                    "instruments": graph.nodes.len(),
                    "in_fields": m.node_field.iter().filter(|f| f.is_some()).count(),
                    "unassigned": m.unassigned,
                    "unmapped_fields": t.fields.iter().filter(|f| f.market == m.market && f.sector.is_none()).count(),
                    "with_bars": m.with_bars,
                },
                "benchmark": m.benchmark,
                "as_of": m.as_of.map(lake::date_text),
                "weight_basis": m.weight_basis,
                "windows": m.windows.iter().map(|w| json!({
                    "window": w.window,
                    "base_date": w.base_date.map(lake::date_text),
                    "market_return_pct": w.market_ret.map(tree::round3),
                    "blank_reason": w.blank,
                })).collect::<Vec<_>>(),
                "sector_rs_map": m.sector_rs_map,
            })
        })
        .collect();
    let sectors: Vec<Value> = t
        .taxonomy
        .as_deref()
        .map(|tax| {
            tax.sectors
                .iter()
                .enumerate()
                .map(|(s, decl)| {
                    json!({
                        "id": decl.id,
                        "name": decl.name,
                        "us_sector": decl.us_sector,
                        "markets": t.markets.iter().map(|m| {
                            let (fields, count, sum) = m.sector_counts.get(s).copied().unwrap_or((0, 0, None));
                            json!({
                                "market": m.market,
                                "fields": fields,
                                "count": count,
                                "mcap_sum": sum,
                                "rs": m.sector_rs.get(s).map_or(json!([]), |rs| tree::group_rs_json(rs, false)),
                            })
                        }).collect::<Vec<_>>(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let fields: Vec<Value> = t
        .fields
        .iter()
        .enumerate()
        .map(|(f, field)| {
            let graph = graph_of(index, field.market);
            let (codes, us_sector, industry, kind) = match &field.source {
                tree::FieldSource::Kis(codes) => (json!(codes), Value::Null, Value::Null, "KIS"),
                tree::FieldSource::Nasdaq(sector, industry) => {
                    (Value::Null, json!(sector), json!(industry), "NASDAQ")
                }
            };
            json!({
                "id": field.id,
                "market": field.market,
                "name": field.name,
                "name_status": field.name_status,
                "sector": field.sector.and_then(|s| t.taxonomy.as_deref().map(|tax| tax.sectors[s].id.clone())),
                "sector_blank_reason": field.sector_blank,
                "source": {"kind": kind, "codes": codes, "us_sector": us_sector, "industry": industry},
                "count": field.members.len(),
                "mcap_known": field.mcap_known,
                "mcap_sum": field.mcap_sum,
                "with_bars": field.with_bars,
                "rs": tree::group_rs_json(&field.rs, true),
                "leaders": t.leaders(f, graph).into_iter().map(|m| t.peer_json(graph, m, None)).collect::<Vec<_>>(),
            })
        })
        .collect();
    let edges: Vec<Value> = t
        .edges
        .iter()
        .map(|e| {
            json!({
                "kind": "CROSS_MARKET_FIELD",
                "a": t.fields[e.kr].id,
                "b": t.fields[e.us].id,
                "basis": e.basis,
                "review_state": t.review_state(),
            })
        })
        .collect();
    let ready = !t.fields.is_empty();
    let data = json!({
        "status": if ready { "READY" } else { "NOT_READY" },
        "blank_reason": if ready { None } else { index.kr.blank_reason.clone().or_else(|| index.us.blank_reason.clone()).or_else(|| Some("두 시장 모두 분야를 만들 분류가 없음".to_string())) },
        "taxonomy": t.taxonomy_json,
        "windows": tree::WINDOWS,
        "leaders_rule": tree::LEADERS_RULE,
        "rs_desk": tree::RS_DESK,
        "rs_runner_by_market": {
            "KR": tree::rs_runner_json(index.bot("KR"), "KR"),
            "US": tree::rs_runner_json(index.bot("US"), "US"),
        },
        "markets": markets,
        "sectors": sectors,
        "sectors_blank_reason": t.taxonomy.is_none().then(|| t.taxonomy_json["blank_reason"].clone()),
        "fields": fields,
        "field_edges": edges,
        "field_edges_blank_reason": t.edges.is_empty().then(|| {
            t.taxonomy_json["blank_reason"].as_str().map_or_else(|| "양쪽 명부에 모두 있는 대응 분야 없음".to_string(), str::to_string)
        }),
        "edge_kinds": edge_kinds(index),
        "defects": t.defects,
        "gaps": gaps(),
    });
    let mut files = index.kr.files.clone();
    files.extend(index.us.files.iter().cloned());
    files.push(index.lake_file.clone());
    files.extend(index.tree_files.iter().cloned());
    ModelOutput {
        data,
        files,
        volatile: &[],
    }
}

/// `ui.sector_graph.v1` of `market` (§21.2).
fn graph_model(index: &AtlasIndex, market: &str) -> ModelOutput {
    let data = graph::model(index, market, &index.logos, index.logos_blank.as_deref());
    let graph = graph_of(index, market);
    let mut files = graph.files.clone();
    files.push(index.lake_file.clone());
    files.extend(index.tree_files.iter().cloned());
    let analysis = index.analysis_of(market);
    files.push(SourceFile {
        name: "analysis_universe",
        path: format!(
            "data/{}/analysis_universe/market={market}",
            stock_analysis::ANALYSIS_LAKE
        ),
        mtime: None,
        status: if analysis.is_some() {
            SourceStatus::Ok
        } else {
            SourceStatus::Missing
        },
        blank_reason: analysis
            .is_none()
            .then(|| {
                data["analysis"]["blank_reason"]
                    .as_str()
                    .map(str::to_string)
            })
            .flatten(),
    });
    files.push(SourceFile {
        name: "instrument_logos",
        path: logos::LOGO_DB.to_string(),
        mtime: None,
        status: if index.logos_blank.is_none() {
            SourceStatus::Ok
        } else {
            SourceStatus::Missing
        },
        blank_reason: index.logos_blank.clone(),
    });
    ModelOutput {
        data,
        files,
        volatile: &[],
    }
}

/// `ui.field_members.v1` for `?market=&id=&offset=&limit=` (§21.1).
pub fn field_members(
    index: &AtlasIndex,
    market: Option<&str>,
    id: Option<&str>,
    offset: Option<&str>,
    limit: Option<&str>,
) -> Result<(Value, Vec<SourceFile>), Refused> {
    let market = market
        .filter(|m| matches!(*m, "KR" | "US"))
        .ok_or_else(|| Refused::Invalid("INVALID_MARKET", "market must be KR or US".to_string()))?;
    let id = id
        .filter(|i| !i.is_empty() && i.len() <= 200)
        .ok_or_else(|| Refused::Invalid("INVALID_FIELD", "id is required".to_string()))?;
    let number =
        |raw: Option<&str>, default: usize, name: &'static str| -> Result<usize, Refused> {
            match raw {
                None => Ok(default),
                Some(text) => text.parse::<usize>().map_err(|_| {
                    Refused::Invalid(name, format!("{name} must be a non-negative integer"))
                }),
            }
        };
    let offset = number(offset, 0, "INVALID_OFFSET")?;
    let limit = number(limit, FIELD_PAGE.0, "INVALID_LIMIT")?;
    if limit == 0 || limit > FIELD_PAGE.1 {
        return Err(Refused::Invalid(
            "INVALID_LIMIT",
            format!("limit must be 1..={}", FIELD_PAGE.1),
        ));
    }
    let t = &index.tree;
    let &f = t
        .by_id
        .get(id)
        .filter(|&&f| t.fields[f].market == market)
        .ok_or_else(|| Refused::NotFound(format!("{market} 에 분야 {id} 없음")))?;
    let field = &t.fields[f];
    let graph = graph_of(index, market);
    let rs = t.market(market);
    let bot = index.bot(market);
    let coverage = index.lake.get(market);
    let leaders: BTreeSet<usize> = t.leaders(f, graph).into_iter().collect();
    let total = field.members.len();
    let members: Vec<Value> = field
        .members
        .iter()
        .skip(offset)
        .take(limit)
        .map(|&m| {
            let node = &graph.nodes[m];
            let state = bot.per_code.get(&node.code);
            let last = coverage.and_then(|c| c.instruments.get(&node.code)).map(|c| c.last.clone());
            json!({
                "code": node.code,
                "name": node.name,
                "board": node.board,
                "mcap": node.cap,
                "leader": leaders.contains(&m),
                "rs": rs.and_then(|r| r.node_rs.get(m)).map_or(json!([]), |r| tree::inst_rs_json(r, true)),
                "lake": {"status": if last.is_some() { "OK" } else { "NO_BARS" }, "last_date": last},
                "bot": {
                    "bound": (bot.status != "NOT_CONFIGURED").then(|| state.is_some_and(|s| s.bound)),
                    "candidates": state.map_or(0, |s| s.candidates.len()),
                    "held": (bot.status != "NOT_CONFIGURED").then(|| state.map_or(0, |s| s.held)),
                },
            })
        })
        .collect();
    let next = offset.saturating_add(limit);
    let data = json!({
        "market": market,
        "field": {
            "id": field.id,
            "name": field.name,
            "sector": t.sector_ref(field.sector),
            "count": total,
        },
        "mcap_unit": graph.mcap_unit,
        "leaders_rule": tree::LEADERS_RULE,
        "rs_desk": tree::RS_DESK,
        "rs_runner": tree::rs_runner_json(index.bot(market), market),
        "offset": offset,
        "limit": limit,
        "total": total,
        "next_offset": (next < total).then_some(next),
        "members": members,
    });
    let mut files = graph.files.clone();
    files.push(index.lake_file.clone());
    files.extend(index.tree_files.iter().cloned());
    files.extend(bot.files.iter().cloned());
    Ok((data, files))
}

/// The §21.1 fields of `ui.relationship_graph.v1` for node `at` of `market`.
fn relation_extras(
    index: &AtlasIndex,
    market: &str,
    at: usize,
    depth: u8,
) -> serde_json::Map<String, Value> {
    let t = &index.tree;
    let graph = graph_of(index, market);
    let node = &graph.nodes[at];
    let mt = t.market(market);
    let field = mt.and_then(|m| m.node_field.get(at).copied().flatten());
    let tax = t.taxonomy.as_deref();
    let mut out = serde_json::Map::new();
    let unassigned_reason = "생산자가 분류하지 않은 종목 — 어느 분야에도 속하지 않음";
    // Path.
    out.insert(
        "path".into(),
        json!({
            "sector": field.and_then(|f| t.fields[f].sector).map_or(Value::Null, |s| t.sector_ref(Some(s))),
            "sector_blank_reason": match field {
                None => Some(unassigned_reason.to_string()),
                Some(f) => t.fields[f].sector_blank.clone(),
            },
            "field": field.map_or(Value::Null, |f| json!({"id": t.fields[f].id, "name": t.fields[f].name, "market": market})),
            "field_blank_reason": field.is_none().then_some(unassigned_reason),
        }),
    );
    // Memberships and the sectors they span.
    let mut memberships = Vec::new();
    let mut spanned: BTreeSet<usize> = BTreeSet::new();
    if let Some(f) = field {
        let fl = &t.fields[f];
        if let Some(s) = fl.sector {
            spanned.insert(s);
        }
        memberships.push(json!({
            "kind": "FIELD", "id": fl.id, "name": fl.name,
            "sector": fl.sector.and_then(|s| tax.map(|x| x.sectors[s].id.clone())),
            "source": if market == "KR" { "KIS 지수업종" } else { "NASDAQ 스크리너" },
            "as_of": null,
        }));
    }
    if let Some(fi) = node.fund {
        let fund = &graph.funds[fi];
        let sector = tax.and_then(|x| x.fund_sectors.get(&fund.code.to_uppercase()).copied());
        if let Some(s) = sector {
            spanned.insert(s);
        }
        memberships.push(json!({
            "kind": "SECTOR_ETF", "id": fund.id, "name": fund.name,
            "sector": sector.and_then(|s| tax.map(|x| x.sectors[s].id.clone())),
            "source": if market == "KR" { "TIGER 200 섹터 ETF 편입(관측 전용)" } else { "SPDR 섹터 ETF 편입(관측 전용)" },
            "as_of": fund.as_of,
        }));
    }
    if let Some(ii) = node.industry {
        let industry = &graph.industries[ii];
        memberships.push(json!({
            "kind": "US_INDUSTRY", "id": industry.id, "name": industry.name,
            "sector": null,
            "source": "NASDAQ 스크리너 세부 업종(섹터를 가로지르는 같은 라벨)",
            "as_of": null,
        }));
    }
    out.insert("memberships".into(), Value::Array(memberships));
    out.insert(
        "sectors_spanned".into(),
        Value::Array(t.sector_ids(&spanned)),
    );
    // Relative strength.
    let rs = mt.map(|m| {
        let windows: Vec<Value> = tree::WINDOWS
            .iter()
            .enumerate()
            .map(|(w, &window)| {
                let r = &m.node_rs[at][w];
                let fr = field.map(|f| &t.fields[f].rs[w]);
                let sr = field
                    .and_then(|f| t.fields[f].sector)
                    .and_then(|s| m.sector_rs.get(s))
                    .map(|s| &s[w]);
                let p = |v: Option<f64>| v.map(tree::round3);
                json!({
                    "window": window,
                    "base_date": m.windows[w].base_date.map(lake::date_text),
                    "return_pct": p(r.ret),
                    "field_return_pct": p(fr.and_then(|x| x.ret)),
                    "sector_return_pct": p(sr.and_then(|x| x.ret)),
                    "market_return_pct": p(m.windows[w].market_ret),
                    "vs_field_pct": p(r.vs_field),
                    "vs_sector_pct": p(r.vs_sector),
                    "vs_market_pct": p(r.vs_market),
                    "field_vs_sector_pct": p(fr.and_then(|x| x.vs_sector)),
                    "sector_vs_market_pct": p(sr.and_then(|x| x.vs_market)),
                    "rank_in_field": r.rank.map_or(Value::Null, |(rank, of)| json!({"rank": rank, "of": of})),
                    "blank_reason": r.blank.clone().or_else(|| m.windows[w].blank.clone()),
                })
            })
            .collect();
        json!({
            "as_of": m.as_of.map(lake::date_text),
            "benchmark": {"instrument_id": m.benchmark["instrument_id"], "name": m.benchmark["name"]},
            "weight_basis": m.weight_basis,
            "windows": windows,
            "desk": tree::RS_DESK,
            "runner": tree::rs_member_json(index.bot(market), &node.code),
            "blank_reason": m.benchmark["blank_reason"],
        })
    });
    out.insert("rs".into(), rs.unwrap_or(Value::Null));
    // §21.2: standing in the sector, weights, 52-week position, verdicts, same issuer, logo.
    let facts = index.facts.market(market);
    out.insert(
        "standing".into(),
        facts.map_or(Value::Array(Vec::new()), |f| {
            graph::standing_json(f, t, market, at)
        }),
    );
    let weights = facts.and_then(|f| f.weights.get(at).copied());
    out.insert(
        "weights".into(),
        json!({
            "field_bp": weights.and_then(|w| w.0),
            "sector_bp": weights.and_then(|w| w.1),
            "basis": "시총 ÷ 분야(섹터의 이 시장 부분) 시총 합, 만분율 — 현재 시총 원천",
            "blank_reason": weights.is_none_or(|w| w.0.is_none()).then_some(if node.cap.is_none() { "시총 없음" } else { "분야 시총 합 없음" }),
        }),
    );
    let snapshot = index.analysis_of(market);
    let position = facts.and_then(|f| f.positions.get(&node.code));
    out.insert(
        "position52".into(),
        json!({
            "pct": position.and_then(|p| p.week52_pct).map(|v| (v * 10.0).round() / 10.0),
            "high_252": position.and_then(|p| p.high_252),
            "low_252": position.and_then(|p| p.low_252),
            "close": position.and_then(|p| p.close),
            "close_date": position.and_then(|p| p.close_date.clone()),
            "source": "analysis_universe.v1",
            "date": snapshot.map(|s| s.date.clone()),
            "blank_reason": match (snapshot, position.and_then(|p| p.week52_pct)) {
                (None, _) => facts.and_then(|f| f.analysis["blank_reason"].as_str().map(str::to_string)),
                (Some(_), None) => Some("1단 분석에 이 종목의 52주 위치 없음(일봉 252세션 미만 또는 분석 밖)".to_string()),
                _ => None,
            },
        }),
    );
    let verdicts: Vec<Value> = snapshot
        .map(|s| s.verdicts(&node.code))
        .unwrap_or_default()
        .into_iter()
        .map(|v| {
            json!({
                "metric": v.metric, "unit": v.unit, "value": v.value, "status": v.status,
                "group": v.group, "sample": v.sample, "percentile": v.percentile,
                "position": v.position, "verdict": v.verdict, "blank_reason": v.blank_reason,
            })
        })
        .collect();
    out.insert(
        "verdicts".into(),
        json!({
            "source": "analysis_evaluations.v1(같은 시장 · 같은 섹터 비교 — 생산자 판정 그대로)",
            "date": snapshot.map(|s| s.date.clone()),
            "metrics": verdicts,
            "blank_reason": if snapshot.is_none() {
                facts.and_then(|f| f.analysis["blank_reason"].as_str().map(str::to_string))
            } else if verdicts.is_empty() {
                Some("1단 판정에 이 종목 행 없음".to_string())
            } else {
                None
            },
        }),
    );
    let issuers: Vec<Value> = graph::instrument_edges(index, market)
        .into_iter()
        .filter(|e| e["kind"] == "SAME_ISSUER")
        .filter_map(|e| {
            let mine = |end: &Value| end["market"] == market && end["code"] == node.code.as_str();
            let other = if mine(&e["a"]) {
                e["b"].clone()
            } else if mine(&e["b"]) {
                e["a"].clone()
            } else {
                return None;
            };
            Some(json!({
                "market": other["market"], "code": other["code"], "name": other["name"],
                "basis": e["basis"], "evidence_url": e["evidence_url"], "review_state": e["review_state"],
            }))
        })
        .collect();
    out.insert("issuers".into(), Value::Array(issuers));
    out.insert(
        "logo".into(),
        json!(
            index
                .logos
                .contains(&(market.to_string(), node.code.clone()))
        ),
    );
    // Field peers and the other market's fields (depth 2).
    let peers = match (field, depth) {
        (Some(f), 2) => {
            let leaders = t.leaders(f, graph);
            let below: Vec<usize> = t.fields[f]
                .members
                .iter()
                .copied()
                .filter(|m| !leaders.contains(m))
                .collect();
            json!({
                "field_id": t.fields[f].id,
                "total": t.fields[f].members.len(),
                "leaders": leaders.iter().map(|&m| t.peer_json(graph, m, Some(at))).collect::<Vec<_>>(),
                "below": below.iter().take(BELOW_CAP).map(|&m| t.peer_json(graph, m, Some(at))).collect::<Vec<_>>(),
                "below_truncated": below.len() > BELOW_CAP,
                "blank_reason": null,
            })
        }
        (None, _) => {
            json!({"field_id": null, "total": 0, "leaders": [], "below": [], "below_truncated": false, "blank_reason": unassigned_reason})
        }
        (Some(f), _) => {
            json!({"field_id": t.fields[f].id, "total": t.fields[f].members.len(), "leaders": [], "below": [], "below_truncated": false, "blank_reason": "1단계 응답은 분야 동료를 싣지 않음(depth=2)"})
        }
    };
    out.insert("field_peers".into(), peers);
    let counterparts: Vec<Value> = match (field, depth) {
        (Some(f), 2) => t
            .counterparts(f)
            .into_iter()
            .map(|(o, basis)| {
                let other = &t.fields[o];
                let og = graph_of(index, other.market);
                json!({
                    "field": t.field_ref(o),
                    "basis": basis,
                    "review_state": t.review_state(),
                    "count": other.members.len(),
                    "rs": tree::group_rs_json(&other.rs, true),
                    "leaders": t.leaders(o, og).into_iter().map(|m| t.peer_json(og, m, None)).collect::<Vec<_>>(),
                })
            })
            .collect(),
        _ => Vec::new(),
    };
    out.insert("counterparts".into(), Value::Array(counterparts));
    out.insert("edge_kinds".into(), edge_kinds(index));
    out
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
    let extras = relation_extras(index, market, at, depth);
    let mut data = json!({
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
    if let Some(object) = data.as_object_mut() {
        object.extend(extras);
    }
    let mut files = graph.files.clone();
    files.push(index.lake_file.clone());
    files.extend(index.tree_files.iter().cloned());
    files.extend(bot.files.iter().cloned());
    Ok((data, files))
}
