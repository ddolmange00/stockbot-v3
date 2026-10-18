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

use std::cmp::Ordering;
use std::collections::BTreeMap;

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

    /// Its place in the capital order (FLOW-1018 §1-4: grade → role → score → key): a leader and
    /// a neutral entry (×1.0 both) before a follower.
    pub(super) const fn rank(self) -> u8 {
        match self {
            Role::Follower { .. } => 1,
            Role::Leader { .. } | Role::Neutral { .. } => 0,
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
