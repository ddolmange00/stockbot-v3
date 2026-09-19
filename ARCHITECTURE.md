# ARCHITECTURE — 한 페이지

> 코드가 1차 진실이다. 이 문서는 코드 대조 미러이며, 구조가 바뀌면 같은 커밋에서 갱신한다. 기준일 2026-09-19.
> 표기: `[코드]` = 현재 구현 · `[목표]` = Stock Market Brain 골격(대표님 설계, 작업장 `research/lab/GPT_FEEDBACK/GPT_GOAL/`, 미구현). 태그 없는 문장은 코드 사실이다.

## 1. 파이프라인

### 1-1. 목표 골격 — 4 동시 루프 + 거래 최단 경로 [목표]

Brain Core 하나(KR/US 를 관찰·연결·기억·가설·검증·행동)를 두고 자동매매·대시보드·지식그래프·리서치는 그 소비자다. 현행 11단은 아래 루프 안의 단계로 귀속되며 규칙·수치는 `STRATEGY.md` 그대로다.

```
DATA LOOP      Provider → Orchestrator → State(온도 COLD/WARM/HOT/ON-DEMAND · 역할 6종 · PIT 4시각)          ← 현행 데이터 수집
SCANNER LOOP   F0 자격 → F1 유동성 마스크 → 공유 피처 → F2 전략 마스크 → Candidate Registry → F3 고비용 보강 → Scenario   ← 현행 스캔·후보·시나리오
POSITION LOOP  HOT 관찰 · Event Sentinel · Thesis Impact → HOLD/ADD/REDUCE/EXIT intent → Capital lifecycle → Safety → Execution   ← 현행 진입·사이징·관리·리스크·집행
HUMAN LOOP     decision-first 화면 · Human Decision Ledger · ON-DEMAND HOT 검색 · 토스 수동 집행               ← 현행 대시보드·회고·일과
거래 최단 경로  Candidate → Scenario → Entry Condition → Capital/Loss-at-Invalidation → Safety(HARD 6종) → Execution
상시 하부      VALIDATION(L1 Micro · L2 Weapon · L3 Portfolio 공유자본) · OBSERVABILITY(§8) · MEMORY(§6)
```

- Candidate = `symbol + candidate_id + thesis`. 수명 = WATCHLIST ⇄ CANDIDATE → POSITION(종료 후 WATCHLIST 복귀 가능). 미체결 Scenario TTL(5거래일)과 보유 상한(60거래일)은 서로 다른 수명이다.
- 새 데이터·피처가 늘어도 HARD_GATE 는 늘지 않는다. 정보 역할 = HARD_GATE / SOFT_EVIDENCE / CONTEXT / OBSERVATION.
- 전략 = 시장 문법(구조·관계·전이·맥락·근거) 위의 플러그인 데이터(`STRATEGY.md` §3-5). Scanner Core 는 전략 의미론을 하드코딩하지 않는다.
- 권한 분리: Graph·LLM·Scanner = 주문권 0 · Scenario/Entry/PM = intent 만 · Capital = 배치 · Execution = 브로커 유일 · Human = override + 원장 · 확률 모델 = authority 0 에서 승격(`STRATEGY.md` §11).

### 1-2. 현행 [코드]

```
Universe ─ 데이터 품질 ─ 유동성 하한 ─▶ Scan(검색식·스카우트·스페셜리스트) ─▶ Candidate(등급 A/B/C · 2단 라벨)
   ─▶ Scenario(진입·손절·목표·무효화 좌표, 큐 적재) ─▶ Entry(활성화 → 감시 → 확인 → 등급 → 사이징 → 리스크 → 결정)
   ─▶ Execution(shadow 반사실 체결 · live 는 KIS 단일 발주 지점, 기본 잠김) ─▶ Position(스탑·트레일·사다리·익절·시간 손절)
   ─▶ Journal(net R · MFE/MAE · 사유) ─▶ Learn(가설별 측정 · 주간 회고 · 월간 판정) ─▶ 다음 스캔 파라미터
```

- 후보 파일은 "오늘 감시할 계약서"이지 매수 신호가 아니다. 진입 권위는 in-process 시나리오 큐 하나다. [목표: 후보 파일 = Candidate Registry 의 export 스냅샷, 큐 키 `(symbol, playbook)` → `candidate_id`, `PLAN.md` STR-21]
- 자리에 안 온 유효 후보는 워치리스트로 남고, 만료(논지 무효화·TTL)되면 지워진다. [목표: 워치리스트 = Registry 의 WATCHLIST 수명]
- 전략 규칙·임계·사이징의 정본은 `STRATEGY.md`. 이 문서는 그것이 흐르는 관(管)만 적는다.

## 2. 프로세스

| 프로세스 | 진입점 | 역할 | 키 |
|---|---|---|---|
| trade 러너(단일) | `python -m stockbot.app.runner` (`scripts/restart_bot.py`) | KR 스캔 슬롯(06:30·08:00·09:06·10:00·11:30·16:10) + **US 주 스캔 슬롯 21:00**(NYSE 개장일만·`stockbot.app.us_scan_runner` 자식 프로세스로 격리 실행·산출 검증 후 done) + 시나리오 큐 + 진입·집행·관리·측정 + US shadow 계획 합성(in-process) + 표면 export | KIS(`env/trade.env`) + 시세 전용 2번째 앱키(계좌 없음) |
| 대시보드 | `stockbot.surface.dashboard.app` (uvicorn :9101) | export 스냅샷 직독 표시 | 무키 |
| 분석 워커 | `scripts/ops/stock_analysis_worker.py` | 종목 분석·keyless 요청 드레인(워치리스트·포폴 편입·리포트 인박스) + US 스캔 one-shot 호출(REGULAR/AFTER 슬롯 + PRE 러너-OFF 폴백 21:45 KST~, `stockbot.app.us_scan_runner`, yfinance) | 무키 |
| US 주문 러너 | `python -m stockbot.app.us_order_runner` | US live 주문 루프(REGULAR 세션 게이트). 별도 프로세스, 현재 미기동 | KIS 해외 |
| ~~discord 표면~~ | `stockbot.surface.discord.main` | **폐기 2026-09-16**(대표님 지시) — 운영 표면 = 대시보드 + 텔레그램. 코드·경계 테스트는 남아 있고 `scripts/restart_bot.*` 기동 목록에서 빠져 자동 기동되지 않는다 | 무키(`KIS_*` 전부 금지) |
| 토스 폴러 | `scripts/ops/toss_position_poller.py` | 계좌·보유 GET 전용 스냅샷 | `env/toss-readonly.env` |
| EOD 배치 | `scripts/run_*.py` (launchd/스케줄러) | 다이제스트·판정·코호트·보존 | 읽기 위주 |

러너 수명은 데스크 화면 ON/OFF 토글이 공식 런처에 위임해 소유한다. 데스크 기동은 러너를 켜지 않는다.
대시보드는 provider 를 직접 부르지 않는다(export 직독). [목표: 임의 종목 검색은 ON-DEMAND HOT — Orchestrator 경유 refresh → 임시 HOT → TTL 후 하향]

### 2-b. 런타임 모델 [목표 — 현행은 `_SCAN_SLOTS` 시각 슬롯 FIFO]

- Session Engine(KRX·NXT·US)이 거래 가능 상태를 소유한다. 고정 시각(KR 07:00 · US 21:00 · 일요일 10:00, `STRATEGY.md` §12)은 세션 프로파일의 체크포인트이지 로직 상수가 아니다.
- 작업 모드 4종: FULL(스캔 범위 reconciliation) · DELTA(변경 심볼·피처만) · EVENT(사건이 의존 대상을 깨움) · STREAM(포지션·진입 임계 대상 상시 관찰).
- 우선순위 P0 SAFETY → P1 EXECUTION_ENTRY → P2 POSITION_CRITICAL → P3 MARKET_DELTA → P4 FULL_SCAN → P5 RESEARCH. 긴 저순위 작업은 chunk·선점 가능. CPU·네트워크·provider 예산·브로커·LLM 은 독립 자원 풀.
- SLA 3축: THROUGHPUT(전 유니버스 처리) · REACTION(변화 → 후보 재평가) · POSITION(포지션 변화 → intent, 풀스캔보다 우선). 숫자는 벤치마크 뒤 확정.
- 워크로드 분류: `RUST_COMPUTE`(스캔·상태·outcome 질의·리플레이 = DDOL-X M, `~/orca/DDOL-X/01_MARKET`, `PLAN.md` BP-9) · `PY_IO_EXEC`(provider I/O·브로커·표면, DDOL-X M6 전) · `UNDECIDED`. 접점 = Strategy Package(시나리오 좌표 6축 + 관리 프로파일 + 사이징 입력 + PIT 4시각 `occurred/available/ingested/decision`) 직렬화. 수치 표현 계약: 가격·수량·금액 = 정수 틱/고정소수점, 확률·통계 = f64(현행 DDOL-X `lib.rs` 는 f64 만 — 대조 항목). 파일 형식 후보 = Parquet/Lance(DDOL-X `ENVIRONMENT_CANDIDATES_2026-09-19` E-M-U1 벤치마크 후 확정).
- 모든 판단은 `decision_at` 당시 상태로 재구성·재실행 가능해야 한다(replay 계약). Backtest/Shadow/Live 는 같은 판단 경로를 쓰고 미래 outcome 은 당시 입력과 분리한다.

## 3. 경계 (테스트로 강제: `tests/unit/test_process_boundary.py`)

```
stockbot/
  shared/        기저 — 계약(contracts)·경로 SSOT·atomic 유틸·순수 quant 커널·KIS 읽기 스택 (상위 의존 0)
  market_data/   시장 무관 봉·품질 게이트·피처   structure/  레벨맵·지지저항   markets/{kr,us}/  소스·검색식·비용·달력·세션·틱
  strategies/    엔진 레지스트리·탐지 엔진·매트릭스·랭킹·등급
  scenario/      시나리오 템플릿·trade_plan·매처·큐·인테이크·무효화·rescue
  entry/ · position/ · risk/     활성화·watcher·사다리 · 관리·스탑·피라미딩 · 엔진·kill·allocator
  execution/ · portfolio/        주문표·OSM·reconcile·shadow 체결 · 원장·core book·자본곡선
  learning/ · analysis/          저널·귀속·측정·리플레이 · 종목분석·데스크 생산자·LLM 어드바이저
  surface/{dashboard,discord,telegram}   export·요청 마커·알림 sink·무키 표면
  integrations/toss/             조회 전용 격리 어댑터(주문 그래프와 상호 import 0)
  app/           러너·루프·스케줄러·워치독·env 가드·절전
  ▲ data/{state,ledger,learning,observe,inbox}  경로 SSOT = stockbot/shared/paths.py
```

- trade 코어 ↛ stockbot.surface.discord(러너는 headless 가동). surface ↛ execute·risk·infra.runtime·runner·scan_runner(무주문 능력).
- 표면→코어 = 요청 마커 파일만(`stockbot.surface.surface_requests`). 코어→표면 = export 스냅샷만(`stockbot.surface.surface_export`).
- `stockbot.surface.telegram` 은 프로세스가 아니라 코어가 주입받는 알림 sink(durable-before-notify).
- `data/inbox/` 는 owner 가 넣은 원본(리포트 PDF)이라 봇이 지우지 않는다(처리 후 `processed/` 이동만).
- Single Writer [목표 — 현행은 패키지 경계만]: authoritative state 는 owner 하나만 쓴다. Candidate = Registry · Scenario = `scenario` 큐 · Capital = `portfolio` · Position = `position` store · Order/fill = `execution` 원장 · Human = Human Decision Ledger · Validation = `learning`. 다른 모듈은 event/intent 로 요청한다. 모든 변경은 actor·source·시각·revision 을 보존하고 UNKNOWN/MISSING/STALE 을 정상값으로 위장하지 않는다.

## 4. KR / US

| | KR (`markets/kr` + 공통 단계) | US (`markets/us` + 공통 단계, `us_*` 모듈) |
|---|---|---|
| 세션 | 09:00~15:30 KST · 프리마켓 슬롯 06:30 | 22:30~05:00 KST(정규) · CLOSE→REGULAR 등록 |
| 시세·주문 계약 | KIS paper + 시세 전용 키 | 스캔 시세 yfinance(일봉 원장 10년 백필) · 주문 계약 KIS 해외(미기동) |
| 고유 데이터 | 외국인·기관 수급, 공매도 잔고, 신용, DART, KRX | EDGAR(8-K·13F·FTD·N-PORT), breadth, 섹터(NASDAQ SSOT) |
| 장부 | shadow book + core book + 통합 자본곡선 | us shadow book + us core book |

두 시장은 같은 단계 패키지를 타고(스캔→후보→시나리오→진입→관리), 시장별 세부는 `markets/kr`·`markets/us` 와 `us_*` 모듈에 둔다.
자본은 **KR 계좌·US 계좌 각자**다(대표님 2026-09-19): 교차·합산 NAV·환전 분모 없음, 각 시장은 자기 계좌 자본 안에서 사이징하고 섀도우도 시장별 명목자본 1개를 쓴다.
[코드 현행 = 합산 NAV(KRW·FX 환산) 분모·KR:US 7:3 목표 — `PLAN.md` STR-2 로 폐기]

## 5. 안전

1. 발주 3중 게이트: `KIS_ENV=prod` ∧ `ENABLE_TRADING=true` ∧ `CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND`(기본 잠김).
2. kill switch(fail-safe) · entry pause(운영자 진입 정지) · daily loss 서킷. kill 은 **시장 교차 판독**이다 —
   파일은 KR·US state 루트에 하나씩(각 러너가 자기 루트에서 auto-trip) 두되 US 섀도우 진입은 둘 중 하나라도
   ACTIVE/손상이면 보류한다(구현 = `stockbot/risk/kill_switch.py` 단일 모듈, 경로 해석 = `resolve_kill_switch_path`).
   [목표(정답지 v2): 차단은 정합성 HARD_GATE 6종 — 손절선 존재·데이터 신선도·중복 진입·유동성 하한·공시 하드블록·비상정지 — 만.
   손실 한도(일손실·DD·총위험·연패·상관)는 표시·경고이며 daily-loss auto-kill·DD 곱수는 폐지 대상(`STRATEGY.md` §8)]
3. 섀도우 진입 한도의 판정식·env 임계는 KR/US 공통이다(`risk/portfolio_gates.py` + `load_portfolio_risk_limits`).
   [코드 현행 = 합산 NAV(KRW·FX 환산 · `portfolio/capital_accounting.py`)를 US 등록 게이트만 분모로 소비, 환율 미확보 시 US 보류]
   [목표 = 시장별 계좌 자본을 분모로, 합산·FX 경로 삭제 — `PLAN.md` STR-2]
4. 리스크 단일 초크포인트 `stockbot/risk/risk_engine.py` 의 `RiskEngine.evaluate`.
5. 발주 유일 지점 `stockbot/execution`(KIS order client 1곳). 토스는 `stockbot/integrations/toss` 조회 전용 allowlist(주문 endpoint 0).
6. env 는 명시 경로 `load_env(path)` 만. 한 프로세스에 거래 가능 키 1종. 비밀 값은 어디에도 출력하지 않는다.
7. 원장 쓰기는 fsync → replace 락(`stockbot/shared/utils/atomic_json.py`), crash-only 복구.
8. Pending exposure: kill·일손실 발동 시 ACK 된 미체결 신규위험 주문도 노출이다 — resting BUY 전량 취소, 취소 확인 전 상태 전이 금지
   (`app/runtime/order_loop._cancel_resting_buys_on_halt`, shadow `ShadowBook.reap_open_entries_on_halt`).
9. Capability degradation [목표]: 고장 난 의존성과 직접 관련된 후보·전략·포지션만 fail-closed. CONFIRMATORY/CONTEXT 장애는
   UNKNOWN/DEGRADED 로 표시하고 경로를 막지 않는다. 가격·브로커·계좌 truth 를 믿을 수 없으면 신규 위험노출 즉시 금지,
   무관한 기존 포지션은 장애를 이유로 자동청산하지 않는다. 복구 = retry/fallback/restart/reconcile 우선.
   오류 격리 기본 행동: 수집 오류 → 신호 생성 중지(보유 관리 계속) · 확률/LLM 모델 오류 → 관망(authority 0 이라 자동) ·
   주문 오류 → reconcile 후 재시도 또는 신규 중단 · 데이터 지연 → 신규 진입·증량 정지(포지션 축소 아님, stale = HOLD).
10. Broker/Account truth [목표]: 주문·체결·미체결·주문가능현금·NAV 는 브로커 reconcile 가능한 원천만 쓴다. 내부 추정치로
    실계 truth 를 위장하지 않는다. 입·출금은 P&L 과 분리(flow-adjusted, `STRATEGY.md` §1).

## 6. 데이터 계층

| 계층 | 내용 | 예 |
|---|---|---|
| `data/state` | 러너 내부 상태·큐·마커·정책 | 시나리오 큐, 유동성 하한, entry_pause, 토스 주문 이력(GET) |
| `data/ledger` | 체결·포지션·장부 원장(모드별 파티션) | shadow book, core book, 저널 |
| `data/learning` | 측정·자본곡선·샘플 | equity curve, 토스 P&L 샘플, 스코어카드 |
| `data/observe` | 스캔 산출·표면 스냅샷·감사 | candidates, surface snapshot, live_session_audit |
| `data/inbox` | owner 원본 자산 | 증권사 리포트 PDF |

기억 5종 대응 [목표]: Live State = `data/state` · Event = `data/observe`(공시·뉴스·이벤트 창) · Decision = `data/ledger` 의 진입·관리 판정 스냅샷 ·
Outcome = `data/learning` · Knowledge = Graph 저장소(예정 — 섹터→종목 전파 맵, `business_relationship` ≠ `empirical_transmission`, `PLAN.md` BP-10).
과거 판단을 사후 결과로 덮어쓰지 않는다. 벡터 저장소(공시·뉴스 semantic 검색)는 예정. 모든 저장소는 canonical `entity_id` 를 공유한다.

온도 모델 [목표]: COLD(전 유니버스 저비용 스냅샷) → WARM(스캔 통과) → HOT(후보·보유·주문 대기) → ON-DEMAND HOT(대시보드 검색, TTL 후 하향).
표면·스캐너·트레이더는 provider 를 직접 부르지 않고 Orchestrator(예산·TTL·재시도·우선순위 중앙) 를 경유한다. 원칙: **저장은 전체, 계산은 필요한 것만, 화면은 보이는 것만.**

## 7. LLM

Ollama 는 어드바이저다. 허용 = 뉴스·이벤트 해석, 설명문, ADD veto, EXTEND 검토. 금지 = 최종 BUY/SELL, 스탑 무시, 리스크 override,
데이터 stale 상태 승인. 출력은 JSON 스키마 검증, 불법 액션은 무시하고 로그만 남긴다.

Semantic Intelligence 계약 [목표]: 입력 = 코드가 만든 compact packet(원문 전량 아님)의 배치 · 출력 = 엄격 스키마 + confidence + provenance,
변경분만 재분석 · timeout/빈 응답/invalid JSON = 결정론 경로 계속(**LLM 빈칸 ≠ 매매 중단**) · 선정·진입·사이징 import 0(`PLAN.md` BP-8) ·
리서치 라우팅(Research Gate, `research/mcp_research_poc`)은 CONTEXT_ONLY 로 후보를 지우거나 순위·사이징을 바꾸지 않는다.

## 8. 관측 [목표 — 현행 = `learning/gate_funnel.py`(`gate_funnel.v1`) · `data_completeness.v1` · 러너 diagnosis]

5축: funnel(Universe → F0~F3 → 후보 → WARM/HOT 수, 전략별 통과·탈락 사유) · perf(단계별 p50/p95) · data health(coverage·stale age·last good·
provider·fallback·PIT·**늦게 도착한 이벤트 비율·재처리 시간**) · API health(provider 별 요청·잔여·429·재시도·배치·캐시 적중) · trading health(포지션·open risk·
노출 클러스터·pending intent·unknown/reconcile·kill·**변화 감지 → 주문 결정까지 시간**). 여기에 SLA 3축(§2-b)과 저장소 증가량(실측 2026-09-19: `data/observe` 13GB JSON 스냅샷). 목표 = "왜 스캔이 느렸나 · 왜 이 종목이 빠졌나 · 왜 이 데이터가 비었나"를
로그 탐정 없이 화면·기록으로 답한다(`PLAN.md` MEA-14).
