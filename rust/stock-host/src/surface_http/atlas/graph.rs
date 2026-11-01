//! 관계망 그래프 — `ui.sector_graph.v1` (`plan/UI.md` §21.2): every classified
//! instrument of one market as a node of the sector → field → instrument
//! drawing, with where it stands in its sector, computed **once per build** of
//! the tree for all instruments together (never per request).
//!
//! Per instrument, over each window of [`WINDOWS`]:
//!
//! * the return and its differences to the field, the sector (this market's
//!   part) and the market — the tree's numbers ([`super::tree`]), unchanged;
//! * its **standing in the sector**: rank by return (largest first, ties by
//!   code), `of` = members of the sector's part with a return, percentile
//!   `(of − rank)/(of − 1)·100`, and a mark — `LEAD` in the top
//!   [`MARK_QUANTILE`], `LAG` in the bottom, with the sector kernel's cut
//!   (`stock_data::relative_strength::standing`) and at least
//!   [`MARK_MIN_RANKED`] ranked members. A value's order, not a score;
//! * its **weight**: cap ÷ the field's and the sector part's known-cap sum
//!   (basis points of the current cap source — the tree's `weight_basis`);
//! * the **other sectors it spans** (a sector-fund membership whose declared
//!   sector is not its field's);
//! * its 52-week position from the stage-1 analysis (`analysis_universe.v1`
//!   `week52_position_pct`, that partition's close), and whether a logo is
//!   stored ([`super::logos`]).
//!
//! Fields rank inside their sector the same way, sectors inside the market.
//!
//! **Layout** (drawing coordinates, not values): an instrument's circle grows
//! with the square root of its cap (the map's per-market scale), members are
//! packed inside their field largest first (front-chain packing,
//! [`super::layout::pack`]), fields inside one cluster per declared sector and
//! market the same way. Coordinates are relative — a member to its field's
//! centre, a field to its cluster's centre — so the desk places clusters
//! (both markets side by side, one sector or all) without packing anything.
//!
//! **Edges** are only what a producer or the declared file states: KR ↔ US
//! field pairs (`field_pairs`), KR ↔ US listings of the same issuer
//! (`issuer_pairs` — depositary receipts), active linked assets, and the
//! lake's customer · supplier claims of both markets ([`super::supply`]: US
//! Sampoq extraction and the 10-K's XBRL, KR the 사업보고서 tables). Themes have
//! no producer yet (`edge_kinds` says so).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use serde_json::{Value, json};
use stock_analysis::read::{Position, Snapshot};
use stock_data::relative_strength::{Standing, standing};

use super::layout::{self, SCALE};
use super::logos::LogoSet;
use super::tree::{MarketTree, NW, Tree, WINDOWS, round3};
use super::{AtlasIndex, MarketGraph};
use crate::surface_http::blank;

/// `ui.sector_graph.v1`.
pub const SECTOR_GRAPH: &str = "ui.sector_graph.v1";
/// Top / bottom share marked `LEAD` / `LAG` inside a sector.
pub const MARK_QUANTILE: f64 = 0.10;
/// Ranked members a sector part needs before any member is marked.
pub const MARK_MIN_RANKED: usize = 10;
/// Gap between two member circles inside a field (world units).
const MEMBER_PAD: f64 = 0.05;
/// Gap between a field's outermost member and its rim.
const FIELD_INNER_PAD: f64 = 0.3;
/// Gap between two field circles inside a cluster.
const FIELD_PAD: f64 = 0.45;
/// Leaders per field (the tree's rule).
const LEADERS: usize = super::tree::LEADERS;

/// The row columns of `ui.sector_graph.v1`, in order. Each window-bound
/// column comes once per window of [`WINDOWS`], named `<column>_<window>`;
/// `marks` and `why` are arrays in [`WINDOWS`] order (published as
/// `row_windows`). The card's fuller numbers (three decimals, differences to
/// the market, ranks) are the relations model's (`standing`, `rs`).
pub const COLUMNS: [&str; 27] = [
    "code",
    "name",
    "field",
    "mcap",
    "x",
    "y",
    "r",
    "w_field_bp",
    "w_sector_bp",
    "share_of_parent_bp",
    "ret_5",
    "ret_20",
    "ret_60",
    "vs_field_5",
    "vs_field_20",
    "vs_field_60",
    "vs_sector_5",
    "vs_sector_20",
    "vs_sector_60",
    "pct_5",
    "pct_20",
    "pct_60",
    "marks",
    "w52",
    "spans",
    "logo",
    "why",
];

/// Index of the `logo` column.
const LOGO_COLUMN: usize = 25;

/// The rule sentences a reader needs to read the numbers (published as `rules`).
fn rules() -> Value {
    json!({
        "size": "원 넓이 ∝ 시총(반지름 ∝ √시총) — 시장마다 따로 척도(국장 억원 · 미장 백만 달러는 비교하지 않음), 시총 없음 = 작은 고정 원",
        "color": "상대강도 차(%p) — 종목 vs 섹터(기본) · vs 분야, 고른 창(5·20·60세션), 서버 값 그대로(행은 소수 첫째 자리)",
        "standing": "섹터(이 시장 부분) 안에서 그 창 수익률 큰 순 자리 — 같으면 코드 순, of = 수익률이 있는 구성 종목 수, 백분위 = (of − 자리) ÷ (of − 1) × 100(정수). 값의 순서이지 점수가 아님",
        "mark": format!("marks = row_windows 순서(5·20·60세션) — 1 = 선도(섹터 안 상위 {:.0}%), −1 = 후행(하위 {:.0}%), 0 = 어느 쪽도 아님, 모두 0이면 null. 자르기는 섹터 커널과 같은 max(1, round(of × {MARK_QUANTILE})), 수익률이 있는 구성 종목 {MARK_MIN_RANKED}개 이상일 때만", MARK_QUANTILE * 100.0, MARK_QUANTILE * 100.0),
        "weight": "share_of_parent_bp = 부모 안 비중(만분율, 정수) — 종목은 분야 안 · 분야는 섹터(이 시장 부분) 안 · 섹터는 시장 안. 분모 = 시총을 아는 구성원 합, 합 10,000 을 맞추는 최대 잔여 반올림(같은 잔여면 앞 순서). 시총 없음 = null(0 아님) + share_blank_reason, 분모에서 뺌 · share_coverage = {known: 시총을 아는 구성원, count: 구성원}. 분야·섹터의 시총 = 시총을 아는 구성 종목 합(시총 없는 종목은 빠짐 — 그 분야 share_coverage 로 보인다). 현재 시총 원천 기준(과거 시점 아님). w_field_bp = 종목 share_of_parent_bp 의 별칭 · w_sector_bp = 섹터(이 시장 부분) 안 같은 규칙(데스크가 옮겨 갈 때까지 남김)",
        "leaders": super::tree::LEADERS_RULE,
        "position52": "52주 위치 = 1단 분석(analysis_universe.v1) week52_position_pct — 0 = 252세션 최저, 100 = 최고, 그 분석의 종가 기준",
        "why": "why = row_windows 순서(5·20·60세션) 값이 없는 사유의 reasons 번호(없으면 null), 모두 있으면 null",
        "windows": "창이 걸린 열은 <열>_<창> 이름으로 창마다 한 칸 — 읽는 쪽은 위치가 아니라 이름·row_windows 의 창 값으로 찾는다",
        "layout": "그림 좌표(값 아님) — 종목은 분야 원 안에 시총 큰 순 원 채우기, 분야는 섹터·시장 묶음 안에 같은 방식. 좌표 ×100 정수, 종목은 분야 중심 기준 · 분야는 묶음 중심 기준",
        "edges": "선 = 선언·생산자가 준 관계만(국장↔미장 대응 분야 · 동일 발행사 · 연계 자산 · 공급·고객 = 국장 사업보고서 표 · 미장 10-K XBRL·제3자 추출, 표시 전용). 선의 굵기·거리는 세기가 아님",
        "themes": "테마 = 선언 테마 ETF 들의 실제 보유(themes[].members = [종목, 비중 bp, 담은 ETF 수]) — 비중은 담은 ETF 들에서의 평균, 테마는 선이 아니라 소속으로 싣는다",
        "desk": super::tree::RS_DESK,
        "runner": super::tree::RS_RUNNER,
    })
}

/// `mcap_unit` of the graph model: KR 억원 as the source · US millions of dollars (rounded).
pub fn graph_mcap(market: &str, cap: Option<i64>) -> Value {
    match (market, cap) {
        (_, None) => Value::Null,
        ("US", Some(c)) => json!(((c as f64) / 1e6).round() as i64),
        (_, Some(c)) => json!(c),
    }
}

/// One market's standing, weights, spans and layout.
#[derive(Clone, Debug, Default)]
pub struct MarketFacts {
    /// Node → per-window standing in its sector part.
    pub standing: Vec<[Option<Standing>; NW]>,
    /// Node → why it has no standing (per window).
    pub standing_blank: Vec<[Option<String>; NW]>,
    /// Node → (weight in field, weight in sector part), basis points
    /// ([`share_bp`]; the first is the instrument's `share_of_parent_bp`).
    pub weights: Vec<(Option<i64>, Option<i64>)>,
    /// Tree field → its share of its declared sector's part of this market.
    pub field_share: BTreeMap<usize, Option<i64>>,
    /// Declared sector → its share of this market (sectors with a known cap sum).
    pub sector_share: Vec<Option<i64>>,
    /// Declared sector → (fields with a known cap sum, fields).
    pub sector_coverage: Vec<(usize, usize)>,
    /// (Sectors with a known cap sum, sectors) of this market.
    pub market_coverage: (usize, usize),
    /// Node → other declared sectors it spans.
    pub spans: Vec<Vec<usize>>,
    /// Node → (x, y, r) relative to its field centre, × [`SCALE`].
    pub node_xyr: Vec<Option<(i64, i64, i64)>>,
    /// Tree field → (x, y, r) relative to its cluster centre, and its cluster.
    pub field_xyr: BTreeMap<usize, (i64, i64, i64, usize)>,
    /// Clusters: (declared sector or none, enclosing radius, fields in placement order).
    pub clusters: Vec<(Option<usize>, i64, Vec<usize>)>,
    /// Tree field → per-window (rank, of) among its sector's fields of this market.
    pub field_rank: BTreeMap<usize, [Option<(usize, usize)>; NW]>,
    /// Declared sector → per-window standing among this market's sectors.
    pub sector_rank: Vec<[Option<Standing>; NW]>,
    /// Declared sector → members ranked per window.
    pub sector_ranked: Vec<[usize; NW]>,
    /// 52-week positions by code (stage 1), and the partition read.
    pub positions: HashMap<String, Position>,
    /// `analysis{…}` of the model.
    pub analysis: Value,
}

/// Both markets' facts, built with the tree.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// `KR` then `US`.
    pub markets: Vec<(&'static str, MarketFacts)>,
}

impl Facts {
    /// One market's facts.
    pub fn market(&self, market: &str) -> Option<&MarketFacts> {
        self.markets
            .iter()
            .find(|(m, _)| *m == market)
            .map(|(_, f)| f)
    }
}

/// Shares of a parent in basis points (§21.3 I): each known part (`Some(c)`,
/// `c > 0`) over the sum of the known parts, floored, the remaining points
/// handed out by largest remainder (ties to the earlier part) so the known
/// shares sum to exactly 10,000. An unknown part is `None` and out of the
/// denominator; with no known part every share is `None`.
pub fn share_bp(parts: &[Option<i64>]) -> Vec<Option<i64>> {
    let known = |c: &Option<i64>| c.filter(|c| *c > 0);
    let whole: i128 = parts.iter().filter_map(known).map(i128::from).sum();
    if whole == 0 {
        return vec![None; parts.len()];
    }
    let mut out: Vec<Option<i64>> = vec![None; parts.len()];
    let mut rest: Vec<(i128, usize)> = Vec::new();
    let mut given: i128 = 0;
    for (i, part) in parts.iter().enumerate() {
        if let Some(c) = known(part) {
            let scaled = i128::from(c) * 10_000;
            let floor = scaled / whole;
            out[i] = Some(floor as i64);
            given += floor;
            rest.push((scaled % whole, i));
        }
    }
    rest.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for &(_, i) in rest.iter().take((10_000 - given) as usize) {
        out[i] = out[i].map(|v| v + 1);
    }
    out
}

/// Why a part has no share (its own cap is unknown — the only way, see [`share_bp`]).
fn share_blank(part: Option<i64>, what: &str) -> Option<String> {
    (!part.is_some_and(|c| c > 0)).then(|| format!("{what} 시총을 몰라 비중 없음(분모에서 뺌)"))
}

/// Why a cell the market's part of the tree would give is blank: the tree has none for it.
fn no_tree() -> Value {
    blank::unjudgeable(
        "이 시장의 상대강도 표가 없음 — 아틀라스 분류 계층이 아직 만들어지지 않음",
        "아틀라스 분류 계층(atlas tree)",
        "없음",
    )
}

/// Why a cell of an instrument edge is blank, by the edge's producer: a declared same-issuer
/// pair without its https evidence; a linked asset (not a declaration — no review state); a
/// third-party supply claim (no primary evidence URL, no review — its filing id and
/// availability as the source gave them).
fn edge_blank(kind: &str, key: &str) -> Value {
    match (kind, key) {
        ("SAME_ISSUER", "evidence_url") => blank::unjudgeable(
            "선언 매핑의 동일 발행사 선언에 https 근거 주소(evidence_url)가 없음",
            "config/atlas_taxonomy.v1.json issuer_pairs",
            "값 없음",
        ),
        ("LINKED", "review_state") => blank::not_applicable(
            "연계 자산은 선언 매핑의 검토 대상이 아님 — 1차 근거 주소로 활성화된 관계",
        ),
        ("LINKED", "evidence_url") => blank::unjudgeable(
            "연계 자산 행에 https 1차 근거 주소(evidence_url)가 없음",
            "linked_ideas.json evidence_url",
            "https 주소 없음",
        ),
        (_, "evidence_url") => blank::not_applicable(
            "공시·추출 공급망 행 — 1차 근거 주소 칸 없음(출처는 source_id·period·filing_id)",
        ),
        (_, "review_state") => {
            blank::not_applicable("공시·추출 관계 — 선언 매핑 검토 대상이 아님(표시 전용)")
        }
        (_, "filing_id") => blank::unjudgeable(
            "공급망 원천 행이 공시 접수번호(filing_id)를 주지 않음",
            "lake relations attrs_json filing_accession",
            "값 없음",
        ),
        (_, "available_at") => blank::unjudgeable(
            "원천이 공개 시각(available_at)을 주지 않음 — DART 원천은 접수일만(available_date)",
            "lake relations available_at_ns",
            "값 없음",
        ),
        (_, "available_date") => {
            blank::not_applicable("공개 시각(available_at)이 있는 원천 — 날짜만 따로 없음")
        }
        (_, "weight_pct") => blank::unjudgeable(
            "공시가 이 관계의 매출·매입 비중을 밝히지 않음(계산하지 않음)",
            "lake relations weight_raw",
            "값 없음",
        ),
        _ => blank::unjudgeable(
            format!("{kind} 간선 의 {key} 값이 비어 있음"),
            "관계망 간선(instrument edges)",
            "값 없음",
        ),
    }
}

fn scaled(value: f64) -> i64 {
    (value * SCALE).round() as i64
}

/// Builds one market's facts from the tree.
#[allow(clippy::too_many_lines)]
fn market_facts(
    tree: &Tree,
    graph: &MarketGraph,
    analysis: Option<&Snapshot>,
    analysis_blank: Option<String>,
) -> MarketFacts {
    let market = graph.market;
    let n = graph.nodes.len();
    let mut out = MarketFacts {
        standing: vec![[None; NW]; n],
        standing_blank: vec![Default::default(); n],
        weights: vec![(None, None); n],
        spans: vec![Vec::new(); n],
        node_xyr: vec![None; n],
        ..MarketFacts::default()
    };
    let Some(mt) = tree.market(market) else {
        return out;
    };
    let tax = tree.taxonomy.as_deref();
    let sector_count = tax.map_or(0, |t| t.sectors.len());
    let fields: Vec<usize> = (0..tree.fields.len())
        .filter(|&f| tree.fields[f].market == market)
        .collect();

    // ── sector parts: members and cap sums ──
    let mut sector_members: Vec<Vec<usize>> = vec![Vec::new(); sector_count];
    let mut sector_caps: Vec<Option<i64>> = vec![None; sector_count];
    for &f in &fields {
        let field = &tree.fields[f];
        if let Some(s) = field.sector {
            sector_members[s].extend(field.members.iter().copied());
            if let Some(sum) = field.mcap_sum {
                sector_caps[s] = Some(sector_caps[s].unwrap_or(0).saturating_add(sum));
            }
        }
    }

    // ── standing inside the sector part ──
    out.sector_ranked = vec![[0; NW]; sector_count];
    for (s, members) in sector_members.iter().enumerate() {
        let keys: Vec<&str> = members
            .iter()
            .map(|&m| graph.nodes[m].code.as_str())
            .collect();
        for w in 0..WINDOWS.len() {
            let values: Vec<Option<f64>> = members.iter().map(|&m| mt.node_rs[m][w].ret).collect();
            let ranked = standing(&values, &keys, MARK_QUANTILE, MARK_MIN_RANKED);
            out.sector_ranked[s][w] = values.iter().flatten().filter(|v| v.is_finite()).count();
            for (k, &m) in members.iter().enumerate() {
                out.standing[m][w] = ranked[k];
                if ranked[k].is_none() {
                    out.standing_blank[m][w] = mt.node_rs[m][w].blank.clone();
                }
            }
        }
    }
    for &f in &fields {
        if tree.fields[f].sector.is_none() {
            for &m in &tree.fields[f].members {
                for w in 0..WINDOWS.len() {
                    out.standing_blank[m][w] =
                        Some("선언 섹터가 없는 분야 — 섹터 안 자리를 매기지 않음".to_string());
                }
            }
        }
    }

    // ── fields inside their sector, sectors inside the market ──
    for s in 0..sector_count {
        let of_sector: Vec<usize> = fields
            .iter()
            .copied()
            .filter(|&f| tree.fields[f].sector == Some(s))
            .collect();
        let keys: Vec<&str> = of_sector
            .iter()
            .map(|&f| tree.fields[f].id.as_str())
            .collect();
        for w in 0..WINDOWS.len() {
            let values: Vec<Option<f64>> = of_sector
                .iter()
                .map(|&f| tree.fields[f].rs[w].ret)
                .collect();
            let ranked = standing(&values, &keys, MARK_QUANTILE, usize::MAX);
            for (k, &f) in of_sector.iter().enumerate() {
                out.field_rank.entry(f).or_insert([None; NW])[w] =
                    ranked[k].map(|r| (r.rank, r.of));
            }
        }
    }
    out.sector_rank = vec![[None; NW]; sector_count];
    if let Some(t) = tax {
        let keys: Vec<&str> = t.sectors.iter().map(|s| s.id.as_str()).collect();
        for w in 0..WINDOWS.len() {
            let values: Vec<Option<f64>> = (0..sector_count)
                .map(|s| mt.sector_rs.get(s).and_then(|r| r[w].ret))
                .collect();
            let ranked = standing(&values, &keys, MARK_QUANTILE, usize::MAX);
            for (slot, rank) in out.sector_rank.iter_mut().zip(ranked) {
                slot[w] = rank;
            }
        }
    }

    // ── shares of the parent (§21.3 I) and spans ──
    for &f in &fields {
        let field = &tree.fields[f];
        let caps: Vec<Option<i64>> = field.members.iter().map(|&m| graph.nodes[m].cap).collect();
        for (&m, share) in field.members.iter().zip(share_bp(&caps)) {
            out.weights[m].0 = share;
        }
    }
    for (s, members) in sector_members.iter().enumerate() {
        let caps: Vec<Option<i64>> = members.iter().map(|&m| graph.nodes[m].cap).collect();
        for (&m, share) in members.iter().zip(share_bp(&caps)) {
            out.weights[m].1 = share;
        }
        let of_sector: Vec<usize> = fields
            .iter()
            .copied()
            .filter(|&f| tree.fields[f].sector == Some(s))
            .collect();
        let sums: Vec<Option<i64>> = of_sector.iter().map(|&f| tree.fields[f].mcap_sum).collect();
        for (&f, share) in of_sector.iter().zip(share_bp(&sums)) {
            out.field_share.insert(f, share);
        }
    }
    out.sector_share = share_bp(&sector_caps);
    out.sector_coverage = (0..sector_count)
        .map(|s| {
            let of_sector = fields.iter().filter(|&&f| tree.fields[f].sector == Some(s));
            (
                of_sector
                    .clone()
                    .filter(|&&f| tree.fields[f].mcap_sum.is_some_and(|c| c > 0))
                    .count(),
                of_sector.count(),
            )
        })
        .collect();
    out.market_coverage = (
        sector_caps
            .iter()
            .filter(|c| c.is_some_and(|c| c > 0))
            .count(),
        sector_count,
    );
    for &f in &fields {
        let field = &tree.fields[f];
        for &m in &field.members {
            let node = &graph.nodes[m];
            if let (Some(t), Some(fi)) = (tax, node.fund) {
                let fund = &graph.funds[fi];
                if let Some(&s) = t.fund_sectors.get(&fund.code.to_uppercase())
                    && Some(s) != field.sector
                {
                    out.spans[m].push(s);
                }
            }
        }
    }

    // ── layout: members in fields, fields in clusters ──
    let radii = layout::radii(&graph.nodes.iter().map(|n| n.cap).collect::<Vec<_>>());
    let mut field_r: BTreeMap<usize, f64> = BTreeMap::new();
    for &f in &fields {
        let members = &tree.fields[f].members;
        let padded: Vec<f64> = members.iter().map(|&m| radii[m] + MEMBER_PAD).collect();
        let (circles, enclose) = layout::pack(&padded);
        for (k, &m) in members.iter().enumerate() {
            let c = circles[k];
            out.node_xyr[m] = Some((scaled(c.x), scaled(c.y), scaled(radii[m]).max(1)));
        }
        field_r.insert(f, enclose + FIELD_INNER_PAD);
    }
    let mut cluster_keys: Vec<Option<usize>> = (0..sector_count).map(Some).collect();
    cluster_keys.push(None);
    for key in cluster_keys {
        let mut members: Vec<usize> = fields
            .iter()
            .copied()
            .filter(|&f| tree.fields[f].sector == key)
            .collect();
        if members.is_empty() {
            continue;
        }
        members.sort_by(|&a, &b| {
            field_r[&b]
                .total_cmp(&field_r[&a])
                .then(tree.fields[a].id.cmp(&tree.fields[b].id))
        });
        let padded: Vec<f64> = members.iter().map(|f| field_r[f] + FIELD_PAD).collect();
        let (circles, enclose) = layout::pack(&padded);
        let cluster = out.clusters.len();
        for (k, &f) in members.iter().enumerate() {
            let c = circles[k];
            out.field_xyr.insert(
                f,
                (
                    scaled(c.x),
                    scaled(c.y),
                    scaled(field_r[&f]).max(1),
                    cluster,
                ),
            );
        }
        out.clusters.push((key, scaled(enclose).max(1), members));
    }

    // ── stage-1 52-week positions ──
    out.positions = analysis.map(Snapshot::positions).unwrap_or_default();
    out.analysis = json!({
        "source": "analysis_universe.v1",
        "date": analysis.map(|s| s.date.clone()),
        "status": if analysis.is_some() { "OK" } else { "MISSING" },
        "instruments": out.positions.len(),
        "blank_reason": if analysis.is_some() { None } else { analysis_blank.or_else(|| Some("1단 전 종목 분석(analysis_universe)이 이 시장에 아직 없음".to_string())) },
    });
    out
}

/// What the graph facts are built from.
pub struct FactInputs<'a> {
    /// The tree.
    pub tree: &'a Tree,
    /// KR graph.
    pub kr: &'a MarketGraph,
    /// US graph.
    pub us: &'a MarketGraph,
    /// Stage-1 snapshots per market (or why absent).
    pub analysis: [(Option<Arc<Snapshot>>, Option<String>); 2],
}

/// Builds both markets' facts.
pub fn build(inputs: &FactInputs<'_>) -> Facts {
    let [(kr_a, kr_b), (us_a, us_b)] = &inputs.analysis;
    Facts {
        markets: vec![
            (
                "KR",
                market_facts(inputs.tree, inputs.kr, kr_a.as_deref(), kr_b.clone()),
            ),
            (
                "US",
                market_facts(inputs.tree, inputs.us, us_a.as_deref(), us_b.clone()),
            ),
        ],
    }
}

// ───────────────────────────── JSON ─────────────────────────────

fn p2(value: Option<f64>) -> Value {
    value
        .filter(|v| v.is_finite())
        .map_or(Value::Null, |v| json!((v * 100.0).round() / 100.0))
}

/// A row's value: one decimal (the card reads three from the relations model).
fn p1(value: Option<f64>) -> Value {
    value
        .filter(|v| v.is_finite())
        .map_or(Value::Null, |v| json!((v * 10.0).round() / 10.0))
}

fn mark(s: Option<Standing>) -> Value {
    match s {
        Some(s) if s.leading => json!("LEAD"),
        Some(s) if s.lagging => json!("LAG"),
        _ => Value::Null,
    }
}

fn mark_code(s: Option<Standing>) -> i8 {
    match s {
        Some(s) if s.leading => 1,
        Some(s) if s.lagging => -1,
        _ => 0,
    }
}

/// `standing[]` of one instrument (the relations model's card block).
pub fn standing_json(facts: &MarketFacts, tree: &Tree, market: &str, node: usize) -> Value {
    let mt = tree.market(market);
    Value::Array(
        WINDOWS
            .iter()
            .enumerate()
            .map(|(w, &window)| {
                let s = facts.standing.get(node).and_then(|s| s[w]);
                let mut row = json!({
                    "window": window,
                    "rank": s.map(|s| s.rank),
                    "of": s.map(|s| s.of),
                    "percentile": s.and_then(|s| s.percentile).map(|p| p.round() as i64),
                    "mark": mark(s),
                    "vs_sector_pct": mt.and_then(|m| m.node_rs.get(node)).and_then(|r| r[w].vs_sector).map(round3),
                    "blank_reason": if s.is_some() { None } else { facts.standing_blank.get(node).and_then(|b| b[w].clone()) },
                });
                blank::reason_nulls(&mut row, |key: &str| standing_blank(tree, mt, node, w, s, key));
                row
            })
            .collect(),
    )
}

/// Why a cell of an instrument's standing in its sector part is blank (module doc, "standing"):
/// no standing — unclassified, its field without a declared sector, or no return of its own
/// that window; with one — fewer than [`MARK_MIN_RANKED`] ranked (no mark), alone (no
/// percentile), in the middle (no mark), or no sector return to differ from.
fn standing_blank(
    tree: &Tree,
    mt: Option<&MarketTree>,
    node: usize,
    w: usize,
    s: Option<Standing>,
    key: &str,
) -> Value {
    let Some(mt) = mt else {
        return no_tree();
    };
    let field = mt.node_field.get(node).copied().flatten();
    let own = mt.node_rs.get(node).map(|r| &r[w]);
    match (s, key) {
        (_, "vs_sector_pct") if own.is_some_and(|r| r.ret.is_some()) => {
            tree.rs_blank(mt, field, w, key)
        }
        (Some(s), "mark") if s.of < MARK_MIN_RANKED => blank::not_applicable(format!(
            "섹터 안 순위가 매겨진 구성 종목 {}개 < {MARK_MIN_RANKED} — 선도·후행 표시 안 함",
            s.of
        )),
        (Some(_), "mark") => blank::not_applicable(format!(
            "섹터 안 상위·하위 {:.0}% 자르기 밖 — 선도·후행 아님",
            MARK_QUANTILE * 100.0
        )),
        (Some(_), "percentile") => {
            blank::not_applicable("섹터 안 순위가 매겨진 구성 종목이 이 종목 하나뿐 — 백분위 없음")
        }
        (None, _) if field.is_none() => blank::not_applicable(
            "생산자가 분류하지 않은 종목 — 분야·섹터가 없어 섹터 안 자리 없음",
        ),
        (None, _) if field.is_some_and(|f| tree.fields[f].sector.is_none()) => {
            blank::not_applicable("분야에 선언 섹터 없음 — 섹터 안 자리를 매기지 않음")
        }
        (None, _) => blank::unjudgeable(
            format!(
                "이 창 수익률 없음 — {}",
                own.and_then(|r| r.blank.as_deref()).unwrap_or("값 없음")
            ),
            "아틀라스 상대강도(atlas tree)",
            "값 없음",
        ),
        _ => blank::unjudgeable(
            format!("섹터 안 자리 의 {key} 값이 비어 있음"),
            "관계망 사실(graph facts)",
            "값 없음",
        ),
    }
}

/// `ui.sector_graph.v1` of `market`.
#[allow(clippy::too_many_lines)]
pub fn model(
    index: &AtlasIndex,
    market: &str,
    logos: &LogoSet,
    logos_blank: Option<&str>,
) -> Value {
    let tree = &index.tree;
    let graph: &MarketGraph = if market == "KR" { &index.kr } else { &index.us };
    let empty = MarketFacts::default();
    let facts = index.facts.market(market).unwrap_or(&empty);
    let mt = tree.market(market);
    let tax = tree.taxonomy.as_deref();
    let sector_id = |s: Option<usize>| -> Value {
        match (s, tax) {
            (Some(s), Some(t)) => json!(t.sectors[s].id),
            _ => Value::Null,
        }
    };

    // Fields of this market in cluster order (the rows follow it).
    let order: Vec<usize> = facts
        .clusters
        .iter()
        .flat_map(|(_, _, fields)| fields.iter().copied())
        .collect();
    let field_index: HashMap<usize, usize> =
        order.iter().enumerate().map(|(i, &f)| (f, i)).collect();

    let mut reasons: Vec<String> = Vec::new();
    let mut reason_of: HashMap<String, usize> = HashMap::new();
    let mut why = |text: Option<&String>| -> Value {
        match text {
            None => Value::Null,
            Some(t) => {
                let next = reasons.len();
                let i = *reason_of.entry(t.clone()).or_insert_with(|| {
                    reasons.push(t.clone());
                    next
                });
                json!(i)
            }
        }
    };

    let mut rows: Vec<Value> = Vec::new();
    for (fi, &f) in order.iter().enumerate() {
        for &m in &tree.fields[f].members {
            let node = &graph.nodes[m];
            let rs = mt.and_then(|t| t.node_rs.get(m));
            let r = |w: usize| rs.map(|r| &r[w]);
            let (x, y, rad) = facts.node_xyr[m].unwrap_or((0, 0, 1));
            let s = facts.standing[m];
            let pos = facts
                .positions
                .get(&node.code)
                .and_then(|p| p.week52_pct)
                .map(|v| (v * 10.0).round() / 10.0);
            let spans: Vec<Value> = facts.spans[m].iter().map(|&s| sector_id(Some(s))).collect();
            let blank_of = |w: usize| {
                r(w).and_then(|x| x.blank.as_ref())
                    .or_else(|| facts.standing_blank[m][w].as_ref())
                    .cloned()
            };
            let blanks: [Option<String>; NW] = std::array::from_fn(blank_of);
            let marks: [i8; NW] = std::array::from_fn(|w| mark_code(s[w]));
            let reasons_row = if blanks.iter().all(Option::is_none) {
                Value::Null
            } else {
                Value::Array(blanks.iter().map(|b| why(b.as_ref())).collect())
            };
            let mut row: Vec<Value> = vec![
                json!(node.code),
                json!(node.name),
                json!(fi),
                graph_mcap(market, node.cap),
                json!(x),
                json!(y),
                json!(rad),
                json!(facts.weights[m].0),
                json!(facts.weights[m].1),
                json!(facts.weights[m].0),
            ];
            row.extend((0..NW).map(|w| p1(r(w).and_then(|x| x.ret))));
            row.extend((0..NW).map(|w| p1(r(w).and_then(|x| x.vs_field))));
            row.extend((0..NW).map(|w| p1(r(w).and_then(|x| x.vs_sector))));
            row.extend(
                (0..NW).map(|w| json!(s[w].and_then(|s| s.percentile).map(|p| p.round() as i64))),
            );
            row.extend([
                if marks.iter().all(|&m| m == 0) {
                    Value::Null
                } else {
                    json!(marks)
                },
                json!(pos),
                if spans.is_empty() {
                    Value::Null
                } else {
                    Value::Array(spans)
                },
                json!(u8::from(
                    logos.contains(&(market.to_string(), node.code.clone()))
                )),
                reasons_row,
            ]);
            debug_assert_eq!(row.len(), COLUMNS.len());
            rows.push(Value::Array(row));
        }
    }

    let fields: Vec<Value> = order
        .iter()
        .map(|&f| {
            let field = &tree.fields[f];
            let (x, y, r, cluster) = facts.field_xyr.get(&f).copied().unwrap_or((0, 0, 1, 0));
            let ranks = facts.field_rank.get(&f).copied().unwrap_or([None; NW]);
            let leaders = field
                .members
                .iter()
                .filter(|&&m| graph.nodes[m].cap.is_some())
                .take(LEADERS)
                .count();
            let rs: Vec<Value> = WINDOWS
                .iter()
                .enumerate()
                .map(|(w, &window)| {
                    let mut row = json!({
                        "window": window,
                        "return_pct": p2(field.rs[w].ret),
                        "vs_sector_pct": p2(field.rs[w].vs_sector),
                        "vs_market_pct": p2(field.rs[w].vs_market),
                        "rank": ranks[w].map(|r| r.0),
                        "of": ranks[w].map(|r| r.1),
                        "members_used": field.rs[w].used,
                        "blank_reason": field.rs[w].blank,
                    });
                    // Without its own return the window says why (`blank_reason`).
                    if let (Some(mt), Some(_)) = (mt, field.rs[w].ret) {
                        blank::reason_nulls(&mut row, |key: &str| match key {
                            "rank" | "of" if field.sector.is_none() => blank::not_applicable(
                                "분야에 선언 섹터 없음 — 섹터 안 분야 자리 없음",
                            ),
                            _ => tree.rs_blank(mt, Some(f), w, key),
                        });
                    }
                    row
                })
                .collect();
            let share_why = if field.sector.is_none() {
                Some("선언 섹터가 없는 분야 — 부모 섹터가 없어 비중 없음".to_string())
            } else {
                share_blank(field.mcap_sum, "구성 종목")
            };
            let mut row = json!({
                "id": field.id,
                "name": field.name,
                "sector": sector_id(field.sector),
                "sector_blank_reason": field.sector_blank,
                "cluster": cluster,
                "x": x, "y": y, "r": r,
                "count": field.members.len(),
                "mcap_sum": graph_mcap(market, field.mcap_sum),
                "share_of_parent_bp": facts.field_share.get(&f).copied().flatten(),
                "share_blank_reason": share_why,
                "share_coverage": {"known": field.mcap_known, "count": field.members.len()},
                "leaders": leaders,
                "rs": rs,
            });
            blank::reason_nulls(&mut row, |key: &str| match key {
                "share_of_parent_bp" if field.sector.is_none() => {
                    blank::not_applicable("선언 섹터가 없는 분야 — 부모 섹터가 없어 비중 없음")
                }
                "share_of_parent_bp" => blank::unjudgeable(
                    share_why
                        .clone()
                        .unwrap_or_else(|| "구성 종목 시총 합 없음".to_string()),
                    "구성 종목 시총",
                    "값 없음",
                ),
                "mcap_sum" => super::cap_sum_reason(field.members.len()),
                "sector" => tree.field_sector_blank(f),
                _ => blank::unjudgeable(
                    format!("관계망 분야 의 {key} 값이 비어 있음"),
                    "관계망 분야(sector graph)",
                    "값 없음",
                ),
            });
            row
        })
        .collect();

    let clusters: Vec<Value> = facts
        .clusters
        .iter()
        .map(|(sector, r, list)| {
            let mut row = json!({
                "sector": sector_id(*sector),
                "name": match (sector, tax) { (Some(s), Some(t)) => json!(t.sectors[*s].name), _ => json!("섹터 없음") },
                "r": r,
                "fields": list.iter().map(|f| field_index[f]).collect::<Vec<_>>(),
            });
            blank::reason_nulls(&mut row, |key: &str| match key {
                "sector" => blank::not_applicable(
                    "선언 섹터가 없는 분야를 모은 묶음 — 섹터 id 없음",
                ),
                _ => blank::unjudgeable(
                    format!("관계망 묶음 의 {key} 값이 비어 있음"),
                    "관계망 묶음(sector graph)",
                    "값 없음",
                ),
            });
            row
        })
        .collect();

    let sectors: Vec<Value> = tax
        .map(|t| {
            t.sectors
                .iter()
                .enumerate()
                .map(|(s, decl)| {
                    let rs = mt.and_then(|m| m.sector_rs.get(s));
                    let (nfields, count, sum) = mt
                        .and_then(|m| m.sector_counts.get(s).copied())
                        .unwrap_or((0, 0, None));
                    let rs_rows: Vec<Value> = WINDOWS.iter().enumerate().map(|(w, &window)| {
                        let g = rs.map(|r| &r[w]);
                        let st = facts.sector_rank.get(s).and_then(|r| r[w]);
                        let mut row = json!({
                            "window": window,
                            "return_pct": p2(g.and_then(|g| g.ret)),
                            "vs_market_pct": p2(g.and_then(|g| g.vs_market)),
                            "rank": st.map(|x| x.rank),
                            "of": st.map(|x| x.of),
                            "ranked_members": facts.sector_ranked.get(s).map_or(0, |r| r[w]),
                            "members_used": g.map_or(0, |g| g.used),
                            "blank_reason": g.and_then(|g| g.blank.clone()),
                        });
                        // Without its own return the window says why (`blank_reason`).
                        match (mt, g) {
                            (Some(mt), Some(g)) if g.ret.is_some() => {
                                blank::reason_nulls(&mut row, |key: &str| match key {
                                    "vs_market_pct" => tree.rs_blank(mt, None, w, key),
                                    _ => blank::unjudgeable(
                                        format!("섹터 상대강도 창 의 {key} 값이 비어 있음"),
                                        "관계망 섹터 순위(sector graph)",
                                        "값 없음",
                                    ),
                                });
                            }
                            (None, _) => blank::reason_nulls(&mut row, |_key: &str| no_tree()),
                            _ => {}
                        }
                        row
                    }).collect();
                    let share_why = share_blank(sum, "구성 분야");
                    let mut row = json!({
                        "id": decl.id,
                        "name": decl.name,
                        "cluster": facts.clusters.iter().position(|c| c.0 == Some(s)),
                        "fields": nfields,
                        "count": count,
                        "mcap_sum": graph_mcap(market, sum),
                        "share_of_parent_bp": facts.sector_share.get(s).copied().flatten(),
                        "share_blank_reason": share_why,
                        "share_coverage": facts.sector_coverage.get(s).map(|&(known, count)| json!({"known": known, "count": count})),
                        "rs": rs_rows,
                    });
                    blank::reason_nulls(&mut row, |key: &str| match key {
                        "cluster" | "mcap_sum" | "share_of_parent_bp" if count == 0 => {
                            blank::not_applicable(format!(
                                "이 시장({market})에 이 섹터의 분야·구성 종목 없음 — 묶음·시총 합·비중 없음"
                            ))
                        }
                        "mcap_sum" => blank::unjudgeable(
                            format!("구성 분야 {nfields}개 모두 시총 합이 없음 — 시총 합 없음"),
                            "구성 분야 시총",
                            "값 없음",
                        ),
                        "share_of_parent_bp" => blank::unjudgeable(
                            share_why
                                .clone()
                                .unwrap_or_else(|| "구성 분야 시총 합 없음".to_string()),
                            "구성 분야 시총",
                            "값 없음",
                        ),
                        "share_coverage" => no_tree(),
                        _ => blank::unjudgeable(
                            format!("관계망 섹터 의 {key} 값이 비어 있음"),
                            "관계망 섹터(sector graph)",
                            "값 없음",
                        ),
                    });
                    row
                })
                .collect()
        })
        .unwrap_or_default();

    // Field pairs touching this market (both documents carry them).
    let field_edges: Vec<Value> = tree
        .edges
        .iter()
        .map(|e| {
            let mut edge = json!({
                "kind": "CROSS_MARKET_FIELD",
                "kr": tree.fields[e.kr].id,
                "us": tree.fields[e.us].id,
                "basis": e.basis,
                "review_state": tree.review_state(),
            });
            blank::reason_nulls(&mut edge, |key: &str| match key {
                "review_state" => tree.review_state_blank(),
                _ => edge_blank("CROSS_MARKET_FIELD", key),
            });
            edge
        })
        .collect();
    // The map document carries only the lines the whole-market picture draws (same issuer,
    // linked asset — a few dozen). Supply · customer lines are per instrument: the relationship
    // graph of the instrument in focus (`relations` → `supply_edges`). On 2026-11-01 the
    // market's every supply line (KR 724 · US 3,425, ~1 KB each) pushed this document over the
    // 1 MB envelope and the cut broke the map. Only those two kinds are built here (no supply
    // line is made to be dropped).
    let edges = map_edges(index, market);

    let windows: Vec<Value> = mt
        .map(|m| {
            m.windows
                .iter()
                .map(|w| {
                    json!({
                        "window": w.window,
                        "base_date": w.base_date.map(super::lake::date_text),
                        "market_return_pct": p2(w.market_ret),
                        "blank_reason": w.blank,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let ready = !order.is_empty();
    let mut data = json!({
        "market": market,
        "status": if ready { "READY" } else { "NOT_READY" },
        "blank_reason": if ready { None } else { graph.blank_reason.clone().or_else(|| Some("분야를 만들 분류가 없음".to_string())) },
        "as_of": mt.and_then(|m| m.as_of).map(super::lake::date_text),
        "benchmark": mt.map_or(Value::Null, |m| json!({"instrument_id": m.benchmark["instrument_id"], "name": m.benchmark["name"], "blank_reason": m.benchmark["blank_reason"]})),
        "weight_basis": mt.map_or(Value::Null, |m| m.weight_basis.clone()),
        "windows": windows,
        "mcap_unit": if market == "US" { "USD_1M" } else { graph.mcap_unit },
        "scale": SCALE as i64,
        "rules": rules(),
        "rs_desk": super::tree::RS_DESK,
        "rs_runner": super::tree::rs_runner_json(index.bot(market), market),
        "analysis": facts.analysis,
        "logos": {
            "status": if logos_blank.is_some() { "MISSING" } else { "OK" },
            "count": rows.iter().filter(|r| r[LOGO_COLUMN] == 1).count(),
            "blank_reason": logos_blank,
            "fallback": "로고가 없으면 이름 첫 글자(표시만)",
        },
        "taxonomy_review": tree.review_state(),
        "counts": {
            "instruments": graph.nodes.len(),
            "in_fields": rows.len(),
            "unassigned": mt.map_or(0, |m| m.unassigned),
            "fields": order.len(),
            "clusters": facts.clusters.len(),
        },
        "sectors": sectors,
        "share_coverage": {"known": facts.market_coverage.0, "count": facts.market_coverage.1},
        "clusters": clusters,
        "fields": fields,
        "columns": COLUMNS,
        "row_windows": WINDOWS,
        "rows": rows,
        "reasons": reasons,
        "field_edges": field_edges,
        "edges": edges,
        "edge_kinds": index.edge_kinds().clone(),
        "themes": super::themes::graph_json(&index.themes, market, |c| graph.by_code.contains_key(c)),
        "theme_receipts": super::themes::receipts_json(&index.themes, market),
        "gaps": super::gaps(),
    });
    blank::reason_nulls(&mut data, |key: &str| match (key, mt) {
        ("taxonomy_review", _) => tree.review_state_blank(),
        (_, None) => no_tree(),
        ("as_of", Some(m)) => blank::unjudgeable(
            format!(
                "기준 종목 일봉 없음 — {}",
                m.benchmark["blank_reason"]
                    .as_str()
                    .unwrap_or("세션 축이 비어 있음")
            ),
            "기준 종목 일봉",
            "값 없음",
        ),
        _ => blank::unjudgeable(
            format!("관계망 그래프 의 {key} 값이 비어 있음"),
            "관계망 그래프(sector graph)",
            "값 없음",
        ),
    });
    data
}

/// Instrument ↔ instrument edges touching `market`: same issuer (declared), active linked
/// assets and the lake's customer · supplier claims, both ends on a roster — in that order, each
/// kind in its source's order. No route builds the whole set: the map document carries the first
/// two kinds ([`map_edges`]) and a relationship graph the edges touching its instrument
/// ([`issuer_edges`], [`AtlasIndex::supply_touching`]); this is their union, one definition.
pub fn instrument_edges(index: &AtlasIndex, market: &str) -> Vec<Value> {
    let mut out = map_edges(index, market);
    out.extend(
        index
            .supply_on_roster(market)
            .into_iter()
            .map(|(e, a, b)| supply_edge(index, market, e, a, b)),
    );
    out
}

/// The map document's instrument edges of `market` ([`model`]): same issuer, then the active
/// linked assets touching it.
pub fn map_edges(index: &AtlasIndex, market: &str) -> Vec<Value> {
    let mut out = issuer_edges(index);
    out.extend(linked_edges(index, market));
    out.retain(|e| e["a"]["market"] == market || e["b"]["market"] == market);
    out
}

/// An edge's blank cells said with its kind's reasons ([`edge_blank`]).
fn finish_edge(mut edge: Value) -> Value {
    let kind = edge["kind"].as_str().unwrap_or("").to_string();
    blank::reason_nulls(&mut edge, |key: &str| edge_blank(&kind, key));
    edge
}

/// The declared same-issuer pairs (`issuer_pairs`) with both listings on their rosters — `a` the
/// KR listing, `b` the US one, so each touches both markets.
pub fn issuer_edges(index: &AtlasIndex) -> Vec<Value> {
    let tree = &index.tree;
    let mut out = Vec::new();
    if let Some(t) = tree.taxonomy.as_deref() {
        for issuer in &t.issuers {
            let kr = index.kr.by_code.get(&issuer.kr).copied();
            let us = index.us.by_code.get(&issuer.us).copied();
            let (Some(kr), Some(us)) = (kr, us) else {
                continue;
            };
            out.push(finish_edge(json!({
                "kind": "SAME_ISSUER",
                "a": {"market": "KR", "code": issuer.kr, "name": index.kr.nodes[kr].name},
                "b": {"market": "US", "code": issuer.us, "name": index.us.nodes[us].name},
                "basis": issuer.basis,
                "evidence_url": issuer.evidence_url,
                "review_state": tree.review_state(),
            })));
        }
    }
    out
}

/// The active linked assets touching `market` (`links_json`), each relation once.
fn linked_edges(index: &AtlasIndex, market: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for link in index.links_json(market) {
        let (Some(am), Some(bm)) = (link["a"]["market"].as_str(), link["b"]["market"].as_str())
        else {
            continue;
        };
        let id = link["relation_id"].as_str().unwrap_or_default().to_string();
        if !seen.insert(id) {
            continue;
        }
        let name = |m: &str, code: &Value| -> Value {
            let g = if m == "KR" { &index.kr } else { &index.us };
            code.as_str()
                .and_then(|c| g.by_code.get(c))
                .map_or(Value::Null, |&i| json!(g.nodes[i].name))
        };
        let mut edge = json!({
            "kind": "LINKED",
            "a": {"market": am, "code": link["a"]["code"], "name": name(am, &link["a"]["code"])},
            "b": {"market": bm, "code": link["b"]["code"], "name": name(bm, &link["b"]["code"])},
            "basis": link["label"].clone(),
            "evidence_url": link["evidence_url"].clone(),
            "review_state": Value::Null,
        });
        // The link row's own reasons (`links_json`) travel with its cells.
        for key in ["evidence_url", "label"] {
            let own = &link[format!("{key}_blank_reason").as_str()];
            if !own.is_null() {
                let at = if key == "label" { "basis" } else { key };
                edge[format!("{at}_blank_reason")] = own.clone();
            }
        }
        out.push(finish_edge(edge));
    }
    out
}

/// One customer · supplier claim of `market`'s roster as an edge — `a` = node `a` (sells), `b` =
/// node `b` (buys) of that roster ([`AtlasIndex::supply_on_roster`]).
pub fn supply_edge(
    index: &AtlasIndex,
    market: &str,
    e: &super::supply::SupplyEdge,
    a: usize,
    b: usize,
) -> Value {
    // 공급·고객(레이크 relations — 미장 Sampoq 제3자 추출·10-K XBRL, 국장 사업보고서 표) — 출처·품질·밝힌 비중을 실어 보낸다(표시 전용).
    let roster = if market == "US" { &index.us } else { &index.kr };
    let (na, nb) = (&roster.nodes[a], &roster.nodes[b]);
    let discloser = e.discloser_name.clone().unwrap_or_else(|| {
        if e.disclosed_by == "a" {
            na.name.clone()
        } else {
            nb.name.clone()
        }
    });
    let basis = match e.source_id {
        super::supply::SUPPLY_SOURCE => {
            format!("{discloser} 10-K({}) — 제3자 언어모델 추출", e.period)
        }
        "dart_business_table" => {
            format!("{discloser} 사업보고서({}) 매출처·매입처 표", e.period)
        }
        _ => format!("{discloser} 10-K({}) XBRL 고객·공급 집중 공시", e.period),
    };
    finish_edge(json!({
        "kind": e.kind,
        "a": {"market": market, "code": na.code, "name": na.name},
        "b": {"market": market, "code": nb.code, "name": nb.name},
        "disclosed_by": e.disclosed_by,
        "provenance": e.provenance,
        "quality": e.quality,
        "source_id": e.source_id,
        "period": e.period,
        "filing_id": e.filing_id,
        "available_at": e.available_at_ns.and_then(|ns| crate::legacy_import::py::rfc3339_micros(ns.div_euclid(1_000))),
        "available_date": e.available_date,
        "weight_pct": e.weight,
        "basis": basis,
        "evidence_url": Value::Null,
        "review_state": Value::Null,
    }))
}

#[cfg(test)]
mod tests {
    use super::share_bp;

    #[test]
    fn shares_sum_to_ten_thousand_by_largest_remainder_and_unknown_caps_stay_out() {
        // 4,500,000 · 1,500,000 · 120,000: floors 7352 · 2450 · 196 (9,998), the two
        // points go to the largest remainders (.98, .94).
        assert_eq!(
            share_bp(&[Some(4_500_000), Some(1_500_000), Some(120_000)]),
            [Some(7_353), Some(2_451), Some(196)]
        );
        // Three equal parts: 3,333 each and the last point to the first (ties by order).
        assert_eq!(
            share_bp(&[Some(1), Some(1), Some(1)]),
            [Some(3_334), Some(3_333), Some(3_333)]
        );
        // An unknown (or non-positive) cap is null and out of the denominator.
        assert_eq!(
            share_bp(&[Some(3), None, Some(1), Some(0)]),
            [Some(7_500), None, Some(2_500), None]
        );
        assert_eq!(share_bp(&[None, None]), [None, None]);
        assert_eq!(share_bp(&[]), Vec::<Option<i64>>::new());
        // Large caps do not overflow.
        let big = share_bp(&[Some(i64::MAX / 2), Some(i64::MAX / 2), Some(1)]);
        assert_eq!(big.iter().flatten().sum::<i64>(), 10_000);
    }
}
