//! A broker holding answer that would take shares away from a lot is believed only when a second
//! answer confirms it (LIVE-3b, lead 2026-10-25: "holdings lag must never close or shrink a lot").
//!
//! A holdings answer can lag the fills: right after a buy fills, the venue's balance may still
//! state the shares before it — fewer, or none. Taken at once, that answer would restate the lot
//! down, close it, or cap its protective sell at shares the account does hold. So an answer
//! stating fewer shares than the lot's book is held as the first of two: it counts — the lot's
//! restatement (step ④¾) and its sell ceiling — only once a later, distinct answer, its own
//! instant at least [`CONFIRM_AFTER_NS`] after the first's, states the same or fewer shares and
//! no fill of the pair reached the ledger after the first answer's instant (the second's own
//! guard already refuses a fill after its instant: its stamp then states no quantity). Until then
//! the lot keeps its book, its stop and every protective rule.
//!
//! Ten seconds is two periods of the Toss account refresh (`ACCOUNT_REFRESH`, 5 s). Whatever a
//! venue's cadence, the two answers are told apart by their own instants (`as_of_ns`), so one
//! answer seen on many ticks is never two. In memory only: a restart starts over, and a pass that
//! cannot judge the lot (its reads stale, its answer lapsed, a fill since) drops the first answer
//! — either only waits longer.

use std::collections::{BTreeMap, BTreeSet};

/// How much later than the first answer the confirming one must be, by the answers' own instants.
pub(super) const CONFIRM_AFTER_NS: i64 = 10 * 1_000_000_000;

/// What one answer does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Confirm {
    /// Not confirmed: the first answer held is `first_as_of_ns`, stating `first_qty`.
    Held { first_as_of_ns: i64, first_qty: i64 },
    /// Confirmed: the answer counts.
    Confirmed,
}

#[derive(Clone, Copy, Debug)]
enum State {
    First { as_of_ns: i64, qty: i64 },
    Confirmed { qty: i64 },
}

/// The short answers, by key (`<position>:short`).
#[derive(Debug, Default)]
pub(super) struct HoldingConfirm {
    states: BTreeMap<String, State>,
    seen: BTreeSet<String>,
}

impl HoldingConfirm {
    /// The answer as of `as_of_ns` states `qty` shares where the lot's book is more.
    ///
    /// Confirmed when a held first answer is at least [`CONFIRM_AFTER_NS`] older, this one states
    /// no more shares than it, and `settled_since(first_as_of_ns)` says no fill of the pair
    /// reached the ledger since it; or when this answer states exactly what the last confirmed
    /// one did (the same short, still the broker's). Otherwise this answer becomes the first —
    /// the first one ever, one stating other shares than a confirmed one, more shares than the
    /// held first, or a held first a fill since voids — or the held first stays (an answer too
    /// soon after it, or that answer read again).
    pub(super) fn short(
        &mut self,
        key: &str,
        as_of_ns: i64,
        qty: i64,
        settled_since: impl FnOnce(i64) -> bool,
    ) -> Confirm {
        self.seen.insert(key.to_owned());
        let next = match self.states.get(key).copied() {
            Some(State::Confirmed { qty: confirmed }) if confirmed == qty => {
                return Confirm::Confirmed;
            }
            Some(State::First {
                as_of_ns: first,
                qty: first_qty,
            }) if as_of_ns < first.saturating_add(CONFIRM_AFTER_NS) => {
                return Confirm::Held {
                    first_as_of_ns: first,
                    first_qty,
                };
            }
            Some(State::First {
                as_of_ns: first,
                qty: first_qty,
            }) if qty <= first_qty && settled_since(first) => State::Confirmed { qty },
            _ => State::First { as_of_ns, qty },
        };
        self.states.insert(key.to_owned(), next);
        match next {
            State::Confirmed { .. } => Confirm::Confirmed,
            State::First { as_of_ns, qty } => Confirm::Held {
                first_as_of_ns: as_of_ns,
                first_qty: qty,
            },
        }
    }

    /// Whether the last pass confirmed `key`'s short answer.
    pub(super) fn confirmed(&self, key: &str) -> bool {
        matches!(self.states.get(key), Some(State::Confirmed { .. }))
    }

    /// Ends a pass: every key no answer of this pass judged is dropped — the lot's answer states
    /// its book or more again (a lagging answer, then a correct one: no change), it states no
    /// quantity (a fill since), or the lot is gone.
    pub(super) fn end_pass(&mut self) {
        let seen = std::mem::take(&mut self.seen);
        self.states.retain(|key, _| seen.contains(key));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = 1_000_000_000;

    fn held(first_as_of_ns: i64, first_qty: i64) -> Confirm {
        Confirm::Held {
            first_as_of_ns,
            first_qty,
        }
    }

    #[test]
    fn one_short_answer_is_held_and_the_same_answer_again_confirms_nothing() {
        let mut confirm = HoldingConfirm::default();
        assert_eq!(confirm.short("p", 100 * S, 0, |_| true), held(100 * S, 0));
        confirm.end_pass();
        // The same answer read again, and one 9 s later: still the first.
        assert_eq!(confirm.short("p", 100 * S, 0, |_| true), held(100 * S, 0));
        confirm.end_pass();
        assert_eq!(confirm.short("p", 109 * S, 0, |_| true), held(100 * S, 0));
        confirm.end_pass();
        assert!(!confirm.confirmed("p"));
        // 10 s later, no fill since: confirmed, and it stays while the broker says the same.
        assert_eq!(confirm.short("p", 110 * S, 0, |_| true), Confirm::Confirmed);
        confirm.end_pass();
        assert!(confirm.confirmed("p"));
        assert_eq!(
            confirm.short("p", 111 * S, 0, |_| false),
            Confirm::Confirmed
        );
    }

    #[test]
    fn more_shares_or_a_fill_since_the_first_answer_starts_over() {
        let mut confirm = HoldingConfirm::default();
        confirm.short("p", 100 * S, 10, |_| true);
        confirm.end_pass();
        assert_eq!(
            confirm.short("p", 111 * S, 20, |_| true),
            held(111 * S, 20),
            "more shares than the first: this answer is the first"
        );
        confirm.end_pass();
        assert_eq!(
            confirm.short("p", 122 * S, 5, |since| since != 111 * S),
            held(122 * S, 5),
            "a fill since the first answer voids it"
        );
        confirm.end_pass();
        assert_eq!(confirm.short("p", 133 * S, 5, |_| true), Confirm::Confirmed);
        confirm.end_pass();
        assert_eq!(
            confirm.short("p", 134 * S, 3, |_| true),
            held(134 * S, 3),
            "fewer than the confirmed answer: a new first"
        );
    }

    #[test]
    fn a_pass_that_does_not_judge_the_key_drops_it() {
        let mut confirm = HoldingConfirm::default();
        confirm.short("p", 100 * S, 0, |_| true);
        confirm.end_pass();
        confirm.short("p", 110 * S, 0, |_| true);
        confirm.end_pass();
        assert!(confirm.confirmed("p"));
        // The broker states the book again: nothing judged.
        confirm.end_pass();
        assert!(!confirm.confirmed("p"));
        assert_eq!(confirm.short("p", 120 * S, 0, |_| true), held(120 * S, 0));
    }
}
