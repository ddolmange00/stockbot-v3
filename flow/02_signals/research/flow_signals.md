# 자료조사 — signals/flow_signals (← scanner 루트 8모듈)

> Stage 3. KR 수급·호가 soft 신호 8모듈을 engine/signals/flow_signals로 이동.

## 1. 대상 (8 모듈)

| 모듈 | 줄 | 역할 |
|---|---|---|
| broker_flow | 188 | 거래원(회원사) 외국계 순매수 우위 soft 신호 |
| supply_flow | 153 | 외국인+기관 동반 순매수 streak |
| foreign_member_trend | 145 | 외국계 회원사 순매수 추세 |
| credit_balance | 176 | 신용잔고 급감(forced-deleveraging clearing) |
| short_interest | 161 | 공매도 잔고(급증 리스크/급감 squeeze) |
| execution_strength | 107 | 분봉 매수강도(directional-volume) |
| order_book_imbalance | 138 | 호가 OFI-family microstructure |
| close_strength | 88 | 종가 강도("그날 잘나간 종목") |

## 2. 분석 (relocation·measure-gate 동결)

- 전부 **scanner-side soft 신호**(SpecialistVote 태그, signal_enrichment/{flow,intraday}가 소비). hard 차단 아님.
- streak 길이·z-score·percentile·임계 = **측정-게이트**(원칙 G) → 이동 시 동결. byte-identical.
- ⚠️ lookahead 민감(수급/공매도 데이터는 T+1~T+2 공시 지연 → 시점 정합 필요)·div0(분모·z-score std) → Codex 배치 스캔.

## 3. 이동 충격

- 고유 소비처 ~20: engine/discovery/providers/{kis_broker,kis_credit,kis_frgnmem,kis_order_book,krx_investor_flow,
  krx_short_interest}(이동완료·engine→engine) + scanner/{pipeline/market_context_builder,pipeline/specialist_runner,
  signal_enrichment/flow,signal_enrichment/intraday}(미이동·과도기) + orchestration/scan_orchestrator(이동완료) + 테스트 다수.
- 재배선: `v3_discord.scanner.<8개>` → `engine.signals.flow_signals.<8개>`.
- 과도기: 8 중 하나가 `v3_discord.scanner.intraday_signals`(→02/specialists 미이동) import — 일시 유지.

## 4. 검수
- Codex 적대: 이동 순수성 + **lookahead(수급 공시 지연 시점)/div0(z-score std·분모) 배치 스캔**.
