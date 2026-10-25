//! The KR filings of the brief's event radar (`ui.event_radar.v1` `DISCLOSURE` items — F25
//! BRIEF-BE, 2026-10-25): the market-wide DART list `dart_filings.v1` (`stock-filings
//! dart-filings`, the analysis lake) over the last [`FEED_DAYS`] Seoul receipt days, read by the
//! materializer and re-decoded only when a month's generation moves.
//!
//! The retired Python watchlist collector's disclosures left the radar with it (c408342e1,
//! 2026-10-21); since then the radar carried ownership reports only. This reader puts the
//! listed companies' event filings back, read by the rules the instrument page already uses:
//!
//! * kept: a listed company's (`stock_code`) original filing (`!is_correction`), listed by the
//!   request instant (`available_at_ns`), whose kind
//!   (`stock_analysis::company_kr::disclosures::enrich` — the analysis disclosures section's
//!   reading) is not `ROUTINE` or `OWNERSHIP` (ownership reports come from `ingest_ownership`,
//!   already on the radar), nor `OTHER` unless it is a 주요사항보고서 (merger, split, asset
//!   transfer …, labelled 주요사항) — so 주요사항 · 실적 · 촉매 · 자본 · 운영 filings;
//! * tone 호재 · 악재 · 중립 = the disclosure kernel's severity sign
//!   (`stock_strategy::disclosure::classify` → `news_tone::Tone::of_severity`, the instrument
//!   page's rule for a DART title);
//! * importance from the kernel's risk level ([`importance_of`]): `CRITICAL` → `CRITICAL`,
//!   `RISK` → `HIGH`, `CAUTION` → `MEDIUM`, `INFO` none (호재 · 촉매 filings say so by their tone).
//!
//! # The list's own state (`sources.kr_disclosures`)
//!
//! A DART list row carries a receipt day, no instant. The window's `READ` rows say whether each
//! (day, class) was read: complete (`OK` · `EMPTY`), incomplete or failed with DART's or the
//! client's code. The source line counts them and names the failure in words, so an empty list
//! never looks like a calm day — on 2026-10-25 every read since the first run (10-19) was
//! `FAILED:DISCLOSURE_DART_STATEMENTS_TRANSPORT` and the list held no filing at all.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{Duration, NaiveDate};
use serde_json::{Value, json};
use stock_analysis::company_kr::disclosures::{
    KIND_OTHER, KIND_OWNERSHIP, KIND_ROUTINE, enrich, viewer_url,
};
use stock_analysis::dart_filings::{FilingRow, month_generation, months, read_month_held};
use stock_analysis::screen_sources::is_correction;

use super::blank;
use super::envelope::SourceFile;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;

/// Seoul receipt days the radar carries (today and the days before it).
pub const FEED_DAYS: i64 = 7;
/// The `sources` key of the list's state line.
pub const SOURCE_NAME: &str = "kr_disclosures";
/// The title of DART's major-event report family (kept even when no kind names it).
const MAJOR_REPORT: &str = "주요사항보고서";
/// The analysis lake below the repository root (`data/lake/analysis`).
const ANALYSIS_REL: &str = "data/lake/analysis";

/// One kept filing.
#[derive(Clone, Debug, PartialEq)]
pub struct KrFiled {
    /// DART's receipt number.
    pub receipt: String,
    /// The listed stock code.
    pub symbol: String,
    /// The company name DART lists.
    pub corp_name: Option<String>,
    /// The report title as DART writes it.
    pub title: String,
    /// The receipt day (Seoul).
    pub day: NaiveDate,
    /// The first read that listed it (UTC ns).
    pub available_at_ns: i64,
    /// `enrich`'s kind (`HARD` · `CAPITAL` · `CATALYST` · `EARNINGS` · `OPS`).
    pub kind: &'static str,
    /// Its words (위험 · 자본·희석 · 촉매 · 실적 · 운영·리스크).
    pub kind_label: String,
    /// The kernel category in words.
    pub category_label: String,
    /// The kernel's risk level (`CRITICAL` · `RISK` · `CAUTION` · `INFO`).
    pub risk_level: &'static str,
    /// The kernel's severity (its sign = 호재 · 악재 · 중립).
    pub severity: i16,
    /// `enrich`'s one-line summary of the title's own words.
    pub summary: String,
}

impl KrFiled {
    /// The viewer link of the receipt.
    pub fn url(&self) -> String {
        viewer_url(&self.receipt)
    }
}

/// The radar importance of a kernel risk level (module doc).
pub fn importance_of(risk_level: &str) -> Option<&'static str> {
    match risk_level {
        "CRITICAL" => Some("CRITICAL"),
        "RISK" => Some("HIGH"),
        "CAUTION" => Some("MEDIUM"),
        _ => None,
    }
}

/// A month's rows as read, at its generation.
type Held = (u64, Arc<Vec<FilingRow>>);

/// The reader the materializer keeps between ticks.
#[derive(Debug)]
pub struct KrFilings {
    analysis: PathBuf,
    held: BTreeMap<String, Held>,
    problem: Option<String>,
    probed: bool,
}

/// Seoul's date of `ns`.
fn seoul_day(ns: i64) -> NaiveDate {
    use stock_data::calendar::{local_datetime, market_tz};
    local_datetime(ns, market_tz(stock_domain::market::MarketId::Kr)).date_naive()
}

/// A failed read's code in words (the screen never shows the code itself).
fn failure_words(status: &str) -> String {
    let code = status.strip_prefix("FAILED:").unwrap_or(status);
    // DART's own status is stored as `DISCLOSURE_DART_STATUS{status=013}`.
    let code = code
        .strip_prefix("DISCLOSURE_DART_STATUS{status=")
        .and_then(|rest| rest.strip_suffix('}'))
        .unwrap_or(code);
    match code {
        "DISCLOSURE_DART_STATEMENTS_TRANSPORT" => "DART 통신 실패(응답을 받지 못함)".to_string(),
        "020" => "DART 일일 호출 한도 초과".to_string(),
        "800" => "DART 점검 중".to_string(),
        "010" | "011" | "012" => "DART 인증키 · 접근 거부".to_string(),
        _ if code.chars().all(|c| c.is_ascii_digit()) => format!("DART 응답 오류(상태 {code})"),
        _ => "목록 수집 실패(원인 코드는 기계 칸)".to_string(),
    }
}

impl KrFilings {
    /// A reader over `<repo_root>/data/lake/analysis`; nothing is read until [`KrFilings::refresh`].
    pub fn new(repo_root: &Path) -> KrFilings {
        KrFilings {
            analysis: repo_root.join(ANALYSIS_REL),
            held: BTreeMap::new(),
            problem: None,
            probed: false,
        }
    }

    /// The months of the window at `now_us`.
    fn window(now_us: i64) -> (NaiveDate, NaiveDate, Vec<String>) {
        let today = seoul_day(now_us.saturating_mul(1_000));
        let from = today - Duration::days(FEED_DAYS - 1);
        (from, today, months(from, today))
    }

    /// Reads each month of the window whose generation moved since the last read.
    pub fn refresh(&mut self, now_us: i64) {
        self.probed = true;
        let (_, _, labels) = Self::window(now_us);
        let mut problems = Vec::new();
        self.held.retain(|month, _| labels.contains(month));
        for month in &labels {
            match month_generation(&self.analysis, month) {
                Ok(None) => {
                    self.held.remove(month);
                }
                Ok(Some(current)) => {
                    if self.held.get(month).is_some_and(|(at, _)| *at == current) {
                        continue;
                    }
                    match read_month_held(&self.analysis, month) {
                        Ok((Some(generation), rows)) => {
                            self.held
                                .insert(month.clone(), (generation, Arc::new(rows)));
                        }
                        Ok((None, _)) => {
                            self.held.remove(month);
                        }
                        Err(error) => {
                            problems.push(format!("{month} 월 구획을 읽지 못함 — {error}"))
                        }
                    }
                }
                Err(error) => problems.push(format!("{month} 월 판을 읽지 못함 — {error}")),
            }
        }
        self.problem = (!problems.is_empty()).then(|| problems.join(" · "));
    }

    /// The `source.files[]` entry of the read.
    pub fn file(&self) -> SourceFile {
        let (status, blank_reason) = match (&self.problem, self.held.is_empty()) {
            (Some(problem), _) => (SourceStatus::Unreadable, Some(problem.clone())),
            (None, true) => (
                SourceStatus::Missing,
                Some(
                    "국장 공시 목록이 이 기간에 없음 — 공시 목록 수집 작업(dart-filings)이 쓰기 전"
                        .to_string(),
                ),
            ),
            (None, false) => (SourceStatus::Ok, None),
        };
        SourceFile {
            name: "kr_dart_filings",
            path: format!("{ANALYSIS_REL}/dart_filings/market=KR"),
            mtime: None,
            status,
            blank_reason,
        }
    }

    /// The kept filings of the window at `now_ns`, newest receipt day first (then receipt), and the
    /// list's state line (module doc).
    pub fn feed(&self, now_ns: i64) -> (Vec<KrFiled>, Value) {
        let (from, today, _) = Self::window(now_ns.div_euclid(1_000));
        let in_window = |row: &FilingRow| {
            stock_analysis::time::date_of(row.rcept_dt).filter(|day| *day >= from && *day <= today)
        };
        let mut kept = Vec::new();
        let mut filings_listed = 0_usize;
        // (day, class) → the read row's status.
        let mut reads: BTreeMap<(NaiveDate, String), String> = BTreeMap::new();
        let mut last_read_ns: Option<i64> = None;
        for (_, rows) in self.held.values() {
            for row in rows.iter() {
                let Some(day) = in_window(row) else {
                    continue;
                };
                if row.is_read() {
                    if row.collected_at_ns <= now_ns {
                        reads.insert(
                            (day, row.corp_cls.clone()),
                            row.status
                                .clone()
                                .unwrap_or_else(|| "상태 없음".to_string()),
                        );
                        last_read_ns = last_read_ns.max(Some(row.last_seen_ns));
                    }
                    continue;
                }
                if row.available_at_ns > now_ns {
                    continue;
                }
                filings_listed += 1;
                let (Some(symbol), Some(title), Some(receipt)) =
                    (&row.stock_code, &row.report_nm, &row.rcept_no)
                else {
                    continue;
                };
                if is_correction(title) {
                    continue;
                }
                let mut read = enrich(title, None);
                // A 주요사항보고서 (merger, split, asset transfer …) the kinds do not name is kept.
                let major = read.kind == KIND_OTHER && title.contains(MAJOR_REPORT);
                if [KIND_ROUTINE, KIND_OWNERSHIP].contains(&read.kind)
                    || (read.kind == KIND_OTHER && !major)
                {
                    continue;
                }
                if major {
                    read.kind_label = "주요사항".to_string();
                }
                kept.push(KrFiled {
                    receipt: receipt.clone(),
                    symbol: symbol.clone(),
                    corp_name: row.corp_name.clone(),
                    title: title.clone(),
                    day,
                    available_at_ns: row.available_at_ns,
                    kind: read.kind,
                    kind_label: read.kind_label,
                    category_label: read.category_label,
                    risk_level: read.risk_level,
                    severity: read.severity,
                    summary: read.summary_line,
                });
            }
        }
        kept.sort_by(|a, b| b.day.cmp(&a.day).then_with(|| b.receipt.cmp(&a.receipt)));
        let state = self.state(
            &reads,
            filings_listed,
            kept.len(),
            last_read_ns,
            from,
            today,
        );
        (kept, state)
    }

    /// The `sources.kr_disclosures` line (module doc).
    fn state(
        &self,
        reads: &BTreeMap<(NaiveDate, String), String>,
        listed: usize,
        kept: usize,
        last_read_ns: Option<i64>,
        from: NaiveDate,
        today: NaiveDate,
    ) -> Value {
        let as_of = last_read_ns
            .and_then(|ns| rfc3339_micros(ns.div_euclid(1_000)))
            .map_or(Value::Null, Value::String);
        if let Some(problem) = &self.problem {
            let mut state = json!({
                "status": "UNREADABLE", "health": "BROKEN", "error_code": "LAKE_READ",
                "as_of": as_of, "as_of_date": null, "as_of_basis": null,
                "blank_reason": format!("국장 공시 목록을 읽지 못함 — {problem}"),
            });
            blank::reason_nulls(&mut state, |_| {
                blank::error(
                    "국장 공시 목록을 읽지 못함",
                    "dart_filings.v1",
                    problem,
                    None,
                )
            });
            return state;
        }
        let complete = reads
            .values()
            .filter(|s| matches!(s.as_str(), "OK" | "EMPTY"))
            .count();
        let failed: Vec<(&NaiveDate, &String)> = reads
            .iter()
            .filter(|(_, s)| !matches!(s.as_str(), "OK" | "EMPTY"))
            .map(|((day, _), s)| (day, s))
            .collect();
        let window = format!("{} ~ {}", from.format("%m-%d"), today.format("%m-%d"));
        let (health, status, error_code, reason) = if !self.probed {
            (
                "PENDING",
                "NOT_READ",
                Value::Null,
                "아직 읽지 않음(첫 틱 전)".to_string(),
            )
        } else if reads.is_empty() && self.held.is_empty() {
            (
                "PENDING",
                "MISSING",
                Value::Null,
                format!(
                    "국장 공시 목록 {window} 읽기 기록 없음 — 공시 목록 수집 작업(매일 19:40)이 이 기간을 아직 읽지 않음"
                ),
            )
        } else if !failed.is_empty() {
            let first = failed.iter().map(|(d, _)| **d).min();
            let last = failed.iter().map(|(d, _)| **d).max();
            let mut words: Vec<String> = failed.iter().map(|(_, s)| failure_words(s)).collect();
            words.sort();
            words.dedup();
            let code = failed
                .iter()
                .map(|(_, s)| s.as_str())
                .max()
                .unwrap_or_default()
                .to_string();
            let span = match (first, last) {
                (Some(a), Some(b)) if a != b => {
                    format!("{} ~ {}", a.format("%m-%d"), b.format("%m-%d"))
                }
                (Some(a), _) => a.format("%m-%d").to_string(),
                _ => window.clone(),
            };
            (
                if complete == 0 { "BROKEN" } else { "PARTIAL" },
                "READ_FAILED",
                json!(code),
                format!(
                    "국장 공시 목록 읽기 {}건 중 {}건 실패({span}) — {} · 완료 {complete}건 · 목록 행 {listed}건, 화면 행 {kept}건",
                    reads.len(),
                    failed.len(),
                    words.join(" · ")
                ),
            )
        } else if kept == 0 {
            (
                "EMPTY",
                "OBSERVED",
                Value::Null,
                format!(
                    "{window} 공시 목록 {listed}건 중 주요사항 · 실적 · 촉매 공시 0건(정정 · 정기보고 · 지분 보고 제외)"
                ),
            )
        } else {
            (
                "LIVE",
                "OBSERVED",
                Value::Null,
                format!(
                    "{window} 공시 목록 {listed}건 중 {kept}건(정정 · 정기보고 · 지분 보고 제외)"
                ),
            )
        };
        let mut state = json!({
            "status": status,
            "health": health,
            "error_code": error_code,
            "as_of": as_of,
            "as_of_date": null,
            "as_of_basis": if last_read_ns.is_some() { json!("SECTION") } else { Value::Null },
            "blank_reason": reason,
        });
        blank::reason_nulls(&mut state, |key| match key {
            "error_code" => blank::not_applicable("읽기 실패 없음 — 오류 코드 없음"),
            "as_of_date" => blank::not_applicable(
                "읽은 시각이 일시(as_of)로 실림 — 날짜 칸은 날짜만 쓰는 구획용",
            ),
            _ => blank::not_ready(
                "이 기간 공시 목록 읽기 기록 없음 — 읽은 시각 없음",
                None,
                None,
                "",
            ),
        });
        state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-10-23 15:00 KST.
    const NOW_NS: i64 = 1_792_735_200_000_000_000;

    fn root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("brief-filings-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(ANALYSIS_REL)).unwrap();
        root
    }

    fn filed(receipt: &str, code: Option<&str>, title: &str) -> FilingRow {
        let mut entry = json!({"rcept_no": receipt, "corp_code": "00126380", "corp_name": "회사",
                               "corp_cls": "Y", "report_nm": title, "rcept_dt": "20261023"});
        if let Some(code) = code {
            entry["stock_code"] = json!(code);
        }
        stock_analysis::dart_filings::filing(
            &entry,
            NOW_NS - 3_600_000_000_000,
            NOW_NS - 3_600_000_000_000,
        )
        .unwrap()
    }

    #[test]
    fn event_filings_are_kept_and_routine_corrections_and_ownership_are_not() {
        let root = root("kept");
        let day = NaiveDate::from_ymd_opt(2026, 10, 23).unwrap();
        let at = NOW_NS - 3_600_000_000_000;
        let mut rows = vec![
            filed(
                "20261023000001",
                Some("005930"),
                "주요사항보고서(유상증자결정)",
            ),
            filed(
                "20261023000002",
                Some("005930"),
                "연결재무제표기준영업(잠정)실적(공정공시)",
            ),
            filed(
                "20261023000003",
                Some("005930"),
                "[기재정정]주요사항보고서(유상증자결정)",
            ),
            filed("20261023000004", Some("005930"), "분기보고서 (2026.09)"),
            filed(
                "20261023000005",
                Some("005930"),
                "주식등의대량보유상황보고서(일반)",
            ),
            filed("20261023000006", None, "주요사항보고서(유상증자결정)"),
            filed(
                "20261023000007",
                Some("000660"),
                "주요사항보고서(회사분할결정)",
            ),
            filed(
                "20261023000008",
                Some("000660"),
                "기업설명회(IR)개최(안내공시)",
            ),
        ];
        for class in ["Y", "K", "N"] {
            rows.push(stock_analysis::dart_filings::read_row(
                day,
                class,
                "OK",
                Some(6),
                Some(6),
                at,
                at,
            ));
        }
        stock_analysis::dart_filings::commit(&root.join(ANALYSIS_REL), rows).unwrap();
        let mut feed = KrFilings::new(&root);
        feed.refresh(NOW_NS / 1_000);
        let (kept, state) = feed.feed(NOW_NS);
        let receipts: Vec<&str> = kept.iter().map(|f| f.receipt.as_str()).collect();
        assert_eq!(
            receipts,
            ["20261023000007", "20261023000002", "20261023000001"]
        );
        assert_eq!(kept[0].kind_label, "주요사항");
        assert_eq!(kept[2].kind, "CAPITAL");
        assert_eq!(importance_of(kept[2].risk_level), Some("HIGH"));
        assert_eq!(kept[1].kind, "EARNINGS");
        assert_eq!(state["health"], "LIVE");
        assert!(
            state["blank_reason"]
                .as_str()
                .unwrap()
                .contains("8건 중 3건")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 2026-10-25: every read of the list failed on transport — said in words, never a calm empty.
    #[test]
    fn a_list_whose_reads_failed_says_so() {
        let root = root("failed");
        let at = NOW_NS - 3_600_000_000_000;
        let mut rows = Vec::new();
        for day in [22, 23] {
            let day = NaiveDate::from_ymd_opt(2026, 10, day).unwrap();
            for class in ["Y", "K", "N"] {
                rows.push(stock_analysis::dart_filings::read_row(
                    day,
                    class,
                    "FAILED:DISCLOSURE_DART_STATEMENTS_TRANSPORT",
                    Some(0),
                    None,
                    at,
                    at,
                ));
            }
        }
        stock_analysis::dart_filings::commit(&root.join(ANALYSIS_REL), rows).unwrap();
        let mut feed = KrFilings::new(&root);
        feed.refresh(NOW_NS / 1_000);
        let (kept, state) = feed.feed(NOW_NS);
        assert!(kept.is_empty());
        assert_eq!(state["health"], "BROKEN");
        assert_eq!(
            state["error_code"],
            "FAILED:DISCLOSURE_DART_STATEMENTS_TRANSPORT"
        );
        let text = state["blank_reason"].as_str().unwrap();
        assert!(text.contains("6건 중 6건 실패(10-22 ~ 10-23)"), "{text}");
        assert!(text.contains("DART 통신 실패"));
        assert!(!text.contains("DISCLOSURE_"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn importance_follows_the_kernel_risk_level() {
        assert_eq!(importance_of("CRITICAL"), Some("CRITICAL"));
        assert_eq!(importance_of("RISK"), Some("HIGH"));
        assert_eq!(importance_of("CAUTION"), Some("MEDIUM"));
        assert_eq!(importance_of("INFO"), None);
    }

    #[test]
    fn a_failed_read_says_what_failed_in_words() {
        assert_eq!(
            failure_words("FAILED:DISCLOSURE_DART_STATEMENTS_TRANSPORT"),
            "DART 통신 실패(응답을 받지 못함)"
        );
        assert_eq!(failure_words("FAILED:020"), "DART 일일 호출 한도 초과");
        assert_eq!(failure_words("FAILED:900"), "DART 응답 오류(상태 900)");
        // The form the collector stores (stock-filings dart_statements.rs / dart_company.rs).
        assert_eq!(
            failure_words("FAILED:DISCLOSURE_DART_STATUS{status=013}"),
            "DART 응답 오류(상태 013)"
        );
        assert_eq!(
            failure_words("FAILED:DISCLOSURE_DART_STATUS{status=011}"),
            "DART 인증키 · 접근 거부"
        );
        assert!(!failure_words("FAILED:SOMETHING_NEW").contains('_'));
    }
}
