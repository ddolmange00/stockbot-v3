//! O-30e (lead 2026-11-04): whether a KR 주요사항보고서 회사합병결정 (`cmpMgDecsn`) or 주식교환·이전결정
//! (`stkExtrDecsn`) — DART DS005's structured detail, lake `events` `source=dart_ds005` — pays the filer's
//! own shareholders a fixed cash price a share: the KR twin of a US cash merger agreement
//! (`stock_strategy::disclosure::cash_merger_pending`). A share pinned to its deal price has nowhere to go,
//! so the runner keeps the name out of new entries.
//!
//! Narrowing only when sure ([`Reading`]):
//!
//! * the filer must be the side that disappears — the merger's 소멸회사 / 피합병법인, the exchange's
//!   완전자회사 — named in the detail's own words (`mg_mth`, `extr_pp`, `extr_rt`, …) and equal to the
//!   detail's `corp_name` once spelled alike ([`same_company`]); the surviving or parent side is
//!   [`Reading::NotCash`];
//! * the detail must state one cash figure a share (`1주당 … 원` beside `현금` or `교부금`) and no
//!   share ratio for those shareholders (a nonzero `A : B` other than `1 : 0`); cash beside a share ratio
//!   is a mix the price does not pin — [`Reading::Unjudged`] with why;
//! * anything the words do not decide is [`Reading::Unjudged`] with why — the runner logs it and marks
//!   nothing.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

/// What one decision's detail reads as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    /// The filer's shareholders are paid `won` a share in cash; `date` = the board's date
    /// (`bddd`, `YYYY-MM-DD`) when it reads.
    Cash {
        /// Whole won a share, digits only.
        won: String,
        /// The board's date.
        date: Option<String>,
    },
    /// Not a cash pay-out of the filer's shares (the filer survives or is the parent, or the price
    /// is shares) — nothing to mark.
    NotCash,
    /// The words do not decide it (why) — nothing is marked.
    Unjudged(String),
}

/// The DS005 merger decision.
pub const MERGER: &str = "cmpMgDecsn";
/// The DS005 share exchange / transfer decision.
pub const EXCHANGE: &str = "stkExtrDecsn";

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("pattern"))
}

/// `corp_name`-style spelling of a company: no `주식회사` / `(주)` / `㈜`, nothing in parentheses
/// (an English name), no spaces or punctuation.
pub fn spelled(name: &str) -> String {
    static PAREN: OnceLock<Regex> = OnceLock::new();
    let name = name
        .replace("주식회사", "")
        .replace("(주)", "")
        .replace('㈜', "");
    let name = re(&PAREN, r"\([^)]*\)").replace_all(&name, "");
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether two spellings name one company ([`spelled`]).
pub fn same_company(a: &str, b: &str) -> bool {
    let (a, b) = (spelled(a), spelled(b));
    !a.is_empty() && a == b
}

/// The side that disappears, as the detail's words name it, or `None`.
fn disappearing(kind: &str, text: &str) -> Option<String> {
    static MERGED: OnceLock<Regex> = OnceLock::new();
    static SUBSIDIARY: OnceLock<Regex> = OnceLock::new();
    static SUBSIDIARY_OF: OnceLock<Regex> = OnceLock::new();
    let take = |m: Option<regex::Captures<'_>>| {
        m.and_then(|c| c.get(1))
            .map(|g| g.as_str().trim().to_owned())
            .filter(|name| !name.is_empty())
    };
    if kind == MERGER {
        take(
            re(
                &MERGED,
                r"(?:소멸회사|소멸법인|피합병법인|피합병회사)\)?\s*[:：]\s*([^\n:：(]+)",
            )
            .captures(text),
        )
    } else {
        take(
            re(
                &SUBSIDIARY,
                r"(?:완전자회사가\s*되는\s*회사|완전자회사)\)?\s*[:：]\s*([^\n:：(]+)",
            )
            .captures(text),
        )
        .or_else(|| {
            take(re(&SUBSIDIARY_OF, r"([^\s,]+?)\s*(?:을|를)\s*완전자회사로").captures(text))
        })
    }
}

/// Every cash figure a share the words state (`1주당 금 15,000원` beside `현금` / `교부금`), digits only.
fn cash_figures(text: &str) -> Vec<String> {
    static CASH: OnceLock<Regex> = OnceLock::new();
    let mut out: Vec<String> = Vec::new();
    let pattern = re(
        &CASH,
        r"1주당\s*(?:금\s*)?(?:현금\s*)?([0-9]{1,3}(?:,[0-9]{3})+|[0-9]{2,9})\s*원",
    );
    for found in pattern.captures_iter(text) {
        let whole = found.get(0).expect("match");
        let from = text
            .char_indices()
            .map(|(at, _)| at)
            .filter(|at| *at <= whole.start())
            .rev()
            .nth(60)
            .unwrap_or(0);
        let to = text
            .char_indices()
            .map(|(at, _)| at)
            .find(|at| *at >= whole.end() && text[whole.end()..*at].chars().count() >= 30)
            .unwrap_or(text.len());
        let near = &text[from..to];
        if !(near.contains("현금") || near.contains("교부금")) {
            continue;
        }
        let won: String = found[1].chars().filter(char::is_ascii_digit).collect();
        if !out.contains(&won) {
            out.push(won);
        }
    }
    out
}

/// Whether a ratio field states shares for the disappearing side's holders: an `A : B` with `B`
/// not zero.
fn share_ratio(ratio: &str) -> bool {
    static RATIO: OnceLock<Regex> = OnceLock::new();
    re(&RATIO, r"([0-9][0-9.,]*)\s*[:：]\s*([0-9][0-9.,]*)")
        .captures_iter(ratio)
        .any(|c| c[2].chars().any(|d| d.is_ascii_digit() && d != '0'))
}

/// `2026년 01월 13일` → `2026-01-13`.
fn board_date(text: &str) -> Option<String> {
    static DATE: OnceLock<Regex> = OnceLock::new();
    let c = re(
        &DATE,
        r"([0-9]{4})\s*년\s*([0-9]{1,2})\s*월\s*([0-9]{1,2})\s*일",
    )
    .captures(text)?;
    let date = format!("{}-{:0>2}-{:0>2}", &c[1], &c[2], &c[3]);
    chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d")
        .ok()
        .map(|_| date)
}

/// The reading of one DS005 decision of `kind` ([`MERGER`] or [`EXCHANGE`]) from its `detail` row
/// (module doc).
pub fn read_decision(kind: &str, detail: &Value) -> Reading {
    if kind != MERGER && kind != EXCHANGE {
        return Reading::NotCash;
    }
    let row = match detail {
        Value::Array(rows) => rows.first(),
        Value::Object(_) => Some(detail),
        _ => None,
    };
    let Some(row) = row.and_then(Value::as_object) else {
        return Reading::Unjudged("DS005 상세 행 없음".to_owned());
    };
    let Some(filer) = row.get("corp_name").and_then(Value::as_str) else {
        return Reading::Unjudged("DS005 상세에 corp_name 없음".to_owned());
    };
    let text: String = row
        .values()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    let ratio_key = if kind == MERGER { "mg_rt" } else { "extr_rt" };
    let ratio = row
        .get(ratio_key)
        .and_then(Value::as_str)
        .unwrap_or_default();
    let cash = cash_figures(&text);
    let Some(side) = disappearing(kind, &text) else {
        return if cash.is_empty() {
            Reading::NotCash
        } else {
            Reading::Unjudged(format!(
                "현금 대가 문구는 있으나 {} 를 글에서 찾지 못함",
                if kind == MERGER {
                    "소멸회사"
                } else {
                    "완전자회사"
                }
            ))
        };
    };
    if !same_company(&side, filer) {
        return Reading::NotCash;
    }
    let only_cash = !share_ratio(ratio);
    match cash.as_slice() {
        [] => Reading::NotCash,
        [won] if only_cash => Reading::Cash {
            won: won.clone(),
            date: row.get("bddd").and_then(Value::as_str).and_then(board_date),
        },
        [_] => Reading::Unjudged(
            "현금 대가 문구와 주식 교환·합병 비율이 함께 — 현금만 지급인지 판별 불가".to_owned(),
        ),
        _ => Reading::Unjudged(format!(
            "1주당 현금 금액이 여럿({}) — 판별 불가",
            cash.join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The surviving side of a merger without new shares (에프에스티 2026-01-13, the lake's own row) is
    /// no cash pay-out of its holders; the parent of a stock exchange (세아홀딩스) neither.
    #[test]
    fn the_surviving_or_parent_side_is_not_marked() {
        let merger = json!([{
            "corp_name": "에프에스티",
            "bddd": "2026년 01월 13일",
            "mg_mth": "주식회사 에프에스티가 주식회사 아이엠디를 흡수합병\n- 합병회사(존속회사) : 주식회사 에프에스티 (코스닥 상장법인)\n- 피합병법인(소멸회사) : 주식회사 아이엠디 (주권비상장법인)",
            "mg_rt": "주식회사 에프에스티 : 주식회사 아이엠디 = 1 : 0",
        }]);
        assert_eq!(read_decision(MERGER, &merger), Reading::NotCash);
        let exchange = json!([{
            "corp_name": "세아홀딩스",
            "extr_pp": "(주)세아홀딩스는 자회사인 (주)세아특수강과의 중복상장 구조를 해소하고 (주)세아특수강을 완전자회사로 하는 주식의 포괄적 교환을 결정하였습니다.",
            "extr_rt": "(주)세아홀딩스 : (주)세아특수강 = 1:0.1348985",
        }]);
        assert_eq!(read_decision(EXCHANGE, &exchange), Reading::NotCash);
    }

    /// The disappearing side paid a fixed cash price a share and no shares is marked, with the board's
    /// date; cash beside a share ratio, two figures, or no side named are unjudged — nothing marked.
    #[test]
    fn the_disappearing_side_paid_cash_alone_is_marked_and_a_mix_is_unjudged() {
        let cash = json!([{
            "corp_name": "세아특수강",
            "bddd": "2026년 10월 30일",
            "extr_pp": "(주)세아홀딩스가 (주)세아특수강을 완전자회사로 하는 포괄적 주식교환",
            "extr_rt": "주식교환 대상 주주에게 신주를 발행하지 않고 교환대가로 1주당 금 15,000원의 현금(교부금)을 지급",
        }]);
        assert_eq!(
            read_decision(EXCHANGE, &cash),
            Reading::Cash {
                won: "15000".to_owned(),
                date: Some("2026-10-30".to_owned())
            }
        );
        let mixed = json!([{
            "corp_name": "세아특수강",
            "extr_pp": "(주)세아특수강을 완전자회사로 하는 포괄적 주식교환",
            "extr_rt": "(주)세아홀딩스 : (주)세아특수강 = 1:0.1348985, 단주는 1주당 15,000원의 현금으로 지급",
        }]);
        assert!(matches!(
            read_decision(EXCHANGE, &mixed),
            Reading::Unjudged(_)
        ));
        let two = json!([{
            "corp_name": "아이엠디",
            "mg_mth": "- 피합병법인(소멸회사) : 주식회사 아이엠디",
            "mg_rt": "합병교부금 1주당 12,000원 현금 지급(보통주), 우선주 1주당 9,000원 현금 지급",
        }]);
        assert!(matches!(read_decision(MERGER, &two), Reading::Unjudged(_)));
        let unnamed = json!([{
            "corp_name": "아이엠디",
            "mg_rt": "합병교부금으로 1주당 12,000원의 현금을 지급",
        }]);
        assert!(matches!(
            read_decision(MERGER, &unnamed),
            Reading::Unjudged(_)
        ));
        let merged_for_cash = json!([{
            "corp_name": "아이엠디",
            "bddd": "2026년 07월 29일",
            "mg_mth": "- 합병회사(존속회사) : 주식회사 에프에스티\n- 피합병법인(소멸회사) : 주식회사 아이엠디",
            "mg_rt": "합병신주를 발행하지 않고 합병교부금으로 1주당 12,000원의 현금을 지급",
        }]);
        assert_eq!(
            read_decision(MERGER, &merged_for_cash),
            Reading::Cash {
                won: "12000".to_owned(),
                date: Some("2026-07-29".to_owned())
            }
        );
        assert_eq!(read_decision("dvdDecsn", &cash), Reading::NotCash);
        assert!(same_company(
            "주식회사 아이엠디 (IMD Co., Ltd.)",
            "아이엠디"
        ));
    }
}
