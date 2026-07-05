# S02 VWAP 리클레임 — 관리 prior 자료조사 (2026-07-05)

> 2트랙(내부 실측 + 외부 문헌 fan-out). 출처 신뢰도: A=피어리뷰 · B=실백테스트 공개 · C=실무 플레이북 ·
> D=미검증(순환인용 의심 — load-bearing 금지).

## 1. 외부 근거 요지

- **관리 성격 = 지속형(핵심 판정)** [B]: 진입은 되돌림-회복이지만 관리는 모멘텀-지속이 수렴 —
  Zarattini & Aziz 2023(SSRN 4631351·QQQ 2018-23): "VWAP 위=보유 유지" 규칙만으로 Sharpe 2.1·MDD 9.4%
  (buy-hold 0.7/37%). 실무 수렴 = "1차 목표(HOD/전일고가)에서 **절반 익절, 잔량 트레일**"(Snappchart·C).
  고정 타겟 전량 조기익절은 문헌 역행. https://papers.ssrn.com/sol3/papers.cfm?abstract_id=4631351
- **손절 배치** [C·2출처 일치]: `min(리클레임 바 저가, VWAP−소버퍼)` + **총 리스크 ≥1.0×ATR(14) 하한**
  (타이트하면 wick noise-stop). VWAP 라인 정확히에 스톱 = 전 출처 반대.
  https://www.snappchart.app/blog/strategy-playbooks/vwap-momentum-trading-strategy ·
  https://crosstrade.io/learn/trading-strategies/vwap-reversion
- **실패(재이탈) 판정** [C·3출처 수렴 — 가장 신뢰 가능한 관리 규칙]: 진입 시간프레임 **종가가 VWAP 아래로
  재마감 = 리클레임 실패 → 스톱 도달 전이라도 청산**. 인트라바 터치 아님·종가 기준.
- **승률/RR base rate**: 검증된 리클레임 전용 백테스트 미발견. prior = 승률 0.50~0.60·RR 1:1.5~2.0·
  PF 1.2~1.6 하단, **RVOL≥2 볼륨 확인 없으면 45% 이하 하향**(전 출처 공통 "볼륨 없는 리클레임 대부분 실패").
  Journali 67%/1.8R·TradeAlgo 63% = D(순환인용 의심) — 기각.
- **시간 특성** [A 간접]: KOSPI 인트라데이 모멘텀(MDPI JRFM 2022 — overnight+둘째 30분이 마지막 30분 예측·
  p<0.001)·15:19 하드컷이 마감 모멘텀 꼬리를 자름 → 오후 늦은 진입은 잔여시간 기반 컷오프 필요(미실증 —
  shadow 측정 등재). works/fails N분 정량치 미발견. https://www.mdpi.com/1911-8074/15/11/523

## 2. 내부 사실 (file:line — 조사 원문 요지)

- emit = `vwap.reclaimed` 단일 게이트(`intraday.py:136-140`·진짜 크로싱 정의 `intraday_signals.py:277,290`·
  look-ahead 없음). ORB식 자격 밴드 없음.
- watcher: chase cap **1.5%**(BREAKOUT 3.0% 대비 — "이미 달린 리클레임은 추격 아님" 선언·`watcher.py:56-58`).
- **stop_source="vwap" 사문 상태**: KeyLevels.vwap 필드 실존(`candidate_schema.py:176`)이나 **생산자 0**
  (실데이터 0/52) → 선언만으론 tier-ATR 폴백. 활성화 = `intraday_vote`의 kl stamp 1곳(`intraday.py:118-134`
  인접). 이것이 채워지면 ①구조 스톱 ②structure_lo 동결 → **anticipatory exit(3연속 이탈+rvol≥1.5)가
  "재이탈 확정 청산"의 근사 구현으로 자동 활성**(현재 S02는 structure_lo=None이라 발화 불가).
- thesis 계열 = `oversold_reversion_long`/`oversold_snapback`·target=최근접 저항(`trade_plan.py:118-119`) —
  외부 "지속형 관리" 판정과 겉보기 상충하나, 관리 사다리는 R-기반이라 충돌 없음(시나리오는 표시·측정용).
- 내부 MFE/보유시간 표본 **0**(INTRADAY trade 0건·승격 b0977a8이 마지막 스캔 이후) → 값은 문헌 prior 100%.
- 테스트 핀: `test_s04_manage_override_registered`의 "타 8전략 manage None" assert = S02 override 시 동반
  수정 필수 · R2 동결 리터럴(trigger_chain 불변이면 무충돌) · eod_flatten day-set 핀(S02 true 유지).

## 3. 미검증 잔여 (shadow 확정 — 원칙 G)

① "scale half" 0.5 fraction의 우위 ② VWAP-스톱 버퍼(전략별 1.0×ATR 하한은 현 사이저 파라미터로 미표현 —
글로벌 buffer 0.4/floor 0.3 사용·차이는 측정) ③ 재이탈 청산의 anticipatory 근사(동결 VWAP vs running VWAP
괴리) ④ 오후 진입 컷오프 ⑤ RVOL≥2 자격 게이트(현 emit 무자격 — S02 튜닝 후속).
