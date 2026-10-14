//! Section `calendar` (이벤트 달력): the dated events ahead (layout `calendar`) — the next
//! earnings date, the dividend key dates. The KR earnings date (IR 공시), the AGMs, the lockup
//! releases and the convertible-from dates are read with G7 (KSD events, the dilution ledger);
//! until then the table says which classes it does not read yet.

use stock_analysis::report::contract::{Grade, Unit};

use super::{doc_at, doc_path, num_of, str_of};
use crate::report::bundle::sources::Sources;
use crate::report::bundle::{Builder, cause, row, table};

pub(super) fn fill(b: &mut Builder, s: &Sources) {
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(s.as_of_ns).date_naive();
    let mut rows = Vec::new();
    let mut event = |b: &mut Builder,
                     key: String,
                     date: &str,
                     what: &str,
                     detail: &str,
                     basis: &str,
                     grade: Grade,
                     source: &str,
                     at: i64| {
        let text = |b: &mut Builder, col: &str, value: &str, unit: Unit| {
            b.text(
                format!(
                    "CAL-{}-{}",
                    key.to_ascii_uppercase(),
                    col.to_ascii_uppercase()
                ),
                "calendar",
                format!("{what} {col}"),
                value,
                unit,
                grade,
                source.into(),
                None,
                at,
            )
            .ok_or_else(|| cause("NOT_STATED", format!("{what} {col} 없음")))
        };
        let cells = vec![
            text(b, "date", date, Unit::Date),
            text(b, "event", what, Unit::Text),
            text(b, "detail", detail, Unit::Text),
            text(b, "basis", basis, Unit::Text),
        ];
        rows.push(row(&key, what, cells));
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
            event(
                b,
                format!("earnings-{date}"),
                date,
                "실적 발표",
                detail.join(" · ").trim_matches(|c| c == ' ' || c == '·'),
                "예정 (Finnhub 실적 일정)",
                Grade::B,
                "실적 일정 (저장 분석 upcoming_earnings)",
                doc_at(s),
            );
        }
    }
    if let Ok(dividends) = &s.dividends {
        for d in dividends.events.iter().filter(|e| e.date >= today).take(4) {
            let date = d.date.to_string();
            event(
                b,
                format!("dividend-{date}"),
                &date,
                &format!("배당 {}", dividends.basis.label()),
                &format!("주당 {} {}", d.cash, d.currency),
                "확정 (기업행동 원장)",
                Grade::A,
                "corporate_actions DIVIDEND",
                s.as_of_ns,
            );
        }
    }
    let note = "아직 읽지 않는 일정: KR 실적 발표일(IR 공시)·주주총회·보호예수 해제(KSD)·전환 가능 시작일(희석 원장 N4) — G7";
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
        Some(note.into()),
    );
    if t.rows.is_empty() {
        t.blank = Some(cause(
            "CALENDAR_SOURCES_PARTIAL",
            format!("다가오는 일정 없음 — {note}"),
        ));
    }
    b.table(t);
}
