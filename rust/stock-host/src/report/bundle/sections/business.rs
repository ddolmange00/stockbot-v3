//! Section `business` (사업): the company profile, its segments and its customers and suppliers
//! (layout `profile`, `segments`, `relations`).
//!
//! * Segments (RPT-N8, `segments.v1` as filed): one table — consolidated before separate, the
//!   latest fiscal year stating a segment revenue, one axis (KR the 영업부문; US business
//!   segments, else products and services, else geography), one revenue and one operating-profit
//!   metric (`stock_analysis::segments_lake::REVENUE` / `OPERATING_PROFIT`, the one most members
//!   state). Members that also state an operating profit when two or more do (a note can repeat
//!   the revenue under another member list); largest revenue first. Share = of the members'
//!   positive revenues (intersegment sales may be in them — the note says so); YoY = the same
//!   member's prior fiscal year; margin = its operating profit over its revenue. An amount in
//!   another currency than the market's is a blank with its cause.
//! * Relations (RPT-N8, `relations.v1`): the latest filing's named customers and suppliers of
//!   the company's own disclosure, customers first, the largest stated share first. KR the
//!   사업보고서's tables (grade A); US Sampoq's language-model extraction of the 10-K (grade B,
//!   its CC BY 4.0 attribution and `THIRD_PARTY_EXTRACTION` on every item and in the note).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use stock_analysis::report::contract::{Grade, Unit};
use stock_analysis::segments_lake::{OPERATING_PROFIT, REVENUE};
use stock_domain::market::MarketId;

use super::{currency, doc_array, doc_at, doc_path, fiscal_month, str_of};
use crate::report::bundle::sources::{RelationEdge, SegmentFigure, Sources};
use crate::report::bundle::{Builder, Num, cause, row, table};

pub(super) fn fill(b: &mut Builder, s: &Sources) {
    profile(b, s);
    segments(b, s);
    relations(b, s);
}

fn profile(b: &mut Builder, s: &Sources) {
    let doc = match &s.doc {
        Ok(doc) => doc,
        Err(c) => {
            b.missing("profile", &c.code, c.detail.clone());
            return;
        }
    };
    let at = doc_at(s);
    let identity = |key: &str| doc_path(doc, &["identity", key]);
    let text = |b: &mut Builder, rid: &str, label: &str, value: Option<String>, unit: Unit| {
        value
            .filter(|t| !t.trim().is_empty())
            .and_then(|t| {
                b.text(
                    format!("PROF-{}", rid.to_ascii_uppercase()),
                    "profile",
                    label.into(),
                    &t,
                    unit,
                    Grade::A,
                    "기업 기준 정보 (저장 분석 identity)".into(),
                    None,
                    at,
                )
            })
            .ok_or_else(|| {
                cause(
                    "PROFILE_FIELD_MISSING",
                    format!("저장 분석 identity 에 {label} 없음"),
                )
            })
    };
    // KR DART corp_class: Y = 유가증권시장, K = 코스닥, N = 코넥스; stage 1 states the board by
    // name (KOSPI, KOSDAQ, NASDAQ, NYSE).
    let exchange = identity("corp_class").and_then(Value::as_str).map(|c| {
        match (s.market, c) {
            (MarketId::Kr, "Y") => "KOSPI",
            (MarketId::Kr, "K") => "KOSDAQ",
            (MarketId::Kr, "N") => "KONEX",
            (_, other) => other,
        }
        .to_owned()
    });
    let fiscal_month = fiscal_month(s).map(|m| format!("{m}월"));
    let facts: Vec<&Value> = doc_array(doc, &["business_facts"]);
    // Every business fact stays citable on its own (PROF-FACT-<i>); the overview cell joins them.
    let mut overview = Vec::new();
    for (i, fact) in facts.iter().take(6).enumerate() {
        let t = fact
            .get("text")
            .and_then(Value::as_str)
            .or_else(|| fact.as_str())
            .unwrap_or("");
        if b.text(
            format!("PROF-FACT-{i}"),
            "profile",
            "사업 내용 (공시 발췌)".into(),
            t,
            Unit::Text,
            Grade::A,
            format!("사업보고서 {}", str_of(fact, "receipt_no")),
            fact.get("source_url")
                .and_then(Value::as_str)
                .map(str::to_owned),
            at,
        )
        .is_some()
        {
            overview.push(t.trim().to_owned());
        }
    }
    let rows = vec![
        row(
            "exchange",
            "시장",
            vec![text(b, "exchange", "시장", exchange, Unit::Text)],
        ),
        row(
            "sector",
            "업종",
            vec![text(
                b,
                "sector",
                "업종",
                identity("sector")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                Unit::Text,
            )],
        ),
        row(
            "industry",
            "산업",
            vec![text(
                b,
                "industry",
                "산업",
                identity("industry")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                Unit::Text,
            )],
        ),
        row(
            "listed_on",
            "상장일",
            vec![Err(cause(
                "PROFILE_FIELD_NOT_PRODUCED",
                "상장일 — 종목 기준 정보의 상장일 필드를 아직 싣지 않음",
            ))],
        ),
        row(
            "fiscal_year_end",
            "결산월",
            vec![text(
                b,
                "fiscal_year_end",
                "결산월",
                fiscal_month,
                Unit::Text,
            )],
        ),
        row(
            "employees",
            "임직원 수",
            vec![Err(cause(
                "PROFILE_FIELD_NOT_PRODUCED",
                "임직원 수 — 사업보고서 직원 현황 / 10-K 를 아직 읽지 않음",
            ))],
        ),
        row(
            "description",
            "사업 개요",
            vec![text(
                b,
                "description",
                "사업 개요 (공시 발췌 모음)",
                (!overview.is_empty()).then(|| overview.join("\n")),
                Unit::Text,
            )],
        ),
    ];
    b.ok("profile");
    b.table(table(
        "profile",
        "business",
        "기업 개요",
        &["profile"],
        vec![("value".into(), "값".into())],
        rows,
        None,
    ));
}

/// The most rows a keyed table of this section shows (the layout's).
const SHOWN: usize = 12;

/// A row's identity in a keyed table and in its evidence ids: stable for the same data, never a
/// `.` (cell addresses are `.`-joined).
fn tag(text: &str) -> u32 {
    stock_analysis::docstore::fnv1a32(text.bytes())
}

/// The table's figures: one scope, one fiscal year, one axis, one revenue and at most one
/// operating-profit metric.
struct View<'a> {
    /// The figures of that scope, year and axis.
    figures: Vec<&'a SegmentFigure>,
    /// The revenue metric.
    revenue: &'static str,
    /// The operating-profit metric, when the note states one.
    profit: Option<&'static str>,
    /// The members' revenue figures, largest first.
    members: Vec<&'a SegmentFigure>,
}

/// Of `metrics`, the one most members of `figures` state (ties: the earlier).
fn most_stated(figures: &[&SegmentFigure], metrics: &[&'static str]) -> Option<&'static str> {
    let mut best: Option<(&'static str, usize)> = None;
    for metric in metrics {
        let members: BTreeSet<&str> = figures
            .iter()
            .filter(|f| f.metric == *metric)
            .map(|f| f.member.as_str())
            .collect();
        if !members.is_empty() && best.is_none_or(|(_, n)| members.len() > n) {
            best = Some((*metric, members.len()));
        }
    }
    best.map(|(metric, _)| metric)
}

/// The view of `figures` (module doc): consolidated before separate, the latest fiscal year
/// stating a revenue, the axis the producers keep first (US business segments, then products,
/// then geography); members that also state the operating profit when two or more do (a note
/// can repeat revenue under another member list).
fn view(figures: &[SegmentFigure]) -> Option<View<'_>> {
    for scope in ["CONSOLIDATED", "SEPARATE"] {
        let revenue: Vec<&SegmentFigure> = figures
            .iter()
            .filter(|f| f.scope == scope && REVENUE.contains(&f.metric.as_str()))
            .collect();
        let Some(end) = revenue.iter().map(|f| f.fiscal_end).max() else {
            continue;
        };
        let axes: BTreeSet<&str> = revenue
            .iter()
            .filter(|f| f.fiscal_end == end)
            .map(|f| f.axis.as_str())
            .collect();
        let axis: &str = if let Some(a) = stock_analysis::segments_us::AXES
            .iter()
            .find(|a| axes.contains(*a))
        {
            a
        } else if let Some(a) = axes.first() {
            a
        } else {
            continue;
        };
        let at: Vec<&SegmentFigure> = figures
            .iter()
            .filter(|f| f.scope == scope && f.fiscal_end == end && f.axis == axis)
            .collect();
        let revenue = most_stated(&at, &REVENUE)?;
        let profit = most_stated(&at, &OPERATING_PROFIT);
        // Each member's revenue figure (the latest available when stated twice).
        let mut by_member: BTreeMap<&str, &SegmentFigure> = BTreeMap::new();
        for f in at.iter().copied().filter(|f| f.metric == revenue) {
            if by_member
                .get(f.member.as_str())
                .is_none_or(|held| f.available_ns > held.available_ns)
            {
                by_member.insert(f.member.as_str(), f);
            }
        }
        let with_profit: Vec<&SegmentFigure> = by_member
            .values()
            .copied()
            .filter(|f| {
                profit.is_some_and(|p| at.iter().any(|g| g.metric == p && g.member == f.member))
            })
            .collect();
        let mut members: Vec<&SegmentFigure> = if with_profit.len() >= 2 {
            with_profit
        } else {
            by_member.into_values().collect()
        };
        members.sort_by(|x, y| y.value.total_cmp(&x.value).then(x.name.cmp(&y.name)));
        return Some(View {
            figures: at,
            revenue,
            profit,
            members,
        });
    }
    None
}

/// The axis in words.
fn axis_words(axis: &str) -> &str {
    match axis {
        "ifrs-full:SegmentsAxis" => "영업부문",
        "us-gaap:StatementBusinessSegmentsAxis" => "사업 부문",
        "srt:ProductOrServiceAxis" => "제품 · 서비스",
        "srt:StatementGeographicalAxis" => "지역",
        other => other,
    }
}

/// The `segments` table (module doc): the latest fiscal year's segments, largest revenue
/// first — revenue, its share of the segments' total, its YoY against the same member's prior
/// year, the operating profit and margin.
fn segments(b: &mut Builder, s: &Sources) {
    let figures = match &s.segments {
        Ok(figures) => figures,
        Err(why) => {
            b.missing("segments", &why.code, why.detail.clone());
            return;
        }
    };
    let Some(view) = view(figures) else {
        b.missing(
            "segments",
            "SEGMENTS_NO_REVENUE",
            format!(
                "부문 행 {}개에 매출 계정({})이 없음",
                figures.len(),
                REVENUE.join(" · ")
            ),
        );
        return;
    };
    let Some(first) = view.members.first().copied() else {
        b.missing("segments", "SEGMENTS_NO_REVENUE", "부문 매출 행이 없음");
        return;
    };
    let unit = currency(s.market);
    let market_currency = match s.market {
        MarketId::Kr => "KRW",
        MarketId::Us => "USD",
    };
    let year = stock_analysis::time::date_label(first.fiscal_end);
    let fy = year.get(..4).unwrap_or(&year).to_owned();
    let total: f64 = view
        .members
        .iter()
        .map(|f| f.value)
        .filter(|v| *v > 0.0)
        .sum();
    let in_currency = |f: &SegmentFigure| f.currency.as_deref() == Some(market_currency);
    let source =
        |f: &SegmentFigure| format!("{} {} 부문 주석 XBRL ({})", f.form, f.filing_id, f.metric);
    let mut rows = Vec::new();
    for f in view.members.iter().copied().take(SHOWN) {
        let key = format!("{:08x}", tag(&format!("{}|{}", f.axis, f.member)));
        let id = |col: &str| {
            format!(
                "SEG-{fy}-{}-{}",
                key.to_ascii_uppercase(),
                col.to_ascii_uppercase()
            )
        };
        let name = f.name.as_str();
        let money = |b: &mut Builder, col: &str, label: &str, g: Option<&SegmentFigure>| match g {
            Some(g) if in_currency(g) => b
                .number(Num {
                    id: id(col),
                    input: "segments",
                    label: format!("{name} {label} ({fy})"),
                    value: g.value,
                    unit,
                    decimals: 0,
                    grade: Grade::A,
                    source: source(g),
                    available_ns: g.available_ns,
                })
                .ok_or_else(|| cause("NOT_COMPUTABLE", label.to_owned())),
            Some(g) => Err(cause(
                "SEGMENTS_CURRENCY",
                format!(
                    "{label} 이 {} 로 공시됨 — 이 시장 표 단위({market_currency})와 달라 싣지 않음",
                    g.currency.as_deref().unwrap_or("통화 미표기")
                ),
            )),
            None => Err(cause(
                "NOT_STATED",
                format!("공시 부문 주석에 {label} 없음"),
            )),
        };
        let pct =
            |b: &mut Builder, col: &str, label: String, value: Option<f64>, at: i64, why: &str| {
                match value.filter(|v| v.is_finite()) {
                    Some(value) => b
                        .number(Num {
                            id: id(col),
                            input: "segments",
                            label: format!("{name} {label} ({fy})"),
                            value,
                            unit: Unit::Pct,
                            decimals: 1,
                            grade: Grade::A,
                            source: source(f),
                            available_ns: at,
                        })
                        .ok_or_else(|| cause("NOT_COMPUTABLE", label)),
                    None => Err(cause("NOT_COMPUTABLE", why.to_owned())),
                }
            };
        let profit = profit_of(&view, &f.member);
        let before = view_prior(figures, first, &f.member, view.revenue);
        let share = if f.value > 0.0 && total > 0.0 && in_currency(f) {
            Some(f.value / total * 100.0)
        } else {
            None
        };
        let yoy = before
            .filter(|p| p.value > 0.0 && in_currency(p) && in_currency(f))
            .map(|p| (f.value - p.value) / p.value * 100.0);
        let margin = profit
            .filter(|p| f.value > 0.0 && in_currency(p) && in_currency(f))
            .map(|p| p.value / f.value * 100.0);
        let cells = vec![
            money(b, "revenue", "매출", Some(f)),
            pct(
                b,
                "revenue_share",
                "매출 비중 (부문 합계 대비)".to_owned(),
                share,
                f.available_ns,
                "매출이 0 이하이거나 부문 합계가 없음",
            ),
            pct(
                b,
                "revenue_yoy",
                "매출 YoY".to_owned(),
                yoy,
                before.map_or(f.available_ns, |p| p.available_ns.max(f.available_ns)),
                "같은 부문의 전년 매출이 없거나 0 이하",
            ),
            money(b, "operating_profit", "영업이익", profit),
            pct(
                b,
                "operating_margin",
                "영업이익률".to_owned(),
                margin,
                profit.map_or(f.available_ns, |p| p.available_ns.max(f.available_ns)),
                "영업이익이 공시되지 않았거나 매출이 0 이하",
            ),
        ];
        rows.push(row(&key, name, cells));
    }
    let scope = if first.scope == "CONSOLIDATED" {
        "연결"
    } else {
        "별도"
    };
    let mut note = format!(
        "{} {} — {year} 종료 회계연도 {scope}, {} 축. 매출 비중 = 부문 매출 합계 대비(부문 간 내부거래가 들어 있을 수 있음), \
         YoY = 같은 부문의 전년 값 대비, 영업이익률 = 부문 영업이익 / 부문 매출",
        first.form,
        first.filing_id,
        axis_words(&first.axis)
    );
    if view.members.len() > SHOWN {
        note.push_str(&format!(
            " · {}개 부문 중 매출 큰 {SHOWN}개",
            view.members.len()
        ));
    }
    if view.profit.is_none() {
        note.push_str(" · 부문 영업이익은 공시되지 않음");
    }
    b.ok("segments");
    b.table(table(
        "segments",
        "business",
        "부문별 실적",
        &["segments"],
        vec![
            ("revenue".into(), "매출 (최근 연도)".into()),
            ("revenue_share".into(), "매출 비중".into()),
            ("revenue_yoy".into(), "매출 YoY".into()),
            ("operating_profit".into(), "영업이익".into()),
            ("operating_margin".into(), "영업이익률".into()),
        ],
        rows,
        Some(note),
    ));
}

/// `member`'s operating-profit figure in the view, the latest available.
fn profit_of<'a>(view: &View<'a>, member: &str) -> Option<&'a SegmentFigure> {
    let metric = view.profit?;
    view.figures
        .iter()
        .copied()
        .filter(|f| f.metric == metric && f.member == member)
        .max_by_key(|f| f.available_ns)
}

/// `member`'s figure of `metric` for the fiscal year before `current`'s (its end 358–372 days
/// earlier, same scope and axis), the latest available.
fn view_prior<'a>(
    figures: &'a [SegmentFigure],
    current: &SegmentFigure,
    member: &str,
    metric: &str,
) -> Option<&'a SegmentFigure> {
    figures
        .iter()
        .filter(|f| {
            f.scope == current.scope
                && f.axis == current.axis
                && f.member == member
                && f.metric == metric
                && (358..=372).contains(&(current.fiscal_end - f.fiscal_end))
        })
        .max_by_key(|f| f.available_ns)
}

/// A relation's grade, source line and link by its source (module doc).
fn relation_source(e: &RelationEdge) -> (Grade, String, Option<String>) {
    match e.source_id.as_str() {
        s if s == stock_analysis::relations_kr::SOURCE_ID => (
            Grade::A,
            format!("사업보고서 {} 원재료 · 매출 및 수주 표", e.filing),
            Some(format!(
                "https://dart.fss.or.kr/dsaf001/main.do?rcpNo={}",
                e.filing
            )),
        ),
        s if s == stock_analysis::customers_us::SOURCE_ID => (
            Grade::A,
            format!("10-K {} 고객 · 공급사 집중 공시 (XBRL)", e.filing),
            e.filer.strip_prefix("sec:").map(|cik| {
                format!(
                    "https://www.sec.gov/Archives/edgar/data/{cik}/{}/",
                    e.filing.replace('-', "")
                )
            }),
        ),
        _ => (
            Grade::B,
            format!(
                "{} — 10-K {} 의 제3자 언어 모델 추출 (THIRD_PARTY_EXTRACTION, 품질 {})",
                e.attribution.as_deref().unwrap_or("Sampoq"),
                e.filing,
                e.quality
            ),
            None,
        ),
    }
}

/// The `relations` table (module doc): the company's own filing's customers and suppliers first
/// (customers, then the largest stated share), then — US — a third party's for counterparties the
/// filing does not name.
fn relations(b: &mut Builder, s: &Sources) {
    let edges = match &s.relations {
        Ok(edges) => edges,
        Err(why) => {
            b.missing("relations", &why.code, why.detail.clone());
            return;
        }
    };
    if edges.is_empty() {
        b.missing(
            "relations",
            "RELATIONS_NONE_STATED",
            "고객 · 공급사 행이 없음",
        );
        return;
    }
    let third = |e: &RelationEdge| e.source_id == crate::report::bundle::sources::SAMPOQ;
    let mut sorted: Vec<&RelationEdge> = edges.iter().collect();
    sorted.sort_by(|x, y| {
        third(x)
            .cmp(&third(y))
            .then((x.kind != "CUSTOMER").cmp(&(y.kind != "CUSTOMER")))
            .then(
                y.share_pct
                    .unwrap_or(f64::NEG_INFINITY)
                    .total_cmp(&x.share_pct.unwrap_or(f64::NEG_INFINITY)),
            )
            .then(x.name.cmp(&y.name))
    });
    let mut rows = Vec::new();
    for e in sorted.iter().copied().take(SHOWN) {
        let (grade, source, url) = relation_source(e);
        let key = format!(
            "{:08x}",
            tag(&format!("{}|{}|{}", e.source_id, e.kind, e.counterparty))
        );
        let id = |col: &str| {
            format!(
                "REL-{}-{}",
                key.to_ascii_uppercase(),
                col.to_ascii_uppercase()
            )
        };
        let label = if e.anonymous {
            format!("{} (이름 비공개)", e.name)
        } else if let Some(ticker) = &e.ticker {
            match e.resolved_by.as_deref() {
                // The listing met by the name without its legal and domain words, uniquely.
                Some("NORMALIZED_UNIQUE") => {
                    format!(
                        "{} ({ticker} · 법인·도메인 꼬리를 뗀 이름이 유일하게 일치)",
                        e.name
                    )
                }
                _ => format!("{} ({ticker})", e.name),
            }
        } else {
            e.name.clone()
        };
        let role = if e.kind == "CUSTOMER" {
            "고객"
        } else {
            "공급사"
        };
        let basis_words = |basis: &str| {
            if basis == "PURCHASES" {
                "매입"
            } else {
                "매출"
            }
        };
        let relation = match (e.source_id.as_str(), e.source_kind.as_deref(), &e.quote) {
            (s, Some(head), _) if s == stock_analysis::relations_kr::SOURCE_ID => {
                format!("{role} (표: {head})")
            }
            // One of a group whose share alone is tagged; the name from a sentence of the filing.
            (_, _, _) if e.group.is_some() => {
                let (count, share, basis) = e.group.clone().unwrap_or_default();
                format!(
                    "{role} — 상위 {count}곳 합계 {share}%({})의 하나, 개별 비중 미공시 · 이름: \u{201c}{}\u{201d} (같은 공시의 같은 비중 문장)",
                    basis_words(&basis),
                    e.naming_quote.as_deref().unwrap_or_default()
                )
            }
            // A tagged share without a name, named by a sentence of the same filing.
            (_, _, Some(quote)) if e.named_by.is_some() => format!(
                "{role} — \u{201c}{quote}\u{201d} · 이름: \u{201c}{}\u{201d} (같은 공시의 같은 비중 문장)",
                e.naming_quote.as_deref().unwrap_or_default()
            ),
            // The 10-K's own words, the stated value marked.
            (s, _, Some(quote)) if s == stock_analysis::customers_us::SOURCE_ID => {
                format!("{role} — \u{201c}{quote}\u{201d}")
            }
            (s, _, _) if s == crate::report::bundle::sources::SAMPOQ => {
                format!("{role} (Sampoq 제3자 추출)")
            }
            _ => role.to_owned(),
        };
        let relation_cell = b
            .text(
                id("relation"),
                "relations",
                format!("{label} 관계"),
                &relation,
                Unit::Text,
                grade,
                source.clone(),
                url.clone(),
                e.available_ns,
            )
            .ok_or_else(|| cause("NOT_COMPUTABLE", "관계"));
        let of = match e.share_basis.as_deref() {
            Some("REVENUE") => "매출 비중",
            Some("PURCHASES") => "매입 비중",
            _ => "비중",
        };
        let share_cell = match e.share_pct.filter(|v| v.is_finite()) {
            None if e.group.is_some() => {
                let (count, share, basis) = e.group.clone().unwrap_or_default();
                Err(cause(
                    "NOT_STATED",
                    format!(
                        "개별 비중 미공시 — 상위 {count}곳 합계 {share}%({}), 나누지 않음",
                        basis_words(&basis)
                    ),
                ))
            }
            Some(value) => b
                .number(Num {
                    id: id("share"),
                    input: "relations",
                    label: format!("{label} {of} (공시 그대로)"),
                    value,
                    unit: Unit::Pct,
                    decimals: 2,
                    grade,
                    source: source.clone(),
                    available_ns: e.available_ns,
                })
                .ok_or_else(|| cause("NOT_COMPUTABLE", of)),
            None => Err(cause(
                "NOT_STATED",
                match e.source_id.as_str() {
                    s if s == stock_analysis::relations_kr::SOURCE_ID => {
                        "공시가 이 거래처 하나의 비중을 적지 않음"
                    }
                    s if s == stock_analysis::customers_us::SOURCE_ID => {
                        "공시한 비중이 매출(고객) · 매입(공급사) 기준이 아님 (매출채권 비중 등 — 관계 칸의 원문)"
                    }
                    _ => "추출 데이터에 비중 없음",
                },
            )),
        };
        let stated_cell = b
            .text(
                id("stated_on"),
                "relations",
                format!("{label} 공시일"),
                &e.stated_on,
                Unit::Date,
                grade,
                source.clone(),
                url.clone(),
                e.available_ns,
            )
            .ok_or_else(|| cause("NOT_COMPUTABLE", "공시일"));
        rows.push(row(
            &key,
            &label,
            vec![relation_cell, share_cell, stated_cell],
        ));
    }
    // One line per source shown.
    let mut parts: Vec<String> = Vec::new();
    let first_of = |source: &str| edges.iter().find(|e| e.source_id == source);
    if let Some(e) = first_of(stock_analysis::relations_kr::SOURCE_ID) {
        parts.push(format!(
            "사업보고서 {} ({}) — 회사가 II. 사업의 내용(원재료 · 매출 및 수주상황) 표에 이름을 밝힌 거래처. \
             비중은 공시가 한 거래처에 한 값만 적었을 때 그대로, 상장사는 종목코드",
            e.filing, e.stated_on
        ));
    }
    if let Some(e) = first_of(stock_analysis::customers_us::SOURCE_ID) {
        parts.push(format!(
            "10-K {} ({}) — 회사가 고객 · 공급사 집중 공시(XBRL)에 적은 거래처, 공시 문장 그대로 (등급 A). \
             비중은 매출(고객) · 매입(공급사) 기준일 때만, 이름 없는 거래처는 공시의 표기(Customer A)로",
            e.filing, e.stated_on
        ));
    }
    if edges.iter().any(|e| e.named_by.is_some()) {
        parts.push(
            "태그된 비중에 이름이 없으면 같은 10-K 의 다른 문장이 같은 비중으로 이름을 댈 때만 그 이름 \
             (SAME_FILING_PERCENT_MATCH, 두 문장 모두 인용) · 상위 n곳 합계만 태그되면 이름마다 행, \
             합계 비중은 나누지 않음"
                .to_owned(),
        );
    }
    if let Some(e) = first_of(crate::report::bundle::sources::SAMPOQ) {
        let n = edges.iter().filter(|e| third(e)).count();
        parts.push(format!(
            "{} — 10-K {} ({}) 를 제3자가 언어 모델로 추출한 거래처 중 회사 공시에 없는 {n}곳 \
             (THIRD_PARTY_EXTRACTION, 품질 {}, 등급 B, 1차 공시와 대조 전, 비중 없음)",
            e.attribution.as_deref().unwrap_or("Sampoq"),
            e.filing,
            e.stated_on,
            e.quality
        ));
    }
    let mut note = parts.join(" · ");
    if sorted.len() > SHOWN {
        note.push_str(&format!(" · {}곳 중 {SHOWN}곳", sorted.len()));
    }
    b.ok("relations");
    b.table(table(
        "relations",
        "business",
        "주요 고객 · 공급사",
        &["relations"],
        vec![
            ("relation".into(), "관계 (고객 / 공급사)".into()),
            ("share".into(), "비중".into()),
            ("stated_on".into(), "공시일".into()),
        ],
        rows,
        Some(note),
    ));
}

#[cfg(test)]
mod tests {
    use super::{most_stated, view, view_prior};
    use crate::report::bundle::sources::SegmentFigure;

    /// 2025-12-31 (Date32).
    const END: i32 = 20_453;

    fn fig(member: &str, metric: &str, end: i32, value: f64) -> SegmentFigure {
        SegmentFigure {
            filing_id: "20260311000100".to_owned(),
            form: "사업보고서".to_owned(),
            fiscal_start: end - 364,
            fiscal_end: end,
            scope: "CONSOLIDATED".to_owned(),
            axis: "ifrs-full:SegmentsAxis".to_owned(),
            member: member.to_owned(),
            name: member.to_owned(),
            metric: metric.to_owned(),
            value,
            currency: Some("KRW".to_owned()),
            available_ns: 1,
        }
    }

    /// The members stating an operating profit are the table when two or more do (the note's
    /// second revenue list under other members is left out), largest first; the prior year is
    /// the same member's.
    #[test]
    fn the_view_prefers_the_members_with_an_operating_profit() {
        let figures = vec![
            fig("a:HomeMember", "ifrs-full:Revenue", END, 30.0),
            fig("a:MobileMember", "ifrs-full:Revenue", END, 50.0),
            fig("a:HomeMember", "dart:OperatingIncomeLoss", END, 3.0),
            fig("a:MobileMember", "dart:OperatingIncomeLoss", END, 5.0),
            fig("a:KoreaRevenueMember", "ifrs-full:Revenue", END, 70.0),
            fig("a:MobileMember", "ifrs-full:Revenue", END - 365, 40.0),
        ];
        let v = view(&figures).expect("a view");
        assert_eq!(v.revenue, "ifrs-full:Revenue");
        assert_eq!(v.profit, Some("dart:OperatingIncomeLoss"));
        let members: Vec<&str> = v.members.iter().map(|f| f.member.as_str()).collect();
        assert_eq!(members, ["a:MobileMember", "a:HomeMember"]);
        let before =
            view_prior(&figures, v.members[0], "a:MobileMember", v.revenue).expect("prior");
        assert_eq!(before.value, 40.0);
        assert!(view_prior(&figures, v.members[0], "a:HomeMember", v.revenue).is_none());
    }

    /// A 10-K: business segments before products and services; the revenue metric most members
    /// state; no operating profit stated is none.
    #[test]
    fn a_10k_shows_its_business_segments() {
        let revenue = "us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax";
        let mut figures = Vec::new();
        for (axis, member, metric) in [
            ("srt:ProductOrServiceAxis", "aapl:IPhoneMember", revenue),
            (
                "us-gaap:StatementBusinessSegmentsAxis",
                "aapl:AmericasSegmentMember",
                revenue,
            ),
            (
                "us-gaap:StatementBusinessSegmentsAxis",
                "aapl:EuropeSegmentMember",
                revenue,
            ),
            (
                "us-gaap:StatementBusinessSegmentsAxis",
                "aapl:EuropeSegmentMember",
                "us-gaap:Revenues",
            ),
        ] {
            let mut f = fig(member, metric, END, 1.0);
            f.axis = axis.to_owned();
            f.currency = Some("USD".to_owned());
            figures.push(f);
        }
        let v = view(&figures).expect("a view");
        assert!(
            v.members
                .iter()
                .all(|f| f.axis == "us-gaap:StatementBusinessSegmentsAxis")
        );
        assert_eq!(v.revenue, revenue);
        assert_eq!(v.members.len(), 2);
        assert_eq!(v.profit, None);
        assert_eq!(most_stated(&[], &["us-gaap:Revenues"]), None);
    }
}
