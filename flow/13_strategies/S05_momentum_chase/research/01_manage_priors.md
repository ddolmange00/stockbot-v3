# S05 모멘텀 추격 — 관리 prior + emit 자격 자료조사 (2026-07-05)

> 2트랙(내부 실측 + 외부 문헌). 검증도: A=피어리뷰 · B=실백테스트 · C=실무 수렴 · 미검증=명시.

## 1. 내부 사실 (결정적)

- **emit 생산자 0**: INTRADAY_MOMENTUM_CHASE를 allowed_playbooks에 넣는 곳 전 리포 부재 — 실후보
  **0/405**(KR_INTRADAY 13파일·06-05~07-03: SWING_BREAKOUT 230·TREND_FOLLOW 64·ORB 4·CHASE 0).
  개방 전 S02와 동형(승격 = firewall 미등록). candidate_type `INTRADAY_MOMENTUM`(rvol≥2 ∧ |gap|<1%)은
  50/405 실존 + activation 정합(`INTRADAY_MOMENTUM→(rvol_confirm, vwap_control)`) 기배선.
- **key_levels 채움율(405)**: prior_high **100%**(candidate_writer가 daily bar 폴백으로 항상 채움) ·
  support 74% · support_zone_lo 39% · vwap 0(RECLAIM 동시-emit 시만 — 조건부라 S05 단독 부적합).
- 트리거 현행: watcher BREAKOUT 공용(trigger=prior_high·chase cap 3.0%·resistance 폴백 금지).
  intraday_vote는 분봉만 보유(daily prior_high 미접근) — emit 자격은 분봉 자기완결이어야 함.
- **scenario target 빈곤(S05 고유)**: 진입 앵커=prior_high인데 breakout target 후보에 prior_high 포함 →
  resistance_zone_hi/supply_zone_lo 부재 시 target=None(rr=None) — 측정 시 인지(구조 개선은 후순위).
- thesis = breakout_momentum_long(S01/S04와 동일)·invalidation=("trigger_level_break_intraday","rvol_collapse")
  — **stop_source="prior_high"("돌파레벨 재이탈")와 의미 정합**.

## 2. 외부 근거 요지

- **손절** [C 수렴 + B 반례]: 실무 = 직전 풀백 저점/구조 하단 + ATR(5m) 1.5~2.0x 버퍼·"스톱을 억지로
  좁히지 말고 사이즈 축소"(Van Tharp fixed-R). 반례: Zarattini/Aziz ORB 계열은 극단 타이트(0.05×ATR14)
  + 무목표 EoD가 최고 성과(저승률·고R 감내 전제 — 우리 사다리 구조와 다른 철학·참고만).
  https://papers.ssrn.com/sol3/papers.cfm?abstract_id=4729284
- **확장 진입 처리** [C·IBD 수렴]: 피벗 +5% 초과 = chase 금지(진입 거부) — watcher 3% cap이 이미 더
  보수적으로 집행 중(추가 작업 불요·정합 확인).
- **익절** [C 수렴]: TP1 = **1.5~2R 또는 직전 스윙하이에서 절반**, 잔량 트레일(9EMA/VWAP). parabolic
  클라이맥스(볼륨 팽창+위꼬리+RSI>80) 시 부분익절 가속 — v1 미표현(fade 감지 ◻·§6 Stage).
- **base rate**: 돌파 승률 20~40%·첫 돌파 실패 40~70%(범위·실무 통계)·고볼륨 돌파 throwback 70~74%
  (Bulkowski — 추격은 정의상 고볼륨 부분집합 = 되돌림 base rate 높음). "늦은 진입 RR 악화" 정량 계수
  = 문헌 부재(미검증 — shadow 확장도×net-R 회귀로 확정). https://thepatternsite.com/throwbacks.html
- **시간** [A]: U-shape(개장 1~2h 최적·미드데이 최악) · KOSPI MIM(MDPI JRFM 2022 — overnight+둘째 30분이
  마지막 30분 예측·비용 차감 후 유효·"약한 증거" 분류 상충 있음) · 15:19 컷 = 연속체결 내 청산 보장 정합.
  https://www.mdpi.com/1911-8074/15/11/523
- **KR VI** [A/공식]: 동적 VI(3~6%)·정적 VI(기준가 ±10%) → 2분 단일가+랜덤엔드. 함의: 기준가 +8~9%
  구간 신규 추격 = 정적 VI 완충 필요(**구조 도출·문헌 아님** — 백로그). 동적 VI는 안정화 유효·정적은
  제한적(Eom et al. JRFM 2022). https://www.mdpi.com/1911-8074/15/3/105

## 3. 미검증 잔여 (shadow 확정)

① tp1_r 1.5의 우위(1.5~2R 범위 하단 선택) ② 확장도×net-R 계수 ③ 클라이맥스 부분익절 가속(fade 감지
미표현) ④ VI 완충 게이트 임계 ⑤ 보유시간 분포(문헌 부재) ⑥ emit 자격(세션 신고가 근접 밴드)의 적정폭.
