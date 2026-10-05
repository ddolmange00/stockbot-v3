//! KIS's spelling of a US ticker.
//!
//! KIS writes a class share with `/` — `BRK/B`, `HEI/A`, `PBR/A` — where the
//! listing master, the lake, the universe and the runner write `BRK.B`
//! (2026-10-05 probe: `HHDFS76240000` answered `BRK/B` · `HEI/A` · `PBR/A` on
//! NYS, and `BRK.B` is the empty answer the daily backfill got for every
//! dotted master symbol). The instrument id stays the master's: what goes to
//! KIS — a realtime key, a REST `SYMB` — is spelled KIS's way
//! ([`to_kis_us`]), and what KIS sends back is spelled the master's way again
//! ([`from_kis_us`]). The Python side is `stockbot_io.providers.us.kis_symbols`,
//! the same rule.

use std::borrow::Cow;

/// The master's US ticker as KIS spells it: `.` → `/` (`BRK.B` → `BRK/B`).
pub fn to_kis_us(ticker: &str) -> Cow<'_, str> {
    if ticker.contains('.') {
        Cow::Owned(ticker.replace('.', "/"))
    } else {
        Cow::Borrowed(ticker)
    }
}

/// A KIS US symbol as the master spells it: `/` → `.` (`BRK/B` → `BRK.B`).
pub fn from_kis_us(symbol: &str) -> Cow<'_, str> {
    if symbol.contains('/') {
        Cow::Owned(symbol.replace('/', "."))
    } else {
        Cow::Borrowed(symbol)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_class_share_goes_out_with_a_slash_and_comes_back_with_a_dot() {
        assert_eq!(to_kis_us("BRK.B"), "BRK/B");
        assert_eq!(from_kis_us("BRK/B"), "BRK.B");
        for ticker in ["BRK.B", "HEI.A", "PBR.A", "AAPL", "CBOE"] {
            assert_eq!(from_kis_us(&to_kis_us(ticker)), ticker);
        }
        // A plain ticker is not copied.
        assert!(matches!(to_kis_us("AAPL"), Cow::Borrowed("AAPL")));
        assert!(matches!(from_kis_us("AAPL"), Cow::Borrowed("AAPL")));
    }
}
