---
type: research
status: final
date: 2026-09-15
owner_id: S2-B ③
source: session 8517b372 scratchpad/s2b/R3_runner.md
---

# R3 — US 스캔의 러너 21:00 KST 슬롯 이관 사실 지도 (읽기 전용 조사)

조사 범위: `stockbot/app/runner.py` · `stockbot/app/us_scan_runner.py` · `stockbot/app/us_shadow_runner.py` ·
`scripts/ops/stock_analysis_worker.py` · `scripts/ops/stock_desk.py` · `scripts/restart_bot.py` ·
`STRATEGY.md` · `PLAN.md` · `tests/unit/*` · 운영 로그·원장 mtime probe. 코드 수정 0.
※ 아래에서 "트레이드 env 파일" = 저장소 `env/` 아래 trade env(값·키 목록은 보안 규칙상 미판독).

## 1. KR 스캔 슬롯 메커니즘

| 요소 | 파일:줄 | 동작 |
|---|---|---|
| 슬롯 표(SSOT) | `stockbot/app/runner.py:140-163` | `(key, mode, start_HHMM, expiry_HHMM)` 6개. 149 `premarket_early/PREMARKET/630`, 158 `premarket/PREMARKET/800`(둘 다 expiry=`_PREMARKET_LATEST_START_HHMM`=810), 159 `orb0906/INTRADAY/906-1000`, 160 `intraday1/1000-1130`, 161 `intraday2/1130-1520`, 162 `measurement/MEASUREMENT/1610-2359` |
| 시각·tz | `runner.py:1087`, `:57` | `datetime.now(_KST)`. `_KST` = `markets/kr/calendar/market_session.KST` SSOT. 슬롯 값은 KST HHMM 정수 |
| 실행 스레드 | `runner.py:800`(`_ScanScheduler`), `:1607-1611` | 데몬 스레드 `name="scan"`, 1분 tick(`:1099 self._wait(60.0)`). 절전 정책 비적용(`:31-34` 주석) |
| 요일 게이트 | `runner.py:1093` | `now.weekday() <= 4` (KST 평일). **KR 휴장 판정 없음** — 휴장은 스캔 프로파일 강등이 담당 |
| 슬롯 진입 판정 | `runner.py:934-956` | done 마커 존재 → skip · `tries>=3` → skip · `now<start` → skip · `now>expiry` → done 마커만 찍고 `window_elapsed` 기록 |
| 중복 방지(lock) | `runner.py:836-837`, `:825` | `<DATA_STATE_DIR>/scan_markers/scan.<key>.<YYYYMMDD>.done` 파일 마커(재기동 생존). 별도 OS lock 없음. 한 tick 에 한 슬롯만(`:1093-1097` break) |
| 재시도 | `runner.py:200`, `:958-996` | 예외 3회까지 재시도(in-memory `_tries`), give-up 시 **done 마커 미기록**(재기동하면 재시도) + `log.critical scan_slot_gave_up` + alert |
| 영수증 | `runner.py:839-865`, `:996` | `scan.<key>.<date>.status.json`(`schema=scan_slot_status.v1`) — `surface_export.py:2651` 이 표면으로 소비 |
| 실행 본체 | `runner.py:1019-1043` | `mode=="MEASUREMENT"` → `execute_measurement_scan`, 그 외 → `resolve_runnable_scan_profile(mode)` + `execute_live_scan`. **KR 전용 분기만 존재** |
| 스캔 후 후속 | `runner.py:96`, `:998-1016` | mode ∈ {PREMARKET,INTRADAY} → Shadow 승인 매니페스트 재발행 요청 |
| 마커 청소 | `runner.py:890-931`, `:167` | KR done/status + **US 마커(`us_scan.*.done` 등)** 14일 보존 청소. US 마커 경로 해석은 워커 규칙 복제(`:863-889`) |
| 절전 wake | `runner.py:1505-1508` | `_SCAN_SLOTS` 의 start 전량을 idle wake 시각으로 주입 → 슬롯 추가 시 자동 반영 |
| 테스트 | `tests/unit/test_runner.py:1014-1140`, `tests/unit/test_idle_policy.py:37,167-175` | 슬롯 표 계약(장전 예산·늦은 부팅)·wake 배선 잠금 |

## 2. US 스캔 진입점 (`stockbot/app/us_scan_runner.py`)

| 항목 | 사실 | 근거 |
|---|---|---|
| env 파일 | `resolve_env_file()` = 트레이드 env(없으면 paper env) — **상대경로, cwd 의존** | `us_scan_runner.py:117-121`, `:150` |
| 부트 가드 | `TraderEnvGuard.check(settings)` — 러너와 동일 가드 | `us_scan_runner.py:151` / `runner.py:1481` |
| 필수 env 키 | **없음**. 전부 기본값 있는 knob: `US_SCAN_{MIN_PRICE_USD,MIN_ADV_USD,TOP_N,SWING_TOP_N,EVENT_TOP_N,EXCLUDE_ETF,YF_PERIOD,YF_BATCH,INTRADAY_PROBE_TOP_N,INTRADAY_TOP_N,FACTOR_TOP_N,FACTOR_HISTORY_DAYS}` · 경로 오버라이드 `US_DATA_{OBSERVE,STATE,LEDGER}_DIR`, `DATA_STATE_DIR` | `:94-114`, `:155-164` |
| KIS 키 | 분봉 enrichment 에서만 `build_us_quote_client`(KIS_QUOTE_* 우선 → 없으면 paper 주키, 계좌 없음). **REGULAR 국면에서만 호출** | `:203`, `markets/us/sources/kis_us_quote_feed.py:87-91`, `strategies/us_scan.py:981` |
| 외부 소스 | NASDAQ 심볼 디렉터리(keyless) · yfinance 벌크 · nasdaq screener 섹터 · SEC 8-K 색인은 **디스크 판독만** | `:175-190`, `:265-270` |
| 프로세스 | 현재는 워커가 띄우는 one-shot 자식 프로세스 | `stock_analysis_worker.py:4154-4160` |
| 중복 방지 | `<US state>/.us_scan.lock` 배타 락, 실패 시 "skip duplicate" + **exit 0** | `:163-167` |
| 산출 모드 | 국면에서 파생: PRE→`PREMARKET`, REGULAR→`INTRADAY`, AFTER/CLOSED→`CLOSE` | `strategies/us_scan.py:124-127,762-764` |
| 산출 파일 | `<US observe>/candidates/US_<MODE>_<YYYY-MM-DD>.json` + `<US ledger>/observe/us_intraday_evidence-<date>.jsonl` + OHLCV 원장 + breadth 원장 | `:168`, `:158-162`, `:257-263` |
| 소비자 | ① `us_shadow_runner._latest_candidate_file`(`US_*.json` mtime 최신 1건) ② 대시보드 `UsObserveReader`(`surface/dashboard/app.py:971`) ③ 워커 `_update_us_watchlist_from_scan`(`stock_analysis_worker.py:4047`) | `us_shadow_runner.py:244-251,795` |
| 소요시간 실측 | 09-14 INTRADAY: 시작 `pit_cutoff` 16:15:15Z → `us_scan done` 16:26:46Z = **11분31초**. 09-14 PREMARKET: yf bulk 종료 08:06:39Z → done 08:11:41Z(시작 라인 회전 유실, ≥8분) | `data/us/ledger/observe/us_intraday_evidence-2026-09-14.jsonl`, `data/observe/stock_analysis_worker.log:131057`, `.log.1:178056-178062` |
| 실제 PRE 실행 시각 | 최근 PREMARKET 후보 파일 mtime = **17:11~17:20 KST**(=04:00 ET 직후 첫 사이클) | `data/us/observe/candidates/US_PREMARKET_2026-09-0*.json` |

## 3. 워커의 US 스캔 슬롯

| 항목 | 파일:줄 | 내용 |
|---|---|---|
| 기동 | `stock_analysis_worker.py:5300` → `:4196-4203` | 데몬 스레드 `desk-us-scan` |
| 주기 | `:390`(`_US_SCAN_CHECK_SEC=300.0`), `:4187-4193` | 5분마다 `_refresh_us_scan_once`, 예외는 stderr 만 찍고 계속 |
| 슬롯 판정 | `:3972-4009` | `UsTradingCalendar.is_open_day() is not True` → None · PRE→`PREMARKET` · REGULAR→`INTRADAY`+지난 최신 슬롯(`US_SCAN_INTRADAY_SLOTS` prior `10:00,11:30,14:00` ET, `:3895`) · AFTER/20:00 ET 후 CLOSED→`CLOSE` |
| 게이트 | `:4135-4147` | PRE/CLOSE = 산출 파일 유효성(`US_<mode>_<date>.json`, 만료 = 대상세션 20:00 ET, `strategies/us_candidate_writer.py:134-145`) · INTRADAY 만 슬롯 마커 추가 |
| 명령행 | `:4154-4156` | `[<repo python>, "-m", "stockbot.app.us_scan_runner"]` (+ INTRADAY 면 `--slot HHMM`) |
| env 파일 | `:335`, `:482-486` | 워커 판정은 트레이드 env, 자식도 같은 파일을 스스로 로드 |
| 타임아웃 | `:4157-4159` | **없음**(`run_without_console(..., capture_output=True, text=True)` — timeout 인자 미전달) |
| 부수 효과 | `:4047`, `:4176-4185` | `_update_us_watchlist_from_scan`(구 `us_scan:*` 전량편입 마이그레이션 + stale/prune) + `us_watchlist_policy.v2.*` 마커 |
| 제거 시 영향 | `:5294-5309` | 다른 슬롯은 전부 독립 스레드(`_start_us_core_screen`·`_start_kr_research_scan`·워치독 등) → **워커 자체는 정상**. 다만 위 watchlist 정책 정리 소비자가 사라지므로 러너 슬롯이 승계해야 한다 |
| 테스트 | `tests/unit/test_stock_analysis_worker_surface.py:1157-1158,2102-2153,1966-2052` | 명령행·슬롯 마커·슬롯 파싱 잠금 — 슬롯 제거 시 동반 수정 대상 |

## 4. 러너 21:00 슬롯 등록에 필요한 최소 변경안

| 파일 | 최소 변경 | 비고 |
|---|---|---|
| `stockbot/app/runner.py:140-163` | 슬롯 1행 추가 `("us_premarket", "US_PREMARKET", 2100, <expiry>)` | 표 순서 = 우선순위. `measurement` expiry 가 2359 라 그 **뒤**에 놓으면 미완 measurement 가 21:00 을 선점(§5-①) |
| `runner.py:1019-1043` `_run_scan` | US 모드 분기 추가. 현행 `resolve_runnable_scan_profile(mode)` 는 KR 전용이라 그대로 태우면 실패 | `us_scan_runner.main()` 재사용 시 `resolve_env_file()` 이 cwd 의존 + env 재로드 고정(`:150`) → `settings` 를 받는 진입점이 필요 |
| `runner.py:96` | `_MANIFEST_REPUBLISH_SCAN_MODES` 에 US 모드 **넣지 않는다** | KR Shadow 매니페스트와 무관 |
| `runner.py:1093` | 요일 게이트 외에 **US 개장일 게이트** 추가 필요(`UsTradingCalendar.is_open_day`, 규칙계산·네트워크 0 — `markets/us/calendar/us_calendar.py:1-22`) | 없으면 US 휴장일에 국면이 CLOSED → `US_CLOSE_<date>.json` 오라벨 산출 |
| `scripts/ops/stock_analysis_worker.py:5300`/`:4100` | 슬롯 제거 **또는** 21:00 이후 폴백으로 축소 + `_update_us_watchlist_from_scan` 승계 | §5-⑤⑥ |
| `STRATEGY.md:275` / `PLAN.md:33`(STR-13) | 문서는 이미 "현행 워커 PRE 슬롯 → 21:00 고정"을 STR-13 로 예고 — 상태 갱신만 | |

**러너 env 충분성**: 러너는 `scripts/restart_bot.py:43,53,149` 로 `-m stockbot.app.runner --env-file <트레이드 env>` 기동되고, us_scan_runner 도 **같은 트레이드 env + 같은 TraderEnvGuard** 를 쓴다 → 부족한 키 이름 **0**(us_scan_runner 필수 키 0, §2). 단 그 파일의 실제 키 존재 여부는 보안 규칙상 판독 차단 = `미확인`.

## 5. 차단 요인·반증

① **슬롯 우선순위 충돌** — `measurement`(1610-2359)가 그날 미실행/실패 상태면 21:00 tick 에서 먼저 트리거되고 `_run_cycle` 이 break 한다(`runner.py:1093-1097`). US 슬롯을 measurement **앞**에 놓거나 measurement expiry 를 좁혀야 21:00 정시성이 보장된다.
② **시간 예산·자원** — US 스캔 실측 11분31초(§2)이며 6,173 심볼 × 2년 yfinance 벌크를 러너 프로세스 메모리에 올린다. KR 스캔이 같은 스레드에서 32~50분 도는 선례가 있어(`runner.py:124-126`) 시간 자체는 문제없으나 **RSS 증가량은 미측정 = 미확인**. 21:00 에는 KR 슬롯이 없어 스레드 경합 0.
③ **KIS 레이트리밋** — 21:00 KST = 08:00 ET(EDT)/07:00 ET(EST) = 항상 PRE 국면(`markets/us/calendar/us_session.py:36-40`). PRE 에서는 `load_intraday` 미호출(`strategies/us_scan.py:981`) → **스캔의 KIS 호출 0**. 같은 러너의 US shadow 스레드가 상시 폴링 중이나(`runner.py:1583-1596`) 스캔이 KIS 를 안 쓰므로 충돌 없음.
④ **DST** — 세션 경계는 ET 벽시계 + zoneinfo(하드코딩 없음, `us_session.py:11-12`). 21:00 KST 는 EDT/EST 어느 쪽이든 PRE(04:00-09:30 ET) 안이다. 단 **현행 워커 PRE 는 04:00 ET 직후(17:00~17:20 KST)에 이미 돈다** — 21:00 이관은 실측상 **약 4시간 지연**이며 us_shadow 후보 등록 시점도 함께 늦어진다(이관의 실제 비용).
⑤ **이중 실행** — 워커 PRE 슬롯을 남기면 17시에 먼저 돌아 산출이 유효해지고 21:00 러너 슬롯이 같은 파일을 덮어쓴다(벌크 2회). `.us_scan.lock` 경합 시 한쪽은 **아무것도 쓰지 않고 exit 0**(`us_scan_runner.py:163-167`)이라 "성공처럼 보이는 무산출"이 생긴다 — 워커는 바이트 다이제스트로 방어하지만(`stock_analysis_worker.py:4165-4174`) 러너 슬롯에는 그 방어가 없어 done 마커만 찍고 그날이 소진될 수 있다.
⑥ **가용성 반증** — 러너 워치독 재기동은 **진입 스위치가 열려 있을 때만** 일어난다(`stock_analysis_worker.py:4699-4705`, 가동 요구 창 = US 개장일 16:30~익일 06:00 KST 이므로 21:00 은 창 안). 자동매매 OFF 상태에서 러너가 죽으면 US 스캔이 통째로 멈춘다. KR 은 이 위험 때문에 워커에 러너-OFF 폴백(`:5299 _start_kr_research_scan`)을 두고 있다 — US 도 같은 폴백 유지가 대칭적이다.
⑦ **후속 소비자 계약** — us_shadow_runner 는 후보를 mtime 최신 1건으로만 고른다(`us_shadow_runner.py:244-251`). 워커 INTRADAY 슬롯(23:00/00:30/03:00 KST)이 계속 돌면 21:00 산출은 개장 후 곧 최신 자리에서 밀린다 — 현재도 동일한 기존 거동이며 이관과 독립.

## 6. 미확인

- 트레이드 env 파일의 실제 키 목록·값(보안 규칙으로 판독 차단). US 스캔 필수 키가 0이라 논리상 충족이나 실측 아님.
- US 스캔 프로세스의 RSS/피크 메모리 — 로그·원장에 기록 0. 러너 in-process 편입 판단의 핵심 수치인데 측정 경로가 현재 없다.
- PREMARKET 국면 스캔의 총 소요(로그 회전으로 시작 라인 유실). 시작·끝이 모두 남은 표본은 INTRADAY 1건(11분31초)뿐.
- 21:00 KST 시점의 yfinance/NASDAQ 디렉터리 응답 가용성 — 현행 실행 시간대(17시대·23시대)와 달라 무측정.
- `_run_scan` 에 US 분기를 넣었을 때 `tests/unit/test_us_layer_boundary.py`·`test_process_boundary.py` 통과 여부(테스트 미실행).
