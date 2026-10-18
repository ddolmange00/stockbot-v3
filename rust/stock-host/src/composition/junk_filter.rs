//! The junk hard filter of the first filter (`plan/impl/FLOW-1018.md` §1-1, T1.1 — 정민님 10-18
//! #1: the one exception to "filters only record"): a KR or US discovery, and a watch claim, of an
//! instrument a `scrin_junk` rule holds for is left out — never a candidate — with that rule's
//! code (owner `junk`, `rust/stock-reasons/registry/junk.toml`). The rules are
//! `stock_analysis::junk`'s (J1–J8, each a definition of junk on its own, judged from the full
//! lake history by `stock-analysis screen-inputs`); the runner reads the run
//! ([`super::runner_inputs::LakeInputs::junk_run`]) and judges here.
//!
//! # The verdict ([`judge`])
//!
//! | the run | verdict |
//! |---|---|
//! | a rule holds | [`JunkVerdict::Junk`]: the first holding rule's code in J order, every holding rule (cause, as-of) in the detail |
//! | none holds | [`JunkVerdict::Pass`]: admitted, each rule not judged named `JUNK_J<n>_UNJUDGED{cause=<name>}` |
//!
//! **A penny price is recorded, not excluded** (G2 strategy audit L7, lead 10-18): J8 holding on
//! the price alone (cause `PENNY` — KR under ₩1,000, US under $1) holds nothing; the admission
//! names it (`JUNK_PENNY_RECORDED{as_of=…}`). J8 on a SPAC (`SPAC_NAME`, `SPAC_SIC`) still
//! excludes.
//! | none readable, older than the session before the judged one, or of another rule version | [`JunkVerdict::Unjudged`]: admitted, `JUNK_RUN_NOT_READ{why=…}` · `JUNK_RUN_STALE{session=…}` · `JUNK_RULE_OTHER{rule=…}` |
//!
//! **An unknown is never a pass or a fail**: a rule not judged excludes nothing (no exclusion
//! without its evidence) and is never counted as passed — it is named on the admission
//! (`TickReport::universe_admitted`, the `UNIVERSE_ADMITTED` observation rows: the day's
//! unjudged share per market is a count over them).
//!
//! **The run's session** [U]: the run of the judged session `L` or of the session before it — the
//! producer's run anchors the latest completed daily bar at its run, and its schedule (the KR
//! morning chain, the US screen-inputs job) runs before the next close, so a discovery on `L`'s
//! close reads the run of the session before; its inputs are annual statements, 24-month filing
//! windows and a 756-session drawdown, which one session does not move. A later run knowable at
//! the decision is read as well (the latest knowable is the reading, point in time at the
//! decision). Anything older is the whole filter not judged.
//!
//! **A candidate that turns junk** after its discovery does not enter (lead 10-18: "잡주 거르개를
//! 못 넘으면 등급 무관 진입 없음"): the planner's gate `g12j` (`JUNK_ENTRY_BLOCKED`,
//! `plan::PlanMarket::junk` from `Runner::junk_holds`), triggers and starters alike; a filter not
//! judged holds nothing.
//!
//! **Held lots**: the filter stands before a new discovery, a watch claim and an entry only —
//! managing a held lot never reads it (an instrument that turns junk while held is left to the
//! stop, the invalidation and the adverse rules: a first filter used as an exit rule would carry
//! the exception into management).
//!
//! **F4's quality** (`stock_analysis::scan_setups::f4_quality`): the filter passed
//! ([`JunkVerdict::passed`] — the run read, a rule judged at least, none holding) and the cash
//! quality.

use chrono::NaiveDate;
use stock_analysis::junk::{JUNK_RULE, JUNK_RULE_CODE, RULES};
use stock_data::calendar::MarketCalendar;
use stock_domain::market::MarketId;

use super::liquidity_floor::previous_session;
use super::runner_inputs::LakeInputs;

/// The registry owner of the filter's reasons.
pub const REASON_OWNER: &str = "junk";
/// No run read: every rule not judged (`why` = the reader's code).
pub const RUN_NOT_READ: &str = "JUNK_RUN_NOT_READ";
/// The run is older than the session before the judged one.
pub const RUN_STALE: &str = "JUNK_RUN_STALE";
/// The run is of another rule version than the runner's ([`JUNK_RULE`]).
pub const RULE_OTHER: &str = "JUNK_RULE_OTHER";
/// A penny price recorded on the admission (G2 strategy audit L7: never a reason to leave out).
pub const PENNY_RECORDED: &str = "JUNK_PENNY_RECORDED";
/// J8's index among the rules and its penny cause (`stock_analysis::junk::JUNK_CAUSES` 11).
const PENNY_RULE: usize = 7;
const PENNY_CAUSE: &str = "PENNY";

/// One rule of a run as the runner read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JunkRule {
    /// `Some(true)` it holds (junk), `Some(false)` it does not, `None` not judged.
    pub hit: Option<bool>,
    /// Why — the producer's cause name (`stock_analysis::junk::JUNK_CAUSES`: why it holds, why
    /// not, why it could not be judged), or the reader's where the run states none: `ROW_ABSENT`
    /// (the run has no row of the rule), `CAUSE_NOT_IN_RUN`, `CAUSE_UNREADABLE`,
    /// `VALUE_NOT_A_FLAG`.
    pub cause: String,
    /// The day of the newest input the verdict read.
    pub as_of: Option<NaiveDate>,
}

/// One `scrin_junk` run of an instrument, whole (every row of the producer instant its `session`
/// row is of).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JunkRun {
    /// The session the run judged.
    pub session: NaiveDate,
    /// The run's rule version (its `rule` row); `None` when it has no readable one.
    pub rule: Option<i64>,
    /// J1–J8, in order.
    pub rules: [JunkRule; 8],
}

/// The filter's verdict on one instrument (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JunkVerdict {
    /// A rule holds: left out.
    Junk {
        /// The first holding rule's code (`JUNK_LOSS_NO_GROWTH` …).
        code: &'static str,
        /// Every holding rule, with its cause and as-of, and the run.
        detail: String,
    },
    /// No rule holds: admitted.
    Pass {
        /// The run's session.
        session: NaiveDate,
        /// Each rule not judged, as its registry text (`JUNK_J3_UNJUDGED{cause=WINDOW_SHORT}`).
        unjudged: Vec<String>,
        /// What the run states that holds nothing, as its registry text (a penny price,
        /// `JUNK_PENNY_RECORDED{as_of=…}` — L7).
        recorded: Vec<String>,
    },
    /// No run judges the session: admitted, the whole filter not judged.
    Unjudged {
        /// Why, as its registry text (`JUNK_RUN_STALE{session=2026-10-01}`).
        reason: String,
    },
}

impl JunkVerdict {
    /// What an admission states of the filter: the rules not judged, or why none was — empty for
    /// a run that judged all eight.
    pub fn notes(&self) -> Vec<String> {
        match self {
            JunkVerdict::Junk { .. } => Vec::new(),
            JunkVerdict::Pass {
                unjudged, recorded, ..
            } => unjudged.iter().chain(recorded).cloned().collect(),
            JunkVerdict::Unjudged { reason } => vec![reason.clone()],
        }
    }

    /// The exclusion of a holding rule: `(code, detail)`; `None` = admitted.
    pub fn exclusion(&self) -> Option<(&'static str, String)> {
        match self {
            JunkVerdict::Junk { code, detail } => Some((*code, detail.clone())),
            _ => None,
        }
    }

    /// Whether the filter passed as F4's quality reads it (a positive claim — "a good company"):
    /// `Some(true)` the run was read, at least one rule judged and none holds (rules not judged
    /// do not fail it — that is the first filter passed), `Some(false)` a rule holds, `None` no
    /// run judges the session or the run judged no rule (a pass on no evidence is no quality)
    /// [U].
    pub fn passed(&self) -> Option<bool> {
        match self {
            JunkVerdict::Junk { .. } => Some(false),
            JunkVerdict::Pass { unjudged, .. } if unjudged.len() >= RULES.len() => None,
            JunkVerdict::Pass { .. } => Some(true),
            JunkVerdict::Unjudged { .. } => None,
        }
    }
}

/// The admission detail of a §2 gate's admission with the filter's notes after it (the gate's
/// own `TURNOVER_MEAN_N:<n>` stays first).
pub fn admitted_detail(gate: String, verdict: &JunkVerdict) -> String {
    verdict
        .notes()
        .into_iter()
        .fold(gate, |detail, note| format!("{detail} · {note}"))
}

/// The filter's verdict on `instrument` of `market` for a detection on the daily bar of `session`,
/// decided at `at_ns`: its run as `lake` holds it ([`LakeInputs::junk_run`]) judged ([`judge`]).
pub fn judge_at(
    lake: &LakeInputs,
    market: MarketId,
    instrument: &str,
    (session, calendar): (NaiveDate, &dyn MarketCalendar),
    at_ns: i64,
) -> JunkVerdict {
    judge(
        lake.junk_run(market, instrument, at_ns).as_ref(),
        session,
        calendar,
    )
}

/// The filter's verdict on `run` (or why there is none: the reader's `(code, words)`) for a
/// detection on the daily bar of `session` on `calendar` (module doc).
pub fn judge(
    run: Result<&JunkRun, &(&'static str, String)>,
    session: NaiveDate,
    calendar: &dyn MarketCalendar,
) -> JunkVerdict {
    let run = match run {
        Ok(run) => run,
        Err((code, _)) => {
            return JunkVerdict::Unjudged {
                reason: format!("{RUN_NOT_READ}{{why={code}}}"),
            };
        }
    };
    let oldest = previous_session(calendar, session).unwrap_or(session);
    if run.session < oldest {
        return JunkVerdict::Unjudged {
            reason: format!("{RUN_STALE}{{session={}}}", run.session),
        };
    }
    match run.rule {
        Some(rule) if rule == JUNK_RULE_CODE => {}
        Some(rule) => {
            return JunkVerdict::Unjudged {
                reason: format!("{RULE_OTHER}{{rule={rule}}}"),
            };
        }
        None => {
            return JunkVerdict::Unjudged {
                reason: format!("{RUN_NOT_READ}{{why=RULE_ROW_ABSENT}}"),
            };
        }
    }
    // G2 strategy audit L7: J8 on the price alone holds nothing — it is recorded.
    let penny = |n: usize, rule: &JunkRule| {
        n == PENNY_RULE && rule.hit == Some(true) && rule.cause == PENNY_CAUSE
    };
    let recorded: Vec<String> = run
        .rules
        .iter()
        .enumerate()
        .filter(|(n, rule)| penny(*n, rule))
        .map(|(_, rule)| match rule.as_of {
            Some(day) => format!("{PENNY_RECORDED}{{as_of={day}}}"),
            None => PENNY_RECORDED.to_owned(),
        })
        .collect();
    let holding: Vec<(usize, &JunkRule)> = run
        .rules
        .iter()
        .enumerate()
        .filter(|(n, rule)| rule.hit == Some(true) && !penny(*n, rule))
        .collect();
    if let Some((first, _)) = holding.first() {
        let each: Vec<String> = holding
            .iter()
            .map(|(n, rule)| {
                format!(
                    "J{} {} ({}{})",
                    n + 1,
                    RULES[*n].1,
                    rule.cause,
                    rule.as_of
                        .map_or_else(String::new, |day| format!(", as of {day}"))
                )
            })
            .collect();
        return JunkVerdict::Junk {
            code: RULES[*first].1,
            detail: format!(
                "{}{} — the run of {} (rule {JUNK_RULE})",
                each.join("; "),
                recorded
                    .iter()
                    .map(|note| format!("; {note}"))
                    .collect::<String>(),
                run.session
            ),
        };
    }
    JunkVerdict::Pass {
        session: run.session,
        unjudged: run
            .rules
            .iter()
            .enumerate()
            .filter(|(_, rule)| rule.hit.is_none())
            .map(|(n, rule)| format!("JUNK_J{}_UNJUDGED{{cause={}}}", n + 1, rule.cause))
            .collect(),
        recorded,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use chrono::Datelike;
    use stock_data::calendar::TradingDaySet;

    use super::*;

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("date")
    }

    fn calendar() -> TradingDaySet {
        let (first, last) = (date("2026-09-01"), date("2026-12-31"));
        let mut open = BTreeSet::new();
        let mut day = first;
        while day <= last {
            if day.weekday().num_days_from_monday() < 5 {
                open.insert(day);
            }
            day = day.succ_opt().expect("next");
        }
        TradingDaySet::kr(open, (first, last), "junk-test-v1").expect("calendar")
    }

    fn rule(hit: Option<bool>, cause: &str) -> JunkRule {
        JunkRule {
            hit,
            cause: cause.to_owned(),
            as_of: Some(date("2026-10-15")),
        }
    }

    /// A run of `session` whose rules all pass but those `set` states.
    fn run(session: &str, set: &[(usize, Option<bool>, &str)]) -> JunkRun {
        let mut rules: [JunkRule; 8] =
            std::array::from_fn(|_| rule(Some(false), "PRICE_AND_FORM_OK"));
        for (n, hit, cause) in set {
            rules[n - 1] = rule(*hit, cause);
        }
        JunkRun {
            session: date(session),
            rule: Some(JUNK_RULE_CODE),
            rules,
        }
    }

    /// FLOW-1018 §1-1 `junk_rules_are_independent_reasons`: any one rule leaves the instrument out
    /// on its own (no AND chain) — the first holding rule's code, every holding rule in the
    /// detail.
    #[test]
    fn junk_rules_are_independent_reasons() {
        let calendar = calendar();
        let session = date("2026-10-16");
        for n in 1..=8 {
            let one = run("2026-10-16", &[(n, Some(true), "HOLDS")]);
            let verdict = judge(Ok(&one), session, &calendar);
            assert_eq!(
                verdict.exclusion().map(|(code, _)| code),
                Some(RULES[n - 1].1),
                "J{n} alone"
            );
            assert_eq!(verdict.passed(), Some(false));
        }
        let two = run(
            "2026-10-16",
            &[
                (7, Some(true), "LONG_DECAY_NO_IMPROVEMENT"),
                (3, Some(true), "DILUTION_FILINGS"),
            ],
        );
        let (code, detail) = judge(Ok(&two), session, &calendar)
            .exclusion()
            .expect("junk");
        assert_eq!(code, "JUNK_DILUTION_REPEAT", "the first in J order");
        assert!(
            detail.contains("J3 JUNK_DILUTION_REPEAT (DILUTION_FILINGS, as of 2026-10-15)")
                && detail.contains("J7 JUNK_LONG_DECAY (LONG_DECAY_NO_IMPROVEMENT")
                && detail.contains("the run of 2026-10-16"),
            "{detail}"
        );
    }

    /// FLOW-1018 §1-1 `junk_unknown_never_excludes_and_names_the_cause`: a rule not judged
    /// excludes nothing and is named with its cause; a holding rule still excludes beside it.
    #[test]
    fn junk_unknown_never_excludes_and_names_the_cause() {
        let calendar = calendar();
        let session = date("2026-10-16");
        let unknown = run(
            "2026-10-16",
            &[(3, None, "WINDOW_SHORT"), (4, None, "SOURCE_NOT_ACTIVE")],
        );
        let verdict = judge(Ok(&unknown), session, &calendar);
        assert_eq!(verdict.exclusion(), None);
        assert_eq!(verdict.passed(), Some(true), "the first filter passed");
        assert_eq!(
            verdict.notes(),
            [
                "JUNK_J3_UNJUDGED{cause=WINDOW_SHORT}",
                "JUNK_J4_UNJUDGED{cause=SOURCE_NOT_ACTIVE}"
            ]
        );
        assert_eq!(
            admitted_detail("TURNOVER_MEAN_N:20".to_owned(), &verdict),
            "TURNOVER_MEAN_N:20 · JUNK_J3_UNJUDGED{cause=WINDOW_SHORT} · \
             JUNK_J4_UNJUDGED{cause=SOURCE_NOT_ACTIVE}"
        );
        // A holding rule still excludes beside a rule not judged: J8 on a SPAC.
        let beside = run(
            "2026-10-16",
            &[(3, None, "WINDOW_SHORT"), (8, Some(true), "SPAC_NAME")],
        );
        assert_eq!(
            judge(Ok(&beside), session, &calendar)
                .exclusion()
                .map(|(code, _)| code),
            Some("JUNK_PENNY_OR_SPAC")
        );
        // G2 strategy audit L7: a penny price alone is recorded on the admission, never left out
        // — and recorded too beside a rule that does leave the instrument out.
        let penny = run(
            "2026-10-16",
            &[(3, None, "WINDOW_SHORT"), (8, Some(true), PENNY_CAUSE)],
        );
        let verdict = judge(Ok(&penny), session, &calendar);
        assert_eq!(verdict.exclusion(), None);
        assert_eq!(verdict.passed(), Some(true));
        assert_eq!(
            verdict.notes(),
            [
                "JUNK_J3_UNJUDGED{cause=WINDOW_SHORT}",
                "JUNK_PENNY_RECORDED{as_of=2026-10-15}"
            ]
        );
        let both = run(
            "2026-10-16",
            &[
                (1, Some(true), "LOSS_TWO_YEARS_NO_GROWTH"),
                (8, Some(true), PENNY_CAUSE),
            ],
        );
        let (code, detail) = judge(Ok(&both), session, &calendar)
            .exclusion()
            .expect("J1 holds");
        assert_eq!(code, "JUNK_LOSS_NO_GROWTH");
        assert!(
            detail.contains("; JUNK_PENNY_RECORDED{as_of=2026-10-15}") && !detail.contains("J8"),
            "{detail}"
        );
        assert!(
            stock_analysis::junk::JUNK_CAUSES
                .iter()
                .any(|(_, name)| *name == PENNY_CAUSE),
            "the producer names the penny cause so"
        );
        // A run that judged no rule admits (no exclusion without evidence) but is no quality.
        let blind: Vec<(usize, Option<bool>, &str)> =
            (1..=8).map(|n| (n, None, "SOURCE_NOT_ACTIVE")).collect();
        let verdict = judge(Ok(&run("2026-10-16", &blind)), session, &calendar);
        assert_eq!(verdict.exclusion(), None);
        assert_eq!(verdict.notes().len(), 8);
        assert_eq!(
            verdict.passed(),
            None,
            "a pass on no evidence is no quality"
        );
        let clean = run("2026-10-16", &[]);
        let verdict = judge(Ok(&clean), session, &calendar);
        assert!(verdict.notes().is_empty(), "all eight judged");
        assert_eq!(
            admitted_detail("TURNOVER_MEAN_N:20".to_owned(), &verdict),
            "TURNOVER_MEAN_N:20"
        );
    }

    /// The run of the judged session or of the one before it is read (a later one too); an older
    /// run, a run of another rule version and no run leave the whole filter not judged — admitted,
    /// never excluded on a stale verdict, never counted as passed.
    #[test]
    fn a_stale_or_absent_run_admits_with_why() {
        let calendar = calendar();
        // Friday 10-16; the session before is Thursday 10-15.
        let session = date("2026-10-16");
        let junk = |at: &str| run(at, &[(1, Some(true), "LOSS_TWO_YEARS_NO_GROWTH")]);
        for at in ["2026-10-15", "2026-10-16", "2026-10-19"] {
            assert_eq!(
                judge(Ok(&junk(at)), session, &calendar)
                    .exclusion()
                    .map(|(code, _)| code),
                Some("JUNK_LOSS_NO_GROWTH"),
                "{at}"
            );
        }
        let stale = judge(Ok(&junk("2026-10-14")), session, &calendar);
        assert_eq!(stale.exclusion(), None, "never excluded on a stale verdict");
        assert_eq!(stale.passed(), None);
        assert_eq!(stale.notes(), ["JUNK_RUN_STALE{session=2026-10-14}"]);
        // Monday 10-19's session before is Friday 10-16 (the calendar, not the date).
        assert_eq!(
            judge(Ok(&junk("2026-10-16")), date("2026-10-19"), &calendar)
                .exclusion()
                .map(|(code, _)| code),
            Some("JUNK_LOSS_NO_GROWTH")
        );
        let mut other = junk("2026-10-16");
        other.rule = Some(JUNK_RULE_CODE - 1);
        assert_eq!(
            judge(Ok(&other), session, &calendar).notes(),
            [format!("JUNK_RULE_OTHER{{rule={}}}", JUNK_RULE_CODE - 1)]
        );
        let absent = ("JUNK_NOT_KNOWABLE", "no run".to_owned());
        let none = judge(Err(&absent), session, &calendar);
        assert_eq!(none.notes(), ["JUNK_RUN_NOT_READ{why=JUNK_NOT_KNOWABLE}"]);
        assert_eq!(none.passed(), None);
    }

    /// Every reason the filter writes reads as a registered `junk` code (the producer's rule codes
    /// included).
    #[test]
    fn every_reason_the_filter_writes_is_registered() {
        let junk = stock_reasons::Owner::from_id(REASON_OWNER).expect("the junk owner");
        let mut written: Vec<String> = RULES.iter().map(|(_, code)| (*code).to_owned()).collect();
        written.extend((1..=8).map(|n| format!("JUNK_J{n}_UNJUDGED{{cause=WINDOW_SHORT}}")));
        written.push(format!("{RUN_NOT_READ}{{why=SYMBOL_UNRESOLVED}}"));
        written.push(format!("{RUN_STALE}{{session=2026-10-14}}"));
        written.push(format!("{RULE_OTHER}{{rule=2026101701}}"));
        written.push(format!("{PENNY_RECORDED}{{as_of=2026-10-15}}"));
        written.push(PENNY_RECORDED.to_owned());
        for text in written {
            assert!(
                stock_reasons::ReasonRef::parse_text(junk, &text).is_some(),
                "{text}"
            );
        }
    }
}
