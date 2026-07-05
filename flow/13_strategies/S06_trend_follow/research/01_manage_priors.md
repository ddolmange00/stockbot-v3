# S06 추세추종 스윙 — 관리 prior 자료조사 (2026-07-05)

> 2트랙. 검증도: A=피어리뷰 · B=실백테스트(1차 판독) · C=실무 · 보간=명시.

## 1. 외부 근거 요지

- **러너 보존 = 추세추종 수익의 원천** [B·최강 출처]: Wilcox & Crittenden 2005(24,000종목·22년·
  18,000+ 트레이드·상폐 포함·비용 차감·PDF p.7 직접 판독): 승률 49.3%·win/loss **2.56**·**승자 보유
  441일 vs 패자 175일**·트레이드 17%가 +50% 이상(우측꼬리). 조기 익절은 이 비대칭 파괴.
  https://www.cis.upenn.edu/~mkearns/finread/trend.pdf
- **트레일 강건성** [B]: 동 논문 — ATR 트레일 8→12 배수 전수 테스트 "no material differences" →
  방식·배수 미세튜닝보다 **"안 좁히기·이익 방향만 이동" 불변식**이 본질. 표준 관행 = Chandelier
  22일/3×ATR·터틀 10/20일 저가(전량 청산·부분익절 없음).
- **부분익절 상한** [산술+C]: 넣더라도 **≤1/3·≥1R**(blended-R 훼손 상한 역산 — 직접 실증 부재·미검증).
- **base rate**: 승률 40~50%·RR≥2·승자 보유≫패자(2.5배). 수일~수주 스윙 구간의 직접 문헌치 부재 —
  포지션(수개월)과 평균회귀(수일)의 **보간 구간**임을 명시.
- **KR 質 필터 재확인** [A]: 전 종목 횡단면 모멘텀 무유의 → KOSPI200 한정 유의(arXiv 1211.6517 —
  독립 재확인). 개별종목 시계열 추세추종 KR 직접 실증 = 미검증(shadow 1순위).

## 2. 내부 사실 (요지)

- **emit 생산자 1곳**: `volume_money_surge_engine` — 양봉 ∧ 거래대금 ≥₩100억 ∧ 거래량 ≥5×20일평균
  (Llorente 2002 "informed-trading momentum **1~5일 지속**" 근거 주석). support=**surge_low**(폭증봉
  저가 = "연속성이 지켜야 할 바닥") — paired 레벨 100% 채움(130건 실측).
- **코드가 이미 지속형으로 선언**: thesis=`trend_follow_long`·기대경로=**`breakout_extension`**·
  invalidation=`vwap_loss_intraday`·chase 분류=`_CHASE_TYPES`(buffer 3%) — S03s(평균회귀·rebound·
  support_break)와 전 축 상이. **S03s 값 복사 금지의 구조 근거.**
- 실행 = watcher `_pullback` resting-limit(밴드 1%)·**사다리 미대상**(단일 진입만) → stop_source가
  단일/live 경로에서 실작동(S03s와 다른 결정 조건).
- **모집단 주의**: 130건 중 (SWING_BREAKOUT 동시) 63건은 스윙우선 primary 규칙에서 S04로 흡수(정상 —
  첫 SWING_* = BREAKOUT idx4 < TREND idx6) → **S06 cohort 표본 = 단독-emit 61건(47%)**.
- 테스트 핀: manage None others 5→4·S06 전용 값-핀 신설 관례·동결 리터럴은 manage/stop만이면 무접촉.

## 3. 값 도출 (보간 명시)

Wilcox(수개월 러너)와 Llorente(1~5일 지속)의 지평 차 → S04(수주 구조 돌파: tp2 3R/trail 2R)보다
한 단계 완화한 보간: **tp1 1R/25%(≤1/3 상한) · tp2 2.5R/40% · trail 1.5R**. stop_source는 검토 후 **None 유지**(구현 중 자가 반증 — PULLBACK 앵커≈support라 구조 스톱 ~0.4ATR 초근접 = 갭 관통·느슨-스톱 실증 배치). 전부 미검증 prior — shadow 조정.

## 4. 미검증 잔여 (shadow 확정)

① 보간값 전부(tp2 2.5R·trail 1.5R·fraction) ② lowering-only→무조건 stop 거동 변경의 실효
③ KR 개별종목 시계열 추세추종 ④ 단독-emit 61건 표본 속도 ⑤ 시간손절(1~5일 지속 근거 — time_stop 미배선).
