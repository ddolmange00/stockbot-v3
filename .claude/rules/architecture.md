# V3 아키텍처 원칙 (상세)

> 단일 패키지 `stockbot/` 기준(폴더 순서 = 매매 흐름 순서, 시장별 세부 = `markets/kr`·`markets/us`).

## 프로세스 토폴로지 (D1 — owner 승인 2026-07-11)

| 프로세스 | 진입점 | 역할 | 키 | 가드 |
|---|---|---|---|---|
| **trade 러너** (단일) | `stockbot.app.runner` | 스캔 in-process(_SCAN_SLOTS)+진입·집행·관리·측정·표면 export | KIS 전체(env/trade.env) | TraderEnvGuard + 발주 4중 방어 |
| discord 표면 | `stockbot.surface.discord.main` | 봇 명령·브리핑(표시 전용) | **무키(KIS_* 전부 금지)** | SurfaceEnvGuard |
| dashboard | `stockbot.surface.dashboard.app` | 웹 표시(export 직독) | 무키 | (read-only) |
| EOD 스크립트 | run_daily_digest·run_eod_verdict·run_eod_cohort·run_retention (launchd) | 측정·정리 배치 | 읽기 위주 | 각 스크립트 |

- 구 "스캐너 프로세스에 계좌키 금지" 프로세스-분리 방화벽은 **폐지**(D1). 실거래 안전 = trade 프로세스 안
  4중 방어가 전담: ①발주 게이트(prod ∧ ENABLE_TRADING ∧ CONFIRM_LIVE_TRADING 3중, 기본 잠김) ②kill_switch
  ③risk 단일 초크포인트 ④발주 유일 지점 1곳(stockbot/execution).
- **표면 경계**: 표면→코어 = 요청 마커 파일(`stockbot.surface.surface_requests` — /scan refresh·/watch_add·
  /watch_remove)만. 코어→표면 = export 스냅샷(`stockbot.surface.surface_export` → data/observe)만.
  진입 권위는 시나리오 큐 in-process이며 candidate export는 표시·측정용이다.
- 경계 강제 = `tests/unit/test_process_boundary.py`: 코어 ↛ stockbot.surface.discord ·
  surface ↛ order-path(execution·risk·app.runtime·app.runner·app.scan.scan_runner).
- `stockbot.surface.telegram`은 별도 프로세스가 아니라 코어가 주입받는 in-process 알림 sink(전송 구현체)다 —
  채널중립 코어는 `stockbot/surface/notify.py`(durable-before-notify).

## 스캐너 Funnel 구조 (stockbot/app/scan · market_data · markets/kr)

Universe → DataQualityGate → LiquidityFilter → CheapScoutEngines
→ CandidateTypeClassifier → EngineRouter → SpecialistEngines
→ FamilyScoreAggregator → CandidateRanker → CandidateWriter

엔진 분류:
- FILTER: 데이터 품질, 유동성, 스프레드
- SCOUT: RVOL, ATR, 레벨 근접, 뉴스 존재 (경량)
- SPECIALIST: ORB, VWAP reclaim, swing breakout (상위 후보만)
- REALTIME_ENTRY: stockbot/entry 활성화 층에서만 실행

점수 통합: 전체 평균 금지 → Family별 대표 점수 (liquidity/volume/trend/level/event/regime/risk/playbook)
후보 표시 = **2단 라벨**(①스캔 전략 ②유력 진입 전략 — 스캔→진입 정합 매트릭스 `stockbot/strategies/matrix.py` 단일 SSOT, D3).
LLM 엔진: scout_score 충분한 상위 후보에만 적용 (전체 종목 금지)

## 진입 상태 흐름 (stockbot/entry — 권위 원장 = 시나리오 큐 stockbot/scenario, S4/S5)

```
CONTEXT_ONLY → ACTIVATION_PENDING → ACTIVATED → ARMED
→ WATCH_TRIGGER / QUEUE_PULLBACK → TRIGGERED
→ RISK_CHECK → ENTER_SMALL / ENTER_NOW / ENTER_LIMIT
→ ORDER
```

EntryDecision action: ENTER_NOW / ENTER_SMALL / ENTER_LIMIT_PULLBACK / WATCH_TRIGGER / QUEUE_PULLBACK / REJECT / BLOCK

Hard block (최소화): kill_switch / data_stale_corrupt / liquidity_too_low / spread_too_wide / missing_stop_loss / daily_loss_limit / duplicate_position
Soft penalty (차단 아님): RSI 과열 / MTF 부족 / volume 미달 / sector 약함 등

## LLM/Ollama 역할

Ollama = Advisor. 최종 주문권자 아님.

허용: 뉴스/이벤트 해석 / ADD_PARTIAL veto / EXTEND/PROMOTE_TO_SWING 검토 / 설명문 생성
금지: 최종 BUY/SELL / hard SL 무시 / RiskEngine override / 충동적(무계획) 물타기 승인 / 데이터 stale 상태 주문 승인

실행 흐름:
PositionManager proposed_action → RiskEngine hard check → OllamaAdvisor review → PolicyArbiter final_action → Executor

LLM 출력: 반드시 JSON schema 검증. illegal action → 무시 + 로그만.

## 포지션 관리 원칙 (owner 2026-07-07 정정 반영 — [[feedback-pro-trader-dynamic-20260707]])

1. 진입 후 손실 회피 목적 SL 확대 절대 금지 (불변식)
2. 롱 기준 SL은 올릴 수만 있음 (불변식)
3. SL 폭이 넓어지면 수량 줄임 (1R 리스크 예산 고정)
4. 물타기 = **계획된 사다리(사전 계획 2차 진입)만 허용** — 충동적(무계획) 물타기 금지. anti-martingale 불변
5. 불타기(수익 중 증량) 허용 — 계획·리스크 예산 내에서
6. 손절 기준 = 차트 구조(멀티TF S/R·패턴·이평) 기반 사전 계획 + 보유 중 동적 수정(선제 손절·2차 앞당김 가능, SL 내리기는 불가)
7. 손실 단타 → 스윙 전환 금지 · 수익 단타 잔량만 EXTEND/PROMOTE_TO_SWING 가능

## 의존성 방향 (단방향)

```
stockbot/shared/  (기저 — 프로젝트-내 상위 레이어 의존 0 · third-party[httpx 등] 허용)
    ↑
stockbot/{market_data,structure,markets/kr,markets/us}  → strategies → scenario·entry·position·risk
    → execution·portfolio → learning·analysis → app  (코어, 폴더 순서 = 매매 흐름 순서)
    ↑                                      ↑
stockbot/surface/{dashboard,discord,telegram}   data/ 4계층 (state·ledger·learning·observe —
  (표면: stockbot.shared 유틸·contracts·     경로 SSOT = stockbot/shared/paths.py, crash-only)
   learning 판독층만 소비, 실행 로직 금지)
```

- `data/inbox/`(2026-08-05 신설)는 위 4계층과 **성격이 다른 입력 자리**다: 4계층은 전부 봇 산출물이고
  인박스는 **owner 가 넣은 원본 자산**(증권사 리포트 PDF)이라 봇이 지우지 않는다(처리 후
  `processed/` 이동만). 파생 산출물은 계속 4계층(`data/observe/broker_reports/`)에 쓴다 —
  경로 SSOT 는 동일하게 `stockbot/shared/paths.py`.
- 코어 ↛ stockbot.surface.discord (러너는 headless 가동 가능해야 함).
- surface ↛ stockbot.{execution,risk,app.runtime,app.runner,app.scan.scan_runner} (무주문능력 floor).
- US 코드(`stockbot/markets/us`, `us_*` 모듈) ↛ `stockbot.markets.kr.kr_tick`·`cost_model`·`stockbot.surface`
  (`tests/unit/test_us_layer_boundary.py`).
- "기저 의존 0"의 정확한 의미 = **프로젝트-내 상위 레이어 비의존**(stockbot/shared는 코어·표면을 절대
  import하지 않음). third-party 라이브러리는 허용 — read-only KIS 스택(`stockbot/shared/kis/`)이 httpx에
  의존해도 규칙 위반이 아니다.
