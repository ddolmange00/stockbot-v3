# S00 완성 결과 — StrategySpec 1급화 + Graded Conviction 사이징 (2026-07-02~03)

> research(4축·`research/01~04`) → plan(`plan/01_s00_plan.md`) → 구현 P0~P5 전 완료.
> **prior-first**: 모든 수치 = 문헌 prior·env 노출·shadow cohort 로 조정.

## 커밋 체인

| 커밋 | 내용 |
|---|---|
| `dd563ee` | P0 왜곡 제거 3건(shadow 리스크게이트·MTF/sector 상수·disclosure_block 생산 배선) |
| `f1f947e` | P1 StrategySpec 1급화(레지스트리·enabled=true 기본·격리 스위치·Position strategy_id) |
| `5d1f673` | P2-1/2 conviction 4축 등급기 + 사이저 risk_multiplier(base 0.5%) |
| `5448a8d` | P2-3~5 전 경로 배선(decider 대체=rr 반토막 버그 해소·shadow parity·측정 축) |
| `2a4bb83` | P3 컨텍스트 곱셈 체인(vol-targeting 12% x 레짐x전략·clamp[0.25,2.0]·grade 4축화) |
| `07f63a5` | P4 전략별 ManageParams resolve 훅(오버라이드 0=byte-identical) |
| `3900896` | P5-a 안전검수 반영 6건(strategy_id 영속 왕복·live 저널 스탬프·정직 주석) |
| (마감 커밋) | P5-b deep-review r1 반영(sideways floor·restore NaN 가드·docstring·테스트 6종)+result |

**테스트**: 4,653(착수 전) → **4,687 passed** (+34) · make lint clean · 각 커밋 green.

## 무엇이 바뀌었나 (매매 흐름 관점)

1. **전략 = 1급 선언**(`engine/strategy/strategy_spec.py`): S01~S08 레지스트리·9 playbook 유일
   매핑·**enabled=true 기본** — `STRATEGY_DISABLED` env 로 부진 전략만 일시 격리(진입만 차단·보유
   관리/청산 계속·오타=boot fail-loud). Position/EntryDecision/저널에 strategy_id 관통(재시작 생존).
2. **진입 사이즈 = graded conviction**(`engine/entry/conviction.py`): 4축 결정론 점수
   (confluence·rvol 밴드·종목 추세·확장도, 부재=0점) → A/B/C → base 0.5% x {1.5/1.0/0.5}
   = **0.75/0.5/0.25%**. (구) rr_ratio 미배선으로 전 진입 상시 반토막이던 편향 구조 해소.
3. **시장 컨텍스트 = 연속 소프트 배수**: vol-targeting(12%/실현변동성, clamp[0.5,1.5]) x
   레짐x전략(BEAR x BREAKOUT 0.6·SIDEWAYS 0.8·하한 0.5 boot 강제) → 최종 clamp[0.25,2.0]
   ⇒ **실효 리스크 정확히 [0.125%, 1.0%]/trade**(deep-review 산술 전수 검증·문헌 envelope 일치).
4. **전략별 관리 차등 훅**: position.strategy_id → StrategySpec.manage(TP/트레일 사다리) —
   S01~ 트랙에서 값 설정 시 즉시 갈라짐. order/shadow 동일 PositionManager 라 양 경로 자동.
5. **shadow 충실도**: 진입에 daily-loss/DD/gross 게이트 미러(D2 net 회계+일자 리셋+D7 영속)·
   disclosure_block 미러 — net-R 낙관 편향 제거.
6. **측정**: 등급·배수 분해가 EntryEvalRow·ENTRY_SNAPSHOT feature_snapshot·live 저널에 스탬프,
   cohort `grade_cohorts`(setup|grade=G) 축 신설.

## 검수 요약 (자체 스택 — self-reviewed, no cross-model)

- **v3-safety-reviewer(P2)**: PASS·S0/S1 없음. accepted 6건 전부 수정(`3900896`) — 핵심:
  strategy_id 라이브 영속 왕복(재시작 시 전략별 관리 무음 이탈 차단).
- **deep-review 하니스**(66 agent·order-path 6 렌즈): **round-1 전 렌즈 could-not-break** —
  계약 8항(배수=예산만·hard block 무우회·parity 단일 소스·격리=진입만·additive 하위호환·
  이중계상 금지 등) 방어 성공 + envelope 산술 전수([0.125,1.0]%). ⚠️ **round-2/refute/
  completeness 는 세션 한도로 유실** → r1 finding 제목 전수를 메인이 직접 실코드 대조로 대체:
  채택 4(sideways floor 미검증→boot 강제·equity 복원 NaN=게이트 무음 무력화→가드·decider
  모듈 docstring 거짓 서술→정직화·커버리지 갭→테스트 6종) · 기각/의도적 다수(armed limit
  체결=live-faithful·PULLBACK 확장축 상시 +1=limit 진입이 정확한 자리인 사실 그대로 등).
- **narrow-verifier(blind) x2**: ①배수=예산만·stop 불변 TRUE ②격리=진입만·보유 무접촉 TRUE.

## env 노브 (전부 prior — shadow cohort 로 조정)

| env | prior | 근거 |
|---|---|---|
| STRATEGY_DISABLED | "" (전 전략 enabled) | 대표님 2026-07-02 |
| SIZING_RISK_PER_TRADE_PCT | 0.5 | Qullamaggie envelope(research 02) |
| GRADE_RISK_MULT_A/B/C | 1.5/1.0/0.5 (단조 boot 강제) | 실무 스프레드 2~4배(research 02) |
| CONVICTION_GRADE_A_MIN/B_MIN | 3/1 (4축) | plan §P2-1 |
| CONVICTION_CONFLUENCE_MIN | 2 | research 02 confluence 축 |
| CONVICTION_EXT_BONUS_MAX/PENALTY_MIN_PCT | 1.0/2.5 | O'Neil 5%·SSRN 4729284(research 03) |
| VOL_TARGET_ANNUAL_PCT (+LO/HI 0.5/1.5) | 12 | Barroso-Santa-Clara(research 04) |
| REGIME_MULT_BEAR/SIDEWAYS_BREAKOUT | 0.6/0.8 (하한 0.5 boot 강제) | CGH·DM 방향 prior(research 04) |
| SIZING_MULT_CLAMP_LO/HI | 0.25/2.0 | 크립토 체인 패턴(research 01) |

## 조정 체크포인트 (shadow 가동 후)

1. **등급 단조성**: `grade_cohorts`에서 등급별 net-R A>B>C·등급 n≥30 → 배수/임계 조정.
   단조성 붕괴 = 축 재설계 신호(research 02 §3).
2. **mult 분해**: EntryEvalRow.context_mults·feature_snapshot 으로 vol/regime 배수의 기여 검증.
3. **PULLBACK 확장축 상시 +1**(의도된 의미론: limit=정확한 자리): 등급 분포가 archetype 간
   비교 불가하게 쏠리면 축 정규화 재검토.

## 잔여 위험 (정직 표기)

- deep-review **refute/completeness 미실행**(세션 한도) — r1 제목 기반 직접 대조로 대체했으나
  refute 단계의 독립 반증은 부재. 모델-독립 교차 부재(⛔Codex). 후속 큰 변경 시 재실행 권장.
- order_loop 라이브 경로의 conviction 배선은 유닛/소스 핀 수준(기능 통합 테스트 갭 — 봇은
  shadow 전용 가동이라 즉시 위험 아님·라이브 점화 전 attended 필수).
- 이론 prior 인 만큼 **성과 주장 없음** — shadow cohort 가 유일한 판정자.
- STRATEGY_DISABLED 오타 = boot fail-loud(보유 포지션 manage 도 부팅 불가) — env 규율 준수 필요
  (기존 env 검증 관례와 동일한 트레이드오프·의도된 선택).
