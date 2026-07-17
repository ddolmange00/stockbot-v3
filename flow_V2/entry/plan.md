---
component: entry
updated: 2026-07-17
---

# entry — Plan

> 뼈대 문서(2026-07-17 신설) — 슬라이스별 구현계획은 검수 웨이브가 채운다. 이 폴더에 기존 plan_*.md 없음(design_C1.md는 설계문서 — [goal.md](goal.md) 참조).

## 참고

- [goal.md](goal.md)
- [README.md](README.md)
- [design_C1.md](design_C1.md)

## UPGRADE_CAMPAIGN W1 — 발화 권위 사건확증 재배선 (lead 설계 확정 2026-07-17)

> findings S-1·S-2·A-3·A-4·B-5. **설계 C(하이브리드) 채택**: C1c 래치 상태를 emission 권위로 승격(state_for reader→would_trigger 앞 강등 helper), 확증 전 IMMEDIATE→**QUEUE 강등**(breakout_retest_queue 사다리로 당일 resting-limit 체결 = 발화 총량 보존), 강한 돌파만 강도게이트 bypass(B-5 rvol 생산자 선결). SWING×BREAKOUT 한정 — day/impulse/pullback 무접촉. B안(watcher IMMEDIATE 폐지) 기각: 파리티 파괴·C1c 이원화 존치.

| 슬라이스 | 내용 | 상태 |
|---|---|---|
| W1-C1 | state_for reader(scenario_queue) + scenario_state_fn 브리지(observe/order 파리티) + demote_immediate_for_retest 순수 helper(목적지 QUEUE·강등-only 단조·미매핑 permissive 폴백) + 강등 provenance 스탬프 | [x] `84bd227` (보완 F1 순서 파리티·SA-1 is_breakout_family 집합 정렬·SA-2 state_for 틱 memoize 포함; 11115 passed) |
| W1-C2 | S-2: leg2 SetupValidityGate — **A(pre-touch 셋업 사망 arm 철회·setup_invalidated) + B(post-fill plan_invalidated 사유 재라벨)**, C(pre-fill) 기각·fill-before-stop/gap-through 불변. evaluate_candidate_invalidation 함수 SSOT 공유(trigger_ref=사다리 leg1·under-fire fail-open), live 6b·shadow 7b·observe 3곳 동형, F2 복합키 후보 매핑(setup_candidate_map — 공존 setup 오주입 차단). live leg2 실체 = synthetic touch-submit MARKET(브로커-resting 아님·position_store.py:348-357) → at-touch 게이트 재론 = 별도 정책 항목(기록만) | [x] `41492f2` (3채널: safety-auditor S0~S2 없음 + grok-4.5/codex S2 1건=F2 수정 반영; 분기표 24 테스트·11226 passed·타깃 417) |
| W1-C3 | A-4: 종가확정 하방 무효화 — RETEST_ARMED에서 close<level×(1−buf) → ABORTED (decide_support_lost 미러·break_failed). advance_retest survivors 전환(terminal evict+쿨다운)·observe/order 파리티 자동 | [x] `d56f1c1` (break_failed TDD·전이표+store abort/evict 테스트; 억제-단조 강등-only) |
| W1-C4 | B-5: X-1 RVOL transient-None **계측 배선 + fail-open 존치 lock**(W3 검수 정정 — rvol 생산자는 shadow 실재[KisIndicatorFeed 자동 조립]·갭=transient None). rvol_unavailable 스탬프(EntryConfirmResult→EntryEvalRow 양 루프)·docstring X-1 lock(trade-0 방지·강도 bypass fail-closed 층위 분리). **hold 승격은 평일 transient-None 빈도 실측 후 재론**(정책 무변경·측정만) | [x] 계측+lock 완료(B-5 커밋). ⛔게이트: 평일 None 빈도 실측 전 hold 승격 금지 |
| W1-C5 | 강도 bypass 활성(RVOL_strong/turnover_strong prior 조사→env 노출·shadow 보정) — C4 후 | [ ] |
| W1-C6 | A-3: 사건 어휘 확장 — rejection_wick·hold_above_n_bars·touched_level predicate(retest.py 확정 분봉·honest-None) + _retest_hold_verdict 분봉 우선 확증(touched AND hold, wick 가점 OR·폴백=세션 스칼라 byte-identical) + KisIndicatorFeed 확정 분봉 버퍼(swing_low fetch 공유·forming drop fetch-시점 고정·cap 30) + observe/order 동형 배선(RETEST_ARMED 만 fetch = rate-limit 예산)·reason `c1c_retest_minute` provenance | [x] `57eae92` (safety-auditor 보완 S2 anti-chase touch 필수 + S3 분경계 forming 승격 차단 반영; TDD 분기표+lock 테스트·11370 passed·ruff clean) |

잔여 위험 귀속: 큐 매핑 커버리지 계측 + **W1-C6 minute-confirmed 발화 빈도·prior 보정(hold_n=2·wick ratio=1.0 — env RETEST_HOLD_BARS/RETEST_WICK_BODY_RATIO)** = C1c-2(BACKLOG·평일 shadow 실측·`c1c_retest_minute` reason 으로 관측)·분봉 버퍼 부재 시(장전·fetch 실패) 확증 = 세션 스칼라 근사 잔존(정직 폴백·provenance 로 구분)·rvol 부재 bypass 무력=W1-C4(강도 bypass 는 W1-C5·rvol raw None fail-CLOSED)·X-1 transient-None fail-open 빈도=W1-C4 계측(평일 실측 후 hold 승격 재론)·TRIGGERED writer 2중 합법성=W1-C1 테스트. order-path 전 슬라이스 = safety-auditor+grok+codex 교차 후 커밋.

### W1-C1 교차검수 판정 (lead 2026-07-17 iter-12 — grok-4.5 + gpt-5.6-sol 실소환)

커밋 차단급 S0/S1 = 0 (양 채널+lead 대조 일치). verdict = self-reviewed + cross-model (grok-4.5, gpt-5.6-sol).
- **F1 채택·수정 필수**: observe(평가→advance) vs order(advance→평가) 순서 역전 — 확증 틱에 shadow/live 강등 판정 갈림 = 충실도 파괴. 보완 = observe advance를 dry-run 평가 앞으로 + 순서 파리티 실테스트(stub state_fn으로는 미검출) 추가. safety-auditor 결과 합류 후 단일 보완 슬라이스.
- **F2 채택·거동 유지**: 강등 QUEUE의 사다리 불성립 → 발화 0은 "geometry 불가=binary 결격"(크립토 구조확정 5)으로 정당 — 발화 보존 계약을 "사다리 성립 시 조건부 보존"으로 정정. breakout_retest_no_ladder 스탬프가 관측 커버(빈도는 C1c-2 측정).
- F3 TOCTOU=단일 러너 순차 틱에서 UNPROVEN(문서 lock)·F4=의도된 env fail-loud 검증·F5=문서화된 permissive 폴백(발주 게이트 별도 실재) — 무조치.

### W1-C2 정책 판정 (lead 2026-07-17 iter-19 — coder STOP 접수 후)
- 충돌 실체: S-2(존 도달≠자동 체결) vs fill-before-stop 측정 불변식(crash-fill 삭제=상방편향·[[feedback-shadow-faithful-to-live]]). **resting-limit 물리에서 "터치 후 거절"은 실거래 불가** → pre-fill 게이트(C안) 기각.
- **채택 = A(pre-touch 상시 재판정→arm 철회·reap 사유 기록) + B(post-fill reap 사유를 invalidation 어휘로 재라벨)**. A의 실효 축 = trigger_level_break(돌파 실패·leg2 도달 전 발동)·vwap_loss·rvol_collapse·TTL — 트레이더의 "2차 지정가 걷기"와 동형. 단일봉 crash-through 체결 잔존 = resting order의 정직한 물리(손실 cohort 보존 = 측정 무결성).
- S-2 완료 정의 정정: "붕괴 매수 완전 차단"이 아니라 "**대기 중 셋업 사망 시 leg2 철회**(pre-touch) + 체결분 사유 정직 기록". live leg2가 브로커-resting인지 synthetic touch-submit인지 실체 확인을 구현 보고에 포함(synthetic이면 at-touch 게이트 재론 여지 — 별도 정책 항목).

## 캠페인 후속 — 시나리오 re-intake 루프 (등재 2026-07-17 13:4x — W5 에이전트 운영 조사 발굴·lead 승인)
> 실재 갭 3건: ①부팅 re-intake 부재(재시작 시 직전 후보 파일 재변환 없음) ②장중 re-intake 부재(no_stop_level 등 스킵 후보(당일 21건)가 다음 스캔 슬롯까지 재시도 0 — 장중 스탑 형성돼도 시나리오 미생성) ③워치리스트 88종 장중 시나리오 생성 주체 부재(시세 감시만).
- [x] (W7-1a `9f72d48` 구현 — 부팅+5분 주기·origin lane) RE-INTAKE-1: 경량 re-intake 루프 — N분 주기(prior 10분·env), 대상 = 직전 후보(스킵 포함)+워치리스트, 분봉으로 stop 좌표 재산출 → 기존 `scenarios_from_candidates` 재호출(신규 primitive 0·rate 예산 내). 발견(스캔)/감시(틱) 2단 구조 유지 — "좌표 생성이 발견에만 묶인" 갭만 해소. 쿨다운·dedup(기존 enqueue 규칙) 그대로 통과.
- [x] (W7-1a에 포함) RE-INTAKE-2: 부팅 시 직전 후보 파일 1회 re-intake(큐 재수화 보완).
- 검증: 오프라인 replay(스킵 21건 케이스) + 평일 shadow. 착수 = owner 확인 후(캠페인 밖 신규 기능).

### 확장 — 2-lane 시나리오 체계 (owner 방향 2026-07-17 오후·에이전트 진단 합의)
> 진단: 워치 86종 중 시나리오 보유 24종뿐(나머지 62종 = 표시용·실감시 0) · 삭제 판정 스캔 슬롯만 · 시나리오 무효화→워치 삭제 배선 없음. 워치리스트 존재 이유("셋업 익으면 승격·논리 깨지면 강등")의 파이프가 반만 연결.
- [x] (W7-1a origin 축) LANE-1: 시나리오 원천 축 source_lane(scan|watchlist) — 큐 레코드 additive(기존 style/playbook 축과 직교).
- [~] (W7-1a — 워치 seed 경유 커버. '전 종목' 커버리지는 월요일 실측 확인) LANE-2: 워치리스트 전 종목 상시 시나리오 re-intake(위 RE-INTAKE-1과 동일 루프·watchlist lane으로 산출) — "시나리오 없는 감시 = 구경" 해소.
- [x] (W7-2 `6658b55`) LANE-3: 시나리오 ABORT/무효화 → evaluate_removal 신규 사유(scenario_invalidated) 배선 — 강등 파이프 완성. 삭제 판정도 re-intake 주기에 편승(스캔 슬롯 한정 해제).
- [x] (W7-3 `c6c3d98`) LANE-4: 대시보드 2-lane 분리 표시(W6 후속).
- 전제: P-0 해소(러너 정상화) + 잔고 경로 안정(주 키 prod 전환 = owner 트레이드 env 설정 작업). 착수 순서 = RE-INTAKE-1 → LANE-1~3 → LANE-4.

