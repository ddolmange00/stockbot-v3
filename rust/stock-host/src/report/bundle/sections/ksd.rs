//! The KSD corporate schedule as report facts (G7): the instrument's depository events ahead —
//! dividend dates, shareholder meetings, mandatory-deposit (lockup) releases, rights and bonus
//! issues, trading halts and listings (`events.v1` `source=kis_ksd`) — each scheduled date once,
//! under `KSD-<key>-<FIELD>` (input `calendar`), cited by the calendar, the lockups table and the
//! overhang's next release.

use chrono::NaiveDate;
use serde_json::{Map, Value};
use stock_analysis::report::contract::{Cause, Grade, Unit};

use crate::report::bundle::sources::{KsdEvent, Sources};
use crate::report::bundle::{Builder, Num, cause};

/// A scheduled date ahead.
pub(super) struct Scheduled {
    /// The calendar row's key.
    pub key: String,
    /// The day.
    pub on: NaiveDate,
    /// Its fact, or why none.
    pub date: Result<String, Cause>,
    /// The event, in words.
    pub what: String,
    /// What it is about, in words.
    pub detail: String,
}

/// A mandatory deposit's release ahead (the lockups table's row).
pub(super) struct Release {
    /// The row's key.
    pub key: String,
    /// The release day.
    pub on: NaiveDate,
    /// The release day's fact.
    pub released_on: Result<String, Cause>,
    /// Why the shares were deposited (the holder's kind).
    pub holder_kind: Result<String, Cause>,
    /// The deposited shares.
    pub shares: Result<String, Cause>,
    /// Their share of the listed shares.
    pub share_of_listed: Result<String, Cause>,
}

/// The schedule ahead, and the dates the source states unreadably.
pub(super) struct Schedule {
    /// The dated events ahead, oldest first.
    pub dated: Vec<Scheduled>,
    /// The deposit releases ahead, oldest first.
    pub releases: Vec<Release>,
    /// `(key, cause)` of each date that does not parse.
    pub unreadable: Vec<(String, Cause)>,
}

/// A KSD day as published — `YYYYMMDD`, `YYYY/MM/DD`, `YYYY-MM-DD`, a leading `0` pad tolerated
/// (`020261116`).
fn parse_day(text: &str) -> Option<NaiveDate> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    let digits = match digits.len() {
        9 if digits.starts_with('0') => &digits[1..],
        8 => &digits[..],
        _ => return None,
    };
    NaiveDate::parse_from_str(digits, "%Y%m%d").ok()
}

/// A field's span: `Ok(None)` when empty, a day `(d, Some(d))`, a range `A ~ B` `(A, Some(B))`, an
/// open range `A ~` `(A, None)`; a text that does not parse is unreadable.
fn span(
    row: &Map<String, Value>,
    field: &str,
) -> Result<Option<(NaiveDate, Option<NaiveDate>)>, Cause> {
    let text = row
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if text.is_empty() {
        return Ok(None);
    }
    let unreadable = || cause("KSD_DATE_UNREADABLE", format!("{field} {text:?}"));
    let (head, tail) = match text.split_once('~') {
        Some((head, tail)) => (head.trim(), Some(tail.trim())),
        None => (text, None),
    };
    let start = parse_day(head).ok_or_else(unreadable)?;
    let end = match tail {
        None => Some(start),
        Some("") => None,
        Some(tail) => Some(parse_day(tail).ok_or_else(unreadable)?),
    };
    Ok(Some((start, end)))
}

/// What each KSD kind schedules: `(field, the event)`; a range field's start, a deposit's end.
fn scheduled_fields(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind {
        "dividend" => &[
            ("record_date", "배당 기준일"),
            ("divi_pay_dt", "배당 지급일"),
        ],
        "sharehld-meet" => &[
            ("gen_meet_dt", "주주총회"),
            ("record_date", "주주총회 기준일"),
        ],
        "paidin-capin" => &[
            ("record_date", "유상증자 기준일"),
            ("sub_term", "유상증자 청약"),
            ("list_date", "유상증자 신주 상장"),
        ],
        "bonus-issue" => &[
            ("record_date", "무상증자 기준일"),
            ("list_date", "무상증자 신주 상장"),
        ],
        "rev-split" => &[
            ("td_stop_dt", "액면변경 매매정지"),
            ("list_dt", "액면변경 재상장"),
        ],
        "cap-dcrs" => &[("td_stop_dt", "감자 매매정지"), ("list_dt", "감자 재상장")],
        "merger-split" => &[
            ("td_stop_dt", "합병·분할 매매정지"),
            ("list_dt", "합병·분할 신주 상장"),
        ],
        "purreq" => &[
            ("buy_req_rcpt_term", "주식매수청구 접수"),
            ("buy_amt_pay_dt", "주식매수대금 지급"),
        ],
        "list-info" => &[("list_dt", "상장")],
        "pub-offer" => &[
            ("subscr_dt", "공모 청약"),
            ("pay_dt", "공모 납입"),
            ("list_dt", "공모주 상장"),
        ],
        "mand-deposit" => &[("depo_date", "의무보호예수 해제")],
        _ => &[],
    }
}

fn text<'a>(row: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    row.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

/// A KSD number as text: its padding and leading zeros gone (`000000008924` → `8924`).
fn plain(value: &str) -> String {
    let trimmed = value.trim().trim_start_matches('0');
    if trimmed.is_empty() || trimmed.starts_with('.') {
        format!("0{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

fn number(row: &Map<String, Value>, key: &str) -> Option<f64> {
    text(row, key).and_then(|v| plain(v).parse::<f64>().ok())
}

/// What an event is about, in the source's words.
fn detail(event: &KsdEvent) -> String {
    let row = &event.row;
    let t = |key: &str| text(row, key);
    let parts: Vec<String> = match event.kind.as_str() {
        "dividend" => vec![
            t("divi_kind").map(|k| format!("{k} 배당")),
            number(row, "per_sto_divi_amt")
                .filter(|a| *a > 0.0)
                .map(|a| format!("주당 {a}원")),
            number(row, "divi_rate")
                .filter(|r| *r > 0.0)
                .map(|r| format!("시가배당률 {r}%")),
            t("stk_kind").map(|k| format!("{k}주")),
        ],
        "sharehld-meet" => vec![
            t("gen_meet_type").map(str::to_owned),
            t("agenda").map(str::to_owned),
        ],
        "mand-deposit" => vec![
            t("depo_reason").map(str::to_owned),
            t("stk_qty").map(|q| format!("{}주", plain(q))),
            t("tot_issue_qty_per_rate").map(|r| format!("발행주식의 {r}%")),
            t("depo_date").map(|d| format!("예치 {d}")),
        ],
        "paidin-capin" => vec![
            t("issue_stk_qty").map(|q| format!("신주 {}주", plain(q))),
            number(row, "fix_price")
                .filter(|p| *p > 0.0)
                .map(|p| format!("확정 발행가 {p}원")),
            t("sub_term").map(|s| format!("청약 {s}")),
        ],
        "bonus-issue" => vec![
            t("fix_rate").map(|r| format!("배정 {r}%")),
            t("issue_stk_qty").map(|q| format!("신주 {}주", plain(q))),
        ],
        "rev-split" => vec![
            t("inter_bf_face_amt")
                .zip(t("inter_af_face_amt"))
                .map(|(bf, af)| format!("액면 {}원 → {}원", plain(bf), plain(af))),
        ],
        "cap-dcrs" => vec![
            t("reduce_cap_type").map(str::to_owned),
            t("reduce_cap_rate").map(|r| format!("비율 {r}")),
        ],
        "merger-split" => vec![
            t("merge_type").map(str::to_owned),
            t("opp_cust_nm").map(|n| format!("상대 {n}")),
            t("merge_rate").map(|r| format!("비율 {r}")),
        ],
        "purreq" => vec![t("buy_req_price").map(|p| format!("매수 청구가 {}원", plain(p)))],
        "list-info" => vec![
            t("issue_type").map(str::to_owned),
            t("issue_stk_qty").map(|q| format!("{}주", plain(q))),
        ],
        "pub-offer" => vec![
            t("fix_subscr_pri").map(|p| format!("공모가 {}원", plain(p))),
            t("lead_mgr").map(|m| format!("주관 {m}")),
        ],
        _ => Vec::new(),
    }
    .into_iter()
    .flatten()
    .collect();
    if parts.is_empty() {
        event.kind_ko.clone()
    } else {
        parts.join(" · ")
    }
}

/// A fact made once: the id when the bundle has it (an earlier section made it), else made by
/// `make`.
fn once(
    b: &mut Builder,
    id: String,
    make: impl FnOnce(&mut Builder, String) -> Option<String>,
) -> Result<String, Cause> {
    if b.ids.contains(&id) {
        return Ok(id);
    }
    make(b, id.clone()).ok_or_else(|| cause("NOT_COMPUTABLE", id))
}

fn source_of(event: &KsdEvent) -> String {
    format!("예탁원 {} (KIS 예탁원 일정)", event.kind_ko)
}

/// The instrument's KSD schedule from `today` on, its facts made once (module doc).
pub(super) fn schedule(b: &mut Builder, s: &Sources, today: NaiveDate) -> Result<Schedule, Cause> {
    let events = s.ksd.as_ref().map_err(Clone::clone)?;
    let mut out = Schedule {
        dated: Vec::new(),
        releases: Vec::new(),
        unreadable: Vec::new(),
    };
    for event in events {
        let row = &event.row;
        let about = detail(event);
        for (field, what) in scheduled_fields(&event.kind) {
            let key = format!("{}-{field}", event.key);
            let on = match span(row, field) {
                Ok(Some((start, end))) => {
                    if event.kind == "mand-deposit" {
                        end
                    } else {
                        Some(start)
                    }
                }
                Ok(None) => None,
                Err(c) => {
                    out.unreadable.push((key, c));
                    continue;
                }
            };
            let Some(on) = on.filter(|day| *day >= today) else {
                continue;
            };
            let what = match (event.kind.as_str(), text(row, "gen_meet_type")) {
                ("sharehld-meet", Some(kind)) if *field == "gen_meet_dt" => kind.to_owned(),
                _ => (*what).to_owned(),
            };
            let id = format!("KSD-{}", key.to_ascii_uppercase());
            let date = once(b, id, |b, id| {
                b.text(
                    id,
                    "calendar",
                    format!("{what} ({})", event.kind_ko),
                    &on.to_string(),
                    Unit::Date,
                    Grade::A,
                    source_of(event),
                    None,
                    event.available_ns,
                )
            });
            if event.kind == "mand-deposit" {
                let fact = |b: &mut Builder,
                            col: &str,
                            label: &str,
                            value: Option<f64>,
                            unit: Unit,
                            d: u32| {
                    let id = format!("KSD-{}-{col}", event.key.to_ascii_uppercase());
                    match value {
                        Some(v) => once(b, id, |b, id| {
                            b.number(Num {
                                id,
                                input: "calendar",
                                label: format!("의무예치 {label}"),
                                value: v,
                                unit,
                                decimals: d,
                                grade: Grade::A,
                                source: source_of(event),
                                available_ns: event.available_ns,
                            })
                        }),
                        None => Err(cause("NOT_STATED", format!("예탁원 일정에 {label} 없음"))),
                    }
                };
                let shares = fact(
                    b,
                    "SHARES",
                    "주식 수",
                    number(row, "stk_qty"),
                    Unit::Shares,
                    0,
                );
                let share_of_listed = fact(
                    b,
                    "SHARE_PCT",
                    "발행주식 대비",
                    number(row, "tot_issue_qty_per_rate"),
                    Unit::Pct,
                    2,
                );
                let holder_kind = match text(row, "depo_reason") {
                    Some(reason) => {
                        let id = format!("KSD-{}-REASON", event.key.to_ascii_uppercase());
                        once(b, id, |b, id| {
                            b.text(
                                id,
                                "calendar",
                                "의무예치 사유".into(),
                                reason,
                                Unit::Text,
                                Grade::A,
                                source_of(event),
                                None,
                                event.available_ns,
                            )
                        })
                    }
                    None => Err(cause("NOT_STATED", "예탁원 일정에 예치 사유 없음")),
                };
                out.releases.push(Release {
                    key: event.key.clone(),
                    on,
                    released_on: date.clone(),
                    holder_kind,
                    shares,
                    share_of_listed,
                });
            }
            out.dated.push(Scheduled {
                key,
                on,
                date,
                what,
                detail: about.clone(),
            });
        }
    }
    out.dated
        .sort_by(|x, y| (x.on, &x.key).cmp(&(y.on, &y.key)));
    out.releases
        .sort_by(|x, y| (x.on, &x.key).cmp(&(y.on, &y.key)));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pairs: &[(&str, &str)]) -> Map<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), Value::from(*v)))
            .collect()
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("day")
    }

    /// Every date shape the 2026-10-14 probe of `kis_ksd` showed.
    #[test]
    fn every_published_date_shape_reads_and_an_odd_one_says_so() {
        let r = row(&[
            ("record_date", "20261109"),
            ("gen_meet_dt", "2026/11/12"),
            ("depo_date", "2026/09/29 ~ 2026/10/29"),
            ("td_stop_dt", "2026/09/23 ~"),
            ("buy_req_rcpt_term", "020261116"),
            ("list_dt", ""),
            ("pay_dt", "2026-09-21"),
            ("odd", "26/11/09"),
        ]);
        assert_eq!(
            span(&r, "record_date").unwrap(),
            Some((day(2026, 11, 9), Some(day(2026, 11, 9))))
        );
        assert_eq!(
            span(&r, "gen_meet_dt").unwrap(),
            Some((day(2026, 11, 12), Some(day(2026, 11, 12))))
        );
        assert_eq!(
            span(&r, "depo_date").unwrap(),
            Some((day(2026, 9, 29), Some(day(2026, 10, 29))))
        );
        assert_eq!(
            span(&r, "td_stop_dt").unwrap(),
            Some((day(2026, 9, 23), None))
        );
        assert_eq!(
            span(&r, "buy_req_rcpt_term").unwrap().map(|s| s.0),
            Some(day(2026, 11, 16))
        );
        assert_eq!(span(&r, "list_dt").unwrap(), None);
        assert_eq!(
            span(&r, "pay_dt").unwrap().map(|s| s.0),
            Some(day(2026, 9, 21))
        );
        assert_eq!(span(&r, "odd").unwrap_err().code, "KSD_DATE_UNREADABLE");
    }

    #[test]
    fn a_detail_reads_the_source_words_and_drops_the_padding() {
        let event = KsdEvent {
            key: "mand-deposit-abc".into(),
            kind: "mand-deposit".into(),
            kind_ko: "의무예치".into(),
            row: row(&[
                ("depo_reason", "벤처금융"),
                ("stk_qty", "      146888"),
                ("tot_issue_qty_per_rate", "74.77"),
                ("depo_date", "2026/09/29 ~ 2026/10/29"),
            ]),
            available_ns: 1,
        };
        assert_eq!(
            detail(&event),
            "벤처금융 · 146888주 · 발행주식의 74.77% · 예치 2026/09/29 ~ 2026/10/29"
        );
        assert_eq!(plain("000000008924"), "8924");
        assert_eq!(plain("0.00"), "0.00");
    }
}
