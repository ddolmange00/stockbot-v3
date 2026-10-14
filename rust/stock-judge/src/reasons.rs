//! The reason registry (84's `stock-reasons`, STAGE-BOUNDARIES §5) as the table loader's code
//! catalogue: a code is known when the registry holds it for the machine's family — its own
//! code or an alias, or another owner's same string joined by `same_as` (lead 6e 2026-10-14:
//! the impl lives here, the trait being the judgment layer's).

use crate::catalogue::CodeCatalogue;

impl CodeCatalogue for stock_reasons::Registry {
    fn knows(&self, owner: &str, code: &str) -> bool {
        stock_reasons::Registry::knows(self, owner, code)
    }
}
