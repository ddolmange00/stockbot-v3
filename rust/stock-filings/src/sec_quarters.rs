//! Which SEC quarterly data sets to read (DAT-24d): the published list and the received-quarter
//! ledger — the port of `stockbot_io.providers.us.sec_quarters` for the N-PORT producer (the
//! ledger file is the Python's, so the quarters it received count as received).
//!
//! * Published = the quarter zip links on SEC's data-set page; a page with none is a refusal (the
//!   page changed), never "nothing published".
//! * Planned ([`plan_quarters`]) = the newest listed quarter and the `backfill` before it that
//!   the ledger does not list as done, newest first, at most `max_per_run` a run. A quarter that
//!   ended but is not listed yet is a note ("not published — next run"), not a failure.
//! * Ledger ([`QuarterLedger`]) = `<state>/open_data/sec_quarters/<source>.json`
//!   (`open_data_sec_quarters.v1`): a quarter is marked done only after a committing run of it
//!   ended with exit 0.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};

use crate::sec_nport::{Quarter, parse_quarter, quarter_name, quarter_of};

/// The ledger's schema.
pub const LEDGER_SCHEMA: &str = "open_data_sec_quarters.v1";
/// N-PORT: quarters before the newest listed one a first run reaches back (the Python's 4).
pub const NPORT_BACKFILL: usize = 4;
/// N-PORT: quarters a run reads (the Python's 5 = the whole default range on a first run).
pub const NPORT_MAX_PER_RUN: usize = 5;

/// The quarter `count` quarters before `quarter`.
pub fn step_back((year, quarter): Quarter, count: usize) -> Quarter {
    let index = i64::from(year) * 4 + i64::from(quarter) - 1 - count as i64;
    (
        (index.div_euclid(4)) as i32,
        (index.rem_euclid(4) + 1) as u8,
    )
}

/// The latest quarter that ended before `today` (`2026-10-03` → `2026q3`).
pub fn last_ended_quarter(today: NaiveDate) -> Quarter {
    step_back((today.year(), quarter_of(today).1), 1)
}

/// The quarters `html` links a `<prefix><YYYY>q<N><suffix>` zip for, ascending, each once
/// (N-PORT: `/form-n-port-data-sets/` · `_nport.zip`).
///
/// # Errors
///
/// No link — the page changed shape.
pub fn published_quarters(html: &str, prefix: &str, suffix: &str) -> Result<Vec<Quarter>, String> {
    let mut found = std::collections::BTreeSet::new();
    let mut rest = html;
    while let Some(at) = rest.find(prefix) {
        let after = &rest[at + prefix.len()..];
        if let (Some(name), Some(tail)) = (after.get(..6), after.get(6..))
            && tail.starts_with(suffix)
            && name.as_bytes()[4] == b'q'
            && let Some(quarter) = parse_quarter(name)
        {
            found.insert(quarter);
        }
        rest = after;
    }
    if found.is_empty() {
        return Err(format!(
            "SEC 데이터셋 페이지에 분기 zip 링크가 없다({prefix}…{suffix}) — 페이지 모양이 바뀌었는지 확인"
        ));
    }
    Ok(found.into_iter().collect())
}

/// What a run reads, newest first, and why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuarterPlan {
    /// The quarters to read this run.
    pub todo: Vec<Quarter>,
    /// The reasons (the Python's lines).
    pub notes: Vec<String>,
}

/// The plan (module doc; Python `plan_quarters`).
///
/// # Errors
///
/// `max_per_run` 0, or nothing published.
pub fn plan_quarters(
    source: &str,
    published: &[Quarter],
    done: &[Quarter],
    today: NaiveDate,
    backfill: usize,
    max_per_run: usize,
) -> Result<QuarterPlan, String> {
    if max_per_run == 0 {
        return Err("--max-quarters 는 1 이상".to_string());
    }
    let mut listed = published.to_vec();
    listed.sort_unstable();
    listed.dedup();
    let Some(&latest) = listed.last() else {
        return Err(format!("{source}: 게시된 분기가 없다"));
    };
    let mut plan = QuarterPlan::default();
    let ended = last_ended_quarter(today);
    if ended > latest {
        let mut missing = Vec::new();
        let mut cursor = ended;
        while cursor > latest {
            missing.push(quarter_name(cursor));
            cursor = step_back(cursor, 1);
        }
        plan.notes.push(format!(
            "{source}: {} 은 분기가 끝났지만 SEC 목록에 아직 없다(목록 최신 {}) — 미게시, 다음 실행",
            missing.join(", "),
            quarter_name(latest)
        ));
    }
    let floor = step_back(latest, backfill);
    let wanted: Vec<Quarter> = listed
        .iter()
        .rev()
        .copied()
        .filter(|q| *q >= floor)
        .collect();
    let pending: Vec<Quarter> = wanted
        .iter()
        .copied()
        .filter(|q| !done.contains(q))
        .collect();
    plan.todo = pending.iter().copied().take(max_per_run).collect();
    let rest: Vec<Quarter> = pending.iter().copied().skip(max_per_run).collect();
    let names = |quarters: &[Quarter]| {
        quarters
            .iter()
            .map(|q| quarter_name(*q))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut line = format!(
        "{source}: 대상 {}~{} {}분기 · 받음 {} · 이번 {}",
        quarter_name(*wanted.last().unwrap_or(&latest)),
        quarter_name(latest),
        wanted.len(),
        wanted.len() - pending.len(),
        if plan.todo.is_empty() {
            "없음".to_string()
        } else {
            names(&plan.todo)
        }
    );
    if let (Some(first), Some(last)) = (rest.first(), rest.last()) {
        line.push_str(&format!(
            " · 다음 실행 {}분기({}~{})",
            rest.len(),
            quarter_name(*first),
            quarter_name(*last)
        ));
    }
    plan.notes.push(line);
    Ok(plan)
}

/// The received-quarter ledger of one source (module doc).
#[derive(Clone, Debug, PartialEq)]
pub struct QuarterLedger {
    path: PathBuf,
    source: String,
    done: BTreeMap<String, Value>,
}

impl QuarterLedger {
    /// `<state>/open_data/sec_quarters/<source>.json`, read (absent = none done).
    ///
    /// # Errors
    ///
    /// A ledger that cannot be read, or another source's.
    pub fn for_state(state_dir: &Path, source: &str) -> Result<QuarterLedger, String> {
        let path = state_dir
            .join("open_data")
            .join("sec_quarters")
            .join(format!("{source}.json"));
        let done = match std::fs::read(&path) {
            Ok(raw) => {
                let document: Value = serde_json::from_slice(&raw)
                    .map_err(|e| format!("분기 원장을 읽을 수 없다: {}: {e}", path.display()))?;
                if document.get("schema").and_then(Value::as_str) != Some(LEDGER_SCHEMA)
                    || document.get("source").and_then(Value::as_str) != Some(source)
                {
                    return Err(format!(
                        "분기 원장이 다른 원천의 것이다: {}",
                        path.display()
                    ));
                }
                document
                    .get("done")
                    .and_then(Value::as_object)
                    .map(|done| done.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                    .unwrap_or_default()
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        Ok(QuarterLedger {
            path,
            source: source.to_string(),
            done,
        })
    }

    /// The quarters done.
    pub fn done(&self) -> Vec<Quarter> {
        self.done.keys().filter_map(|q| parse_quarter(q)).collect()
    }

    /// Marks `quarter` done at `now_ns` and writes the ledger atomically.
    ///
    /// # Errors
    ///
    /// The write.
    pub fn mark_done(&mut self, quarter: Quarter, now_ns: i64) -> Result<(), String> {
        let at = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now_ns)
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
        self.done.insert(
            quarter_name(quarter),
            json!({"finished_at_ns": now_ns, "finished_at": at}),
        );
        let document = json!({"schema": LEDGER_SCHEMA, "source": self.source, "done": self.done});
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let staging = self
            .path
            .with_extension(format!("json.{}.tmp", std::process::id()));
        let mut bytes = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        std::fs::write(&staging, bytes).map_err(|e| format!("{}: {e}", staging.display()))?;
        std::fs::rename(&staging, &self.path).map_err(|e| format!("{}: {e}", self.path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("day")
    }

    #[test]
    fn quarters_step_back_across_years() {
        assert_eq!(step_back((2026, 1), 1), (2025, 4));
        assert_eq!(step_back((2026, 3), 4), (2025, 3));
        assert_eq!(last_ended_quarter(day("2026-10-03")), (2026, 3));
        assert_eq!(last_ended_quarter(day("2026-01-01")), (2025, 4));
    }

    #[test]
    fn the_page_links_are_the_published_quarters() {
        let html = r#"<a href="/files/dera/data/form-n-port-data-sets/2026q2_nport.zip">x</a>
            <a href="/files/dera/data/form-n-port-data-sets/2019q4_nport.zip">y</a>
            <a href="/files/dera/data/form-n-port-data-sets/2026q2_nport.zip">dup</a>
            <a href="/files/dera/data/financial-statement-data-sets/2026q2.zip">fsds</a>"#;
        assert_eq!(
            published_quarters(html, "/form-n-port-data-sets/", "_nport.zip").expect("links"),
            [(2019, 4), (2026, 2)]
        );
        assert!(published_quarters("<html/>", "/form-n-port-data-sets/", "_nport.zip").is_err());
    }

    /// The 2026-10-03 case: 2026q3 ended, the list ends at 2026q2 — a note, the backfill newest
    /// first, the ledger's quarters skipped, at most `max_per_run`.
    #[test]
    fn the_plan_is_newest_first_within_the_backfill() {
        let published: Vec<Quarter> = (0..12).map(|i| step_back((2026, 2), i)).collect();
        let plan = plan_quarters(
            "sec_nport",
            &published,
            &[(2026, 1)],
            day("2026-10-03"),
            4,
            2,
        )
        .expect("plan");
        assert_eq!(plan.todo, [(2026, 2), (2025, 4)]);
        assert!(plan.notes[0].contains("2026q3 은 분기가 끝났지만"));
        assert!(plan.notes[1].contains("대상 2025q2~2026q2 5분기 · 받음 1 · 이번 2026q2, 2025q4"));
        assert!(plan.notes[1].contains("다음 실행 2분기(2025q3~2025q2)"));
    }
}
