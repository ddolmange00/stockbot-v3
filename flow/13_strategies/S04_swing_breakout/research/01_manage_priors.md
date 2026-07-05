# S04 스윙 돌파 — 관리 prior 자료조사 (2026-07-05)

> 2트랙: 내부(코드 계약·기존 research·shadow 표본) + 외부(문헌 fan-out·1차 출처 정독). 검증도 3분류:
> [강]=2출처+ 또는 산술/1차 대표본 · [중]=단일 1차 DB · [미검증]=방향만·shadow 조정 대상.

## 1. 외부 근거 요지 (출처는 각 항목)

- **트레일링** [강/미검증 혼합]: Chandelier 표준 = 22일 HH − 3.0×ATR(22)(Le Beau·StockCharts). 타이트
  트레일은 MDD↓ 대가로 총이익 대폭 훼손(QuantifiedStrategies 백테스트 종합) · 스톱의 가치는 모멘텀 존재
  시에만(Kaminski-Lo 2014 SSRN 968338 — 돌파 추세추종은 해당). "3.0이 최적"이라는 수치 자체는 미검증.
  https://chartschool.stockcharts.com/table-of-contents/technical-indicators-and-overlays/technical-overlays/chandelier-exit ·
  https://www.quantifiedstrategies.com/trading-exit-strategies/ · https://papers.ssrn.com/sol3/papers.cfm?abstract_id=968338
- **부분익절 vs runner** [강(방향)]: 부분익절은 승리 trade 기대값을 기계적으로 축소(산술 ½·1R+½·2R=1.5R<2R) ·
  판 승자가 보유 패자를 12개월 +3.4%p 아웃퍼폼(Odean 1998 JF — 개인계좌 데이터·시스템 백테스트 아님 정직 표기) ·
  추세추종 수익원 = 우측 꼬리(터틀 승률 30~40%인데 대형 승자가 전부). **TP1+runner가 trail-only를 이긴다는
  직접 실증 = 미발견.** 절충 근거 1건: throwback 존 앞 소량 de-risk(≤1/3).
  https://onlinelibrary.wiley.com/doi/abs/10.1111/0022-1082.00072 · https://www.metriclan.com/blog/partial-profit-taking
- **measured move** [중 — Bulkowski 26,000+ 패턴 美 DB]: 높이 1.0× 도달률 60~70%(패턴별 14~83% 분산) →
  본인 권고 = 높이×도달확률(≈0.66×)로 당겨 잡기. "목표 도달 시 전량 vs 부분" 직접 실증 미발견 — 목표는
  정밀 타겟이 아닌 확률 존. https://thepatternsite.com/measure.html
- **throwback/실패 base rate** [중]: 상방 돌파 55%가 10일 내 돌파가 복귀(평균 5일 상승 후) · 그중 70%는
  상승 재개 → 하드 실패 ≈ 20~30%, "돌파 후 +10% 미달" 완화 실패 = 14%(1990s)→28~44%(2000s·레짐 의존).
  블로그 통설 "60~70% 실패"는 정의 혼동(throwback 포함) — 기각. https://thepatternsite.com/throwbacks.html ·
  https://thepatternsite.com/FailureRates.html
- **타임스톱** [혼합 prior]: 단일 실증 부재 — 합성 앵커: throwback 시간축(5~10거래일이 works/fails 1차 판별창) ·
  실무 스윙 보유 2~10일 · triple-barrier vertical(López de Prado). 제안 = 10거래일 무진전(범위 5~15) ·
  가격위치 단독 판정 금지(throwback 자체는 실패 아님 — 70% 재개).
- **KR 특이** [학술·간접]: ±30% 확대(2015) 후 저주파 변동성 증가(arXiv 1805.04728) · magnet effect KR 합의
  부재 · 상한가 잠김 = 청산 불가·가격발견 이연(Kim & Rhee 1997 JF) → **트레일 = 갭-스루 전제 필수**(V3
  fill-through 회계와 정합) · KR 전체 universe 횡단면 모멘텀 부재/음 — KOSPI200급 질 필터가 돌파-지속
  prior의 전제(美 문헌 직이식 시 과대추정). https://onlinelibrary.wiley.com/doi/abs/10.1111/j.1540-6261.1997.tb04827.x ·
  https://www.emerald.com/insight/content/doi/10.1108/jdqs-11-2020-0028/full/html

## 2. 내부 사실 (file:line)

- 글로벌 ManageParams(`engine/position/models.py:56-76`): tp1_r=1.0/tp1_fraction=0.4/tp2_r=2.0/
  tp2_fraction=0.5/trail_r=1.0 — docstring 자인 "NOT V2-validated". 상태머신 = stop→TP1(+BE)→TP2(+trail)→
  RUNNER(1틱 1스텝·`position_manager.py:58-138`).
- **spec.manage = 전체 교체 계약**(`position_manager.py:48-56`) — 필드 병합 아님. 오버라이드 전략은 글로벌
  env(TP1_R 등)에서 이탈 → 결정: 레지스트리 리터럴 = 전략 선언 SSOT(IMPL_SPEC 불가침 "env 또는 StrategySpec"
  이 허용하는 노출 방식·전략별 env 폭발 회피).
- grade_risk_mult(`conviction.py:137-141`): 부분 dict·폴백 common(A=1.5/B=1.0/C=0.5 — Qullamaggie envelope
  1차 근거). **override 단조 검증 부재** = 잠재 결함(이번에 폐쇄). 레짐 감쇠는 ContextMult 별도 체인
  (BEAR×BREAKOUT 0.6 기배선) — grade에 중복 인코딩 금지.
- 진입 SL tier(`risk_sizer.py:39-45`): mega 1.0×ATR ~ micro 2.5×ATR(mid 1.5×) → trail_r(R단위)의 ATR 환산은
  tier 의존: **mid에서 2.0R ≈ 3.0×ATR = chandelier(22,3.0) 정합**·micro 2R=5×ATR(고변동 상향 지침과 정합).
- shadow 표본: SWING_BREAKOUT trade 10건 중 **closed 2건**(둘 다 TP1→BE→(1건 trail)→TRAILING_STOP_HIT) —
  n≈0 → 이론 prior 100% 가중이 정직(shrinkage).

## 3. 미검증 잔여 (shadow 실측으로 확정 — 원칙 G)

① trail 2.0R(≈3×ATR) 최적성 ② TP1 0.25 vs 0(trail-only) 비교 — **현 상태머신은 trail-only 표현 불가**
(TP1 미발화 시 영원히 INITIAL_RISK = trail 미가동) → 구조 확장은 §6 동적청산 Stage 귀속 ③ tp2_r=3.0 값
④ 타임스톱 10일(time_stop 미배선 상태 — 09 plan 귀속) ⑤ KR 캘리브레이션 전반.
