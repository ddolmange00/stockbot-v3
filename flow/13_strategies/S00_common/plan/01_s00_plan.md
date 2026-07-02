# S00 구현계획 — StrategySpec 1급화 + Graded Conviction 사이징 (2026-07-02)

> 입력 = `../research/01~04`(4축·출처 인용) + 2026-07-02 전면감사 5보고서. **prior-first**: 아래 모든
> 신규 수치는 이론 prior(출처 명시)로 즉시 배선·shadow 가동, cohort net-R로 조정. 전부 env 노출
> (하드코딩 금지·flow/00 §5). 실자본 게이트(ENABLE_TRADING/KIS 방화벽)는 무접촉.
> 검수 계약: 사이징·decider = order-adjacent → **deep-review order-path 렌즈 최상 강도 +
> v3-safety-reviewer**, 각 페이즈 pytest 전체 green + 커밋 단위 완결.

## 0. 확정 결정 3건 (research 상충 해소)

1. **C급 = scout floor(진입, 0.5×) — REJECT 아님.** 근거: shadow에서 비용은 가상이라 "비용이 edge
   잠식"(research 02 §4) 논거가 약하고, C급 표본 0이면 등급 조정 자체가 불가(크립토 死의 나선과
   동일 구조, research 01). 자격 미달은 기존 hard block(RiskEngine 14종)이 이미 담당 — REJECT 티어를
   새로 만들지 않는다(기존 아키텍처 존중).
2. **ORB 5분 변형 = S01 전략 트랙으로 이관**(S00 아님). S00은 전략-공통 기반만.
3. **등급 판정 = 결정론 점수 규칙**(연속 confidence 금지, research 02 §3). 입력은 아래 §P2 —
   전부 실존 확인된 신호만(원칙 A, 2026-07-02 grep 검증).

## P0 — 진입 강도 왜곡 제거 (선행·독립 커밋)

**목표**: 등급 사이징이 실리기 전에, 측정을 왜곡하는 상수 편향·충실도 갭 제거.

- [x] **P0-1 shadow 진입 리스크 게이트 배선 ✅(2026-07-02)**: `ShadowBook.consider_entry`에
  daily-loss/drawdown/gross 평가 추가 — order_loop `_chk_daily_loss_limit/_chk_cumulative_drawdown/
  _chk_gross_exposure`(risk_engine.py:301,314,272)와 동일 로직·nominal equity 기준. shadow net-R
  낙관 편향 제거(북극성=live 충실 [[feedback-shadow-faithful-to-live-20260629]]).
- [x] **P0-2 risk_score 상수 편향 정리 ✅(2026-07-02)**(order_loop.py:2036-2038): `is_mtf_aligned=False` 하드코딩
  (MTF 페널티 +20 상시 발화) → 신호 부재 시 `None`=페널티 미발화(honest-absent). `sector_score=50.0`
  상수 → `None` 처리(위크 페널티 미발화). risk_engine 입력 계약에 None 허용 확인·테스트.
- [x] **P0-3 risk_flags 계약 해소 ✅(2026-07-02·생산 배선 채택)**: DART `DISCLOSURE_BLOCK_RISK` 태그
  (fundamentals enrich 실존) → `risk_flags=["disclosure_block"]` 생산 배선 + risk_engine 소비 키 정합.
  생산 불가 판정 시 소비 코드 제거(거짓 계약 금지) — 구현 시 producer 경로 실측 후 택1.
- 검증: pytest 전체 + shadow 1패스 스모크(게이트 발화 로그). **P0-1은 order_loop 무접촉**(shadow만).

## P1 — StrategySpec 1급화 (overlay 방식·기존 테이블 무접촉)

**목표**: 전략 = 선언 단위 1개. 신규 축(enabled·관리·사이징·컨텍스트)만 스펙에 싣고, 기존 8 분산
테이블(watcher._PLAYBOOK_SPEC 등)은 **이번엔 건드리지 않는다**(회귀 차단·최소 변경). 통합 파생은
Phase B(후속·S01~S08 진행하며 점진).

- [x] **P1-1 신규 `engine/strategy/strategy_spec.py` ✅(2026-07-02)**:
  ```python
  @dataclass(frozen=True)
  class StrategySpec:
      strategy_id: str                      # "S01_orb" … 00_OVERVIEW 카탈로그와 1:1
      playbooks: tuple[str, ...]            # 매핑 playbook (PLAYBOOKS ⊆ 강제·fail-loud)
      archetype: str                        # BREAKOUT/RECLAIM/PULLBACK (레짐 정합 판정용)
      enabled: bool = True                  # ⭐기본 true (대표님 2026-07-02)
      manage: ManageParams | None = None    # None=글로벌 기본 → byte-identical
      grade_risk_mult: dict[str, float] | None = None  # None=공통 기본(§P2)
  ```
  `STRATEGY_REGISTRY: dict[str, StrategySpec]`(S01~S08·00_OVERVIEW 표와 동일 매핑) +
  `resolve_strategy(playbook) -> StrategySpec | None` + env `STRATEGY_DISABLED`(콤마 리스트 —
  SCAN_DISABLED_ENGINES와 동형·격리 스위치). playbook→strategy 유일성 드리프트 가드 테스트.
- [x] **P1-2 enabled 소비 배선 ✅**: order_loop `_evaluate_and_submit_entry`·observe `_dry_run_entry`에서
  primary playbook의 strategy가 disabled면 **진입만 스킵**(reason="strategy_disabled" 기록 —
  reject_tracker 입력). 보유 포지션 관리/청산은 계속(격리=신규 진입 차단만).
- [x] **P1-3 Position에 strategy_id 운반 ✅**(shadow 경로·EntrySnapshot 은 feature_snapshot provenance 로. **live fill 경로 스탬프는 P2-3 과 묶음** — EntryDecision 스키마 변경 1회로 grade+strategy_id 동시): `Position(strategy_id: str | None = None)` additive
  필드(default None=기존 생성자 전부 무변경)·D7 persist 왕복·trade_events ENTRY_SNAPSHOT 스탬프.
- 검증: pytest + 신규 스펙/드리프트 테스트 + default 상태 byte-identical(전 전략 enabled·오버라이드 0).

## P2 — Graded Conviction 사이징 (핵심)

**목표**: 진입 강도 = 이산 3등급(A/B/C) → 리스크 배수. ENTER_SMALL 이진 반감(rr_ratio=None 버그
포함) 체계를 등급 사이징으로 **대체**.

- [x] **P2-1 신규 `engine/entry/conviction.py` ✅(2026-07-02)** — 결정론 점수 규칙(전 입력 실존 확인 2026-07-02):

  | 입력 | 소스(실존) | 점수 |
  |---|---|---|
  | 레벨 confluence | `key_levels.support_zone_count`(schema:184)·`LEVEL_CONFLUENCE_n` 태그 | ≥2 → +1 |
  | rvol 밴드 | `ActivationResult.rvol_band`(models.py:65) | CONFIRMED +1 / SOFT 0 |
  | 종목 추세 | `cand.engine_votes` `TREND_STATE_*` 태그 | UPTREND +1 / DOWNTREND −1 |
  | 확장도 | (진입가−트리거 레벨)/레벨 — 호출부(order_loop/observe)가 둘 다 보유 | ≤1% +1 / >2.5% −1 (O'Neil 5%·SSRN 4729284 기하, research 03) |
  | 레짐 정합 | `kospi_regime_state` × StrategySpec.archetype | BULL×BREAKOUT/BEAR×PULLBACK +1 · BEAR×BREAKOUT −1 (research 04 F1) |

  합산 → **A ≥3 / B 1~2 / C ≤0**(임계 env `CONVICTION_GRADE_A_MIN/B_MIN`). 신호 부재=0점
  (honest-absent·부재로 벌점 금지). 순수 함수·frozen dataclass 반환(`ConvictionGrade`: grade·score·
  inputs 분해 — 측정 스탬프용).
- [x] **P2-2 등급→배수 배선 ✅**: `RiskSizer.size_long(..., risk_multiplier: float = 1.0)` 파라미터
  additive(default 1.0=byte-identical) — risk_amount×mult. env `GRADE_RISK_MULT_A=1.5 / _B=1.0 /
  _C=0.5` + **base `SIZING_RISK_PER_TRADE_PCT` 기본 1.0→0.5 하향** ⇒ A=0.75%/B=0.5%/C=0.25%
  (Qullamaggie envelope 0.25~1%·research 02 — prior·env 조정 가능).
- [x] **P2-3 EntryDecider 대체 ✅**(EntryDecision에 grade+strategy_id 스탬프·position_factory→Position 라이브 스탬프·risk_tracker 임계 소비 제거): `enter_small_threshold`(동적 p50)·`rr_checked=False→반감` 분기
  제거 — qty는 이미 등급 반영이므로 decider는 ENTER_NOW 반환 + `EntryDecision`에 grade 스탬프
  (스키마 additive). **rr_ratio=None 상시 반토막 버그(감사 S1) 이 단계에서 구조적 해소.**
  ENTER_SMALL 액션은 스키마에 유지(하위호환)하되 생산 경로 제거·주석 명시.
- [x] **P2-4 shadow parity ✅**(EntryEvalRow conviction 필드·consider_entry/arm risk_multiplier+meta·legacy _size 배수): observe `_dry_run_entry`→`consider_entry`에 동일 grader 산출 전달
  (`ShadowBook` sizing에 risk_multiplier 적용). **order_loop과 shadow가 같은 conviction.py 순수
  함수 소비**(단일 소스·미러 금지).
- [x] **P2-5 측정 스탬프 ✅**(feature_snapshot conviction + cohort by_grade 복합 축 grade_cohorts): grade·score·inputs를 ENTRY_SNAPSHOT/trade_events에 기록 →
  `trade_journal_cohort`에 grade 축(setup_archetype×grade) — **조정 체크포인트: 등급별 net-R
  단조성(A>B>C)·등급 n≥30 후 배수 조정, 단조성 붕괴=입력 재설계 신호**(research 02 §3).
- 검증: 분기표 테스트(원칙 H — 입력 5축 × 부재/발화 조합)·parity 테스트(동일 입력→order/shadow
  동일 grade·qty)·pytest 전체. **deep-review order-path 렌즈 + v3-safety-reviewer 필수.**

## P3 — 컨텍스트 소프트 가중 (사이징 곱셈 체인)

**목표**: `combined_mult = grade × vol_target × regime_strategy` clamp **[0.25, 2.0]**(크립토
executor 체인 패턴·research 01). 전부 소프트(하드 게이트 금지 — research 04 §⑦ 근거 5).

- [x] **P3-1 vol-targeting ✅(2026-07-02)**(학술 최강·1순위): KOSPI 20d 실현변동성(KospiRegimeFeed 기존 close
  윈도우 재사용·신규 fetch 0) → `vol_mult = clamp(target_vol/realized_vol, 0.5, 1.5)`
  (env `VOL_TARGET_ANNUAL_PCT` prior 12%·Barroso-Santa-Clara, research 04 F2-1).
- [x] **P3-2 레짐×전략 ✅**(⚠️설계 정정: grade 5축→4축 — 레짐 축을 P3 연속 배수 한 곳으로 이관, 이중계상 제거·research 04 처방=연속 스케일링·감쇠 하한 0.5 boot 강제): StrategySpec.archetype × 3-state — BEAR×BREAKOUT계 **0.6**(0.5~0.7 중앙)·
  SIDEWAYS×BREAKOUT **0.8**·그 외 1.0(env 테이블). 감쇠 하한 0.5(0 금지 — 전 레짐 표본 생산 유지).
- [x] **P3-3 mult 분해 스탬프 ✅**(EntryEvalRow.context_mults + shadow feature_snapshot conviction에 vol/regime/final): trade_events에 grade/vol/regime mult 각각 기록(조정 근거 데이터).
- defer(정직): 주도 섹터 ×1.1~1.3·테마 클러스터 체감은 신호 배선 상태(sector RS 시계열·theme title
  피드 미배선) 확인 후 후속 — 소비자 없는 선제 계수 금지(원칙 D).
- 검증: clamp 경계·조합 분기 테스트 + parity + pytest.

## P4 — 전략별 관리 차등 훅

**목표**: 스톱/TP/트레일이 전략별로 다를 수 있는 배선(값은 각 전략 트랙 S01~에서).

- [x] **P4-1 ✅(2026-07-02)**: `PositionManager.manage` 진입에서 `position.strategy_id`(P1-3) →
  `StrategySpec.manage` resolve(None=글로벌 기본 — **오버라이드 0이면 byte-identical**).
  order_loop·shadow 공용(consider_manage가 동일 PositionManager 재사용이라 자동 파급).
- [x] **P4-2 ✅**(크립토 참고치는 research 01 §④에 이미 기록 — S04/S06 트랙에서 KR 재도출): swing 계열 prior 참고치(크립토 style_manager: SL×1.5·TP1 1.5R·TP2 3.5R — research
  01·KR 재도출 대상)를 S04/S06 트랙 research로 이관 기록. S00에서는 오버라이드 미설정.
- 검증: resolve 우선순위 테스트·기본값 byte-identity·pytest.

## P5 — 검수·마감

- [x] ✅ deep-review(66 agent·6렌즈 r1 could-not-break·refute 단계는 세션한도 유실→메인 직접 대조 대체) + v3-safety-reviewer(PASS·6건 수정) + narrow-verifier x2 TRUE(불변식:
  "risk_multiplier는 risk_amount에만 곱해지고 stop 기하를 바꾸지 않는다" 등) — 전 finding 실코드
  대조 채택/기각.
- [x] `S00_common/result.md` ✅ 박제: 커밋 해시·테스트 수·env 노브 표·shadow 가동 스냅샷·조정
  체크포인트 등록(등급 단조성·mult 분해).
- [x] 00_OVERVIEW 상태표 S00 → 🟢 ✅, S01(ORB) 착수 준비(연구 03 §1이 이미 research 절반).

## 신규 env 노브 (전부 prior — shadow 조정 대상)

| env | prior | 근거 |
|---|---|---|
| `STRATEGY_DISABLED` | ""(전 전략 enabled) | 대표님 2026-07-02 |
| `SIZING_RISK_PER_TRADE_PCT` | 1.0→**0.5** | Qullamaggie envelope(research 02) |
| `GRADE_RISK_MULT_A/B/C` | 1.5/1.0/0.5 | 실무 스프레드 2~4배 내 3배(research 02) |
| `CONVICTION_GRADE_A_MIN/B_MIN` | 3/1 | 5축 점수 설계(§P2-1) |
| `VOL_TARGET_ANNUAL_PCT` | 12 | Barroso-Santa-Clara(research 04) |
| `REGIME_MULT_BEAR_BREAKOUT` 등 | 0.6/0.8/1.0 | CGH·DM 방향 prior(research 04) |
| `SIZING_MULT_CLAMP_LO/HI` | 0.25/2.0 | 크립토 체인 패턴(research 01) |

## 실행 순서·커밋 단위

P0 → P1 → P2 → P3 → P4 → P5. 페이즈당 커밋 1개+pytest 전체 green. P2·P3은 order-adjacent →
페이즈별 deep-review. 전체 예상 회귀면: order_loop(±60줄)·observe(±40)·risk_sizer(+15)·
entry_decider(−30/+20)·shadow_lifecycle(+30)·신규 2모듈(strategy_spec·conviction)+테스트.
