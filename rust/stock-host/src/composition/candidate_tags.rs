//! The candidate tag pass (`runtime.sqlite` generation 15 `candidate_tag`,
//! `stock_strategy::candidate_tags`) — **observation only**: the runner's
//! display publisher records, once per candidate, what the instrument's screen
//! decided, for the tag-edge measurement (`stock-analysis` `tag_edge`,
//! `plan/MEA.md` MEA-5). No decision reads the table; `tests/runner.rs`
//! `the_candidate_tags_change_no_decision` proves the decision tables are the
//! same with the pass on and off.
//!
//! # One candidate
//!
//! The pass reaches a candidate at some instant `now` after its discovery `D`
//! and asks the runner's screen (`derive_grade.rs`, the §3-3 grade's own
//! producer) at `now`. Every input the screen reads is knowable at `now`, which
//! is why the row's `screened_at_ns = now` is the measurement's anchor. The
//! screen describes the candidate's discovery only while no later daily session
//! has become knowable for the instrument since `D`:
//!
//! | the instrument's newest knowable `D1` bar at `D` vs the screen's | row |
//! |---|---|
//! | the same session | `TAGGED` — the tags present and undecided |
//! | a later session (or none was knowable at `D`) | `SESSION_PASSED`, no tags |
//! | no screen (no knowable completed bar, market unknown) | `NO_SCREEN`, no tags |
//!
//! The pass runs every [`TAGS_INTERVAL_NS`], so a candidate is normally tagged
//! within a minute of its discovery; the candidates the table does not hold yet
//! (e.g. all of them, the first time generation 15 runs) are recorded in
//! discovery order, at most [`TAGS_BATCH`] a pass, as far back as
//! [`TAGS_WINDOW_NS`].

use stock_strategy::candidate_tags::{CandidateTagsDoc, ScreenTags, TagStatus};

/// How often the display publisher runs the pass.
pub const TAGS_INTERVAL_NS: i64 = 60_000_000_000;
/// How far back a candidate without a row is still recorded.
pub const TAGS_WINDOW_NS: i64 = 200 * 24 * 3_600 * 1_000_000_000;
/// Candidates recorded per pass.
pub const TAGS_BATCH: usize = 500;

/// One pass: the rows to write and what it saw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TagPass {
    /// One row per candidate reached, in discovery order.
    pub rows: Vec<CandidateTagsDoc>,
    /// Candidates without a row in the window.
    pub candidates: usize,
    /// Candidates whose instrument no market is known for (no row; retried).
    pub unplaced: usize,
}

impl TagPass {
    /// Rows of `status`.
    pub fn count(&self, status: TagStatus) -> usize {
        self.rows.iter().filter(|row| row.status == status).count()
    }
}

/// What the pass knows about one candidate (module doc).
pub struct Reached<'a> {
    pub candidate_id: &'a str,
    pub instrument_id: &'a str,
    pub strategy_id: &'a str,
    pub market: Option<&'static str>,
    pub decided_at_ns: i64,
    pub now_ns: i64,
    /// The instrument's newest completed `D1` bar knowable at the discovery.
    pub as_of_at_decision: Option<i64>,
    /// The screen's as-of bar and its tags, when there is a screen.
    pub screen: Option<(i64, ScreenTags)>,
}

/// The row of one reached candidate (module doc, the table); `None` while its
/// market is unknown.
pub fn row_of(reached: &Reached<'_>) -> Option<CandidateTagsDoc> {
    let market = reached.market?;
    let untagged = |status: TagStatus, as_of: Option<i64>, why: &str| {
        CandidateTagsDoc::untagged(
            reached.candidate_id,
            reached.instrument_id,
            market,
            reached.strategy_id,
            reached.decided_at_ns,
            reached.now_ns,
            status,
            as_of,
            why,
        )
    };
    Some(match &reached.screen {
        None => untagged(
            TagStatus::NoScreen,
            None,
            "NO_KNOWABLE_DAILY_BAR — 완료 일봉이 없어 스크린 없음",
        ),
        Some((as_of, tags)) if Some(*as_of) == reached.as_of_at_decision => {
            CandidateTagsDoc::tagged(
                reached.candidate_id,
                reached.instrument_id,
                market,
                reached.strategy_id,
                reached.decided_at_ns,
                reached.now_ns,
                *as_of,
                tags,
            )
        }
        Some((as_of, _)) => untagged(
            TagStatus::SessionPassed,
            Some(*as_of),
            "발견 뒤 새 일봉 세션이 알려져 스크린이 발견 시점을 말하지 않음",
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reached(
        market: Option<&'static str>,
        at_d: Option<i64>,
        screen: Option<i64>,
    ) -> Option<CandidateTagsDoc> {
        let tags = ScreenTags {
            present: vec!["RS_LEADER".into(), "VCP_DETECTED".into()],
            undecided: vec!["SECTOR_LEADING".into()],
        };
        row_of(&Reached {
            candidate_id: "c",
            instrument_id: "000070",
            strategy_id: "S04_SWING_BREAKOUT",
            market,
            decided_at_ns: 10,
            now_ns: 20,
            as_of_at_decision: at_d,
            screen: screen.map(|s| (s, tags.clone())),
        })
    }

    #[test]
    fn a_candidate_is_tagged_only_on_its_discovery_session() {
        let row = reached(Some("KR"), Some(5), Some(5)).unwrap();
        assert_eq!(row.status, TagStatus::Tagged);
        assert_eq!(row.tags.len(), 2);
        assert_eq!(row.undecided.len(), 1);
        assert_eq!(row.screened_at_ns, 20);
        assert_eq!(row.tags[0].family, "momentum");

        let row = reached(Some("KR"), Some(5), Some(6)).unwrap();
        assert_eq!(row.status, TagStatus::SessionPassed);
        assert!(row.tags.is_empty() && row.undecided.is_empty());
        assert_eq!(row.as_of_bar_ns, Some(6));

        assert_eq!(
            reached(Some("KR"), None, Some(6)).unwrap().status,
            TagStatus::SessionPassed
        );
        assert_eq!(
            reached(Some("US"), Some(5), None).unwrap().status,
            TagStatus::NoScreen
        );
        assert!(reached(None, Some(5), Some(5)).is_none());
    }
}
