# Research Gate v1 — external axes

Status: SHADOW / RESEARCH-ONLY. Production scanner and trading path remain untouched.

## Cheap structured axes available now
- Earnings surprise: Bigdata portfolio grid supplies last reported EPS, same-period estimate, signed surprise %, period/date.
- Analyst snapshot: portfolio grid supplies current consensus target + low/median/high. This is NOT analyst revision history.
- News sentiment snapshot: portfolio grid supplies current score + direction. This is NOT a causal/narrative explanation.
- Market cap / quote: identity/quality context only; never a new trading gate.

## Deep axes available on routed names
- Analyst estimate/revision: company tearsheet exposes forward EPS/revenue estimates and analyst ratings; true revision requires comparing durable snapshots over time.
- Financial trend: company tearsheet financial statements/ratios/key metrics. Use only after Research Gate routes a name to deep research.
- News catalyst meaning: Bigdata search / sentiment deep dive after routing; GPT summarizes cause, novelty, durability, and thesis impact.
- Filing meaning: existing SEC 8-K event axis says an event exists but is directionless; GPT/deep research interprets it.

## Identity rule
External data may route a candidate only when returned ticker/listing/currency is compatible with the US candidate. Foreign-primary, preferred-share, null and mismatched returns stay UNKNOWN and cannot penalize the candidate.

## Fail-open rule
Any missing/timeout/error/parse failure = UNKNOWN. Never convert UNKNOWN to zero/negative/reject. All 839 original candidates remain eligible for the existing deterministic trading path.