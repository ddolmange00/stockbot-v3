# us_flow/observe — U2 구현 계약 (데이터/캘린더)

> 2026-07-12. 근거 = 같은 폴더 `research.md`(1차출처 확정 사실). 검증 명령·경계 포함 — 그대로 실행 가능.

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
- `US_AD_HOC_CLOSURES: frozenset[date]` = 현재 빈 셋(임시 휴장 override — 공표 시 추가·P-U2-3).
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
