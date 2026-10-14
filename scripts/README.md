# scripts — 운영·측정·probe 스크립트

Rust 서비스(stockctl 자식) 밖에서 돌리는 Python one-shot·배치·진단 도구 모음이다. 예약 실행은 `ops/data_jobs/*`·`ops/ingest_daily.py`·`ops/backfill_*` 와 `stockbot_io.jobs.*` 뿐이다(`C:\stock\bin\data-job.cmd`·`ingest-daily.cmd`·`py-module.cmd`). 여기 있는 것 중 주문 능력을 갖는 것은 없다.

**실행 시점 표기**
- `수동` — 사람이 CLI로 1회 실행
- `워커` — 퇴역한 분석 워커의 슬롯이 부르던 배치(현재 예약 없음 — 수동)
- `launchd` — `scripts/launchd/*.plist` 정의가 있는 배치(plist 경로는 macOS 기준)
- `상주` — 자체가 상주 프로세스

## 운영 (`scripts/ops/`)

| 파일 | 용도 | 실행 시점 |
|---|---|---|
| `ops/migrate_core_screens.py` | 일회성: 거래일별 core 스크린 JSON(`data/observe/core_screen/KR_*` · `data/us/observe/core_screen/US_*`) → 분석 lake `core_screen`·`core_screen_rows`(기본 dry-run · 파일은 읽기만 · 다시 읽어 같은 문서인지 확인) | 수동 1회(lead) |

## EOD·배치

| 파일 | 용도 | 실행 시점 |
|---|---|---|
| `run_retention.py` | 날짜파티션 retention(기본 dry-run) + reject parquet 롤업 | 워커 슬롯 · launchd 03:30 |
| `run_eod_sector_flow.py` | 전 유니버스 투자자 순매수 업종 합산 | 워커 슬롯(`desk-sector-flow`) |
| `ops/data_jobs/core_screen.py --market US` | US 횡단면 스크린 + forward 등록·정산 — SEC 재무 수집 뒤 Rust `stock-analysis core-screen`(2026-10-14 Python 판에서 이관) | 데이터 작업 |
| `run_core_screen.py` | KR core 스크린 1층 + forward 측정 | 수동 |
| `run_core_screen_deep.py` | KR core 스크린 2층(DART 정본) + 분석 트리거 | 수동 |
| `run_core_screen_daily.sh` | 위 단계(마스터 → 1층 → 2층, 일봉 = lake KR D1 — 2026-10-04 백필 단계 퇴역) 순차 파이프 | launchd 평일 16:25 |
| `run_weekly_review.py` | STR-8 주간 회고(손실 4분류·규칙 준수율·가설 스코어보드·강제 의제) | 러너 일요일 10:00 슬롯이 정규 · 이 래퍼는 수동 재산출(`--date` 과거 재산출은 자본·보유이벤트·관심종목 절이 as-of 미지원이라 산출물에 `as_of_mismatch: true` 각인) |

구 Python 러너 원장(`trade_events`·reject·KR 스캔 후보)만 읽던 EOD 배치(`run_eod_cohort`·`run_eod_verdict`·
`run_eod_review`·`run_daily_digest`·`run_eod_improvement`·`run_calibration_report`·`replay_candidates`·
`report_gate_funnel`)와 구 데스크(9101) 전용 도구(`evaluate_scenarios`·`run_stock_lab`·`refresh_stock_desk`)는
컷오버 뒤 입력 생산자가 없어 STR-25 에서 삭제됐다. 매매 복기·측정은 Rust 러너 원장(`/api/v1/runtime/review`)이다.

## 분석·요청 처리

| 파일 | 용도 | 실행 시점 |
|---|---|---|
| `analyze_stock.py` | 종목 1건 durable 분석(KR/US) 생성 | `scripts/ops/data_jobs/company_analysis.py`·`analysis_requests.py` 가 부름 · 수동 |

## 데이터 수집·백필

| 파일 | 용도 | 실행 시점 |
|---|---|---|
| `ingest_sec_13f.py` | SEC 13F 벌크 → 불변 CUSIP SQLite 인덱스 | 수동 |
| `ingest_sec_ftd.py` | SEC FTD 아카이브 → SQLite 인덱스 | 수동 |
| `ingest_sec_nport.py` | SEC N-PORT 벌크 → SQLite 스트리밍 인덱스 | 수동 |
| `warmup_regime_index.py` | regime 지수 264봉 bulk 백필(KRX OpenAPI) | 수동 |

## 측정·검증

| 파일 | 용도 | 실행 시점 |
|---|---|---|
| `measure_kr_liquidity_floor.py` | KR 유동성 하한 재교정 실측(네트워크 0) | 수동 |
| `audit_env_contract.py` | env 선언 키가 실제 파싱되는지 감사(값 미출력) | 수동 |

## probe (1회성 read-only 실측)

| 파일 | 용도 | 실행 시점 |
|---|---|---|
| `probe_kis_auction_firstbar.py` | 09:00 첫봉 동시호가 물량 | 수동 |
| `probe_kis_call_latency.py` | inquire-price 지연 + 벌크 시세 | 수동 |
| `probe_kis_daily_paging.py` | 국내 일봉/분봉 이력 페이징 | 수동 |
| `probe_kis_domestic_futures.py` | 국내 지수선물 시세 가용성 | 수동 |
| `probe_kis_fundamentals.py` | 펀더멘털 5종 endpoint | 수동 |
| `probe_kis_futures.py` | 해외선물 지수 시세 가용성 | 수동 |
| `probe_kis_investor_flow.py` | 투자자 수급 앵커 의미론 | 수동 |
| `probe_kis_kosdaq_index.py` | KOSDAQ 종합지수 FID | 수동 |
| `probe_kis_kosdaq_realtime.py` | KOSDAQ 실시간 지수 파라미터 | 수동 |
| `probe_kis_krx_replacement.py` | KRX 의존의 KIS 대체 가능성 | 수동 |
| `probe_kis_live_chart_quality.py` | 무료 실시간 차트 스냅샷 품질 | 수동 |
| `probe_kis_microstructure.py` | 미시구조·수급 TR viability | 수동 |
| `probe_kis_night_futures.py` | 야간선물(코스피200) 시세 | 수동 |
| `probe_kis_orderbook.py` | 호가 depth(OFI 데이터경로) | 수동 |
| `probe_kis_price_band.py` | 당일 가격제한폭 필드 탐색 | 수동 |
| `probe_kis_realtime_global.py` | 실시간 축 4건 수신 가능성 | 수동 |
| `probe_kis_research_axes.py` | 컨센서스·수급 분해·대차 계약 | 수동 |
| `probe_kis_tick.py` | 호가단위 격자 확정 | 수동 |
| `probe_kis_us_pagination.py` | 해외 KEYB 커서 + rate-limit 합산 | 수동 |
| `probe_dart.py` | DART corpCode ZIP + list.json 필드 | 수동 |
| `probe_dart_governance.py` | DART 지배구조·자본거래 필드 | 수동 |
| `probe_bok.py` | BOK ECOS 키 유효성 + 시리즈 | 수동 |
| `probe_alpha_vantage.py` | Alpha Vantage 키 유효성 + 2축 응답 | 수동 |

## aibrain (상태 문서 기계화)

| 파일 | 용도 | 실행 시점 |
|---|---|---|
| `aibrain/validate_state.py` | 현재 상태 불변식 검증기 | 수동(검증 명령) |
| `aibrain/sync_claude_cursor.py` | `STATUS.md` 커서 → `CLAUDE.md` 미러 생성/검증 | 수동(검증 명령) |
| `aibrain/record_cycle.py` | 사이클 RECORD 기계화(backlog 전이 + 증거) | 수동 |
| `aibrain/manifest.py` | 엔진 파일 무결성 MANIFEST | 수동 |
| `aibrain/intake_index.py` | 자료 인테이크 인덱스 + 스키마 lint | 수동 |
| `aibrain/housekeeping.py` | 산출물 정리·압축 | 수동 |
| `aibrain/prompt_drift_audit.py` | 서브에이전트/커맨드 프롬프트의 낡은 경로 참조 검출 | 수동 |
| `aibrain_validate_state.py` · `aibrain_manifest.py` | 위 둘의 루트 thin wrapper(엔진 부트경로 양립) | 수동 |

## launchd 정의 (`scripts/launchd/`)

`.trader.retention`(`run_retention.py`) 하나 — macOS 절대경로 정의만 남아 있고 Windows 운영에는 예약이 없다. **launchd 활성화는 대표님 명시 승인 사항이다.**

## 계약·불변식

- 주문 능력 0: 어떤 스크립트도 주문을 내지 않는다. KIS 를 쓰는 것은 read-only probe와 `analyze_stock` 계열이며 `env/trade.env` + `TraderEnvGuard.check` 를 거친다.
- probe는 1회성 read-only다 — 상태 원장을 쓰지 않는다.
- 러너 기동/정지는 Rust `stockctl` 소유다(예약작업 "STOCK Rust runner" · `C:\stock\bin\stack-watchdog.ps1`).
- 비밀 값은 출력하지 않는다(`audit_env_contract`는 키 이름만 검사).

## 테스트

`tests/unit/` 중 이 디렉터리의 스크립트를 경로로 여는 파일 — `test_data_jobs.py`·`test_us_market_daily.py`·`test_owner_requests.py`(`ops/data_jobs/_worker_slots.py`)·`test_prompt_drift_audit.py` 계열.
