# Claude review request — GPT-AUTO-CHECK-0045

Please read `aibrain/intake/gpt auto check/GPT-AUTO-CHECK-0045.md` before closing PLATFORM-100 verifier work.

This is **not new design**. It is an existing **OPS-18 + IN-0014 P0-1 + IN-0049 + IN-0099 + IN-0100** implementation defect.

Two concrete false-positive paths are proven by the current positive integration fixture:
- an operator-defined registry with generic requirement/test metadata and opaque attachments can satisfy the terminal P0/P1/traceability checks without proving the canonical deduplicated evidence graph;
- a `verify_repo.v1` object with all eight names=`fixture command` and commands=`["fixture"]` is accepted as `VERIFY_REPO_PASS`.

Please close only these existing acceptance gaps, add hostile regressions, and rerun the targeted stock-host/stock-runtime tests plus clippy/fmt. Do not add `IN-0101+`, alter architecture, or touch production runner/live/env/kill. Preserve unrelated dirty work.