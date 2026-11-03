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
//! the KIS index-industry axis (KR), the US sector source's sector and industry
//! (US — the runner's [`us_reference`]: the NASDAQ screener until the T4.12 switch, then SEC
//! SIC), the sector-fund holdings (US SPDR · KR TIGER 200 sectors, observation only, decision weight
//! 0) — or when the linked-asset producer published an active link between
//! them. Which of those are connections, and why, is stated once per model in
//! `link_kinds`; the desk only matches those columns. There is no relation
//! strength, correlation or transmission anywhere: those producers do not
//! exist, and the models say so in `gaps`. A group the producer did not assign
//! (`UNASSIGNED` — no KIS classification, no US source sector) is placed on the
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
pub mod sector_rotation;
pub mod sources;
pub mod supply;
pub mod taxonomy;
pub mod themes;
pub mod tree;
pub mod us_reference;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use self::lake::LakeCoverage;
use self::layout::Layout;
use self::library::{Knowledge, Library};
use self::sources::{
    Holdings, KrMaster, Links, SectorNames, Stamp, UsUniverse, ValueMaster, Watched,
};
use self::taxonomy::{Benchmarks, Taxonomy};
use self::tree::Tree;
use self::us_reference::{UsReference, UsSources};
use super::blank;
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
pub const COLUMNS: [&str; 13] = [
    "code",
    "name",
    "board",
    "sector",
    "industry",
    "fund",
    "mcap",
    "x",
    "y",
    "r",
    "bot",
    "close_change_bp",
    "close_date",
];

/// How a row's `close_change_bp` is made (`day_change.rule`, FIX-1021 B6 (a)).
pub const DAY_CHANGE_RULE: &str = "종목 등락 = 레이크 일봉(D1)의 마지막 두 완료 종가(지금 알 수 있는 것 · 건강한 최신 개정)의 변화율(bp) — 그 마지막 종가의 날짜가 close_date. 원가 종가라 분할·병합일은 그 비율이 섞임. 장 중에는 장중 스윕(ui.atlas_intraday.v1 stocks[].change_bp, 상태 LIVE)이 같은 종목의 오늘 등락";

/// The last completed session's change of one instrument: the last two knowable closes of
/// `rows` at `now_ns` (`lake::usable_closes`), in basis points, and the last one's date.
fn close_change(rows: Option<&Vec<lake::DailyClose>>, now_ns: i64) -> Option<(i64, u32)> {
    let (closes, _) = lake::usable_closes(rows?, now_ns);
    let mut newest = closes.iter().rev();
    let (date, last) = newest.next()?;
    let (_, previous) = newest.next()?;
    if *previous <= 0.0 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    let bp = ((last / previous - 1.0) * 10_000.0).round() as i64;
    Some((bp, *date))
}

const UNASSIGNED: &str = "UNASSIGNED";

/// The contract gaps both markets state (same fields, same sentences).
fn gaps() -> Vec<Value> {
    [
        ("market_transmission", "시장 반응 전파 강도 — 일봉 원장 기반 전파를 산출하는 생산자가 없음"),
        ("theme_exposure", "테마·키워드 노출도 — 테마 분류 생산자가 없음"),
        ("instrument_capability", "종목별 데이터 능력 상태 — 러너가 종목 단위로 게시하지 않음(서비스 단위 누락 목록은 시스템 페이지)"),
    ]
    .into_iter()
    .map(|(field, reason)| json!({"field": field, "reason": reason}))
    .collect()
}

// ── SB-52: why a cell is blank ──────────────────────────────────────────────
//
// Every builder puts `<field>_blank_reason` beside each null it writes, from what left it
// blank: a member source not there yet (NOT_READY), unreadable (ERROR) or read without the row
// (UNJUDGEABLE); a classification the producer did not give (NOT_APPLICABLE); a return the
// cap-weighted kernel could not measure ([`tree::Tree::rs_blank`]). A reason already given is
// kept.

/// Why a value a member source gives is blank: the file not there yet (NOT_READY), not readable
/// (ERROR), or read without a value for this row (`row_missing`, UNJUDGEABLE).
fn source_blank<T>(source: &Watched<T>, missing: &str, row_missing: String) -> Value {
    match &source.outcome {
        crate::legacy_import::Outcome::Missing => blank::not_ready(missing, None, None, ""),
        crate::legacy_import::Outcome::Unreadable(reason) => blank::error(
            format!("{} 을 읽지 못함 — {reason}", source.rel),
            source.rel,
            reason,
            None,
        ),
        crate::legacy_import::Outcome::Loaded(_) => {
            blank::unjudgeable(row_missing, source.rel, "값 없음")
        }
    }
}

/// The defensive line for a blank cell no arm names: its source and its field.
fn missing_value(key: &str, source: &str) -> Value {
    blank::unjudgeable(
        format!("{source} 의 {key} 값이 비어 있음"),
        source,
        "값 없음",
    )
}

/// Why an instrument's cap is blank ([`Node::cap_blank`], set where the cap source is read).
fn cap_reason(node: &Node) -> Value {
    node.cap_blank
        .clone()
        .unwrap_or_else(|| missing_value("cap", "아틀라스 종목 노드"))
}

/// Why a group's name is blank ([`Group::name_blank`], set where the group is made).
fn name_reason(group: &Group) -> Value {
    group
        .name_blank
        .clone()
        .unwrap_or_else(|| missing_value("name", "아틀라스 묶음"))
}

/// Why a group's known-cap sum is blank: none of its members has a cap.
fn cap_sum_reason(count: usize) -> Value {
    blank::unjudgeable(
        format!("구성 종목 {count}개 모두 시총이 없음 — 시총 합 없음"),
        "구성 종목 시총",
        "값 없음",
    )
}

/// Why a group's `as_of` is blank: only a sector fund's holdings carry their own date — a KIS or
/// US-source group is as of its source (`sources_as_of`); a fund without one names it.
fn group_as_of_reason(kind: GroupKind) -> Value {
    match kind {
        GroupKind::Fund => blank::unjudgeable(
            "섹터 ETF 편입 자료에 이 펀드의 기준일(as_of)이 없음",
            "섹터 ETF 편입 자료 as_of",
            "값 없음",
        ),
        _ => blank::not_applicable(
            "업종·섹터 묶음은 원천 파일의 기준일(sources_as_of)을 따름 — 묶음별 기준일 없음",
        ),
    }
}

/// Which group a membership is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
    /// KIS index industry (KR) · the US sector source's sector (US, [`us_reference`]).
    Sector,
    /// The US sector source's industry (US).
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
    /// Why `name` is blank (SB-52 reason; `None` = named).
    pub name_blank: Option<Value>,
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
    /// Why `cap` is blank (SB-52 reason; `None` = known): the cap source missing,
    /// unreadable, or without this instrument's value.
    pub cap_blank: Option<Value>,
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
    /// The US sector and cap sources the graph was built from (`None` = KR, or not built yet).
    pub us_sources: Option<UsSources>,
}

impl MarketGraph {
    /// The US sources this graph names ([`us_reference`]; the runner's before a build).
    pub fn us_sources(&self) -> UsSources {
        self.us_sources.unwrap_or(UsSources::RUNNER)
    }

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

/// One `sources_as_of` row; `why` = why the source is not loaded (then the row says it). A
/// loaded file without a date or a fetch instant says which (the NASDAQ screener file carries
/// its fetch date only — `parse_screener`).
fn stamp_json(source: &str, stamp: Option<&Stamp>, why: Option<String>) -> Value {
    let mut out = json!({
        "source": source,
        "as_of": stamp.and_then(|s| s.as_of.clone()),
        "fetched_at": stamp.and_then(|s| s.fetched_at.clone()),
        "blank_reason": why,
    });
    if stamp.is_some() {
        blank::reason_nulls(&mut out, |key: &str| match (key, source) {
            ("fetched_at", "nasdaq_screener") => blank::not_applicable(
                "NASDAQ 스크리너 파일은 받은 날짜(fetched_date)만 싣고 받은 시각은 싣지 않음 — 날짜는 as_of",
            ),
            ("fetched_at", _) => blank::unjudgeable(
                format!("{source} 파일에 받은 시각(fetched_at_utc·generated_at_utc) 칸이 없음"),
                source,
                "칸 없음",
            ),
            ("as_of", _) => blank::unjudgeable(
                format!("{source} 파일에 기준일 칸이 없거나 YYYYMMDD 날짜가 아님"),
                source,
                "칸 없음·형식 오류",
            ),
            _ => missing_value(key, "원천 기준일"),
        });
    }
    out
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

/// One `link_kinds` row; `column` = the map row column a member shares (`None` = the kind is a
/// list of its own, `links`, never a column).
fn link_kind(
    kind: &str,
    column: Option<&str>,
    label: &str,
    status: &str,
    basis: &str,
    why: Option<String>,
) -> Value {
    let mut out = json!({"kind": kind, "column": column, "label": label, "status": status, "basis": basis, "blank_reason": why});
    blank::reason_nulls(&mut out, |key: &str| match key {
        "column" => blank::not_applicable(
            "연계 자산은 지도 행의 열로 잇지 않음 — 관계 목록(links)의 양끝으로만 잇는다",
        ),
        _ => missing_value(key, "연결 종류"),
    });
    out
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
                name_blank: f.name.is_empty().then(|| {
                    blank::unjudgeable(
                        format!(
                            "섹터 ETF 편입 자료에 펀드 {} 의 이름(fund_name)이 비어 있음",
                            f.ticker
                        ),
                        "섹터 ETF 편입 자료 fund_name",
                        "값 없음",
                    )
                }),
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
                let name_blank = match status {
                    "OK" => None,
                    "UNRESOLVED" => Some(source_blank(
                        names,
                        names_missing,
                        format!(
                            "KIS 업종명 캐시(kis_sector_names.json)에 업종 코드 {key} 의 이름이 없음 — 코드로만 보임"
                        ),
                    )),
                    _ => Some(blank::not_applicable(
                        "KIS 업종 분류가 없는 종목을 모은 묶음(UNASSIGNED) — 묶음 이름 없음",
                    )),
                };
                sectors.push(Group {
                    id: format!("KR:{key}"),
                    code: key.clone(),
                    name,
                    name_status: status,
                    connects,
                    members: Vec::new(),
                    as_of: None,
                    name_blank,
                });
                sectors.len() - 1
            });
            let fund = held.and_then(|h| h.member_of.get(&member.code)).copied();
            if let Some(f) = fund {
                funds[f].members.push(nodes.len());
            }
            sectors[index].members.push(nodes.len());
            let cap = caps.and_then(|c| c.get(&member.code)).copied();
            nodes.push(Node {
                code: member.code.clone(),
                name: member.name.clone(),
                board: member.board.clone(),
                cap,
                cap_blank: cap.is_none().then(|| {
                    source_blank(
                        values,
                        values_missing,
                        format!(
                            "KIS 밸류 마스터(kis_value_master.json)에 종목 {} 의 시총(정수) 행이 없음",
                            member.code
                        ),
                    )
                }),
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

/// The US graph from the universe master, the runner's US sector and cap sources
/// ([`us_reference`]) and the SPDR holdings. Group names are the declared Korean names
/// (`taxonomy` sectors and `us_industries`, G10) where declared; the group `code` stays the
/// source's label every link and the tree key on.
fn us_graph(
    universe: &Watched<UsUniverse>,
    reference: &UsReference,
    holdings: &Watched<Holdings>,
    links: &Watched<Links>,
    taxonomy: Option<&Taxonomy>,
) -> MarketGraph {
    let universe_missing =
        "미장 유니버스 마스터 없음(us_universe_master.json — 분석 워커 기동 후 생성)";
    let (sector_read, cap_read) = (reference.sector(), reference.cap());
    let sector_label_of = us_reference::label(sector_read.source);
    let holdings_missing = "SPDR 섹터 ETF 보유 관측 없음(us_sector_etf_holdings.json — 수집기는 2026-10-18 폐지(발행처 약관 미확인) · 남은 파일만 읽음)";
    let held = holdings.outcome.loaded();
    let mut nodes = Vec::new();
    let mut sectors: Vec<Group> = Vec::new();
    let mut industries: Vec<Group> = Vec::new();
    let mut funds: Vec<Group> = fund_groups(held);
    let mut sector_index: BTreeMap<String, usize> = BTreeMap::new();
    let mut industry_index: BTreeMap<String, usize> = BTreeMap::new();
    if let Some(universe) = universe.outcome.loaded() {
        for member in &universe.members {
            let row = sector_read.sectors.get(&member.code);
            let sector_label = row.and_then(|r| r.sector.clone());
            let key = sector_label
                .clone()
                .unwrap_or_else(|| UNASSIGNED.to_string());
            let sector = *sector_index.entry(key.clone()).or_insert_with(|| {
                sectors.push(Group {
                    id: format!("US:{key}"),
                    code: key.clone(),
                    name: sector_label.as_deref().map(|label| {
                        taxonomy
                            .and_then(|t| t.us_sector_name(label))
                            .unwrap_or(label)
                            .to_string()
                    }),
                    name_status: if sector_label.is_some() {
                        "OK"
                    } else {
                        UNASSIGNED
                    },
                    connects: sector_label.is_some(),
                    members: Vec::new(),
                    as_of: None,
                    name_blank: sector_label.is_none().then(|| {
                        blank::not_applicable(format!(
                            "{sector_label_of} 섹터가 없는 종목을 모은 묶음(UNASSIGNED) — 묶음 이름 없음"
                        ))
                    }),
                });
                sectors.len() - 1
            });
            let industry = row.and_then(|r| r.industry.clone()).map(|label| {
                *industry_index.entry(label.clone()).or_insert_with(|| {
                    industries.push(Group {
                        id: format!("US:I:{label}"),
                        code: label.clone(),
                        name: Some(
                            taxonomy
                                .and_then(|t| t.us_industry_name(&label))
                                .unwrap_or(label.as_str())
                                .to_string(),
                        ),
                        name_status: "OK",
                        connects: true,
                        members: Vec::new(),
                        as_of: None,
                        name_blank: None,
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
            let cap_row = cap_read.caps.get(&member.code);
            let cap = cap_row.copied().flatten();
            let cap_blank = match (cap, cap_row) {
                (Some(_), _) => None,
                (None, Some(_)) => Some(cap_read.cap_empty(&member.code)),
                (None, None) => Some(cap_read.cell_blank(cap_read.row_missing(&member.code))),
            };
            nodes.push(Node {
                code: member.code.clone(),
                name: member.name.clone(),
                board: member.board.clone(),
                cap,
                cap_blank,
                sector,
                industry,
                fund,
            });
        }
    }
    let sector_ok = sector_read.ok();
    // The universe, each US source once (sector first), the holdings.
    let mut sources_as_of = vec![stamp_json(
        "us_universe_master",
        universe.outcome.loaded().map(|m| &m.stamp),
        universe.blank(universe_missing),
    )];
    sources_as_of.extend(reference.readings.iter().map(|reading| {
        stamp_json(
            reading.source.id(),
            reading.stamp.as_ref(),
            reading.blank.clone(),
        )
    }));
    sources_as_of.push(stamp_json(
        "us_sector_etf_holdings",
        held.map(|m| &m.stamp),
        holdings.blank(holdings_missing),
    ));
    let ambiguous = held.map_or(0, |h| h.ambiguous.len());
    let link_kinds = vec![
        link_kind(
            "SECTOR",
            Some("sector"),
            "같은 섹터",
            if sector_ok { "OK" } else { "NOT_READY" },
            us_reference::sector_basis(sector_read.source),
            sector_read.blank.clone(),
        ),
        link_kind(
            "INDUSTRY",
            Some("industry"),
            "같은 세부 업종",
            if sector_ok { "OK" } else { "NOT_READY" },
            us_reference::industry_basis(sector_read.source),
            sector_read.blank.clone(),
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
    let industries_blank = (!sector_ok).then(|| sector_read.blank.clone().unwrap_or_default());
    let funds_blank = holdings.blank(holdings_missing);
    let mut files = vec![universe.file(universe_missing)];
    files.extend(
        reference
            .readings
            .iter()
            .map(|reading| reading.file.clone()),
    );
    files.extend([holdings.file(holdings_missing), links.file(LINKS_MISSING)]);
    let mut graph = finish(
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
        files,
        Vec::new(),
    );
    graph.us_sources = Some(reference.sources);
    graph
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
        us_sources: None,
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
    /// Customer·supplier edges of the lake (`relations`: US Sampoq · 10-K XBRL, KR 사업보고서 tables).
    pub supply: Arc<supply::SupplySet>,
    /// Theme baskets from the theme ETFs' holdings (`config/theme_etfs.v1.json`, `themes`).
    pub themes: Arc<themes::ThemeSet>,
    /// KR daily caps of the KRX boards (analysis lake) — the rotation's point-in-time weights.
    pub caps_kr: Arc<caps::CapSet>,
    /// What every relations request reads whatever its instrument, built once per build of the
    /// parts it reads ([`RelationParts`]).
    relation_parts: Arc<RelationParts>,
}

/// The slot of `market` in a per-market pair (`[KR, US]`).
fn market_slot(market: &str) -> Option<usize> {
    match market {
        "KR" => Some(0),
        "US" => Some(1),
        _ => None,
    }
}

/// One customer · supplier claim on a roster: its position in the supply set's `edges`, the
/// seller's node and the buyer's node of that market's roster.
type OnRoster = (usize, usize, usize);

/// What every `ui.relationship_graph.v1` request over one index reads whatever its instrument
/// (DESK-1101 P0-2): the `edge_kinds[]` table and, per market, the lake's customer · supplier
/// claims with both ends on the roster and which of them touch each instrument. Built from the
/// two rosters, the tree, the supply set and the theme set — once per build of those parts
/// ([`Atlas::tick`] keeps it while none of them was rebuilt), never per request. Until
/// 2026-11-01 each request built every supply line of its market as JSON (US 3,425) to keep the
/// few touching one instrument and scanned the set twice more for `edge_kinds` (62–87 ms a US
/// request on an idle desk).
#[derive(Debug, Default)]
struct RelationParts {
    /// `edge_kinds[]` ([`edge_kinds_of`]).
    edge_kinds: Value,
    /// Per market (`[KR, US]`): the claims on its roster, in the set's order.
    supply: [Vec<OnRoster>; 2],
    /// Per market: an instrument code → the positions in `supply` of the claims with it at an
    /// end, ascending (a claim whose two ends share the code is listed once).
    touching: [HashMap<String, Vec<usize>>; 2],
}

impl RelationParts {
    fn build(index: &AtlasIndex) -> RelationParts {
        let supply = [supply_resolved(index, "KR"), supply_resolved(index, "US")];
        let mut touching: [HashMap<String, Vec<usize>>; 2] = Default::default();
        for (slot, graph) in [(0, &index.kr), (1, &index.us)] {
            for (at, &(_, a, b)) in supply[slot].iter().enumerate() {
                let (ca, cb) = (&graph.nodes[a].code, &graph.nodes[b].code);
                touching[slot].entry(ca.clone()).or_default().push(at);
                if cb != ca {
                    touching[slot].entry(cb.clone()).or_default().push(at);
                }
            }
        }
        RelationParts {
            edge_kinds: edge_kinds_of(index, &supply),
            supply,
            touching,
        }
    }
}

/// The supply set's claims of `market` whose both ends are on its roster, with the two node
/// indices (US: Sampoq + 10-K XBRL; KR: the 사업보고서 tables — `supply`). A ticker the master
/// spells `BRK.B` is the roster's `BRK/B` (and back).
fn supply_resolved(index: &AtlasIndex, market: &str) -> Vec<OnRoster> {
    let Some(g) = index.graph(market) else {
        return Vec::new();
    };
    let find = |t: &str| {
        g.by_code
            .get(t)
            .or_else(|| g.by_code.get(&t.replace('.', "/")))
            .or_else(|| g.by_code.get(&t.replace('/', ".")))
            .copied()
    };
    index
        .supply
        .edges
        .iter()
        .enumerate()
        .filter(|(_, e)| e.market.code() == market)
        .filter_map(|(i, e)| Some((i, find(&e.seller)?, find(&e.buyer)?)))
        .collect()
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
        let mut index = AtlasIndex {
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
                path: crate::desk_collect::market_data::LINKED_IDEAS_REPO_PATH.to_string(),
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
            themes: Arc::new(themes::ThemeSet::default()),
            caps_kr: Arc::new(caps::CapSet::default()),
            relation_parts: Arc::default(),
        };
        index.relation_parts = Arc::new(RelationParts::build(&index));
        index
    }

    /// The lake's customer·supplier edges of `market` whose both ends are on its roster, with the
    /// two node indices, in the set's order (resolved once per index parts, `supply_resolved`).
    pub fn supply_on_roster(&self, market: &str) -> Vec<(&supply::SupplyEdge, usize, usize)> {
        let Some(slot) = market_slot(market) else {
            return Vec::new();
        };
        self.relation_parts.supply[slot]
            .iter()
            .map(|&(i, a, b)| (&self.supply.edges[i], a, b))
            .collect()
    }

    /// The customer · supplier edges of `market` with the instrument `code` at an end, in the
    /// set's order — the edges of [`graph::instrument_edges`] of those kinds that touch it, built
    /// for it alone.
    pub fn supply_touching(&self, market: &str, code: &str) -> Vec<Value> {
        let Some(slot) = market_slot(market) else {
            return Vec::new();
        };
        let parts = &self.relation_parts;
        parts.touching[slot].get(code).map_or_else(Vec::new, |at| {
            at.iter()
                .map(|&p| {
                    let (i, a, b) = parts.supply[slot][p];
                    graph::supply_edge(self, market, &self.supply.edges[i], a, b)
                })
                .collect()
        })
    }

    /// `edge_kinds[]` (§21.1) of this index's parts, built with them (`edge_kinds_of`).
    pub fn edge_kinds(&self) -> &Value {
        &self.relation_parts.edge_kinds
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
            let mut row = json!({
                "relation_id": link.relation_id,
                "relation_type": link.relation_type,
                "label": link.label,
                "verified_at": link.verified_at,
                "evidence_url": link.evidence_url,
                "a": end(&link.kr_symbol, &a),
                "b": end(&link.linked_symbol, &b),
            });
            // `sources::parse_links` keeps an https evidence only; the other cells as written.
            blank::reason_nulls(&mut row, |key: &str| match key {
                "evidence_url" => blank::unjudgeable(
                    "연계 자산 행에 https 1차 근거 주소(evidence_url)가 없음 — https 가 아닌 주소는 근거로 싣지 않음",
                    "linked_ideas.json evidence_url",
                    "https 주소 없음",
                ),
                _ => blank::unjudgeable(
                    format!("연계 자산 행(linked_ideas.json)에 {key} 가 비어 있음"),
                    "linked_ideas.json",
                    "칸 없음",
                ),
            });
            out.push(row);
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
    us_reference: us_reference::UsReferenceReader,
    holdings: Watched<Holdings>,
    links: Watched<Links>,
    taxonomy: Watched<Taxonomy>,
    benchmarks: Watched<Benchmarks>,
    lake: LakeCoverage,
    /// The lake's first read on a thread of its own ([`Atlas::warm_lake`]), taken back where the
    /// tick reads the lake.
    lake_warming: Option<lake::Warming>,
    supply: supply::SupplyReader,
    themes: themes::ThemeReader,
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
            us_reference: us_reference::UsReferenceReader::new(root),
            holdings: Watched::new(
                "us_sector_etf_holdings",
                "data/us/state/us_sector_etf_holdings.json",
            ),
            links: Watched::new(
                "linked_ideas",
                crate::desk_collect::market_data::LINKED_IDEAS_REPO_PATH,
            ),
            taxonomy: Watched::new("atlas_taxonomy", "config/atlas_taxonomy.v1.json"),
            benchmarks: Watched::new(
                "benchmarks",
                "python/stockbot_io/universe/benchmarks.v1.json",
            ),
            lake: LakeCoverage::new(root),
            lake_warming: None,
            supply: supply::SupplyReader::new(root),
            themes: themes::ThemeReader::new(root),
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

    /// Starts the lake's first read on a thread of its own (once, before the first tick): the
    /// first tick reaches the atlas after every other part (2026-11-03: at 116 s, then 50.9 s
    /// decoding both markets' `D1` months, `atlas_lake`), and now takes that read back where it
    /// reads the lake, waiting only for what is left of it ([`lake::Warming`]).
    pub fn warm_lake(&mut self, now_us: i64) {
        if self.first && self.lake_warming.is_none() {
            self.lake_warming = lake::Warming::start(&self.root, now_us);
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
        self.tick_traced(now_us, runtime, names, &mut |_| {})
    }

    /// [`Atlas::tick`], naming each step to `trace` as it ends (`atlas_<step>`): the importer's
    /// traced tick and its first tick say which step took the time (2026-10-29: a first tick's
    /// atlas took 104–163 s, its steady ticks 0.3–1.3 s, with nothing to say where).
    pub fn tick_traced(
        &mut self,
        now_us: i64,
        runtime: &RuntimeRead,
        names: &Arc<NameIndex>,
        trace: &mut dyn FnMut(&'static str),
    ) -> AtlasTick {
        let root = self.root.clone();
        let kr_changed = self.kr_master.poll(&root, sources::parse_kr_master)
            | self.sector_names.poll(&root, sources::parse_sector_names)
            | self.values.poll(&root, sources::parse_value_master)
            | self.kr_holdings.poll(&root, sources::parse_kr_holdings);
        let declared_changed = self.taxonomy.poll(&root, taxonomy::parse_taxonomy)
            | self.benchmarks.poll(&root, taxonomy::parse_benchmarks);
        trace("atlas_kr_sources");
        // The US sector and cap: the runner's sources (T4.12 switch constants).
        let us_universe_changed = self.us_universe.poll(&root, sources::parse_us_universe);
        trace("atlas_us_universe");
        let us_reference_changed =
            self.us_reference
                .poll(&root, now_us, us_reference::UsSources::RUNNER);
        trace("atlas_us_reference");
        let us_changed = us_universe_changed
            | us_reference_changed
            | self.holdings.poll(&root, sources::parse_holdings);
        let links_changed = self.links.poll(&root, sources::parse_links);
        trace("atlas_us_sources");
        // The first read, when it started apart (`warm_lake`), and what moved since.
        let mut lake_changed = false;
        if let Some(warming) = self.lake_warming.take()
            && let Some((lake, changed)) = warming.land()
        {
            self.lake = lake;
            lake_changed = changed;
        }
        lake_changed |= self.lake.refresh(now_us);
        trace("atlas_lake");
        let supply_changed = self.supply.poll(now_us);
        trace("atlas_supply");
        let themes_changed = self.themes.poll(now_us);
        trace("atlas_themes");
        // Read by the rotation as of the tree's instant: a new set rebuilds the tree so that instant
        // is not older than the caps just received (no published model reads the caps).
        let caps_changed = self.caps.poll(now_us);
        trace("atlas_caps");
        let logos_changed = self.logos.refresh(now_us);
        trace("atlas_logos");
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
        trace("atlas_analysis");
        let names_changed = self
            .names
            .as_ref()
            .is_none_or(|known| !Arc::ptr_eq(known, names));
        self.names = Some(Arc::clone(names));
        let knowledge_changed = self.knowledge.refresh(&root) | names_changed;
        let library_changed = self.library.refresh(&root) | names_changed;
        trace("atlas_knowledge_library");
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
        trace("atlas_kr_graph");
        let us = if first || us_changed || links_changed || declared_changed {
            Arc::new(us_graph(
                &self.us_universe,
                &self.us_reference.current(),
                &self.holdings,
                &self.links,
                self.taxonomy.outcome.loaded(),
            ))
        } else {
            Arc::clone(&old.us)
        };
        trace("atlas_us_graph");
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
        trace("atlas_tree");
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
        trace("atlas_facts");
        let mut index = AtlasIndex {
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
            themes: Arc::clone(&self.themes.set),
            caps_kr: Arc::clone(&self.caps.set),
            relation_parts: Arc::clone(&old.relation_parts),
        };
        // Built from the rosters, the tree, the supply set and the theme set: kept while none of
        // them was rebuilt (each is a new `Arc` when it is, and `old` holds the ones it was built
        // from), so a request never builds it.
        let parts_kept = Arc::ptr_eq(&index.kr, &old.kr)
            && Arc::ptr_eq(&index.us, &old.us)
            && Arc::ptr_eq(&index.tree, &old.tree)
            && Arc::ptr_eq(&index.supply, &old.supply)
            && Arc::ptr_eq(&index.themes, &old.themes);
        if !parts_kept {
            index.relation_parts = Arc::new(RelationParts::build(&index));
        }
        trace("atlas_relation_parts");
        let map_changed = |market: &str| {
            first
                || links_changed
                || lake_changed
                || (market == "KR" && (kr_changed || index.bot_kr != old.bot_kr))
                || (market == "US" && (us_changed || index.bot_us != old.bot_us))
        };
        let mut tick = AtlasTick::default();
        if map_changed("KR") {
            tick.map_kr = Some(map_model(&index, "KR", now_ns));
        }
        if map_changed("US") {
            tick.map_us = Some(map_model(&index, "US", now_ns));
        }
        trace("atlas_maps");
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
        trace("atlas_knowledge_library_models");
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
        trace("atlas_sectors_model");
        if facts_changed
            || links_changed
            || supply_changed
            || themes_changed
            || logos_changed
            || runner_changed("KR")
            || runner_changed("US")
        {
            tick.graph_kr = Some(graph_model(&index, "KR"));
            tick.graph_us = Some(graph_model(&index, "US"));
        }
        trace("atlas_graph_models");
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
    // A loaded mapping's review (`taxonomy::parse_taxonomy`: a REVIEWED state requires its
    // reviewer and date; while PROPOSED they are not filled).
    let review = loaded.map(|t| {
        let mut review = json!({
            "state": t.review.state,
            "proposed_by": t.review.proposed_by,
            "proposed_at": t.review.proposed_at,
            "reviewed_by": t.review.reviewed_by,
            "reviewed_at": t.review.reviewed_at,
            "note": t.review.note,
        });
        let state = t.review.state.clone();
        blank::reason_nulls(&mut review, |key: &str| match key {
            "reviewed_by" | "reviewed_at" => blank::not_ready(
                format!("검토 전({state}) — 검토자·검토일은 검토(REVIEWED) 때 채워짐"),
                None,
                None,
                "",
            ),
            "note" => blank::not_applicable("선언 매핑 파일이 검토 메모(note)를 싣지 않음"),
            _ => blank::unjudgeable(
                format!("선언 매핑 파일의 review 에 {key} 칸이 없음"),
                slot.rel,
                "칸 없음",
            ),
        });
        review
    });
    json!({
        "schema": taxonomy::TAXONOMY_SCHEMA,
        "version": loaded.map(|t| t.version.clone()),
        "review": review,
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
    blank::reason_nulls(&mut out, |key: &str| match key {
        "name" => name_reason(group),
        "mcap_sum" => cap_sum_reason(group.members.len()),
        _ => missing_value(key, "지도 묶음"),
    });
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

/// `ui.market_map.v1` of `market` at `now_ns` (the closes knowable then).
fn map_model(index: &AtlasIndex, market: &str, now_ns: i64) -> ModelOutput {
    let graph: &MarketGraph = if market == "KR" { &index.kr } else { &index.us };
    let series = index.tree.series.get(market);
    let mut change_known = 0_usize;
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
            let change = close_change(series.and_then(|s| s.get(&node.code)), now_ns);
            change_known += usize::from(change.is_some());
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
                change.map(|(bp, _)| bp),
                change.map(|(_, date)| lake::date_text(date)),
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
    let mut data = json!({
        "market": market,
        "status": status,
        "blank_reason": graph.blank_reason,
        "sources_as_of": graph.sources_as_of,
        "counts": {
            "nodes": graph.nodes.len(),
            "sectors": graph.sectors.len(),
            "sector_assigned": graph.nodes.iter().filter(|n| graph.sectors[n.sector].connects).count(),
            "mcap_known": graph.nodes.iter().filter(|n| n.cap.is_some()).count(),
            "close_change_known": change_known,
        },
        "mcap_unit": graph.mcap_unit,
        "day_change": {
            "basis": "D1_LAST_TWO_COMPLETED_CLOSES",
            "unit": "bp",
            "rule": DAY_CHANGE_RULE,
            "live": "ui.atlas_intraday.v1",
        },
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
    if let Some(lake) = data.pointer_mut("/bot/lake") {
        blank::reason_nulls(lake, |key: &str| match key {
            "partitions" | "instruments" => lake_blank(index, market),
            _ => missing_value(key, "지도 레이크 범위"),
        });
    }
    if let Some(block) = data.get_mut("bot") {
        blank::reason_nulls(block, |key: &str| match key {
            "runtime_source" => blank::not_ready(
                "임포터가 아직 러너 원천을 읽지 않음 — 첫 틱 전",
                None,
                None,
                "",
            ),
            _ => missing_value(key, "지도 러너 사실"),
        });
    }
    let mut files = graph.files.clone();
    files.push(index.lake_file.clone());
    files.extend(bot.files.iter().cloned());
    ModelOutput {
        data,
        files,
        volatile: &[],
    }
}

/// Why a cell the relations graph's facts give (weights, standing) is blank: no facts for the
/// market yet (they are built with the tree, [`graph::build`]).
fn no_facts() -> Value {
    blank::unjudgeable(
        "관계망 사실(비중·섹터 안 자리)이 이 시장에 아직 없음 — 분류 계층을 만든 뒤 함께 만들어짐",
        "관계망 사실(graph facts)",
        "없음",
    )
}

/// Why a runner cell of an instrument is blank: no runner deployment is configured
/// (`NOT_CONFIGURED`), so neither a binding nor a holding is stated.
fn runner_unset(bot: &BotFacts, key: &str) -> Value {
    match key {
        "bound" | "held" if bot.status == "NOT_CONFIGURED" => blank::not_applicable(
            "러너 배포 설정 없음(NOT_CONFIGURED) — 러너 바인딩·보유 판정 없음",
        ),
        _ => missing_value(key, "러너 사실"),
    }
}

/// Why the lake coverage of `market` is blank: the lake's own reason when it is missing or not
/// readable, else no `D1` partition of the market was recorded.
fn lake_blank(index: &AtlasIndex, market: &str) -> Value {
    match &index.lake_file.blank_reason {
        Some(why) => blank::unjudgeable(why.clone(), "lake D1", "없음·읽지 못함"),
        None => blank::not_ready(
            format!("레이크에 {market} 일봉 파티션 기록 없음"),
            None,
            None,
            "",
        ),
    }
}

/// `edge_kinds[]` (§21.1): each relation-line kind, its level, its source and
/// its status per market — over `on_roster`, each market's supply claims on its roster
/// ([`supply_resolved`]); read through [`AtlasIndex::edge_kinds`].
fn edge_kinds_of(index: &AtlasIndex, on_roster: &[Vec<OnRoster>; 2]) -> Value {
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
    // 공급·고객(4f 2026-10-08, f1 10-18, tri2 10-18): 두 시장 모두 생산자가 있다(supply::SOURCES — 국장
    // dart_business_table, 미장 sampoq_sc · sec_xbrl_concentration), 그래서 NO_PRODUCER 가 아니다.
    // 그 시장 원천의 간선이 명단에 있으면 OK; 원천 행은 읽었으나 양 끝이 명단으로 풀린 관계가 없으면 EMPTY;
    // 원천 행이 아직 없으면 NOT_READY + 어느 원천인지(읽기 실패가 있으면 그 사유를 덧붙임).
    let supply_kind = |kind: &'static str, why: &'static str| {
        move |g: &MarketGraph| -> (String, Option<String>) {
            if market_slot(g.market).is_some_and(|slot| {
                on_roster[slot]
                    .iter()
                    .any(|&(i, ..)| index.supply.edges[i].kind == kind)
            }) {
                return ("OK".to_string(), None);
            }
            let sources: Vec<&'static str> = supply::SOURCES
                .iter()
                .filter(|(_, market, _)| market.code() == g.market)
                .map(|(source, ..)| *source)
                .collect();
            let claims: usize = sources
                .iter()
                .map(|s| index.supply.claims_by_source.get(*s).copied().unwrap_or(0))
                .sum();
            let failed = index
                .supply
                .blank
                .as_deref()
                .map(|b| format!(" — {b}"))
                .unwrap_or_default();
            if claims > 0 {
                return ("EMPTY".to_string(), Some(format!("{why}{failed}")));
            }
            let ids = sources
                .iter()
                .map(|s| format!("source={s}"))
                .collect::<Vec<_>>()
                .join(" · ");
            (
                "NOT_READY".to_string(),
                Some(format!(
                    "원천은 있음 — 레이크에 relations {ids} 행 없음{failed}"
                )),
            )
        }
    };
    let us_sector = index.us.us_sources().sector;
    let in_sector_source = format!(
        "atlas_taxonomy(국장 분야 → 섹터) · {}(미장)",
        us_reference::sector_axis(us_sector)
    );
    let in_sector_basis = format!(
        "선언 매핑 파일과 {} 섹터 라벨",
        us_reference::short(us_sector)
    );
    let in_field_source = format!(
        "KIS 지수업종(국장) · {} (섹터, 세부 업종)(미장)",
        us_reference::label(us_sector)
    );
    let rows = [
        (
            "IN_SECTOR",
            "SECTOR",
            "섹터에 속함",
            in_sector_source.as_str(),
            in_sector_basis.as_str(),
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
            in_field_source.as_str(),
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
            "국장 = DART 사업보고서 매입처 표(공시 원문, relations source=dart_business_table) · 미장 = 10-K XBRL 집중 공시(sec_xbrl_concentration) + Sampoq 공급망 데이터셋(10-K 의 제3자 언어모델 추출 · DEGRADED) — 표시 전용",
            "공시가 밝힌 공급 관계(a = 파는 쪽, b = 사는 쪽, disclosed_by = 밝힌 쪽)",
            per_market(&supply_kind(
                supply::SUPPLY_CHAIN,
                "양 끝이 이 시장 종목으로 풀린 공급 관계 없음(원천 수집 전이거나 상대가 비상장·이름 없음)",
            )),
        ),
        (
            "CUSTOMER",
            "INSTRUMENT",
            "주요 고객",
            "국장 = DART 사업보고서 매출처 표(공시 원문, dart_business_table) · 미장 = 10-K XBRL 고객 집중 공시(sec_xbrl_concentration) + Sampoq(제3자 언어모델 추출 · DEGRADED) — 이름 없는 고객(Customer A 등)은 선 없음, 표시 전용",
            "공시가 밝힌 고객 관계(a = 파는 쪽, b = 사는 쪽, disclosed_by = 밝힌 쪽)",
            per_market(&supply_kind(
                supply::CUSTOMER,
                "양 끝이 이 시장 종목으로 풀린 고객 관계 없음(원천 수집 전이거나 상대가 비상장·이름 없음)",
            )),
        ),
        (
            "THEME",
            "INSTRUMENT",
            "같은 테마",
            "테마 ETF 의 실제 보유(config/theme_etfs.v1.json — 국장 kr_etf_holdings.v1 KIS 구성종목 · 미장 N-PORT 보고, 분기 끝 + 약 60일)",
            "그 테마 ETF 들이 담은 종목 — 비중 = 담은 ETF 들에서의 비중 평균(담지 않은 ETF 는 0 이 아님)",
            per_market(&|g: &MarketGraph| {
                let any = index
                    .themes
                    .themes
                    .iter()
                    .any(|t| !t.part(g.market).members.is_empty());
                if any {
                    ("OK".to_string(), None)
                } else {
                    let why = index.themes.blank.clone().unwrap_or_else(|| {
                        "선언된 테마 ETF 의 보유를 아직 하나도 읽지 못함 — theme_receipts 참고"
                            .to_string()
                    });
                    ("NOT_READY".to_string(), Some(why))
                }
            }),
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
            let mut row = json!({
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
            });
            blank::reason_nulls(&mut row, |key: &str| match key {
                "as_of" => blank::unjudgeable(
                    format!(
                        "기준 종목 일봉 없음 — {}",
                        m.benchmark["blank_reason"]
                            .as_str()
                            .unwrap_or("세션 축이 비어 있음")
                    ),
                    "기준 종목 일봉",
                    "값 없음",
                ),
                _ => missing_value(key, "분류 계층 시장"),
            });
            row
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
                            let mut part = json!({
                                "market": m.market,
                                "fields": fields,
                                "count": count,
                                "mcap_sum": sum,
                                "rs": t.sector_rs_json(m, s),
                            });
                            blank::reason_nulls(&mut part, |key: &str| match key {
                                "mcap_sum" if count == 0 => blank::not_applicable(format!(
                                    "이 시장({})에 이 섹터의 분야·구성 종목 없음 — 시총 합 없음",
                                    m.market
                                )),
                                "mcap_sum" => blank::unjudgeable(
                                    format!("구성 분야 {fields}개 모두 시총 합이 없음 — 시총 합 없음"),
                                    "구성 분야 시총",
                                    "값 없음",
                                ),
                                _ => missing_value(key, "섹터의 시장 부분"),
                            });
                            part
                        }).collect::<Vec<_>>(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    // The US fields' source: the US sector source ([`us_reference`]).
    let us_sector = index.us.us_sources().sector;
    let (us_label, us_column) = (
        us_reference::label(us_sector),
        us_reference::industry_column(us_sector),
    );
    let fields: Vec<Value> = t
        .fields
        .iter()
        .enumerate()
        .map(|(f, field)| {
            let graph = graph_of(index, field.market);
            let (codes, us_sector_label, industry, kind) = match &field.source {
                tree::FieldSource::Kis(codes) => (json!(codes), Value::Null, Value::Null, "KIS"),
                tree::FieldSource::Us(sector, industry) => {
                    (Value::Null, json!(sector), json!(industry), us_reference::kind_code(us_sector))
                }
            };
            // A field is one producer's class: KIS codes (KR) or the US source's sector and
            // industry (US) — never both.
            let mut source = json!({"kind": kind, "codes": codes, "us_sector": us_sector_label, "industry": industry});
            let kis = kind == "KIS";
            blank::reason_nulls(&mut source, |key: &str| match (kis, key) {
                (true, "us_sector" | "industry") => blank::not_applicable(format!(
                    "국장 분야는 KIS 업종 코드로 정함 — 미장 {} 섹터·세부 업종 없음",
                    us_reference::short(us_sector)
                )),
                (false, "codes") => blank::not_applicable(format!(
                    "미장 분야는 {us_label} 섹터·세부 업종으로 정함 — KIS 업종 코드 없음"
                )),
                (false, "industry") => blank::unjudgeable(
                    format!("{us_label} 행에 세부 업종({us_column})이 비어 있음 — 섹터만으로 묶은 분야"),
                    &format!("{us_label} {us_column}"),
                    "값 없음",
                ),
                _ => missing_value(key, "분야 원천"),
            });
            let mut row = json!({
                "id": field.id,
                "market": field.market,
                "name": field.name,
                "name_status": field.name_status,
                "sector": field.sector.and_then(|s| t.taxonomy.as_deref().map(|tax| tax.sectors[s].id.clone())),
                "sector_blank_reason": field.sector_blank,
                "source": source,
                "count": field.members.len(),
                "mcap_known": field.mcap_known,
                "mcap_sum": field.mcap_sum,
                "with_bars": field.with_bars,
                "rs": t.field_rs_json(f),
                "leaders": t.leaders(f, graph).into_iter().map(|m| t.peer_json(graph, m, None)).collect::<Vec<_>>(),
            });
            blank::reason_nulls(&mut row, |key: &str| match key {
                "sector" => t.field_sector_blank(f),
                "mcap_sum" => cap_sum_reason(field.members.len()),
                _ => missing_value(key, "분류 계층 분야"),
            });
            row
        })
        .collect();
    let edges: Vec<Value> = t
        .edges
        .iter()
        .map(|e| {
            let mut edge = json!({
                "kind": "CROSS_MARKET_FIELD",
                "a": t.fields[e.kr].id,
                "b": t.fields[e.us].id,
                "basis": e.basis,
                "review_state": t.review_state(),
            });
            blank::reason_nulls(&mut edge, |key: &str| match key {
                "review_state" => t.review_state_blank(),
                _ => missing_value(key, "국장·미장 대응 분야 선"),
            });
            edge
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
        "edge_kinds": index.edge_kinds().clone(),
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
            let last = coverage
                .and_then(|c| c.instruments.get(&node.code))
                .map(|c| c.last.clone());
            let mut lake_cell =
                json!({"status": if last.is_some() { "OK" } else { "NO_BARS" }, "last_date": last});
            blank::reason_nulls(&mut lake_cell, |key: &str| match key {
                "last_date" if coverage.is_none() => lake_blank(index, market),
                "last_date" => {
                    blank::unjudgeable("레이크에 이 종목의 일봉이 없음", "lake D1", "봉 없음")
                }
                _ => missing_value(key, "분야 종목 레이크 범위"),
            });
            let mut bot_cell = json!({
                "bound": (bot.status != "NOT_CONFIGURED").then(|| state.is_some_and(|s| s.bound)),
                "candidates": state.map_or(0, |s| s.candidates.len()),
                "held": (bot.status != "NOT_CONFIGURED").then(|| state.map_or(0, |s| s.held)),
            });
            blank::reason_nulls(&mut bot_cell, |key: &str| runner_unset(bot, key));
            let mut row = json!({
                "code": node.code,
                "name": node.name,
                "board": node.board,
                "mcap": node.cap,
                "leader": leaders.contains(&m),
                "rs": rs.map_or(json!([]), |r| t.node_rs_json(r, m, true)),
                "lake": lake_cell,
                "bot": bot_cell,
            });
            blank::reason_nulls(&mut row, |key: &str| match key {
                "mcap" => cap_reason(node),
                _ => missing_value(key, "분야 종목"),
            });
            row
        })
        .collect();
    let next = offset.saturating_add(limit);
    let mut field_cell = json!({
        "id": field.id,
        "name": field.name,
        "sector": t.sector_ref(field.sector),
        "count": total,
    });
    blank::reason_nulls(&mut field_cell, |key: &str| match key {
        "sector" => t.field_sector_blank(f),
        _ => missing_value(key, "분야"),
    });
    let mut data = json!({
        "market": market,
        "field": field_cell,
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
    blank::reason_nulls(&mut data, |key: &str| match key {
        "next_offset" => blank::not_applicable(format!(
            "마지막 쪽 — 구성 종목 {total}개를 이 쪽까지 모두 실음, 다음 쪽 없음"
        )),
        _ => missing_value(key, "분야 구성 종목 쪽"),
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
    // A producer class carries no date of its own (its source file's is `sources_as_of`).
    let class_as_of = || {
        blank::not_applicable(
            "분야·세부 업종 소속은 생산자 분류 — 소속별 기준일 없음(원천 파일 기준일은 지도의 sources_as_of)",
        )
    };
    if let Some(f) = field {
        let fl = &t.fields[f];
        if let Some(s) = fl.sector {
            spanned.insert(s);
        }
        let mut row = json!({
            "kind": "FIELD", "id": fl.id, "name": fl.name,
            "sector": fl.sector.and_then(|s| tax.map(|x| x.sectors[s].id.clone())),
            "source": if market == "KR" { "KIS 지수업종" } else { us_reference::label(graph.us_sources().sector) },
            "as_of": null,
        });
        blank::reason_nulls(&mut row, |key: &str| match key {
            "sector" => t.field_sector_blank(f),
            "as_of" => class_as_of(),
            _ => missing_value(key, "분야 소속"),
        });
        memberships.push(row);
    }
    if let Some(fi) = node.fund {
        let fund = &graph.funds[fi];
        let sector = tax.and_then(|x| x.fund_sectors.get(&fund.code.to_uppercase()).copied());
        if let Some(s) = sector {
            spanned.insert(s);
        }
        let mut row = json!({
            "kind": "SECTOR_ETF", "id": fund.id, "name": fund.name,
            "sector": sector.and_then(|s| tax.map(|x| x.sectors[s].id.clone())),
            "source": if market == "KR" { "TIGER 200 섹터 ETF 편입(관측 전용)" } else { "SPDR 섹터 ETF 편입(관측 전용)" },
            "as_of": fund.as_of,
        });
        blank::reason_nulls(&mut row, |key: &str| match key {
            "sector" if tax.is_none() => blank::unjudgeable(
                format!(
                    "선언 매핑(atlas_taxonomy)이 읽히지 않아 펀드의 섹터를 정하지 못함 — {}",
                    t.taxonomy_json["blank_reason"]
                        .as_str()
                        .unwrap_or("선언 매핑 없음")
                ),
                "config/atlas_taxonomy.v1.json",
                "없음·읽지 못함",
            ),
            "sector" => blank::unjudgeable(
                format!(
                    "선언 매핑(fund_sectors)에 펀드 {} 의 섹터가 없음",
                    fund.code
                ),
                "config/atlas_taxonomy.v1.json fund_sectors",
                "선언 없음",
            ),
            "name" => name_reason(fund),
            "as_of" => group_as_of_reason(GroupKind::Fund),
            _ => missing_value(key, "섹터 ETF 소속"),
        });
        memberships.push(row);
    }
    if let Some(ii) = node.industry {
        let industry = &graph.industries[ii];
        let mut row = json!({
            "kind": "US_INDUSTRY", "id": industry.id, "name": industry.name,
            "sector": null,
            "source": format!("{} 세부 업종(섹터를 가로지르는 같은 라벨)", us_reference::label(graph.us_sources().sector)),
            "as_of": null,
        });
        blank::reason_nulls(&mut row, |key: &str| match key {
            "sector" => blank::not_applicable(
                "세부 업종은 섹터를 가로지르는 같은 라벨 — 한 섹터에 속하지 않음",
            ),
            "as_of" => class_as_of(),
            _ => missing_value(key, "세부 업종 소속"),
        });
        memberships.push(row);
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
                let mut row = json!({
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
                });
                // Without its own return the window says why (`blank_reason`); a measured one
                // names the return it is compared with that is missing.
                if r.ret.is_some() {
                    blank::reason_nulls(&mut row, |key: &str| t.rs_blank(m, field, w, key));
                }
                row
            })
            .collect();
        let bench_why = || {
            blank::unjudgeable(
                format!(
                    "기준 종목 없음 — {}",
                    m.benchmark["blank_reason"]
                        .as_str()
                        .unwrap_or("기준 종목 등록부에 이 시장 없음")
                ),
                "python/stockbot_io/universe/benchmarks.v1.json",
                "없음·읽지 못함",
            )
        };
        let mut benchmark = json!({"instrument_id": m.benchmark["instrument_id"], "name": m.benchmark["name"]});
        blank::reason_nulls(&mut benchmark, |_key: &str| bench_why());
        let mut block = json!({
            "as_of": m.as_of.map(lake::date_text),
            "benchmark": benchmark,
            "weight_basis": m.weight_basis,
            "windows": windows,
            "desk": tree::RS_DESK,
            "runner": tree::rs_member_json(index.bot(market), &node.code),
            "blank_reason": m.benchmark["blank_reason"],
        });
        blank::reason_nulls(&mut block, |key: &str| match key {
            "as_of" => bench_why(),
            _ => missing_value(key, "상대강도"),
        });
        block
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
    let mut weights_cell = json!({
        "field_bp": weights.and_then(|w| w.0),
        "sector_bp": weights.and_then(|w| w.1),
        "basis": "시총 ÷ 분야(섹터의 이 시장 부분) 시총 합, 만분율 — 현재 시총 원천",
        "blank_reason": weights.is_none_or(|w| w.0.is_none()).then_some(if node.cap.is_none() { "시총 없음" } else { "분야 시총 합 없음" }),
    });
    // `graph::share_bp`: a part has a share exactly when its own cap is known and it has a
    // parent (a field; a field with a declared sector).
    blank::reason_nulls(&mut weights_cell, |key: &str| match key {
        _ if weights.is_none() => no_facts(),
        _ if node.cap.is_none() => cap_reason(node),
        _ if field.is_none() => blank::not_applicable(unassigned_reason),
        "sector_bp" => match field {
            Some(f) if t.fields[f].sector.is_none() => t.field_sector_blank(f),
            _ => missing_value(key, "종목 비중"),
        },
        _ => missing_value(key, "종목 비중"),
    });
    out.insert("weights".into(), weights_cell);
    let snapshot = index.analysis_of(market);
    let position = facts.and_then(|f| f.positions.get(&node.code));
    // Why stage 1 says nothing of the instrument: no partition for the market (its reason).
    let analysis_absent = || {
        blank::unjudgeable(
            format!(
                "1단 전 종목 분석 없음 — {}",
                facts
                    .and_then(|f| f.analysis["blank_reason"].as_str())
                    .unwrap_or("이 시장의 analysis_universe 파티션 없음")
            ),
            "data/lake/analysis/analysis_universe",
            "없음",
        )
    };
    let mut position_cell = json!({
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
    });
    blank::reason_nulls(&mut position_cell, |key: &str| match (snapshot, position) {
        (None, _) => analysis_absent(),
        (Some(_), None) => blank::unjudgeable(
            "1단 분석 파티션에 이 종목 행이 없음",
            "analysis_universe.v1",
            "행 없음",
        ),
        (Some(_), Some(_)) => blank::unjudgeable(
            format!(
                "1단 분석 행에 {key} 값이 비어 있음 — 일봉 252세션 미만이면 52주 값을 내지 않음"
            ),
            "analysis_universe.v1",
            "값 없음",
        ),
    });
    out.insert("position52".into(), position_cell);
    let verdicts: Vec<Value> = snapshot
        .map(|s| s.verdicts(&node.code))
        .unwrap_or_default()
        .into_iter()
        .map(|v| {
            let mut row = json!({
                "metric": v.metric, "unit": v.unit, "value": v.value, "status": v.status,
                "group": v.group, "sample": v.sample, "percentile": v.percentile,
                "position": v.position, "verdict": v.verdict, "blank_reason": v.blank_reason,
            });
            // The producer's row reason covers a comparison it could not make; a compared
            // metric without a direction has no verdict.
            if v.blank_reason.is_none() {
                blank::reason_nulls(&mut row, |key: &str| match key {
                    "verdict" => {
                        blank::not_applicable("방향(유리·불리)이 정해지지 않은 지표 — 판정 없음")
                    }
                    "unit" => blank::not_applicable("단위 없는 지표(비율·배수)"),
                    _ => blank::unjudgeable(
                        format!("1단 판정 행(analysis_evaluations)에 {key} 값이 비어 있음"),
                        "analysis_evaluations.v1",
                        "값 없음",
                    ),
                });
            }
            row
        })
        .collect();
    let mut verdicts_cell = json!({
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
    });
    blank::reason_nulls(&mut verdicts_cell, |key: &str| match key {
        "date" => analysis_absent(),
        _ => missing_value(key, "1단 판정"),
    });
    out.insert("verdicts".into(), verdicts_cell);
    // Supply · customer lines touching this instrument (a = the seller, b = the buyer), the map
    // document's edge shape — the relation focus draws them; the map document no longer carries
    // the market's every supply line (2026-11-01, `graph::build`). Only the lines touching it are
    // built (the index's parts say which), never the market's every line (P0-2).
    let supply_edges = index.supply_touching(market, &node.code);
    let issuers: Vec<Value> = graph::issuer_edges(index)
        .into_iter()
        .filter_map(|e| {
            let mine = |end: &Value| end["market"] == market && end["code"] == node.code.as_str();
            let other = if mine(&e["a"]) {
                e["b"].clone()
            } else if mine(&e["b"]) {
                e["a"].clone()
            } else {
                return None;
            };
            let mut row = json!({
                "market": other["market"], "code": other["code"], "name": other["name"],
                "basis": e["basis"], "evidence_url": e["evidence_url"], "review_state": e["review_state"],
            });
            // The edge's own reasons (`graph::issuer_edges`) travel with its cells.
            for key in ["basis", "evidence_url", "review_state"] {
                let own = &e[format!("{key}_blank_reason").as_str()];
                if !own.is_null() {
                    row[format!("{key}_blank_reason")] = own.clone();
                }
            }
            blank::reason_nulls(&mut row, |key: &str| {
                missing_value(key, "동일 발행사 상대 종목")
            });
            Some(row)
        })
        .collect();
    out.insert("issuers".into(), Value::Array(issuers));
    out.insert("supply_edges".into(), Value::Array(supply_edges));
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
                let mut row = json!({
                    "field": t.field_ref(o),
                    "basis": basis,
                    "review_state": t.review_state(),
                    "count": other.members.len(),
                    "rs": t.field_rs_json(o),
                    "leaders": t.leaders(o, og).into_iter().map(|m| t.peer_json(og, m, None)).collect::<Vec<_>>(),
                });
                blank::reason_nulls(&mut row, |key: &str| match key {
                    "review_state" => t.review_state_blank(),
                    _ => missing_value(key, "다른 시장 대응 분야"),
                });
                row
            })
            .collect(),
        _ => Vec::new(),
    };
    out.insert("counterparts".into(), Value::Array(counterparts));
    out.insert("edge_kinds".into(), index.edge_kinds().clone());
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

/// One member of a group as the relations model lists it (and `ui.symbol_quick.v1` copies),
/// its cap's blank with the cap source's cause ([`cap_reason`]).
fn member_json(graph: &MarketGraph, index: usize) -> Value {
    let node = &graph.nodes[index];
    let mut out = json!({"code": node.code, "name": node.name, "mcap": node.cap});
    blank::reason_nulls(&mut out, |key: &str| match key {
        "mcap" => cap_reason(node),
        _ => missing_value(key, "묶음 구성 종목"),
    });
    out
}

fn basis_of(graph: &MarketGraph, kind: GroupKind) -> Value {
    graph
        .link_kinds
        .iter()
        .find(|k| k["kind"] == kind.code())
        .map(|k| k["basis"].clone())
        .unwrap_or(Value::Null)
}

/// Same-theme peers a relation focus lists per theme (DESK-1018 §6.1 "종류별 상위 N").
pub const THEME_PEERS: usize = 12;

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
        let mut out = json!({"kind": kind.code(), "id": g.id, "code": g.code, "name": g.name, "name_status": g.name_status, "connects": g.connects});
        blank::reason_nulls(&mut out, |key: &str| match key {
            "name" => name_reason(g),
            _ => missing_value(key, "종목의 묶음"),
        });
        out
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
            let mut row = json!({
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
            });
            blank::reason_nulls(&mut row, |key: &str| match key {
                "name" => name_reason(g),
                "as_of" => group_as_of_reason(kind),
                _ => missing_value(key, "종목의 묶음"),
            });
            row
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
                        let mut sector =
                            json!({"id": s.id, "name": s.name, "name_status": s.name_status});
                        blank::reason_nulls(&mut sector, |key: &str| match key {
                            "name" => name_reason(s),
                            _ => missing_value(key, "연계 상대의 섹터"),
                        });
                        sector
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
    let mut runtime = json!({
        "status": bot.status,
        "blank_reason": bot.source.get("blank_reason").cloned().unwrap_or(Value::Null),
        "as_of": bot.source.get("as_of").cloned().unwrap_or(Value::Null),
        "bound": (bot.status != "NOT_CONFIGURED").then(|| state.is_some_and(|s| s.bound)),
        "candidates": state.map(|s| s.candidates.iter().map(|(id, st, entry, strategy)| {
            let mut row = json!({
                "candidate_id": id, "state": st, "entry_state": entry, "strategy_id": strategy,
            });
            blank::reason_nulls(&mut row, |key: &str| match key {
                "entry_state" => blank::not_applicable(
                    "시나리오 준비(SCENARIO_READY) 전 — 진입 상태 없음",
                ),
                _ => missing_value(key, "러너 열린 후보"),
            });
            row
        }).collect::<Vec<_>>()).unwrap_or_default(),
        "held": (bot.status != "NOT_CONFIGURED").then(|| state.map_or(0, |s| s.held)),
    });
    // The runner header's own `as_of` reason (`runtime::source_block`), else why it was not read.
    let as_of_own = bot
        .source
        .get("as_of_blank_reason")
        .filter(|why| !why.is_null())
        .cloned();
    blank::reason_nulls(&mut runtime, |key: &str| match key {
        "as_of" => as_of_own.clone().unwrap_or_else(|| match bot.status {
            "NOT_CONFIGURED" => blank::not_applicable(
                "러너 배포 설정 없음(NOT_CONFIGURED) — 러너 틱 기록 시각 없음",
            ),
            _ => blank::not_ready(
                "임포터가 아직 러너 원천을 읽지 않음 — 첫 틱 전",
                None,
                None,
                "",
            ),
        }),
        _ => runner_unset(bot, key),
    });
    let links_blank = links.is_empty().then(|| {
        index
            .links_blank
            .clone()
            .or_else(|| index.links.as_ref().and_then(|l| l.blank_reason.clone()))
            .unwrap_or_else(|| "이 종목에 닿는 활성 연계 관계 없음".to_string())
    });
    let extras = relation_extras(index, market, at, depth);
    let mut center = json!({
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
    });
    blank::reason_nulls(&mut center, |key: &str| match key {
        "mcap" => cap_reason(node),
        _ => missing_value(key, "관계 중심 종목"),
    });
    let mut data = json!({
        "market": market,
        "code": code,
        "depth": depth,
        "center": center,
        "bot": {"lake": lake, "runtime": runtime},
        "groups": groups,
        "links": links,
        "links_blank_reason": links_blank,
        "link_kinds": graph.link_kinds,
        "themes": themes::focus_json(&index.themes, market, &code, THEME_PEERS, |c| {
            graph.by_code.get(c).map(|&i| graph.nodes[i].name.clone())
        }),
        "gaps": gaps(),
    });
    if let Some(object) = data.as_object_mut() {
        object.extend(extras);
    }
    // The relative-strength block hangs on the tree's part for the market.
    blank::reason_nulls(&mut data, |key: &str| match key {
        "rs" => blank::unjudgeable(
            "이 시장의 상대강도 표가 없음 — 아틀라스 분류 계층이 아직 만들어지지 않음",
            "아틀라스 분류 계층(atlas tree)",
            "없음",
        ),
        _ => missing_value(key, "관계 그래프"),
    });
    let mut files = graph.files.clone();
    files.push(index.lake_file.clone());
    files.extend(index.tree_files.iter().cloned());
    files.extend(bot.files.iter().cloned());
    Ok((data, files))
}

#[cfg(test)]
mod tests {
    //! The relations' parts at the desk's scale (2026-11-01: KR 2,721 instruments with 724
    //! supply lines on the roster, US 5,618 with 3,425): what a request reads of them equals the
    //! full scan it replaced, and how long a request takes each way (`--ignored`).

    use std::time::Instant;

    use stock_domain::market::MarketId;

    use super::*;

    const SECTORS: usize = 12;

    fn roster(market: &'static str, codes: &[String]) -> MarketGraph {
        let nodes: Vec<Node> = codes
            .iter()
            .enumerate()
            .map(|(i, code)| Node {
                code: code.clone(),
                name: format!("{code} 회사"),
                board: "BOARD".to_string(),
                cap: Some(1_000 + i64::try_from(i).unwrap_or(0)),
                cap_blank: None,
                sector: i % SECTORS,
                industry: None,
                fund: None,
            })
            .collect();
        let sectors = (0..SECTORS)
            .map(|s| Group {
                id: format!("{market}:S{s}"),
                code: format!("S{s}"),
                name: Some(format!("섹터 {s}")),
                name_status: "OK",
                connects: true,
                members: (0..nodes.len()).filter(|i| i % SECTORS == s).collect(),
                as_of: None,
                name_blank: None,
            })
            .collect();
        finish(
            market,
            nodes,
            sectors,
            Vec::new(),
            Vec::new(),
            "UNIT",
            None,
            None,
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    }

    /// Claim `i` of `market`: customers and suppliers alternate, the three sources and their
    /// optional cells vary, so every cell an edge can leave blank is blank on some edge.
    fn claim(market: MarketId, i: usize, seller: &str, buyer: &str) -> supply::SupplyEdge {
        let customer = i.is_multiple_of(2);
        let (source_id, provenance) = match (market, i % 3) {
            (MarketId::Kr, _) => ("dart_business_table", supply::FILING_DISCLOSURE),
            (_, 0) => (supply::SUPPLY_SOURCE, supply::PROVENANCE),
            _ => ("sec_xbrl_concentration", supply::FILING_DISCLOSURE),
        };
        supply::SupplyEdge {
            market,
            source_id,
            provenance,
            kind: if customer {
                supply::CUSTOMER
            } else {
                supply::SUPPLY_CHAIN
            },
            seller: seller.to_string(),
            buyer: buyer.to_string(),
            disclosed_by: if customer { "a" } else { "b" },
            discloser_name: i.is_multiple_of(4).then(|| format!("FILER {i}")),
            period: "2026-02-25".to_string(),
            filing_id: (!i.is_multiple_of(5)).then(|| format!("0000000000-26-{i:06}")),
            available_at_ns: (!i.is_multiple_of(7)).then_some(1_788_220_800_000_000_000),
            available_date: i.is_multiple_of(7).then(|| "2026-09-01".to_string()),
            weight: (i % 3 == 1).then(|| "12.5".to_string()),
            quality: if i.is_multiple_of(3) {
                "DEGRADED"
            } else {
                "OK"
            }
            .to_string(),
            source_relation_kind: Some(if customer { "customer" } else { "supplier" }.to_string()),
        }
    }

    /// `count` claims of `market` over `codes`: every 25th has the instrument at `codes[1]` as
    /// its seller (a hub, as NVDA), the rest spread over the roster.
    fn lines(market: MarketId, codes: &[String], count: usize) -> Vec<supply::SupplyEdge> {
        let n = codes.len();
        (0..count)
            .map(|i| {
                let (s, b) = if i.is_multiple_of(25) {
                    (1, (i * 31 + 2) % n)
                } else {
                    ((i * 7 + 3) % n, (i * 13 + 5) % n)
                };
                claim(market, i, &codes[s], &codes[b])
            })
            .collect()
    }

    /// An index shaped as the desk's on 2026-11-01: both rosters at their size, the two markets'
    /// claims interleaved in the set, a hub, a claim whose ends are one instrument, one whose
    /// seller is on no roster, and the master's `BRK.B` against the roster's `BRK/B`.
    fn desk_scale() -> AtlasIndex {
        let kr: Vec<String> = (0..2_721)
            .map(|i| format!("{:06}", 100_000 + i * 7))
            .collect();
        let mut us: Vec<String> = vec!["BRK/B".to_string()];
        us.extend((0..5_617).map(|i| format!("T{i:05}")));
        let mut kr_lines = lines(MarketId::Kr, &kr, 724).into_iter();
        let mut edges = Vec::new();
        for u in lines(MarketId::Us, &us, 3_425) {
            edges.extend(kr_lines.next());
            edges.push(u);
        }
        edges.push(claim(MarketId::Us, 1, "T00010", "T00010"));
        edges.push(claim(MarketId::Us, 2, "NOT-LISTED", "T00011"));
        edges.push(claim(MarketId::Us, 3, "BRK.B", "T00012"));
        let mut index = AtlasIndex::empty();
        index.kr = Arc::new(roster("KR", &kr));
        index.us = Arc::new(roster("US", &us));
        index.supply = Arc::new(supply::SupplySet {
            claims: edges.len(),
            edges,
            ..supply::SupplySet::default()
        });
        index.relation_parts = Arc::new(RelationParts::build(&index));
        index
    }

    /// What a request kept until P0-2: of the market's every instrument edge, the supply kinds
    /// with `code` at an end.
    fn scanned(all: &[Value], market: &str, code: &str) -> Vec<Value> {
        let mine = |end: &Value| end["market"] == market && end["code"] == code;
        all.iter()
            .filter(|e| e["kind"] == "SUPPLY_CHAIN" || e["kind"] == "CUSTOMER")
            .filter(|e| mine(&e["a"]) || mine(&e["b"]))
            .cloned()
            .collect()
    }

    #[test]
    fn an_instrument_reads_the_supply_lines_the_full_scan_kept() {
        let index = desk_scale();
        for market in ["KR", "US"] {
            let graph = graph_of(&index, market);
            let all = graph::instrument_edges(&index, market);
            // The full scan's lines under each code at an end (once for a claim of one code).
            let mut by_code: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
            for e in all
                .iter()
                .filter(|e| e["kind"] == "SUPPLY_CHAIN" || e["kind"] == "CUSTOMER")
            {
                let a = e["a"]["code"].as_str().unwrap_or_default();
                let b = e["b"]["code"].as_str().unwrap_or_default();
                by_code.entry(a).or_default().push(e);
                if b != a {
                    by_code.entry(b).or_default().push(e);
                }
            }
            let mut touched = 0;
            for node in &graph.nodes {
                let got = index.supply_touching(market, &node.code);
                let want: Vec<Value> = by_code
                    .get(node.code.as_str())
                    .map(|list| list.iter().copied().cloned().collect())
                    .unwrap_or_default();
                assert_eq!(got, want, "{market} {}", node.code);
                touched += usize::from(!got.is_empty());
            }
            assert!(
                touched > graph.nodes.len() / 4,
                "{market}: {touched} touched"
            );
            // The served answer against the scan itself, on a sample with the hub and (US) the
            // one-instrument claim, the unlisted seller's buyer and the dotted ticker.
            let mut sample: Vec<&str> = graph
                .nodes
                .iter()
                .step_by(97)
                .map(|n| n.code.as_str())
                .collect();
            sample.push(graph.nodes[1].code.as_str());
            if market == "US" {
                sample.extend(["T00010", "T00011", "T00012", "BRK/B"]);
            }
            for code in sample {
                let (data, _) = relations(&index, Some(market), Some(code), Some("1")).unwrap();
                assert_eq!(
                    data["supply_edges"],
                    Value::Array(scanned(&all, market, code)),
                    "{market} {code}"
                );
            }
        }
        // The hub (the seller of every 25th of 3,425 claims, and an end of a few others), the
        // one-instrument claim once, the dotted ticker.
        assert!(index.supply_touching("US", "T00000").len() >= 137);
        let own = index.supply_touching("US", "T00010");
        assert_eq!(
            own.iter()
                .filter(|e| e["a"]["code"] == "T00010" && e["b"]["code"] == "T00010")
                .count(),
            1
        );
        assert!(
            index
                .supply_touching("US", "BRK/B")
                .iter()
                .any(|e| e["a"]["code"] == "BRK/B" && e["b"]["code"] == "T00012")
        );
        assert!(index.supply_touching("US", "NOT-LISTED").is_empty());
        assert!(index.supply_touching("JP", "T00000").is_empty());
        // `edge_kinds` is the table over this index's own claims.
        assert_eq!(
            index.edge_kinds(),
            &edge_kinds_of(
                &index,
                &[supply_resolved(&index, "KR"), supply_resolved(&index, "US")]
            )
        );
    }

    #[test]
    #[ignore = "timing at the desk's scale: cargo test -p stock-host --lib relations_request_time -- --ignored --nocapture"]
    fn relations_request_time_at_desk_scale() {
        let index = desk_scale();
        for market in ["KR", "US"] {
            let graph = graph_of(&index, market);
            let codes: Vec<&str> = graph
                .nodes
                .iter()
                .step_by(graph.nodes.len() / 200)
                .map(|n| n.code.as_str())
                .collect();
            let per = |took: std::time::Duration| {
                took.as_micros() / u128::try_from(codes.len()).unwrap_or(1)
            };
            let started = Instant::now();
            for code in &codes {
                relations(&index, Some(market), Some(code), Some("1")).unwrap();
            }
            let now = per(started.elapsed());
            // The same requests with what each built until P0-2 on top: the market's roster
            // resolved and its every instrument edge built, then `edge_kinds` over four more
            // roster scans (two kinds × two markets).
            let started = Instant::now();
            for code in &codes {
                relations(&index, Some(market), Some(code), Some("1")).unwrap();
                let _ = supply_resolved(&index, market);
                let all = graph::instrument_edges(&index, market);
                let _ = scanned(&all, market, code);
                for _ in 0..2 {
                    let _ = [supply_resolved(&index, "KR"), supply_resolved(&index, "US")];
                }
                let _ = edge_kinds_of(&index, &index.relation_parts.supply);
            }
            let before = per(started.elapsed());
            eprintln!(
                "relations {market} desk scale ({} instruments, {} supply lines on the roster, {} requests): {now} µs a request now · {before} µs with the per-request scan it replaced",
                graph.nodes.len(),
                index.supply_on_roster(market).len(),
                codes.len(),
            );
        }
    }
}
