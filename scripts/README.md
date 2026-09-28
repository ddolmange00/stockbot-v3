# scripts — 운영·측정·probe 스크립트

러너(`stockbot.app.runner`)와 분석 워커(`scripts/ops/stock_analysis_worker.py`) 밖에서 돌리는 one-shot·배치·진단 도구 모음이다. 여기 있는 것 중 주문 능력을 갖는 것은 없다.

**실행 시점 표기**
- `수동` — 사람이 CLI로 1회 실행
- `워커` — 분석 워커의 데몬/배치 슬롯이 자동 호출(상주 워커가 살아 있을 때)
- `launchd` — `scripts/launchd/*.plist` 정의가 있는 배치(plist 경로는 macOS 기준)
- `상주` — 자체가 상주 프로세스

## 운영 (`scripts/ops/`)

| 파일 | 용도 | 실행 시점 |
|---|---|---|
| `ops/stock_analysis_worker.py` | 데스크 분석 워커 — 라이브 종목분석 + 요청 드레인 + 자동 스캔/EOD 배치 슬롯 전체. US 스캔은 INTRADAY/CLOSE 만 소유하고 PREMARKET 은 러너 `us_premarket` 슬롯(21:00 KST) 소유 — 워커는 21:45 KST 이후에도 그날 산출이 없을 때만 폴백으로 띄운다(산출 뒤 관심종목 수명주기 정리는 누가 띄웠든 워커가 승계) | 상주(앱 기동 시 `stock_desk.py` 가 보장) |
| `ops/stock_desk.py` | 앱 백엔드 보장 기동 — `stockbot.surface.dashboard.app`(:9101) + 분석 워커 | 수동/네이티브 앱 |
| `ops/toss_position_poller.py` | **퇴역 예정(2026-09-28)** — Rust `stock-broker-view`(stockctl `[broker_view]`)로 이관, 전환 뒤 기동 금지. 토스 보유 폴러 — **자격증명만 소유하는 thin 프로세스**. 토스 GET → 가명화 스냅샷·영수증(`sync_toss_positions.py`) → 후속 마커 1건(`data/state/toss_followup_requests`). 원장·자본·표면은 건드리지 않는다 | 상주 |
| `ops/toss_snapshot_consumer.py` | **퇴역 예정(2026-09-28)** — 후속 처리도 `stock-broker-view` 안으로 이관(표면 재생성 단계는 `surface_refresh` 잡이 이미 소유). 위 마커의 **무키** 소비자 — 진입 리뷰·일별 P&L·STR-1 자본 스냅샷(`capital_snapshot.v1`)·입금 사건(`CAPITAL_DEPOSIT`)·매수점수 동결·데스크 표면 재생성. 진입 리뷰가 여는 분석 job 의 `actor="toss-snapshot-consumer"`(이 프로세스가 실제 호출자 — 폴러는 원장을 쓰지 않는다) | 상주 |
| `ops/repair_shadow_book_realized.py` | ShadowBook 실현 누적 과소계상 정정(저널 재계산) | 수동(`--apply` 는 러너 정지 상태에서만) |
| `restart_bot.py` / `restart_bot.sh` | 봇 런처 SSOT — start/stop/restart/status/sweep/scan | 수동 · 데스크 ON/OFF 토글 위임 · launchd(boot) |

## EOD·배치

| 파일 | 용도 | 실행 시점 |
|---|---|---|
| `run_eod_cohort.py` | 청산 원장 → setup 코호트 net-R 리포트 | 워커 03:00 KST · launchd |
| `run_eod_verdict.py` | reject 코호트 forward verdict + 태그 엣지 | 워커 16:00 KST · launchd |
| `run_eod_review.py` | 장마감 로컬 LLM 매매 회고 브리핑 | 워커 16:10 KST |
| `run_daily_digest.py` | 당일 shadow 청산 다이제스트 | 워커 16:20 KST · launchd |
| `run_eod_improvement.py` | 누적 PREMARKET 후보로 improvement loop | 워커 16:40 KST(subprocess) · launchd |
| `run_retention.py` | 날짜파티션 retention(기본 dry-run) + reject parquet 롤업 | 워커 슬롯 · launchd 03:30 |
| `run_eod_sector_flow.py` | 전 유니버스 투자자 순매수 업종 합산 | 워커 슬롯(`desk-sector-flow`) |
| `run_us_core_screen.py` | US 횡단면 스크린 + forward 등록·정산 | 워커 슬롯(`desk-us-core-screen`) |
| `run_core_screen.py` | KR core 스크린 1층 + forward 측정 | 수동 |
| `run_core_screen_deep.py` | KR core 스크린 2층(DART 정본) + 분석 트리거 | 수동 |
| `run_core_screen_daily.sh` | 위 4단계(일봉 백필 → 마스터 → 1층 → 2층) 순차 파이프 | launchd 평일 16:25 |
| `run_calibration_report.py` | 주간 캘리브레이션 리포트 | 수동 |
| `run_weekly_review.py` | STR-8 주간 회고(손실 4분류·규칙 준수율·가설 스코어보드·강제 의제) | 러너 일요일 10:00 슬롯이 정규 · 이 래퍼는 수동 재산출(`--date` 과거 재산출은 자본·보유이벤트·관심종목 절이 as-of 미지원이라 산출물에 `as_of_mismatch: true` 각인) |
| `write_availability_session.py` | KIS 개장일 진실로 availability 세션 권위 생성 | 수동 |

## 분석·요청 처리

| 파일 | 용도 | 실행 시점 |
|---|---|---|
| `analyze_stock.py` | 종목 1건 durable 분석(KR/US) 생성 | 워커가 자식으로 반복 호출 · 수동 |
| `evaluate_scenarios.py` | 저장된 `EVALUATE_SCENARIOS` 요청 1건 처리 | 워커(in-process 스레드) · 수동 |
| `run_stock_lab.py` | 영속된 LAB 요청 1건을 전용 워커 프로세스에서 실행 | 수동 |
| `refresh_stock_desk.py` | 자격증명 없이 데스크 표면 스냅샷 재생성 | 수동 · toss 소비자가 호출 |
| `sync_toss_positions.py` | 토스 보유 one-shot producer(자격증명 사용 지점) | toss 폴러가 호출 · 수동 |

## 데이터 수집·백필

| 파일 | 용도 | 실행 시점 |
|---|---|---|
| `backfill_us_ohlcv_history.py` | US 전 유니버스 다년 일봉 백필(계획→수집→병합) | 수동 |
| `ingest_sec_13f.py` | SEC 13F 벌크 → 불변 CUSIP SQLite 인덱스 | 수동 |
| `ingest_sec_ftd.py` | SEC FTD 아카이브 → SQLite 인덱스 | 수동 |
| `ingest_sec_nport.py` | SEC N-PORT 벌크 → SQLite 스트리밍 인덱스 | 수동 |
| `warmup_regime_index.py` | regime 지수 264봉 bulk 백필(KRX OpenAPI) | 수동 |
| `rebuild_us_shadow_book.py` | 거래 저널에서 US shadow book 재구성(기본 읽기 전용) | 수동 |

## 측정·검증

| 파일 | 용도 | 실행 시점 |
|---|---|---|
| `replay_candidates.py` | 저장된 후보를 현재 HEAD 코드로 재실행(오프라인) | 수동 |
| `report_gate_funnel.py` | 진입 게이트 유지율 r + 필요 엣지 증가분 표 | 수동 |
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
| `probe_kis_holiday.py` | 국내 휴장일 조회(CTCA0903R) | 수동 |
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

`com.stockbot.v3.boot` (부팅 시 `restart_bot.sh start`) · `.discord.bot` · `.heartbeat`(60s, `stockbot.app.runtime.runtime_watchdog`) · `.digest` · `.discord.verdict` · `.trader.cohort` · `.trader.improvement` · `.trader.retention`.

plist 안의 경로는 macOS 절대경로다. 현재 Windows 환경에서 이 배치들은 분석 워커의 `desk-eod-batches` 슬롯이 대신 돌린다. **launchd 활성화는 대표님 명시 승인 사항이다.**

## 토스 폴러 ↔ 소비자 교체 런북

> **대체됨(2026-09-28)**: 토스 조회는 Rust `stock-broker-view` 한 프로세스 + `data/state/toss_account.sqlite` 로 옮겼다. 전환 절차는 `rust/stock-host/README.md` "Moving the account over" 가 정본이다. 아래는 Python 쌍을 되살려야 할 때의 옛 절차다.

자격증명 프로세스를 thin 으로 분리한 뒤의 교체 순서(러너·대시보드 무접촉, 실주문 0):

1. 구 폴러 정지 — `.venv/Scripts/python.exe scripts/ops/stock_desk.py --stop` 또는 구 폴러 PID 만 정지(신원 = cmdline 에 `scripts/ops/toss_position_poller.py` + cwd = 이 저장소).
2. 신 폴러 기동 — `scripts/ops/stock_desk.py --ensure` (키 파일 `env/toss.env`·`env/toss.salt` 가 있을 때만 뜬다).
3. 소비자 기동 — 같은 `--ensure` 가 `ops/toss_snapshot_consumer.py` 를 함께 띄운다(키 인자 없음). 수동 확인 = `scripts/ops/toss_snapshot_consumer.py --once`.
4. 확인 — `data/state/external_broker_snapshot.json` mtime 갱신 · `data/state/toss_followup_requests/` 가 비어 있음(소비 완료) · 대시보드 `/api/capital` 의 `nav_krw` 와 `/desk` 표면 갱신.

## 계약·불변식

- 주문 능력 0: 어떤 스크립트도 주문을 내지 않는다. KIS 를 쓰는 것은 read-only probe와 `analyze_stock` 계열이며 `env/trade.env` + `TraderEnvGuard.check` 를 거친다.
- probe는 1회성 read-only다 — 상태 원장을 쓰지 않는다.
- 러너 기동/정지는 `restart_bot` 하나로만 한다(PID 원장·중복 spawn 거부·즉사 감지·로그 로테이션 소유).
- 비밀 값은 출력하지 않는다(`audit_env_contract`는 키 이름만 검사).

## 테스트

`tests/unit/` 중 이 디렉터리의 모듈을 여는 파일 41개(`from scripts.…` 직접 import 13 + `importlib.spec_from_file_location` 로드 28) — `test_stock_analysis_worker_surface.py`, `test_stock_analysis_worker_bar_integrity.py`, `test_us_core_screen_worker_slot.py`, `test_stock_desk_launcher.py`, `test_prompt_drift_audit.py` 계열.
