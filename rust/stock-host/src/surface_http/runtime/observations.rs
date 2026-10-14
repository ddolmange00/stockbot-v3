//! `ui.runtime_observations.v1` — what the Shadow runner saw on its ticks and keeps nowhere
//! else (`runner_observations.v1`, written by [`crate::runner_observations`]; desk <-> runner
//! parity 4): `GET /api/v1/runtime/observations?market=KR|US[&days=N]`, read on request
//! (`source.kind = RUNTIME`).
//!
//! Reads the files of the newest `days` file days (default [`DEFAULT_DAYS`], at most
//! [`MAX_DAYS`]) under every `--runtime-state` directory and answers for one market:
//!
//! * `session` — the newest session date among the market's rows;
//! * `now` — the management's current sets (`ADD_BLOCK`, `ESCALATION`): the newest written
//!   set, filtered to the market — empty when that set is the `NONE` row, `null` when no set
//!   was written in the window (unknown, never "none"); and the newest row per item of the
//!   event kinds within `session` (exclusions, skipped drafts), the newest file day's account
//!   notes (`accounts`: any broker account's, paper or live) and producer refusals, the KR floors;
//! * `recent` — the newest [`RECENT`] rows of the market, newest first (the gate preview's
//!   rows are `ui.runtime_gates.v1`'s, [`super::gates`]);
//! * `recorder` — the newest `RECORDER` row: write failures since the writer started;
//! * `read` — files read, partial last messages ignored and counted (`truncated`),
//!   unreadable files named.
//!
//! Rows without a market (a producer refusal, an account note, the recorder's own) reach both
//! markets' answers. Every value is the runner's own row — nothing here judges a gate,
//! scores or ranks.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use super::{Answer, Refused, at_ns, check_market, named};
use crate::legacy_import::SourceStatus;
use crate::runner_observations::{self, DIR, FileRead, Observation, PREVIEW_KIND, SET_KINDS};
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;

/// `ui.runtime_observations.v1`.
pub const RUNTIME_OBSERVATIONS: &str = "ui.runtime_observations.v1";
/// File days read when `days` is absent.
pub const DEFAULT_DAYS: usize = 2;
/// The most file days one request reads.
pub const MAX_DAYS: usize = 30;
/// Rows in `recent`.
pub const RECENT: usize = 200;

/// `days=` → how many file days to read.
fn days_of(days: Option<&str>) -> Result<usize, Refused> {
    match days {
        None => Ok(DEFAULT_DAYS),
        Some(text) => match text.parse::<usize>() {
            Ok(n) if (1..=MAX_DAYS).contains(&n) => Ok(n),
            _ => Err(Refused::Invalid(
                "INVALID_DAYS",
                format!("days 는 1–{MAX_DAYS}"),
            )),
        },
    }
}

/// The answer for `market` (`KR` · `US`).
pub fn observations(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    days: Option<&str>,
) -> Answer {
    let market = check_market(market)?;
    let days = days_of(days)?;
    if !config.configured() {
        return Ok((
            blank(market, "러너 상태 디렉터리가 설정되지 않음"),
            vec![unconfigured()],
        ));
    }
    let Read {
        rows,
        files,
        count,
        truncated,
        unreadable,
    } = read(config, days);
    let data = answer(market, &rows, names, count, truncated, unreadable);
    Ok((data, files))
}

/// The source file of a surface run without `--runtime-state`.
pub(super) fn unconfigured() -> SourceFile {
    SourceFile {
        name: "runner_observations",
        path: DIR.to_string(),
        mtime: None,
        status: SourceStatus::Missing,
        blank_reason: Some("stock-surface serve 에 --runtime-state 없음".to_string()),
    }
}

/// What [`read`] read.
pub(super) struct Read {
    /// Every row of the files read, by instant (a file's own order kept within one).
    pub(super) rows: Vec<Observation>,
    /// One source file per state directory.
    pub(super) files: Vec<SourceFile>,
    /// Files read.
    pub(super) count: usize,
    /// Partial last messages ignored.
    pub(super) truncated: usize,
    /// Files that could not be read, and why.
    pub(super) unreadable: Vec<Value>,
}

/// The rows of the newest `days` file days under every `--runtime-state` directory.
pub(super) fn read(config: &super::RuntimeConfig, days: usize) -> Read {
    let mut files = Vec::new();
    let mut rows: Vec<Observation> = Vec::new();
    let mut read_count = 0_usize;
    let mut truncated = 0_usize;
    let mut unreadable = Vec::new();
    for state_dir in &config.state_dirs {
        let dir = state_dir.join(DIR);
        let listed = runner_observations::list_files(&dir);
        let mut dates: Vec<_> = listed.iter().map(|(date, _)| *date).collect();
        dates.dedup();
        let keep = dates.iter().rev().take(days).copied().collect::<Vec<_>>();
        let mut newest_mtime: Option<std::time::SystemTime> = None;
        for (_, path) in listed.iter().filter(|(date, _)| keep.contains(date)) {
            read_count += 1;
            if let Ok(modified) = std::fs::metadata(path).and_then(|meta| meta.modified()) {
                newest_mtime = Some(newest_mtime.map_or(modified, |held| held.max(modified)));
            }
            let FileRead {
                rows: file_rows,
                truncated: cut,
                unreadable: why,
            } = runner_observations::read_file(path);
            truncated += cut;
            if let Some(why) = why {
                unreadable.push(json!({"file": file_name(path), "reason": why}));
            }
            rows.extend(file_rows);
        }
        files.push(SourceFile {
            name: "runner_observations",
            path: dir.display().to_string(),
            mtime: newest_mtime.and_then(system_time_text),
            status: if listed.is_empty() {
                SourceStatus::Missing
            } else {
                SourceStatus::Ok
            },
            blank_reason: listed.is_empty().then(|| {
                "러너 관측 기록 파일 없음 — 기록기가 아직 쓰지 않았거나 이 러너가 아님".to_string()
            }),
        });
    }
    rows.sort_by_key(|row| row.at_ns);
    Read {
        rows,
        files,
        count: read_count,
        truncated,
        unreadable,
    }
}

/// The newest `RECORDER` row: the writer's failures since it started, or `null`.
pub(super) fn recorder(rows: &[Observation]) -> Value {
    rows.iter()
        .rev()
        .find(|r| r.kind == "RECORDER")
        .map_or(Value::Null, |row| {
            let counts = row
                .detail
                .as_deref()
                .and_then(|text| serde_json::from_str::<Value>(text).ok())
                .unwrap_or(Value::Null);
            json!({"at": at_ns(row.at_ns), "counts": counts})
        })
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

fn system_time_text(at: std::time::SystemTime) -> Option<String> {
    let ns = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    at_ns(i64::try_from(ns).ok()?)
}

fn blank(market: &str, why: &str) -> Value {
    json!({
        "market": market,
        "session": null,
        "now": null,
        "recent": [],
        "recorder": null,
        "read": {"files": 0, "truncated": 0, "unreadable": []},
        "blank_reason": why,
    })
}

/// A row of this market's answer: its own market, or none (both markets').
fn of_market(row: &Observation, market: &str) -> bool {
    row.market.as_deref().is_none_or(|m| m == market)
}

fn row_json(row: &Observation, names: &NameIndex) -> Value {
    let (name, name_why) = row
        .instrument
        .as_deref()
        .map_or((Value::Null, None), |instrument| {
            named(names, row.market.as_deref(), Some(instrument))
        });
    let mut out = json!({
        "at": at_ns(row.at_ns),
        "tick_seq": row.tick_seq,
        "kind": row.kind,
        "market": row.market,
        "session": row.session.map(|d| d.to_string()),
        "account": row.account,
        "instrument": row.instrument,
        "name": name,
        "subject": row.subject,
        "codes": row.code.as_deref().map(|codes| codes.split(';').collect::<Vec<_>>()),
        "detail": row.detail,
    });
    // SB-52: each kind fills only what it is about (`runner_observations::Observation`).
    let kind = row.kind.as_str();
    let named_instrument = row.instrument.is_some();
    crate::surface_http::blank::reason_nulls(&mut out, |key| {
        use crate::surface_http::blank::{not_applicable, unjudgeable};
        match key {
            "name" if named_instrument => unjudgeable(
                name_why
                    .clone()
                    .unwrap_or_else(|| "종목 사전에 이 종목이 없음".to_string()),
                "종목 사전",
                "이름 없음",
            ),
            "name" | "instrument" => not_applicable(format!("{kind} 관측 — 종목을 가리키지 않음")),
            "tick_seq" => {
                not_applicable(format!("{kind} 관측 — 커밋된 틱 밖에서 씀(틱 순번 없음)"))
            }
            "market" => not_applicable(format!("{kind} 관측 — 시장에 묶이지 않음")),
            "session" => not_applicable(format!("{kind} 관측 — 시장이 없어 세션 날짜 없음")),
            "account" => not_applicable(format!("{kind} 관측 — 계좌 항목이 아님")),
            "codes" => not_applicable(format!("{kind} 관측 — 사유 코드를 싣지 않음")),
            other => not_applicable(format!("{kind} 관측 — {other} 칸을 쓰지 않음")),
        }
    });
    out
}

/// The newest written set of `kind` (all markets: one emission is the whole set), then this
/// market's part — `None` when no set of `kind` was written in the rows read.
fn current_set<'a>(
    rows: &'a [Observation],
    kind: &str,
    market: &str,
) -> Option<Vec<&'a Observation>> {
    let newest = rows
        .iter()
        .filter(|r| r.kind == kind)
        .map(|r| r.at_ns)
        .max()?;
    let emission: Vec<&Observation> = rows
        .iter()
        .filter(|r| r.kind == kind && r.at_ns == newest)
        .collect();
    if emission.iter().any(|r| r.code.as_deref() == Some("NONE")) {
        return Some(Vec::new());
    }
    Some(
        emission
            .into_iter()
            .filter(|r| of_market(r, market))
            .collect(),
    )
}

/// The newest row per item (`key`) of `kind` within `session`.
fn newest_per<'a>(
    rows: &'a [Observation],
    kind: &str,
    market: &str,
    session: Option<chrono::NaiveDate>,
    key: impl Fn(&Observation) -> (Option<String>, Option<String>),
) -> Vec<&'a Observation> {
    let mut by_key: BTreeMap<(Option<String>, Option<String>), &Observation> = BTreeMap::new();
    for row in rows.iter().filter(|r| {
        r.kind == kind
            && r.market.as_deref() == Some(market)
            && session.is_none_or(|s| r.session == Some(s))
    }) {
        by_key.insert(key(row), row);
    }
    let mut out: Vec<&Observation> = by_key.into_values().collect();
    out.sort_by_key(|row| std::cmp::Reverse(row.at_ns));
    out
}

fn answer(
    market: &str,
    rows: &[Observation],
    names: &NameIndex,
    files: usize,
    truncated: usize,
    unreadable: Vec<Value>,
) -> Value {
    let list = |items: Vec<&Observation>| -> Value {
        Value::Array(items.into_iter().map(|row| row_json(row, names)).collect())
    };
    let session = rows
        .iter()
        .filter(|r| r.market.as_deref() == Some(market))
        .filter_map(|r| r.session)
        .max();
    let newest_day = rows.last().map(|r| runner_observations::kst_date(r.at_ns));
    let on_newest_day = |kinds: &[&str]| -> Vec<&Observation> {
        let mut out: Vec<&Observation> = rows
            .iter()
            .filter(|r| {
                kinds.contains(&r.kind.as_str())
                    && of_market(r, market)
                    && Some(runner_observations::kst_date(r.at_ns)) == newest_day
            })
            .collect();
        out.reverse();
        out
    };
    let sets: BTreeMap<&str, Value> = SET_KINDS
        .iter()
        .map(|kind| {
            let value = current_set(rows, kind, market).map_or(Value::Null, list);
            (*kind, value)
        })
        .collect();
    let excluded = newest_per(rows, "UNIVERSE_EXCLUDED", market, session, |r| {
        (r.instrument.clone(), r.subject.clone())
    });
    let skipped = newest_per(rows, "SKIPPED_DRAFT", market, None, |r| {
        (r.subject.clone(), None)
    });
    let floors = ["KR_LIQUIDITY_FLOOR", "KR_X1_FLOOR"]
        .iter()
        .filter_map(|kind| {
            rows.iter()
                .rev()
                .find(|r| r.kind == *kind && r.market.as_deref() == Some(market))
        })
        .collect::<Vec<_>>();
    let mut focus: Vec<&Observation> = rows
        .iter()
        .filter(|r| r.kind == "FOCUS" && r.market.as_deref() == Some(market))
        .filter(|r| session.is_none_or(|s| r.session == Some(s)))
        .collect();
    focus.reverse();
    let recorder = recorder(rows);
    let recent: Vec<&Observation> = rows
        .iter()
        .rev()
        .filter(|r| of_market(r, market) && r.kind != "RECORDER" && r.kind != PREVIEW_KIND)
        .take(RECENT)
        .collect();
    let mut data = json!({
        "market": market,
        "session": session.map(|d| d.to_string()),
        "now": {
            "add_blocks": sets.get("ADD_BLOCK").cloned().unwrap_or(Value::Null),
            "escalations": sets.get("ESCALATION").cloned().unwrap_or(Value::Null),
            "universe_excluded": list(excluded),
            "skipped_drafts": list(skipped),
            "focus": list(focus),
            "accounts": list(on_newest_day(&["ACCOUNT_NOTE", "ACCOUNT_NOT_READY"])),
            "refusals": list(on_newest_day(&["PRODUCER_REFUSAL", "UNOWNED_INTENT"])),
            "floors": list(floors),
        },
        "recent": list(recent),
        "recorder": recorder,
        "read": {"files": files, "truncated": truncated, "unreadable": unreadable},
        "blank_reason": if rows.is_empty() { json!("읽은 기간에 러너 관측 행 없음") } else { Value::Null },
    });
    reason_head(&mut data, market);
    data
}

/// SB-52: the answer's own blanks — no session for the market in the rows read, a set kind the
/// runner did not write in them, no recorder row.
fn reason_head(data: &mut Value, market: &str) {
    use crate::surface_http::blank::{not_applicable, not_ready, reason_nulls};
    if let Some(now) = data.get_mut("now") {
        reason_nulls(now, |key| {
            not_ready(
                format!("읽은 기간에 러너가 {key} 집합을 쓰지 않음"),
                None,
                None,
                "",
            )
        });
    }
    reason_nulls(data, |key| match key {
        "session" => not_applicable(format!(
            "읽은 기간에 {market} 시장 관측 행 없음 — 세션 없음"
        )),
        "recorder" => not_ready(
            "읽은 기간에 기록기(RECORDER) 행 없음 — 기록기 실패 집계 없음",
            None,
            None,
            "",
        ),
        other => not_applicable(format!("러너 관측 응답에 {other} 없음")),
    });
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    fn obs(
        at_ns: i64,
        kind: &str,
        market: Option<&str>,
        instrument: Option<&str>,
        code: &str,
    ) -> Observation {
        Observation {
            at_ns,
            tick_seq: Some(1),
            market: market.map(str::to_string),
            session: market.map(|_| NaiveDate::from_ymd_opt(2026, 10, 12).unwrap()),
            kind: kind.to_string(),
            account: Some("SHADOW".to_string()),
            instrument: instrument.map(str::to_string),
            subject: Some("S04".to_string()),
            code: Some(code.to_string()),
            detail: Some(format!("{code}: x")),
        }
    }

    #[test]
    fn the_newest_set_is_now_and_a_none_row_empties_it() {
        let rows = vec![
            obs(
                1,
                "ADD_BLOCK",
                Some("KR"),
                Some("005930"),
                "DISCLOSURE_BLOCK",
            ),
            obs(1, "ADD_BLOCK", Some("US"), Some("NVDA"), "DESIGNATION"),
            obs(
                2,
                "ADD_BLOCK",
                Some("KR"),
                Some("000660"),
                "CORPORATE_ACTION_UNRESOLVED",
            ),
        ];
        let now = current_set(&rows, "ADD_BLOCK", "KR").unwrap();
        assert_eq!(now.len(), 1);
        assert_eq!(now[0].instrument.as_deref(), Some("000660"));
        assert!(
            current_set(&rows, "ADD_BLOCK", "US").unwrap().is_empty(),
            "the newest set holds no US block"
        );
        let mut cleared = rows.clone();
        cleared.push(Observation {
            market: None,
            instrument: None,
            ..obs(3, "ADD_BLOCK", None, None, "NONE")
        });
        assert!(current_set(&cleared, "ADD_BLOCK", "KR").unwrap().is_empty());
        assert!(
            current_set(&rows, "ESCALATION", "KR").is_none(),
            "never written = unknown"
        );
    }

    #[test]
    fn exclusions_keep_the_newest_reason_per_item_of_the_session() {
        let rows = vec![
            obs(
                1,
                "UNIVERSE_EXCLUDED",
                Some("KR"),
                Some("005930"),
                "BELOW_FLOOR",
            ),
            obs(
                2,
                "UNIVERSE_EXCLUDED",
                Some("KR"),
                Some("005930"),
                "NOT_LISTED_LONG_ENOUGH",
            ),
            obs(
                3,
                "UNIVERSE_EXCLUDED",
                Some("US"),
                Some("NVDA"),
                "BELOW_FLOOR",
            ),
        ];
        let session = NaiveDate::from_ymd_opt(2026, 10, 12);
        let kr = newest_per(&rows, "UNIVERSE_EXCLUDED", "KR", session, |r| {
            (r.instrument.clone(), r.subject.clone())
        });
        assert_eq!(kr.len(), 1);
        assert_eq!(kr[0].code.as_deref(), Some("NOT_LISTED_LONG_ENOUGH"));
    }

    #[test]
    fn a_written_day_answers_now_recent_and_the_recorders_counts() {
        use crate::runner_observations::ObservationRecorder;
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let state = std::env::temp_dir().join(format!(
            "stock-host-observations-model-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&state).unwrap();
        // 2026-10-12 09:30 KST.
        let at = 1_791_765_000_000_000_000_i64;
        let mut recorder = ObservationRecorder::new(&state);
        let keep = |_: stock_domain::market::MarketId| Some(None);
        let rows = recorder.select(
            at,
            vec![
                obs(
                    at,
                    "UNIVERSE_EXCLUDED",
                    Some("KR"),
                    Some("005930"),
                    "BELOW_FLOOR",
                ),
                obs(
                    at,
                    "ADD_BLOCK",
                    Some("KR"),
                    Some("000660"),
                    "DISCLOSURE_BLOCK",
                ),
            ],
            true,
            false,
        );
        recorder.record_rows(at, rows, &keep);
        drop(recorder);
        let config = super::super::RuntimeConfig {
            state_dirs: vec![state.clone()],
            shadow_configs: Vec::new(),
        };
        let (data, files) = observations(&config, &NameIndex::default(), Some("KR"), None).unwrap();
        std::fs::remove_dir_all(&state).unwrap();
        assert_eq!(files[0].status, SourceStatus::Ok);
        assert_eq!(data["session"], "2026-10-12");
        assert_eq!(data["now"]["add_blocks"][0]["instrument"], "000660");
        assert_eq!(data["now"]["add_blocks"][0]["codes"][0], "DISCLOSURE_BLOCK");
        assert_eq!(
            data["now"]["escalations"],
            json!([]),
            "the first managing tick wrote an empty set"
        );
        assert_eq!(
            data["now"]["universe_excluded"][0]["codes"][0],
            "BELOW_FLOOR"
        );
        assert_eq!(data["read"]["truncated"], 0);
        assert!(data["recorder"].is_null(), "no failure, no RECORDER row");
        let us = observations(&config, &NameIndex::default(), Some("US"), None);
        assert!(us.is_ok());
    }

    #[test]
    fn days_are_bounded() {
        assert_eq!(days_of(None).unwrap(), DEFAULT_DAYS);
        assert_eq!(days_of(Some("30")).unwrap(), 30);
        assert!(days_of(Some("0")).is_err());
        assert!(days_of(Some("31")).is_err());
        assert!(days_of(Some("x")).is_err());
    }
}
