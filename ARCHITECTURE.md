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
거래 최단 경로  Candidate → Scenario → Entry Condition → Capital/Loss-at-Invalidation → Safety(HARD_GATE 17종, §5-2) → Execution
상시 하부      VALIDATION(L1 Micro · L2 Weapon · L3 Portfolio 공유자본) · OBSERVABILITY(§8) · MEMORY(§6)
```

- Candidate = **현재 살아 있는 Opportunity 인스턴스**(`symbol + candidate_id` + 발화 전략·Scenario 참조; thesis 는 별도 객체가 아니라 플레이북의 검증 가능한 필드). 수명 = WATCHLIST ⇄ CANDIDATE → POSITION(종료 후 WATCHLIST 복귀 가능). Candidate 수명은 골격 상수가 아니라 **Scenario Horizon + 구조/기회 유효성 + 근거 신선도**로 정하고, 정답지 v2 의 "미체결 5거래일" 은 SWING 플레이북 패키지가 선언하는 Horizon 기본값이다(`STRATEGY.md` §4). 보유 상한(60거래일)은 Position 의 수명으로 별개.
- SCANNER LOOP 의 F0~F3 는 **계산 최적화 단계**(싼 필터 → 비싼 보강 순서)이고, 시장 문법·8 Family·Context 는 **의미 계층**이다 — 둘을 섞지 않는다.
- 새 데이터·피처가 늘어도 HARD_GATE 는 늘지 않는다. 정보 역할 = HARD_GATE / SOFT_EVIDENCE / CONTEXT / OBSERVATION.
- 전략 = 시장 문법(구조·관계·전이·맥락·근거) 위의 플러그인 데이터(`STRATEGY.md` §3-5 전략 패키지 계약). **Family 1 : N Strategy**, **전략 정의 ≠ Scenario 인스턴스**(같은 패키지가 종목·시점·구조에 따라 다른 인스턴스). Scanner Core 는 전략 의미론을 하드코딩하지 않는다. 자본 조정은 **계좌 단위 Capital Brain**(KR·US 각각 — 그 계좌 안의 모든 전략·포지션·예약을 함께 보고 승인·축소·보류, FX 없음).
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
- **계층별 도구 배치(세부 구현 기준, 대표님 2026-09-20 확정 — GPT/DDOL-X 배치안, 조사 = DDOL-X `ENVIRONMENT_CANDIDATES_2026-09-19`)**. 판단 기준 = 계산 두 종류: **열 단위 일괄 계산**(지표·라벨·집계·스크리닝) → 열 지향 엔진 / **경로 의존 계산**(lifecycle·체결 순서·쿨다운·kill) → Rust 네이티브 루프. "전부 Rust" 도 "전부 DuckDB" 도 아님.

| 층 | 도구 | 하는 일 | 주의 |
|---|---|---|---|
| ① 원본 저장 | Parquet(+버전 필요 시 Lance) | 일봉·5분봉·체결·판정 스냅샷. 1차 대상 = 일봉 원장 1.2GB + `observe` 캐시류(§6 실측: 세대 중복·캐시가 대부분이라 형식 전환보다 삭제 정책이 먼저) | 아래 모든 엔진이 같은 파일을 읽는다 |
| ② 언어 간 교환 | Arrow(pyarrow ↔ arrow-rs) | Python 연구·ML ↔ Rust 엔진 ↔ 크립토 봇 복사 없이 공유 | |
| ③ 연구·분석 SQL | DuckDB | 매매 로그·백테스트 분석, 8,500 단면 스크리닝, ASOF JOIN 으로 PIT 공시·재무 결합 | 기동 ≈1.3s → **라이브 경로 제외**. C++ 코어 = HYBRID |
| ④ Rust 안의 질의 | DataFusion | 라이브 런타임 안 유니버스 필터·집계(스캐너) | Rust 단일 환경(P0) 호환 |
| ⑤ 피처·라벨 | Polars | 지표·triple-barrier 라벨·ML 학습 테이블 | 희소 집계는 정렬 배열·bincount 가 더 빠름(DDOL-X T004) |
| ⑥ 경로 의존 실행 | **Rust**(직접 작성) | 전략 VM·체결 시뮬레이터·라이브 상태 갱신·상태 조건부 확률 단일 조회 | M-001 parity 로 검증된 엔진만 |
| ⑦ 증분 유지 | Feldera / Differential Dataflow(비교군), Salsa(의존성 memo) | 8,500 롤링 지표·스크리닝 뷰를 새 봉마다 변화분만 갱신 | 매매 의미가 들어가는 부분만 직접 구현 |
| ⑧ 셋업 검출 | CEP 패턴(NFA, 개념만) | 돌파→리테스트→진입 순서 패턴 | 검출기 층만, 체결은 ⑥ |
| ⑨ 텍스트·벡터 | LanceDB | 공시·뉴스·리포트 임베딩+원문 한 테이블, "무엇이 바뀌었나" 검색 | 임베디드, 서버 없음 |
| ⑩ 대량 배치 | wgpu → CUDA | 파라미터 스윕·몬테카를로 낙폭·8,500×8,500 지연 상관 | wgpu 는 툴킷 없이 RTX 5070 Ti 즉시. 라이브 단건에는 안 씀 |
| ⑪ 대시보드 | Arrow IPC + DuckDB-WASM | 8,500 필터·드릴다운을 브라우저에서 | §2-c |

기각: Spark·Flink·ClickHouse·Julia·C++·RisingWave(규모 ≈1GB·단일 환경 원칙). 흐름 = `원천 → Parquet① ─┬→ DuckDB③ → DuckDB-WASM⑪ / ├→ Polars⑤ → ML / └→ Arrow② → Rust VM⑥ ← 증분⑦·CEP⑧` · `공시·뉴스 → LanceDB⑨ → 변화 감지 → 영향 종목만 ⑥ 재계산` · `스윕·몬테카를로 → ⑩`.
  도구가 늘수록 **계산 의미의 정본은 하나**: 피처 정의(결손 처리·최소 관측 수·세션 경계·봉 종료 시각·가격 조정 기준·반올림)와 전략 규칙은 `STRATEGY.md`·전략 패키지가 소유하고 각 엔진(Polars·DataFusion·DuckDB·Rust)은 그것을 **구현**한다 — 엔진 간 일치는 사람이 계산한 작은 사례로 검증하며 "여러 엔진을 연결했다"를 일관성 증거로 쓰지 않는다. Arrow "복사 없이 공유"의 범위 = **같은 프로세스 안**(C Data Interface); 프로세스 간·브라우저는 IPC/Flight 로 전달하고 IPC zero-copy 도 source·alignment·압축·endian 조건에 따라 copy/allocation 이 생긴다 — "Arrow 니까 zero-copy" 단정 금지. 벤치마크는 `in-process C Data Interface / mmap IPC / IPC stream / compressed IPC / Python↔Rust 경계` 로 나눠 copy bytes·allocation 수·지연을 각각 측정(DDOL-X E-M-U1 부속). 실행 엔진은 하나(`STRATEGY.md` §3-5 전략 패키지 계약)이고 백테스트·섀도우·실전은 사건 입구·시간 진행·집행 어댑터·체결 생성자만 바꾼다.
- **STREAM 모드 = HOT 스트림(1초봉·호가)**(대표님 2026-09-19): 기반은 이미 있는 KIS WebSocket 체결 클라이언트 `market_data/bars/kis_live_chart_stream.py`(KR `H0STCNT0`·NXT `H0NXCNT0`·US `HDFSCNT0`, 재접속 백오프, `LiveChartBook` 1분봉 집계 — 현재 소비자 = scripts·대시보드, 러너 배선 미확인). 추가 = ① `LiveChartBook` 1초 버킷 ② 호가 스트림 `H0STASP0` ③ 구독 대상 = **HOT 심볼만**(후보 대기·보유, 세션당 구독 한도는 KIS 문서로 확인 후 숫자 기재 — 전 유니버스 금지) ④ 소비 4곳 = 트리거 터치 확인(entry watcher) · 호가 기반 지정가 배치·체결 확인(execution) · 선제손절 연속 관측·stale 초 단위·VI(position/risk) · Anomaly Radar ⑤ 데스크 v2 실시간 맥동·차트 델타·호가창도 같은 스트림(수집 1회, 소비 다수) ⑥ 틱 원장은 보관하지 않고 **1초봉 Parquet 압축**만(`data/observe` JSON 13GB 재발 방지, PIT = 프레임 시각) — 단 **결정 스냅샷 최소 보존 계약**: 주문·보호 판단(지정가 배치·선제손절·VI·stale)이 참조한 호가·체결 프레임(시각·순서 번호·bid/ask/size)과 결정 결과를 그 판단 이벤트에 각인해 원장에 남긴다(Decision Memory, 전량 틱과 별개 — 재현은 이 스냅샷으로). 단 이것만 저장하면 새 전략의 평가 표본이 기존 전략의 HOT 선택에 종속되므로(아스트라 ⑦) ⑦ **전 유니버스 공통 저비용 기준 데이터**(완료 일봉·분봉)는 항상 보존 · 정밀 검증할 후보 전략은 미리 등록해 필요한 데이터를 전향 수집 · 일부 관측 대상은 기존 전략 선택과 독립으로 뽑아 선택 편향을 측정. **판단 주기는 봉·구조 그대로(§7-1 W2-1 사고: 분봉 노이즈로 +87초 스톱 이동) — 스트림은 집행·보호 정밀도에만.** 코인은 거래소 WS 가 무료·무제한이라 같은 계약을 `~/orca/crypto` 에서 먼저 적용할 수 있다(대표님 지정 시).

### 2-c. 데스크 v2 — 시장 맵 캔버스 [목표 — 대표님 2026-09-19, PLAN S6]

**현행(1단계 구현)**: `stockbot/surface/dashboard/v2/`(Svelte 5 + TS + deck.gl + Motion, pnpm) → 단일 HTML 번들 `templates/v2_desk.html` 을 `/v2` 가 다른 템플릿과 같은 방식(`HTMLResponse`, 정적 파일 서버 없음)으로 서빙. 데이터 = `/api/v2/map`(`market_map.v1`, `market_map_reader.py`: KR 섹터·시총 + US 거래소 멤버십, 없는 축은 `null`+`MISSING`). 레이아웃은 클라이언트 동기 1회(8,897 노드 25ms 실측), 시맨틱 줌 = 섹터 원 → 시총순 해바라기 배치, 라벨 예산 ≤220. 아래 표의 Parquet·DuckDB-WASM·Arrow WS·예측 밴드·오프라인 레이아웃은 2단계 이후.

**목적**: "화려함이 아니라 체계적인 정보 탐색 … 실시간 데이터를 렉·끊김 없이". 원칙 = 사용자 결정 → 필요한 정보 → 최소 위젯(Brain `06`). 모션은 **선택·전환·값 변화** 세 가지에만 붙고 장식 모션은 없다.

```
[캔버스: WebGL 씬, 시맨틱 줌]  ─ 클릭/호버 ─▶ [사이드 패널: 즉시(메모리 스냅샷) → 심층(ON-DEMAND HOT)]
   L0 섹터 버블 → L1 테마 클러스터(시총 상위 N) → L2 전 종목    [플로팅 창: 차트·예측 밴드·이벤트 — 스프링 열림·드래그·리사이즈·배치 영속]
   노드 = 색(수익률/RS) · 크기(시총 또는 등급) · 맥동(실시간 변동성) · 테두리(보유/후보/워치) · 간선 = taxonomy 관계(줌 레벨별 표시·번들링)
```

| 층 | 선택 | 이유 |
|---|---|---|
| 앱 골격 | TypeScript + Svelte 5 | 혼자 만드는 사람에게 코드가 가장 적고 반응형·transition 내장 |
| 모션 | Motion 스프링 + View Transitions + FLIP · 숫자 트위닝 | "부드럽게 톡" = 스프링 물리 + 중단 가능한 전환. `prefers-reduced-motion` 존중 |
| 글래스 | `backdrop-filter` 레이어 + 반투명 토큰 3~4겹까지 | GPU 비용 |
| 캔버스 | deck.gl(대안 PixiJS v8) — 줌·팬·피킹·뷰포트 컬링 | 6,000 노드 여유. 좌표는 오프라인 계산(Rust 포스 레이아웃·전파 행렬 임베딩 → Parquet), **증분 레이아웃**(간선 추가 시 영향 이웃만 스프링 이동, 전체 재계산 아님), 대표님이 끌어 옮긴 배치는 오버라이드 레이어로 별도 영속(재계산에 안 지워짐) |
| 차트 | lightweight-charts 유지 + 예측 밴드(horizon 별 가격 경로 분위수 p10/p50/p90 — `STRATEGY.md` §11 출력 계약의 "경로 분위수" 항목, 라벨 "SHADOW · authority 0" 고정) | 기존 데스크 투자 보존 |
| 데이터 | Parquet 스냅샷(OPFS 캐시) + DuckDB-WASM(Web Worker) + WebSocket Arrow 델타(HOT 심볼만) | 10초 JSON 폴링 폐지. 검색식·필터는 클라이언트 — 성능 목표는 측정 조건 포함: **M1 장비 · 8,500 노드 · 델타 ≤ 200 심볼/초에서 검색식 p95 < 10ms, 프레임 p95 ≤ 16ms**(DDOL-X E-S-D1 실측 후 확정, 그 전엔 목표) |
| 서빙 | 정적 SPA + 파일 + WS 엔드포인트 | Python 러너가 Parquet·델타를 내는 것으로 시작 → Rust axum 으로 교체해도 화면 무변경 |

**렉 없음 4원칙**: ① 메인 스레드에서 데이터 작업 금지(디코드·질의·레이아웃 = Worker) ② 전체 재렌더 금지, 델타만 ③ 뷰포트 컬링 + LOD(보이는 200개만 그림) ④ 프레임 예산 16ms(무거운 갱신은 프레임 사이로 분할).

**순서(각 단계가 쓸 수 있는 화면)**: ① 정적 맵(섹터→종목 2레벨·클릭 → 사이드 패널) ② WS 델타로 실시간 ③ 테마 계층·끌어놓기·오버라이드 원장 ④ 전파 맵 간선(DAT-15) + 공시 트리거 간선 추가 ⑤ 예측 밴드 ⑥ 나머지 화면 family(Scanner·Positions·Stock Analysis·Validation·Data Health)를 같은 캔버스의 모드로.

**종목 프로필 화면 계약 `instrument_profile.v1`** [목표 — 대표님 UI 시안 2026-09-20: 종목 헤더 + 탭(종합·차트·시나리오·재무·수급·옵션·뉴스/이벤트·섹터/비교·AI 인사이트), 섹터/비교는 OVERVIEW 요약 → 클릭 시 전용 페이지 5종(섹터맵·노출도·연관 기업/공급망·영향 관계·섹터 순위). 화면은 이 계약만 읽고, 없는 축은 `MISSING` 으로 자리를 비워 둔다(빈칸 숨김 금지). 필드마다 `as_of`·`available_at`·`quality` 동반.]

| 패널 | 필드 | 원천(생산자) | 현재 |
|---|---|---|---|
| 헤더 시세 | `last`·`change`·`mcap`·`volume`·`hi52`·`lo52`·미니 차트 | KIS 시세 폴러 · `ChartSeriesStore` | 있음 — v2 배선만 |
| AI 종합 판단 | `decision`(WATCH/WAIT/ENTER…)·`confidence`·한 줄 사유 | 시나리오 큐 결정 + §11 확률 출력(`label_available_at`) | 결정 있음 · 확률·신뢰도 = S4 |
| 멀티 섹터 노출도 | 테마별 `business_exposure`(매출 기안)·`theme_relevance`(키워드)·`momentum`(상대강도) % + 출처·PIT | taxonomy T0 가중 간선(DAT-19) | 없음 |
| 연관 기업 | `relation`(CUSTOMER·SUPPLIER·PARTNER·COMPETITOR·STAKE·OTHER)·`correlation`(창·기간 명시)·근거(공시/IR) | 관계 그래프(DAT-20) · 상관 = 일봉 원장 | 없음 |
| 섹터 상대강도 vs 모멘텀 | 섹터별 `rs_3m`·`momentum_3m`, 해당 종목 좌표 | `sector_rs`·`sector_flow_snapshot` | 있음 — 투영만 |
| 최근 이벤트 | `event_type`(taxonomy)·`materiality`·`available_at`·종목/테마 귀속 | 공시·뉴스 수집 + 이벤트 taxonomy 태깅(DAT-21) | 수집 있음 · 태깅 없음 |
| 관련 테마·키워드 | `theme_id`·`score` | T1 seed(DAT-18) | 없음 |
| 영향 관계 | 페어 `correlation`·이벤트 스터디 `T+1..T+5` 반응 | 일봉 원장 + 이벤트 taxonomy | 없음 |
| 섹터 히트맵·순위 | 섹터 수익률 1D/1W/1M/3M·섹터 내 순위 | `sector_rs`·일봉 | 부분 |
| 좌측 관심종목·섹터 지수·뉴스 | 워치리스트 + 시세 · 섹터 지수 · 뉴스 피드 | 기존 surface 섹션 | 있음 |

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
- Single Writer [목표 — 현행은 패키지 경계만]: authoritative state 는 owner 하나만 쓴다. Candidate = Registry · Scenario = `scenario` 큐 · Capital = `portfolio` · Position = `position` store · Order/fill = `execution` 원장 · Human = Human Decision Ledger · Validation = `learning`. 다른 모듈은 event/intent 로 요청한다. 모든 변경은 actor·source·시각·revision 을 보존하고 UNKNOWN/MISSING/STALE 을 정상값으로 위장하지 않는다(datum 품질 어휘 = `STRATEGY.md` §9 6종, provider 불일치 = `CONFLICTED`).

## 4. KR / US

| | KR (`markets/kr` + 공통 단계) | US (`markets/us` + 공통 단계, `us_*` 모듈) |
|---|---|---|
| 세션 | 09:00~15:30 KST · 프리마켓 슬롯 06:30 | 22:30~05:00 KST(정규) · CLOSE→REGULAR 등록 |
| 시세·주문 계약 | KIS paper + 시세 전용 키 | 스캔 시세 yfinance(일봉 원장 10년 백필) · 주문 계약 KIS 해외(미기동) |
| 고유 데이터 | 외국인·기관 수급, 공매도 잔고, 신용, DART, KRX | EDGAR(8-K·13F·FTD·N-PORT), breadth, 섹터(NASDAQ SSOT) |
| 장부 | shadow book + core book + 통합 자본곡선 | us shadow book + us core book |

두 시장은 같은 단계 패키지를 타고(스캔→후보→시나리오→진입→관리), 시장별 세부는 `markets/kr`·`markets/us` 와 `us_*` 모듈에 둔다.
자본은 **KR 계좌·US 계좌 완전 독립**이다(대표님 2026-09-20 확정, OWN-10 종결): 각 러너는 자기 계좌 총액(예수금+평가액)과 외부 유입(매월 시드 투입 = `CAPITAL_DEPOSIT`)만 파악해 그 안에서 매매하고, 상대 계좌 잔액을 알지 못한다. 시장 배분 비율·교차 게이트·환전 분모 없음, 리스크 규칙은 두 계좌 동일. 섀도우도 시장별 명목자본 1개.
[코드 현행 = 합산 NAV(KRW·FX 환산) 분모·KR:US 7:3 목표 — `PLAN.md` STR-2 로 폐기]

## 5. 안전

1. 발주 3중 게이트: `KIS_ENV=prod` ∧ `ENABLE_TRADING=true` ∧ `CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND`(기본 잠김).
2. kill switch(fail-safe) · entry pause(운영자 진입 정지) · daily loss 서킷. kill 은 **시장 교차 판독**이다 —
   파일은 KR·US state 루트에 하나씩(각 러너가 자기 루트에서 auto-trip) 두되 US 섀도우 진입은 둘 중 하나라도
   ACTIVE/손상이면 보류한다(구현 = `stockbot/risk/kill_switch.py` 단일 모듈, 경로 해석 = `resolve_kill_switch_path`).
   [목표: 계좌 완전 독립(§4)에 따라 교차 판독 폐지 — 각 러너는 자기 kill 파일만 본다, STR-2]
   [목표(정답지 v2): 차단은 HARD_GATE **17종**(정합성 6종 = 손절선 존재·데이터 신선도·중복 진입·유동성 하한·공시 하드블록·비상정지 + 운영 안전 11종,
   `STRATEGY.md` §5-1) 만. 손실 한도 성격 3종(A8 일손실·A9 누적 DD·A13 총위험)은 표시·경고로 강등, daily-loss auto-kill·DD/연패/상관 곱수 폐지(§8)]
3. 섀도우 진입 한도의 판정식·env 임계는 KR/US 공통이다(`risk/portfolio_gates.py` + `load_portfolio_risk_limits`).
   [코드 현행 = 합산 NAV(KRW·FX 환산 · `portfolio/capital_accounting.py`)를 US 등록 게이트만 분모로 소비, 환율 미확보 시 US 보류]
   [목표 = 시장별 계좌 자본을 분모로, 합산·FX 경로 삭제 — `PLAN.md` STR-2]
4. 리스크 단일 초크포인트 `stockbot/risk/risk_engine.py` 의 `RiskEngine.evaluate`.
5. 발주 유일 지점 `stockbot/execution`(KIS order client 1곳). 토스는 `stockbot/integrations/toss` 조회 전용 allowlist(주문 endpoint 0).
6. env 는 명시 경로 `load_env(path)` 만. 한 프로세스에 거래 가능 키 1종. 비밀 값은 어디에도 출력하지 않는다.
7. 원장 쓰기는 fsync → replace 락(`stockbot/shared/utils/atomic_json.py`), crash-only 복구.
8. Pending exposure: kill·일손실 발동 시 ACK 된 미체결 신규위험 주문도 노출이다 — resting BUY 전량 취소, 취소 확인 전 상태 전이 금지
   (`app/runtime/order_loop._cancel_resting_buys_on_halt`, shadow `ShadowBook.reap_open_entries_on_halt`).
9. Capability degradation [목표]: **Capability Registry**(능력마다 owner · dependencies · failure class · degraded behavior · recovery probe · escalation)가 장애 경계를 한 곳에 소유한다 — 장애 if/else 를 모듈마다 흩뿌리지 않는다. 예: `SECTOR_RS` provider down → 의존 전략만 UNKNOWN/ABSTAIN, 무관 전략 계속 · `BROKER_ACCOUNT_TRUTH` unknown → 신규 위험노출 BLOCK, 보호 exit·reconcile 유지. 고장 난 의존성과 직접 관련된 후보·전략·포지션만 fail-closed. CONFIRMATORY/CONTEXT 장애는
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
Outcome = `data/learning` · Knowledge = `data/knowledge`(테마·관계 taxonomy `theme_taxonomy.v1` = `business_relationship` 층, `STRATEGY.md` §3-6) + Graph 저장소(예정 — 섹터→종목 전파 맵 `empirical_transmission`, 두 층 분리, `PLAN.md` BP-10·DAT-15·DAT-18).
과거 판단을 사후 결과로 덮어쓰지 않는다. 벡터 저장소(공시·뉴스 semantic 검색)는 예정. 모든 저장소는 canonical `entity_id` 를 공유한다.

온도 모델 [목표]: COLD(전 유니버스 저비용 스냅샷) → WARM(스캔 통과) → HOT(후보·보유·주문 대기) → ON-DEMAND HOT(대시보드 검색, TTL 후 하향).
표면·스캐너·트레이더는 provider 를 직접 부르지 않고 Orchestrator(예산·TTL·재시도·우선순위 중앙) 를 경유하고, provider 선택은 Provider Registry(canonical field 별 primary/fallback/UNSUPPORTED, `STRATEGY.md` §9)를 따른다. 원칙: **저장은 전체, 계산은 필요한 것만, 화면은 보이는 것만.**

보존·아카이브 계약 [목표 — 대표님 2026-09-20 "한 달마다 과거 데이터는 수치 요약만 대시보드에 남기고 압축해 Google Drive 로 자동 전송"; 실측 = `data/observe` JSON 13GB, 크립토 데이터 ≈70GB]:
- 누적 원인은 언어가 아니라 **저장 정책**. 실측(2026-09-20 `du`, `data/observe` 13GB 구성): **SEC 벌크 인덱스의 세대(generation) 중복** — N-PORT sqlite 1.3GB×2 + zip 420MB, 13F 685MB×2, FTD 200MB×5 ≈ 5.7GB(이전 세대를 지우지 않음) · `dart_analysis_cache` 3.7GB(종목별 분석 캐시, TTL 없음) · `chart_series` 2.4GB(표시용 차트 캐시 = 파생, 재계산 가능) · `reject_records` 324MB · 후보·팩터·분석 ≈ 200MB. 즉 원본 시세가 아니라 **이전 세대 미삭제 + 캐시 무기한 보존**이 원인. 규칙: ① 벌크 인덱스는 **최신 세대 1 + 직전 1** 만 보존, 나머지 삭제 ② 보존 등급 3단 — 원본 진실(봉·체결·공시) = Parquet zstd 콜드 · 판단·주문·사람 개입 스냅샷(Decision Memory) = 영구·소형 · 파생·표면·분석 캐시 = TTL 후 삭제(재계산 가능) ③ 스냅샷 대신 이벤트·델타(전체는 세션 경계 1회) ④ 틱 원본 미보관(1초봉 + 결정 스냅샷만) ⑤ 저장소 텔레메트리(§8)로 주간 증가량·30/90/365일 예상. 크립토 실측 82GB = `auto_trade_runtime` 50GB · `replay` 24GB · `replay_archive` 8GB — 같은 유형(런타임 산출·리플레이 원본 무기한).
- **월간 아카이브 파이프라인**(월 경계, 무인): ⓐ 직전 월 원본·판정을 월 파티션 Parquet 로 컴팩션 ⓑ **월간 요약** 생성 — 수치 평균·분포(p10/p50/p90)·성과 지표(net R·승률·MDD·거래 수)·데이터 건수를 작은 요약 파일(`data/learning/monthly_summary/<YYYY-MM>.parquet`)로 → 대시보드 "과거 기록" 화면이 이것만 읽음 ⓒ 압축본 checksum·manifest·restore-test — **보관 성공 기준 = 업로드 완료가 아니라 복원 후 같은 판단을 재생할 수 있는가**(데이터 파일 + 전략 패키지·설정·거래일 달력·체결 모델·데이터 판본을 함께 식별) ⓓ **Google Drive 업로드**(archive adapter — 로컬 파일 우선, cloud 는 교체 가능; credential 은 대표님 승인 후 `env`) ⓔ 업로드 검증 뒤에만 로컬 원본 삭제, 최근 N개월(prior 3)은 로컬 보존 ⓕ 실패 시 삭제 없이 경고(Capability degradation). 크립토(`~/orca/crypto`)도 같은 계약을 적용한다(대표님 지정 시 그 프로젝트에서).

## 7. LLM

Ollama 는 어드바이저다. 허용 = 뉴스·이벤트 해석, 설명문, ADD veto, EXTEND 검토. 금지 = 최종 BUY/SELL, 스탑 무시, 리스크 override,
데이터 stale 상태 승인. 출력은 JSON 스키마 검증, 불법 액션은 무시하고 로그만 남긴다.

Semantic Intelligence 계약 [목표]: 입력 = 코드가 만든 compact packet(원문 전량 아님)의 배치 · 출력 = 엄격 스키마 + confidence + provenance,
변경분만 재분석 · timeout/빈 응답/invalid JSON = 결정론 경로 계속(**LLM 빈칸 ≠ 매매 중단**) · 선정·진입·사이징 import 0(`PLAN.md` BP-8) ·
리서치 라우팅(Research Gate, `research/mcp_research_poc`)은 CONTEXT_ONLY 로 후보를 지우거나 순위·사이징을 바꾸지 않는다.
Event Sentinel 의 LLM 출력은 명령이 아니라 **typed `EVENT_IMPACT_ASSESSMENT`**: `affected_symbols · affected_thesis_refs · impact_type · severity · confidence · evidence_refs · contradiction_to_thesis · requires_human_review · abstain_reason` — 그 다음 결정론 Scenario/PM 정책이 소비한다(예: earnings miss → "매도" 가 아니라 `thesis_growth=CONTRADICTED, severity=HIGH`; 단기 돌파와 장기 ACCUMULATE 가 같은 뉴스를 다르게 해석 가능).

## 8. 관측 [목표 — 현행 = `learning/gate_funnel.py`(`gate_funnel.v1`) · `data_completeness.v1` · 러너 diagnosis]

5축: funnel(Universe → F0~F3 → 후보 → WARM/HOT 수, 전략별 통과·탈락 사유) · perf(단계별 p50/p95) · data health(coverage·stale age·last good·
provider·fallback·PIT·**늦게 도착한 이벤트 비율·재처리 시간**) · API health(provider 별 요청·잔여·429·재시도·배치·캐시 적중) · trading health(포지션·open risk·
노출 클러스터·pending intent·unknown/reconcile·kill·**변화 감지 → 주문 결정까지 시간**). 여기에 SLA 3축(§2-b)과 저장소 증가량(실측 2026-09-20: `data/observe` 13GB = SEC 세대 중복 5.7GB·DART 캐시 3.7GB·차트 캐시 2.4GB, §6).
**의미 단위 지표(지연보다 먼저)**: `decision_age_ms · evidence_age_ms · scenario_revision_age · candidate_churn_rate · family_flip_rate · unknown_rate_by_capability · capital_denial_reason 분포 · strategy_hit→candidate→entry funnel · reconciliation_lag · semantic_fingerprint drift` — 빠른데 틀린 시스템보다 느려도 어디서 틀렸는지 보이는 시스템이 먼저다.
**Event sourcing = 모든 틱이 아니라 모든 결정 전이 저장**: durable 대상 = `CandidateCreated · ScenarioRevised · CapitalReserved · EntryIntent · OrderSubmitted · FillObserved · PMIntent · PositionClosed · HumanOverride · CapabilityDegraded`. 상태는 이 이벤트 로그에서 재구성 가능해야 하며 대시보드 스냅샷은 캐시이지 authoritative history 가 아니다(§6 보존 계약과 동일). 목표 = "왜 스캔이 느렸나 · 왜 이 종목이 빠졌나 · 왜 이 데이터가 비었나"를
로그 탐정 없이 화면·기록으로 답한다(`PLAN.md` MEA-14).
