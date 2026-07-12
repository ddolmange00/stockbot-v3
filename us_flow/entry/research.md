# us_flow/entry — U4 자료조사 (미장 shadow 매매)

> 2026-07-12. 전역 `us_flow/research.md` 상속(§1 철학·§4 팩터 prior·§7 API 사실). 여기는 U4 특화
> 확정 사실만 — 내부 = researcher 실사(file:line·lead 재대조), 외부 신규 조사 없음(전략 prior 는
> 전역 §3~§4 기수립·요율은 U1 UsCostModel 1차출처 완료).

## §1. 핵심 실사 — 킥오프 판정 반증 (원칙 A: 코드가 정본)

| 킥오프 주장(구 plan §1) | 실측 | 판정 |
|---|---|---|
| "ShadowBook 재사용(tick_fn·UsCostModel·market 주입)" | `trade/infra/runtime/shadow_lifecycle.py` 3263줄 — `tick_fn` **0건**(grep 전수)·`market` param 부재·`__init__` cost_model 타입 = `KrCostModel`·모듈 레벨 `round_to_kr_tick`(:109)+`KrCostModel`(:102) = **경계 금지 2종 직결**·코어 8계층(entry/execute/learn/levels/manage/risk/strategy) import | **기각 — US shadow 미러 신설**(shared 승격은 엔진 통째 = 불가) |
| "tranche_plan·risk_sizer 순수 수학 재사용" | risk_sizer = logging만 import·tranche_plan = limit_reaper만·limit_reaper = stdlib만 — **순수 실증** · 단 소속이 trade.risk/trade.entry(FORBIDDEN) | **shared 승격**(✅ 2026-07-12 `trade/shared/quant/{risk_sizer,tranche_plan,limit_reaper}.py` — 43참조 일괄·전체 pytest 10247 pin) — KR/US 불변식(anti-martingale·1R) 단일 SSOT |
| "entry_decider 순수 수학" | trade.entry.{activation,conviction}+trade.risk.models 결합 | FALSE — US 는 축소 미러(v1 은 시나리오 빌더가 흡수) |
| "risk_sizer FX 참조율 = US 재사용" | `classify_market_cap_tier` 의 1400 = **KR tier-floor 환산 상수**(US FX 피드 아님) | 오해 정정 — US 는 USD tier 경계를 param 주입(`TierBoundaries`) |

## §2. 재사용 확정 (shared·경계 통과 — lead 대조 완료)

- **승격 3종**: `trade/shared/quant/risk_sizer.py`(1R 예산 고정·stop 기하 불변)·`tranche_plan.py`
  (1~3차 사다리·가격 DESCEND·수량 NON-INCREASING·plan-stop 단일 공유)·`limit_reaper.py`(STALE_TIMEOUT·
  PLAN_INVALIDATED). US 가격은 소비측에서 `us_tick` 정렬(KR 은 trade_plan 이 kr_tick — 각자 소관).
- **측정 계약**: `trade/shared/contracts/trade_journal.py` — `Market` enum 에 NASDAQ/NYSE/AMEX 기추가·
  `TradeEvent`/`EntrySnapshot`/`ClosedTrade` 전부 shared. **US 가 `data/us/ledger/counterfactual/` 에
  동일 스키마로 쓰면 KR-side 리더(shadow_trade_summary — 경로 주입식)·대시보드가 그대로 소비 가능**
  (리더는 us_trade 프로세스가 아니라 경계 무관). 라이터(TradeJournalWriter)는 trade.learn 소속 →
  US 측은 얇은 미러(append-jsonl).
- **전략 어휘**: `strategy_catalog`/`PLAYBOOKS` = shared. **PLAYBOOK_ORDER 실측 11종이 US 시드를 전부
  커버**(EVENT_CONTINUATION·SWING_PULLBACK_BUY·INTRADAY_MOMENTUM_CHASE·SWING_BREAKOUT…) → **새 어휘 0·
  KR 카탈로그/pin 무접촉**. US 시드 레지스트리는 독립(`us_trade/strategy` — U3 엔진 레지스트리 판정과 동형).
- **U1~U3 자산**: UsCostModel(왕복비용)·us_tick(호가 정렬)·kis_us_quote_feed(현재가/일봉)·
  UsTradingCalendar/us_market_clock(세션·완료일)·U3 후보 파일(candidate.v1·key_levels·types).

## §3. U4 신설 판정 (미러 최소 골격)

- **시나리오 빌더**(us_trade/entry): 후보 → 진입 계획. 철학 직결 — **널널한 1차**(구조 근처 limit·
  완벽점 대기 X) + **계획된 2차 사다리**(shared build_tranche_plan) + 구조 손절(prior_low/support −
  버퍼) + 1R 사이징(shared size_long).
- **shadow book**(us_trade/manage): pending limit fill 모델(폴링 tick 에서 last ≤ limit = touch fill —
  낙관 편향 주의: limit-only 라 체결가 = limit 가격 그대로·수수료/슬리피지는 UsCostModel)·stop/target/
  time-stop·SL 올리기만·crash-only 영속(data/us/state).
- **러너**(us_trade/infra): us_scan_runner 동형 CLI — tick 1회/루프 폴링(정규장 게이트)·후보 로드·
  시나리오 활성화·fill/manage 평가·TradeEvent emit.

## §4. 시드 범위 판정 (데이터 가용 기준 — honest gate)

| 시드(전역 §4) | v1 포함 | 근거 |
|---|---|---|
| US-S01 gap-up continuation | ✅ | 후보 GAP_FOLLOW 타입 + 일봉/현재가로 충분 |
| US-S02 52w-high pullback | ✅ | SWING_BREAKOUT/SWING_TREND 타입 + key_levels(resistance=52w·prior_high/low) |
| US-S04 volume surge | ✅ | INTRADAY_MOMENTUM 타입 + RVOL vote |
| US-S03 ORB | ⏸ 제외 | 장중 분봉 실시간 필요 — P-U3-4(분봉 pagination)+장중 폴링 슬라이스 후 |
| US-S05 PEAD | ⏸ 제외 | Finnhub SUE 미발급(전역 §9) — 데이터 없이 시드 금지 |

## §5. 열린 항목 (검수 2렌즈 반영 — quant FIX-FIRST S2·strategy F1~F6 은 즉시 수정/등재 완료)

**즉시 수정됨(2026-07-12)**: quant S2(시간외 leg 체결 → `fills_enabled` 세션 플래그)·strategy F1
(포트폴리오 gross/at-risk 거버너 — `register_scenarios` cap + env)·F4(stale 포지션 강제청산 —
`force_close_stale`·DATA_STALE 태깅)·F5(gap 시드 stop anchor = prior_high — 얕은 갭 = 시나리오
미성립)·quant L3(러너 헬퍼 공개화). 각 pin 테스트 동반(TestReviewFixes).

| # | 항목 | 닫힘 |
|---|---|---|
| P-U4-1 | touch-fill 모델의 낙관 편향(폴링 갭·부분체결 무시) + **폴링갭 반전 낙관**(한 폴 간격에 stop 관통 후 회복 시 TP 로 오기록 — quant L2·방향 = 낙관) | 분봉 병합기(P-U3-4) 이후 봉-저가 기반 fill 로 상향 + shadow-live 파리티 게이트(U6) |
| P-U4-2 | US kill/무인 방어 | shadow 는 주문 0 이라 비차단 — U5 주문경로 선결 요건(전역 plan §6-5)으로 이월 |
| P-U4-3 | BrokerOrderClient Protocol 소속(trade.execute) — us_trade import 불가 | U5 착수 시 shared 승격 판정 |
| P-U4-4 | **현금/BP 원장 부재**(F1 잔여 절반): 거버너 cap 은 들어갔으나 체결이 equity 를 차감하지 않음 — 현금 브로커에서 거부될 주문이 shadow 에선 전부 체결 기록 가능 | **U5 라이브 hard gate**(전역 plan §6-6 등재) — 사이징 모듈에 현금 원장 없이 실자본 배선 금지 |
| P-U4-5 | **레짐 게이트 부재 + 시드 전부 롱-모멘텀**(F3): 약세 레짐 crowding·shadow net-R 은 레짐-조건부 | 레짐 소스 확정(전역 §12-A) 후 레짐-코호트 태깅 + 사이징 오버레이(§15-2). **단일 레짐 표본으로 라이브 사이징 금지**(U6 체크리스트) |
| P-U4-6 | **1R = plan-time**(F2 정직화): stop 청산은 관측 last 라 갭관통 실현손실 ≥ 1R(정직 모델) — 집계 좌측꼬리는 P-U4-4 와 함께 U5 게이트가 캡 | plan.md 불변식 문구 정직화 완료 + U5 게이트 |
| P-U4-7 | **고정 equity 사이징 = drawdown-blind**(F6) + 유니버스 turnover-top attention 편향(F4 해석 주의) | shadow 해석 시 equity-curve 복리 오프라인 적용·측정 문서 caveat. U5 전 사이징에 장부 equity 피드백 검토 |
| P-U4-8 | **저널 phantom entry**(quant L1): emit 후 persist 전 크래시 → 재기동 시 새 trade_id 재체결(총액 무손상·phantom OPEN 행 잔존) | deterministic trade_id(plan_id 파생) 또는 per-mutation persist — U5 원장 하드닝에 귀속 |
