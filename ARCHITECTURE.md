# ARCHITECTURE — 한 페이지

> 코드가 1차 진실이다. 이 문서는 코드 대조 미러이며, 구조가 바뀌면 같은 커밋에서 갱신한다. 기준일 2026-09-19.
> 표기: `[코드]` = 현재 구현 · `[목표]` = Stock Market Brain 골격(대표님 설계, 작업장 `research/lab/GPT_FEEDBACK/GPT_GOAL/`, 미구현). 태그 없는 문장은 코드 사실이다.

## 1. 파이프라인

### 1-1. 목표 골격 — 4 동시 루프 + 거래 최단 경로 [목표]

Brain Core 하나(KR/US 를 관찰·연결·기억·가설·검증·행동)를 두고 자동매매·대시보드·지식그래프·리서치는 그 소비자다. 현행 11단은 아래 루프 안의 단계로 귀속되며 규칙·수치는 `STRATEGY.md` 그대로다.

```
DATA LOOP      Provider → Orchestrator → State(온도 COLD/WARM/HOT/ON-DEMAND · 판단 권한 5 + 수집 계기 2 · PIT 4시각)          ← 현행 데이터 수집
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
- 권한 분리: Graph·LLM·Scanner = 주문권 0(LLM 예외 1건 = AI 최종 선정 관문, 신규 진입 거부만 — §7) · Scenario/Entry/PM = intent 만 · Capital = 배치 · Execution = 브로커 유일 · Human = override + 원장 · 확률 모델 = authority 0 에서 승격(`STRATEGY.md` §11).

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
| Rust 감독 스택 | `stockctl.exe start` (예약작업 "STOCK Rust runner" → `C:/stock/bin/runner-start.cmd`, `C:/stock/deploy/stockctl.toml`) · 비정상 종료 복구 = `C:/stock/bin/stack-watchdog.ps1`(2분) | 자식 = `stock-runtime`(KR·US Shadow 판단·시나리오·관리) · `stock-execd`(집행·Shadow 장부) · `stock-surface`(read model) · `stock-stream`(KIS WS + REST 분봉 수집기) · `stock-broker-view`(아래 토스). 구 Python 데몬 마커(`stockbot.app.runner`·`stock_analysis_worker` 등)가 떠 있으면 기동 실패 | 수집기 = 시세 전용 `KIS_QUOTE_*`(계좌 필드 거부) · execd = Shadow 무키(`deploy.toml` `execd_has_broker_credentials=false`). **PAPER venue(대표님 2026-10-04, PLAN LIVE-13)** 가동 시 execd 만 `shadow_config` `[[paper]].env_file`(`KIS_PAPER_*`, 호스트 = 모의 서버 고정)로 모의 키를 가진다. 실전 `KIS_APP_*`·`KIS_QUOTE_*`·`*ENABLE_TRADING` 혼입·env 부재·형식 오류·격리 서비스 계정 없음·같은 계좌 중복 선언·주문 feature(`kis-paper-order`) 없는 빌드면 **그 venue 만 키를 올리지 않고 DISABLED + 사유 코드**(`paper_venue_status.json`·`PAPER_VENUE_STATUS`), Shadow 는 정상 가동. 키를 실제로 올린 venue 가 있을 때 `safety.rs` 자격증명 소유 계약 = **격리 서비스 계정 필수**(예외 없음) |
| 데스크 | `stock-surface serve` 127.0.0.1:9120 (`C:/stock/bin/desk-serve.cmd`, 감독 밖 별도 사본) | Rust read model·저장소 직독 표시 | 무키 |
| Python 데이터 잡 | Windows 예약작업 → `C:/stock/bin/data-job.cmd`(`scripts/ops/data_jobs/*.py`) · `ingest-daily.cmd`(`scripts/ops/ingest_daily.py`) · `py-module.cmd`(`stockbot_io.jobs.*`·`scripts.ops.backfill_*`) — 인터프리터 `C:/stock/venv-desk` | one-shot 수집·분석·표시 산출(US 후보 export 포함 — 매수 신호 아님). 잡마다 파일 락·로그, 퇴역 모듈이 로드되면 exit 5 | 거래 이름을 뺀 producer 설정(`_common.producer_settings`) — 시세 전용·provider 키만 |
| 토스 계좌 조회 | `stock-broker-view.exe` (crate `rust/stock-broker-view`, `stockctl` `[broker_view]` 감독) | 계좌·보유·주문가능현금·주문 **이력** GET 전용 → `data/state/toss_account.sqlite`(스냅샷·영수증·시도·주문·진입 리뷰·일별 P&L·STR-1 자본/입출금). 후속(진입 리뷰+분석 job·표본·자본·매수점수 동결)도 같은 프로세스 — 주문 경로·KIS·표면 writer 없음. 데스크 계좌 화면은 이 저장소를 읽기 전용으로 읽는다 | 토스 전용 read-only env(정확히 `TOSS_CLIENT_ID`·`TOSS_CLIENT_SECRET`) — **유일한 토스 키 보유 프로세스** |
| EOD 배치 | `scripts/run_*.py` | 다이제스트·판정·코호트·보존 — 현재 Windows 예약 없음(수동) | 읽기 위주 |

구 Python 러너·루프·US 주문/섀도 러너·분석 워커·데스크 런처(`stock_desk.py`·`restart_bot`)·discord 표면·토스 폴러/소비자·KIS 차트 스트림은 삭제됐다(STR-25 S1). 이름은 `stockbot/shared/legacy_retirement.py` `RETIRED_MODULES` 에 남아 컷오버 뒤 import 가 거부된다.
러너 수명은 `stockctl`(운영자·예약작업)이 소유한다. 데스크 기동은 러너를 켜지 않는다.
데스크는 provider 를 직접 부르지 않는다(read model·저장소 직독). [목표: 임의 종목 검색은 ON-DEMAND HOT — Orchestrator 경유 refresh → 임시 HOT → TTL 후 하향]

**목표 프로세스 모델 [IN-0011 · 대표님 승인 2026-09-20]** — 상시 프로세스는 Rust 3개로 최소화하고 Python 장기 daemon 은 없앤다.

| 프로세스 | 소유 | 비고 |
|---|---|---|
| `stock-runtime.exe` (Rust) | Session Engine · DATA/SCANNER/POSITION 루프 · capital/safety · 우선순위 스케줄러 · event bus · replay hook · 관측 | `OrderIntent` 만 생성, 주문 능력 0 |
| `stock-execd.exe` (Rust) | **broker credential 단독 소유** · submit/cancel/replace · idempotency · reconcile · partial fill · 집행 안전 재검증 | 메모리보다 권한 격리가 목적이라 별도 프로세스 |
| `stock-surface.exe` (Rust/Axum) | HUMAN read model/API · Svelte 자산 서빙 · Arrow WS 델타 · `HumanCommand` durable intake | 구 FastAPI 대시보드(9101)·`surface_export` JSON 스냅샷은 퇴역·삭제(STR-25) — Python 은 `desk_sections` 수집 작업만 |
| Python job (one-shot) | provider ingestion·ETL·enrichment·연구·semantic 해석 | `spawn → 필요한 provider 만 load → Arrow/Parquet 출력 → manifest → exit`. 장기 daemon 없음 |
| `stock-broker-view.exe` (Rust) | 토스 read-only 조회·동기화 | 토스 키 단독 보유 |

- 프로세스 간 계약: 소형(`OrderIntent · FillEvent · PositionEvent · HumanCommand · Heartbeat · StateTransition`) = **Protobuf + 로컬 Named Pipe** · 대량(피처 배치·봉·시장 맵) = **Arrow RecordBatch / Arrow IPC**. Redis·Kafka·NATS 는 v1 에 넣지 않는다.
- 구 Python 경로와 신 Rust 경로를 장기간 병렬 상주시키지 않는다 — slice acceptance 통과 즉시 구 daemon·경로를 완전 종료(S8 G→H). Telegram 은 Python 알림 sink(owner 요청 잡)로 남는다 — core import 0.

### 2-b. 런타임 모델 [목표 — 현행 Rust 러너의 스케줄은 `rust/stock-host` composition 소유]

- Session Engine(KRX·NXT·US)이 거래 가능 상태를 소유한다. 고정 시각(KR 07:00 · US 21:00 · 일요일 10:00, `STRATEGY.md` §12)은 세션 프로파일의 체크포인트이지 로직 상수가 아니다.
- 작업 모드 4종: FULL(스캔 범위 reconciliation) · DELTA(변경 심볼·피처만) · EVENT(사건이 의존 대상을 깨움) · STREAM(포지션·진입 임계 대상 상시 관찰).
- 우선순위 P0 SAFETY → P1 EXECUTION_ENTRY → P2 POSITION_CRITICAL → P3 MARKET_DELTA → P4 FULL_SCAN → P5 RESEARCH. 긴 저순위 작업은 chunk·선점 가능. CPU·네트워크·provider 예산·브로커·LLM 은 독립 자원 풀.
- SLA 3축: THROUGHPUT(전 유니버스 처리) · REACTION(변화 → 후보 재평가) · POSITION(포지션 변화 → intent, 풀스캔보다 우선). 숫자는 벤치마크 뒤 확정.
- **언어·소유권 확정(IN-0011 · 대표님 승인 2026-09-20)**: production trading semantics 의 단일 소유자 = **Rust**(runtime core · Strategy Package compiler/runtime · scanner/structure/feature 핵심 계산 · scenario/entry/capital/safety/position · execution FSM/KIS 주문 · replay/backtest). **Python 3.12** = 외부 provider/ETL · 연구/통계/보고서 · 뉴스·공시·LLM semantic 해석 · Toss read-only thin adapter. **TypeScript + Svelte 5** = 데스크 UI, **Rust + Axum** = 대시보드 backend. 전략 source = **TOML**, 프로세스 간 소형 계약 = **Protocol Buffers**, 대량 표형 전송·저장 = **Arrow / Parquet**. 언어는 Rust·Python·TypeScript 셋으로 고정(SQL 은 DuckDB/DataFusion 질의 표현이지 runtime 언어 축이 아님). 라이브·shadow·replay·backtest 는 같은 Rust state transition/strategy semantics 를 쓰고, **같은 규칙을 Python 으로 재구현하지 않는다** — Rust `stock-core` 라이브러리 하나를 `stock-runtime`·`stock-replay` 가 직접 링크하고 `stock-py`(PyO3/maturin, `stockcore` wheel)로 Python 연구자에게 노출(`compute_structure()`·`evaluate_strategy()`·`replay()`). 대형 배열 경계는 PyArrow/Arrow buffer 호환 우선, zero-copy 는 같은 프로세스·호환 buffer 일 때만 그렇게 부른다. 접점 = Strategy Package(시나리오 좌표 6축 + 관리 프로파일 + 사이징 입력 + PIT 4시각 `occurred/available/ingested/decision`) 직렬화. 수치 표현 계약: 가격·수량·금액 = 정수 틱/고정소수점, 확률·통계 = f64(현행 DDOL-X `lib.rs` 는 f64 만 — 대조 항목). 영속 = Parquet(ZSTD, 파티션 = `market/tf/date`(+intraday `bucket=NN` 해시 버킷) — symbol 디렉터리 없음, instrument_id 는 컬럼 + row-group 통계로 거른다; 8,500 종목 × 거래일 tiny-file 재발 방지) · mutable 운영 상태 = SQLite WAL single-writer(§6) · Lance 는 §6 knowledge 전용 후보(DDOL-X E-M-U1 벤치마크는 형식 확정이 아니라 경계별 copy/allocation 측정용).
- **성능 우선 원칙(대표님 2026-09-20)**: 간편·편리함을 이유로 성능을 죽이는 선택은 금지. 더 좋은 언어·도구가 나오면 수용하고 복잡성은 회피 대상이 아니라 관리 대상이다. 단 도구 채택 근거는 profiling·벤치마크 수치이며, 아래 표의 v1 제외 항목(⑦·⑩·Pixi·Redis/Kafka/NATS)은 그 근거가 생길 때 해제한다.
- **도구 확정(IN-0011 · 대표님 승인 2026-09-20)** — Rust: 2024 edition·toolchain pin·`Cargo.lock` 고정 · Tokio · Serde · Prost · Arrow/Parquet · DataFusion · PyO3+maturin · Axum · Reqwest · tokio-tungstenite · rusqlite · tracing. Python: 3.12 + uv · PyArrow · Polars · DuckDB · Pydantic · httpx · pytest/ruff/mypy · `stockcore` wheel(maturin) · pandas 는 legacy/provider 호환에만(신규 core 계산 금지). UI: TypeScript · Svelte 5 · deck.gl · Lightweight Charts · Arrow IPC · DuckDB-WASM · Web Worker · OPFS(v1 시장맵은 deck.gl 하나, Pixi 병행 없음). **역할을 섞지 않는다**: Arrow = in-memory canonical columnar · Arrow IPC = 프로세스/브라우저 대량 전송 · Parquet = immutable/append 이력 · SQLite WAL = mutable runtime 상태(주문·포지션·idempotency) · DataFusion = Rust 운영 질의 · DuckDB = 연구/ad-hoc SQL · Polars = Python 연구/ETL dataframe · PyO3 = Rust canonical engine 호출 binding. Rust workspace = `rust/{{stock-domain, stock-data, stock-strategy, stock-position, stock-execution, stock-replay, stock-runtime, stock-py, stock-surface}}`(stock-position 안에 capital/safety/PM/portfolio 하위 모듈 허용, 과도한 crate 분할 금지).
- 모든 판단은 `decision_at` 당시 상태로 재구성·재실행 가능해야 한다(replay 계약). Backtest/Shadow/Live 는 같은 판단 경로를 쓰고 미래 outcome 은 당시 입력과 분리한다.
- **계층별 도구 배치(세부 구현 기준, 대표님 2026-09-20 확정 — GPT/DDOL-X 배치안, 조사 = DDOL-X `ENVIRONMENT_CANDIDATES_2026-09-19`)**. 판단 기준 = 계산 두 종류: **열 단위 일괄 계산**(지표·라벨·집계·스크리닝) → 열 지향 엔진 / **경로 의존 계산**(lifecycle·체결 순서·쿨다운·kill) → Rust 네이티브 루프. "전부 Rust" 도 "전부 DuckDB" 도 아님.

| 층 | 도구 | 하는 일 | 주의 |
|---|---|---|---|
| ① 원본 저장 | Parquet(ZSTD) — mutable 운영 상태는 SQLite WAL(§6) | 일봉·5분봉·체결·판정 스냅샷. 1차 대상 = 일봉 원장 1.2GB + `observe` 캐시류(§6 실측: 세대 중복·캐시가 대부분이라 형식 전환보다 삭제 정책이 먼저) | 아래 모든 엔진이 같은 파일을 읽는다 |
| ② 언어 간 교환 | Arrow(pyarrow ↔ arrow-rs) | Python 연구·ML ↔ Rust 엔진 ↔ 크립토 봇 복사 없이 공유 | |
| ③ 연구·분석 SQL | DuckDB | 매매 로그·백테스트 분석, 8,500 단면 스크리닝, ASOF JOIN 으로 PIT 공시·재무 결합 | 기동 ≈1.3s → **라이브 경로 제외**. C++ 코어 = HYBRID |
| ④ Rust 안의 질의 | DataFusion | 라이브 런타임 안 유니버스 필터·집계(스캐너) | Rust 단일 환경(P0) 호환 |
| ⑤ 피처·라벨 | Polars | 지표·triple-barrier 라벨·ML 학습 테이블 | 희소 집계는 정렬 배열·bincount 가 더 빠름(DDOL-X T004) |
| ⑥ 경로 의존 실행 | **Rust**(직접 작성) | 전략 VM·체결 시뮬레이터·라이브 상태 갱신·상태 조건부 확률 단일 조회 | M-001 parity 로 검증된 엔진만 |
| ⑦ 증분 유지 | Feldera / Differential Dataflow(비교군), Salsa(의존성 memo) — **v1 제외**(IN-0011 §14, profiling 이 필요성을 증명한 뒤) | 8,500 롤링 지표·스크리닝 뷰를 새 봉마다 변화분만 갱신 | 매매 의미가 들어가는 부분만 직접 구현 |
| ⑧ 셋업 검출 | CEP 패턴(NFA, 개념만) | 돌파→리테스트→진입 순서 패턴 | 검출기 층만, 체결은 ⑥ |
| ⑨ 텍스트·벡터 | LanceDB | 공시·뉴스·리포트 임베딩+원문 한 테이블, "무엇이 바뀌었나" 검색 | 임베디드, 서버 없음. Knowledge/HUMAN 전용 — scanner·trading authority 0, 필요할 때만 실행 |
| ⑩ 대량 배치 | wgpu → CUDA — **v1 제외**(IN-0011 §14) | 파라미터 스윕·몬테카를로 낙폭·8,500×8,500 지연 상관 | profiling 이 필요성을 증명한 뒤. DDOL-X M 환경 연구(RTX 5070 Ti·nvcc)는 그 벤치마크 근거 확보용으로 범위 한정 |
| ⑪ 대시보드 | Arrow IPC + DuckDB-WASM | 8,500 필터·드릴다운을 브라우저에서 | §2-c |

기각: Spark·Flink·ClickHouse·Julia·C++·RisingWave(규모 ≈1GB·단일 환경 원칙). 흐름 = `원천 → Parquet① ─┬→ DuckDB③ → DuckDB-WASM⑪ / ├→ Polars⑤ → ML / └→ Arrow② → Rust VM⑥ ← 증분⑦·CEP⑧` · `공시·뉴스 → LanceDB⑨ → 변화 감지 → 영향 종목만 ⑥ 재계산` · `스윕·몬테카를로 → ⑩`.
  도구가 늘수록 **계산 의미의 정본은 하나**: 피처 정의(결손 처리·최소 관측 수·세션 경계·봉 종료 시각·가격 조정 기준·반올림)와 전략 규칙은 `STRATEGY.md`·전략 패키지가 소유하고 canonical 구현은 Rust `stock-core` 하나다 — Polars·DuckDB·DataFusion 은 `stockcore`(PyO3) 출력을 소비하거나 연구 전용 재계산(fixture parity 필수, 매매 authority 0)만 하고 같은 규칙을 다시 구현하지 않는다(IN-0011 §1-8). 엔진 간 일치는 사람이 계산한 작은 사례로 검증하며 "여러 엔진을 연결했다"를 일관성 증거로 쓰지 않는다. Arrow "복사 없이 공유"의 범위 = **같은 프로세스 안**(C Data Interface); 프로세스 간·브라우저는 IPC/Flight 로 전달하고 IPC zero-copy 도 source·alignment·압축·endian 조건에 따라 copy/allocation 이 생긴다 — "Arrow 니까 zero-copy" 단정 금지. 벤치마크는 `in-process C Data Interface / mmap IPC / IPC stream / compressed IPC / Python↔Rust 경계` 로 나눠 copy bytes·allocation 수·지연을 각각 측정(DDOL-X E-M-U1 부속). 실행 엔진은 하나(`STRATEGY.md` §3-5 전략 패키지 계약)이고 백테스트·섀도우·실전은 사건 입구·시간 진행·집행 어댑터·체결 생성자만 바꾼다.
- **STREAM 모드 = HOT 스트림(1초봉·호가)**(대표님 2026-09-19): 기반 = Rust 수집기 `stock-stream`(`rust/stock-stream`, stockctl `[collector]` — KIS WebSocket 체결 + REST 분봉, `--quotes` 최우선 호가). 추가 = ① `LiveChartBook` 1초 버킷 ② 호가 스트림 `H0STASP0` ③ 구독 대상 = **HOT 심볼만**(후보 대기·보유, 세션당 구독 한도는 KIS 문서로 확인 후 숫자 기재 — 전 유니버스 금지) ④ 소비 4곳 = 트리거 터치 확인(entry watcher) · 호가 기반 지정가 배치·체결 확인(execution) · 선제손절 연속 관측·stale 초 단위·VI(position/risk) · Anomaly Radar ⑤ 데스크 v2 실시간 맥동·차트 델타·호가창도 같은 스트림(수집 1회, 소비 다수) ⑥ 틱 원장은 보관하지 않고 **1초봉 Parquet 압축**만(`data/observe` JSON 13GB 재발 방지, PIT = 프레임 시각) + **초당 최우선 호가**(`quotes.v1`: 그 초의 마지막 bid1/ask1·잔량, 변화 없는 초는 행 없음, 교차·빈 호가는 표시 행 — 러너 `LakeQuotes` 가 진입 호가로 읽음) — 단 **결정 스냅샷 최소 보존 계약**: 주문·보호 판단(지정가 배치·선제손절·VI·stale)이 참조한 호가·체결 프레임(시각·순서 번호·bid/ask/size)과 결정 결과를 그 판단 이벤트에 각인해 원장에 남긴다(Decision Memory, 전량 틱과 별개 — 재현은 이 스냅샷으로). 단 이것만 저장하면 새 전략의 평가 표본이 기존 전략의 HOT 선택에 종속되므로(아스트라 ⑦) ⑦ **전 유니버스 공통 저비용 기준 데이터**(완료 일봉·분봉)는 항상 보존 · 정밀 검증할 후보 전략은 미리 등록해 필요한 데이터를 전향 수집 · 일부 관측 대상은 기존 전략 선택과 독립으로 뽑아 선택 편향을 측정. **판단 주기는 봉·구조 그대로(§7-1 W2-1 사고: 분봉 노이즈로 +87초 스톱 이동) — 스트림은 집행·보호 정밀도에만.** 코인은 거래소 WS 가 무료·무제한이라 같은 계약을 `~/orca/crypto` 에서 먼저 적용할 수 있다(대표님 지정 시).
- **지도 스윕 = 별도 표시 계층(REST, 러너 미사용)**(정민님 2026-10-12 15:0x ①②, `docs/research/2026-10-12-briefing-split-atlas-memo.md` §9–10): 위 '구독 대상 = HOT 심볼만'은 **WS 구독 슬롯**의 규칙이고, 이 계층은 슬롯을 쓰지 않는다. `stock-surface`(atlas)가 `sweep_demand.v1.json`(10분 리스)으로 종목·업종코드를 고르고 → `stock-stream` `live::sweep` 이 정규장 동안 KIS REST(자기 페이서 ≤ 3/s, 조용한 창, `EGW00201` 반감)로 국장 지도 전 종목(30종목/콜, 60 s)·KIS 업종지수(분야 코드, 60 s)·미장 시총 상위 240 + SPDR 섹터 ETF(90 s)를 물어 → `live_sweep.v1.sqlite`(표시용 캐시, PIT 주장 없음, lake 아님) → `stock-surface` 가 `ui.atlas_intraday.v1` 로 낸다. 러너·전략·리스크는 이 파일을 읽지 않는다.

### 2-c. 데스크 v2 — 시장 맵 캔버스 [목표 — 대표님 2026-09-19, PLAN S6]

**현행**: 지도는 Rust 데스크(`ui/desk/` Svelte 5 + TS, `stock-surface` 가 서빙)의 지도·자료실 페이지(`/api/v1/atlas/*`)다. 구 FastAPI `/v2`(`stockbot/surface/dashboard/v2/` 단일 HTML 번들 + `/api/v2/map` `market_map_reader.py`)는 그 페이지가 흡수한 뒤(`plan/UI.md` 단계 7) 구 데스크(9101)와 함께 삭제됐다(STR-25). 아래 표의 Parquet·DuckDB-WASM·Arrow WS·예측 밴드·오프라인 레이아웃은 목표다.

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
| 서빙 | 정적 SPA + 파일 + WS 엔드포인트 | `stock-surface`(Rust/Axum, S8 F)가 Parquet 스냅샷·Arrow WS 델타를 낸다. 그 전 현행 FastAPI 는 정적 번들 서빙만(델타 생산 없음, JSON 스냅샷 리더는 퇴역) — 화면은 무변경 |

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
  entry/ · position/ · risk/     활성화·watcher·사다리 · 관리·스탑·피라미딩 · 판정 입력 모델·포트폴리오 게이트(이관 전 커널, 매매 권한 0)
  portfolio/                     자본곡선(측정)·토스 계좌 원장 판독
  learning/ · analysis/          저널·귀속·측정·리플레이 · 종목분석·데스크 생산자·LLM 해석
  surface/{desk_sections,telegram}  데스크 수집기(Rust 데스크가 읽는 관측 저장소)·owner 요청 원장·알림 sink
  app/           측정 재현 스캔 조립·세션 시계(US 표시 스캔은 S4 삭제 — 미장 후보 = 러너 발굴)
rust/{stock-domain,stock-py}   [S8 A 현행] 계약 crate(타입·enum·FSM 전이표·Arrow 스키마·lake 파티션·SQLite DDL+lease·Protobuf IPC·ABI/fingerprint/package hash, 40 항목 + 정본 문장 추적행렬 `strategies/schema/contract_trace.v1.json`) + PyO3 바인딩 `stockcore` — `rust/README.md`
strategies/schema/             [S8 A 현행] semantic_abi.v1.json(계약 52 = IMPLEMENTED 40 + 목표 12) · strategy_package.v1.json(strategy.toml JSON Schema 2020-12)
  ▲ data/{state,ledger,learning,observe,inbox}  경로 SSOT = stockbot/shared/paths.py
```
**목표 저장소 형태 [IN-0011 · 대표님 승인 2026-09-20 — 전역 `PROJECT_LAYOUT.md` §1 "코드 패키지 = 언어별 1개" 로 개정]**

```
Cargo.toml · rust/            Rust workspace(§2-b 도구 확정)
python/stockbot_io/           providers · semantic · integrations (provider ETL·LLM 해석·Toss thin)
python/stockbot_research/     experiments · statistics · reports (DuckDB + Polars + stockcore)
strategies/{schema,packages}  strategy.toml 원본 + 컴파일 산출물(`STRATEGY.md` §3-5)
ui/desk/                      Svelte 5 데스크(구 `stockbot/surface/dashboard/v2` 흡수 — 구 경로 삭제)
data/{lake,state,decisions,outcomes,strategy_registry,knowledge,archive}   §6 목표 레이아웃
tests/
```

현행 `stockbot/` 은 이관 source/reference 로 유지하고 slice acceptance(S8)를 통과한 부분부터 구 경로를 retire 한다. `.claude/`·`aibrain/`·`research/` 는 development/control-plane 이며 production 프로세스가 읽거나 import 하지 않는다. broker write authority 는 `stock-execd` 하나.

**현행 패키지 → 4루프 이관표 [IN-0011 · 대표님 승인 2026-09-20 §7~§11]**

| 현행 | 새 소속 | 처리 |
|---|---|---|
| `shared` | 공통 domain | contracts → `rust/stock-domain`(cross-process 계약만 `.proto`, Python 은 generated protobuf 또는 PyO3 type) · quant(등급·사이저·리스크 지표·슬리피지·귀속·limit reaper·setup geometry·numeric guard) → Rust + PyO3 · KIS(auth·transport·rate limiter·주문 파싱·휴일·세션) → Rust, parity 뒤 Python KIS 퇴역 · `atomic_json` = legacy importer 전용(신규 runtime 상태 저장 금지) |
| `market_data` | DATA | bar_integrity·data_quality·resample·daily_indicators·regime·breadth·sector_rs·factor·event-window 시간 로직·KIS 라이브 스트림·1s→1m 집계 → Rust · 텍스트/뉴스 테마·semantic → Python CONTEXT 생산자 |
| `markets/{kr,us}` | DATA | calendar·session·market-clock·tick·cost·eligibility·KIS 라이브·broker contract → Rust · DART/KRX/ECOS/관세청/Naver/SEC/EDGAR/Treasury/연준 H.10/EIA/Census/Finnhub/AlphaVantage provider(FRED·yfinance·AAII 는 약관 퇴출, FINRA 는 수집 정지 — `docs/research/2026-10-18-source-terms-addendum.md`) → Python(raw → normalize → Arrow schema → Parquet 까지, 판단 권한 0) |
| `structure` | SCANNER | 전부 Rust pure kernel |
| `strategies` | SCANNER | matrix·engine_registry·entry_gate·catalog·ranking·`us_*` 공통 semantics → Rust Package Runtime. KR/US 전략 코드 복제 금지 — `MarketId` 와 market adapter 만 다르고 엔진은 하나 |
| `scenario` | SCANNER | template·matcher·queue·intake·trade_plan·invalidation·rescenario·rescue → Rust · 자연어 thesis 저장/해석 → HUMAN/Python(Rust 는 구조화된 `ThesisImpact` 만 수신) |
| `entry` | SCANNER→POSITION | activation·conditions·conviction·bands·retest·loose_entry·tranche·wait·watch·confirm → Rust(정의는 Package, 충족 시점·상태는 runtime 소유) · `loose_entry` Python 삭제(STR-25 정리 2026-10-04 — Rust `swing_ladder`) |
| `risk` | POSITION/SAFETY | HARD_GATE·stale·capital availability·concentration·liquidity·account validity·kill·trading arm → Rust · 권한이 제거된 daily-loss auto-stop·DD/loss-streak 곱수·market-band throttle 은 차단에서 빼고 표시·측정만(STR-22) |
| `execution` | EXECUTION | order_state_machine·reconcile·ownership·fill·churn·broker·shadow → Rust `stock-execd`(broker write authority 유일) · Python 패키지 삭제 완료(STR-25) |
| `position` | POSITION | position_manager(삭제 2026-10-03)·stop·TP·chandelier·time_stop·dynamic_manage·rescenario(삭제)·pattern_reeval·trail_defer → Rust(TP·time_stop·trail_defer Python 삭제 2026-10-04 · ⑥.5 피라미딩·`exit_forecast` Rust 이식 2026-10-04, `stop_manager` 삭제 · lean 레버/TP 변조는 `STRATEGY.md` §7-1 고정값과 충돌해 미이식·대표님 결정 대기 · ⑥.6 재시나리오는 명세 미정의 NOT_READY). 계약 = `이전 상태 + 이벤트 + 알 수 있던 데이터 → 다음 상태 + action intent + reason` · 뉴스 무효화 = Python semantic 이 evidence/confidence/ThesisImpact, Rust 결정론 정책이 HOLD/ADD/REDUCE/EXIT(LLM 직접 authority 0) |
| `portfolio` | POSITION/CAPITAL | capital accounting·rebalance·cash ledger·regime plan·core book → Rust(KR/US `CapitalAccount` 완전 독립) · 외부 annotation·리포트 helper → Python |
| `learning` | VALIDATION | backtest 실행·full-chain replay·manage resim·fill simulator·공유자본 시뮬·path metrics → Rust · cross-validation·multiple-testing·IC·overfitting·cohort·calibration·승격 리포트 → Python(DuckDB + Polars + stockcore) · 러너 후보 태그 edge = Rust `stock-analysis tag-edge`(두 층·BHY·정확 층화 검정 — legacy `reject_tracker`·`tag_verdict`·`tag_edge_report` 와 bit 단위 parity 후 그 패키지 삭제, STR-25 2026-10-04) |
| `analysis` | HUMAN/SEMANTIC | company·filing·news·macro·public-figure·knowledge·advisor·narrative·brief → Python 유지(출력 = facts/evidence/confidence/counter-case/thesis-impact/explanation, action authority 0) · `quote_poll`·`nominate_candidate`·`evaluate_scenarios_jobs`·`prepare_shadow_evaluations` 삭제(STR-25 S3, 2026-10-03 — 시세는 Rust `stock-stream`) |
| `surface` | HUMAN | 구 FastAPI 데스크(9101)·`surface_export`·요청 마커 삭제 완료(STR-25) → `stock-surface`(Axum) → Arrow WS 델타 → Svelte Web Worker → UI 상태 · `HumanCommand` durable-before-action · 남은 Python = `desk_sections` 수집 작업·owner 요청·Telegram event sink(core import 0) |
| `integrations/toss` | DATA/HUMAN | 삭제 — Rust `stock-broker-view` 로 이관(STR-25 S1) |
| `app` | orchestration | runner·observe·order·orchestrator·scheduler·scan runner·supervisor·US 러너 → Rust `stock-runtime` 대체·삭제 완료(STR-25 S1) · `shadow_lifecycle`·제어 요청·하트비트는 구 데스크 export 와 함께 삭제(S3) · `us_scan_runner`(US 표시 스캔)는 S4 삭제(미장 후보 = 러너 발굴, 시장 데이터는 `data_jobs/us_market_daily`) · 측정 재현이 쓰던 `scan_orchestrator`·`candidate_writer`·`historical_replay` 는 태그 edge 의 Rust 이관(`stock-analysis tag-edge`, STR-25 2026-10-04)으로 마지막 소비자가 사라져 삭제 |

- surface(데스크 수집기·Telegram sink) ↛ execution·risk·app.runtime(세션 시계 `idle_policy` 제외)·(삭제된) runner·scan_runner·scan_orchestration(무주문 능력, 직접·전이 모두). 삭제된 진입점·주문 경로·구 데스크가 되살아나면 `test_retired_python_entry_points_stay_deleted` 가 실패한다.
- 데스크(Rust `stock-surface`)는 원천 저장소를 읽기 전용으로 직독하고, 운영 명령은 `/api/v1/commands` durable intake 로만 들어간다. Python 요청 마커(`surface_requests`)·export 스냅샷(`surface_export`) 경로는 삭제됐다(STR-25).
- `stockbot.surface.telegram` 은 프로세스가 아니라 코어가 주입받는 알림 sink(durable-before-notify).
- `data/inbox/` 는 owner 가 넣은 원본(리포트 PDF)이라 봇이 지우지 않는다(처리 후 `processed/` 이동만).
- Single Writer [목표 — 현행은 패키지 경계만]: authoritative state 는 owner 하나만 쓴다. Candidate = Registry · Scenario = `scenario` 큐 · Capital = `portfolio` · Position = `position` store · Order/fill = `execution` 원장 · Human = Human Decision Ledger · Validation = `learning`. 다른 모듈은 event/intent 로 요청한다. 모든 변경은 actor·source·시각·revision 을 보존하고 UNKNOWN/MISSING/STALE 을 정상값으로 위장하지 않는다(datum 품질 어휘 = `STRATEGY.md` §9 6종, provider 불일치 = `CONFLICTED`).

## 4. KR / US

| | KR (`markets/kr` + 공통 단계) | US (`markets/us` + 공통 단계, `us_*` 모듈) |
|---|---|---|
| 세션 | 09:00~15:30 KST · 프리마켓 슬롯 06:30 | 22:30~05:00 KST(정규) · CLOSE→REGULAR 등록 |
| 시세·주문 계약 | KIS paper + 시세 전용 키 | 일봉 원장 = KIS 원가 재구축(T4.11 — yfinance 이관 행은 Yahoo 약관 금지로 대조 통과 전까지만) · 주문 계약 KIS 해외(미기동) |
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
   [목표: 계좌 완전 독립(§4)에 따라 교차 판독 폐지 — kill 상태는 계좌별 행으로 `state/runtime.sqlite`(§6, single writer = `stock-runtime`)가 소유하고 각 계좌 루프는 자기 행만 본다. 현행 kill 파일은 이관 전까지만, STR-2]
   [목표(정답지 v2): 차단은 HARD_GATE **17종**(정합성 6종 = 손절선 존재·데이터 신선도·중복 진입·유동성 하한·공시 하드블록·비상정지 + 운영 안전 11종,
   `STRATEGY.md` §5-1) 만. 손실 한도 성격 3종(A8 일손실·A9 누적 DD·A13 총위험)은 표시·경고로 강등, daily-loss auto-kill·DD/연패/상관 곱수 폐지(§8)]
3. 섀도우 진입 한도의 판정식·env 임계는 KR/US 공통이다(`risk/portfolio_gates.py` + `load_portfolio_risk_limits`).
   [코드 현행 = 합산 NAV(KRW·FX 환산 · `portfolio/capital_accounting.py`)를 US 등록 게이트만 분모로 소비, 환율 미확보 시 US 보류]
   [목표 = 시장별 계좌 자본을 분모로, 합산·FX 경로 삭제 — `PLAN.md` STR-2]
4. 리스크 단일 초크포인트 `stockbot/risk/risk_engine.py` 의 `RiskEngine.evaluate`.
5. 발주 유일 지점 = Rust `stock-execd`(브로커 자격증명 단독 소유). Python 주문 클라이언트는 삭제됐다(STR-25 S1). 토스는 `stock-broker-view` 조회 전용(주문 endpoint 0).
   KIS 해외(US) 종목 표기: KIS 는 클래스 주식을 `/` 로 적는다(`BRK/B` — 2026-10-05 시세 실측, 마스터·lake·유니버스·러너의 id 는 `BRK.B`). KIS 로 **보내는** 것(실시간 키·REST `SYMB`·US 주문 본문 `PDNO`)은 `stock_provider::kis::symbols::to_kis_us`, KIS 가 **돌려준** 종목(시세 프레임 `SYMB`)은 `from_kis_us` 로 마스터 id 로 되돌린다(Python = `stockbot_io.providers.us.kis_symbols`, 같은 규칙). 현재 US 주문 응답·체결·잔고를 읽는 코드는 없다(Shadow, 주문 본문은 증거로만 렌더) — US 모의·실전 venue 를 만들 때 그 체결·잔고·미체결 판독은 반드시 `from_kis_us` 로 되돌려야 한다(그렇지 않으면 `BRK/B` 체결이 장부가 모르는 id 로 들어온다).
6. env 는 명시 경로 `load_env(path)` 만. 한 프로세스에 거래 가능 키 1종. 비밀 값은 어디에도 출력하지 않는다.
   모의투자(PAPER) 키 경계: 모의 계좌 키 파일(`env/kis-paper.env`)은 `stock-execd` 만 읽는다(러너·데스크·표면·수집기는 읽지 않는다) · 모의 키와 실전(prod) 키는 한 프로세스에 함께 두지 않는다 · 모의 키를 쥔 execd 는 별도 Windows 서비스 계정 없이 러너와 같은 사용자로 돈다(대표님 2026-10-05 "내 컴퓨터에서 자동매매 돌리는데 격리된 윈도우 계정이 왜 필요하냐" — `deploy.toml` `[deployment] paper_identity_exemption` 에 승인자·날짜로 기록, 모의 키에만 적용) · 실전 키는 격리 서비스 계정 요건(`isolated_service_identity`)을 그대로 두고 라이브 게이트에서 대표님이 정한다.
7. 원장 쓰기는 fsync → replace 락(`stockbot/shared/utils/atomic_json.py`), crash-only 복구.
8. Pending exposure: kill·일손실 발동 시 ACK 된 미체결 신규위험 주문도 노출이다 — resting BUY 전량 취소, 취소 확인 전 상태 전이 금지
   (Rust `stock-execution` 집행 FSM 소유, legacy shadow `ShadowBook.reap_open_entries_on_halt`).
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

**목표 레이아웃 [IN-0011 · 대표님 승인 2026-09-20 §12]** — tiny-file/JSON 스냅샷 폭증(실측 2026-09-20: `observe` 12.83GB/86,946 파일 · `us` 1.15GB/7,056 · `state` 0.47GB/26,373 · `ledger` 0.086GB/39,874)은 구조적 제거 대상.

```
data/lake/raw/ · lake/canonical/{bars,fundamentals,events,corporate_actions}/ · lake/features/     Parquet(ZSTD, 파티션 = intraday `market/tf/date[/bucket]` · D1 `market/tf/period=YYYY-MM` · W1 `period=YYYY`(E-5a) — `rust/stock-domain` lake 상수: writer row-group 상한 1,048,576행(실제 방출 단위 131,072 = heartbeat)·최소 파일 8MiB 는 **intraday 버킷 기준**(D1 월 파티션은 최대 0.34MiB·8,500 종목 외삽 2.7MiB 라 D1 에 적용 안 함)·intraday 기본 16버킷(HOT 40 종목엔 여유, ≈150~170 종목에 정합) — 실측 = `docs/research/2026-09-21-lake-partition-bench/`)
data/state/runtime.sqlite · execution.sqlite · human.sqlite        SQLite WAL, single writer = stock-runtime · stock-execd · stock-surface (runtime.sqlite `user_version` 2 = 기존 runtime 테이블 + Strategy Registry 5: `package_record`(불변)·`package_research_event`(append-only)·`deployment_set`·`deployment_member`(불변)·`active_pointer`(단일행 CAS) — `rust/stock-domain/migrations/registry.sql`, S8 C 2차 ②)
data/decisions/year=YYYY/month=MM/*.parquet · data/outcomes/…     판정·결과 이력
data/strategy_registry/<id>/<version>/ · data/knowledge/ · data/archive/legacy_json/
```

- `lake/features/features/` = 시장 범위 feature(`instrument_id` = `MKT:KR`·`MKT:US`, 파티션 `market=<M>/scope=MARKET/period=<ts_ns 의 UTC 달>`, `stock_domain::lake::market_features_partition`) — KIS·공공 원천(Treasury·연준 H.10·EIA) 수집 job 이 쓰고(CNN 은 약관 퇴출 — 54c3a6443, 저장 행은 latest·health 에서 뺌) 러너가 `MKT:<종목 시장>` 키로 읽는다. 행 규칙·추가만 허용 = `stock_domain::feature_rows`, 목록·시각 의미 = `plan/DAT.md` DAT-22. 종목 범위 feature(관측 전용, DAT-24) = `instrument_id` 가 symbol master 영구 id 이고 `feature_id` = `<set>__<이름>`, 파티션 `market=<M>/scope=INSTRUMENT/set=<set>/period=<ts_ns 의 UTC 달>`(`stock_domain::lake::instrument_features_partition`, 묶음 하나 = 수집기 하나).
- Parquet 대상 = OHLCV·1s 봉·피처·candidate/scenario/decision/outcome 이력·측정·provider 스냅샷·공개 이벤트 이력. SQLite WAL 대상 = open position·open order·capital reservation·pending buy·strategy-instance ownership·idempotency key·runtime heartbeat·human command·kill switch·execution reconcile·lease.
- 이관 = 기존 `observe` JSON/JSONL → converter → Parquet → row/schema/checksum 검증 → replay 표본 검증 → legacy read-only archive → 보존 기간 뒤 삭제. 새 runtime 은 migration 완료 후 `observe` JSON 을 쓰지 않는다. 경로 SSOT 는 현행 `stockbot/shared/paths.py` 에서 `rust/stock-domain` 으로 옮기되 두 곳에 동시에 두지 않는다. §6 보존·아카이브 계약(월간 요약·Drive)은 이 레이아웃 위에서 그대로.
- 전략 버전 교체 [코드 — `stockctl packages`, `rust/stock-host/src/packages.rs`]: 배포 집합은 전략마다 패키지 하나라서 옛 버전에 열린 후보나 lot 이 있으면 새 버전 활성이 거부된다. lot 은 진입 때 버전으로 끝까지 관리되므로(`STRATEGY.md` §3-5) 옛 버전을 신규 중단(NO_NEW)한 뒤 소진을 기다린다. 열린 lot·작업 중 주문이 없고 후보만 남았으면 운영자가 옛 버전의 열린 후보를 후보 수명주기 전이로 `SUPERSEDED` 종료하고 새 버전의 등록 패키지에 잇는다(`stockctl packages supersede`, 결정자·시각과 함께 `runtime.sqlite` 세대 17 `candidate_supersession`) — 새 버전은 후보를 이어받지 않고 자기 발견으로 다시 찾는다.

기억 5종 대응 [목표 — 위 목표 레이아웃 기준]: Live State = `state/*.sqlite` · Event = `lake/canonical/events` · Decision = `decisions/`(진입·관리 판정, Decision Memory 스냅샷 포함) ·
Outcome = `outcomes/` · Knowledge = `knowledge/`(테마·관계 taxonomy `theme_taxonomy.v1` = `business_relationship` 층, `STRATEGY.md` §3-6) + Graph 저장소(예정 — 섹터→종목 전파 맵 `empirical_transmission`, 두 층 분리, `PLAN.md` BP-10·DAT-15·DAT-18).
과거 판단을 사후 결과로 덮어쓰지 않는다. 벡터 저장소(공시·뉴스 semantic 검색)는 예정. 모든 저장소는 canonical `entity_id` 를 공유한다.

온도 모델 [목표] — 세 축을 섞지 않는다: **온도**(이 줄) · **작업 모드**(§2-b FULL/DELTA/EVENT/STREAM) · **수집 계기**(`STRATEGY.md` §9 SCHEDULED/EVENT). ON-DEMAND HOT 은 온도, STREAM 은 작업 모드다. COLD(전 유니버스 저비용 스냅샷) → WARM(스캔 통과) → HOT(보유·주문 대기·**진입 임계 근접 후보만** — 일반 후보는 WARM, IN-0011 §13) → ON-DEMAND HOT(대시보드 검색, TTL 후 하향).
표면·스캐너·트레이더는 provider 를 직접 부르지 않고 Orchestrator(예산·TTL·재시도·우선순위 중앙) 를 경유하고, provider 선택은 Provider Registry(canonical field 별 primary/fallback/UNSUPPORTED, `STRATEGY.md` §9)를 따른다. 원칙: **저장은 전체, 계산은 필요한 것만, 화면은 보이는 것만.**

보존·아카이브 계약 [목표 — 대표님 2026-09-20 "한 달마다 과거 데이터는 수치 요약만 대시보드에 남기고 압축해 Google Drive 로 자동 전송"; 실측 = `data/observe` JSON 13GB, 크립토 데이터 ≈70GB]:
- 누적 원인은 언어가 아니라 **저장 정책**. 실측(2026-09-20 `du`, `data/observe` 13GB 구성): **SEC 벌크 인덱스의 세대(generation) 중복** — N-PORT sqlite 1.3GB×2 + zip 420MB, 13F 685MB×2, FTD 200MB×5 ≈ 5.7GB(이전 세대를 지우지 않음) · `dart_analysis_cache` 3.7GB(종목별 분석 캐시, TTL 없음) · `chart_series` 2.4GB(표시용 차트 캐시 = 파생, 재계산 가능) · `reject_records` 324MB · 후보·팩터·분석 ≈ 200MB. 즉 원본 시세가 아니라 **이전 세대 미삭제 + 캐시 무기한 보존**이 원인. 규칙: ① 벌크 인덱스는 **최신 세대 1 + 직전 1** 만 보존, 나머지 삭제 ② 보존 등급 3단 — 원본 진실(봉·체결·공시) = Parquet zstd 콜드 · 판단·주문·사람 개입 스냅샷(Decision Memory) = 영구·소형 · 파생·표면·분석 캐시 = TTL 후 삭제(재계산 가능) ③ 스냅샷 대신 이벤트·델타(전체는 세션 경계 1회) ④ 틱 원본 미보관(1초봉 + 결정 스냅샷만) ⑤ 저장소 텔레메트리(§8)로 주간 증가량·30/90/365일 예상. 크립토 실측 82GB = `auto_trade_runtime` 50GB · `replay` 24GB · `replay_archive` 8GB — 같은 유형(런타임 산출·리플레이 원본 무기한).
- **월간 아카이브 파이프라인**(월 경계, 무인): ⓐ 직전 월 원본·판정을 월 파티션 Parquet 로 컴팩션 ⓑ **월간 요약** 생성 — 수치 평균·분포(p10/p50/p90)·성과 지표(net R·승률·MDD·거래 수)·데이터 건수를 작은 요약 파일(`data/learning/monthly_summary/<YYYY-MM>.parquet`)로 → 대시보드 "과거 기록" 화면이 이것만 읽음 ⓒ 압축본 checksum·manifest·restore-test — **보관 성공 기준 = 업로드 완료가 아니라 복원 후 같은 판단을 재생할 수 있는가**(데이터 파일 + 전략 패키지·설정·거래일 달력·체결 모델·데이터 판본을 함께 식별) ⓓ **Google Drive 업로드**(archive adapter — 로컬 파일 우선, cloud 는 교체 가능; credential 은 대표님 승인 후 `env`) ⓔ 업로드 검증 뒤에만 로컬 원본 삭제, 최근 N개월(prior 3)은 로컬 보존 ⓕ 실패 시 삭제 없이 경고(Capability degradation). 크립토(`~/orca/crypto`)도 같은 계약을 적용한다(대표님 지정 시 그 프로젝트에서).

## 7. LLM

Ollama 는 어드바이저다. **한 규칙**: LLM 의 권한은 보유 포지션 관리 축(`ManageContext` 해석 입력)에서의 ADD veto·EXTEND 검토 뿐이며, 선정·진입·사이징·최종 BUY/SELL·스탑·리스크·데이터 stale 승인에 대한 authority 는 0 이다(§0 권한 분리와 동일 문장, GPT-0011 ⓐ 드리프트 고정 2026-09-23). 출력은 JSON 스키마 검증, 불법 액션은 무시하고 로그만 남긴다.

**예외 1건 — AI 최종 선정(정민님 2026-11-01, `plan/DESK-1101.md` · `plan/impl/DESK-1101-RUN.md`)**: Claude(`stock-surface ai-select`, `stock-host/src/report/select`)가 장전에 종목 등급 S/A 후보를 검수해 `FINAL`·`WATCH`·`REJECT` 를 시장·세션 파일(`data/state/ai_selection/<M>-<세션>.json`, `stock_strategy::playbook::ai_selection`)에 쓰고, 러너 계획 단계가 종목 등급 관문 바로 뒤에서 `WATCH`·`REJECT` 의 **신규 진입만 거부**한다(`GATE_AI_NOT_FINAL`). 넓히기·사이징·주문·스탑·보호 청산·보유 관리 권한 0, 파일 없음·검수 없음·검사 실패·예산·마감 = 규칙대로(`AI_FALLBACK_RULE`, 빈칸 ≠ 매매 중단). 시나리오 수치 조정은 코드 레벨 메뉴 id 로만 제안·저장하고 러너는 원래 시나리오로 진입한다(2단계에서 공장 규칙 검증기를 지난 판본만 적용).

Semantic Intelligence 계약 [목표]: 입력 = 코드가 만든 compact packet(원문 전량 아님)의 배치 · 출력 = 엄격 스키마 + confidence + provenance,
변경분만 재분석 · timeout/빈 응답/invalid JSON = 결정론 경로 계속(**LLM 빈칸 ≠ 매매 중단**) · 선정·진입·사이징 import 0(`PLAN.md` BP-8 — 예외 = 위 AI 최종 선정 관문, 거부만) ·
리서치 라우팅(Research Gate, `research/mcp_research_poc`)은 CONTEXT_ONLY 로 후보를 지우거나 순위·사이징을 바꾸지 않는다.
Event Sentinel 의 LLM 출력은 명령이 아니라 **typed `EVENT_IMPACT_ASSESSMENT`**: `affected_symbols · affected_thesis_refs · impact_type · severity · confidence · evidence_refs · contradiction_to_thesis · requires_human_review · abstain_reason` — 그 다음 결정론 Scenario/PM 정책이 소비한다(예: earnings miss → "매도" 가 아니라 `thesis_growth=CONTRADICTED, severity=HIGH`; 단기 돌파와 장기 ACCUMULATE 가 같은 뉴스를 다르게 해석 가능).

## 8. 관측 [목표 — 현행 = `learning/gate_funnel.py`(`gate_funnel.v1`) · `data_completeness.v1` · 러너 diagnosis]

5축: funnel(Universe → F0~F3 → 후보 → WARM/HOT 수, 전략별 통과·탈락 사유) · perf(단계별 p50/p95) · data health(coverage·stale age·last good·
provider·fallback·PIT·**늦게 도착한 이벤트 비율·재처리 시간**) · API health(provider 별 요청·잔여·429·재시도·배치·캐시 적중) · trading health(포지션·open risk·
노출 클러스터·pending intent·unknown/reconcile·kill·**변화 감지 → 주문 결정까지 시간**). 여기에 SLA 3축(§2-b)과 저장소 증가량(실측 2026-09-20: `data/observe` 13GB = SEC 세대 중복 5.7GB·DART 캐시 3.7GB·차트 캐시 2.4GB, §6).
**의미 단위 지표(지연보다 먼저)**: `decision_age_ms · evidence_age_ms · scenario_revision_age · candidate_churn_rate · family_flip_rate · unknown_rate_by_capability · capital_denial_reason 분포 · strategy_hit→candidate→entry funnel · reconciliation_lag · semantic_fingerprint drift` — 빠른데 틀린 시스템보다 느려도 어디서 틀렸는지 보이는 시스템이 먼저다.
**Event sourcing = 모든 틱이 아니라 모든 결정 전이 저장**: durable 대상 = `CandidateCreated · ScenarioRevised · CapitalReserved · EntryIntent · OrderSubmitted · FillObserved · PMIntent · PositionClosed · HumanOverride · CapabilityDegraded`. 상태는 이 이벤트 로그에서 재구성 가능해야 하며 대시보드 스냅샷은 캐시이지 authoritative history 가 아니다(§6 보존 계약과 동일). 목표 = "왜 스캔이 느렸나 · 왜 이 종목이 빠졌나 · 왜 이 데이터가 비었나"를
로그 탐정 없이 화면·기록으로 답한다(`PLAN.md` MEA-14).
**후보 태그(측정 전용, `plan/MEA.md` MEA-5)**: 러너는 발견한 후보마다 그 종목 스크린이 결정한 태그를 한 번 기록하고(`candidate_tags.v1`), 결정은 그 기록을 읽지 않는다 — 추세 템플릿·추세 상태·RS/역행/섹터 리더십·일봉 엔진 태그·종가 강도·지지 confluence 수·검색식·후보 유형·트리거를 읽지 않는 등급 축 4·Family 를 있는 그대로(legacy `engine_votes` 와 같은 문자열), 판정 불가 태그는 따로 둔다. 저장 = `runtime.sqlite` 세대 15 `candidate_tag`(표시 발행기가 1분마다, 스크린 계산 시각 `screened_at_ns` ≥ 발견 시각, 발견 세션이 이미 지났으면 `SESSION_PASSED` 로 태그 없이). 측정 = `stock-analysis tag-edge`(태그별 forward 적중 두 층, 분석 lake `tag_edge_obs`·`tag_edge_stats`) — 이것이 legacy 스캔 `engine_votes` 기반 `tag_verdict` 를 대체했다(STR-25).
**러너 표시 사실(조회 전용, 데스크↔러너 감사 2026-10-04 §A)**: 러너는 §3-3 등급이 읽는 섹터 단면을 기준 세션·계산 시각과 함께 게시하고(`runner_sector_rs.v1`), 결정은 그 기록을 읽지 않는다 — 등급 장부가 그 세션에 쥔 단면 그대로(다시 계산한 다른 값이 아님), 기준 세션 = 시장 벤치마크의 최신 완료 일봉(벤치마크 봉이 없으면 장부가 마지막으로 쥔 단면 — `basis` 로 구분), 순위 섹터마다 등급이 읽는 값과 종목마다 러너가 본 섹터 또는 빠진 이유. 러너는 종목마다 공통 진실에 게시한 최신 STRUCTURE.ZONES 사실을 기록하고(`runner_structure_zone.v1`), 결정은 그 기록을 읽지 않는다 — 기준가·그 아래 가장 가까운 지지 존·역할과 사실의 시각. 러너는 세션마다 정한 X-1 하한(국장 세션 하나·미장 종목마다)을 세션·기준 시각·계산 시각과 함께 기록하고(`runner_session_floor.v1`), 결정은 그 기록을 읽지 않는다 — 그 세션 입력이 실은 하한 그대로(STRATEGY.md §5-1: 값·기준·읽은 세션, 또는 정하지 못한 이유), 기준 시각 = 그 세션 정규장 개장, 시장마다 최신 세션만. 저장 = `runtime.sqlite` 세대 17 `runner_sector_rs`·`runner_sector_member`·`runner_structure_zone`·`runner_session_floor`(표시 발행기가 1분마다, 바뀐 것이 있을 때만 스냅숏 교체; `runner_session_floor` 는 라이브 파일이 17 에 닿기 전 세대 17 에 제자리 추가). 데스크는 그 값을 기준 시각과 함께 투영하고, 표가 없거나 비면 NOT_READY 와 이유를 보인다.

## 9. 종결 게이트 PLATFORM-100 [목표 — IN-0013 대표님 승인 2026-09-20, `PLAN.md` §0-1 사다리]

플랫폼은 유한하게 끝난다. 아래가 전부 green 일 때만 **PLATFORM-100 = SHADOW_COMPLETE + LIVE_READY_DRY** 를 선언하고, 그 뒤에는 Strategy Package 를 꽂아 backtest → holdout → shadow → tuning → promotion 만 반복한다. 100 이후 연구·시각화 항목(`PLAN.md` `[R]`)은 플랫폼 미완성으로 집계하지 않는다.

### 9-1. SHADOW_COMPLETE (7 조건)
1. KR/US cold boot → data → scan → candidate → scenario → entry → capital → safety → shadow execution/fill → PM → exit → outcome/journal E2E 가 무인으로 돈다.
2. restart/resume 뒤 상태·자본·수량·strategy pin 이 복원된다.
3. 동일 Event Tape + 동일 ABI/seed → 동일 decision/intent hash(`STRATEGY.md` §11 replay_hash).
4. 구 Python trading path 의 신규 decision/write = 0(재부팅 뒤 구 daemon 자동 기동 = FAIL).
5. 새 전략은 core source 수정 없이 package compile/register 만으로 설치·비활성·버전업된다(Plug-and-Play 7) — 범위는 **Tier A**(기존 primitive 만). Tier B(새 feature/policy/provider)는 stable plugin ABI 로 extension module 추가(core orchestration diff 0), Tier C(새 execution/market/broker semantics)는 platform change(`plan/S8.md` C). 활성화·승격·rollback 은 ActiveSet revision 의 원자적 교체.
6. required capability 결손은 해당 전략만 `NOT_READY`, 무관한 전략·포지션은 계속 동작한다(Capability readiness: 활성 패키지 required 결손 0 + 공통 truth 결손 0 — 모든 연구 데이터 100% 가 아니다).
7. Human 표면에서 decision provenance·reason·data quality·package version 을 확인할 수 있다.

### 9-2. LIVE_READY_DRY
live broker write 는 잠겨 있되 auth/read/preflight/would-submit/reconcile/dry-run 까지 검증 완료. production 전환은 소스 변경이 아니라 config/approval 이벤트. LIVE 엔지니어링(`PLAN.md` LIVE-1~7·10·11)은 100 이전 dry-run 으로 끝내고, 100 이후에는 성과 표본(LIVE-8)과 대표님 승인·micro-live 사이즈(LIVE-9)만 남긴다.

### 9-3. E2E 골든 매트릭스 (사다리 90 — Backtest/Replay/Shadow/Live-Dry 에서 같은 semantic fingerprint, 허용된 adapter 차이만)
KR swing risk-based 정상 진입→부분체결→TP/stop · US swing 세션 종료/재개 · ACCUMULATE target-weight 12 tranche + deferred/reissue + remaining cap · duplicate event/order response · lost broker ack → UNKNOWN_RECOVERY → reconcile · pending order 중 restart · stale price 5/15/30분 · required provider missing vs optional missing · corporate action revision · Human override before/after entry · package upgrade while old position open · strategy disable while old position open · kill switch + resting BUY cancel + protective SELL continuity · data conflict primary/fallback(`CONFLICTED`) · no-trade/deny path. 운영 장애 축 = provider down/stale·중복·순서 역전·ack 유실·partial·lease takeover·SQLite lock·재접속·process crash·restore replay + 5일 soak.

### 9-4. 운영 완성 목록 (`PLAN.md` OPS-17, 100 전 명시적으로 닫는다)
Process Supervisor + child lease/heartbeat + orphan reaper · config/schema migration + rollback · secrets/credential 소유·회전 실패 동작 · disk quota/Parquet compaction/저용량 알람 · clock/timezone/calendar revision · provider rate-limit/backoff/circuit breaker · 기동 의존 순서 · graceful shutdown 이 pending order/capital reservation 을 깨지 않음 · backup/checksum/restore-test · observability retention/alert routing · RSS/CPU/IO/network 회귀 예산 · hidden manual step 0 runbook.

### 9-5. 종결 증거의 SSOT — `verify_platform_100` + ReleaseBundle (IN-0014 P0-1·P0-2, `plan/OPS.md` OPS-18·19)
PLATFORM-100 은 사람이 문서를 조합해 선언하지 않는다. `verify_repo`(전 단계 공통 검증 진입점, NOT_RUN ≠ PASS) 위에 `verify_platform_100` 이 gate 마다 PASS/FAIL/NOT_RUN + evidence path + artifact/version + timestamp 를 `platform_acceptance.v1.json` 으로 내고, green 일 때만 선언한다. Shadow soak·Live-Dry·승격은 같은 **ReleaseBundle**(commit/tree hash·`Cargo.lock`·toolchain·`uv.lock`·`pnpm-lock.yaml`·schema hash·Package set hash·binary/wheel/asset checksum)로 묶이며 rebuild 가 아니라 검증된 artifact 를 promote 한다. rollback = 이전 ReleaseBundle id. Semantic fingerprint(§3-5)는 의미 지문이고 ReleaseBundle 은 빌드 identity — 둘 다 원장에 각인한다.
