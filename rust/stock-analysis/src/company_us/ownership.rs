//! `institutional_ownership` — the SEC Form 13F snapshot of the analysis lake
//! ([`crate::sec_13f::ownership`]) for the CUSIP the fails-to-deliver files print beside the
//! ticker ([`crate::sec_ftd::symbol_balances`]), else the one CUSIP of the structured Schedule
//! 13D/G whose subject is the company (`sec_schedule13.v1`) — the Python
//! `institutional_ownership_loader` (PUB:1138-1188) with both its links.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::py_compat::PyValue;
use crate::sec_13f::ownership;
use crate::sec_ftd::symbol_balances;

use super::{Evidence, Fail, Loaded, Outcome, Request};

/// The evidence source.
pub const SOURCE: &str = "sec_form13f_bulk";
/// The fails-to-deliver look-back of the CUSIP link (days).
pub const FTD_LOOKBACK_DAYS: i32 = 365;

/// The note of every 13F section (the Python's).
pub const NOTE: &str = "분기 보고 보유량이며 매매 유량이 아님; SEC as-filed value 품질 경고 적용";

fn withheld_note(periods: &[String]) -> Option<String> {
    (!periods.is_empty()).then(|| {
        format!(
            "13F 분기 {} 미집계 — lake 의 13F 데이터셋 창이 그 분기의 제출 기한(분기말+1~45일)을 다 덮지 \
             않음(sec_13f_filings.v1 — stock-filings sec-13f)",
            periods.join(", ")
        )
    })
}

/// The section of `request` (module doc); `holder_cusips` = the CUSIPs of the structured Schedule
/// 13D/G whose subject is the company ([`crate::sec_schedule13::subject_cusips`]) — the second link,
/// taken when the fails-to-deliver files name none and exactly one is stated.
pub fn institutional(
    lakes: super::Lakes<'_>,
    request: &Request,
    holder_cusips: &BTreeSet<String>,
) -> Outcome {
    let ftd = symbol_balances(
        lakes.analysis,
        &request.symbol,
        request.cutoff_ns,
        FTD_LOOKBACK_DAYS,
        1,
    );
    let (ftd_link, ftd_reason) = match &ftd {
        Ok(Some(read)) => match &read.cusip {
            Some(found) => (
                Some((
                    found.cusip.clone(),
                    format!(
                        "CUSIP {} = SEC FTD 티커 표기({} 결제분){}",
                        found.cusip,
                        found.settlement_date,
                        if found.earlier_cusips.is_empty() {
                            String::new()
                        } else {
                            format!(
                                " · 이전 CUSIP {} 은 쓰지 않음",
                                found.earlier_cusips.join(", ")
                            )
                        }
                    ),
                    Some(read.revision.clone()),
                )),
                "",
            ),
            None => (None, "SEC FTD 최근 1년에 이 티커 행 없음"),
        },
        Ok(None) => (
            None,
            "컷오프까지 공개된 SEC FTD 반월 파일이 lake 에 없음(sec_ftd_balances.v1 — stock-filings sec-ftd)",
        ),
        Err(_) => (None, "SEC FTD lake 를 읽지 못함(sec_ftd_balances.v1)"),
    };
    let (link_cusip, link, link_member) = match ftd_link {
        Some(link) => link,
        None if holder_cusips.len() == 1 => {
            let cusip = holder_cusips.iter().next().cloned().unwrap_or_default();
            let link = format!("CUSIP {cusip} = 이 회사가 대상인 Schedule 13D/G");
            (cusip, link, None)
        }
        None => {
            return Err(Fail::Unavailable(format!(
                "13F 를 종목에 연결할 CUSIP 없음 — {ftd_reason}; 이 회사가 대상인 PIT 이전 structured \
                 Schedule 13D/G 의 CUSIP {}개(하나여야 함).",
                holder_cusips.len()
            )));
        }
    };
    let read = ownership(lakes.analysis, &link_cusip, request.cutoff_ns)?;
    let withheld = withheld_note(&read.withheld_periods);
    let Some(snapshot) = read.snapshot else {
        let why = withheld.unwrap_or_else(|| {
            if read.windows.is_empty() {
                "lake 에 컷오프 이전 13F 데이터셋 창이 없음(sec_13f_filings.v1 — stock-filings sec-13f)"
                    .to_string()
            } else {
                format!(
                    "컷오프까지 집계된 분기의 13F 보고에 이 CUSIP 보유 없음(창 {})",
                    read.windows
                        .iter()
                        .map(|w| w.window.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        });
        return Err(Fail::Unavailable(format!(
            "CUSIP {link_cusip} 의 13F 집계 없음 — {why} ({link})."
        )));
    };
    let report_day = crate::time::parse_date(&snapshot.report_period).ok();
    let gap_days = report_day.map_or(i32::MAX, |d| request.et_day() - d);
    let mut members = vec![snapshot.source_revision.clone()];
    if let Some(member) = link_member {
        members.push(member);
    }
    let evidence = Evidence::usable(
        "institutional_ownership",
        SOURCE,
        snapshot.source_revision.clone(),
        members,
        &request.pit_cutoff,
        gap_days > 180,
        Some(1.0),
        Some(format!(
            "{NOTE}; {link}{}",
            withheld.map(|w| format!("; {w}")).unwrap_or_default()
        )),
    );
    let value: Value = serde_json::to_value(&snapshot)
        .map_err(|_| Fail::Broken("SnapshotEncoding".to_string()))?;
    Ok(Loaded {
        evidence,
        payload: PyValue::from(&value),
    })
}
