//! The standing capital rank of an account's ready candidates (정민님 2026-10-21 "몇분에 걸쳐
//! 흩어져 신호가 들어와도 … 미리 순위를 정해둬야지"): the order the planner arbitrates one tick
//! in — the card's grade, the sector composite, the score — taken over every ready candidate of
//! the account beforehand, so a trigger minutes after another does not win the cash by being
//! first.
//!
//! # The table
//!
//! The runner ranks the account's ready candidates — open, a scenario attached, waiting for or
//! at their entry (`SCENARIO_READY` with `WATCH`, `ARMED` or `TRIGGERED`), not parked by the
//! grade floor, not on an instrument the account holds or buys — by [`standing_order`]: the
//! preview card's grade (A → D; no card = B, as the planner's `grade_order`), then the sector
//! composite of [`super::role::composites`] — card score 50 · 3-month RS against the sector 30
//! · ADV 20, each a percentile among the table's candidates of the sector, an input unknown after
//! the known ones of its grade with its cause — then the score (none last), then the candidate
//! id (no entry key exists before a trigger). The table is a pure function of its inputs: the
//! runner keeps it while the candidate set and their preview keys stand.
//!
//! # Holds
//!
//! Each entry carries what it sets aside ([`RankHold`]): a candidate still waiting within reach
//! of its entry line holds its **first tranche's** money — the planner's own gate-4/5 sizing on
//! its frozen scenario (`super::hold_request`; FIX-1025 C5, D6, 정민님 O3 10-25: the legs hold
//! nothing until they come within one ATR, as an open lot's, reversing 2026-10-22's whole plan) —
//! and one out of reach, unsized or refused by its own card holds nothing, its cause stated.
//!
//! # The first tranche
//!
//! In the capital order each request's first tranche takes the account's free cash — net of the
//! open lots' plan reservation (the runner's `plan_reserve`) — its betters left, less the holds
//! above it; short of it the request buys the whole shares that cash pays (`cash_clipped_from_qty`),
//! and under one share it is refused [`RANK_RESERVED`] when holders above take the room, else
//! [`SIZE_BELOW_MIN`]. Whether the whole plan (the legs, a starter's main entry) fits is recorded
//! (`plan_fits_cash`), never a refusal (`GATE_PLAN_UNFUNDED` was until 10-25). Pyramid adds above
//! the entry are never part of a plan. The planner drops, as it judges a draft, the holds of the
//! tick's own drafts (one tick keeps its arbitration), of an instrument the account holds or buys,
//! and of a sector's holders past the seats [`super::SECTOR_HOLD_CAP`] leaves
//! ([`RankTable::reserved_above`]).

use std::collections::{BTreeMap, BTreeSet};

use stock_domain::candidate::CandidateId;
use stock_features::score_inputs::Reading;
use stock_position::arbitration::SectorId;

use super::SECTOR_HOLD_CAP;
use super::role::{self, Seat, SectorBook};

/// What one ranked candidate sets aside for its entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RankHold {
    /// Its first tranche's money (the request), raw at the account's money scale.
    Holds(i128),
    /// It holds nothing, for this cause (`RANK_OUT_OF_REACH`, `RANK_UNSIZED`, …).
    Clear(&'static str),
}

/// One candidate of the standing table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RankEntry {
    /// The candidate.
    pub candidate: CandidateId,
    /// Its sector (`None` = unclassified: never capped, as the sector cap).
    pub sector: Option<SectorId>,
    /// What it sets aside.
    pub hold: RankHold,
}

/// An account's standing capital rank (module doc), best first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RankTable {
    entries: Vec<RankEntry>,
    position: BTreeMap<String, usize>,
}

/// What the holds above one draft come to ([`RankTable::reserved_above`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Above {
    /// The draft's rank, 1 = the best.
    pub(super) rank: usize,
    /// The holders above it that hold.
    pub(super) holders: usize,
    /// Their holds summed, raw at the account's money scale.
    pub(super) reserved: i128,
    /// The best-ranked of them: the competing opportunity a refusal names.
    pub(super) first: Option<CandidateId>,
}

impl RankTable {
    /// The table of `entries`, in rank order. A candidate listed twice keeps its first place.
    pub fn new(entries: Vec<RankEntry>) -> RankTable {
        let mut position = BTreeMap::new();
        let mut kept = Vec::with_capacity(entries.len());
        for entry in entries {
            if position.contains_key(entry.candidate.as_str()) {
                continue;
            }
            position.insert(entry.candidate.as_str().to_owned(), kept.len());
            kept.push(entry);
        }
        RankTable {
            entries: kept,
            position,
        }
    }

    /// The entries, best first.
    pub fn entries(&self) -> &[RankEntry] {
        &self.entries
    }

    /// `candidate`'s rank, 1 = the best; `None` when the table does not hold it.
    pub fn rank_of(&self, candidate: &str) -> Option<usize> {
        self.position.get(candidate).map(|index| index + 1)
    }

    /// The holds above `candidate` (module doc, "Holds"): every better-ranked entry that holds,
    /// except one of `tick` (the tick's own drafts), one on `instrument` itself or an instrument
    /// `occupied` (held or buying), an instrument counted already above (one position per
    /// instrument), and a sector's holders past the seats `book` leaves it. `None` when the table
    /// does not rank `candidate`.
    pub(super) fn reserved_above(
        &self,
        (candidate, instrument): (&str, &str),
        tick: &BTreeSet<String>,
        occupied: &dyn Fn(&str) -> bool,
        book: &SectorBook,
    ) -> Option<Above> {
        let rank = self.rank_of(candidate)?;
        let mut above = Above {
            rank,
            holders: 0,
            reserved: 0,
            first: None,
        };
        let mut instruments: BTreeSet<&str> = BTreeSet::new();
        let mut seats: BTreeMap<&str, usize> = BTreeMap::new();
        for entry in &self.entries[..rank - 1] {
            let RankHold::Holds(money) = entry.hold else {
                continue;
            };
            let held = entry.candidate.instrument_id();
            if tick.contains(entry.candidate.as_str())
                || held == instrument
                || occupied(held)
                || !instruments.insert(held)
            {
                continue;
            }
            match book.seat(held, entry.sector.as_ref()) {
                Seat::Full { .. } => continue,
                Seat::Taken { held: count, .. } => {
                    let sector = entry.sector.as_ref().map_or("", SectorId::as_str);
                    let taken = seats.entry(sector).or_insert(count);
                    if *taken >= SECTOR_HOLD_CAP {
                        continue;
                    }
                    *taken += 1;
                }
                Seat::Counted | Seat::Unclassified { .. } => {}
            }
            above.holders += 1;
            above.reserved = above.reserved.saturating_add(money);
            if above.first.is_none() {
                above.first = Some(entry.candidate.clone());
            }
        }
        Some(above)
    }
}

/// One ready candidate as the standing order reads it ([`standing_order`]).
pub struct RankInput<'a> {
    /// Its candidate id.
    pub candidate: &'a str,
    /// Its instrument's sector, or the unclassified bucket.
    pub sector: &'a str,
    /// Its preview card's grade letter (`A`–`D`); `None` without a card (the base grade B).
    pub grade: Option<&'a str>,
    /// Its preview card's `score_ppm`, or why there is none.
    pub score: Result<u32, (&'static str, i64)>,
    /// Its `rs_3m_vs_sector_pp`, or why there is none.
    pub rs: Reading,
    /// Its ADV, raw at the account's money scale, or why there is none.
    pub adv: Result<i64, (&'static str, i64)>,
}

/// The grade's place: A 0 · B 1 · C 2 · D 3; none (or a letter outside) is B, as the planner's.
fn grade_index(grade: Option<&str>) -> u8 {
    match grade {
        Some("A") => 0,
        Some("C") => 2,
        Some("D") => 3,
        _ => 1,
    }
}

/// The standing order of `inputs` (module doc, "The table"): their indexes, best first;
/// `unclassified` = the bucket of an instrument with no sector.
pub fn standing_order(inputs: &[RankInput<'_>], unclassified: &str) -> Vec<usize> {
    let ranked: Vec<role::Ranked<'_>> = inputs
        .iter()
        .map(|input| role::Ranked {
            intent: input.candidate,
            sector: input.sector,
            score: input.score,
            rs: input.rs.clone(),
            adv: input.adv,
        })
        .collect();
    let composites = role::composites(&ranked, unclassified);
    let key = |input: &RankInput<'_>| {
        let (unknown, composite) = composites
            .get(input.candidate)
            .map_or((true, std::cmp::Reverse(0)), |composite| composite.order());
        let score = input.score.ok();
        (
            grade_index(input.grade),
            unknown,
            composite,
            std::cmp::Reverse(score.unwrap_or(0)),
            score.is_none(),
        )
    };
    let mut order: Vec<usize> = (0..inputs.len()).collect();
    order.sort_by(|&left, &right| {
        key(&inputs[left])
            .cmp(&key(&inputs[right]))
            .then_with(|| inputs[left].candidate.cmp(inputs[right].candidate))
    });
    order
}

/// The capital link's numbers of a granted draft the table ranks: `standing_rank`,
/// `reserved_above` (the holds above it) and `cash_after_rank` (the cash its request was judged
/// against: the account's free cash less the tick's earlier requests and those holds).
pub(super) fn record(
    above: &Above,
    cash_after: i128,
    scale: u8,
    evidence: &mut Vec<(std::borrow::Cow<'static, str>, i128, u8)>,
) {
    evidence.push((
        "standing_rank".into(),
        i128::try_from(above.rank).unwrap_or(i128::MAX),
        0,
    ));
    evidence.push((
        "standing_holders_above".into(),
        i128::try_from(above.holders).unwrap_or(i128::MAX),
        0,
    ));
    evidence.push(("reserved_above".into(), above.reserved, scale));
    evidence.push(("cash_after_rank".into(), cash_after, scale));
}

/// The refusal's condition (`GATE_RANK_RESERVED{rank=…,above=…,reserved=…}`): the request does
/// not fit the cash the better-ranked holders leave.
pub(super) fn condition(above: &Above, cash: i128, requested: i128) -> String {
    let first = above
        .first
        .as_ref()
        .map_or("none", |candidate| candidate.as_str());
    format!(
        "{RANK_RESERVED}{{rank={},above={},reserved={}}}: the request of {requested} buys not one \
         share of the free cash of {cash} less the first tranches of the {} better-ranked \
         candidates waiting near their entry lines ({}; the best {first}) — it waits for cash, a \
         better one \
         leaving or entering frees its hold",
        above.rank, above.holders, above.reserved, above.holders, above.reserved,
    )
}

/// The refusal's code (module doc).
pub const RANK_RESERVED: &str = "GATE_RANK_RESERVED";

/// The size refusal's condition (`GATE_SIZE_BELOW_MIN{requested=…,cash=…}`, module doc "The first
/// tranche"): the `cash` the first tranche may take buys not one share of its `requested`.
pub(super) fn below_min(requested: i128, cash: i128) -> String {
    format!(
        "{SIZE_BELOW_MIN}{{requested={requested},cash={}}}: the {cash} the open lots' plans and \
         the tick's earlier entries leave buys not one share of the entry of {requested} — it \
         waits for cash",
        cash.max(0),
    )
}

/// The size refusal's code (module doc, "The first tranche"; FIX-1025 C5 — `SIZE_BELOW_MIN` in
/// the plan, the gate owner's prefix here).
pub const SIZE_BELOW_MIN: &str = "GATE_SIZE_BELOW_MIN";
