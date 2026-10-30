//! Golden: the runner's VI reader (`composition/vi.rs` `LakeVi`) over rows the
//! collector's writer (`stock_stream::vi::ViWriter`) committed, and the
//! `STRATEGY.md` §5-1 X-3 hold it feeds (`vi_hold`).
//!
//! What is pinned: the first answers of a day vouch for nothing until 60 s of
//! clear answers stand; a VI in force holds; the hold runs 60 s from the first
//! clear answer after it (the latest instant the VI may have ended) and ends
//! exactly then; an answer the runner could not have known yet is not read;
//! a correction of an answer replaces it once knowable; a silent poll (no row
//! for 30 s), an unreadable answer, no row at all and an unreadable partition
//! are each unknown — and unknown holds; a gap longer than 30 s restarts the
//! clear run, 90 s between two answers inside 09:01–15:15 Seoul (the window
//! whose VIs all lasted 121 s or more); the US has no VI; and `LakeQuotes`
//! answers the same.

use std::path::{Path, PathBuf};

use serde_json::json;
use stock_domain::market::MarketId;
use stock_host::composition::quotes::LakeQuotes;
use stock_host::composition::runner::QuoteSource;
use stock_host::composition::vi::{
    LakeVi, VI_MAX_AGE_NS, VI_RESUME_HOLD_NS, ViHold, ViState, ViUnknown, vi_hold, vi_state_at,
};
use stock_stream::config::SessionSpec;
use stock_stream::vi::{
    VI_STATE_DATASET, ViRow, ViWriter, parse_kr_vi, vi_commit_units, vi_partition,
};

const NS: i64 = 1_000_000_000;
const SAMSUNG: &str = "005930";
/// 2026-09-22 10:00:00 KST.
const T0: i64 = 1_790_038_800 * NS;

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("vi")
            .join(format!("{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The poll's answer at `at`: `vi_cls_code` as given (`None` = the field
/// absent: an unreadable answer).
fn answer(instrument: &str, at: i64, code: Option<&str>) -> ViRow {
    let output = match code {
        Some(code) => json!({"vi_cls_code": code, "ovtm_vi_cls_code": "N"}),
        None => json!({"stck_prpr": "71500"}),
    };
    parse_kr_vi(&json!({"rt_cd": "0", "output": output}), instrument, at).expect("row")
}

/// Commits `rows` as the collector's writer does.
fn commit(root: &Path, rows: Vec<ViRow>) {
    let session = SessionSpec::resolve(MarketId::Kr, "2026-09-22", true, false).expect("session");
    let mut writer = ViWriter::new(root, "vi-golden");
    for unit in vi_commit_units(rows, &session, 16).expect("units") {
        writer.commit(&unit).expect("commit");
    }
}

/// Clear answers every 10 s over `[from, to]`.
fn clear_every_10s(from: i64, to: i64) -> Vec<ViRow> {
    (0..)
        .map(|k| from + k * 10 * NS)
        .take_while(|at| *at <= to)
        .map(|at| answer(SAMSUNG, at, Some("N")))
        .collect()
}

/// A day of answers: clear from 10:00:00, a VI in force at 10:01:00–10:02:50,
/// clear again from 10:03:00 to 10:06:00.
fn day_with_a_vi() -> Vec<ViRow> {
    let mut rows = clear_every_10s(T0, T0 + 50 * NS);
    rows.extend(
        (0..12)
            .map(|k| T0 + 60 * NS + k * 10 * NS)
            .map(|at| answer(SAMSUNG, at, Some("1"))),
    );
    rows.extend(clear_every_10s(T0 + 180 * NS, T0 + 360 * NS));
    rows
}

/// The X-3 hold at each instant of a day with a VI, read from the lake.
#[test]
fn the_hold_follows_the_polled_answers_through_a_vi_and_its_resume() {
    let lake = Temp::new("day");
    commit(&lake.0, day_with_a_vi());
    let mut vi = LakeVi::new(&lake.0);
    let mut at = |instant: i64| vi.vi(MarketId::Kr, SAMSUNG, instant);

    // Before the first answer is known: nothing.
    assert_eq!(
        at(T0 - 1),
        ViState::Unknown {
            why: ViUnknown::NoObservation
        }
    );
    // The day's first answers vouch for nothing before them: a VI could have
    // ended just before 10:00:00 unseen, so the 60 s run from there.
    let first = at(T0 + 5 * NS);
    assert_eq!(
        first,
        ViState::Clear {
            last_active_ns: Some(T0)
        }
    );
    assert_eq!(
        vi_hold(first, T0 + 5 * NS),
        Some(ViHold::Resuming { ended_ns: T0 })
    );
    assert_eq!(
        vi_hold(at(T0 + 59 * NS), T0 + 59 * NS).map(|_| ()),
        Some(())
    );
    // At 10:01:00 the VI answer is known: in force.
    assert_eq!(at(T0 + 60 * NS), ViState::Active);
    assert_eq!(vi_hold(ViState::Active, T0 + 60 * NS), Some(ViHold::Active));
    assert_eq!(at(T0 + 175 * NS), ViState::Active, "the 10:02:50 answer");
    // 10:03:00: clear; the VI may have run until then — the hold to 10:04:00.
    let resumed = at(T0 + 185 * NS);
    assert_eq!(
        resumed,
        ViState::Clear {
            last_active_ns: Some(T0 + 180 * NS)
        }
    );
    let last_held = T0 + 180 * NS + VI_RESUME_HOLD_NS - 1;
    assert_eq!(
        vi_hold(at(last_held), last_held),
        Some(ViHold::Resuming {
            ended_ns: T0 + 180 * NS
        })
    );
    let free = T0 + 180 * NS + VI_RESUME_HOLD_NS;
    assert_eq!(vi_hold(at(free), free), None, "60 s after: new risk may go");
    // The poll went silent after 10:06:00: unknown 30 s later, and held.
    let silent = T0 + 360 * NS + VI_MAX_AGE_NS + 1;
    let stale = at(silent);
    assert_eq!(
        stale,
        ViState::Unknown {
            why: ViUnknown::Stale
        }
    );
    assert_eq!(
        vi_hold(stale, silent),
        Some(ViHold::Unknown(ViUnknown::Stale))
    );
    // The US has no VI.
    assert_eq!(vi.vi(MarketId::Us, "AAPL", free), ViState::NotApplicable);
    assert_eq!(vi_hold(ViState::NotApplicable, free), None);
}

/// What the runner could not have known is not read: an answer received
/// after the instant asked; a correction (revision 1) replaces its answer once
/// knowable; an unreadable newest answer is unknown; a gap longer than 90 s
/// inside 09:01–15:15 Seoul, or 30 s outside it, restarts the clear run, and
/// the hold with it.
#[test]
fn only_knowable_answers_are_read_and_gaps_restart_the_clear_run() {
    let mut late = answer(SAMSUNG, T0 + 70 * NS, Some("1"));
    late.pit_available_at_ns = T0 + 80 * NS;
    late.ingested_at_ns = T0 + 80 * NS;
    let mut rows = clear_every_10s(T0, T0 + 60 * NS);
    rows.push(late);
    assert_eq!(
        vi_state_at(&rows, T0 + 75 * NS),
        ViState::Clear {
            last_active_ns: Some(T0)
        },
        "the 10:01:10 VI answer is not known until 10:01:20"
    );
    assert_eq!(vi_state_at(&rows, T0 + 80 * NS), ViState::Active);

    let mut corrected = clear_every_10s(T0, T0 + 60 * NS);
    let correction = ViRow {
        revision: 1,
        pit_available_at_ns: T0 + 65 * NS,
        ingested_at_ns: T0 + 65 * NS,
        ..answer(SAMSUNG, T0 + 60 * NS, Some("2"))
    };
    corrected.push(correction);
    assert_eq!(
        vi_state_at(&corrected, T0 + 64 * NS),
        ViState::Clear {
            last_active_ns: Some(T0)
        }
    );
    assert_eq!(vi_state_at(&corrected, T0 + 65 * NS), ViState::Active);

    let mut unreadable = clear_every_10s(T0, T0 + 60 * NS);
    unreadable.push(answer(SAMSUNG, T0 + 70 * NS, None));
    assert_eq!(
        vi_state_at(&unreadable, T0 + 70 * NS),
        ViState::Unknown {
            why: ViUnknown::Unreadable
        }
    );
    // An unreadable answer inside the run breaks it like a gap.
    unreadable.push(answer(SAMSUNG, T0 + 80 * NS, Some("N")));
    assert_eq!(
        vi_state_at(&unreadable, T0 + 80 * NS),
        ViState::Clear {
            last_active_ns: Some(T0 + 80 * NS)
        }
    );

    // 10:00:00–10:01:00 clear, silent until 10:02:31, clear again.
    let mut gap = clear_every_10s(T0, T0 + 60 * NS);
    gap.extend(clear_every_10s(T0 + 151 * NS, T0 + 171 * NS));
    assert_eq!(
        vi_state_at(&gap, T0 + 171 * NS),
        ViState::Clear {
            last_active_ns: Some(T0 + 151 * NS)
        },
        "91 s of silence: a VI could have come and gone in it"
    );
    // Inside 09:01–15:15 no VI measured lasted under 121 s: 40 s and 90 s keep the run.
    for silence in [40, 90] {
        let mut close = clear_every_10s(T0, T0 + 60 * NS);
        close.extend(clear_every_10s(
            T0 + (60 + silence) * NS,
            T0 + (80 + silence) * NS,
        ));
        assert_eq!(
            vi_state_at(&close, T0 + (80 + silence) * NS),
            ViState::Clear {
                last_active_ns: Some(T0)
            },
            "{silence} s between answers inside the window keeps the run"
        );
    }
    // Past 15:15 the closing call cuts VIs short: 30 s again, 15:14:30 → 15:15:30 restarts.
    let late = T0 + (5 * 3600 + 14 * 60 + 30) * NS;
    let mut rows = clear_every_10s(late - 60 * NS, late);
    rows.extend(clear_every_10s(late + 60 * NS, late + 80 * NS));
    assert_eq!(
        vi_state_at(&rows, late + 80 * NS),
        ViState::Clear {
            last_active_ns: Some(late + 60 * NS)
        },
        "60 s across 15:15 restarts the run"
    );
    // Before 09:01 too: 09:00:30 → 09:01:30 restarts.
    let early = T0 - (58 * 60 + 30) * NS;
    let mut rows = vec![answer(SAMSUNG, early - 60 * NS, Some("N"))];
    rows.extend(clear_every_10s(early, early + 20 * NS));
    assert_eq!(
        vi_state_at(&rows, early + 20 * NS),
        ViState::Clear {
            last_active_ns: Some(early)
        },
        "60 s from 09:00:30 restarts the run"
    );
}

/// A partition that cannot be read is unknown — new risk holds, and the read
/// is tried again at the next instant; `LakeQuotes` answers the reader's state
/// below the same root.
#[test]
fn an_unreadable_partition_is_unknown_and_lake_quotes_reads_the_same_state() {
    let lake = Temp::new("broken");
    let partition = vi_partition(MarketId::Kr, "2026-09-22", SAMSUNG, 16).expect("partition");
    let dir = lake.0.join(VI_STATE_DATASET).join(&partition);
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("CURRENT"), b"not a generation").expect("current");
    let mut vi = LakeVi::new(&lake.0);
    assert_eq!(
        vi.vi(MarketId::Kr, SAMSUNG, T0),
        ViState::Unknown {
            why: ViUnknown::LakeUnreadable
        }
    );

    let good = Temp::new("quotes");
    commit(&good.0, day_with_a_vi());
    let mut quotes = LakeQuotes::with_buckets(&good.0, 16).expect("reader");
    assert_eq!(
        quotes.vi(MarketId::Kr, SAMSUNG, T0 + 60 * NS),
        ViState::Active
    );
    assert_eq!(
        quotes.vi(MarketId::Kr, "000660", T0 + 60 * NS),
        ViState::Unknown {
            why: ViUnknown::NoObservation
        },
        "an instrument the poll never answered for"
    );
}

/// D-5-BAND-VI: the broker's own daily limits are today's newest knowable
/// row that states both (`vi_state.v2`) — a row without them is passed
/// over, the US has none — and the lake quote source answers the same.
#[test]
fn the_brokers_daily_limits_are_the_newest_row_that_states_them() {
    use stock_domain::numeric::Price;
    use stock_execution::PriceBand;

    let lake = Temp::new("limits");
    let priced = |at: i64, upper: &str| {
        parse_kr_vi(
            &json!({"rt_cd": "0", "output": {
                "vi_cls_code": "N", "ovtm_vi_cls_code": "N",
                "stck_sdpr": "71000", "stck_mxpr": upper, "stck_llam": "49700"
            }}),
            SAMSUNG,
            at,
        )
        .expect("row")
    };
    commit(
        &lake.0,
        vec![
            priced(T0, "92300"),
            answer(SAMSUNG, T0 + 10 * NS, Some("N")),
            priced(T0 + 20 * NS, "92200"),
        ],
    );
    let band = |upper: i64| {
        Some(PriceBand {
            lower: Price::new(49_700, 0).expect("price"),
            upper: Price::new(upper, 0).expect("price"),
        })
    };
    let mut vi = LakeVi::new(&lake.0);
    assert_eq!(vi.broker_limits(MarketId::Kr, SAMSUNG, T0 - 1), None);
    assert_eq!(
        vi.broker_limits(MarketId::Kr, SAMSUNG, T0 + 10 * NS),
        band(92_300),
        "the newer row without them is passed over"
    );
    assert_eq!(
        vi.broker_limits(MarketId::Kr, SAMSUNG, T0 + 20 * NS),
        band(92_200)
    );
    assert_eq!(vi.broker_limits(MarketId::Us, SAMSUNG, T0 + 20 * NS), None);
    let mut quotes = LakeQuotes::with_buckets(&lake.0, 16).expect("reader");
    assert_eq!(
        quotes.broker_limits(MarketId::Kr, SAMSUNG, T0 + 20 * NS),
        band(92_200)
    );
}
