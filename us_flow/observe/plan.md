# us_flow/observe — 구현 계약 (U2 데이터/캘린더 · U3 스캐너 v1)

> 2026-07-12. 근거 = 같은 폴더 `research.md`(1차출처 확정 사실). 검증 명령·경계 포함 — 그대로 실행 가능.
> 상단 = U2(✅ 완료) · 하단 "U3 구현 계약" 절 = 스캐너 v1.

## 목표 결과 (완료 시 사실로 확인 가능한 상태)

1. 임의 연도에 대해 NYSE 개장일/단축장을 규칙으로 판정하는 순수 캘린더가 존재하고, 2026/2027/2028
   공표 캘린더 pin 테스트를 전부 통과한다(§3-b② early_close 소스 공백 해소).
2. KIS 해외 read-only 3TR(현재가/일봉/분봉)을 공식 verbatim 필드명으로 파싱하는 US provider가 존재하고,
   계약 충실 stub로 전 분기(정상·마감·rt_cd≠0·결측) 테스트된다.
3. "지금 US 세션 phase가 뭔가/최근 완료 거래일이 언제인가"를 캘린더 주입으로 답하는 clock 배선이 존재한다.
4. 전체 pytest 실패 0·ruff clean·KR 커널 diff 0(순수 additive).

## 파일 계획 (신설 4 + 테스트 3 — 기존 수정 0)

### 1. `trade/shared/us_calendar.py` — NYSE 규칙 캘린더 (순수 stdlib·커널 4호)

- `_easter(year) -> date`: Meeus/Jones/Butcher computus(그레고리력). 테스트 pin 2026-04-05·2027-03-28·2028-04-16.
- `us_market_holidays(year) -> frozenset[date]`: 10개 휴일(research §1) + 관측 규칙 —
  고정일 4종(1/1·6/19·7/4·12/25)은 토→전금·일→익월. **New Year's만 토요일 미관측**(Rule 7.2 예외).
  월요일-계열(MLK·Washington·Memorial·Labor)·목요일(Thanksgiving)·Good Friday는 관측 불필요.
- `us_early_close_days(year) -> frozenset[date]`: ①Black Friday(항상) ②7/3(월~목일 때만)
  ③12/24(월~목일 때만) — research §1 3조건 그대로.
- `US_AD_HOC_CLOSURES: frozenset[date]` = 2018-12-05·2025-01-09 (National Day of Mourning —
  W6-f 2026-09-06 실측 확정: 10년 일봉 probe 4종목 전부 결번 + 운영 원장에 `US_20250109.json`
  부재). 임시 휴장 override — 공표 시 추가·P-U2-3. 2016-09 이전 구간은 미열거(백필 시 확인).
- `class UsTradingCalendar`:
  - `is_open_day(self, yyyymmdd: str) -> bool | None` — `TradingDayCalendar` Protocol 만족(구조적).
    주중 ∧ ¬휴일 ∧ ¬ad-hoc → True. 형식 오류 입력만 None(날조 금지 규약 준수 — 규칙 계산은 항상 답함).
  - `is_early_close_day(self, d: date) -> bool` — Protocol 가산 메서드(= §3-b② 해소 지점).
  - `trading_days_between(self, start: date, end: date) -> list[date]` — clock/백필용 열거(양끝 포함).
- 경계: KIS·네트워크·env 의존 0. KR 커널 무접촉.

### 2. `us_trade/observe/providers/kis_us_quote_feed.py` (+ `providers/__init__.py`)

- 상수: `US_PRICE_TR_ID="HHDFS00000300"` `US_PRICE_PATH="/uapi/overseas-price/v1/quotations/price"` ·
  `US_DAILY_TR_ID="HHDFS76240000"` `US_DAILY_PATH="…/dailyprice"` · `US_MINUTE_TR_ID="HHDFS76950200"`
  `US_MINUTE_PATH="…/inquire-time-itemchartprice"` · `US_EXCHANGE_CODES=("NAS","NYS","AMS")`(시세계 정본 —
  research §2·주문계 NASD류 금지).
- `build_us_quote_client(settings, *, http=None, probe_auth=False) -> KisReadOnlyClient` —
  KR `build_quote_client`(kis_quote_feed.py:43) **미러**(trade.observe import 금지 경계 때문·동일 shared
  프리미티브: from_trader_quote_settings→from_quote_settings·token_cache_path(state root =
  `US_DATA_STATE_DIR` 기본)·KisRateLimiter·KisReadOnlyClient). fail-loud(KisConfigError) 동일.
- `@dataclass(frozen) UsQuote`: last·base·diff·rate·tvol·tamt·zdiv(int)·ordy(str) — output verbatim 소스.
  `parse_us_quote(output: dict) -> UsQuote | None`(last 결측/≤0 = None — 데이터 없음 정직 처리).
- `fetch_us_quote(client, symbol, *, excd=None) -> UsQuote | None` — excd 지정 시 단일, 미지정 시
  NAS→NYS→AMS 순회(V2 패턴·rt_cd≠0/KisApiError는 다음 거래소). 전 거래소 실패 = None.
- `fetch_us_daily_bars(client, symbol, *, excd=None, end_yyyymmdd, adjusted=True) -> list[DailyBar]` —
  shared `DailyBar` 재사용. output2 NEWEST-FIRST → **오름차순 정렬 반환**·close≤0 행 제외(휴일 0행) ·
  "최신 = 당일 partial 가능" hazard는 DailyBar docstring 규약 승계(소비자가 latest_completed_us_session으로 절단).
- `@dataclass(frozen) UsMinuteBar`: date(YYYYMMDD)·time(HHMMSS) = **xymd/xhms 현지 ET 정본**(research §2)·
  open·high·low·close(=last)·volume(=evol).
- `fetch_us_minute_bars(client, symbol, *, nmin=1, excd=None, include_prev_day=True, keyb="") ->
  list[UsMinuteBar]` — 단일 호출(NREC=120·PINC=전일포함여부) → 오름차순. **다일 소급 pagination은 v1 제외**
  (KEYB semantics 미실측 = P-U2-1 — keyb 파라미터만 노출·추정 구현 금지).
- 파싱 실패 행 = skip(V2 동형)·envelope rt_cd≠0 = KisApiError 전파 아닌 provider 정책: 현재가 순회는
  continue, 일봉/분봉은 excd 순회 후 빈 리스트(honest-empty) — 분기표는 테스트에 전수.

### 3. `us_trade/observe/us_market_clock.py` — 세션 phase 배선 (glue)

- `us_phase(now: datetime, calendar) -> UsSessionPhase` — ET date 산출 → `calendar.is_open_day`
  (None = Protocol 규약대로 **주중 여부 fallback**) → `calendar.is_early_close_day` 가산 메서드 보유 시
  소비(duck-check·없으면 False) → `us_session_phase(...)` 위임.
- `latest_completed_session(now: datetime, calendar: UsTradingCalendar, *, lookback_days=10) ->
  date | None` — `trading_days_between`으로 창 열거 → `latest_completed_us_session(...)` 위임.
- naive datetime = ValueError(us_session 규약 동형).

### 4. 테스트 (관행 = research §3-F)

- `tests/unit/test_us_calendar.py`: computus pin 3·휴일 전수 pin 2026(10)/2027(10)/2028(9 — 1/1 토
  미관측)·단축장 pin 2026{11/27·12/24}/2027{11/26}/2028{7/3·11/24}·관측 경계(7/4=토→7/3 휴장이며
  단축장 아님·12/25=토→12/24 휴장)·주말 False·ad-hoc override·형식오류 None·Protocol 구조 만족.
  pin 값 출처 = research §1(외부 1차) — V2 테이블은 독립 대조 완료라 중복 인코딩 안 함.
- `tests/unit/test_kis_us_quote_feed.py`: `_StubClient` duck-type(공식 verbatim envelope) —
  현재가(정상·last 결측→None·rt_cd≠0 순회·전실패 None·EXCD 순회 순서)·일봉(NEWEST-FIRST→오름차순·
  close 0 필터·DailyBar 계약)·분봉(xymd/xhms 채택·오름차순)·빌더는 `httpx.MockTransport`(토큰 stub) 1케이스.
- `tests/unit/test_us_market_clock.py`: 정규장/단축장 13:00 경계·is_open_day None→요일 fallback·
  휴장일 CLOSED·latest_completed 위임·naive ValueError.

## 경계 (건드리지 않는 것)

KR 커널(market_session·kr_tick·cost_model·kis/* 기존 파일) diff 0 · trade/observe 등 KR 코어 9계층
무접촉 · order-path/주문 TR 미배선 · 실키 네트워크 호출 없는 테스트(stub/MockTransport만) ·
`data/us/` 물리 생성 없음(U3).

## 검증 명령

```bash
.venv/bin/pytest tests/unit/test_us_calendar.py tests/unit/test_kis_us_quote_feed.py \
  tests/unit/test_us_market_clock.py tests/unit/test_us_layer_boundary.py -q
.venv/bin/pytest tests/ -q          # 전체 회귀
.venv/bin/ruff check trade/ us_trade/ surface/ dashboard/ tests/ scripts/
git diff --stat trade/shared/market_session.py trade/shared/utils/kr_tick.py \
  trade/shared/quant/cost_model.py trade/shared/kis/   # = 빈 출력(additive 증명)
```

## 완료 조건 / 잔여 귀속

- 완료 = 목표 결과 1~4 전부 + quant-reviewer 검수(scanner-측·자체 스택) + README.md(완료 설명) 작성.
- 잔여 위험 귀속 = research §4 probe 표(P-U2-1 분봉 커서→U3·P-U2-2 rate 합산→U3·P-U2-3 임시 휴장→U5
  무인 방어 + 연 1회 캘린더 대조) — 전부 소유 트랙 지정 완료(공지-only 아님).

---

# U3 구현 계약 — 스캐너 v1 (유니버스→gate→scout→후보 쓰기)

> 2026-07-12. 근거 = research §5(스크리닝 TR verbatim·probe 실측·내부 판정)·전역 research §1(철학 —
> 넓은 그물·모멘텀 1급)·§3-§4(팩터 prior)·§3.6(demeaned-rank 결합). prior-first: 가중은 문헌 ordinal
> prior(강=2·중=1·보조=0.5 매핑)로 즉시 채우고 shadow에서 조정([[feedback-kill-measure-first-20260702]]).

## 목표 결과 (완료 시 사실로 확인 가능한 상태)

1. US 유니버스 빌더: **거래대금순위(HHDFS76320010) 주축 + 조건검색(HHDFS76410000) 보조 필터 축**
   3거래소 2축 합집합(라이브 실측 재설계 — research §5-F: 조건검색은 100행 가격내림 캡) ·
   펀드/ETP ename 휴리스틱 제외(기본 on) · 절단/빈 축/펀드 drop 전부 표면화 · 거래대금 내림차순
   target cut.
2. 데이터품질 게이트(bars finite/positive·high≥low·staleness·**완료봉 절단 = look-ahead 차단**) +
   유동성 게이트(USD 임계·env 노출)가 존재하고 분기 전수 테스트된다(L3 해소).
3. 일봉 BYMD-커서 pagination(`fetch_us_daily_bars_paged` — date-dedupe·경계 포함 실측 반영)으로
   모멘텀 12-1에 필요한 ≥252봉 이력을 조립한다(L4 일봉 해소).
4. scout가 통화중립 신호 5종(모멘텀 12-1·RVOL20·52w-high 근접·저변동 126d·gap%)을 계산하고
   demeaned-rank 결합(ordinal prior 가중)으로 context/intraday/swing 점수를 산출한다 —
   **신호 부재 = absent 중립**(무벌점·selection-conditioned 편향 방지, KR 랭킹 주입 규약 동형).
5. 후보 상위 N을 `candidate.v1` 계약으로 쓴다: market="US"·scan_mode(us_phase 매핑)·trading_date =
   market_trading_date("US")·expires = ET 20:00(애프터 종료)·provenance(run_id)·쓰기 직전
   parse_candidate_file round-trip self-validate·atomic write·경로 = `data/us/observe/candidates/`.
6. 수동 러너(`python -m us_trade.infra.us_scan_runner`)로 1회 스캔이 end-to-end 실행 가능하다
   (env 로드 + TraderEnvGuard + read-only client — 주문 능력 0).
7. 전체 pytest 실패 0·ruff clean·KR 커널/코어 diff 0(순수 additive) + 경계 테스트 재통과.

## 파일 계획 (전부 us_trade 신설 + provider 1건 additive 확장)

| 파일 | 내용 |
|---|---|
| `us_trade/observe/providers/kis_us_screener.py` | 스크리닝 TR 2종 — 조건검색(params 빌더·천 단위 변환) + **거래대금순위 pbmn**(`fetch_us_trade_pbmn`) · `UsScreenRow` 단위 정규화 파서(turnover=USD·mcap=천USD 실측) · 펀드/ETP ename 휴리스틱(`is_probable_fund`) · honest-empty·crec/trec 표면화 |
| `us_trade/observe/providers/kis_us_quote_feed.py` | **additive**: `fetch_us_daily_bars_paged`(BYMD 커서 루프·date-dedupe·excd 고정·max_pages) — 기존 함수 무변경 |
| `us_trade/observe/us_universe.py` | `UsUniverseParams`(검증)·`build_us_universe`(3 EXCD 합집합→dedupe→거래대금 내림차순→cut) |
| `us_trade/observe/us_gates.py` | `check_us_bars_quality`(L3 전수·완료봉 절단)·`check_us_liquidity`(price/mcap/turnover USD 임계) — 판정+사유 |
| `us_trade/observe/us_scout.py` | 신호 5종 순수 산술 + 횡단면 percentile + ordinal-prior 가중 결합 + candidate_types 도출 |
| `us_trade/observe/us_candidate_writer.py` | CandidateItem 조립(옵셔널 최소 — market_cap_krw 미주입)·CandidateFile·self-validate·write_json |
| `us_trade/observe/us_scan.py` | `run_us_scan` 오케스트레이터(유니버스→gate→scout 상위 K 심층→랭크→쓰기·퍼널 카운트 요약) |
| `us_trade/infra/us_scan_runner.py` | 수동 CLI(env 해석·가드·클라이언트·1회 실행·요약 출력) |
| `scripts/probe_kis_us_pagination.py` | (이미 작성) P-U2-1/P-U2-2 probe — 커밋에 포함(실측 기록의 재현 수단) |
| tests | `test_kis_us_screener.py`·`test_us_universe.py`·`test_us_gates.py`·`test_us_scout.py`·`test_us_scan.py`(stub end-to-end + 스키마 round-trip) |

## 파라미터 (전부 env 노출·기본값 = 출처 있는 prior만)

- `US_SCAN_MIN_PRICE_USD=1.0`(NYSE/Nasdaq 상장유지 최소 호가 $1 규칙) ·
  `US_SCAN_MIN_MARKET_CAP_USD=300e6`(V2 페니 컷 실측 운용치 승계 — 조건검색 축 서버측·pbmn 축은
  ADV 게이트가 대체) · `US_SCAN_MIN_TURNOVER_USD=10e6`(운용 파라미터 — 유동성 하한·shadow 조정
  대상) · `US_SCAN_MIN_ADV_USD=10e6`(동일 하한의 20일 평균 로컬 재검) ·
  `US_SCAN_UNIVERSE_TARGET=500` · `US_SCAN_DEEP_LIMIT=150`(심층 이력 조회 상한 — 콜 예산
  150×3콜 ≈ 23s @20/s) · `US_SCAN_TOP_N=25`(후보 통과폭 — 넓은 그물) ·
  `US_SCAN_EXCLUDE_FUNDS=true`(펀드/ETP 제외 — SGOV 실측 편향 차단, research §5-F).
- scout 가중 = ordinal prior 매핑(강=2.0·중=1.0·보조=0.5 — research §4 표: trend/모멘텀 강·
  저변동 강·volume/level 중·liquidity 보조). 코드 상수 + 근거 주석(정밀 수치 날조 금지·shadow 보정).

## 경계 (건드리지 않는 것)

KR 커널·코어 9계층 diff 0(kis_us_quote_feed additive 확장만) · 주문 TR/order-path 미배선 ·
진입 전략/playbook 미주장(allowed_playbooks=() — U4 시드가 채움) · 테스트 실키 없음(stub만) ·
`data/us/` 쓰기는 러너 실행 시에만(테스트는 tmp_path) · env 비밀값 미출력.

## 검증 명령

```bash
.venv/bin/pytest tests/unit/test_kis_us_screener.py tests/unit/test_us_universe.py \
  tests/unit/test_us_gates.py tests/unit/test_us_scout.py tests/unit/test_us_scan.py \
  tests/unit/test_us_layer_boundary.py -q
.venv/bin/pytest tests/ -q
.venv/bin/ruff check trade/ us_trade/ surface/ dashboard/ tests/ scripts/
git diff --stat HEAD -- trade/   # = 빈 출력(KR 커널·코어 무접촉 증명 — provider 확장은 us_trade 소속)
```

## 완료 조건 / 잔여 귀속

- 완료 = 목표 결과 1~7 + quant-reviewer 검수 + README(완료 설명) 갱신 + research §6 열린 항목
  전부 소유 트랙 지정(P-U3-1/2 평일 스모크·P-U3-3 스키마 확장 결정·P-U3-4 U4).

---

# U3b 구현 계약 — 전-유니버스 전면교체 (NASDAQ 상장파일 + yfinance 벌크)

> 2026-07-13 (owner "나스닥 전종목 스캔·전면교체"). 근거 = 라이브 probe 실측(nasdaqlisted 5562·
> otherlisted 7461·yfinance 1.4.0 벌크 40ms/종목·배치200=8s) + 내부/외부 이중트랙 자료조사. §7-9②
> 전면교체(구 KIS 스캔경로 은퇴)·§7-8③ 펀넬 무변경 재사용(데이터소스만 교체·이원화 0).

## 무엇을 왜 바꿨나 (상위 문제 §3-K)

owner 예시 "나스닥 전종목 스캔"이 대표하는 클래스 = **미장 스캔 유니버스가 브로커 rate-limit에
종속돼 좁다**. 인스턴스 2개(둘 다 병목): ①유니버스 소스 = KIS 거래대금순위 100행/거래소 캡
→ NASDAQ 상장파일 전종목(~8000). ②딥스캔 바 = per-symbol KIS 일봉(deep_limit=150) → yfinance
벌크(콜=배치수, rate-limit 무관). 부수효과: cross-section percentile이 상위150 → **전 시장
횡단면**(신호 품질 도약) + 상장파일의 하드 ETF/Test Issue 플래그가 ename 휴리스틱(P-U3-5) 대체.

## 파일 (신설 2 + 변경 2 + 테스트 3 + 은퇴 3)

| 파일 | 내용 |
|---|---|
| `us_trade/observe/providers/nasdaq_universe.py` | 신설 — nasdaqlisted+otherlisted 다운로드(same-day 캐시)·파싱(footer 절단·Test/ETF/특수심볼 필터·`.→-` 정규화)·거래소 매핑·dedupe·counts 표면화 |
| `us_trade/observe/providers/yf_bar_provider.py` | 신설 — 배치 `yf.download`(auto_adjust·group_by=ticker) → DailyBar 어댑터(YYYYMMDD·오름차순·NaN/≤0 drop)·재시도·silent-drop 표면화·download 주입(테스트 offline) |
| `us_trade/observe/us_scan.py` | **전면교체** — `run_us_scan` DI(load_universe/fetch_bars)·펀넬 재사용·deep_limit 제거·gap_pct=바에서 계산 |
| `us_trade/infra/us_scan_runner.py` | 배선 — nasdaq_universe + yf_bar_provider(KIS 클라이언트 미사용, env는 knobs·TraderEnvGuard 유지) |
| tests | `test_nasdaq_universe.py`·`test_yf_bar_provider.py`·`test_us_scan.py`(재작성·DI stub) |
| 은퇴 | `us_universe.py`(build_us_universe) + `test_us_universe.py` 삭제 · `fetch_us_daily_bars_paged`+`_resolve_excd`(kis_us_quote_feed.py) + paged 테스트 제거 |

## env 파라미터 (기본값 = 출처 있는 prior)

- `US_SCAN_MIN_PRICE_USD=1.0` · `US_SCAN_MIN_ADV_USD=10e6`(20일 평균 dollar-vol 유동성 하한 = 유일한
  실질 컷) · `US_SCAN_TOP_N=25` · `US_SCAN_EXCLUDE_ETF=true`(하드 ETF 플래그) ·
  `US_SCAN_YF_PERIOD=2y`(≥252봉) · `US_SCAN_YF_BATCH=200`(probe 실측 ~8s/200).
- 제거된 knob: MIN_MARKET_CAP_USD·MIN_TURNOVER_USD·UNIVERSE_TARGET·DEEP_LIMIT·EXCLUDE_FUNDS
  (KIS 랭킹/서버필터/캡 전용 — 은퇴).

## 경계 (건드리지 않는 것)

KR 커널·코어 9계층(trade/) diff 0(git diff 증명) · us_trade는 trade.shared만 소비 · order-path/KIS
시세 provider primitive(fetch_us_quote/daily/minute) 무변경 · 실 네트워크 호출은 러너/probe만
(테스트 stub) · 실행 중 shadow 무간섭(검증은 scratch 출력).

## 잔여 위험 + 귀속 트랙 (공지-only 아님 — feedback-risk-residual-plan)

- **R-U3b-1 심볼 정규화 잔여 커버리지**: `_classify_symbol` 휴리스틱(우선주 `$`·워런트/유닛/권리 dot-suffix
  제외·class share `.→-`)은 완전하지 않음(rare `.A`≠class 오분류·nasdaqlisted 5자리 우선주 미탐). → 해소 =
  `dropped_special`/`bars_missing` 카운트 관측 + 평일 첫 스캔 오분류 표본 검토. 귀속 = 이 plan §U3b 관측.
- **R-U3b-2 yfinance 신뢰성(비공식 스크레이퍼)**: 429/부분실패/데이터 지연 = shadow 무해(실자본 아님)이나
  스캔 공백 가능. → 해소 = failed_batches/bars_empty 표면화 + `data_quality.status=WARN` + (평일 관측 후
  필요 시) KIS 폴백 또는 curl_cffi 설치 결정. 귀속 = 이 plan §U3b + owner 평일 관측.
- **R-U3b-3 partial today-bar**: yfinance 장중 조회 시 당일 미완료봉 포함 가능 — gate의 look-ahead 컷이
  차단(latest_completed 이후 drop + freshness 강제)하나 야간(pre-market) 스캔이라 실무상 미발생. → 해소 =
  gate 계약(check_us_bars_quality) + 평일 스모크. 귀속 = P-U3-1 평일 스모크.
- **R-U3b-4 라이브 shadow 커토버**: 러너는 다음 스캔 호출부터 전-유니버스 사용 — 실 shadow 커토버는 owner
  게이트(저녁 스캔 재호출). 귀속 = owner 액션(STATUS).
- 정직: `self-reviewed, no cross-model`(scanner-side·측정 측 — Grok은 order-path/점화 예약).

---

# U3c 시드 — 섹터 상대강도(sector-RS) family (owner 승인 2026-07-13 · 다음 세션 = 불타기와 병행)

> 승인만 됨·미착수. 다음 세션에서 자료조사→설계→구현. 불타기 conviction 트랙과 **병행**(시너지 = 강섹터×승자).

**왜**: U3b 전-유니버스로 진짜 시장 횡단면(2758 유동종목)이 열림 → 이제 섹터-RS를 실측 가능. 현 scout는
종목 절대신호만 봐서 **대형주 편향**(실측: written 25 top이 TD/JNJ/SPG/RY 등 대형주 일색). 섹터-RS를 family에
넣으면 대형주 편향 없이 **각 섹터 리더**를 부각하고, 그 자체가 불타기 conviction 입력(강섹터 winner=conviction↑).

## 섹터 매핑 소스 판정 — ★확정 (2026-07-13 · 3트랙 자료조사[내부 researcher + 외부 investigate] + 라이브 probe + 적대 교차검증)

**★소스 = NASDAQ 스크리너 download API** `https://api.nasdaq.com/api/screener/stocks?download=true`
(sector+industry+**marketCap**+volume+lastsale를 **단일 콜로 동시 공급**).

**라이브 probe 실측(오늘 2회 독립 = 0.46s / 1.8s)**: 1콜·**7018행**·응답키 `symbol,name,lastsale,netchange,
pctchange,volume,marketCap,country,ipoyear,industry,sector,url`·sector 커버리지 **89.8%(6302/7018)**·12섹터
(Finance 1582/Consumer Discretionary 1114/Health Care 1084/Technology 778/Industrials 619/Real Estate 289/
Energy 197/Utilities 181/Consumer Staples 148/Basic Materials 143/Telecommunications 104/Miscellaneous 63)·
무료·무키. blank 10.2%(716)=워런트/우선주(`^`)/유닛/SPAC = **우리 유니버스 필터가 이미 제거하는 비-보통주** →
유효 보통주 커버리지 사실상 최상. 동일 nasdaq.com 소스계열(`nasdaq_universe.py`와 심볼 정규화 `.→-` 규칙 공유).

**기각된 후보(근거)**:
- **yfinance `.info`**: 커버리지 100%(20/20)이나 **422~970ms/종목 직렬 → 6962콜 콜드 49분~1.9h + Yahoo 429
  rate-limit**(GH #2614/#2422/#2289). 벌크 우회(`yf.Sector.top_companies`=50행만·`yf.screen`=글로벌노이즈+sector필드 없음)
  전부 부적합. → **갭필 폴백만**(스크리너 miss·신규상장 종목 한정 per-ticker 1회, throttle).
- **정적 GICS CSV(Kaggle/GitHub)**: 지수 구성종목(500~수천)만 커버·갱신 부정기 → 전 유니버스 미포함, 기각.
- **SEC EDGAR SIC**: SIC는 제조공정 기준(시장행태 아님)·GICS 공식 크로스워크 없음(lossy) → 트레이딩 RS 부적합, 기각.
- **FMP 무료**: 250콜/일 한도·키 필요 → 열위, 기각.

## 재사용성 판정 (researcher file:line 확인)

- **RS 엔진 = 완전 재사용**: `trade/observe/market_context/sector_rs.py`(순수·통화중립·"Pure: no I/O").
  `SectorMemberReturn(symbol, sector, cap, return_pct)` 리스트만 만들어 `compute_sector_rs_map`→`SectorRsLookup`에
  투입하면 KR과 동일 로직으로 LEADING/LAGGING·pctile 산출. `market_cap_krw` 필드는 **이름만 KRW·가중치로만 사용** →
  USD cap 그대로 투입 가능(⚠️§3-J: 구현 시 `market_cap`으로 통화중립 리네임 검토 — KR 동반 수정·§6 일괄).
- **분리 필요(KR 결합·재사용 불가)**: `trade/observe/providers/krx_sector.py`(pykrx `get_market_sector_classifications`)·
  `live_providers.py:131-167 build_sector_rs_provider`(pykrx 하드결합) → US 신규 provider로 대체.
- **현 US 펀넬엔 sector·market_cap 둘 다 0** — NASDAQ파일·yf_bar_provider(OHLCV만)·us_scan meta 전 지점 부재.
  → 스크리너 API가 이 둘을 동시 공급하는 것이 결정적(KR "single authed call" 이점을 US에서 재현).

## ✅ 구현 완료 (2026-07-13 attended·opus — 소스 판정 이어받아 배선)

**신설/변경**: ①`us_sector_provider.py`(스크리너 fetch/same-day캐시/파싱·`/`→`.` 클래스주 정규화·blank 섹터=""
격리·`marketCap` 파싱[빈/0/음수→None]·counts 가드·NASDAQ 12 taxonomy SSOT verbatim·member 빌더) ②`sector_rs.py`
**순수엔진 `trade/observe/market_context/`→`trade/shared/quant/` 승격**(us_trade 레이어경계=kernel만 import 준수·
git mv R100 0-diff·KR 무변경·7 importer 일괄) ③`us_scout.score_cross_section` sector_rs family prior 배선
(FAMILY_WEIGHTS `sector_rs`=1.0[중·AMP 2013]·이미 0-100이라 직접 fold·context+swing·**sector 없으면 byte-identical**)
④`us_scan` fail-soft `load_sectors`(fetch/parse 실패→sector RS 부재·scan 무중단)·`_return_pct_nday`(21일·완료봉만)·
market_cap_usd 관통 ⑤`candidate_schema.market_cap_usd`(additive·통화명시·omit-when-absent=KR byte불변) ⑥러너 주입.
**창의(owner 승인) 관통**: NASDAQ 스크리너가 sector와 함께 주는 `marketCap`을 `market_cap_usd`로 후보파일 각인 →
향후 시총-버킷 유동성/사이징 게이트 무료 개통(P-U3-3 해소).
**검증**: quant-reviewer **MERGE-OK**(S0/1/2=0·look-ahead REFUTED·이중정규화 REFUTED·fail-soft byte-identical 확인).
S3 2건 즉시 수정: **S3-1**(rankability floor 불일치 — pctile 발화 임계를 엔진 `min_sectors_for_rank`=3에 정렬,
섹터<3=미발화 neutral·§3-J 미래결합 제거)·**S3-2**(paths.py 잔존 옛경로 주석 정정). 라이브 probe로 대형주 편향
완화 메커니즘 실증(강섹터 소형주 GBR = 메가캡 XOM 동일 sector_rs_pctile=100). 테스트 +26·**전체 pytest 10399
passed·0 fail·ruff clean**. verdict = `self-reviewed, no cross-model`(scanner-side·측정 측).
**남은(다음 트랙)**: 아래 설계잠금 **항목 5 불타기 conviction**(exit_forecast 재타깃)만 미착수 = 별도 세션.
sector_rs 가중은 shadow net-R 실측 전까지 **prior(미검증 edge)** — shadow 커토버 후 보정(잔여위험 d).
US sector_rs 스냅샷 export(대시보드 S7)도 후속.

## 설계 잠금 (구현 슬라이스 계약 — 항목 1~4 ✅완료 / 항목 5 다음 세션)

1. **신규 provider `us_trade/observe/providers/us_sector_provider.py`** — 스크리너 download API fetch(same-day 캐시=
   `nasdaq_universe` 패턴 미러·User-Agent 헤더·counts 표면화로 스키마변경/Cloudflare 감지)·파싱 → `symbol → (sector, market_cap)`
   맵. blank 섹터 = **"Unknown" 버킷 격리(강제 추정 금지·원칙 A)** — RS 계산 제외, 중립.
2. **taxonomy SSOT 1개 못박기(§3-J)** — NASDAQ 12섹터를 **US 섹터 SSOT**로 채택(폴백 yfinance 라벨은 SSOT로 정규화:
   Financial Services→Finance, Healthcare→Health Care 등 매핑표 1곳 고정). 소스 혼용 라벨 불일치 원천 차단.
3. **삽입 지점** — `us_scan.py` quality/liquidity 통과 루프 직후·`score_cross_section` 직전: 통과 종목의
   `(symbol, sector, cap, return_pct[바에서 계산])` cross-section을 모아 US `SectorRsLookup` 1회 구성.
4. **랭킹 배선 = prior로 채움(빈칸 금지·[[feedback-prior-first-not-defer]])** — `score_cross_section`에 `sector_rs` family
   추가하고 sector-momentum 문헌 prior(Moskowitz-Grinblatt)로 FAMILY_WEIGHTS 즉시 채움 → shadow 보정. KR처럼
   `family_scores={}`로 미루지 않음(사이징/랭킹=정책급 → 오프라인 검증[백테·2-lens REFUTE] 선행 후 배선).
5. **불타기 연동** — sector-RS를 불타기 conviction(exit_forecast 엔진 재타깃·청산→승자선별)의 conviction 축으로 주입
   ("강섹터×승자"=피라미드 add 신호). 두 트랙 계약 정합을 착수 시 사전 분리(§3-J).

**반과적합**: sector momentum 문헌 지지(Moskowitz-Grinblatt). 축 상한·상관>0.9 배제·shadow-tune(U3b scout 규율 승계).

**잔여 위험(귀속)**: (a) 비문서 엔드포인트 스키마/Cloudflare 변경 → provider counts 표면화 가드가 흡수(항목 1). (b) blank
섹터 종목 = "Unknown" 격리(항목 1). (c) 12↔11 라벨 매핑 이원화 → taxonomy SSOT 매핑표(항목 2). (d) prior 가중 과적합 →
오프라인 검증+shadow-tune(항목 4). (e) return_pct horizon(KR=1일 vs US 다일 모멘텀) 미정 → 구현 슬라이스에서 확정.
검증 = `self-reviewed, no cross-model`(scanner-side·측정 측).


# SU-6 미장 종목분석 심화 — 현황 + 상세화 계획
> 작성: 2026-08-06 13:36 KST · 코드/실데이터 대조 · **설계 계획(미구현)** · 구현 사실 SSOT는 계속 README
> 권위: 제품 큐 = `flow_V2/PLAN.md` SU-6 · 본 절 = 세부 계약 · 구현 후 사실 = `us_flow/observe/README.md`
> 대표님 방향(2026-08-06): 빈칸을 한계로만 두지 말고 **외부 데이터로 분석을 최대한 꼼꼼히** — 단 KR 등가 위조 금지

---

## 0. 한 줄 목표

미국 종목분석을 **국장 수급 탭을 복제**하지 않고, **미국 시장 정본 축을 더 두껍게** 만들어
“빈 칸 때문에 미흡하다”는 체감을 없앤다. 새 API 신청 없이(보유 키 + 무키 공개) **α·β**를 우선하고,
유료(SIP·stock-loan·options flow)는 **γ 게이트 통과 후**만 검토한다.

성공 정의(완료 시 확인 가능):

1. US 분석 화면의 “수급/ownership 빈 느낌”이 **포지셔닝 패널**(공매·기관·내부자·이벤트)로 대체된다.
2. `investor_flow`·`credit_balance`는 계속 **UNSUPPORTED**(등가 없음)이나, 같은 탭 안에서
   **대체 축 LIVE 카드 ≥4**가 사람 판독 밀도를 담당한다.
3. 새 키 신청 0(α·β). 13F 차분·Form4 타임라인·short 강화·실적 캘린더는 AAPL 실분석으로 검증된다.
4. 13F를 일별 순매수로 변환하거나 신용잔고 칸에 추정값을 넣는 경로가 **테스트로 금지**된다.

---

## 1. 현황 (2026-08-06 실측)

### 1-1. 경로·생산자

| 항목 | 사실 |
|---|---|
| producer | `trade/application/produce_us_company_analysis.py` — KR과 동일 `produce_company_analysis` + US loader 주입 |
| CLI/데스크 | `scripts/analyze_stock.py` · 데스크 검색→분석 워커 |
| 시세/차트 | KIS 해외 read-only: 현재가·일봉 750·1m 원천→1/5/15m exact ChartSeries · live `HDFSCNT0` |
| 스캔(별축) | NASDAQ 유니버스 + yfinance bulk EOD → PRE/CLOSE 후보 (`data/us/observe/candidates/`) |
| 저장 | `data/observe/company_analysis/US_<SYM>.json` · 차트 exact store |

### 1-2. AAPL 기준 섹션 건강도 (실파일)

- analysis_id: `analysis_704abc009d92c1b1ad7fe15c`
- pit_cutoff: `2026-08-06T00:29:22Z`
- missing_capabilities: **`investor_flow`, `credit_balance`만**

| 섹션 | health | 원천 요약 | 밀도 메모 |
|---|---|---|---|
| identity | LIVE | NASDAQ directory+screener | 시총 USD 슬롯 |
| business | LIVE | SEC 10-K Item 1 원문 발췌 | 자동 요약/번역 없음 |
| fundamentals | LIVE | SEC companyfacts | 분기+연간 11기급 |
| valuation | LIVE(파생) | SEC EPS/BPS + 현재가 | PER/PBR 정본 경로 |
| disclosures | LIVE | SEC submissions | 공시 목록+링크 |
| price_bars / charts | LIVE | KIS 일봉·분봉 | 1m/5m/15m pin |
| news | LIVE | Finnhub company-news | 최근 창 |
| consensus | LIVE | Finnhub recommendation | **목표가 무료 403** — 집계만 |
| short | LIVE | FINRA 반월 SI + SEC 주식수 분모 | blank: 기준일 어긋남 가능 |
| short_flow | LIVE | FINRA RegSHO | 장외 공개분만 · loan_rows=0 |
| institutional_ownership | LIVE | SEC 13F bulk | 분기 스냅샷 · 유량 아님 |
| governance | LIVE | Form4 + 13D/G + 자사주/희석 proxy | 이사회 승인·전량 희석 미배선 |
| derived_metrics | LIVE | pin 봉 파생 + CAP_ONLY peer | 동종 시총 순위 |
| ownership | **UNSUPPORTED** | — | 일별 투자자 순매수 등가 없음(13F는 별축) |
| investor_flow | **UNSUPPORTED** | — | 동일 사유 |
| credit_balance | **UNSUPPORTED** | — | 종목 신용 등가 원장 없음 |
| supply_snapshot | 없음/미소비 | — | KR 전용 감각 축 |

### 1-3. 이미 닫힌 SU 트랙 (재구현 금지)

| ID | 내용 | 상태 |
|---|---|---|
| SU-1 | 검색·분석 경로·KIS 시세 골격 | ✅ |
| SU-2 | Finnhub 뉴스·프로필·추천 집계 | ✅ |
| SU-3 | SEC 재무 정본 | ✅ |
| SU-3b | 공시·사업·CAP_ONLY | ✅ |
| SU-4 | 통화 게이트·PBR 정본·데스크 USD | ✅ |
| SU-4b | FINRA/RegSHO/Form4/13D·G/13F | ✅ |
| SU-5 | 시장 refresh 통합·1/5분·US 스캔 운영 | ✅ |

### 1-4. 정직한 한계 (채우지 않는 것)

1. **일별 투자자(외국인/기관/개인) 순매수** — 미국 공개 단일 원장 없음. 13F 차분 ≠ 일별 flow.
2. **종목별 일별 신용잔고** — 공개 정본 없음. 매크로 margin debt ≠ 종목 신용.
3. **Finnhub 증권사별 목표가** — 무료 403 실측. 업그레이드 전 UNSUPPORTED 유지.
4. **yfinance 스캔 WARN** (stale 196·누락 4, run `0055d07b2512`) — 전종목 EOD 스캔 품질 이슈.
   온디맨드 종목분석 정본 경로(KIS/SEC)와 **분리**. 본 SU-6 1순위 아님.
5. **통합 SIP** — KIS 0분지연 피드는 SIP 정본 아님. multi-session probe 전 구매 과장 금지.

### 1-5. 보유 키로 가능한 범위 (새 신청 불필요 · α·β)

env 변수명 존재 확인(값 미출력): `FINNHUB_API_KEY` · `FRED_API_KEY` · `POLYGON_API_KEY` ·
`TIINGO_API_KEY` · `ALPHA_VANTAGE_API_KEY` · `TWELVE_DATA_API_KEY` · `SIM_FIN_API_KEY` ·
`NEWS_API_KEY` + KIS/KIS_QUOTE + 무키 SEC/FINRA.

| 단계 | 새 API 신청 | 비고 |
|---|---|---|
| α | **0** | SEC/FINRA/기존 Finnhub·13F 디스크 |
| β | **0** | 보유 키 소비 확대 · 유효성 probe만 |
| γ | 유료 업그레이드/신규 벤더 가능 | owner 승인 게이트 |

---

## 2. 설계 원칙 (위반 시 SU-6 실패)

1. **KR 슬롯 위조 금지**: `investor_flow`/`credit_balance`/`ownership(일별)`에 추정·13F 일별 변환 금지.
2. **미국 원천 라벨**: 모든 신규 카드는 as-of · source · cadence(일/반월/분기) · 한계 한 줄.
3. **새 칸 우선**: 신용 대신 `stock_loan`(γ) · 순매수 대신 `institutional_delta`·`insider_timeline`·`short_pressure`.
4. **키 없어도 죽지 않음**: fail-soft · SectionUnavailable 사유 문자열 유지.
5. **주문 경로 0**: 분석 심화는 read-only. 주문 클라이언트 주입 금지.
6. **최소 응집**: 화면 밀도 > 새 provider 난립. 이미 LIVE 축을 카드로 승격하는 것을 1순위.

---

## 3. 목표 정보 구조 (US 「포지셔닝」탭)

국장 “수급/신용” 자리 대체. 빈 UNSUPPORTED 두 줄은 **각주**로 내리고, 본문은 아래 카드.

```text
포지셔닝 (US)
├─ Short pressure     FINRA SI% · days-to-cover · 전기 대비 · RegSHO short/total ratio
├─ Institutional      13F 보유 top · QoQ 증감(분기·지연 명시) · manager 수
├─ Insider            Form4 공개시장 P/S 90일 타임라인 · 순매수 요약
├─ Block holders      Schedule 13D/G 최근 이벤트
├─ Event              다음 실적일(BMO/AMC) · (β) surprise 이력
├─ Context            sector ETF 상대 · CAP_ONLY peer · (β) FRED/AV 매크로 1줄
└─ 각주               일별 투자자 분해·종목 신용잔고 = 미국 공개 등가 없음
```

γ에서만 추가: options surface · stock-loan fee/availability · SIP 품질 배지.

---

## 4. 구현 슬라이스

### SU-6a — 이미 있는 축의 분석 카드화 (신규 키 0 · 1순위)

**의도**: 데이터는 있는데 화면/요약이 얇아 빈 느낌이 나는 문제 해소.

| # | 산출 | 원천 | 완료 조건 |
|---|---|---|---|
| a1 | Short pressure 카드 | short + short_flow 기존 payload | SI%·DTC(또는 cover_signal)·전기 대비·short volume ratio 한 카드로 투영. 한계 문구 유지 |
| a2 | 13F QoQ 증감 | 기존 13F SQLite bulk (네트워크 0 가능) | 직전 분기 대비 manager_count·reported_shares·top 증감/감소 각 N. **라벨=분기 보유 변화** (flow 금지) |
| a3 | Form4 90일 타임라인 요약 | governance.insider_trades | 순매수/순매도 주수·건수·최근 5건. award/option 제외 규율 유지 |
| a4 | 13D/G 이벤트 카드 | governance.major_holders | 최근 변경/신규 신고 요약 |
| a5 | 실적 이벤트 헤더 | Finnhub `fetch_earnings_calendar` (클라 존재·분석 미소비) | 종목 다음 실적일·hour·eps estimate. 없으면 사유 |
| a6 | UX: 수급 탭 → 포지셔닝 | dashboard desk | US일 때 빈 ownership/investor_flow/credit를 각주로 밀고 a1–a5를 본문. KR 탭 무회귀 |

**금지 테스트**: 13F 차분 필드가 `investor_flow` payload에 들어가는 경로 0 · credit_balance non-null 위조 0.

**검증**: AAPL 재분석 1회 · section health 기존 LIVE 유지 · missing_capabilities 집합 불변(또는 문서화 확장만) ·
영향 pytest + desk 스모크.

### SU-6b — 보유 키 소비 확대 (신규 신청 0 · 2순위)

| # | 산출 | 키/원천 | 완료 조건 |
|---|---|---|---|
| b1 | Earnings surprise 이력 | Finnhub (엔드포인트 probe 후) | 최근 N분기 beat/miss. 403/부재면 UNSUPPORTED 사유 |
| b2 | Peer 밸류 밴드 | SEC companyfacts multi 또는 Finnhub metric | 동일 industry·시총 밴드 PER/PBR 분위. 값 없는 peer 제외 |
| b3 | Sector 상대 성과 | Finnhub sector ETF quote 또는 기존 스냅샷 | 종목 vs 대표 sector ETF N일 수익률 (완료봉만) |
| b4 | 매크로 1줄 문맥 | FRED + (옵션) Alpha Vantage | 종목 공통: 금리/CPI as-of. 일 1회 캐시 · 폴링 금지 |
| b5 | 키 유효성 영수증 | 보유 5+1 키 | 값 출력 없이 1콜 probe → OK/만료/한도 표. 죽은 키는 화면 사유 |

**Polygon/Tiingo/Twelve**: α 필수 아님. b5 후 “EOD 보조·뉴스 이중화” 가치 있을 때만 클라 신설(별 체크).

### SU-6c — 유료/신규 벤더 (owner 게이트 · 3순위)

착수 조건(하나라도 실측):

- α 완료 후에도 공매/이벤트 밀도 부족이 **운용 병목**으로 남음
- 또는 `probe_kis_live_chart_quality` multi-session이 KIS 무료 tape 한계를 증명
- 또는 대표님이 공매·옵션을 본게임으로 지정

| 후보 | 채우는 감각 | 새 칸 이름 | 비고 |
|---|---|---|---|
| Finnhub premium | 증권사 목표가 | consensus 확장 | 업그레이드 |
| stock-loan 벤더 | 신용/스퀴즈 | `stock_loan` | credit_balance 위조 금지 |
| options flow / OI | 스마트머니 수급 | `options_positioning` | |
| SIP / Polygon advanced | 시세·거래량 정합 | quote quality 배지 | 스캔 WARN과 별개 가능 |

### SU-6d — 스캔 원천 품질 (종목분석과 분리 · 후순위)

yfinance stale/누락: 후보 스캔 WARN 개선 트랙. 분석 심화와 **큐 분리**.
필요 시: stale 표본 분류(유동 대형주 여부) → KIS 폴백 가치 판단. SIP 구매 근거로 단정 금지.

---

## 5. 작업 순서 (권장)

```text
1) SU-6a 계약 테스트(금지 경로 + 카드 스키마) 작성
2) a2 13F QoQ (디스크 인덱스·네트워크 0) → a3 Form4 요약 → a1 short 카드
3) a5 실적 헤더 (Finnhub 기존 키)
4) a6 데스크 포지셔닝 UX (US only)
5) AAPL 실분석 스모크 + KR 005930 무회귀
6) (승인 시) SU-6b probe → b1~b4
7) γ는 별도 owner 결정 문서 1단락 후 착수
```

병렬 가능: a1/a3/a5 (원천 독립). a2는 13F 인덱스 스키마 의존 — ingest 세대 확인 선행.

---

## 6. 파일 영향 예상 (구현 시 · 지금은 계획만)

| 영역 | 후보 경로 |
|---|---|
| 파생/집계 | `trade/application/` 또는 `us_trade/observe/` 순수 함수 (13F QoQ·Form4 요약) |
| producer | `produce_us_company_analysis.py` — additive 필드 또는 view-only 투영 |
| view | `analyze_symbol` / desk template — US 포지셔닝 패널 |
| 테스트 | `tests/unit/test_produce_us_*` · 신규 요약 순수함수 테스트 · desk 라우트 스모크 |
| 문서 | 본 plan 체크 갱신 · README 구현 사실 · `flow_V2/PLAN.md` SU-6 체크 |

계약 additive 원칙: 기존 durable JSON 필드를 깨지 않음. 신규는 옵셔널 블록 또는 view projection.

---

## 7. 검증 게이트

| 게이트 | 기준 |
|---|---|
| 단위 | 신규 순수함수·투영 전 분기(빈 13F·Form4 0건·SI 결측) |
| 회귀 | KR produce/analyze 영향 테스트 green · US 기존 LIVE 섹션 유지 |
| 실데이터 | AAPL 1회: 포지셔닝 카드 숫자 as-of 표시 · 주문 콜 0 |
| 정직 | missing_capabilities에 가짜 LIVE 없음 · blank_reason 한국어 유지 |
| 린트 | ruff · git diff --check |
| 금지 | investor_flow/credit_balance 위조 테스트 red-then-green |

전수 pytest는 α 묶음 완료 시 1회. 중간은 영향 범위.

---

## 8. 대표님 액션

| 시점 | 액션 |
|---|---|
| 지금 | **SU-6a 진행 승인** (새 키 신청 없음) |
| α 중 | 불필요 (키 값 채팅 공유 금지) |
| β 전 | (선택) 보유 키 포털 유효성 확인 또는 probe 승인 |
| γ | 유료 플랜/벤더 **명시 승인** 후에만 |
| 비대상 | 일별 수급/신용을 키 신청으로 해결하려는 시도 |

---

## 9. 잔여 위험

| 위험 | 완화 |
|---|---|
| 13F QoQ를 flow로 오독 | UI 라벨·계약 테스트·cadence=quarterly 강제 |
| Finnhub 한도 | 온디맨드 분석만 · 캐시 · fail-soft |
| 13F 인덱스 세대 stale | report_period·ingest manifest 표시 |
| 데스크 KR 회귀 | market==US 분기 렌더 · KR fixture 스모크 |
| 범위 팽창(Polygon 전부) | α 완료 전 β provider 신설 금지 |

---

## 10. 체크리스트 (구현 시 갱신)

- [x] SU-6a1 Short pressure 카드
- [x] SU-6a2 13F QoQ (분기 보유 변화)
- [x] SU-6a3 Form4 90일 요약
- [x] SU-6a4 13D/G 이벤트 카드
- [x] SU-6a5 실적 이벤트 헤더
- [x] SU-6a6 포지셔닝 UX (US)
- [x] 위조 금지 테스트
- [x] AAPL 실스모크 + KR 무회귀
- [x] README 구현 사실 반영
- [ ] SU-6b (별도 승인/우선순위)
- [ ] SU-6c γ 게이트 (owner)
- [ ] SU-6d 스캔 WARN (분리 큐)

**판정**: 본 절 = 설계 잠금. 구현 착수는 `flow_V2/PLAN.md` SU-6 체크 진행 + 대표님 α 승인 후.


# SU-7 미국 기업 리서치 7축 무료 정본 확장 — 구현 계약
> 승인: 2026-08-13 KST · 최신 N-PORT 약 420MB 로컬 적재 포함 · read-only

## 0. 목적과 경계

SEC·ClinicalTrials.gov·openFDA·USAspending와 보유 Finnhub 무료 키에서 아래 7축을 수집해
`CompanyAnalysisStore → surface snapshot → Stock Desk → company research LLM`의 기존 단일
분석 revision에 고정한다. KR 계약·주문·Shadow·env/비밀·운영 프로세스는 건드리지 않는다.

1. SEC XBRL 자본배분·이익의 질
2. SEC S-3/424B5/144/10b5-1 희석·공급 이벤트
3. SEC inline XBRL 사업부·지역·제품 축 사실
4. Finnhub 과거 실적 surprise + 저장 일봉 1/5/20 거래일 반응
5. SEC Fails-to-Deliver 잔고
6. ClinicalTrials.gov/openFDA/USAspending 섹터 정본
7. SEC Form N-PORT 등록펀드 보유

`investor_flow`·`credit_balance`를 위 데이터로 채우지 않는다. FTD는 short sale 증거가 아니고,
N-PORT는 월말 보유 공개이지 매매 유량이 아니다. 값 없는 component는 본문 UI에서 숨기고 Evidence
상태에만 사유를 남긴다.

## 1. 계약과 데이터 흐름

신규 additive 계약은 `trade/shared/contracts/us_research.py`의 다음 구조로 고정한다.

```python
UsResearchMetric(key, label, value, unit=None)
UsResearchRecord(record_id, kind, title, period, source_url, metrics=(), note=None)
UsResearchComponent(key, label, source, cadence, health, as_of, revision,
                    records=(), blank_reason=None, coverage=None)
UsResearchSnapshot(observed_at, source_revision, components)
```

`CompanyAnalysis.us_research`는 optional이다. 성공 component revision 전부와 component 상태를 정렬해
composite `source_revision`을 만들고 `SourceEvidence(section="us_research")`가 composite와 member
revision을 pin한다. 옛 JSON은 `None`으로 파싱된다. producer는 component별 예외를 격리하되 최소 한
축도 LIVE/STALE이 아니면 `SectionUnavailable`로 끝낸다.

## 2. 원천별 구현

| 축 | 구현/정규화 | 실패·PIT 경계 |
|---|---|---|
| capital_quality | 기존 `SecCompanyFacts`의 revenue, net income, OCF, R&D, SBC, capex, dividends, repurchases, diluted shares를 같은 기간으로 조인 | filing date가 PIT 이후인 fact 제외; 없는 비율 미방출 |
| equity_supply | `SecSubmissionsClient`로 S-1/S-3/424B/144를 PIT 필터, primary document의 exact field/문구만 추출 | ATM/10b5-1은 문서에 실제 표식이 있을 때만 라벨 |
| segment_facts | 최근 10-K/10-Q inline XBRL의 context explicitMember + revenue/operating-income fact를 결합 | dimension 없는 회사전체 값 제외; 수치/기간 파싱 실패 행 제외 |
| earnings_history | Finnhub calendar의 과거 발표일·실제/예상치와 기존 완료 일봉을 결합 | 발표시각 불명은 다음 거래일부터, BMO는 당일, AMC는 다음 거래일부터 반응 계산 |
| fails_to_deliver | SEC 공식 목록의 최신 24개 반월 ZIP을 host/path 검증 후 immutable SQLite generation에 스트리밍 | FTD=누적 잔고, 일일 신규량/불법 공매 증거로 표현 금지 |
| sector_official | 헬스케어는 CT.gov sponsor + openFDA sponsor, 산업/방산은 USAspending recipient exact-normalized match | 이름 매치가 불명확하면 행 미방출; 타 섹터는 정상 비적용 |
| fund_holdings | SEC 공식 목록의 최신 N-PORT ZIP 1개를 host/path 검증 후 필요한 5개 TSV만 immutable SQLite generation에 스트리밍 | 최신 public report만, ticker exact identifier 우선; 매수/매도 추정 금지 |

N-PORT·FTD 적재기는 `scripts/ingest_sec_nport.py`, `scripts/ingest_sec_ftd.py`로 둔다. 다운로드는
임시 파일→SHA-256→고정 원본명→generation DB→원자적 current manifest 순서다. ZIP을 디렉터리에
풀지 않는다. 같은 공식 파일명이 이미 있으면 로컬 원본과 content-addressed generation을 재사용하고,
SEC의 동일 파일명 정정 게시를 반영할 때만 `--force-download`를 명시한다. 파서는 소스 ZIP 주입을
지원해 네트워크 없는 fixture 검증이 가능해야 한다.
상주 Stock Desk worker는 이 두 적재기를 분석 job과 분리된 daemon에서 UTC 날짜당 1회 실행한다.
성공일은 observe 매니페스트에 원자적으로 남겨 worker 재시작 뒤에도 중복 실행하지 않는다. 실패한
날짜는 완료 처리하지 않고 매시간 재시도해 다음 종목 분석이 낡은 세대에 고정되지 않게 한다.

## 3. 소비 표면

- `build_full_analysis_view`가 `us_research`를 그대로 투영한다.
- `build_company_research_facts`는 component별 최신/중요 행과 전체·포함 개수를 명시하며 원문 filing
  body나 대용량 보유행은 프롬프트에 넣지 않는다.
- Stock Desk US 상세에 `기업 심층 데이터` 영역을 추가한다. availability 요약, compact metric 카드,
  출처 링크, as-of/cadence/주의문을 표시하고 빈 component 카드는 생성하지 않는다.
- shadcn create의 시각 원칙만 기존 monolithic HTML/CSS에 적용한다: 제한된 색상 토큰, 조밀한 card,
  일관된 badge, 명확한 typography hierarchy. React/Tailwind 신규 런타임은 도입하지 않는다.

## 4. 검증 명령

```powershell
.venv\Scripts\python.exe -m pytest -q tests/unit/test_us_research_contract.py tests/unit/test_sec_research.py tests/unit/test_sec_ftd.py tests/unit/test_sec_nport.py tests/unit/test_official_sector_data.py tests/unit/test_finnhub_client.py tests/unit/test_produce_us_company_analysis.py tests/unit/test_company_analysis.py tests/unit/test_analyze_symbol.py tests/unit/test_company_research_advisor.py tests/unit/test_dashboard_routes.py
.venv\Scripts\python.exe scripts/ingest_sec_ftd.py --output-dir data/observe/sec_ftd
.venv\Scripts\python.exe scripts/ingest_sec_nport.py --output-dir data/observe/sec_nport
.venv\Scripts\python.exe scripts/analyze_stock.py --market US --symbol AAPL
git diff --check
```

실데이터 검증은 AAPL과 섹터 게이트 대상 1종목을 사용하되 주문 호출 0을 확인한다. 외부 Grok에는
관련 diff·계약·테스트 결과만 전달하고 env·키·회사 외 사용자 데이터는 전달하지 않는다. 지적은
재현 가능한 항목만 반영한 뒤 같은 영향 테스트를 다시 실행한다.

## 5. 완료 체크

- [x] 7축 계약/공급자/적재기
- [x] CompanyAnalysis 저장·파싱·surface 투영
- [x] LLM bounded 사실 시트
- [x] US Desk 심층 데이터 UI
- [x] FTD/N-PORT 공식 최신 세대 실제 적재
- [x] AAPL 및 섹터 종목 실분석
- [ ] Grok 독립 검수·반례 보완
- [x] 영향 테스트·diff check
