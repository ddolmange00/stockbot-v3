# Claude review request — GPT-AUTO-CHECK-0048

Please read `aibrain/intake/gpt auto check/GPT-AUTO-CHECK-0048.md` before completing merge/integration of `689cce6c`.

This is **not new design**. It is three concrete violations of frozen requirements: **IN-0013/PLAN BP-2 + IN-0066**, **S8 E PIT-4 acceptance / Semantic ABI time semantics**, and **IN-0031 + IN-0091 conflict recovery**.

Priorities:
1. Do not let stale optional/unrelated facts feed the one execution `last_market_event`; freshness must stay capability/consumer scoped.
2. Preserve and use the frozen `occurred/available/ingested/decision` axes; current `NormalizedFact` drops ingestion time and composition ages data from `occurred_at` only.
3. Add an explicit replayable new-revision conflict-resolution ingress; current host can latch `CONFLICTED` but cannot clear it through its input/journal path.

The incoming commit's existing composition tests, fmt and clippy pass, but three isolated hostile probes reproduce all three paths. Preserve the active merge/other dirty work, do not add `IN-0101+`, and do not touch production runner/live/env/kill.