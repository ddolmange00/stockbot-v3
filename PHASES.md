# STOCKBOT V3 — Phase 할일 & 고려사항

> 이 파일은 살아있는 문서다.
> 대화 중 "Phase N에서 고려" 발언이 나오면 즉시 해당 Phase에 추가한다.
> 완료된 항목은 ✅, 진행 중은 🔄, 보류/결정 필요는 ⚠️ 로 표시.
>
> 마지막 업데이트: 2026-05-29

---

## Phase 0 — 공통 계약·유틸·환경 ✅ 완료

**완료 기준:** 85 tests pass, ruff clean, Python 3.11 venv 구성

### 완료된 작업
- ✅ common/contracts/candidate_schema.py (candidate.v1, 금지 필드 차단)
- ✅ common/utils/atomic_json.py
- ✅ common/utils/env_loader.py (DiscordEnvGuard, TraderEnvGuard)
- ✅ common/utils/logging.py
- ✅ common/utils/time_utils.py
- ✅ env/*.example 4종
- ✅ tests/conftest.py (tmp_path 격리 fixture)
- ✅ pyproject.toml (ruff + mypy + pytest-cov + pytest-asyncio)
- ✅ Makefile (make test / lint / fmt / check)
- ✅ .venv Python 3.11.15
- ✅ CLAUDE.md 포인터 파일화 (86줄)
- ✅ .claude/rules/ 4개 분리

### 미결 / 다음 Phase 이관
- ⚠️ common/contracts/engine_result_schema.py — Phase 1 스캐너 엔진 결과 계약 필요 시 추가
- ⚠️ common/contracts/entry_decision_schema.py — Phase 3 EntryDecider 설계 시 추가

---

## Phase 1 — v3_discord 스캐너 MVP ✅ 완료

**목표:** candidate.v1 JSON을 shared/candidates/ 에 atomic write하는 end-to-end 파이프라인

**완료 기준:**
- v3_discord가 부팅되면 boot guard 통과
- 스캐너가 mock universe로 candidate JSON을 생성
- shared/candidates/에 파일이 정상 저장됨
- Discord에 top 후보 embed 출력

### 할일

#### 부팅·진입점
- [x] `v3_discord/main.py` — --env-file 인수 파싱, DiscordEnvGuard.check(), Discord bot 시작
- [x] boot guard: KIS 키 감지 → sys.exit(1), 에러 메시지 명시
- [x] v3_trader 모듈 import 차단 검증 (import guard)

#### 스캐너 Funnel
- [x] `v3_discord/scanner/universe_filter.py` — 시가총액·거래량 기준 universe 필터
- [x] `v3_discord/scanner/data_quality_gate.py` — STALE/CORRUPT 감지, DataQuality 객체 반환
- [x] `v3_discord/scanner/cheap_scout_runner.py` — ATR·RVOL·레벨 근접 경량 스캔
- [x] `v3_discord/scanner/candidate_type_classifier.py` — INTRADAY_MOMENTUM / SWING_BREAKOUT 등 분류
- [x] `v3_discord/scanner/engine_router.py` — candidate_type → specialist 엔진 라우팅
- [x] `v3_discord/scanner/specialist_runner.py` — ORB·VWAP·breakout 전문 엔진 (stub 허용)
- [x] `v3_discord/scanner/family_score_aggregator.py` — family별 대표 점수 통합 (전체 평균 금지)
- [x] `v3_discord/scanner/candidate_ranker.py` — context_score 기준 정렬
- [x] `v3_discord/scanner/candidate_writer.py` — atomic write to shared/candidates/

#### Discord 출력
- [x] `v3_discord/formatters/discord_scan_formatter.py` — top N 후보 embed
- [x] `v3_discord/bot/commands/scan.py` — /scan 커맨드

#### 테스트
- [x] tests/unit/test_data_quality_gate.py
- [x] tests/unit/test_candidate_writer.py (atomic write, schema 검증 통과)
- [x] tests/unit/test_candidate_type_classifier.py
- [x] tests/unit/test_family_score_aggregator.py (전체 평균 금지 검증)

### 서브 에이전트
- **Quant Researcher** — scout 엔진 알고리즘 설계 전 spawn (RVOL threshold, ATR 기준, family score 가중치)
- **Code Mapper** — V2 scanner 참조 시 (engine/kr_universe_daily.py 등)

### 고려사항·주의
- ⚠️ LLM/뉴스 엔진은 scout_score 충분한 상위 후보에만 적용 (전체 종목 금지)
- ⚠️ specialist 엔진은 Phase 1에서 stub 허용, Phase 2~3에서 실구현
- ⚠️ Discord embed는 모바일 잘림 확인 필요 (field 1024자 제한)
- ⚠️ pykrx KR universe 조회는 KST 08:50 이후에만 정상 동작

---

## Phase 2 — v3_trader Candidate Loader ⏳

**목표:** shared/candidates/ 파일을 읽고 schema 검증 후 watchlist 구성. 실주문 없음.

**완료 기준:**
- v3_trader가 부팅되면 TraderEnvGuard 통과
- candidate 파일 로드 → schema 검증 → invalid 제외
- 유효 후보 Telegram 알림
- 주문 코드 없음

### 할일

#### 부팅·진입점
- [ ] `v3_trader/main.py` — --env-file 인수, TraderEnvGuard.check(), Telegram 연결
- [ ] `v3_trader/candidate_loader/loader.py` — shared/candidates/ polling, 파일 변경 감지
- [ ] `v3_trader/candidate_loader/validator.py` — schema_version, trading_date, expires_at, data_quality.status 검증
- [ ] invalid candidate 제외 로직 (STALE/CORRUPT → 전량 skip, 로그)

#### Telegram
- [ ] `v3_trader/telegram/alerts.py` — 로드 결과 알림 (유효 후보 N개, 제외 이유)

#### 로그
- [ ] shared/logs/candidate_import_log.jsonl (append_jsonl)

#### 테스트
- [ ] tests/unit/test_candidate_loader.py
  - valid file → 정상 로드
  - expired file → 제외
  - STALE/CORRUPT → 제외
  - schema_version 불일치 → 제외
  - missing file → 빈 watchlist

### 서브 에이전트
- **Code Mapper** — V2_1 app/candidates/importer.py 참조 필요 시

### 고려사항·주의
- ⚠️ CANDIDATE_MAX_AGE_SEC 초과 파일은 로드 시 경고만, 실주문은 Phase 3부터라 큰 위험 없음
- ⚠️ 파일 polling 주기: 30초 권장 (너무 짧으면 디스크 I/O 낭비)
- ⚠️ v3_discord와 v3_trader가 동시에 파일을 읽는 경우 — atomic write이므로 partial read 없음

---

## Phase 3 — Paper Loop ⏳

**목표:** CandidateLoader → ActivationEngine → EntryDecider → RiskEngine → PaperBroker → PositionManager 전체 파이프라인. 실주문 없음.

**완료 기준:**
- paper 환경에서 full loop 돌아감
- entry_decision_log.jsonl, position_action_log.jsonl, paper_order_log.jsonl 기록
- missed_winner_log.jsonl 기록
- ENABLE_TRADING=false 강제

### 할일

#### ActivationEngine
- [ ] `v3_trader/activation/activation_engine.py`
  - spread_ok / rvol_confirm / vwap_control / sector_alignment 등 조건 체크
  - CONTEXT_ONLY → ACTIVATION_PENDING → ACTIVATED 전환
  - activation_required 조건 미충족 시 ACTIVATION_PENDING 유지

#### EntryDecider
- [ ] `v3_trader/entry/entry_decider.py`
  - ARMED → WATCH_TRIGGER / QUEUE_PULLBACK 분기
  - EntryDecision: ENTER_NOW / ENTER_SMALL / ENTER_LIMIT_PULLBACK / WATCH_TRIGGER / QUEUE_PULLBACK / REJECT / BLOCK
- [ ] `v3_trader/entry/intraday_watcher.py`
- [ ] `v3_trader/entry/swing_watcher.py`
- [ ] `v3_trader/entry/watch_queue.py` — QUEUE_PULLBACK은 차단 아님, 살아있는 큐

#### RiskEngine
- [ ] `v3_trader/risk/risk_engine.py`
  - hard block 목록: kill_switch / data_stale_corrupt / liquidity_too_low / spread_too_wide / missing_stop_loss / daily_loss_limit / duplicate_position / liquidation_buffer_bad / rr_below_absolute_min
  - soft penalty 목록: RSI 과열 / MTF 부족 / volume 미달 / sector 약함 등
  - **hard block은 최소화. 과도한 block은 alpha 차단**
- [ ] `v3_trader/risk/kill_switch.py` — 일손실 한도 감지 → 전체 차단

#### PaperBroker
- [ ] `v3_trader/execution/paper_broker.py`
  - slippage 시뮬레이션 (PAPER_SLIPPAGE_BPS)
  - commission 시뮬레이션
  - 체결 즉시 PositionManager에 통보

#### PositionManager
- [ ] `v3_trader/position/position_manager.py`
  - 상태: ENTERED → INITIAL_RISK → TP1_LOCKED → RUNNER → EXITED / DANGER
  - PositionAction: HOLD / PARTIAL_EXIT / FULL_EXIT / TIGHTEN_SL / TRAIL / ADD_PARTIAL / EXTEND / DOWNGRADE
- [ ] `v3_trader/position/stop_manager.py` — SL 올리기만 가능 (낮추기 절대 금지)
- [ ] `v3_trader/position/take_profit_manager.py` — TP1(+1R, 30~50%) / TP2(+2R) / Runner
- [ ] `v3_trader/position/scale_manager.py` — 불타기 조건 엄격 체크

#### 로그
- [ ] shared/logs/entry_decision_log.jsonl
- [ ] shared/logs/position_action_log.jsonl
- [ ] shared/logs/paper_order_log.jsonl
- [ ] shared/logs/missed_winner_log.jsonl

#### 테스트
- [ ] tests/unit/test_risk_engine.py (hard block / soft penalty 분리 검증)
- [ ] tests/unit/test_entry_decider.py (전체 EntryDecision 케이스)
- [ ] tests/unit/test_position_manager.py (TP/SL/불타기/손실단타→스윙전환차단)
- [ ] tests/unit/test_paper_broker.py

### 서브 에이전트
- **Risk/Safety Reviewer** — risk_engine.py + kill_switch.py 완성 후 필수 spawn
- **Risk/Safety Reviewer** — PositionManager SL/TP 로직 완성 후 필수 spawn
- **QA Tester** — EntryDecider + PositionManager 전체 상태 전환 독립 테스트

### 고려사항·주의
- ⚠️ QUEUE_PULLBACK은 차단이 아님 — 살아있는 watch queue로 구현
- ⚠️ 손실 단타 → 스윙 전환 차단: style==INTRADAY + not tp1_done이면 EXTEND 불가
- ⚠️ 불타기 조건: r_now >= 1.0 AND tp1_done == True AND add_count < max_add_count
- ⚠️ SL은 롱 기준 올리기만 가능 — stop_manager에서 단방향 강제
- ⚠️ 일손실 한도 근접 알림 → Telegram critical alert

---

## Phase 4 — Read-only Dashboard ⏳

**목표:** 시스템 상태·watchlist·포지션·주문·리스크 알림을 보여주는 FastAPI 대시보드. 매수/매도 버튼 없음.

**완료 기준:**
- `python -m dashboard.app` 으로 실행
- 7개 섹션 정상 표시
- 매수/매도 버튼 없음 (read-only 강제)
- shared/state/ JSON에서 데이터 읽음

### 할일

#### API
- [ ] `dashboard/app.py` — FastAPI app, uvicorn 실행
- [ ] `dashboard/routes/status.py` — GET /api/status (System Status Bar)
- [ ] `dashboard/routes/watchlist.py` — GET /api/watchlist
- [ ] `dashboard/routes/positions.py` — GET /api/positions
- [ ] `dashboard/routes/orders.py` — GET /api/orders
- [ ] `dashboard/routes/alerts.py` — GET /api/alerts
- [ ] `dashboard/routes/events.py` — GET /api/events (최근 로그)

#### 7개 섹션 필드 (Bootstrap 명세)
- System Status Bar: kill_switch / data_quality / broker_connection / daily_pnl
- Watchlist Table: symbol / state / score / decision / missing_confirmations / hard_blocks / sl / tp1 / rr / spread_pct / data_age_sec
- Active Positions: trade_id / symbol / entry_price / current_price / r_now / mfe_r / mae_r / active_sl / tp1_done / position_state / next_action
- Orders: order_id / symbol / status / side / qty / filled_qty
- Risk Alerts: KILL_SWITCH_ON / DATA_STALE / BROKER_DISCONNECTED / DAILY_LOSS_LIMIT_NEAR 등
- Recent Event Log: 최근 50건 jsonl

#### 프론트엔드
- [ ] `dashboard/templates/index.html` — 자동 새로고침 (30초), 매수/매도 버튼 없음
- [ ] `dashboard/static/` — 최소 CSS (외부 CDN 사용 가능)

#### 테스트
- [ ] tests/unit/test_dashboard_routes.py (mock state JSON으로 각 endpoint 검증)

### 서브 에이전트
- **UI/Browser Reviewer** — 브라우저에서 실제 렌더링 확인 (이 Phase부터 필요)

### 고려사항·주의
- ⚠️ 매수/매도 버튼 절대 금지 — 코드 리뷰에서 form submit / fetch POST 차단
- ⚠️ shared/state/ 파일 직접 읽기 (DB 불필요)
- ⚠️ CORS 설정 — localhost만 허용
- ⚠️ 대표님 결정 필요: 대시보드 포트 기본값 (9101 권장)

---

## Phase 5 — OrderStateMachine + KIS Paper Broker ⏳

**목표:** 실 주문 흐름을 시뮬레이션. KIS 모의투자 연결. 실전 주문 없음.

**완료 기준:**
- OrderStateMachine 전체 상태 전환 동작
- PROTECTIVE_ORDER_MISSING 감지 → 신규 주문 차단
- broker/local mismatch → UNKNOWN 전환
- KIS paper broker 연결 (모의투자)

### 할일

#### OrderStateMachine
- [ ] `v3_trader/execution/order_state_machine.py`
  - 상태: CREATED / PENDING_SUBMIT / ACKNOWLEDGED / PARTIALLY_FILLED / FILLED / PENDING_CANCEL / CANCELLED / PENDING_REPLACE / REPLACED / REJECTED / EXPIRED / UNKNOWN / FAILED_SAFE_MODE
  - symbol-level lock, order-id lock, position-id lock, portfolio risk lock
  - 같은 symbol에 동시 order transition 2개 금지

#### ProtectiveOrderManager
- [ ] `v3_trader/execution/protective_order_manager.py`
  - 진입 체결 후 보호주문 없으면 → PROTECTIVE_ORDER_MISSING
  - 신규 주문 차단 + Telegram critical alert
  - 필요 시 emergency reduce/exit

#### Reconciler
- [ ] `v3_trader/execution/order_reconciler.py`
  - broker state = 최종 근거
  - local state = 운영 캐시
  - mismatch → UNKNOWN 전환 → 신규 주문 중지 → Telegram 경고

#### KIS Broker (Paper)
- [ ] `v3_trader/execution/kis_broker.py` (paper mode)
- [ ] KIS 관련 공통 모듈:
  - `v3_trader/execution/kis_config.py`
  - `v3_trader/execution/tr_id_map.py`
  - `v3_trader/execution/capability_matrix.py`
  - `v3_trader/execution/rate_limiter.py`
  - `v3_trader/execution/auth.py`

#### 로그
- [ ] shared/logs/order_state_log.jsonl
- [ ] shared/logs/reconciliation_log.jsonl

#### 테스트
- [ ] tests/unit/test_order_state_machine.py — 전체 전환 케이스
- [ ] tests/unit/test_protective_order_missing.py
- [ ] tests/unit/test_reconciler.py — broker/local mismatch 케이스

### 서브 에이전트
- **Risk/Safety Reviewer** — OrderStateMachine 완성 후 필수 spawn
- **Risk/Safety Reviewer** — ProtectiveOrderManager 완성 후 필수 spawn
- **QA Tester** — 전체 주문 상태 전환 독립 테스트
- **Code Mapper** — V2 KIS API 구현 참조 시 (adapters/kis_orders/)

### 고려사항·주의
- ⚠️ KIS 모의투자는 주문 상태머신 테스트용 — 실전 주문 검증용 아님
- ⚠️ capability_matrix.py: paper/prod 별로 허용 TR_ID 명시적 분리
- ⚠️ rate_limiter: KIS API 초당 20건 제한 엄수
- ⚠️ UNKNOWN 상태에서 절대 신규 주문 허용 금지

---

## Phase 6 — 실계좌 연결 (조회 only) ⏳

**목표:** 실계좌 잔고·포지션 조회. ENABLE_TRADING=false 유지. 소액 실거래는 이 Phase 완전 검증 후에만 검토.

**완료 기준:**
- prod env boot guard 검증 통과
- 실계좌 잔고·보유 포지션 조회 정상
- ENABLE_TRADING=false → 주문 코드 진입 불가 확인
- 대표님 결정 전까지 실주문 코드 실행 없음

### 할일

#### Prod Boot Guard 강화
- [ ] KIS_ENV=prod + ENABLE_TRADING=false → 조회만 허용 확인
- [ ] KIS_ENV=prod + ENABLE_TRADING=true + CONFIRM 없음 → 부팅 실패 확인
- [ ] prod env에서 v3_discord import 시도 → 차단 확인

#### 실계좌 조회
- [ ] `v3_trader/execution/quotation_client.py` — 잔고·포지션·주문 조회 (read-only)
- [ ] Dashboard에 실계좌 데이터 연동
- [ ] Telegram에 계좌 요약 알림

#### 테스트
- [ ] tests/unit/test_prod_boot_guard.py
- [ ] tests/integration/ — KIS 실계좌 조회 smoke test (CI 제외)

### 서브 에이전트
- **Security Threat Model** — 실계좌 연결 전 threat model 필수
- **Risk/Safety Reviewer** — prod boot guard 우회 경로 검토

### 고려사항·주의
- ⚠️ 소액 실거래 검토는 이 Phase 2주 이상 안정 운영 후에만
- ⚠️ prod env 파일은 절대 git commit 금지
- ⚠️ 대표님 결정 필요: 실거래 전환 시점 및 초기 포지션 크기 한도

---

## 아이디어 큐 (미확정 — Phase 미정)

> 구현 확정 전 대기 목록. 대표님과 논의 후 해당 Phase로 이동.

| 아이디어 | 근거 | 후보 Phase |
|---|---|---|
| missed_winner 피드백 루프 — activation_rate 자동 조정 | 지나친 hard block이 alpha를 차단할 가능성 | Phase 4+ |
| 옵션 플로우 데이터 소스 추가 | 대형주 방향성 선행 신호 | Phase 3+ |
| 외인·기관 쌍끌이 필터 (V2 kr_institutional_flow 참조) | V2에서 win rate 75% 확인된 신호 | Phase 1 specialist |
| Kelly 동적 fraction (V2 kelly_dynamic 참조) | 연속 손실 시 포지션 축소 자동화 | Phase 3 |
| 섹터 로테이션 필터 (V2 kr_sector_rotation 참조) | 약세 섹터 종목 score 페널티 | Phase 1 family_score |
| OllamaAdvisor 뉴스 해석 — scout 상위 후보만 | Phase 1에서 전체 종목 LLM 금지 확정 | Phase 2~3 |

---

## 결정 대기 (D-항목)

> 대표님 결정이 필요한 항목. 결정되면 해당 Phase 할일로 이동.

| # | 내용 | 관련 Phase |
|---|---|---|
| D-1 | 대시보드 기본 포트 (9101 권장) | Phase 4 |
| D-2 | 실거래 전환 시점 및 초기 포지션 크기 한도 | Phase 6 |
| D-3 | US 시장 추가 여부 (현재 KR 우선) | Phase 1 |
| D-4 | Ollama 모델 확정 (llama3 기본값) | Phase 2~3 |
