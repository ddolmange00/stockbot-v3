# S0D 자료조사 ① — 외부 실증 (2026-07-03·researcher/opus·출처 인용)

> 검수: self-reviewed, no cross-model. prior-first: 아래 prior 는 shadow 즉시 배선·cohort 조정
> (원문 일부의 "라이브 가중 금지" 프레이밍은 구 정책 표현 — 실자본만 성과 후).

## Q1. 구조 기반 손절 배치

- **Kaminski & Lo(J.Fin.Markets·MIT)**: 랜덤워크에선 손절이 항상 -EV, **모멘텀(양의 자기상관)
  국면에서만 stopping premium +**(월 50–100bp 실증). 평균회귀 국면 손절 = 반등 놓침.
  [MIT](https://dspace.mit.edu/handle/1721.1/114876) (정확 파라미터 본문 unverified)
- **Bulkowski 정량표**: 돌파가 대비 4% 스톱=월 48% 청산 / 8%=25% / 12%=11%. 돌파 후 한 달 내
  80%가 돌파가 하회(평균 -5.3%) — 지지 직하는 노이즈 빈발. **스윙로우 lookback 멀수록 청산률↓
  손실폭↑**(정량 트레이드오프). "구조 저가-2센트 + 변동성 스톱 중 먼 쪽" 조합이 변동성 단독 대비
  **+11%**. [Stops2](https://thepatternsite.com/Stops2.html)·[Stoplocate](https://thepatternsite.com/Stoplocate.html)
- 실무 수렴: 구조 너머 **0.3–0.5×ATR 버퍼**·하이브리드 "둘 중 넓은 쪽"(floor=ATR·cap=구조)·
  MAE 캘리브(승자 MAE의 ~0.8×보다 넓게). [traderssecondbrain](https://traderssecondbrain.com/guides/stop-loss-placement-methods)
- **prior**: `stop = min(구조 하단 − 0.4×ATR, entry − k_tier×ATR)`… 방향 주의 — 롱 스톱은 낮을수록
  넓음: **하이브리드 = 두 후보 중 "더 낮은(넓은)" 쪽**(구조 단독이 과타이트해 노이즈 청산되는 것 방지).

## Q2. 선제 손절 — 찬반 균형

- **확정 신호 위계**(오신호 낮은 순): 종가(바디) 이탈 확정 > 연속 2회 종가 > 리테스트 실패 —
  틱/꼬리 관통 단독은 무의미. **거래량 동반**(이탈봉 ≥ 20봉 평균×1.2 / RVOL>1.5)이 거짓이탈 감소.
  [bookmap](https://bookmap.com/blog/breakout-or-fakeout-the-3-point-checklist-for-confirmation)·[luxalgo](https://www.luxalgo.com/blog/5-false-breakout-strategies-for-traders/)
- **반대 증거(중요)**: 조기청산 평균 PnL이 만기보유보다 낮음(arXiv 2604.07355)·타이트 스톱이
  수익 반토막(옵션 백테스트)·Kaminski-Lo 국면 조건부. **"조기 손절이 원 스톱 대비 EV 개선" 직접
  백테스트 = 미발견(정직)** → shadow 비교 cohort 가 유일 판정자.
- **prior**: 선제 손절 = **3중 게이트**(①zone 하단 종가/N분 이탈 확정 ②이탈 거래량 ≥평균×1.2
  ③방어 실패 재확인) 전부 충족 시에만. 리스크 축소 방향이라 불변식 정합.

## Q3. 분할 진입·수정 규칙

- anti-martingale 표준: 이익 확인 후 증량·추가분<직전·2차 리스크는 1차 미실현이익이 커버.
  물타기와의 구분 = 사전 계획·리스크 비적층·방향 입증. [quantstrategy](https://quantstrategy.io/blog/pyramiding-strategies-how-to-safely-add-to-winning-trades/)
- **⚠️ 설계 긴장(연구자 적발)**: "2차 앞당김" = 계획 레벨 위 가격 체결 → 사다리 가격-내림차순
  불변식과 충돌 소지. **문헌에 직접 신호 부재(정직)**.
- **해소안(plan §0)**: 앞당김 체결 허용 구간 = **1차 진입가 미만 ∧ 계획 2차가 초과** —
  내림차순(1차 대비)은 보존되고, 높아진 체결가만큼 **qty 를 잔여 리스크 예산으로 재계산 축소**
  (총 1R 고정·수량 비증가 유지). 조건 신호 prior = 2차 레벨 상단에서 지지 확인(종가 방어+거래량 반등).

## Q4. KR 특수성 (VI·stop-hunt)

- 동적 VI ±2~6%(종목별)·정적 VI ±10%·발동 시 2분~2분30초 단일가. 동적=효과적·정적=제한적
  (MDPI 2022 초록). [MDPI](https://www.mdpi.com/1911-8074/15/3/105)
- **prior**: 스톱/2차 레벨을 VI 트리거 인접 배치 금지·VI 단일가 구간엔 신규 진입/앞당김 정지·
  선제 손절을 종가 확정 기준으로(위꼬리 stop-hunt 흡수). KR stop-hunt 정량 실증 = 미발견(보수 버퍼로 대응).

## 미확인 총괄
Kaminski-Lo/MDPI/KRX 정본 본문·KR 소형주 stop-hunt 정량·선제손절 EV 직접 백테스트·앞당김 신호 —
전부 미확보/부재. shadow 비교 cohort(조기청산 vs 원스톱 counterfactual)가 판정자.
