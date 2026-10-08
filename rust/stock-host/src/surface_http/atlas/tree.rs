//! 관계망 v2 — the sector → field → instrument hierarchy of both markets and
//! its relative strength (`plan/UI.md` §21.1).
//!
//! * **Sectors** are the twelve the taxonomy declares. A US instrument's sector
//!   is its screener sector label looked up in the taxonomy; a KR
//!   instrument's sector is its field's declared sector.
//! * **Fields** are the narrowest class a producer gave: KR = the KIS axis
//!   code gathered into a declared field (`KR:ELEC` = KOSPI `0013` + KOSDAQ
//!   `1028`), an undeclared code becoming its own field `KR:KIS:<code>` with no
//!   sector and the reason; US = `US:<screener sector>|<industry>`. An
//!   instrument the producer did not classify is in no field (`unassigned`).
//! * **Relative strength** over the completed `D1` closes of the lake
//!   ([`super::lake::usable_closes`] — knowable at the computing instant,
//!   healthy, latest revision), on the benchmark's session axis, per window
//!   of [`WINDOWS`] sessions ([`stock_data::relative_strength`]); groups are
//!   cap-weighted through the kernel with a floor of three usable members;
//!   the market is the benchmark. Sector numbers are per market — no sum
//!   across currencies.
//! * **`SECTOR_RS.MAP`** — the same closes through
//!   [`compute_sector_rs_map`] on the legacy axis (KR KIS axis code, US
//!   screener sector) over [`SECTOR_RS_HORIZON`] sessions, published for the
//!   runner to bind later (it does not today).
//! * **The desk's, not the runner's** ([`RS_DESK`], every model carrying
//!   these numbers states it): the runner's §3-3 sector axis reads its own
//!   cross-section (`composition/derive_grade.rs`: back-adjusted closes over
//!   21 sessions, the sectors of the KIS sector snapshot in KR and of the
//!   NASDAQ screener in the US). The runner publishes that section
//!   (`runtime.sqlite` generation 17, `runner_sector_rs`), and the models
//!   project it beside these numbers as it is — [`rs_runner_json`] per
//!   market, [`rs_member_json`] per instrument — with its basis session and
//!   computation instant, NOT_READY with why when there is none (the
//!   desk-vs-runner audit, 2026-10-04 §A).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use serde_json::{Value, json};
use stock_data::relative_strength::{
    GroupReturn, WindowMiss, group_return, window_ends, window_return_pct,
};
use stock_data::sector_rs::{SectorMemberReturn, SectorRsParams, compute_sector_rs_map};

use stock_strategy::runner_facts::{MemberReading, SectionStatus, SectorMemberRow};

use super::lake::{Series, date_text, usable_closes};
use super::taxonomy::{Benchmarks, Taxonomy};
use super::{BotFacts, MarketGraph, sort_members};
use crate::legacy_import::py::rfc3339_micros;
use crate::surface_http::runtime::session_date;

/// Relative-strength windows, sessions (§21.3 E: 5 added 2026-10-08). Readers
/// find a window by its `window` value, never by its position.
pub const WINDOWS: [usize; NW] = [5, 20, 60];
/// How many windows.
pub const NW: usize = 3;
/// Leaders per field (cap known, cap order).
pub const LEADERS: usize = 3;
/// `SECTOR_RS_HORIZON_SESSIONS_DEFAULT` of the legacy scan.
pub const SECTOR_RS_HORIZON: usize = 21;
/// What the atlas relative strength is: the desk's, which the runner does not
/// read (module doc), as the models state it (`rs_desk`).
pub const RS_DESK: &str = "데스크 관측 — lake 저장 종가 그대로 · 분류표의 섹터·분야로 데스크가 계산하고 러너는 읽지 않음. 러너 등급(§3-3)이 읽는 섹터 상대강도는 러너 섹터 단면";
/// What the runner's block is (`rs_runner.text`).
pub const RS_RUNNER: &str = "러너 섹터 단면 — 러너 등급(§3-3)이 읽는 그대로(수정주가 21세션 · 섹터는 국장 KIS 섹터 스냅샷, 미장 나스닥 스크리너) · 기준 세션과 계산 시각이 그 값의 시점";
/// Why a market has no runner section to show while the runner was read.
pub const RS_RUNNER_ABSENT: &str =
    "러너가 아직 이 시장의 섹터 단면을 게시하지 않음 — 세대 17 러너의 표시 발행기가 1분마다 게시";
/// Why an instrument has no row in its market's runner section.
pub const RS_MEMBER_ABSENT: &str =
    "이 종목은 러너 섹터 단면에 없음 — 기준 세션 일봉이 없거나 러너 유니버스 밖";

/// RFC 3339 of an instant in nanoseconds.
fn at_text(ns: i64) -> Option<String> {
    rfc3339_micros(ns.div_euclid(1_000))
}

/// Why `bot` has no section of `market` to show.
fn runner_absent(bot: &BotFacts) -> String {
    if bot.status == "READY" {
        return RS_RUNNER_ABSENT.to_string();
    }
    bot.source
        .get("blank_reason")
        .and_then(Value::as_str)
        .map_or_else(|| RS_RUNNER_ABSENT.to_string(), str::to_string)
}

/// `rs_runner` of `market`: the runner's published sector cross-section as it
/// is — its status (a NO_MAP section with the runner's why), its basis
/// session and computation instant, its sizes and every ranked sector as the
/// grade reads it; NOT_READY with why when there is none.
pub fn rs_runner_json(bot: &BotFacts, market: &str) -> Value {
    match &bot.runner {
        Some(doc) => json!({
            "used": true,
            "status": "READY",
            "blank_reason": null,
            "text": RS_RUNNER,
            "market": market,
            "section": doc.status,
            "basis": doc.basis,
            "why": doc.why,
            "as_of": session_date(doc.as_of_ns),
            "computed_at": at_text(doc.computed_at_ns),
            "published_at": at_text(doc.published_at_ns),
            "horizon_sessions": doc.params.horizon_sessions,
            "universe": doc.universe,
            "with_bar": doc.with_bar,
            "members": doc.members,
            "left_out": doc.left_out,
            "sectors": doc.sectors,
        }),
        None => json!({
            "used": false,
            "status": "NOT_READY",
            "blank_reason": runner_absent(bot),
            "text": RS_RUNNER,
            "market": market,
            "section": null,
            "basis": null,
            "why": null,
            "as_of": null,
            "computed_at": null,
            "published_at": null,
            "horizon_sessions": null,
            "universe": null,
            "with_bar": null,
            "members": null,
            "left_out": null,
            "sectors": [],
        }),
    }
}

/// `rs.runner` of the instrument `code`: its row in the runner's section of
/// its market (`bot`) — the sector the runner matched it to and that sector's
/// reading as the grade carries it, or why it has none — with the section's
/// basis session and computation instant.
pub fn rs_member_json(bot: &BotFacts, code: &str) -> Value {
    let Some(doc) = &bot.runner else {
        return json!({
            "used": false,
            "status": "NOT_READY",
            "blank_reason": runner_absent(bot),
            "text": RS_RUNNER,
            "sector": null,
            "reading": null,
            "as_of": null,
            "computed_at": null,
            "published_at": null,
        });
    };
    let member = bot
        .per_code
        .get(code)
        .and_then(|state| state.runner.as_ref());
    let (reading, blank) = match (doc.status, member) {
        (SectionStatus::NoMap, _) => (Value::Null, doc.why.clone()),
        (SectionStatus::Built, None) => (Value::Null, Some(RS_MEMBER_ABSENT.to_string())),
        (SectionStatus::Built, Some(member)) => {
            let row = SectorMemberRow {
                instrument_id: code.to_string(),
                sector: member.sector.clone(),
                return_pct: None,
                market_cap: None,
                left_out: member.left_out.clone(),
            };
            let reading = match doc.member_reading(&row) {
                MemberReading::Rated(r) => json!({
                    "state": "RATED",
                    "rank": r.rank,
                    "n_sectors": r.n_sectors,
                    "rs_pct": r.rs_pct,
                    "pctile": r.pctile,
                    "is_leading": r.is_leading,
                    "is_lagging": r.is_lagging,
                    "member_count": r.member_count,
                }),
                MemberReading::Unranked(why) => json!({"state": "UNRANKED", "why": why}),
            };
            (reading, None)
        }
    };
    json!({
        "used": true,
        "status": "READY",
        "blank_reason": blank,
        "text": RS_RUNNER,
        "sector": member.and_then(|m| m.sector.clone()),
        "reading": reading,
        "as_of": session_date(doc.as_of_ns),
        "computed_at": at_text(doc.computed_at_ns),
        "published_at": at_text(doc.published_at_ns),
    })
}

/// The leaders rule, as published.
pub const LEADERS_RULE: &str = "분야 안 시총 큰 순(시총 없음은 뒤, 같으면 코드) — 선두 = 시총이 있는 앞의 3, 그 아래 = 선두 다음 순서 그대로. 크기 순 나열이지 순위·점수가 아님";

fn min_members() -> usize {
    SectorRsParams::default().min_members()
}

/// Rounds a percent to three decimals for publication.
pub fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn pct(value: Option<f64>) -> Value {
    value
        .filter(|v| v.is_finite())
        .map(round3)
        .map_or(Value::Null, |v| json!(v))
}

/// Where a field comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldSource {
    /// KIS axis codes.
    Kis(Vec<String>),
    /// NASDAQ screener sector and industry (`None` = blank industry).
    Nasdaq(String, Option<String>),
}

/// A group's relative strength over one window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupRs {
    /// Cap-weighted return, %.
    pub ret: Option<f64>,
    /// Usable members.
    pub used: usize,
    /// Why there is no return.
    pub blank: Option<String>,
    /// Field only: minus its sector's return.
    pub vs_sector: Option<f64>,
    /// Minus the market's return.
    pub vs_market: Option<f64>,
}

/// An instrument's relative strength over one window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstRs {
    /// Return, %.
    pub ret: Option<f64>,
    /// Why there is none.
    pub blank: Option<String>,
    /// Minus its field's return.
    pub vs_field: Option<f64>,
    /// Minus its sector's return (this market).
    pub vs_sector: Option<f64>,
    /// Minus the market's return.
    pub vs_market: Option<f64>,
    /// `(rank, of)` by return inside its field.
    pub rank: Option<(usize, usize)>,
}

/// One field.
#[derive(Clone, Debug)]
pub struct Field {
    /// Stable id.
    pub id: String,
    /// `KR` / `US`.
    pub market: &'static str,
    /// Name (a KIS code without a published name reads `업종 <code>`).
    pub name: String,
    /// `OK` · `UNRESOLVED`.
    pub name_status: &'static str,
    /// Declared sector index.
    pub sector: Option<usize>,
    /// Why there is no sector.
    pub sector_blank: Option<String>,
    /// Producer classification.
    pub source: FieldSource,
    /// Member node indices (the market's graph), cap order.
    pub members: Vec<usize>,
    /// Per window.
    pub rs: [GroupRs; NW],
    /// Members with a known cap.
    pub mcap_known: usize,
    /// Sum of known caps.
    pub mcap_sum: Option<i64>,
    /// Members with a close on the as-of session.
    pub with_bars: usize,
}

/// A window's two sessions and the market's return over it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowMeta {
    /// Sessions.
    pub window: usize,
    /// First session.
    pub base_date: Option<u32>,
    /// Benchmark return, %.
    pub market_ret: Option<f64>,
    /// Why the window is unmeasured.
    pub blank: Option<String>,
}

/// One market's part of the tree.
#[derive(Clone, Debug)]
pub struct MarketTree {
    /// `KR` / `US`.
    pub market: &'static str,
    /// Node → field index.
    pub node_field: Vec<Option<usize>>,
    /// Node → per-window strength.
    pub node_rs: Vec<[InstRs; NW]>,
    /// Declared sector → per-window strength of this market's part.
    pub sector_rs: Vec<[GroupRs; NW]>,
    /// Declared sector → (fields, members, cap sum).
    pub sector_counts: Vec<(usize, usize, Option<i64>)>,
    /// Per window.
    pub windows: [WindowMeta; NW],
    /// Last session of the axis.
    pub as_of: Option<u32>,
    /// `benchmark{…}`.
    pub benchmark: Value,
    /// `weight_basis{…}`.
    pub weight_basis: Value,
    /// Instruments in no field.
    pub unassigned: usize,
    /// Instruments with a close on the as-of session.
    pub with_bars: usize,
    /// `sector_rs_map{…}`.
    pub sector_rs_map: Value,
    /// Why this market has no fields.
    pub blank: Option<String>,
}

/// A declared KR ↔ US field correspondence that both ends populate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldEdge {
    /// KR field index.
    pub kr: usize,
    /// US field index.
    pub us: usize,
    /// Basis sentence.
    pub basis: String,
}

/// Both markets' hierarchy.
#[derive(Clone, Debug)]
pub struct Tree {
    /// The declared taxonomy when it loaded.
    pub taxonomy: Option<Arc<Taxonomy>>,
    /// `taxonomy{…}` of the models.
    pub taxonomy_json: Value,
    /// KR then US.
    pub markets: Vec<MarketTree>,
    /// All fields, publication order.
    pub fields: Vec<Field>,
    /// Field id → index.
    pub by_id: HashMap<String, usize>,
    /// Cross-market field edges.
    pub edges: Vec<FieldEdge>,
    /// Declarations the data could not place.
    pub defects: Vec<Value>,
    /// The earliest availability of a lake row not yet knowable.
    pub pending_pit_ns: Option<i64>,
    /// The computing instant the closes were read at (ns) — the rotation
    /// model (§21.3) reads the same closes at the same instant.
    pub built_ns: i64,
    /// The lake closes the tree read, per market.
    pub series: BTreeMap<String, Arc<Series>>,
}

/// What the tree is built from.
pub struct Inputs<'a> {
    /// KR graph.
    pub kr: &'a MarketGraph,
    /// US graph.
    pub us: &'a MarketGraph,
    /// The taxonomy, or why it is absent.
    pub taxonomy: Result<Arc<Taxonomy>, String>,
    /// `taxonomy{…}` block.
    pub taxonomy_json: Value,
    /// The benchmark registry, or why it is absent.
    pub benchmarks: Result<&'a Benchmarks, String>,
    /// Lake closes per market.
    pub series: &'a BTreeMap<String, Arc<Series>>,
    /// Why the lake cannot be read (whole).
    pub lake_blank: Option<String>,
    /// The computing instant (ns).
    pub now_ns: i64,
}

impl Tree {
    /// The market's part.
    pub fn market(&self, market: &str) -> Option<&MarketTree> {
        self.markets.iter().find(|m| m.market == market)
    }

    /// An empty tree (before the first tick).
    pub fn empty() -> Tree {
        Tree {
            taxonomy: None,
            taxonomy_json: Value::Null,
            markets: Vec::new(),
            fields: Vec::new(),
            by_id: HashMap::new(),
            edges: Vec::new(),
            defects: Vec::new(),
            pending_pit_ns: None,
            built_ns: 0,
            series: BTreeMap::new(),
        }
    }

    /// Builds both markets.
    pub fn build(inputs: &Inputs<'_>) -> Tree {
        let taxonomy = inputs.taxonomy.as_ref().ok().cloned();
        let tax = taxonomy.as_deref();
        let tax_blank = inputs.taxonomy.as_ref().err().cloned();
        let mut defects = Vec::new();

        // ── fields per market ──
        let mut staged: Vec<Field> = Vec::new();
        let mut node_field_kr = vec![None; inputs.kr.nodes.len()];
        let mut node_field_us = vec![None; inputs.us.nodes.len()];
        let mut unassigned = [0usize; 2];
        {
            let mut index: BTreeMap<String, usize> = BTreeMap::new();
            for (i, node) in inputs.kr.nodes.iter().enumerate() {
                let group = &inputs.kr.sectors[node.sector];
                if !group.connects {
                    unassigned[0] += 1;
                    continue;
                }
                let declared = tax.and_then(|t| t.kr_field(&group.code).map(|f| (t, f)));
                let id = match declared {
                    Some((t, f)) => t.kr_fields[f].id.clone(),
                    None => format!("KR:KIS:{}", group.code),
                };
                let at = *index.entry(id.clone()).or_insert_with(|| {
                    let (name, name_status, sector, sector_blank, codes) = match declared {
                        Some((t, f)) => {
                            let decl = &t.kr_fields[f];
                            (
                                decl.name.clone(),
                                "OK",
                                Some(decl.sector),
                                None,
                                decl.kis_codes.clone(),
                            )
                        }
                        None => (
                            group
                                .name
                                .clone()
                                .unwrap_or_else(|| format!("업종 {}", group.code)),
                            if group.name.is_some() {
                                "OK"
                            } else {
                                "UNRESOLVED"
                            },
                            None,
                            Some(tax_blank.clone().map_or_else(
                                || "선언 매핑(atlas_taxonomy)에 없는 KIS 업종 코드".to_string(),
                                |b| format!("선언 매핑 없음 — {b}"),
                            )),
                            vec![group.code.clone()],
                        ),
                    };
                    staged.push(Field {
                        id: id.clone(),
                        market: "KR",
                        name,
                        name_status,
                        sector,
                        sector_blank,
                        source: FieldSource::Kis(codes),
                        members: Vec::new(),
                        rs: Default::default(),
                        mcap_known: 0,
                        mcap_sum: None,
                        with_bars: 0,
                    });
                    staged.len() - 1
                });
                staged[at].members.push(i);
                node_field_kr[i] = Some(at);
            }
        }
        {
            let mut index: BTreeMap<String, usize> = BTreeMap::new();
            for (i, node) in inputs.us.nodes.iter().enumerate() {
                let group = &inputs.us.sectors[node.sector];
                if !group.connects {
                    unassigned[1] += 1;
                    continue;
                }
                let label = group.code.clone();
                let industry = node.industry.map(|x| inputs.us.industries[x].code.clone());
                let id = format!("US:{label}|{}", industry.clone().unwrap_or_default());
                let at = *index.entry(id.clone()).or_insert_with(|| {
                    let sector = tax.and_then(|t| t.us_sector(&label));
                    let sector_blank = sector.is_none().then(|| match &tax_blank {
                        Some(b) => format!("선언 매핑 없음 — {b}"),
                        None => format!("스크리너 섹터 {label} 가 선언 섹터에 없음"),
                    });
                    staged.push(Field {
                        id: id.clone(),
                        market: "US",
                        name: industry
                            .clone()
                            .unwrap_or_else(|| "세부 업종 없음".to_string()),
                        name_status: "OK",
                        sector,
                        sector_blank,
                        source: FieldSource::Nasdaq(label.clone(), industry.clone()),
                        members: Vec::new(),
                        rs: Default::default(),
                        mcap_known: 0,
                        mcap_sum: None,
                        with_bars: 0,
                    });
                    staged.len() - 1
                });
                staged[at].members.push(i);
                node_field_us[i] = Some(at);
            }
        }
        for field in &mut staged {
            let graph = if field.market == "KR" {
                inputs.kr
            } else {
                inputs.us
            };
            sort_members(&graph.nodes, &mut field.members);
            let caps: Vec<i64> = field
                .members
                .iter()
                .filter_map(|&m| graph.nodes[m].cap)
                .collect();
            field.mcap_known = caps.len();
            field.mcap_sum =
                (!caps.is_empty()).then(|| caps.iter().fold(0i64, |a, b| a.saturating_add(*b)));
        }
        // Publication order: market, declared sector (none last), cap sum, id.
        let mut order: Vec<usize> = (0..staged.len()).collect();
        order.sort_by(|&a, &b| {
            let key = |f: &Field| {
                (
                    f.market != "KR",
                    f.sector.unwrap_or(usize::MAX),
                    std::cmp::Reverse(f.mcap_sum.unwrap_or(0)),
                )
            };
            key(&staged[a])
                .cmp(&key(&staged[b]))
                .then(staged[a].id.cmp(&staged[b].id))
        });
        let mut remap = vec![0usize; staged.len()];
        for (new, &old) in order.iter().enumerate() {
            remap[old] = new;
        }
        let mut slots: Vec<Option<Field>> = staged.into_iter().map(Some).collect();
        let mut fields: Vec<Field> = order.iter().filter_map(|&o| slots[o].take()).collect();
        for slot in node_field_kr.iter_mut().chain(node_field_us.iter_mut()) {
            *slot = slot.map(|f| remap[f]);
        }
        let by_id: HashMap<String, usize> = fields
            .iter()
            .enumerate()
            .map(|(i, f)| (f.id.clone(), i))
            .collect();

        // ── relative strength per market ──
        let mut pending: Option<i64> = None;
        let mut markets = Vec::new();
        for (m, (graph, node_field)) in [(inputs.kr, node_field_kr), (inputs.us, node_field_us)]
            .into_iter()
            .enumerate()
        {
            markets.push(market_rs(
                inputs,
                graph,
                node_field,
                &mut fields,
                tax,
                unassigned[m],
                &mut pending,
            ));
        }

        // ── cross-market field edges ──
        let mut edges = Vec::new();
        if let Some(t) = tax {
            for pair in &t.pairs {
                let kr_id = &t.kr_fields[pair.kr].id;
                let Some(&kr) = by_id.get(kr_id) else {
                    defects.push(json!({"source": "atlas_taxonomy", "key": kr_id, "reason": "국장 명부에 이 분야 종목 없음 — 대응선을 싣지 않음"}));
                    continue;
                };
                for (sector, industry) in &pair.us {
                    let us_id = format!("US:{sector}|{industry}");
                    match by_id.get(&us_id) {
                        Some(&us) => edges.push(FieldEdge {
                            kr,
                            us,
                            basis: pair.basis.clone(),
                        }),
                        None => defects.push(json!({"source": "atlas_taxonomy", "key": us_id, "reason": "미장 명부에 이 분야 종목 없음 — 대응선을 싣지 않음"})),
                    }
                }
            }
        }

        Tree {
            taxonomy,
            taxonomy_json: inputs.taxonomy_json.clone(),
            markets,
            fields,
            by_id,
            edges,
            defects,
            pending_pit_ns: pending,
            built_ns: inputs.now_ns,
            series: inputs.series.clone(),
        }
    }
}

fn miss_reason(miss: WindowMiss, start: u32, end: u32) -> String {
    match miss {
        WindowMiss::NoEndBar => format!("기준일({}) 봉 없음", date_text(end)),
        WindowMiss::NoStartBar => format!("창 시작일({}) 봉 없음", date_text(start)),
        WindowMiss::NonPositiveClose => "창 양끝 종가가 양수가 아님".to_string(),
    }
}

fn too_few(used: usize) -> String {
    format!("일봉·시총이 있는 구성 종목 {used}개 < {}", min_members())
}

fn stamp_of(graph: &MarketGraph, source: &str) -> Value {
    graph
        .sources_as_of
        .iter()
        .find(|s| s["source"] == source)
        .map_or(Value::Null, |s| s["as_of"].clone())
}

#[allow(clippy::too_many_lines)]
fn market_rs(
    inputs: &Inputs<'_>,
    graph: &MarketGraph,
    node_field: Vec<Option<usize>>,
    fields: &mut [Field],
    tax: Option<&Taxonomy>,
    unassigned: usize,
    pending: &mut Option<i64>,
) -> MarketTree {
    let market = graph.market;
    let weight_source = if market == "KR" {
        "kis_value_master"
    } else {
        "nasdaq_screener"
    };
    let weight_basis = json!({
        "source": weight_source,
        "as_of": stamp_of(graph, weight_source),
        "note": "현재 시총 원천을 가중치로 씀 — 기준일 시점 시총이 아님",
    });
    let empty = Series::new();
    let series: &Series = inputs.series.get(market).map_or(&empty, |s| s.as_ref());
    let mut note_pending = |p: Option<i64>| {
        if let Some(p) = p {
            *pending = Some(pending.map_or(p, |q: i64| q.min(p)));
        }
    };

    // Benchmark and session axis.
    let bench = match &inputs.benchmarks {
        Ok(b) => b
            .by_market
            .get(market)
            .cloned()
            .ok_or_else(|| format!("기준 종목 등록부에 {market} 없음")),
        Err(reason) => Err(format!("기준 종목 등록부를 읽지 못함 — {reason}")),
    };
    let (bench_closes, bench_status, bench_blank) = match &bench {
        Ok(b) => match series.get(&b.instrument_id) {
            Some(rows) => {
                let (closes, p) = usable_closes(rows, inputs.now_ns);
                note_pending(p);
                if closes.is_empty() {
                    (
                        closes,
                        "NO_BARS",
                        Some(format!(
                            "레이크에 {} 의 쓸 수 있는 일봉 없음",
                            b.instrument_id
                        )),
                    )
                } else {
                    (closes, "OK", None)
                }
            }
            None => (
                BTreeMap::new(),
                "NO_BARS",
                Some(inputs.lake_blank.clone().unwrap_or_else(|| {
                    format!("레이크에 {} 일봉 없음(최근 파티션)", b.instrument_id)
                })),
            ),
        },
        Err(reason) => (BTreeMap::new(), "MISSING", Some(reason.clone())),
    };
    let axis: Vec<u32> = bench_closes.keys().copied().collect();
    let as_of = axis.last().copied();
    let benchmark = json!({
        "instrument_id": bench.as_ref().ok().map(|b| b.instrument_id.clone()),
        "name": bench.as_ref().ok().map(|b| b.name.clone()),
        "status": bench_status,
        "blank_reason": bench_blank,
    });

    // Usable closes per node.
    let closes: Vec<Option<BTreeMap<u32, f64>>> = graph
        .nodes
        .iter()
        .map(|node| {
            series.get(&node.code).map(|rows| {
                let (c, p) = usable_closes(rows, inputs.now_ns);
                note_pending(p);
                c
            })
        })
        .collect();
    let with_bars_of = |i: usize| -> bool {
        as_of.is_some_and(|d| closes[i].as_ref().is_some_and(|c| c.contains_key(&d)))
    };

    let mut windows: [WindowMeta; NW] = Default::default();
    let mut node_rs: Vec<[InstRs; NW]> = vec![Default::default(); graph.nodes.len()];
    let sector_count = tax.map_or(0, |t| t.sectors.len());
    let mut sector_rs: Vec<[GroupRs; NW]> = vec![Default::default(); sector_count];
    let market_fields: Vec<usize> = fields
        .iter()
        .enumerate()
        .filter(|(_, f)| f.market == market)
        .map(|(i, _)| i)
        .collect();
    for (w, &window) in WINDOWS.iter().enumerate() {
        let ends = window_ends(&axis, window);
        let meta = &mut windows[w];
        meta.window = window;
        let Some((start, end)) = ends else {
            meta.blank = Some(bench_blank.clone().unwrap_or_else(|| {
                format!(
                    "기준 종목 일봉 {}세션 < {}세션(창 {window} + 시작일)",
                    axis.len(),
                    window + 1
                )
            }));
            for rs in &mut node_rs {
                rs[w].blank = meta.blank.clone();
            }
            for f in &market_fields {
                fields[*f].rs[w] = GroupRs {
                    blank: meta.blank.clone(),
                    ..GroupRs::default()
                };
            }
            for s in &mut sector_rs {
                s[w].blank = meta.blank.clone();
            }
            continue;
        };
        meta.base_date = Some(start);
        let market_ret = window_return_pct(&bench_closes, &start, &end).ok();
        meta.market_ret = market_ret;
        if market_ret.is_none() {
            meta.blank = Some("기준 종목 창 양끝 종가를 읽지 못함".to_string());
        }
        // Instruments.
        for (i, rs) in node_rs.iter_mut().enumerate() {
            rs[w] = match &closes[i] {
                None => InstRs {
                    blank: Some(
                        inputs
                            .lake_blank
                            .clone()
                            .unwrap_or_else(|| "레이크에 최근 일봉 없음".to_string()),
                    ),
                    ..InstRs::default()
                },
                Some(c) => match window_return_pct(c, &start, &end) {
                    Ok(r) => InstRs {
                        ret: Some(r),
                        ..InstRs::default()
                    },
                    Err(miss) => InstRs {
                        blank: Some(miss_reason(miss, start, end)),
                        ..InstRs::default()
                    },
                },
            };
        }
        // Fields.
        for &f in &market_fields {
            let pairs: Vec<(f64, f64)> = fields[f]
                .members
                .iter()
                .filter_map(|&m| Some((graph.nodes[m].cap? as f64, node_rs[m][w].ret?)))
                .collect();
            let g = group_return(&pairs, min_members());
            fields[f].rs[w] = GroupRs {
                ret: g.value(),
                used: g.used(),
                blank: match g {
                    GroupReturn::Measured { .. } => None,
                    GroupReturn::TooFew { used } => Some(too_few(used)),
                },
                vs_sector: None,
                vs_market: None,
            };
        }
        // Sectors (this market's part), fields in publication order.
        for (s, slot) in sector_rs.iter_mut().enumerate() {
            let pairs: Vec<(f64, f64)> = market_fields
                .iter()
                .filter(|&&f| fields[f].sector == Some(s))
                .flat_map(|&f| fields[f].members.iter().copied())
                .filter_map(|m| Some((graph.nodes[m].cap? as f64, node_rs[m][w].ret?)))
                .collect();
            let g = group_return(&pairs, min_members());
            slot[w] = GroupRs {
                ret: g.value(),
                used: g.used(),
                blank: match g {
                    GroupReturn::Measured { .. } => None,
                    GroupReturn::TooFew { used } => Some(too_few(used)),
                },
                vs_sector: None,
                vs_market: g.value().zip(market_ret).map(|(a, b)| a - b),
            };
        }
        // Differences and ranks.
        for &f in &market_fields {
            let sector_ret = fields[f].sector.and_then(|s| sector_rs[s][w].ret);
            let field_ret = fields[f].rs[w].ret;
            fields[f].rs[w].vs_sector = field_ret.zip(sector_ret).map(|(a, b)| a - b);
            fields[f].rs[w].vs_market = field_ret.zip(market_ret).map(|(a, b)| a - b);
            let mut ranked: Vec<(f64, &str, usize)> = fields[f]
                .members
                .iter()
                .filter_map(|&m| Some((node_rs[m][w].ret?, graph.nodes[m].code.as_str(), m)))
                .collect();
            ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
            let of = ranked.len();
            for (rank, (_, _, m)) in ranked.into_iter().enumerate() {
                node_rs[m][w].rank = Some((rank + 1, of));
            }
            for &m in &fields[f].members {
                let r = &mut node_rs[m][w];
                r.vs_field = r.ret.zip(field_ret).map(|(a, b)| a - b);
                r.vs_sector = r.ret.zip(sector_ret).map(|(a, b)| a - b);
                r.vs_market = r.ret.zip(market_ret).map(|(a, b)| a - b);
            }
        }
    }
    for &f in &market_fields {
        fields[f].with_bars = fields[f]
            .members
            .iter()
            .filter(|&&m| with_bars_of(m))
            .count();
    }
    let mut sector_counts = vec![(0usize, 0usize, None::<i64>); sector_count];
    for &f in &market_fields {
        if let Some(s) = fields[f].sector {
            let slot = &mut sector_counts[s];
            slot.0 += 1;
            slot.1 += fields[f].members.len();
            if let Some(sum) = fields[f].mcap_sum {
                slot.2 = Some(slot.2.unwrap_or(0).saturating_add(sum));
            }
        }
    }
    let with_bars = (0..graph.nodes.len()).filter(|&i| with_bars_of(i)).count();
    let sector_rs_map = sector_rs_capability(graph, &axis, &closes, as_of);
    MarketTree {
        market,
        node_field,
        node_rs,
        sector_rs,
        sector_counts,
        windows,
        as_of,
        benchmark,
        weight_basis,
        unassigned,
        with_bars,
        sector_rs_map,
        blank: graph.blank_reason.clone(),
    }
}

/// `SECTOR_RS.MAP` on the legacy axis (KR KIS axis code, US screener sector)
/// over [`SECTOR_RS_HORIZON`] sessions with the kernel's default parameters.
fn sector_rs_capability(
    graph: &MarketGraph,
    axis: &[u32],
    closes: &[Option<BTreeMap<u32, f64>>],
    as_of: Option<u32>,
) -> Value {
    let params = SectorRsParams::default();
    let axis_label = if graph.market == "KR" {
        "KIS 지수업종 축(중분류, 없으면 대분류 — 레거시 kis_sector_master._sector_axis)"
    } else {
        "NASDAQ 스크리너 섹터"
    };
    let mut out = json!({
        "capability": "SECTOR_RS.MAP",
        "kernel": "stock_data::sector_rs::compute_sector_rs_map",
        "axis": axis_label,
        "horizon_sessions": SECTOR_RS_HORIZON,
        "params": {
            "min_members": params.min_members(),
            "min_sectors_for_rank": params.min_sectors_for_rank(),
            "leading_quantile": params.leading_quantile(),
            "lagging_quantile": params.lagging_quantile(),
        },
        "as_of": as_of.map(date_text),
        "base_date": null,
        "members": 0,
        "rows": [],
        "runtime_binding": "NOT_BOUND",
        "runtime_binding_reason": "러너가 아직 이 능력을 게시하지 않음 — S04·ACC 선택 입력(CONFIRMATORY)의 뜻은 그대로",
        "blank_reason": null,
    });
    let Some((start, end)) = window_ends(axis, SECTOR_RS_HORIZON) else {
        out["blank_reason"] = json!(format!(
            "기준 종목 일봉 {}세션 < {}세션",
            axis.len(),
            SECTOR_RS_HORIZON + 1
        ));
        return out;
    };
    out["base_date"] = json!(date_text(start));
    let mut members = Vec::new();
    for (i, node) in graph.nodes.iter().enumerate() {
        let group = &graph.sectors[node.sector];
        if !group.connects {
            continue;
        }
        let (Some(cap), Some(c)) = (node.cap, closes[i].as_ref()) else {
            continue;
        };
        let Ok(ret) = window_return_pct(c, &start, &end) else {
            continue;
        };
        members.push(SectorMemberReturn::new(
            &node.code,
            &group.code,
            cap as f64,
            ret,
        ));
    }
    out["members"] = json!(members.len());
    let map = compute_sector_rs_map(&members, params);
    let names: BTreeMap<&str, Option<&str>> = graph
        .sectors
        .iter()
        .map(|g| (g.code.as_str(), g.name.as_deref()))
        .collect();
    out["rows"] = Value::Array(
        map.signals()
            .iter()
            .map(|s| {
                json!({
                    "sector": s.sector,
                    "name": names.get(s.sector.as_str()).copied().flatten(),
                    "cap_weighted_return_pct": pct(Some(s.cap_weighted_return_pct)),
                    "market_return_pct": pct(Some(s.market_return_pct)),
                    "rs_pct": pct(Some(s.rs_pct)),
                    "rank": s.rank,
                    "n_sectors": s.n_sectors,
                    "member_count": s.member_count,
                    "is_leading": s.is_leading,
                    "is_lagging": s.is_lagging,
                })
            })
            .collect(),
    );
    if map.is_empty() {
        out["blank_reason"] = json!(format!(
            "쓸 수 있는 종목 {}개 — 일봉·시총이 있는 종목이 {}개 이상인 업종이 없음",
            members.len(),
            params.min_members()
        ));
    }
    out
}

// ───────────────────────────── JSON ─────────────────────────────

/// `rs[]` of a group (sector or field).
pub fn group_rs_json(rs: &[GroupRs; NW], field: bool) -> Value {
    Value::Array(
        WINDOWS
            .iter()
            .zip(rs)
            .map(|(&window, r)| {
                let mut v = json!({
                    "window": window,
                    "return_pct": pct(r.ret),
                    "vs_market_pct": pct(r.vs_market),
                    "members_used": r.used,
                    "blank_reason": r.blank,
                });
                if field {
                    v["vs_sector_pct"] = pct(r.vs_sector);
                }
                v
            })
            .collect(),
    )
}

/// `rs[]` of an instrument; `full` adds the sector/market differences and the rank.
pub fn inst_rs_json(rs: &[InstRs; NW], full: bool) -> Value {
    Value::Array(
        WINDOWS
            .iter()
            .zip(rs)
            .map(|(&window, r)| {
                let mut v = json!({
                    "window": window,
                    "return_pct": pct(r.ret),
                    "vs_field_pct": pct(r.vs_field),
                    "blank_reason": r.blank,
                });
                if full {
                    v["vs_sector_pct"] = pct(r.vs_sector);
                    v["vs_market_pct"] = pct(r.vs_market);
                    v["rank_in_field"] = r
                        .rank
                        .map_or(Value::Null, |(rank, of)| json!({"rank": rank, "of": of}));
                }
                v
            })
            .collect(),
    )
}

impl Tree {
    /// The sector of `field` as `{id, name}`.
    pub fn sector_ref(&self, sector: Option<usize>) -> Value {
        match (sector, self.taxonomy.as_deref()) {
            (Some(s), Some(t)) => json!({"id": t.sectors[s].id, "name": t.sectors[s].name}),
            _ => Value::Null,
        }
    }

    /// `{id, market, name, sector}` of a field.
    pub fn field_ref(&self, f: usize) -> Value {
        let field = &self.fields[f];
        json!({
            "id": field.id,
            "market": field.market,
            "name": field.name,
            "sector": self.sector_ref(field.sector),
        })
    }

    /// The leaders of a field: the first [`LEADERS`] members with a known cap.
    pub fn leaders(&self, f: usize, graph: &MarketGraph) -> Vec<usize> {
        self.fields[f]
            .members
            .iter()
            .copied()
            .filter(|&m| graph.nodes[m].cap.is_some())
            .take(LEADERS)
            .collect()
    }

    /// A short instrument entry (`code, name, mcap, rs[short]`).
    pub fn peer_json(&self, graph: &MarketGraph, node: usize, center: Option<usize>) -> Value {
        let n = &graph.nodes[node];
        let rs = self
            .market(graph.market)
            .and_then(|m| m.node_rs.get(node))
            .map_or_else(|| json!([]), |r| inst_rs_json(r, false));
        let mut v = json!({"code": n.code, "name": n.name, "mcap": n.cap, "rs": rs});
        if let Some(c) = center {
            v["is_center"] = json!(c == node);
        }
        v
    }

    /// The declared review state of the mapping (`PROPOSED` when absent).
    pub fn review_state(&self) -> Value {
        self.taxonomy
            .as_deref()
            .map_or(Value::Null, |t| json!(t.review.state))
    }

    /// Fields paired with `f` (the other market's side).
    pub fn counterparts(&self, f: usize) -> Vec<(usize, &str)> {
        self.edges
            .iter()
            .filter_map(|e| {
                if e.kr == f {
                    Some((e.us, e.basis.as_str()))
                } else if e.us == f {
                    Some((e.kr, e.basis.as_str()))
                } else {
                    None
                }
            })
            .collect()
    }

    /// Distinct declared sectors among a set of sector indices, declared order.
    pub fn sector_ids(&self, sectors: &BTreeSet<usize>) -> Vec<Value> {
        let Some(t) = self.taxonomy.as_deref() else {
            return Vec::new();
        };
        sectors.iter().map(|&s| json!(t.sectors[s].id)).collect()
    }
}
