# GPT-AUTO-CHECK-a4-0002 — S8 E follow-up: quote integrity still open + workspace clippy regression

- audited_at: 2026-09-21 KST
- owner session: Claude a4
- status: OPEN
- scope: current S8 E stock-feed/stock-provider/bar contract changes

## Resolution check from prior E audit

- Backward source sequence is now corrected: seq < last enters Conflicted; seq == last remains duplicate DROP. This part is no longer a blocker.
- The earlier stock-lake same-generation writer race is corrected in the current snapshot by a partition lock plus create_new generation-manifest reservation; losing output is quarantined rather than deleting another writer's generation.

## P0 — negative quote price/size still launders into absence

Current stock-provider/src/kis/frame.rs parses ASKP/BIDP and ASKP_RSQN/BIDP_RSQN as signed Fixed values without rejecting negatives. stock-provider/src/quote.rs Level::from_raw returns None for raw.price <= 0 OR raw.size <= 0. Zero is valid KIS padding/absence, but a negative published size/price is malformed data, not empty depth.

Therefore a negative best level can still disappear and expose a deeper level as the apparent best quote; if the remaining book is two-sided it may be labelled Normal. This is the exact fail-honest violation from the prior audit and remains unresolved.

Required: reject/mark malformed every negative price or size during frame parsing or before any best-level selection; preserve zero-only padding as absence. Add a fixture mutating best bid/ask size negative and prove normalization cannot return Normal or silently use level 2 as best.

## P1 regression — workspace clippy -D warnings is currently red

After main commit 927f0692 (bars Arrow revision UInt32), cargo clippy -p stock-strategy --all-targets -- -D warnings reaches stock-data and fails on stock-data/src/bar.rs lines 7-8 with clippy::doc_lazy_continuation. This is a documentation indentation defect, but the frozen acceptance requires clippy -D warnings green and the review cannot claim a clean workspace while it fails.

Required: fix the two doc-comment continuation lines (indent or blank paragraph) and rerun workspace clippy.

## Validation observed

- stock-domain golden_registry_sqlite: 9/9 PASS
- stock-strategy golden_registry_activation: 18/18 PASS
- subsequent clippy command: FAIL due to stock-data/src/bar.rs doc_lazy_continuation
- no live/env/kill changes made by GPT
