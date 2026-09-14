---
type: research
status: final
date: 2026-09-15
owner_id: S2-B ②
source: session 8517b372 scratchpad/s2b/R2_risk.md
---

# R2 — KR RiskEngine ↔ US 리스크 경로 1:1 매핑 (읽기 전용 조사)

조사 범위: `stockbot/risk/` 전체 · `stockbot/app/runtime/order_loop.py` · `shadow_lifecycle.py` ·
`stockbot/app/{runner,us_shadow_runner,us_order_runner}.py` · `stockbot/portfolio/{us_cash_ledger,us_portfolio,equity_curve}.py` ·
`stockbot/execution/us_shadow_book.py` · FX alias 전역 grep · `STRATEGY.md`·`PLAN.md` · `tests/unit`.
판정 층 표기: ①문서의도 ②정적등록 ③테스트배선 ④런타임조립.

## 1. KR RiskEngine 계약

| 구성 | 파일:줄 | 입력 | 기준값 | 호출자(층④) |
|---|---|---|---|---|
| `RiskParams` | `stockbot/risk/risk_engine.py:40-160` | env 주입 | spread 0.5% · daily_loss 2.0% · cum_DD 8.0% · min_rr 1.5 · liq_buffer 3% · gross 100% · **heat 6.0%** · stop DAY 3%/SWING 8% · minRR DAY 2.0/SWING 3.0 · max_positions None | `order_loop.py:771` `RiskEngine(risk_params)` |
| `RiskEngine.evaluate` | `risk_engine.py:191-223` | `RiskContext`·`PortfolioState`·rr_ratio | hard block 1건이면 즉시 종료 | `order_loop.py:3631`(사다리), `order_loop.py:4455`(단일 진입) |
| hard block 체인(18) | `risk_engine.py:229-258` | — | kill → data_quality → equity_stale → proposal → stop_loss → stop_width → min_rr → duplicate → max_pos → gross → heat → daily_loss → cum_DD → spread → liquidity → disclosure → rr → liq_buffer | 동일 |
| 코드 목록 | `stockbot/risk/models.py:13-53` | — | 17종 `HardBlockCode` | — |
| `PortfolioState` | `models.py:66-105` | `account_equity`(주석 "in KRW", :73) · `gross_exposure_krw` · `open_risk_krw` · `daily_pnl_pct` · `cumulative_drawdown_pct` · `equity_source_stale` | 전 금액 필드 `_krw` 접미사 | `order_loop.py:4482-4504`, `:3648-3659` |
| NAV/자본 산출(live) | `order_loop.py:4941` `get_balance_and_equity()` → `:4944 account_equity = live_equity`; 실패 시 양수 fallback + `equity_stale=True`(`:6065-6067`) → `EQUITY_SOURCE_STALE` | 실계좌 KIS 잔고 | KRW | order_loop |
| NAV(shadow) | `shadow_lifecycle.py:787` `_nominal_equity = nominal_equity_for_shadow_budget(...)`, `:1457` `eq_now = _nominal_equity + _realized_net_total_krw` | 명목자본 | KRW | observe_loop |
| 판정식 SSOT | `stockbot/risk/portfolio_gates.py:35-52` (`daily_loss_breached` ≤ −limit · `cumulative_drawdown_breached` ≥ · `portfolio_heat_breached` ≥ · `gross_exposure_breached` >) | 스칼라 in/out | — | RiskEngine + shadow 양측 |
| allocator | `portfolio_allocator.py:31` `_DEFAULT_PORTFOLIO_RISK_BUDGET_PCT = 6.0`, `:83 allocate_portfolio`, `:181 allocator_cap_for_entry` | 축소 전용(cap-dict) | heat 6%와 동일 상수 | `order_loop.py:4338-4362`, `shadow_lifecycle.py:89` |
| kill switch | `risk/kill_switch.py:24-107`(fail-safe ACTIVE·수동 해제), 경로 `order_loop.py:381 _KILL_SWITCH_FILE="kill_switch.json"` + `:7720 KILL_SWITCH_PATH` override → **KR state root** | — | — | order_loop, `surface_export.py:2595` |
| 부가 게이트 | `trading_arm.py`(세션 arm, fail-closed) · `entry_freeze_gate.py`(ENTRY 차단 ∧ EXIT 무조건 허용) | — | — | order_loop |

## 2. US 리스크 경로

| 기능 | 파일:줄 | 규칙(수치) | 상태 파일 | 호출자(층④) |
|---|---|---|---|---|
| US kill switch | `risk/us_kill_switch.py:24-73` (KR 미러·fail-safe ACTIVE) | — | `data/us/state/kill_switch.json` (`us_order_runner.py:84,838-840` · `us_shadow_runner.py:159,722`) | live·shadow 양쪽 |
| shadow 총 노출/리스크 cap | `us_shadow_runner.py:895-898` | gross `US_SHADOW_MAX_GROSS_PCT` 100% · **open risk `US_SHADOW_MAX_OPEN_RISK_PCT` 2.0%** | — | `us_shadow_book.register_scenarios` (`us_shadow_book.py:632-671`) |
| live 총 노출/리스크 cap | `us_order_runner.py:631-632` | gross 100% · open risk 2.0% | — | `_entry` |
| live daily-loss / DD | `us_order_runner.py:480-499`, 임계 `:739-740` | **daily 3.0%** · **DD 10.0%** (KR 2%/8%와 불일치) | `us_cash_ledger` anchor·peak | `_tick` → breach |
| auto-kill | `us_order_runner.py:800-807` | `US_LIVE_AUTO_KILL` 기본 ON → breach 시 `UsKillSwitch.activate` | 위 kill 파일 | `run_us_order_loop` |
| 진입 게이트 | `us_order_runner.py:752-773` | REGULAR ∧ ¬kill ∧ ¬breach ∧ ¬BLOCKING ∧ ¬ghost | — | `_tick` |
| 자본 원장 | `portfolio/us_cash_ledger.py:36-163` | cash+Σqty·mark(USD) · `can_afford` BP 게이트 · anchor/peak durable | `data/us/state/us_cash_ledger.json` | `us_order_runner.py:844-848` |
| shadow 자본 | `us_shadow_runner.py:814` `US_SHADOW_EQUITY_USD` 기본 100,000 USD(고정) · `scenario/us_scenario.py:48-62` risk/trade 0.5%·max_position 20% | 원장 무연동 | `us_shadow_book.json` | `us_shadow_runner.py:1275` |
| 연구 포트폴리오 | `portfolio/us_portfolio.py:26-28,142` 목표비중 4%·단일종목 10%·`"currency":"USD"` 고정 | 주문 불가(문서 :1-6) | `us_portfolio_targets.v1` | 분석 워커 |
| 런타임 격리 | `app/runner.py:1578-1592` 주석 "US Shadow is a **separate capital track**" + 별도 스레드 2종 | — | — | trade 러너 |

## 3. 대응표

| 항목 | KR | US | 판정 | 차이 1줄 |
|---|---|---|---|---|
| kill switch | `kill_switch.py` | `us_kill_switch.py` 별도 클래스·**별도 파일**(같은 파일명, 다른 루트) | PARTIAL(④) | 한쪽 kill 이 다른 쪽 진입을 못 막는다 |
| daily loss | 2.0% hard block(`risk_engine.py:44`) | live 3.0%(`us_order_runner.py:739`), **shadow 없음** | PARTIAL(④) | 임계 불일치 + shadow 미배선 |
| 누적 DD | 8.0% hard block | live 10.0%, shadow 없음 | PARTIAL(④) | 동상 |
| heat(총-R) | 6% equity, RiskEngine hard + allocator | open risk 2% USD(별도 분모) | PARTIAL(④) | 분모가 달라 합산 불가 — 합계 최대 8%R |
| gross 노출 | 100% equity | 100% USD equity | PARTIAL(④) | 통화·분모 분리 |
| 1R 사이징 | 0.5%×등급배수(`STRATEGY.md:145`) | 0.5% 고정(`us_scenario.py:53`) | PARTIAL | 등급배수 US 미적용 |
| hard block 17종 | `models.py:13-53` | US 경로에 `HardBlockCode` 소비 0건(`RiskEngine` import 0 — grep `from stockbot.risk` 결과 US 파일은 `us_kill_switch` 만) | MISSING(②③④) | US 는 RiskEngine 미사용 |
| 통합 NAV | 없음 | 없음 | MISSING | 대시보드 표시 합산만 존재(§4) |
| KR:US 7:3 | `STRATEGY.md:32` 의도만 | — | MISSING(①만) | grep `KR:US\|market_allocation\|MARKET_SPLIT\|target_kr_pct\|70/30` (stockbot/**/*.py) 0건 |

## 4. FX 환율 현황 (검색: `usdkrw|usd_krw|fx_rate|exchange_rate|환율|krw_per_usd`, 전 repo)

| 소스 | 파일:줄 | 주기·stale 규칙 | 소비자 |
|---|---|---|---|
| Yahoo `KRW=X` 실시간 | `markets/kr/sources/night_market.py:160 USDKRW_YAHOO_SYMBOL`, `:1333-1334 usdkrw = _finite(fx_row["current"])`, TTL 90s(`:1228,1297`) | 미확보 시 **환산 거부 + `blank_reason`**(`:760-767`, `:836-842`) — 0 강등 금지 | `surface_export.py:4503-4504`(스냅샷), 대시보드 야간행 |
| Yahoo `KRW=X` 일봉 | `analysis/benchmark_race.py:116,874-884` | 미래 환율 금지·forward-fill·`n_stale_tail` 계수(`:469-527`) | 벤치마크 원화 곡선 |
| 스냅샷 재사용 | `surface/dashboard/app.py:1198-1216` `_surface_usdkrw` → `kr_night_live.usdkrw` → `macro_kr.usdkrw` 폴백, "Dashboard never fetches FX itself" | 없으면 None | `account_reader.py:79,139-148`(KR+US → KRW 합산, 없으면 `status:"UNSUPPORTED"`), `toss_account_ledger.py:633-660`(`convert_usd_to_krw`, `fx_basis:"CURRENT_USDKRW"`) |

- **리스크 경로 FX 소비자 = 0건**: `stockbot/risk/`·`order_loop.py`·`us_order_runner.py`·`us_cash_ledger.py`·`us_shadow_book.py` 에 위 alias 매치 0(위 grep 범위 기준).
- KIS·ECOS 환율 수집 코드는 확인한 범위에서 미발견(`ecos_macro.py` 는 매치되나 매크로 지표 축 — 리스크 미소비).

## 5. 통합 차단 요인(반증 근거)

| # | 차단 요인 | 근거 |
|---|---|---|
| B1 | RiskEngine 금액 필드가 **KRW 하드코딩** — `account_equity`(KRW 주석), `gross_exposure_krw`, `open_risk_krw`, `committed_notional_krw/risk_krw` | `models.py:73,87,94,144-145` |
| B2 | US 장부에 통화 필드 없음(USD 암묵) — `us_cash_ledger` 전 필드 `*_usd`, 스키마 `us_cash_ledger.v1` | `us_cash_ledger.py:40-44,78`. **산출물 실측**: `data/us/state/us_shadow_book.json`(`us_shadow_book.v2`) 안에 `currency`·`usdkrw`·`fx_rate` 키 **0건**, 금액은 `plan_total_risk_usd` 등 접미사로만 통화를 표현 |
| B3 | KR 원장에 시장·통화 축 없음 — 자본 버킷은 CORE/SATELLITE 2종뿐 | `shared/contracts/portfolio_ledger.py:126-137` |
| B4 | 자본 분모 3개 독립 — live KIS 잔고(`order_loop.py:4941`) · shadow 명목(`shadow_lifecycle.py:787`) · US 고정 100k USD(`us_shadow_runner.py:814`) | 동일 |
| B5 | kill 상태 파일명 충돌 위험 — 양쪽 `kill_switch.json`, 루트만 다름(KR `KILL_SWITCH_PATH` override 존재) | `order_loop.py:381,7720` vs `us_order_runner.py:84,838` |
| B6 | 임계 불일치(2%/8% vs 3%/10%) — 통합 시 어느 쪽을 채택할지 owner 결정 필요 | `risk_engine.py:44,52` vs `us_order_runner.py:739-740` |
| B7 | 거래일 축 분리 — `market_trading_date("US", ...)`(`us_order_runner.py:858`) vs KR anchor(`shadow_lifecycle.py:1288`); daily anchor 를 언제 롤할지 미정의 | 동일 |
| B8 | US shadow 에 daily-loss/DD 게이트 자체가 없음(grep `daily_loss|drawdown|DAILY_LOSS|DD_` → `us_shadow_runner.py`·`us_shadow_book.py` 0건) | — |
| B9 | 프로세스 조립이 "별도 자본 트랙"을 전제로 주석·스레드 분리 | `app/runner.py:1578-1592` |

## 6. 권장 최소 변경안(후보 — lead 판정 대상)

| 순서 | 파일 | 변경 | 비고 |
|---|---|---|---|
| 1 | `stockbot/shared/` 신규 아님 — `markets/kr/sources/night_market.py` 재사용 | FX 판독 함수를 리스크가 부를 수 있는 형태로 노출(스냅샷 직독) | 새 FX fetcher 신설 금지(이중 소스 방지, `benchmark_race.py:114-116` 선례) |
| 2 | `stockbot/risk/models.py` | `PortfolioState` 에 `us_open_risk_krw`·`us_gross_krw`·`fx_rate`·`fx_as_of` additive 필드(default 0/None=비활성) | 기존 호출부 byte-호환(기존 default 관례 `:78,87,94`) |
| 3 | `stockbot/app/runtime/order_loop.py` | PortfolioState 조립부(`:4482`,`:3648`)에서 US 장부 USD 값 × FX 를 `gross/open_risk` 에 가산 | FX None = 가산 불가 → `EQUITY_SOURCE_STALE` 동형 PAUSE 권장(0 강등 금지) |
| 4 | `stockbot/portfolio/us_cash_ledger.py` | `equity_usd()` 를 읽는 read-only 어댑터(러너 밖 판독) | 스키마 무변경 |
| 5 | `us_order_runner.py:739-740` | 임계를 KR `RiskParams` 와 같은 값으로 정렬(2%/8%) 또는 단일 SSOT 주입 | STR-5 와 충돌 검토 필요 |
| 6 | kill 연동 | KR `entry_freeze_gate` 입력에 US kill 판독 추가(반대 방향도) | 파일 2개 유지·판독만 교차 |

## 7. 미확인 영역

- 디스크 실측(`ls`, 2026-09-15): `data/us/state/` 에 **`kill_switch.json`·`us_cash_ledger.json` 없음**(19항목 중 미존재 → US kill 은 fail-safe MISSING=inactive, US 현금원장 미seed = 라이브 미점화). `data/state/`(73항목)에 **`kill_switch.json`·`trading_arm.json` 없음**, `entry_pause.json` 은 존재. 파일 내용·최신성은 미확인(읽지 않음).
- US 라이브 러너(`us_order_runner`)가 현재 가동 중인지 = 미확인(프로세스 probe 미실시). 코드상 `TraderEnvGuard`+게이트 fail-closed.
- `tests/`: `test_risk_engine.py`(77) · `test_portfolio_gates.py` · `test_shadow_risk_gates.py`(35) · `test_kill_switch.py`(19) · `test_us_cash_ledger.py`(11) · `test_us_order_runner.py`(kill/auto-kill 포함) · `test_us_shadow_book.py`(200) 존재 확인. **US kill 을 검증하는 테스트 파일 = `tests/unit/test_us_order_runner.py` 1개**(grep `us_kill_switch` in tests/). 테스트 **실행은 하지 않음**.
- `RiskParams` env 키 로더 실제 주입 경로(`observe_loop.py:207` import 확인, 키 이름 전수 대조는 미실시).
- `data/us/`·`data/ledger/` 전체에 FX 값이 저장돼 있는지 = **미확인**(rg 20s 타임아웃 2회). 확인된 것은 `data/state/company_decision_packets/*`(분석 패킷)에 FX 문자열이 있다는 것뿐이며, 이는 리스크 소비 경로가 아니다. 코드 계층 판정(§4 "리스크 경로 FX 소비자 0")은 소스 grep 근거로 유효하다.
