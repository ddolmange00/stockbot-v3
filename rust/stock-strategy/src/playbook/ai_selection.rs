//! The AI final selection's runner input (`ai_selection.v1`, `plan/impl/DESK-1101-RUN.md` I-4).
//!
//! 정민님 2026-11-01: "1. 기본 필터 2. 검색식 3. 종목들 점수화 4. s,a등급 종목들 최종 ai검수 … 종목
//! 최종후보 오르면 그날 매매를 하는 방식" and "AI 늦으면 원래 규칙대로 S/A를 원래 수치로 매매". The
//! AI selection batch (`stock-surface ai-select`) reviews each stock-grade S/A
//! candidate of a market's session and writes one file a market-session
//! (`<data>/state/ai_selection/<M>-<YYYY-MM-DD>.json`, whole, through a temporary file and a
//! rename); the runner reads it and the planner admits a new entry by it ([`admission`]).
//!
//! # The rule ([`admission`])
//!
//! | what the file says of the candidate's `(symbol, setup)` at the decision instant | admission |
//! |---|---|
//! | the latest review decided at or before it is `FINAL` | [`AiAdmission::Final`] — the entry goes on |
//! | it is `WATCH` or `REJECT` | [`AiAdmission::NotFinal`] — no new entry (`GATE_AI_NOT_FINAL`) |
//! | no review, the review failed (a missing row), or no file | [`AiAdmission::Fallback`] — the rule decides, as before the AI (`AI_FALLBACK_RULE`) |
//!
//! The AI narrows, never widens: it reads only names the stock-grade gate admits, and a verdict
//! is only ever a refusal on top of the gates before it. Protective exits, stops and the order
//! checks never read it.
//!
//! # Point in time
//!
//! Every review row and every missing row carries its own instant (`decided_at_ns`, `at_ns`); a
//! file holds every review of the session, a later run appending (a re-review of a changed
//! scenario is a new row, the earlier one kept). The reading at an instant takes, per setup, the
//! latest row at or before it — a running host and a replay of the same instants read the same
//! verdict. A review's row wins over a later failure of the same key: a failed re-review keeps the
//! verdict there was.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// The file's schema.
pub const SCHEMA: &str = "ai_selection.v1";

/// The refusal code of a candidate the AI did not make a final candidate.
pub const GATE_AI_NOT_FINAL: &str = "GATE_AI_NOT_FINAL";

/// The evidence tag of an entry the rule decided because the AI gave no verdict.
pub const AI_FALLBACK_RULE: &str = "AI_FALLBACK_RULE";

/// The fallback cause: no file for the session (or none readable).
pub const AI_NO_FILE: &str = "AI_NO_FILE";

/// Why a review's `FINAL` was written `WATCH` (D8, 정민님 2026-11-03 "권장대로"): the AI made the
/// candidate final on a scenario adjustment of its own (a lower `E` …) that the batch's checker
/// refuses (`stock-host` `report::select::adjust`), so the scenario's own numbers — the ones the
/// runner would trade — are not what the AI said yes to (11-03 039200: final on `E` 36,000, the
/// adjustment refused for `X` room 0.42 ATR, bought at the scenario's `E`). It only narrows.
pub const AI_ADJUST_INVALID: &str = "AI_ADJUST_INVALID";

/// The fallback cause: a file, but no review or failure of this setup in it.
pub const AI_NOT_REVIEWED: &str = "AI_NOT_REVIEWED";

/// The files' directory below the data root's `state`.
pub const DIR: &str = "ai_selection";

/// The file of `market`'s (`KR` | `US`) `session` (`YYYY-MM-DD`, market-local — the candidate
/// rows' session) below the data root's `state` directory: `<state>/ai_selection/<M>-<day>.json`,
/// the one path the batch writes and the runner reads.
#[must_use]
pub fn file_path(state: &std::path::Path, market: &str, session: &str) -> std::path::PathBuf {
    state.join(DIR).join(format!("{market}-{session}.json"))
}

/// The AI's verdict on a candidate (desk: 최종 후보 · 관심 · 제외).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AiFinalGrade {
    /// A final candidate: traded this session.
    Final,
    /// The name and setup are good, the place is not yet: no new entry this session.
    Watch,
    /// Not traded.
    Reject,
}

impl AiFinalGrade {
    /// The contract code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            AiFinalGrade::Final => "FINAL",
            AiFinalGrade::Watch => "WATCH",
            AiFinalGrade::Reject => "REJECT",
        }
    }
}

/// How sure the review is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AiConfidence {
    /// Structure, timing, flows and catalysts agree; the bear case is weak.
    High,
    /// The core holds; one or two axes are blank or mixed.
    Medium,
    /// Thin or conflicting evidence.
    Low,
}

impl AiConfidence {
    /// The contract code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            AiConfidence::High => "HIGH",
            AiConfidence::Medium => "MEDIUM",
            AiConfidence::Low => "LOW",
        }
    }
}

/// Why a candidate has no review (a missing row's cause).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AiMissingCause {
    /// The call did not answer in time (or the batch passed its deadline first).
    AiTimeout,
    /// The answer failed the checker twice (structure, evidence or numbers).
    AiCheckFailed,
    /// The day's or the month's budget was spent.
    AiBudgetExhausted,
    /// The model refused.
    AiRefused,
    /// The API answered an error.
    AiApiError,
    /// No key or no configuration.
    AiNotConfigured,
    /// The candidate's facts could not be read into a bundle.
    AiBundleFailed,
}

impl AiMissingCause {
    /// The contract code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            AiMissingCause::AiTimeout => "AI_TIMEOUT",
            AiMissingCause::AiCheckFailed => "AI_CHECK_FAILED",
            AiMissingCause::AiBudgetExhausted => "AI_BUDGET_EXHAUSTED",
            AiMissingCause::AiRefused => "AI_REFUSED",
            AiMissingCause::AiApiError => "AI_API_ERROR",
            AiMissingCause::AiNotConfigured => "AI_NOT_CONFIGURED",
            AiMissingCause::AiBundleFailed => "AI_BUNDLE_FAILED",
        }
    }
}

/// Whether a run reviewed every candidate it set out to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AiRunStatus {
    /// Every candidate has a review row.
    Complete,
    /// At least one candidate is a missing row.
    Partial,
}

/// One review of one `(symbol, setup)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiSelectionRow {
    /// The runner's instrument id (the `candidate_day.symbol`).
    pub symbol: String,
    /// The setup reviewed (the playbook code, `candidate_day.setup`).
    pub setup: String,
    /// The strategies (`ID@VERSION`) whose candidate it was.
    pub strategies: Vec<String>,
    /// The verdict.
    pub final_grade: AiFinalGrade,
    /// The rank among the session's final candidates of the market, from 1; `FINAL` only.
    pub rank: Option<u32>,
    /// How sure.
    pub confidence: AiConfidence,
    /// When the review was decided (UTC ns).
    pub decided_at_ns: i64,
    /// The stored review (`ai_selection.sqlite` `ai_reviews.review_id`, the batch's own store).
    pub review_id: String,
    /// sha256 of the bundle the review read.
    pub bundle_hash: String,
    /// OVERHAUL-1103 O-17: the review's view of an earnings event in the window, when the bundle
    /// stated one (`super::earnings::EarningsView`; the gate admits a final candidate ahead of its
    /// event only on a view expecting the price up at confidence `MID` or more). Absent = no event
    /// in the window, or a file before the view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earnings_view: Option<super::earnings::EarningsView>,
}

/// One candidate without a review, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiMissingRow {
    /// The runner's instrument id.
    pub symbol: String,
    /// The setup.
    pub setup: String,
    /// Why.
    pub cause: AiMissingCause,
    /// The failure in words.
    pub detail: String,
    /// When it was given up (UTC ns).
    pub at_ns: i64,
}

/// The file of one market-session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiSelectionFile {
    /// [`SCHEMA`].
    pub schema: String,
    /// `KR` or `US`.
    pub market: String,
    /// The session the candidates are of (`YYYY-MM-DD`, market-local).
    pub session: String,
    /// The last run that wrote it.
    pub run_id: String,
    /// When the last run wrote it (UTC ns).
    pub produced_at_ns: i64,
    /// The model of the last run.
    pub model: String,
    /// The prompts' revision of the last run.
    pub prompt_revision: String,
    /// The last run's status.
    pub status: AiRunStatus,
    /// Every review of the session.
    pub rows: Vec<AiSelectionRow>,
    /// Every candidate given up.
    pub missing: Vec<AiMissingRow>,
}

impl AiSelectionFile {
    /// Parses and checks a file: the schema, the market, the session date, `rank` set exactly on
    /// `FINAL` rows (and at least 1), no two rows of one key at one instant, no blank symbol or
    /// setup.
    ///
    /// # Errors
    ///
    /// The first defect, in words.
    pub fn parse(text: &str) -> Result<AiSelectionFile, String> {
        let file: AiSelectionFile =
            serde_json::from_str(text).map_err(|e| format!("{SCHEMA}: {e}"))?;
        file.check()?;
        Ok(file)
    }

    /// The checks of [`AiSelectionFile::parse`].
    ///
    /// # Errors
    ///
    /// The first defect, in words.
    pub fn check(&self) -> Result<(), String> {
        if self.schema != SCHEMA {
            return Err(format!("schema {:?} is not {SCHEMA}", self.schema));
        }
        if self.market != "KR" && self.market != "US" {
            return Err(format!("market {:?} is not KR or US", self.market));
        }
        chrono::NaiveDate::parse_from_str(&self.session, "%Y-%m-%d")
            .map_err(|_| format!("session {:?} is not a date", self.session))?;
        let mut keys = BTreeSet::new();
        for row in &self.rows {
            if row.symbol.is_empty() || row.setup.is_empty() {
                return Err("a row without a symbol or a setup".to_owned());
            }
            match (row.final_grade, row.rank) {
                (AiFinalGrade::Final, Some(rank)) if rank >= 1 => {}
                (AiFinalGrade::Final, _) => {
                    return Err(format!(
                        "{} {}: FINAL without a rank of 1 or more",
                        row.symbol, row.setup
                    ));
                }
                (_, Some(_)) => {
                    return Err(format!(
                        "{} {}: {} with a rank",
                        row.symbol,
                        row.setup,
                        row.final_grade.code()
                    ));
                }
                (_, None) => {}
            }
            if !keys.insert((row.symbol.as_str(), row.setup.as_str(), row.decided_at_ns)) {
                return Err(format!(
                    "{} {}: two reviews at {}",
                    row.symbol, row.setup, row.decided_at_ns
                ));
            }
        }
        if self
            .missing
            .iter()
            .any(|m| m.symbol.is_empty() || m.setup.is_empty())
        {
            return Err("a missing row without a symbol or a setup".to_owned());
        }
        Ok(())
    }

    /// What the file says of `symbol` at `at_ns` ([`AiReading`]).
    #[must_use]
    pub fn reading(&self, symbol: &str, at_ns: i64) -> AiReading {
        let mut reviews: BTreeMap<String, AiSelectionRow> = BTreeMap::new();
        for row in self
            .rows
            .iter()
            .filter(|row| row.symbol == symbol && row.decided_at_ns <= at_ns)
        {
            let newer = reviews
                .get(&row.setup)
                .is_none_or(|held| held.decided_at_ns < row.decided_at_ns);
            if newer {
                reviews.insert(row.setup.clone(), row.clone());
            }
        }
        let mut failures: BTreeMap<String, AiMissingRow> = BTreeMap::new();
        for missing in self
            .missing
            .iter()
            .filter(|m| m.symbol == symbol && m.at_ns <= at_ns)
        {
            let newer = failures
                .get(&missing.setup)
                .is_none_or(|held| held.at_ns < missing.at_ns);
            if newer {
                failures.insert(missing.setup.clone(), missing.clone());
            }
        }
        AiReading {
            session: self.session.clone(),
            reviews,
            failures,
        }
    }
}

/// What the session's file says of one instrument at an instant: per setup, the latest review and
/// the latest failure knowable then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiReading {
    /// The session of the file.
    pub session: String,
    /// The latest review of each setup.
    pub reviews: BTreeMap<String, AiSelectionRow>,
    /// The latest failure of each setup.
    pub failures: BTreeMap<String, AiMissingRow>,
}

/// The AI selection's admission of a new entry ([`admission`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiAdmission {
    /// A final candidate: admitted.
    Final {
        /// Its rank among the session's final candidates.
        rank: u32,
        /// How sure.
        confidence: AiConfidence,
        /// The review.
        review_id: String,
    },
    /// `WATCH` or `REJECT`: no new entry.
    NotFinal {
        /// The verdict.
        grade: AiFinalGrade,
        /// How sure.
        confidence: AiConfidence,
        /// The review.
        review_id: String,
        /// When it was decided (UTC ns).
        decided_at_ns: i64,
    },
    /// No verdict: the rule decides ([`AI_FALLBACK_RULE`]).
    Fallback {
        /// [`AI_NO_FILE`], [`AI_NOT_REVIEWED`] or a missing row's cause code.
        cause: String,
    },
}

impl AiAdmission {
    /// Whether the entry may go on.
    #[must_use]
    pub fn admits(&self) -> bool {
        !matches!(self, AiAdmission::NotFinal { .. })
    }

    /// The evidence words of the admission (`ai=FINAL rank=2 conf=HIGH review=…`,
    /// `ai=AI_FALLBACK_RULE cause=AI_NO_FILE`).
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            AiAdmission::Final {
                rank,
                confidence,
                review_id,
            } => format!(
                "ai=FINAL rank={rank} conf={} review={review_id}",
                confidence.code()
            ),
            AiAdmission::NotFinal {
                grade,
                confidence,
                review_id,
                decided_at_ns,
            } => format!(
                "ai={} conf={} review={review_id} decided_at_ns={decided_at_ns}",
                grade.code(),
                confidence.code()
            ),
            AiAdmission::Fallback { cause } => format!("ai={AI_FALLBACK_RULE} cause={cause}"),
        }
    }
}

/// The admission of a new entry on `setup` by `reading` (module doc, "The rule"); `None` = no
/// file read for the session.
#[must_use]
pub fn admission(reading: Option<&AiReading>, setup: &str) -> AiAdmission {
    let Some(reading) = reading else {
        return AiAdmission::Fallback {
            cause: AI_NO_FILE.to_owned(),
        };
    };
    if let Some(row) = reading.reviews.get(setup) {
        return match (row.final_grade, row.rank) {
            (AiFinalGrade::Final, Some(rank)) => AiAdmission::Final {
                rank,
                confidence: row.confidence,
                review_id: row.review_id.clone(),
            },
            // `parse` refuses a FINAL without a rank; a hand-made reading without one is still a
            // final candidate, ranked last.
            (AiFinalGrade::Final, None) => AiAdmission::Final {
                rank: u32::MAX,
                confidence: row.confidence,
                review_id: row.review_id.clone(),
            },
            (grade, _) => AiAdmission::NotFinal {
                grade,
                confidence: row.confidence,
                review_id: row.review_id.clone(),
                decided_at_ns: row.decided_at_ns,
            },
        };
    }
    AiAdmission::Fallback {
        cause: reading.failures.get(setup).map_or_else(
            || AI_NOT_REVIEWED.to_owned(),
            |failure| failure.cause.code().to_owned(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(setup: &str, grade: AiFinalGrade, rank: Option<u32>, at: i64) -> AiSelectionRow {
        AiSelectionRow {
            symbol: "005930".to_owned(),
            setup: setup.to_owned(),
            strategies: vec!["S06@1.6.0".to_owned()],
            final_grade: grade,
            rank,
            confidence: AiConfidence::High,
            decided_at_ns: at,
            review_id: format!("r-{setup}-{at}"),
            bundle_hash: "00".repeat(32),
            earnings_view: None,
        }
    }

    fn file(rows: Vec<AiSelectionRow>, missing: Vec<AiMissingRow>) -> AiSelectionFile {
        AiSelectionFile {
            schema: SCHEMA.to_owned(),
            market: "KR".to_owned(),
            session: "2026-11-02".to_owned(),
            run_id: "run".to_owned(),
            produced_at_ns: 100,
            model: "claude-opus-5-5".to_owned(),
            prompt_revision: "p".to_owned(),
            status: AiRunStatus::Complete,
            rows,
            missing,
        }
    }

    fn missing(setup: &str, cause: AiMissingCause, at: i64) -> AiMissingRow {
        AiMissingRow {
            symbol: "005930".to_owned(),
            setup: setup.to_owned(),
            cause,
            detail: "d".to_owned(),
            at_ns: at,
        }
    }

    #[test]
    fn final_admits_watch_and_reject_refuse() {
        let f = file(
            vec![
                row("PB-PULL", AiFinalGrade::Final, Some(2), 10),
                row("PB-BRK", AiFinalGrade::Watch, None, 10),
                row("PB-RET", AiFinalGrade::Reject, None, 10),
            ],
            vec![],
        );
        let reading = f.reading("005930", 50);
        assert_eq!(
            admission(Some(&reading), "PB-PULL"),
            AiAdmission::Final {
                rank: 2,
                confidence: AiConfidence::High,
                review_id: "r-PB-PULL-10".to_owned()
            }
        );
        for setup in ["PB-BRK", "PB-RET"] {
            let a = admission(Some(&reading), setup);
            assert!(!a.admits(), "{setup}: {a:?}");
            assert!(matches!(a, AiAdmission::NotFinal { .. }));
        }
    }

    #[test]
    fn no_file_no_row_and_failed_review_fall_back_to_the_rule() {
        assert_eq!(
            admission(None, "PB-PULL"),
            AiAdmission::Fallback {
                cause: AI_NO_FILE.to_owned()
            }
        );
        let f = file(
            vec![],
            vec![missing("PB-BRK", AiMissingCause::AiTimeout, 10)],
        );
        let reading = f.reading("005930", 50);
        assert_eq!(
            admission(Some(&reading), "PB-PULL"),
            AiAdmission::Fallback {
                cause: AI_NOT_REVIEWED.to_owned()
            }
        );
        let timed_out = admission(Some(&reading), "PB-BRK");
        assert_eq!(
            timed_out,
            AiAdmission::Fallback {
                cause: "AI_TIMEOUT".to_owned()
            }
        );
        assert!(timed_out.admits());
        assert_eq!(timed_out.words(), "ai=AI_FALLBACK_RULE cause=AI_TIMEOUT");
    }

    #[test]
    fn a_review_decided_after_the_instant_is_not_read() {
        let f = file(
            vec![row("PB-PULL", AiFinalGrade::Reject, None, 100)],
            vec![],
        );
        // Before the review: the rule; from it: the refusal.
        assert!(matches!(
            admission(Some(&f.reading("005930", 99)), "PB-PULL"),
            AiAdmission::Fallback { .. }
        ));
        assert!(!admission(Some(&f.reading("005930", 100)), "PB-PULL").admits());
        // Another instrument reads nothing of it.
        assert!(f.reading("000660", 1_000).reviews.is_empty());
    }

    #[test]
    fn the_latest_review_wins_and_a_later_failure_keeps_it() {
        let f = file(
            vec![
                row("PB-PULL", AiFinalGrade::Final, Some(1), 10),
                row("PB-PULL", AiFinalGrade::Watch, None, 20),
            ],
            vec![missing("PB-PULL", AiMissingCause::AiCheckFailed, 30)],
        );
        assert!(admission(Some(&f.reading("005930", 15)), "PB-PULL").admits());
        // The re-review at 20 is WATCH; the failed re-review at 30 does not undo it.
        assert!(!admission(Some(&f.reading("005930", 40)), "PB-PULL").admits());
    }

    #[test]
    fn parse_refuses_a_bad_file() {
        let good = file(
            vec![row("PB-PULL", AiFinalGrade::Final, Some(1), 10)],
            vec![],
        );
        let text = serde_json::to_string(&good).expect("json");
        assert_eq!(AiSelectionFile::parse(&text).expect("parses"), good);

        let mut no_rank = good.clone();
        no_rank.rows[0].rank = None;
        assert!(no_rank.check().is_err());
        let mut ranked_watch = good.clone();
        ranked_watch.rows[0].final_grade = AiFinalGrade::Watch;
        assert!(ranked_watch.check().is_err());
        let mut twice = good.clone();
        twice.rows.push(twice.rows[0].clone());
        assert!(twice.check().is_err());
        let mut market = good.clone();
        market.market = "JP".to_owned();
        assert!(market.check().is_err());
        let mut session = good.clone();
        session.session = "2026-13-02".to_owned();
        assert!(session.check().is_err());
        let mut schema = good;
        schema.schema = "ai_selection.v0".to_owned();
        assert!(schema.check().is_err());
        assert!(AiSelectionFile::parse("{\"schema\":\"ai_selection.v1\"}").is_err());
    }
}
