# C1 설계 — entry_strategy(2차 라벨) → 집행 차별화 (라벨·좌표 = 집행 SSOT)

> 근본 갭(조사 #12·#14 실코드 확정): 집행 차별화는 이미 존재하나 구동축이 **playbook**
> (`watcher._PLAYBOOK_SPEC` ← derive_watcher_spec)이고, owner 표시 계약인 **entry_strategy(2차 라벨)는
> 큐에 저장만** — 표시와 집행이 다른 축(§3-J 이원화). 시나리오 큐가 진입 권위 원장(S4/S5)이므로
> **시나리오에 박힌 라벨+좌표가 곧 집행 계약**이 되도록 수렴한다(D3 철학 — 라벨이 집행을 지시).

## C1a — 시나리오-우선 트리거 해석 (이번 슬라이스)

Watcher.evaluate 우선순위:
1. **시나리오 보유**(entry_strategy ∧ 시나리오 진입 좌표 유효) → 라벨 기반 아키타입 해석(분기표):

| entry_strategy | 아키타입 | trigger_ref | 가격 위치별 intent |
|---|---|---|---|
| SUPPORT_WAIT / TRENDLINE_WAIT | pullback | 시나리오 1차 진입가 | 기존 `_pullback` 시맨틱(존 위=QUEUE/PULLBACK_LIMIT·존 진입=limit·이탈=WATCH) |
| BREAKOUT_WAIT | breakout | 시나리오 진입가(피벗) | 기존 `_breakout` 시맨틱(≥trigger=IMMEDIATE·미만=QUEUE·과열=chase-demote) |
| RETEST_WAIT(v1) | **pullback** | 시나리오 진입가(돌파 레벨) | 리테스트 = 레벨 복귀 대기 지정가(safety-audit S2 정정 — breakout 분류는 INTRADAY_PULLBACK_RETEST 지정가 대기를 시장가로 뒤집는 오분류. 2-phase는 C1c) |
| VWAP_RECLAIM_WAIT | reclaim | 기존 intraday 소스 체인 유지 | 기존 시맨틱 |
| REVERSAL_CONFIRM_WAIT | pullback(v1) | 시나리오 진입가 | 확인 신호는 기존 entry_confirm 게이트 소관(중복 게이트 신설 금지) |
| IMMEDIATE | immediate | — | IMMEDIATE(기존 과열 캡·lunch 게이트 그대로) |

2. **정합 게이트(Grok 교차 MAJOR-1 반영)**: 라벨 아키타입 ≡ primary playbook 아키타입일 때만 시나리오-우선
   — 시나리오 좌표는 playbook 기하로 산출되므로 불일치 해석(예: SCREENER 라벨 BREAKOUT_WAIT + 눌림
   playbook → 지지가 위 시장가 격상)은 오기하. 불일치 = 폴백.
3. **시나리오-less**(라벨 None ∨ 좌표 무효 ∨ 정합 불일치) → 현행 `_PLAYBOOK_SPEC` 경로 **byte-보존**(파리티 계약).

## 불변식 (설계 제약 — 검수 기준)
1. chase-demote·lunch-suppress·invalidation veto·entry_confirm = 라벨 무관 전부 보존(순서 포함).
2. `PULLBACK_LIMIT/QUEUE`의 limit_price 필수 계약 불변(entry_decider 무수정이 이상적).
3. 시나리오-less 후보의 WatchResult = 현행과 **byte-identical**(파리티 probe 테스트 의무).
4. shadow/live 동일 경로(분기 없음 — 기존 evaluate 단일 함수 내 해석 순서만 추가).
5. 발주 게이트·risk·kill_switch 무접촉. 시나리오 좌표 자체는 불변(산출측 무수정 — 해석측만).

## v1 제외 (잔여 등재)
- RETEST_WAIT 2-phase(돌파 관측→리테스트 limit 재무장) → C1c.
- 라벨↔playbook↔candidate_types 3축 정합의 상류 통일(랭커/매트릭스에서 라벨 부여 시 playbook 아키타입
  검증 — 현재는 집행측 게이트가 방어) → C1b와 병행 설계.
- C1b: conviction grade(A/B/C)×과열도 → intent 게이트 — **owner 결정 대기 설계안(2026-07-12)**:
  ① 게이트 지점 = entry_decider.decide 직전(watcher intent 산출 후) — grade가 intent를 **강등만**
     (격상 금지): A = 무변경(IMMEDIATE 허용) · B = IMMEDIATE→QUEUE 강등(사다리/지정가만) ·
     C = 모든 진입 intent→WATCH 강등(관망). 기존 chase-demote와 동일한 "강등-only" 패턴이라
     안전 방향 단조(진입이 더 보수화될 뿐 새 진입 경로 없음).
  ② 과열도는 grade_entry의 extension 축이 이미 내재 — 별도 축 신설 금지(이원화 방지).
  ③ 검증 = §7-8⑤: 구현 전 shadow replay로 A/B/C 분포·강등 빈도·기대 net-R 영향 오프라인 산출 →
     owner 승인 → 배선(shadow 먼저) → forward 측정 후 상시화. C 등급 watch-only는 진입 기회 상실
     트레이드오프라 owner 리스크 철학 확인 필수(비대칭 공격 — 과도 차단 거부 성향 고려: C 강등 대신
     C = 사이징 0.5× 유지 + IMMEDIATE만 금지가 대안 후보. **lead 추천 = 대안 후보**[진입0 회피 철학
     정합], 이유: C 등급도 계획된 지정가 진입은 허용하는 것이 owner "과도한 안전차단 거부"와 정합).
  AB-0009 잔여의 닫힘 지점.

## 검증 계획
분기표 전수 테스트(라벨 7 × 가격 위치) + 시나리오-less 파리티 probe(동일 입력 → 현행/신규 WatchResult
동일) + 기존 watcher/decider/order_tick 테스트 전건 + **safety-auditor 최상 강도** + **Grok 교차 실소환**
(order-path 트리거 로직 변경 = 예약 조건 해당) + shadow 관측(재가동 후 intent 분포 diff — 평일).
