# Python 메모리 경로 인벤토리: Rust 전환 후보 (2026-10-13 23:30 KST)

정민님 지시(10-13 22:5x): "파이썬 섞여서 메모리 잡아먹는 거 안 나오게 러스트로 최대한 변환해".
조사는 읽기 전용으로 했다. 작업 실행·정지·변경은 하지 않았고 env 파일도 읽지 않았다. 기준 트리는 `s2a-stockbot` @ 700745f83이고, 브랜치에만 있는 코드는 따로 적었다.

## 상태 (2026-10-15, 8f — 리드 6e: 닫힌 항목은 닫은 커밋과 함께, 두 번호를 나란히)

§2 = 순위표 번호, §3 = 전환 후보 Top 10 번호. 커밋은 모두 `wk/33-tonight-base` 에 있다(빌드·설치 확인은 각 커밋 메시지대로 — 대부분 unbuilt).

| §2 | §3 | 항목 | 상태 | 닫은 커밋 · 담당 |
|---|---|---|---|---|
| #1 | #1 | company_analysis KR 의 M1 하루 파티션 전체 읽기 | **닫힘** | 8ad9c1630 (`stockcore.lake_read_bars_instrument`) |
| #1·#2 | #6 | company_analysis 생산자 → Rust 리포트 작업(US 1,055 MB 피크 원인 포함), analysis_requests 상주 Python 제거 | 피크 원인 **닫힘**, 생산자 이관 열림 | 8f: 원인 = 계획 단계의 현재 문서 전문 읽기(아래 §4) → `deep::states`·`stockcore.analysis_deep_states`(이 커밋) · 생산자 이관 열림 |
| #3 | #5 | desk_sections → Rust 데스크 수집 축 | **닫힘** | 63997f0dd · 31640db38 (Python 삭제) |
| #4·#5·#9 | #2 | bars 커밋(M1 US·KR, US D1 경로) | **닫힘** | 50d6aac18 (`bars_snapshot_commit`) · 3e3441ada (남은 호출자 전부) |
| #6·#12·#14 | #3 | features/rows 읽기·병합·커밋 한 번에 | **닫힘** | 68164c09d (features) · 2ab69f657 (rows) · 39d6d7527 (kernel-merged rows) |
| #7 | #4 | ingest_investor_flows 커밋 경로 | **닫힘** | 2ab69f657 (`rows_snapshot_commit`) |
| #8 | #7 | analysis_scores | 메모리 쪽 **닫힘**, 공식 이관 열림 | 84: b1a3d6186 · 30e3b95d3 · 704260eb0 · 1637b45eb (단계 1–4) · 8f: 45df85581 (7A) · **7B 열림(8f)**: 점수 공식 → `stock-analysis` |
| #9(벤치마크) | #8b | ingest_benchmarks `_committed_view` | **닫힘** | 55b808da1 (`bars_benchmark_view`) |
| #10 | #8a | analysis_universe | **닫힘** | 55b808da1 (`bars_instruments`) |
| #11 | #10 | core_screen US → Rust | **닫힘** | ddfbad7af |
| #13 | #8c | backfill_kr_values 키 집합 | **닫힘** | 55b808da1 (`lake_rows_key_set`) |
| #15 | (같이 정리) | owner_requests → 데스크 서버 | **닫힘** | c456e4d8e (84) |
| #16 | (같이 정리) | collector_standalone ×2 → Rust 감독자 | **닫힘** | adafd52f7 (`stock-standalone.exe`) |
| #17 | #9 | open_data us_nport → Rust N-PORT 파서 | **닫힘** | 8f: 8fdf21802 (파서·간선·분기 커밋) · fdcb632dc (실행·분기 이관·퇴역·래퍼 전환·Python 제공자 삭제) · 59106c580 · a674e07cb (기여·PIT 리더·백필) |
| #18 | — | data_completeness | **닫힘** | ce2e4913f |
| #19 | — | open_data us_fsds 외 | 열림(담당 없음) | 병합은 Rust, DictReader 스트리밍 — 실익 작음 |
| #20 | — | 작은 파티션 전체 읽기 잔여 | **닫힘**(수동 2건 제외) | 84: 3988d27a0 (`_open_commit` 도달 불가 Python 병합 경로 삭제 · `backfill_us_values` → `lake_rows_key_set`) · ba14a295a (`commit_break_verdicts` → `rows_snapshot_commit` `break_verdicts`) · 469d8107e (`migrate_events_layout` → `merge_snapshot_commit` `events_relayout` — `immutable_events` 는 키가 달라 r1 을 충돌로 거부해서 쓰지 않음) · 3286c24c2 (`commit_corporate_actions`·`commit_fact_check_actions` → `corporate_actions_snapshot_commit`, 원장 전 파티션 Arrow). 남은 dict 읽기 = 입력 자체: `commit_corporate_actions` 의 events 읽기(정규화기 입력) · `migrate_events_layout` 의 옛 파티션 읽기(이관 원본). 수동 `backfill_us_history.py:249`·`restate_tiingo_float32.py:141` 은 건너뜀(리드 6e 동의) — 각각 (종목, ts) 최신 revision 종가·price_scale>4 행을 고르는 새 필터 리더가 필요해 '몇 줄' 조건 밖, 둘 다 수동 일회성 |

8f 순서(리드 6e 10-15): 측정한 피크 순 — company_analysis US 와 N-PORT 의 피크를 먼저 재고 큰 쪽부터, 다음 7B(SEC16-B 산출물을 읽지 않으면 SEC16-B 앞), 다음 §2 #20.

## 0. 근거와 한계

| 근거 | 내용 |
|---|---|
| 예약 작업 | `\STOCK\` 118개(Ready 86 · Running 4 · Disabled 28, OneOff 10 · Ops 8). 부록 A 참조 |
| 실측 메모리 | Win32_Process PeakWorkingSet. 23:24–23:28에 250초 동안 0.7초 간격으로 표본을 뜨고, 22:41에 한 번 더 확인함(아래 "실측" 표기) |
| 실측 단가 | 파티션 행을 파이썬 dict로 바꾸면 **행당 약 2.3 KB**(bars 14열, af 하네스 실측. `wk/af-intraday:python/stockbot_io/jobs/ingest_bars.py:384-389`. 4종목 재수집 16초 동안 여유 메모리가 3.38 GB에서 0.21 GB로 떨어짐). 다른 행 크기는 이 단가로 추정했고 "추정"으로 표기함 |
| 파티션 크기 | parquet 메타데이터(num_rows)만 읽음. 전체 읽기는 하지 않음 |
| 실행 시간 | `data/state/logs/<job>/*.log`의 start/done 쌍(작업당 최근 7개 파일), `minute_us.log`, `kr_morning_chain.log` |
| 실행 횟수 | `C:\stock\logs\data-job-exits.log`(10-07 21:00부터 약 6일): analysis_requests 8,560 · desk_sections 4,306(하루 약 710) · owner_requests 1,760 · market_context 537 · runner_inputs 416 · analysis_scores 292 · symbol_features 48 · open_data 33 · company_analysis 31 · 나머지 ≤24 |
| 쓸 수 없던 것 | `data/observe/mem_watch.csv`는 프로세스 *이름*별 상위 3개만 남겨 작업을 가려낼 수 없고 10-09 01:57에 멈춤. 야간 배치(분봉·수급·특징값)는 지금 돌지 않아 피크를 직접 재지 못했고, 코드와 단가로 추정함 |

인터프리터: `data-job.cmd`·`py-module.cmd`·`ingest-daily.cmd`가 `C:\stock\venv-desk\Scripts\python.exe`(리다이렉터)를 부르고, 실제 프로세스는 `...\Python312\python.exe`로 뜬다. 예외로 `STOCK Data us_identity lists`는 `C:\stock\venv-dev`를 쓴다.

## 1. 근본 패턴(대부분의 고위험이 여기서 나온다)

1. **파티션 전체를 dict로 왕복시키는 커밋**: 기간 파티션은 스냅샷 세대라서 커밋할 때마다 "기존 세대 전부 읽기 → 병합 → 전부 다시 쓰기"를 한다. 병합 계산은 Rust(`bars_snapshot`·`features_merge`·`events_merge`…)로 옮겨졌지만 **입출력은 여전히 Python list[dict]**다.
   - bars: `ingest_bars.snapshot_for_commit`(`python/stockbot_io/jobs/ingest_bars.py:403-427`)이 병합된 파티션 전체를 `out["rows"]`로 돌려주고, 호출자는 그것을 다시 `lake_commit_bars(snapshot.rows)`로 넘긴다(`scripts/ops/backfill_minute_bars.py:620-646`, `backfill_us_daily.py:662-690`, `ingest_bars.py:714`, `ingest_benchmarks.py:551`).
   - rows/features: `_open_commit.commit_partition`(`python/stockbot_io/jobs/_open_commit.py:341-368`), `ingest_symbol_features.py:292-321`, `ingest_market_context.py:632-652`, `ingest_events.py:184`, `ingest_fundamentals.py:183`, `ingest_kr_events.py:274`, `commit_corporate_actions.py:104`. 이 가운데 investor_flows·relations·daily_values 병합은 Python 원본이고, 기존 행을 한 번 더 복사한다(`_open_commit.py:273` `merged = [dict(row) for row in existing]`).
   - 같은 파티션을 하루에도 여러 번 다시 쓴다. 세대 번호가 이를 보여준다: KR M1 10-12 gen-54, US D1 2026-10 gen-252, KR MARKET features 2026-10 gen-608.
2. **필요한 것은 일부인데 파티션 전체를 dict로 읽는 경우**: 종목 하나나 id 목록만 필요한데 `lake_read_bars`로 파티션 전체를 읽는다.
3. **상주·고빈도 Python 프로세스**: 2분·1분·5분마다 `stockbot` 스택을 새로 import한다.

## 2. 순위표(메모리 위험 × 실행 빈도)

점수 = 빈도 가중 × 메모리 가중. 빈도: 상주/≤5분 = 4, 30분–1시간 또는 하루 누적 2시간 이상 = 3, 하루 1–3회(평일 포함) = 2, 주 1회 = 1, 비활성·수동 = 0. 메모리: 상(≥1 GB 또는 파티션 ≥50만 행 왕복) = 3, 중(≈0.2–1 GB) = 2, 하 = 1. 동점이면 실측 MB가 큰 쪽을 위로 올렸다.

| # | 작업(예약) | 일정 | 하는 일 · 다루는 양 | 메모리 | 근거(file:line) | Rust 현황 | 크기 · 영역 | 점수 |
|---|---|---|---|---|---|---|---|---|
| 1 | **company_analysis KR/US** (`STOCK Data company_analysis KR/US`) | KR 평일 06:40·12:10·16:10, US 매일 21:40·01:30·05:40. 1회 KR 약 2시간, US 약 1시간(로그 2,315초 중앙값, 6,985초 최대). 하루 누적 최대 약 9시간 | 종목당 심층 분석 100개/회, 하루 예산 300 | **상. 실측 US 피크 1,055 MB**(PID 43276, 22:41). KR은 종목마다, 비어 있는 세션마다 **KR M1 하루 파티션 전체(약 60만 행, 추정 1.4 GB)**를 dict로 읽고 그 종목 행만 고른다 | `stockbot/markets/kr/analysis/produce_kr_company_analysis.py:950-956` → `stockbot/markets/kr/feed/lake_minute_sessions.py:78`. US 피크의 원인은 아직 가려내지 못함(후보: `analysis_refresh_universe.py:289` `bars_daily_panel` 5,617종목, SEC companyfacts JSON) | 종목 단위 M1 읽기 바인딩 없음. `analysis_deep_*`·`chart_series_*`는 Rust에 있음. 리포트 작업 Rust화는 정민님 10-13 지시(ae8d9ef2a) | M1 읽기만: S/M(analysis). 생산자 전체: L(analysis) | 9 · 상태 10-15: §3 #1 M1 읽기 **닫힘 8ad9c1630** · 생산자 Rust = §3 #6 열림(8f) |
| 2 | **analysis_requests** (`STOCK Data analysis_requests`) | PT1M + watch 55초 = 사실상 상주(6일 8,560회) | 데스크 요청 종목 분석 1건씩 | 중. **실측 대기 46 MB**. 요청이 들어오면 #1과 같은 생산자를 타므로 KR 요청 1건 = M1 파티션 전체 읽기(추정 1.4 GB) | `scripts/ops/data_jobs/analysis_requests.py:283-331`(company_analysis.load_analyze_stock 재사용) | 큐는 Rust 데스크(stock-surface)가 소유. 분석은 Python | #1을 고치면 같이 해결. 상주 제거는 L(analysis) | 8 · 상태 10-15: M1 읽기는 §3 #1 로 닫힘(8ad9c1630) · 상주 제거 = §3 #6 열림(8f) |
| 3 | **desk_sections** (`STOCK Data desk_sections`) | PT2M, 하루 약 720회. 11초 중앙값, 824초 최대 | 데스크 네트워크 축(시장 맥락·지수·선물·폴리마켓·뉴스·공인 발언) 수집 → `desk_sections.sqlite` | 중. **실측 1회 피크 103–361 MB** | `scripts/ops/data_jobs/desk_sections.py:92-121` → `stockbot/analysis/refresh_desk_market_data.py`(1,478줄), `stockbot/surface/desk_sections/live_axes.py`(976줄) | Rust 데스크 서버는 있으나 이 수집기들은 Python뿐 | L(desk) | 8 · 상태 10-15: §3 #5 **닫힘 63997f0dd · 31640db38** |
| 4 | **backfill_minute_bars US** (`STOCK Ingest M1 US`) | 화–토 10:20, 25–33분 | US M1 하루 파티션 **993,853행** + bars_ext 143,715행, 500종목 청크마다 커밋(그날 gen 6) | **상. 추정 피크 약 2.3 GB/커밋**(약 100만 행 × 2.3 KB) | `scripts/ops/backfill_minute_bars.py:590,620-646` | `bars_snapshot_commit`은 **`wk/af-intraday`에만 있음**(`rust/stock-py/src/bars_io.rs:1128`). s2a·배포본에는 없음 | S, 진행 중(data/af) | 6 · 상태 10-15: §3 #2 **닫힘 50d6aac18 · 3e3441ada** |
| 5 | **backfill_minute_bars KR** (`STOCK Ingest M1 KR`) | 평일 20:05, 20–30분 | KR M1 하루 파티션 **약 60만 행**, 1회 실행에 커밋 106번(10-13 로그). 커밋마다 커지는 파티션 전체를 왕복 → O(n²) | **상. 1.45 GB/커밋**(리드·af 실측) | 위와 같음 | 위와 같음 | S, 진행 중(data/af) | 6 · 상태 10-15: §3 #2 **닫힘 50d6aac18 · 3e3441ada** |
| 6 | **symbol_features kr_short / kr_flow / kr_est / kr_status** (`STOCK Data symbol_features *`) | 평일 20:50 / 20:30 / 20:10 / 07:40. 35초 중앙값, 971초 최대 | 받은 이력이 지난달에 걸치면 그 달 features 파티션 전체를 읽고 병합한 뒤 Python에서 정렬. **kr_ssts 2026-09 = 1,084,700행, kr_loan 2026-09 = 530,140행**, kr_pgm_stk 266k, kr_est 166k | **상. 추정 1.2–2.5 GB**(kr_ssts 9월만). 10-13 로그상 9월 파티션을 읽고도 추가 0행(커밋 없음) | `python/stockbot_io/jobs/ingest_symbol_features.py:292-305`(read → merge → `snapshot.sort`) | 병합은 Rust(`features_merge`). 읽기·병합·커밋을 한 번에 하는 바인딩은 없음 | M(data) | 6 · 상태 10-15: §3 #3 **닫힘 68164c09d** |
| 7 | **ingest_investor_flows KR** (`STOCK Data investor_flows KR`) | 평일 18:40, 약 16분 수집 | 30세션 × 약 2,700종목 재수집(92열) → 월 파티션 3개(각 약 5만 2천 행 × 92열) 읽기·병합 | **상. 추정 약 1–1.5 GB**(92열 dict, 병합 사본 ×2) | `scripts/ops/ingest_investor_flows.py:255`, `python/stockbot_io/jobs/_open_commit.py:270-280,341-368` | `investor_flows_window`(읽기)만 Rust. 병합은 Python | M(data) | 6 · 상태 10-15: §3 #4 **닫힘 2ab69f657** |
| 8 | **analysis_scores** (`STOCK Ref analysis_scores`) | PT30M(:15·:45), 1회 약 1–4.5분 | 저장된 분석 문서 **1,694–1,782건 전부** 읽기 → 동료 요약 → 점수(바뀐 것만 씀). 프로세스가 매번 새로 떠서 전체를 다시 읽음 | 중(추정 0.3–0.6 GB) | `scripts/ops/data_jobs/analysis_scores.py:128-135,212-219` | `analysis_scores_put/all`, `analysis_deep_*`는 Rust. 점수 공식(horizon_scoring·metric_evaluations·sleeves·financial_comparison)은 Python | 증분화 M, 전체 L(analysis) | 6 · 상태 10-15: §3 #7 메모리 **닫힘(84 b1a3d6186…1637b45eb, 8f 45df85581)** · 공식 Rust 7B 열림(8f) |
| 9 | **US D1 커밋 경로**: ingest_daily US + reference_etfs + backfill_us_daily (`STOCK Ingest D1 US`·`US retry`·`US final`·`US atlas`·`Data reference_etfs US`) | 07:00·07:15·07:30·08:00·20:20 | US D1 월 파티션(2026-09 148,045행, 2026-10 90,998행으로 증가 중)을 커밋마다 왕복. reference ETF 약 12개가 **ETF마다** `lake_read_bars`로 파티션 전체를 읽고 커밋(gen 240→252) | 중(추정 0.2–0.35 GB × 하루 수십 번) | `ingest_bars.py:714`, `ingest_benchmarks.py:188-200,551`, `backfill_us_daily.py:662-690` | `bars_snapshot_commit`(af 브랜치), `bars_held_bars`·`bars_bar_sources`가 있음 | S–M(data) | 4 · 상태 10-15: §3 #2 **닫힘 3e3441ada** · 벤치마크 보기 §3 #8b **닫힘 55b808da1** |
| 10 | **analysis_universe KR/US** (`Analysis universe US` 08:30, KR은 아침 체인 08:15·09:20) | 2.5분 중앙값, 9분 최대 | 최근 종목 id만 알면 되는데 D1 두 달치 파티션 전체를 dict로 읽음(US 약 24만 행) | 중(추정 약 0.55 GB) | `scripts/ops/data_jobs/analysis_universe.py:134-146` | **`stockcore.bars_instruments`가 이미 있음**(`backfill_minute_bars.py:315`에서 사용 중). 계산 본체는 이미 Rust(`stock-analysis compute`) | S(data) | 4 · 상태 10-15: §3 #8a **닫힘 55b808da1** |
| 11 | core_screen US (`STOCK Ref core_screen US`) | 화–토 20:55, 약 54분(SEC 수집 52분) | SEC companyfacts 종목별 수집 + `bars_daily_panel` 520일 × 약 5,600종목을 Python 리스트로 | 중(추정) | `scripts/ops/data_jobs/core_screen.py:73`, `stockbot/markets/us/sources/us_lake_daily.py:120-123`, `scripts/run_us_core_screen.py` | 패널 읽기는 Rust, 스크린 계산·SEC 저장은 Python | M/L(analysis) | 4 · 상태 10-15: §3 #10 **닫힘 ddfbad7af** |
| 12 | open_data us_shint (매일 07:45) · us_trackers(02:10) · us_av_est(09:40) | 각 13초 중앙값 | us_shint features 파티션 188k행 왕복 | 중/하 | `_open_commit.py:341-368` | #6과 같은 바인딩이 필요 | #6에 포함(data) | 4 · 상태 10-15: §3 #3 **닫힘 68164c09d · 2ab69f657** |
| 13 | backfill_kr_values (아침 체인 7단계, 하루 2회) | 3초 | `daily_values` 연 파티션(KR 2026 = 181,163행 × 21열)을 dict로 읽어 이미 있는 (티커, 날짜) 집합을 만듦 | 중(추정 약 0.4 GB, 대상이 있을 때) | `scripts/ops/backfill_kr_values.py:158-172` | `lake_read_rows`만 있음. 키 집합용 바인딩 없음 | S(data) | 4 · 상태 10-15: §3 #8c **닫힘 55b808da1** |
| 14 | market_context session (`KR session` PT5M 08:25–15:45) · cnn(PT1H) · krx/ecos/daily/kis_obs | 4초 중앙값, 74초 최대 | MKT:KR features 월 파티션(17,257행, gen-608) 왕복 | 하 | `python/stockbot_io/jobs/ingest_market_context.py:632-652` | breadth·fear-greed·52주 고저는 이미 Rust(`bars_kr_breadth`·`kr_fear_greed*`·`kr_highs_lows`) | #6 바인딩에 포함(data) | 4 · 상태 10-15: §3 #3 **닫힘 68164c09d** |
| 15 | owner_requests (PT5M) | 0초 중앙값 | 요청 장부 정산 | 하. **실측 31 MB** | `scripts/ops/data_jobs/owner_requests.py` | — | S(desk) | 4 · 상태 10-15: **닫힘 c456e4d8e**(84) |
| 16 | collector_standalone ×2 (`Collector`·`Broker view standalone`, 상주) | 상주 | Rust `stock-stream`·`stock-broker-view` 감독만 함 | 하. **실측 16 MB × 2** | `scripts/ops/collector_standalone.py` | stockctl에 "수집기만 띄우기" 명령이 없음 | S(ops/desk) | 4 · 상태 10-15: **닫힘 adafd52f7** |
| 17 | open_data us_nport (일 05:00 주 1회) | **43분**(10-11 실행) | N-PORT zip 보유 **4,977,196행** Python 처리 + relations `sec_nport` 2026 파티션 **1,753,306행(parquet 213 MB, 22열)** 왕복 | **상. 추정 수 GB** | `python/stockbot_io/providers/us/sec_nport.py:122-300`, `_open_commit.py:346-368` | 없음 | M/L(data) | 3 · 상태 10-15: §3 #9 열림(8f) |
| 18 | data_completeness KR/US (평일 16:50·22:00) | 12초 중앙값, 72초 최대 | kr_est·kr_status·us_rank_* features 월 파티션 읽기 | 중/하 | `stockbot/learning/measurement/data_completeness.py:378-410,590-596` | 없음 | S(data) | 2–4 · 상태 10-15: **닫힘 ce2e4913f** |
| 19 | open_data us_fsds (일 03:30) · us_relations(월 1회) · us_cot · us_cboe · kr_kofia · kr_ksd_slb | 주·일 1회 | SEC FSDS zip을 csv.DictReader로 스트리밍(fundamentals 파티션 약 1만 행) | 중/하 | `python/stockbot_io/providers/us/sec_fsds.py:313-320` | 병합은 Rust(`fundamentals_merge`) | M(data) | 1–2 · 상태 10-15: 열림(담당 없음) |
| 20 | kr_events ×5 · corporate_actions commit ×2 · ingest_acc_inputs ×2 · ingest_ownership ×2 · sector_flow · investor_flow ×3 · symbol_dictionary · sector_etf_holdings · us_market_daily · open_gap_series ×2 · dart_annual_backfill · runner_inputs fomc/macro ×3 · fetch/archive_us_identity · collect_kr_listing_history · us_task_clock | 하루 1–4회 | 이벤트·공시·명부·소규모 파티션(1–1.4만 행) | 하 | 각 작업. `ingest_events.py:184`, `commit_corporate_actions.py:104`, `ingest_kr_events.py:274` | 병합은 대부분 Rust. 커밋 왕복은 #6 바인딩으로 같이 해결 | 개별 전환 실익 작음 | 2 · 상태 10-15: 열림(8f, 큰 두 건 뒤) |
| — | **이미 Rust이고 Python은 래퍼뿐** | | setup_facts·setup_events·screen_inputs·tag_edge(Python이 `stock-analysis.exe` subprocess만 부름), edge stats KR/US·pending breaks US(`stock-analysis.exe` 직접), us_identity standing apply(`stock-migrate.exe`), US universe monthly(`us-universe.exe`) | Python 쪽 하(래퍼). Rust 쪽은 무거움: setup_events US 약 1.5 GB(`setup_facts.py` 문서), edge US 2.1 GB(10-12 메모) | — | 이미 Rust | 래퍼 제거 S(선택) | — |

### 비활성(LLM 끔 지시 · 복원하면 다시 계산 필요, 현재 점수 0)
- **Brief ×9**(market_brief), **Sem ×4**(semantic_*), **outlook_summaries**(PT1M watch, 과거 69초 중앙값·1,271초 최대): LLM·semantic 영역이라 Python에 그대로 둔다(전환 후보 아님).
- **runner_inputs disclosures_kr/us**(PT5M, 12–14시간): `poll_adverse_disclosures`. 복원하면 빈도 4, 메모리는 미측정.
- **symbol_features kr_status_hot**(PT15M 09:00–15:31): 복원하면 kr_status 월 파티션(115k행, gen-35)을 15분마다 왕복한다. 빈도 4 × 중 = **8**이므로 #6 바인딩을 먼저 만들고 켜야 한다.

### 예약되지 않은 것(수동·1회성)
- **build_session_profiles.py** (creon_kr_5m): 한 달치 5분봉을 dict·리스트로 들고 있음(리드 실측 1.2–2.1 GB). **`c2-decl` 브랜치에만 있고**(e3e416e6c) s2a 트리에는 없다. 10-13 20:49–20:57에 수동 실행(`data/state/logs/session_profiles/`). 프로필 계산은 Rust(`volume_profile_session`)이고 행 수집·병합은 Python(`merge_volume_profile_rows`).
- repair_minute_basis · backfill_us_history · backfill_krx_board · krx_cap_backfill · restate_tiingo_float32 · migrate_*: 모두 `snapshot.rows` 왕복을 쓴다. #4·#5 바인딩이 들어가면 함께 옮길 대상이다.
- **은퇴 확인**: `surface_refresh`(10-03 메모의 1.5 GB 상주)와 `us_scan`은 예약 작업이 없다(10-03이 마지막 로그). `data/observe/surface_snapshot.json` 143 MB(10-03 12:53)는 남아 있다. 데스크는 `desk_sections.sqlite`가 없을 때만 이 파일을 읽으므로(`rust/stock-host/src/legacy_import.rs:37-42` 문서 기준) 저장소가 있는 지금은 쓰이지 않는 파일이다(코드 문서로만 확인했고 런타임 확인은 하지 않음. 삭제는 승인 사항).

### Python 밖 참고
`stock-surface.exe`(Rust 데스크)는 현재 762 MB, 피크 2,615 MB(22:41 실측)다. 이번 범위는 아니지만 데스크 메모리를 줄일 때는 함께 봐야 한다. 표본에 잡힌 `crypto_*` Python은 다른 프로젝트라 제외했다.

## 3. 전환 후보 Top 10 (효과 × 난이도)

1. **KR 분석의 M1 하루 파티션 전체 읽기 → 종목 단위 Rust 읽기** (analysis, S/M)
   `lake_minute_sessions.py:78`의 `lake_read_bars(KR, M1, day)`를 `stockcore.bars_instrument_session(root, market, tf, day, instrument_id, cutoff_ns)` 같은 새 바인딩으로 바꾼다. KR M1 10-12 파티션을 실측해 보니 row group 5개(각 131,072행)이고, instrument_id 통계 min/max가 이어져 있어 정렬된 상태다. 그래서 Rust가 row group 하나만 Arrow로 풀어 한 종목 행(약 400행)만 넘기면 된다. company_analysis KR(하루 300종목)과 analysis_requests KR에 함께 적용되고, 세션 하나당 약 1.4 GB 왕복이 수 MB로 줄 것으로 예상한다(추정).
   **상태 10-15**: §2 #1·#2 — **닫힘 8ad9c1630** (`lake_read_bars_instrument`).
2. **`bars_snapshot_commit` 병합 + 남은 `snapshot.rows` 호출자 이관** (data/af, S–M)
   af-intraday가 `snapshot_for_commit`을 대체했지만 그 브랜치에도 `ingest_bars.py:802`(D1 일일 경로), `ingest_benchmarks.py:615`, `backfill_us_daily.py:685`, `backfill_krx_board.py:579`, `repair_minute_basis.py:543`, `backfill_us_history.py:599`, `restate_tiingo_float32.py:206`, `migrate_us_ledgers.py:282`가 남아 있다. 모두 같은 바인딩으로 옮겨 #4·#5·#9를 끝낸다. 주의: af-intraday가 새로 넣은 `backfill_minute_bars.py:158` `raw_daily_refs`가 KR D1 월 파티션 전체를 dict로 읽는다(53k행, 약 120 MB 추정). `bars_daily_panel(symbols=...)`이나 Rust 판정으로 바꾸는 편이 좋다.
   **상태 10-15**: §2 #4·#5·#9 — **닫힘 50d6aac18 · 3e3441ada**.
3. **rows/features용 "읽기·병합·커밋 한 번에" Rust 바인딩** (data, M)
   `features_snapshot_commit(root, partition, incoming_rows, ...)`, `rows_snapshot_commit(root, dataset, partition, incoming_rows, merge=...)`를 만든다. 병합 규칙은 이미 Rust(`stock_data::rows_merge::{features, events, fundamentals, immutable}`)에 있으니 bars와 같은 모양으로 감싸면 된다. 아직 Python인 병합(`merge_relation_rows`·`merge_investor_flow_rows`·`merge_daily_value_rows`·`merge_volume_profile_rows`, `_open_commit.py:74-320`)도 같이 옮긴다. 적용 대상: `_open_commit`, `ingest_symbol_features`, `ingest_market_context`, `ingest_events`, `ingest_fundamentals`, `ingest_kr_events`, `commit_corporate_actions`. #6·#7·#12·#14·#17과 kr_status_hot 복원 전제가 이것으로 함께 해결된다.
   **상태 10-15**: §2 #6·#12·#14 — **닫힘 68164c09d · 2ab69f657 · 39d6d7527**.
4. **ingest_investor_flows 커밋 경로** (data, M, #3 위에)
   새로 받은 30세션 × 2,700종목 × 92열을 dict 대신 열 단위(Arrow/pyarrow Table)로 넘기는 입력 형식을 #3 바인딩에 넣는다. 그러면 Python에는 수집 응답만 남는다. KIS 호출 루프까지 Rust로 옮기는 일은 2단계로 미룬다(KIS 시세 클라이언트는 `stock-provider`에 있음).
   **상태 10-15**: §2 #7 — **닫힘 2ab69f657**.
5. **desk_sections → Rust 데스크 수집 축** (desk, L)
   하루 720번 Python 스택을 import한다(실측 103–361 MB/회). 축별 수집기(`refresh_desk_market_data.py`·`live_axes.py`)를 `stock-surface` 안의 주기 작업이나 별도 Rust 작업으로 옮기고 `desk_sections.sqlite` 계약은 유지한다. 1단계로 KIS 지수·선물·야간 실시간 축(바뀌는 빈도가 가장 높은 4개, 로그의 `changed=`)부터 옮긴다.
   **상태 10-15**: §2 #3 — **닫힘 63997f0dd · 31640db38**.
6. **company_analysis 생산자 → Rust 리포트 작업** (analysis, L)
   정민님 10-13 지시(증권사 리포트 수준·리포트 작업 Rust)와 같은 축이다. #1을 먼저 해서 KR 피크를 없애고, US 1,055 MB 피크는 원인을 가려낸 뒤 옮긴다(`bars_daily_panel` 5,617종목, SEC companyfacts JSON 중 어느 쪽인지 측정 필요). 분석 lake 쓰기(`analysis_deep_put` 등)는 이미 Rust다.
   **상태 10-15**: §2 #1·#2 — 열림(8f): 1단계 US 피크 원인 실측.
7. **analysis_scores → Rust 또는 증분** (analysis, 증분 M / 전체 L)
   30분마다 1,700건 넘는 문서를 전부 다시 읽는다. 1단계: 동료 요약을 lake에 저장해 두고 `analysis_deep` 세대가 바뀐 종목만 읽게 한다(PeerCache가 프로세스 안에서만 증분이라 매번 전체를 읽음, `analysis_scores.py:205-219`). 2단계: 점수 공식 4개 모듈을 `stock-analysis` 하위 명령으로 옮기고 Python과 parity fixture를 동결한다.
   **상태 10-15**: §2 #8 — 메모리 **닫힘**(84 단계 1–4, 8f 7A 45df85581), 2단계(공식 Rust, 7B) 열림(8f).
8. **바로 할 수 있는 S급 두 건** (data, S)
   (a) `analysis_universe.py:134-146` → 이미 있는 `stockcore.bars_instruments`로 교체한다. (b) `ingest_benchmarks._committed_view`(`ingest_benchmarks.py:188-200`)는 파티션 전체가 아니라 그 종목의 보유·라벨만 필요하므로 `bars_held_bars`·`bars_bar_sources`(이미 있음)로 바꾸거나 #2로 흡수한다. (c) `backfill_kr_values.held_values`(`:158-172`)는 키 집합만 돌려주는 Rust 함수로 바꾼다.
   **상태 10-15**: §2 #10·#9(벤치마크)·#13 — (a)·(b)·(c) **닫힘 55b808da1**.
9. **open_data us_nport → Rust N-PORT 파서** (data, M/L)
   주 1회, 43분, 보유 500만 행, relations 파티션 175만 행 왕복이다. zip TSV 스트리밍, 시리즈→티커 판정, 집계, relations 커밋을 Rust로 옮긴다(`relations_partition`은 이미 Rust). 메모리 단일 피크로는 가장 클 가능성이 높으니 전환 전에 일요일 05:00 실행의 피크를 한 번 측정하자.
   **상태 10-15**: §2 #17 — 열림(8f): 1단계 피크 실측.
10. **core_screen US → Rust** (analysis, M/L)
    520일 × 5,600종목 패널이 Python 리스트로 넘어온다(`us_lake_daily.py:120-123`). 스크린 계산을 `stock-analysis` 하위 명령으로 옮기면 패널이 Python에 나오지 않는다. SEC companyfacts 저장(`sec_facts_store`, 52분)은 네트워크 위주라 2단계로 둔다.
   **상태 10-15**: §2 #11 — **닫힘 ddfbad7af**.

같이 정리하면 좋은 S급: collector_standalone ×2(상주 Python 감독자 → `stockctl` 수집기 전용 모드), owner_requests(PT5M → 데스크 서버 내부 정산). 메모리 효과는 작지만 상주 Python 프로세스가 0개가 된다.

## 4. 남은 불확실성
- 야간 배치(#4–#7·#9·#17)의 피크는 코드와 단가(2.3 KB/행)로 낸 **추정**이다. 실측하려면 해당 시각에 같은 표본기(Win32_Process PeakWorkingSet 폴링)를 돌리면 된다. 이번 조사에서는 작업을 실행하지 않았다.
- ~~company_analysis US 1,055 MB 피크의 원인은 가려내지 못했다.~~ **가려냄(8f, 10-15)**: 10-14 20:40 실행(100종목, 46분)의 표본 1,281개 — 피크(WS 1,121 MB · private 1,670 MB)는 시작 90초 뒤 **한 번**, 로그의 `US plan` 줄(20:41:43) 직전 7초뿐이고 나머지 46분은 WS 200–380 MB. 그 순간은 갱신 계획의 `stored_analysis_states` → `deep_texts(US)`: 현재 US 분석 문서 1,086건 = **564 MB 텍스트**(중앙값 568 KB, 운영 lake 실측)를 Rust `deep::latest` 가 맵에 쥐고 바인딩이 같은 양을 Python 문자열로 다시 만든 뒤 하나씩 `json.loads` — 계획이 쓰는 것은 종목별 `pit_cutoff` 와 '미설정' 구획 이름뿐. 처치: `deep::states`(버킷 하나씩, 문서는 구획만 디코드하고 버림) + `stockcore.analysis_deep_states`, `stored_analysis_states`·`non_sec_fundamentals_symbols` 가 그것을 읽음, `analysis_universe.py` US 재무 수확은 버킷 단위 `deep_texts`. 같은 양을 쥐던 다른 경로도 같은 릴리스에서 버킷 단위로(리드 6e (2)): `deep::index`(`analysis_deep_index` 가 `deep::latest` 로 현재 문서 전부를 쥔 뒤 버리던 것) · `run_retention.py` 참조 수집(두 시장 전 판본, US 만 1.2 GB → 버킷마다 id 만 남김) · `refill_company_technicals` 두 수동 모드(버킷마다 읽고 버킷마다 게시, 결과는 종목 순) · `run_core_screen_deep.py`(두 시장 문서 전부를 파싱해 KR pit_cutoff 만 쓰던 것 → 식별 색인). `analysis_scores.stored_analyses` 는 시험만 부름.
- features·investor_flows 행의 dict 단가는 bars(14열) 기준을 썼다. 92열인 investor_flows는 더 클 수 있다.
- `bars_snapshot_commit`은 `wk/af-intraday` 브랜치 코드만 확인했다(빌드·시험·설치는 확인하지 않음).

## 부록 A. 예약 작업 → 실행 대상 (118개, 23:00 기준)

| 작업 | 상태 | 일정 | 실행 대상 |
|---|---|---|---|
| ACC inputs KR / US | Ready | 평일·화–토 07:30 | py-module `stockbot_io.jobs.ingest_acc_inputs` |
| Analysis universe US | Ready | 매일 08:30 | data-job `analysis_universe` (+ `stock-analysis.exe compute`) |
| Brief ALL/KR/US × pre/intraday/close (9) | Disabled | — | data-job `market_brief` (LLM) |
| Broker view standalone / Collector standalone | Running | 로그온·08:30·PT15M | `scripts/ops/collector_standalone.py` (Rust 자식 감독) |
| Data analysis_requests | Running | PT1M, watch 55초 | data-job `analysis_requests` |
| Data company_analysis KR / US | Ready / Running | KR 평일 06:40·12:10·16:10, US 21:40·01:30·05:40 | data-job `company_analysis` |
| Data completeness KR / US | Ready | 평일 16:50 / 22:00 | data-job `data_completeness` |
| Data corporate_actions commit KR / US | Ready | 평일 20:40 / 화–토 07:40 | data-job `corporate_actions --phase commit` |
| Data dart_annual_backfill | Ready | 매일 00:10 | data-job `dart_annual_backfill` |
| Data desk_sections | Ready | PT2M | data-job `desk_sections` |
| Data edge stats KR / US | Ready | 평일 19:05 / 화–토 08:40 | `stock-analysis.exe edge` (Rust) |
| Data fomc_schedule · macro_schedule AM/PM | Ready | 07:05 · 07:15 · 21:15 | data-job `runner_inputs` |
| Data investor_flows KR | Ready | 평일 18:40 | py-module `scripts.ops.ingest_investor_flows` |
| Data kr_events × 5 | Ready | 16:10–20:00 / 07:10–07:20 | data-job `kr_events --phase …` |
| Data market_context KR daily/ecos/kis_obs/session, US cnn/kis_obs | Ready | session PT5M 08:25–15:45, cnn PT1H, 나머지 하루 1–2회 | data-job `market_context` |
| Data open_data × 10 | Ready | us_shint·us_trackers·us_av_est 매일, us_fsds·us_nport 일요일, us_relations 월 1회, 나머지 주중 | data-job `open_data --phase …` |
| Data outlook_summaries | Disabled | PT1M | data-job `outlook_summaries` (LLM) |
| Data owner_requests | Ready | PT5M | data-job `owner_requests` |
| Data pending breaks US | Ready | 매일 22:30 | `stock-analysis.exe pending-breaks` (Rust) |
| Data reference_etfs US | Ready | 화–토 07:30 (+ US final 체인) | data-job `reference_etfs` |
| Data runner_inputs disclosures_kr / _us | Disabled | PT5M | data-job `runner_inputs` |
| Data screen_inputs US · setup_facts US · setup_events KR/US | Ready | 화–토 20:45·20:50 / 일 11:00·11:20 | data-job 래퍼 → `stock-analysis.exe` |
| Data sector_flow KR | Ready | 평일 19:40·22:10 | data-job `sector_flow` |
| Data symbol_features kr_est/kr_flow/kr_short/kr_status/us_rank | Ready | 20:10/20:30/20:50/07:40 평일, us_rank 화–토 07:00 | data-job `symbol_features --phase …` |
| Data symbol_features kr_status_hot | Disabled | PT15M 09:00– | 같음 |
| Data us_identity archive / lists | Ready | 21:40 / 21:20 | py-module `archive_us_identity` / **venv-dev** `fetch_us_identity` |
| Data us_identity standing apply | Ready | 21:55 | `stock-migrate.exe` (Rust) |
| Data us_market_daily | Ready | 화–토 07:45 (+ US final 체인) | data-job `us_market_daily` |
| Ingest D1 KR morning | Ready | 08:15·09:20 | `kr-morning-chain.cmd`: ingest_daily KR → setup_facts KR → screen_inputs KR → market_context krx → analysis_universe KR → core_screen KR → backfill_kr_values |
| Ingest D1 US / US retry | Ready | 07:00 / 08:00 | `ingest_daily.py --market US` |
| Ingest D1 US atlas | Ready | 화–토 07:15 | py-module `backfill_us_daily --sessions 5` |
| Ingest D1 US final | Ready | 화–토 20:20 | backfill_us_daily → ingest_daily US → reference_etfs → us_market_daily |
| Ingest M1 KR / M1 US | Ready | 평일 20:05 / 화–토 10:20 | py-module `backfill_minute_bars` |
| Own KR / Own US | Ready | 12:10·19:10 / 21:00·11:30 | py-module `ingest_ownership` |
| Ops × 8 (desk/shadow start·stop·restart, first hour, us_task_clock) | Ready | 수동 (us_task_clock 매일 12:00) | ps1 / `us_task_clock.py` |
| Ref analysis_scores | Ready | PT30M | data-job `analysis_scores` |
| Ref core_screen US | Ready | 화–토 20:55 | data-job `core_screen` |
| Ref investor_flow KR close/intraday, short_volume US | Ready | 18:10 / 09:40·11:30·13:30·14:40 / 07:40 | data-job `investor_flow` |
| Ref kr_listing_history | Ready | 화–토 08:15 | py-module `collect_kr_listing_history` |
| Ref open_gap capture / label | Ready | 08:40 / 19:00 | data-job `open_gap_series` |
| Ref sector_etf KR · symbol_dictionary | Ready | 18:30 · 07:40·21:30 | data-job |
| Ref tag_edge KR / US | Ready | 19:00 / 08:50 | data-job 래퍼 → `stock-analysis.exe tag-edge` |
| Sem calendar/disclosures/figures/news | Disabled | PT30M–PT1H | data-job `semantic_*` (LLM) |
| Stack watchdog | Ready | PT2M | ps1 |
| US universe monthly | Ready | 매월 1일 08:00 | ps1 → `us-universe.exe` |
| Ollaya serve · Deploy tiered tape · OneOff × 10 | Disabled (OneOff 46만 Ready, 남은 트리거 없음) | — | 1회성 |
