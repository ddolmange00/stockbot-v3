# Research Gate v0 — shadow-only design

## Purpose
Research Gate is NOT a second trading filter. It routes scarce MCP/GPT research budget while all 839 Scout candidates remain eligible for the existing deterministic execution path.

## Existing scanner coverage (do not duplicate)
- Data quality + completed-session look-ahead lock
- Price/ADV liquidity gate
- 12-1 momentum, completed RVOL20, 52-week-high proximity, low-volatility risk
- Completed return / continuation, sector relative strength
- Residual momentum + counter-trend tags
- Swing trend / breakout / event / actual gap-follow cohorts
- ATR14, swing support, prior OHLC, 52-week resistance, optional VWAP/ORB
- Context, intraday, swing, playbook scores and candidate grade

## Missing / interpretation layer
- Earnings quality: actual vs estimate plus guidance/context, not surprise alone
- Estimate/revenue/EBITDA revision direction, breadth and persistence
- Analyst target/recommendation change and disagreement
- Filing/news semantics: what changed, direction, materiality, thesis impact
- Financial quality: margins, FCF, leverage, dilution, balance-sheet trend
- Peer/industry catalyst propagation and contradiction with price action
- Persistent thesis/watchlist memory for honey-stock follow-up

## Routing outputs
NO_RESEARCH | LIGHT_RESEARCH | DEEP_RESEARCH | HONEY_STOCK_RESEARCH | WATCHLIST_UPDATE

No route may delete a candidate, alter ranking, position sizing, entry, or execution in v0.
## Orthogonal triggers
1. INFORMATION_EVENT: fresh earnings/guidance/8-K/material news/analyst revision requires semantic interpretation.
2. CONTRADICTION: market-price evidence conflicts materially with fundamentals, revisions, filing or news evidence.
3. THESIS_POTENTIAL: repeated/credible candidate plus improving business quality merits honey-stock investigation beyond today's setup.
4. THESIS_UPDATE: an existing watch/honey thesis receives material new information.

## Cheap structured pre-enrichment
Use structured data first; GPT is not invoked merely because a candidate ranks highly. Required fields should include event freshness/type, EPS surprise, forward estimate/revision deltas when available, target/recommendation revisions, sentiment change, and fundamental-quality deltas. Missing data is UNKNOWN, never zero.

## Deep-research trigger policy
DEEP_RESEARCH if any orthogonal trigger is material. HONEY_STOCK_RESEARCH requires THESIS_POTENTIAL and should accumulate a persistent thesis instead of recreating one daily. LIGHT_RESEARCH is for ambiguous information events where a short interpretation can decide whether deep research is justified.

## Shadow acceptance test
Compare against the unchanged 839-candidate baseline across multiple historical/forward sessions. Measure: research-call reduction, trigger count/distribution, incremental information not already represented by scanner features, decision-change rate downstream, honey-stock discovery/retention, and missed-material-event rate. Do not set a target count (e.g. 150) before observing the distribution.

## 2026-09-16 baseline inventory
839 candidates: SWING_TREND 749, SWING_BREAKOUT 227, EVENT_DRIVEN 25, GAP_FOLLOW 1. Grades: C 827, B 12. No risk_flags in the artifact. Playbook primary: trend-follow 749, breakout 76, event-continuation 14. Context score range 29.4798–86.58, median 62.1875; playbook score range 2.29–53.32, median 23.47. File-level SEC 8-K observation contains 74 rows; it is directionless/decision-weight zero in current scanner design.

## Decision
Proceed only as a research-budget router in the PoC folder. Do not modify production scanner/execution. Next experiment: build a coverage matrix from exact available MCP fields, then shadow-route the 839 without deleting any candidate.