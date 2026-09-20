# MASTER → DETAIL Migration Map

> 목적: pre-compaction MASTER의 세부 내용을 어디에 보존했는지 추적한다. MASTER 요약 전에 누락 여부를 감사하기 위한 지도.

| MASTER 상세 영역 | 목적지 |
|---|---|
| Candidate model / intraday radar / Hidden Gem | `02_SCANNER_STRATEGY.md` |
| Position event/thesis/tranche deferral | `04_POSITION_MANAGEMENT.md`, `11_EVENT_INTELLIGENCE.md` |
| Execution authority / live modes / partial-fill TODO | `05_EXECUTION.md`, `14_BRAIN_RUNTIME.md` |
| Replay/OOS/promotion/human comparison | `08_VALIDATION.md` |
| Runtime/storage telemetry | `09_OBSERVABILITY.md` |
| Knowledge Graph / cross-market transmission | `10_KNOWLEDGE_GRAPH.md` |
| Event Intelligence / expectation/reaction | `11_EVENT_INTELLIGENCE.md` |
| Capital lifecycle / loss-at-invalidation / portfolio admission | `12_CAPITAL_PORTFOLIO.md` |
| Human Decision Ledger | `13_HUMAN_BRAIN.md` |
| FULL/DELTA/EVENT/STREAM / scheduler / event contract / state ownership | `14_BRAIN_RUNTIME.md` |
| Memory classes / storage / archive | `15_BRAIN_MEMORY_STORAGE.md` |
| Brain-wide constitutional rules | `01_SYSTEM_CONTRACT.md` |

원본 백업: `_archive/00_MASTER_MAP_PRE_COMPACTION_2026-09-17.md`.
다음 단계: source-vs-destination coverage audit → 누락 보충 → 그 뒤에만 `00_MASTER_MAP.md` compaction.
