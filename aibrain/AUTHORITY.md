# AUTHORITY — STOCKBOT V3 권위맵

> 무엇이 SSOT인가. 충돌 시 위쪽이 이긴다. aibrain은 새 SSOT를 만들지 않고 기존 V3 SSOT를 가리킨다.
> (중복 SSOT 금지 — 예: aibrain MEMORY를 새로 만들지 않고 기존 `memory/`를 권위로 둔다.)

## 권위 순서 (위 > 아래)
1. **대표님 지시** — 모든 것 위. T0 변경 승인권.
2. **`.claude/rules/{principles,architecture,workflow,security}.md`** — 행동·아키텍처·워크플로우·보안 원칙(T1 독트린).
3. **`CLAUDE.md`** — 원칙·완료조건·세션종료 의무(포인터). **현재 진행 커서·baseline·다음 우선순위 = `aibrain/state/STATUS.md` 미러**(§1 은 `scripts/aibrain/sync_claude_cursor.py` 자동생성 — 손으로 적지 말 것), 모듈 카탈로그 = `docs/module_map.md`(ON-DEMAND).
4. **`PHASES.md`**(제품 전체 순서·Phase 승격 조건) → **`flow_V2/PLAN.md`**(현재 Phase 1 Shadow 실행 큐) → **`flow_V2/<layer>/{plan,README}.md`**(근거·세부계약·구현 사실) — 현행 계획 권위. 완료·폐기 기록은 `docs/phases_archive.md`와 git 이력, 미장 보류 트랙은 `us_flow/plan.md`.
5. **`aibrain/CHARTER.md` · `MISSION.md` · `CHECKS.md` · `PROFILE.yaml`** — 자율 루프 거버넌스(이 프로젝트).
6. **`aibrain/engine/*`** — 불변 엔진(LOOP/POLICY/EVOLUTION/TIER_REGISTRY/STATE_SCHEMA/SYNC/APPROVAL). T1, 메타사이클 비준.

## 메모리 / 기억 (권위 아님 = 캐시)
- **`memory/MEMORY.md` + `memory/*.md`** — V3 결정 이력. aibrain은 별도 MEMORY를 만들지 않고 이걸 권위 캐시로 본다.
- `aibrain/state/MEMORY/` — aibrain 사이클 캐시(재검증 메타 필수). `memory/`와 충돌 시 `memory/`가 우선.

## 측정 / 증거 원천 (§G evidence)
- `data/learning/reject_records/*.jsonl`(reject cohort) → `verdict_runner` / `tag_verdict` 산출
  `data/learning/verdict_reports/*`.
- 라이브 observe/order_loop 산출(`reconciliation_log`·alerts·dashboard state). 백테스트 cohort 아님(forward-only).

## 상태 / 작업 큐 (기계판독 SSOT)
- `aibrain/state/backlog/AB-*.md` — 작업 큐 SSOT(STATUS.md는 여기서 생성된 view).
- `aibrain/state/META_LOG/events.jsonl` — 거버넌스 원장(hash-chain, 변조불가).
- `aibrain/state/JOURNAL/` — 사이클 증거 로그(append-only).
