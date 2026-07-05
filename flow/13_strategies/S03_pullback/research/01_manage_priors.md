# S03 눌림(단타/스윙) — 관리 prior 자료조사 (2026-07-05)

> 2트랙(내부 실측 + 외부 문헌 — Wayback 원문 파싱 포함). 검증도: A=피어리뷰 · B=실백테스트 공개 ·
> C=실무 · 기각=원문 대조 실패(검색 합성 아티팩트).

## 1. 외부 근거 요지

- **눌림 = 고승률·저RR 평균회귀 프로파일** [B·2독립 수렴]: QS SPY 눌림(1993~2021·MA200↑∧MA20↓∧RSI5<45
  → RSI5>65 청산): 승률 82%·평승 +1.9% < 평패 −2.3%(RR≈0.83)·PF~2. Alvarez(Russell 3000): 평균회귀
  이익은 첫 며칠 집중·**6 bar 후 평균 손실 전환** — 러너로 끌면 EV 깎임.
  https://www.quantifiedstrategies.com/pullback-trading-strategy/ ·
  https://alvarezquanttrading.com/blog/n-day-exits-with-mean-reversion/
- **조건부 러너 여지(스윙)** [중·Bulkowski]: throwback 후 breakout 레벨 **위 유지** 확인 시 이후 +40%
  (n=400) vs 이탈 후 회복 +29%(n=2,767) — 러너는 "유지 확인" 조건부만(현 사다리로 미표현·fade/확인
  감지 = §6 Stage). https://thepatternsite.com/throwbacks.html
- **2-leg 사다리 실증 지지** [B·D3 직접 근거]: QS averaging-down(SPY·2-leg 50/50): 단일 대비 승률
  74→83%·PF 2.0→3.1·MDD 23→17%·return/exposure 39.8→55.8%(CAGR 8.6→8.1 근소 희생). **60/40 배분
  실증은 부재**(50/50만) — shadow A/B 대상. 지수 ETF 결과·개별주 이전성 별도.
  https://www.quantifiedstrategies.com/averaging-down-trading-strategy/
- **0.5×ATR 아래 지정가 대기** [B·Alvarez]: 시가 진입 대비 per-trade 이익 ~2배·노출 33%↓ — D3의
  zone_lo leg 대기와 방향 정합. https://alvarezquanttrading.com/blog/mean-reversion-entry-at-open-vs-intraday-pullback-vs-confirmation/
- **스톱 버퍼 실증** [정직 기각 + 앵커]: "0.3~0.5×ATR 실증"·"false-trigger 65/38/21%"는 **원문 대조
  실패(검색 합성) — 근거로 사용 금지**. 실증 앵커: 최근접 minor low는 throwback이 routinely 관통
  (두 번째 구조 저점 아래 권장·Stoplocate) · 직전 상승분 67% 되돌림 지점 스톱 = 2/3 생존(n=1,956·
  중앙 되돌림 59%·피보 스파이크 없음 = 피보 기각) · 스톱-엔트리 4% 미만 = 1개월 내 ~50% 소진.
  현행 plan_stop(zone_lo−0.4ATR)은 미검증-관행 prior로 표기. https://thepatternsite.com/Stoplocate.html ·
  https://thepatternsite.com/fib.html
- **시간**: 단타 눌림 arm 윈도우 = 개장 후 30~60분·VWAP형 11~13시(C·준검증 — S03d 디텍터 설계 입력) ·
  스윙 시간손절 prior = **5~9일 soft**(하드 강제 단독은 비개선 — 완화 청산 결합 시만·Alvarez).
- **KR** [A]: 개인 = contrarian(Choe-Kho-Stulz 1999 JFE — KOSPI 전수 체결) → 지지선 개인 매수 유입은
  구조 실재하나 엣지 방향은 상충 병존(유동성 프리미엄 vs noise trader) — 미판정.
  https://www.sciencedirect.com/science/article/abs/pii/S0304405X99000379

## 2. 내부 사실 (요지 — 조사 원문 file:line)

- **S03d = 디텍터 부재**(INTRADAY_PULLBACK_RETEST emit 생산자 0 — adapter/EngineSpec 없음·S02의 승격
  누락보다 한 단계 아래). 실후보 0/435. → **prior 채우면 사문. 디텍터 신설이 선결**(별도 슬라이스).
- S03s 생산자 3엔진(oversold_reversal·volume_dryup·pullback_52w — 전부 다중 AND) → 희소는 신호
  conjunction의 자연 결과(게이트 아님). 실후보 5/435·support 5/5 채움·유효 zone 1/5(degenerate 빈발).
- **사다리(D3)는 shadow 전용·S03 쌍만 대상**: 자체 plan_stop(zone_lo−0.4ATR) 소유 = spec.stop_source
  는 사다리 경로 무효과·단일 폴백/live만 변경. structure(무조건·버퍼 0.4) vs watcher support_floor
  (lowering-only·0.5) 의미 차 = stop_source 설정은 거동 변경. **manage는 사다리 포지션에 자동 적용**
  (leg2 가중평단 rebuild 후 R 재산 — 추가 배선 불요).
- 잠복(착수 시 주의·백로그): ①consider_plan_entry가 watcher 앵커∈zone 미검증(현재 degenerate라 미발화)
  ②zone degenerate 빈발(confluence count≥2 생산 조건 — 채움율 37%).

## 3. 미검증 잔여 (shadow 확정)

① tp1_fraction 0.6·tp2 1.5R(평균회귀 편향 값 자체) ② 60/40 vs 50/50 사다리 배분 A/B ③ plan_stop
버퍼 0.4ATR ④ 시간손절 5~9일(time_stop 미배선 — 09 plan) ⑤ 종가 vs 장중 이탈 확인 ⑥ 지수→개별주 이전성.
