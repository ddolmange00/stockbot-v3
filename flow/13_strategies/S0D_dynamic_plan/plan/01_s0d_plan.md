# S0D 구현계획 — 동적 진입·청산 계획 레이어 (2026-07-03)

> 대표님 지시 [[feedback-dynamic-entry-exit-20260703]] 집행. 입력 = research ①(외부 실증)·②(내부
> 자산 지도). 전 단계 order-adjacent → 페이즈별 v3-safety-reviewer, 신규 청산/진입 경로는
> deep-review 렌즈. prior-first: 전 수치 env/스펙 prior·shadow cohort 조정.

## 0. 확정 결정 (research 종합)

1. **스톱 = 하이브리드**: `stop = 더 넓은 쪽(구조 하단 − 버퍼, entry − k_tier×ATR)` … 이 아니라
   **전략별 선택**: 구조 레벨이 1차 기준(대표님 지시), ATR 는 **과타이트 방지 floor**(Bulkowski:
   구조 단독은 노이즈 청산 빈발·조합이 +11%). 버퍼 prior = **0.4×ATR**(0.3~0.5 중앙)·KR 틱 하한.
   전략별 `stop_source`(예: S01="orb_low"·눌림="support_zone_lo")를 StrategySpec 에 선언.
2. **선제 손절 = 3중 게이트 pure decider**(루프 레벨·house 패턴): ①구조 하단 **종가/N분 이탈 확정**
   (틱 관통 단독 금지 — stop-hunt·VI 꼬리 흡수) ②이탈 거래량 ≥ 평균×1.2 ③방어 실패 재확인.
   반대 증거(조기청산=승자 절단) 실존 → **"선제 vs 원스톱" 비교 cohort 축 필수**(발화 시점의
   원스톱 counterfactual 결과를 함께 기록해 EV 개선 여부를 데이터로 판정).
3. **사다리 = TranchePlan 배선**(substrate 완성·소비 0): 1차/2차(+3차) 지지 사다리·plan_stop 단일
   공유·1R 고정·가격 내림차순·수량 비증가(전부 기계 강제 기존 계약).
4. **"2차 앞당김" 불변식 충돌 해소(연구 적발 → 설계 결정)**: 앞당김 체결 허용 구간 =
   **1차 진입가 미만 ∧ 계획 2차가 초과**. 내림차순은 1차 대비로 보존, 높아진 체결가만큼 **qty 를
   잔여 리스크 예산으로 재계산 축소**(총 1R·수량 비증가 유지). 트리거 prior = 2차 레벨 상단
   지지 확인(종가 방어 + 거래량 반등 RVOL>1.5). VI 단일가 구간 앞당김 정지.
5. **보유 중 재평가 입력 = 진입 시점 스냅샷 stash**: invalidation 토큰·key_levels·trigger_ref 를
   포지션 사이드테이블(D7/store 영속)에 동결 — `evaluate_invalidation`(순수 값 입력·기확인)
   재사용으로 후보 만료 후에도 판정. **look-ahead-safe**(진입 시점 값 동결).
6. **순서(S01 과 인터리브)**: S01-Q0(orb 레벨)·Q1(09:06 슬롯) 선행(독립) → **D0**(하이브리드
   구조 스톱 훅 — S01 stop 이 첫 소비자) → S01-Q2(EOD+S03 분리) → **D1**(선제 손절) →
   **D3**(TranchePlan shadow 배선+앞당김) → D2(구조 tighten)·D4(저항 zone TP)는 후순위.

## D0 — 전략별 구조 스톱 훅 (사이저) ✅ 완료(2026-07-03·`8f030e1`+`641e39e`검수반영)

- [ ] StrategySpec `stop_source: str | None`(None=현행 ATR×tier) + `stop_buffer_atr: float = 0.4`.
- [ ] 사이저: `size_long(..., structure_stop: float | None)` — 호출부가 stop_source 레벨 해석
  (S01=orb_low·눌림=support_zone_lo)·**stop = min 이 아니라 "구조−버퍼" 채택하되 ATR floor 로
  과타이트 방지**: `stop = min(구조−버퍼, entry − atr_floor_mult×ATR)`… 롱 스톱 방향 재확인 후
  구현(넓은 쪽 = 더 낮은 값). per_share_risk 재계산 → qty 축소(기존 support_floor 경로와 동일 수학).
- [ ] shadow parity(consider_entry/arm 동일 전달)·측정 스탬프(stop_source·구조/ATR 어느 쪽 채택).
- 검증: 분기표(구조 부재→ATR fallback·구조가 entry 위→무시·버퍼)·pytest·v3-safety-reviewer.

## D1 — 선제 손절 (루프 레벨 pure decider) ✅ 완료(2026-07-03·`63c0825`+`76eba98`)

> **구현 세션 설계 수정(Fable 스펙 대비)**: 3번째 게이트(방어실패 oscillation ≥N회)는 깨끗한
> 일방 붕괴(support 관통 후 지속 하락 = 가장 명백한 "무조건 닿을" 신호)를 oscillation 부재로
> 놓치는 blind spot → **2 core gate**(지속 이탈 confirm_polls=3 + 거래량 rvol≥1.5)로 확정.
> gate 1(지속)이 이미 "확정" 역할. oscillation(breach_count)은 gating 아닌 측정으로만 기록.

- [ ] 진입 시점 stash: ~~Position 필드~~ 사이드테이블(store/D7)에 invalidation 토큰·key_levels·
  trigger_ref 동결(additive·구 포지션 None=미적용).
- [ ] 신규 `engine/position/anticipatory_exit.py`(pure): 3중 게이트 판정 —
  입력(연속 관측 N틱 종가 프록시·zone 하단·거래량 평균 대비·방어 실패 카운트) → EXIT/HOLD +
  사유. **N틱 유지 프록시**: 분봉 없는 현 데이터에선 "연속 K 폴 관측가 < zone 하단"(K prior=3)
  — 정직 한계 명기(웹소켓 후 정밀화).
- [ ] 루프 배선: order PROTECT·shadow step-1 — stale-protection 선례 동형. **counterfactual 기록**:
  발화 시 원스톱 가격·이후 실제 경로 비교용 스탬프(비교 cohort 축).
- 검증: 분기표(꼬리 관통만/무거래량/1회 이탈=HOLD)·v3-safety-reviewer + deep-review 렌즈(신규
  청산 경로 = order-path 최상).

## D3 — TranchePlan shadow 배선 (+앞당김)

- [ ] shadow 우선 배선(주문 0·KIS cancel 불요 — L3 probe 게이트 회피): ShadowBook 에 plan 상태
  (1차 체결→2차 pending resting)·plan_reap(무효화 시 미체결 소멸)·2차 체결 시 Position rebuild
  (weighted_entry·plan_stop·**TP 발화 후 R 재정의 금지** — INITIAL_RISK 한정, _grow 동형 경고 준수).
- [ ] 앞당김: §0-4 규약(1차가 미만 ∧ 계획가 초과·qty 재계산·지지 확인 트리거·VI 정지).
- [ ] 진입측 배선: 눌림 계열(S03d/S03s)이 첫 소비자 — watcher zone 사다리(zone 상/하단)로
  2-tranche plan 생성. live 배선은 P6-4/5(DUPLICATE plan 예외·책임 분리)+L3 cancel 확보 후.
- 검증: 계약 불변식 재확인 테스트(1R·내림차순·비증가·앞당김 경계)·회계(per_share_risk rebuild)·
  v3-safety-reviewer + deep-review.

## D2/D4 — 후순위 (측정 후)

- D2 구조 tighten(보유 중 스톱을 구조 레벨로 상향 — arm_breakeven_stop 확장): D1 데이터로
  "구조 레벨 방어 확인 후 tighten" 조건 도출 후.
- D4 저항 zone TP(현 R-multiple 고정과 병존 설계): 소비자 0 → 측정 스탬프부터.

## 측정 계약 (전 단계 공통)

- 신규 판정기마다 **비교 counterfactual 스탬프**(선제 vs 원스톱·앞당김 vs 계획가 대기) —
  "동적 규칙이 실제로 EV 를 개선했는가"를 cohort 로 판정(문헌 직접 근거 부재 항목들).
- env prior: `ANTICIPATORY_EXIT_CONFIRM_TICKS=3`·`STOP_BUFFER_ATR=0.4`·`EARLY_TRANCHE_RVOL_MIN=1.5`
  (전부 shadow 조정 대상).

## 정직 한계

- 폴링 데이터(분봉·체결틱 없음)로 "종가 확정" 프록시는 근사 — 웹소켓 트랙 후 정밀화.
- 선제 손절·앞당김의 직접 실증 문헌 부재 — shadow 비교 cohort 가 유일 판정자(성과 주장 없음).
- live 사다리 배선은 KIS cancel cadence(L3 probe)·P6-4/5 선결 — v1 은 shadow 전용.
