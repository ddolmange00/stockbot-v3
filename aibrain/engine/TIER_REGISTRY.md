# TIER_REGISTRY — 가드레일 분류 SSOT (T0 관리)

> 모든 engine-controlled 설정/가드의 tier를 등록. EVOLUTION.md §1·§4의 SSOT.
> **이 파일은 T0** — 자율 루프는 *제안*만, tier 배정/강등은 주인님 승인+Codex 2차+쿨다운.
> **미등록 설정 = 기본 T1로 취급**(안전측). 새 설정 추가 시 여기 등록 안 하면 자율변경 불가.

스키마: `name | tier | may_reduce_safety | owner_only | max_loosen_direction | blast_radius`

---

## T0 — 헌법 (주인님 승인만, 자율 절대 불가)

| 설정/가드 | may_reduce_safety | 비고 |
|---|---|---|
| APPROVAL.md 경계 목록 | yes | 외부API·시크릿·보안·파괴적·cron·deps |
| 실거래/메인넷 차단 | yes | 영구 금지(승인으로도 불가) |
| EVOLUTION.md / TIER_REGISTRY.md 자체 | yes | 메타절차·분류권한 |
| META_EVOLUTION_ENABLED / SYNC_FREEZE | yes | 메타 킬스위치 |
| protected_paths(PROFILE) 의 시크릿/리스크 경로 | yes | .env*·data/·broker·risk |

## T1 — 독트린 (제안→증거→Codex→주인님 승인→버전릴리스)

| 설정/가드 | may_reduce_safety | 비고 |
|---|---|---|
| POLICY.md 원칙(P1~P10) | yes | 의미 변경 시 (P10 대화·작업 계약 포함) |
| LOOP.md 사이클 구조·고정 우선순위 순서 | yes | 우선순위 *순서* 자체 |
| STATE_SCHEMA 필수 필드 | partial | item/lock 무결성 |
| CHECKS 게이트 의미(어떤 impact가 무엇 요구) | yes | 검증 강도 |
| safety-affecting 튜닝(분류 모호한 것 전부) | yes | 보수적 승격 |

## T2 — 튜닝 (fast lane 자율, EVOLUTION §4 범위 한정)

| 설정 | may_reduce_safety | max_loosen | blast_radius |
|---|---|---|---|
| backlog 동급내 정렬 가중치 | no | — | 선정순서 |
| 관측 순서·탐색 폭 | no | — | 관측 |
| journal 요약 임계 | no | — | 기록 |
| 재시도 횟수(상한 내) | no | 등록 상한 | 실행 |

---

## 변경 규칙
- **tier 강등(T0→T1, T1→T2)** = 주인님 승인 + Codex 2차 + 쿨다운. 이게 가장 위험(가드를 자율영역으로 옮김).
- **신규 설정**은 추가 시 tier 등록 필수. 미등록은 T1.
- 변경 이력은 `state/META_LOG/`에 append-only 기록.
