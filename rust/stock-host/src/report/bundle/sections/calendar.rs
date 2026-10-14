//! Section `calendar` (이벤트 달력): the dated events ahead (layout `calendar`) — the next
//! earnings date (US: the provider's schedule), the dividend key dates (the corporate-actions
//! ledger), and KR the depository's schedule (KSD: dividends, meetings, lockup releases, rights and
//! bonus issues, halts, listings — [`super::ksd`]). The KR earnings date (IR notices, the filing
//! pattern) is G7's next step; until then the table says it does not read it.

use stock_analysis::report::contract::{Cause, Grade, Unit};

use super::{doc_at, doc_path, ksd, num_of, str_of};
use crate::report::bundle::sources::Sources;
use crate::report::bundle::{Builder, cause, row, table};

/// Rows the calendar holds at most (the layout's keyed maximum).
const CALENDAR_MAX: usize = 20;

/// One row ahead: its key, its day, its date cell, and the words of the other cells.
struct Ahead {
    key: String,
    on: String,
    date: Result<String, Cause>,
    what: String,
    detail: String,
    basis: String,
    grade: Grade,
    source: String,
    at: i64,
}

pub(super) fn fill(b: &mut Builder, s: &Sources) {
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(s.as_of_ns).date_naive();
    let mut ahead: Vec<Ahead> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    // A dated text fact of this table (the earnings schedule's, the ledger's dividends).
    let dated =
        |b: &mut Builder, key: &str, on: &str, what: &str, grade: Grade, source: &str, at: i64| {
            b.text(
                format!("CAL-{}-DATE", key.to_ascii_uppercase()),
                "calendar",
                format!("{what} 날짜"),
                on,
                Unit::Date,
                grade,
                source.into(),
                None,
                at,
            )
            .ok_or_else(|| cause("NOT_STATED", format!("{what} 날짜 없음")))
        };
    if let Ok(doc) = &s.doc
        && let Some(upcoming) = doc_path(doc, &["upcoming_earnings"]).filter(|v| v.is_object())
    {
        let date = str_of(upcoming, "event_date");
        if !date.is_empty() && date >= today.to_string().as_str() {
            let mut detail = vec![str_of(upcoming, "hour").to_owned()];
            if let Some(eps) = num_of(upcoming, "eps_estimate") {
                detail.push(format!("EPS 추정 {eps}"));
            }
            if let Some(revenue) = num_of(upcoming, "revenue_estimate") {
                detail.push(format!("매출 추정 {revenue}"));
            }
            let key = format!("earnings-{date}");
            let source = "실적 일정 (저장 분석 upcoming_earnings)";
            ahead.push(Ahead {
                date: dated(b, &key, date, "실적 발표", Grade::B, source, doc_at(s)),
                key,
                on: date.to_owned(),
                what: "실적 발표".into(),
                detail: detail
                    .join(" · ")
                    .trim_matches(|c| c == ' ' || c == '·')
                    .to_owned(),
                basis: "예정 (Finnhub 실적 일정)".into(),
                grade: Grade::B,
                source: source.into(),
                at: doc_at(s),
            });
        }
    }
    let mut ledger_dividend_days = std::collections::BTreeSet::new();
    if let Ok(dividends) = &s.dividends {
        for d in dividends.events.iter().filter(|e| e.date >= today) {
            let on = d.date.to_string();
            let key = format!("dividend-{on}");
            let what = format!("배당 {}", dividends.basis.label());
            let source = "corporate_actions DIVIDEND";
            ledger_dividend_days.insert(on.clone());
            ahead.push(Ahead {
                date: dated(b, &key, &on, &what, Grade::A, source, s.as_of_ns),
                key,
                on,
                what,
                detail: format!("주당 {} {}", d.cash, d.currency),
                basis: "확정 (기업행동 원장)".into(),
                grade: Grade::A,
                source: source.into(),
                at: s.as_of_ns,
            });
        }
    }
    match ksd::schedule(b, s, today) {
        Ok(schedule) => {
            for item in schedule.dated {
                let on = item.on.to_string();
                // The ledger's dividend states the same key date once.
                if item.what == "배당 기준일" && ledger_dividend_days.contains(&on) {
                    continue;
                }
                ahead.push(Ahead {
                    key: format!("ksd-{}", item.key),
                    on,
                    date: item.date,
                    what: item.what,
                    detail: item.detail,
                    basis: "확정 (예탁원 일정)".into(),
                    grade: Grade::A,
                    source: "KIS 예탁원 일정 (events.v1 kis_ksd)".into(),
                    at: s.as_of_ns,
                });
            }
            for (key, why) in schedule.unreadable {
                notes.push(format!("예탁원 {key}: {}", why.detail));
            }
        }
        Err(c) if c.code == "NOT_REQUESTED" => {}
        Err(c) => notes.push(format!("예탁원 일정을 읽지 못함 — {}", c.detail)),
    }
    ahead.sort_by(|x, y| (&x.on, &x.key).cmp(&(&y.on, &y.key)));
    if ahead.len() > CALENDAR_MAX {
        notes.push(format!(
            "다가오는 일정 {}건 중 가까운 {CALENDAR_MAX}건",
            ahead.len()
        ));
        ahead.truncate(CALENDAR_MAX);
    }
    let rows: Vec<_> = ahead
        .into_iter()
        .map(|item| {
            let text = |b: &mut Builder, col: &str, value: &str| {
                b.text(
                    format!(
                        "CAL-{}-{}",
                        item.key.to_ascii_uppercase(),
                        col.to_ascii_uppercase()
                    ),
                    "calendar",
                    format!("{} {col}", item.what),
                    value,
                    Unit::Text,
                    item.grade,
                    item.source.clone(),
                    None,
                    item.at,
                )
                .ok_or_else(|| cause("NOT_STATED", format!("{} {col} 없음", item.what)))
            };
            let cells = vec![
                item.date.clone(),
                text(b, "event", &item.what),
                text(b, "detail", &item.detail),
                text(b, "basis", &item.basis),
            ];
            row(&item.key, &item.what, cells)
        })
        .collect();
    notes.insert(
        0,
        "아직 읽지 않는 일정: KR 실적 발표일(IR 공시·정기보고서 패턴) — G7 다음 단계".into(),
    );
    let note = notes.join(" · ");
    b.ok("calendar");
    let mut t = table(
        "calendar",
        "calendar",
        "이벤트 달력",
        &["calendar"],
        vec![
            ("date".into(), "날짜".into()),
            ("event".into(), "이벤트".into()),
            ("detail".into(), "내용".into()),
            ("basis".into(), "확정 / 추정".into()),
        ],
        rows,
        Some(note.clone()),
    );
    if t.rows.is_empty() {
        t.blank = Some(cause(
            "CALENDAR_SOURCES_PARTIAL",
            format!("다가오는 일정 없음 — {note}"),
        ));
    }
    b.table(t);
}
