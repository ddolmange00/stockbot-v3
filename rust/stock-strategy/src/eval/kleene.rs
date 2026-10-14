//! The Kleene connectives on (true, false) bit pairs — the one truth table both evaluation
//! widths read ([`super::Program::evaluate`] one lane at a time, [`super::Program::evaluate_columns`]
//! 64 subjects a word). A lane is true when its `t` bit is set, false when its `f` bit is,
//! and undecidable when neither is; both set never occurs.
//!
//! | a | b | `a AND b` | `a OR b` | `NOT a` |
//! |---|---|---|---|---|
//! | T | T | T | T | F |
//! | T | F | F | T | F |
//! | T | U | U | T | F |
//! | F | T | F | T | T |
//! | F | F | F | F | T |
//! | F | U | F | U | T |
//! | U | T | U | T | U |
//! | U | F | F | U | U |
//! | U | U | U | U | U |
//!
//! In bits: `AND` is true where both are true and false where either is false, `OR` true
//! where either is true and false where both are false, `NOT` swaps the two bits.

/// One evaluation width's lanes: a `bool` is one lane, a `u64` 64.
pub trait Bits: Copy + Eq + core::fmt::Debug {
    /// Every lane set.
    const ALL: Self;
    /// No lane set.
    const NONE: Self;
    /// The lanes set in both.
    fn both(self, other: Self) -> Self;
    /// The lanes set in either.
    fn either(self, other: Self) -> Self;
}

impl Bits for bool {
    const ALL: bool = true;
    const NONE: bool = false;

    fn both(self, other: bool) -> bool {
        self && other
    }

    fn either(self, other: bool) -> bool {
        self || other
    }
}

impl Bits for u64 {
    const ALL: u64 = u64::MAX;
    const NONE: u64 = 0;

    fn both(self, other: u64) -> u64 {
        self & other
    }

    fn either(self, other: u64) -> u64 {
        self | other
    }
}

/// A Kleene truth per lane: the `t` lanes are true, the `f` lanes false, the rest
/// undecidable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kleene<B: Bits> {
    /// The true lanes.
    pub t: B,
    /// The false lanes.
    pub f: B,
}

impl<B: Bits> Kleene<B> {
    /// Every lane true.
    pub fn all_true() -> Kleene<B> {
        Kleene {
            t: B::ALL,
            f: B::NONE,
        }
    }

    /// Every lane false.
    pub fn all_false() -> Kleene<B> {
        Kleene {
            t: B::NONE,
            f: B::ALL,
        }
    }

    /// Every lane undecidable.
    pub fn all_unknown() -> Kleene<B> {
        Kleene {
            t: B::NONE,
            f: B::NONE,
        }
    }

    /// `NOT`: true and false swap; an undecidable lane stays undecidable.
    pub fn negate(self) -> Kleene<B> {
        Kleene {
            t: self.f,
            f: self.t,
        }
    }

    /// `AND`: true where both are true, false where either is false.
    pub fn and(self, other: Kleene<B>) -> Kleene<B> {
        Kleene {
            t: self.t.both(other.t),
            f: self.f.either(other.f),
        }
    }

    /// `OR`: true where either is true, false where both are false.
    pub fn or(self, other: Kleene<B>) -> Kleene<B> {
        Kleene {
            t: self.t.either(other.t),
            f: self.f.both(other.f),
        }
    }
}

impl Kleene<bool> {
    /// The one lane: `Some(true)`, `Some(false)`, or `None` when undecidable.
    pub fn decided(self) -> Option<bool> {
        if self.t {
            Some(true)
        } else if self.f {
            Some(false)
        } else {
            None
        }
    }
}

impl Kleene<u64> {
    /// Subject `subject`'s lane in a column of words (subject `i` is bit `i % 64` of word
    /// `i / 64`): `Some(true)`, `Some(false)`, or `None` when undecidable or past the column.
    pub fn lane(words: &[Kleene<u64>], subject: usize) -> Option<bool> {
        let word = words.get(subject / 64)?;
        let bit = 1u64 << (subject % 64);
        if word.t & bit != 0 {
            Some(true)
        } else if word.f & bit != 0 {
            Some(false)
        } else {
            None
        }
    }
}
