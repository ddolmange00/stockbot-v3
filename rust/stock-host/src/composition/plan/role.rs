//! The sector role of a tick's entries on the setup-type risk table (`plan/impl/FLOW-1018.md`
//! §1-4, T1.4; 정민님 10-18 4′ "같은 섹터는 강한 쪽 크게"; [`super::SETUP_TYPE_RISK_TIERS_V1`]): an
//! allotment, one cell of the one lookup — not a cut a signal makes (10-13). In each sector of
//! the account the contenders are the tick's entries that passed the gates and the sizing and the
//! account's open lots there; the strongest by 3-month RS against its sector
//! (`rs_3m_vs_sector_pp`, read as an entry's card reads it —
//! `stock_features::score_supply::rs_3m_vs_sector_of`) leads at ×1.0, every other entry follows at
//! ×0.5 [U]. Ties go to the higher score, then the earlier entry key; an open lot (no score) after
//! an entry. A lone contender leads.
//!
//! Never a cut on what is not known: an entry whose sector is unclassified, whose RS is unknown or
//! not finite, or among contenders one of whose RS is unknown, is neutral (×1.0, recorded
//! `sector_rank_unknown` with its cause). An open lot only contends: it is never resized.
//!
//! # The capital order's sector composite (정민님 2026-10-20)
//!
//! When several entries trigger in one tick, within a sector they take capital in rank order: the
//! rank is a weighted composite of three percentiles within the sector — the playbook card's
//! continuous score (`score_ppm`, not its letter) [`COMPOSITE_SCORE_PPM`], the 3-month RS against
//! its sector (`rs_3m_vs_sector_pp`, read as the role reads it) [`COMPOSITE_RS_PPM`] and the
//! instrument's 20-day average turnover (the ADV the liquidity gate reads) [`COMPOSITE_ADV_PPM`].
//! The contenders are the tick's drafts of both sides in the sector whose three inputs are known
//! ([`composites`]); the grade still orders first (정민님 10-13 '등급 순'), the composite within it.
//! An entry with an input unknown has no composite — it orders after the known ones of its grade,
//! its cause recorded (`sector_composite_unknown`, `sector_composite_missing__<CAUSE>`) — and is no
//! peer of the others: unlike the role's `PEER_RS_UNKNOWN`, one unknown entry does not unrank the
//! sector's known ones.
//!
//! # The same-sector holding cap (정민님 2026-10-20)
//!
//! An account holds at most [`SECTOR_HOLD_CAP`] distinct instruments of one sector at once
//! ([`SectorBook`]): held (an open lot), with a working BUY, or sized earlier in the same tick's
//! batch. A new instrument that would be the sixth is refused; an instrument already counted is
//! never refused by the cap (an add to a held name is manage's, not this planner's). The count is
//! state — a sell frees its seat at once. An instrument whose sector is unclassified is neither
//! counted nor capped — never blocked on what is not known — and said so where it could have
//! bound.

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet};

use stock_domain::time::OrderingKey;
use stock_features::score_inputs::Reading;
use stock_position::arbitration::SectorId;

/// A follower's share of its entry's tiered risk, ppm [U].
pub(super) const FOLLOWER_PPM: u32 = 500_000;

/// An entry's sector role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// The strongest of `contenders` in its sector (or alone): ×1.0.
    Leader { contenders: usize },
    /// Another of `contenders` is stronger: ×0.5.
    Follower { contenders: usize },
    /// Not ranked, for `cause` (its number `value`): ×1.0.
    Neutral { cause: &'static str, value: i64 },
}

/// Each entry's role, by candidate id.
pub(super) type Roles = BTreeMap<String, Role>;

impl Role {
    /// An entry the probe did not rank (it passed only on the real pass).
    pub(super) const UNRANKED: Role = Role::Neutral {
        cause: "NOT_RANKED",
        value: 1,
    };

    /// A draft judged alone (`judge_one`, a preview): no contest to rank it in.
    pub(super) const ALONE: Role = Role::Neutral {
        cause: "JUDGED_ALONE",
        value: 1,
    };

    /// Its share of the entry's tiered risk, ppm.
    pub(super) const fn factor_ppm(self) -> u32 {
        match self {
            Role::Follower { .. } => FOLLOWER_PPM,
            Role::Leader { .. } | Role::Neutral { .. } => 1_000_000,
        }
    }

    /// The capital link's record of it: `sector_role_<leader|follower>` = 1 with
    /// `sector_contenders`, or `sector_rank_unknown` = 1 with `sector_rank_missing__<CAUSE>` = its
    /// number.
    pub(super) fn record(self, evidence: &mut Vec<(std::borrow::Cow<'static, str>, i128, u8)>) {
        match self {
            Role::Leader { contenders } | Role::Follower { contenders } => {
                let label = if matches!(self, Role::Leader { .. }) {
                    "sector_role_leader"
                } else {
                    "sector_role_follower"
                };
                evidence.push((label.into(), 1, 0));
                evidence.push((
                    "sector_contenders".into(),
                    i128::try_from(contenders).unwrap_or(i128::MAX),
                    0,
                ));
            }
            Role::Neutral { cause, value } => {
                evidence.push(("sector_rank_unknown".into(), 1, 0));
                evidence.push((
                    format!("sector_rank_missing__{cause}").into(),
                    i128::from(value),
                    0,
                ));
            }
        }
    }
}

/// An entry of the tick that passed the gates and the sizing.
pub(super) struct Contender<'a> {
    /// Its candidate id.
    pub(super) candidate: &'a str,
    /// Its concentration bucket (`Sized::sector`).
    pub(super) sector: &'a SectorId,
    /// Its `rs_3m_vs_sector_pp`, or why there is none.
    pub(super) rs: Reading,
    /// Its card's score, ppm; `None` without one.
    pub(super) score: Option<u32>,
    /// Its entry key.
    pub(super) key: &'a OrderingKey,
}

/// An open lot of the account.
pub(super) struct OpenLot<'a> {
    /// Its position's concentration bucket.
    pub(super) sector: &'a SectorId,
    /// Its instrument's `rs_3m_vs_sector_pp`, or why there is none.
    pub(super) rs: Reading,
}

/// A contender's RS, when known and finite.
fn known(rs: &Reading) -> Option<f64> {
    rs.as_ref().ok().copied().filter(|value| value.is_finite())
}

/// Why a contender's RS is not ranked: the reading's cause, or `RS_NOT_FINITE`.
fn unknown(rs: &Reading) -> (&'static str, i64) {
    match rs {
        Err(why) => (why.code, why.value),
        Ok(_) => ("RS_NOT_FINITE", 1),
    }
}

/// One member of a sector's contest.
#[derive(Clone, Copy)]
enum Member {
    /// The entry at this index of the contenders.
    Entry(usize),
    /// An open lot.
    Lot,
}

/// The roles of `contenders` against each other and the account's `open` lots (module doc);
/// `unclassified` = the bucket of an instrument with no sector.
pub(super) fn assign(
    contenders: &[Contender<'_>],
    open: &[OpenLot<'_>],
    unclassified: &str,
) -> Roles {
    let mut roles = Roles::new();
    let mut sectors: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, contender) in contenders.iter().enumerate() {
        if contender.sector.as_str() == unclassified {
            roles.insert(
                contender.candidate.to_owned(),
                Role::Neutral {
                    cause: "SECTOR_UNKNOWN",
                    value: 1,
                },
            );
            continue;
        }
        sectors
            .entry(contender.sector.as_str())
            .or_default()
            .push(index);
    }
    for (sector, entries) in sectors {
        let lots: Vec<&OpenLot<'_>> = open
            .iter()
            .filter(|lot| lot.sector.as_str() == sector)
            .collect();
        let count = entries.len() + lots.len();
        let peer_unknown = entries
            .iter()
            .map(|index| &contenders[*index].rs)
            .chain(lots.iter().map(|lot| &lot.rs))
            .any(|rs| known(rs).is_none());
        if peer_unknown {
            for index in &entries {
                let contender = &contenders[*index];
                let (cause, value) = if known(&contender.rs).is_none() {
                    unknown(&contender.rs)
                } else {
                    ("PEER_RS_UNKNOWN", 1)
                };
                roles.insert(
                    contender.candidate.to_owned(),
                    Role::Neutral { cause, value },
                );
            }
            continue;
        }
        // Every RS is known: the strongest leads.
        let rs_of = |member: Member| match member {
            Member::Entry(index) => known(&contenders[index].rs),
            Member::Lot => None,
        };
        let stronger = |a: (Member, f64), b: (Member, f64)| -> Ordering {
            a.1.total_cmp(&b.1).then_with(|| match (a.0, b.0) {
                (Member::Entry(x), Member::Entry(y)) => {
                    let (x, y) = (&contenders[x], &contenders[y]);
                    match (x.score, y.score) {
                        (Some(p), Some(q)) => p.cmp(&q),
                        (Some(_), None) => Ordering::Greater,
                        (None, Some(_)) => Ordering::Less,
                        (None, None) => Ordering::Equal,
                    }
                    // The earlier entry key is the stronger.
                    .then_with(|| y.key.cmp(x.key))
                }
                (Member::Entry(_), Member::Lot) => Ordering::Greater,
                (Member::Lot, Member::Entry(_)) => Ordering::Less,
                (Member::Lot, Member::Lot) => Ordering::Equal,
            })
        };
        let leader = entries
            .iter()
            .filter_map(|index| rs_of(Member::Entry(*index)).map(|rs| (Member::Entry(*index), rs)))
            .chain(
                lots.iter()
                    .filter_map(|lot| known(&lot.rs).map(|rs| (Member::Lot, rs))),
            )
            .max_by(|a, b| stronger(*a, *b))
            .map(|(member, _)| member);
        for index in entries {
            let role = match leader {
                Some(Member::Entry(lead)) if lead == index => Role::Leader { contenders: count },
                _ => Role::Follower { contenders: count },
            };
            roles.insert(contenders[index].candidate.to_owned(), role);
        }
    }
    roles
}

// ── The capital order's sector composite (module doc) ───────────────────────

/// The playbook card's score's weight in the sector composite, ppm — an owner decision, not
/// measured ([U] 정민님 2026-10-20, to be measured).
pub(super) const COMPOSITE_SCORE_PPM: u64 = 500_000;
/// The 3-month RS against the sector's weight in the sector composite, ppm ([U] 정민님 2026-10-20,
/// to be measured).
pub(super) const COMPOSITE_RS_PPM: u64 = 300_000;
/// The 20-day average turnover's (ADV) weight in the sector composite, ppm ([U] 정민님 2026-10-20,
/// to be measured).
pub(super) const COMPOSITE_ADV_PPM: u64 = 200_000;

const _: () = assert!(COMPOSITE_SCORE_PPM + COMPOSITE_RS_PPM + COMPOSITE_ADV_PPM == PPM);

/// One ppm.
const PPM: u64 = 1_000_000;

/// One draft of the tick as the composite reads it.
pub(super) struct Ranked<'a> {
    /// Its intent id (a trigger's and a starter's of one candidate differ).
    pub(super) intent: &'a str,
    /// Its instrument's sector (its facts'), or the unclassified bucket.
    pub(super) sector: &'a str,
    /// Its card's `score_ppm`, or why there is none.
    pub(super) score: Result<u32, (&'static str, i64)>,
    /// Its `rs_3m_vs_sector_pp`, or why there is none.
    pub(super) rs: Reading,
    /// Its ADV, raw at the account's money scale, or why there is none.
    pub(super) adv: Result<i64, (&'static str, i64)>,
}

/// A draft's place in its sector (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Composite {
    /// The weighted composite of its three percentiles among the `contenders` of its sector whose
    /// inputs are known, ppm (each percentile, ppm, beside).
    Known {
        ppm: u32,
        contenders: usize,
        score_pct: u32,
        rs_pct: u32,
        adv_pct: u32,
    },
    /// An input is not known, for `cause` (its number `value`).
    Unknown { cause: &'static str, value: i64 },
}

/// Each draft's composite, by intent id; empty when the tick has fewer than two drafts — nothing
/// is ordered then.
pub(super) type Composites = BTreeMap<String, Composite>;

impl Composite {
    /// Its key in the capital order within a grade: a known composite before an unknown one, the
    /// higher first.
    pub(super) const fn order(self) -> (bool, Reverse<u32>) {
        match self {
            Composite::Known { ppm, .. } => (false, Reverse(ppm)),
            Composite::Unknown { .. } => (true, Reverse(0)),
        }
    }

    /// The capital link's record of it: `sector_composite_ppm` with `sector_composite_contenders`
    /// and each percentile, or `sector_composite_unknown` = 1 with
    /// `sector_composite_missing__<CAUSE>` = its number.
    pub(super) fn record(self, evidence: &mut Vec<(std::borrow::Cow<'static, str>, i128, u8)>) {
        match self {
            Composite::Known {
                ppm,
                contenders,
                score_pct,
                rs_pct,
                adv_pct,
            } => {
                evidence.push(("sector_composite_ppm".into(), i128::from(ppm), 6));
                evidence.push((
                    "sector_composite_contenders".into(),
                    i128::try_from(contenders).unwrap_or(i128::MAX),
                    0,
                ));
                evidence.push((
                    "sector_composite_score_pct".into(),
                    i128::from(score_pct),
                    6,
                ));
                evidence.push(("sector_composite_rs_pct".into(), i128::from(rs_pct), 6));
                evidence.push(("sector_composite_adv_pct".into(), i128::from(adv_pct), 6));
            }
            Composite::Unknown { cause, value } => {
                evidence.push(("sector_composite_unknown".into(), 1, 0));
                evidence.push((
                    format!("sector_composite_missing__{cause}").into(),
                    i128::from(value),
                    0,
                ));
            }
        }
    }
}

/// The percentile of `member` among `members` by `cmp` (how one compares to another), ppm: the
/// share below it, ties counted half — `(2·below + tied) / 2(n − 1)`; value-based, so the drafts'
/// order never moves it. A lone member is its sector's top (1.0, as the role's lone contender
/// leads).
fn percentile(member: usize, members: &[usize], cmp: impl Fn(usize, usize) -> Ordering) -> u32 {
    let others = members.len().saturating_sub(1);
    if others == 0 {
        return 1_000_000;
    }
    let (mut below, mut tied) = (0_u64, 0_u64);
    for &other in members.iter().filter(|other| **other != member) {
        match cmp(other, member) {
            Ordering::Less => below += 1,
            Ordering::Equal => tied += 1,
            Ordering::Greater => {}
        }
    }
    let others = u64::try_from(others).unwrap_or(u64::MAX);
    u32::try_from((2 * below + tied) * PPM / (2 * others)).unwrap_or(1_000_000)
}

/// The composites of the tick's `drafts` (module doc); `unclassified` = the bucket of an
/// instrument with no sector. Fewer than two drafts: none.
pub(super) fn composites(drafts: &[Ranked<'_>], unclassified: &str) -> Composites {
    let mut ranks = Composites::new();
    if drafts.len() < 2 {
        return ranks;
    }
    // Each known draft's inputs by index, and the known ones of each sector.
    let mut inputs: BTreeMap<usize, (u32, f64, i64)> = BTreeMap::new();
    let mut sectors: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (index, draft) in drafts.iter().enumerate() {
        let read = if draft.sector == unclassified {
            Err(("SECTOR_UNKNOWN", 1))
        } else {
            draft.score.and_then(|score| {
                let rs = known(&draft.rs).ok_or_else(|| unknown(&draft.rs))?;
                draft.adv.map(|adv| (score, rs, adv))
            })
        };
        match read {
            Ok(read) => {
                inputs.insert(index, read);
                sectors.entry(draft.sector).or_default().push(index);
            }
            Err((cause, value)) => {
                ranks.insert(draft.intent.to_owned(), Composite::Unknown { cause, value });
            }
        }
    }
    for members in sectors.values() {
        for &member in members {
            let score_pct = percentile(member, members, |a, b| inputs[&a].0.cmp(&inputs[&b].0));
            let rs_pct = percentile(member, members, |a, b| {
                inputs[&a].1.total_cmp(&inputs[&b].1)
            });
            let adv_pct = percentile(member, members, |a, b| inputs[&a].2.cmp(&inputs[&b].2));
            let weighted = COMPOSITE_SCORE_PPM * u64::from(score_pct)
                + COMPOSITE_RS_PPM * u64::from(rs_pct)
                + COMPOSITE_ADV_PPM * u64::from(adv_pct);
            ranks.insert(
                drafts[member].intent.to_owned(),
                Composite::Known {
                    ppm: u32::try_from(weighted / PPM).unwrap_or(1_000_000),
                    contenders: members.len(),
                    score_pct,
                    rs_pct,
                    adv_pct,
                },
            );
        }
    }
    ranks
}

// ── The same-sector holding cap (module doc) ────────────────────────────────

/// The distinct instruments one account holds — an open lot, a working BUY, or sized earlier in
/// the tick's batch — in one sector at once (정민님 2026-10-20).
pub const SECTOR_HOLD_CAP: usize = 5;

/// The account's instruments counted by sector (module doc): built from its held lots and working
/// BUYs, then each instrument the tick sizes. Cloned for a probe, so the probe takes no seat.
#[derive(Clone, Debug, Default)]
pub(super) struct SectorBook {
    /// The counted instruments of each sector.
    counted: BTreeMap<String, BTreeSet<String>>,
    /// Held or working instruments whose sector is unclassified: not counted.
    uncounted: BTreeSet<String>,
}

/// What the cap makes of a new entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Seat {
    /// Its instrument is counted already (held, working, or sized earlier): never capped.
    Counted,
    /// A seat of its sector, `held` counted there before it and `uncounted` held of no sector.
    Taken { held: usize, uncounted: usize },
    /// The sector's seats are full: refused.
    Full { sector: String, held: usize },
    /// Its instrument has no sector: not capped; `total` counted and uncounted in every sector.
    Unclassified { total: usize },
}

impl SectorBook {
    /// Counts `instrument`, held or working, in `sector` (`None` = unclassified: not counted).
    pub(super) fn hold(&mut self, instrument: &str, sector: Option<&SectorId>) {
        if self.knows(instrument) {
            return;
        }
        match sector {
            Some(sector) => {
                self.counted
                    .entry(sector.as_str().to_owned())
                    .or_default()
                    .insert(instrument.to_owned());
            }
            None => {
                self.uncounted.insert(instrument.to_owned());
            }
        }
    }

    /// Whether `instrument` is counted, or held of no sector.
    fn knows(&self, instrument: &str) -> bool {
        self.uncounted.contains(instrument)
            || self
                .counted
                .values()
                .any(|instruments| instruments.contains(instrument))
    }

    /// The seat a new entry of `instrument` in `sector` (`None` = unclassified) would take.
    pub(super) fn seat(&self, instrument: &str, sector: Option<&SectorId>) -> Seat {
        if self.knows(instrument) {
            return Seat::Counted;
        }
        let Some(sector) = sector else {
            let counted: usize = self.counted.values().map(BTreeSet::len).sum();
            return Seat::Unclassified {
                total: counted + self.uncounted.len(),
            };
        };
        let held = self.counted.get(sector.as_str()).map_or(0, BTreeSet::len);
        if held >= SECTOR_HOLD_CAP {
            return Seat::Full {
                sector: sector.as_str().to_owned(),
                held,
            };
        }
        Seat::Taken {
            held,
            uncounted: self.uncounted.len(),
        }
    }

    /// `instrument`, sized in `sector` this tick, takes its seat (one of no sector takes none).
    pub(super) fn take(&mut self, instrument: &str, sector: Option<&SectorId>) {
        if sector.is_some() {
            self.hold(instrument, sector);
        }
    }
}

impl Seat {
    /// The refusal's condition when the sector is full.
    pub(super) fn refusal(&self) -> Option<String> {
        match self {
            Seat::Full { sector, held } => Some(format!(
                "SECTOR_HOLD_CAP{{sector={sector},held={held}}}: the account holds or is buying \
                 {held} instruments of {sector} (open lots, working BUYs, sized earlier this \
                 tick), at most {SECTOR_HOLD_CAP} at once — a new name waits for a seat; an add \
                 to a held one is not capped"
            )),
            Seat::Counted | Seat::Taken { .. } | Seat::Unclassified { .. } => None,
        }
    }

    /// The capital link's record of a seat taken: `sector_hold_count` = its sector's counted
    /// instruments before it (when any), `sector_hold_uncounted` = held instruments of no sector
    /// when they could have filled the cap; an entry of no sector, `sector_hold_cap_unknown` = 1
    /// with `sector_hold_cap_missing__SECTOR_UNKNOWN` = 1 when the account counts enough to have
    /// filled it.
    pub(super) fn record(&self, evidence: &mut Vec<(std::borrow::Cow<'static, str>, i128, u8)>) {
        let count = |n: usize| i128::try_from(n).unwrap_or(i128::MAX);
        match self {
            Seat::Taken { held, uncounted } => {
                if *held > 0 {
                    evidence.push(("sector_hold_count".into(), count(*held), 0));
                }
                if *uncounted > 0 && held + uncounted >= SECTOR_HOLD_CAP {
                    evidence.push(("sector_hold_uncounted".into(), count(*uncounted), 0));
                }
            }
            Seat::Unclassified { total } if *total >= SECTOR_HOLD_CAP => {
                evidence.push(("sector_hold_cap_unknown".into(), 1, 0));
                evidence.push(("sector_hold_cap_missing__SECTOR_UNKNOWN".into(), 1, 0));
            }
            Seat::Counted | Seat::Full { .. } | Seat::Unclassified { .. } => {}
        }
    }
}
