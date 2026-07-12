# us_flow/observe — U2 자료조사 (데이터/캘린더)

> 2026-07-12. 전역 `us_flow/research.md` 상속(§7 KIS 해외 API) — 여기는 U2 특화 확정 사실만.
> 외부 = 1차출처(nyse.com·SEC Federal Register·koreainvestment/open-trading-api 원문) ·
> 내부 = researcher 실사(file:line). 확신도 미달 항목은 §4 probe로 분리(사실로 박지 않음).

## §1. NYSE 캘린더 — 규칙 기반 구현 가능 판정 (외부 1차출처)

- **관측 규칙 SSOT = NYSE Rule 7.2**(SEC Federal Register FR-2021-21740 verbatim): 고정일 휴일이
  **토요일 → 전 금요일 휴장 · 일요일 → 다음 월요일 휴장**. 예외 = "unusual business conditions"
  (월말/연말 회계) — 실무상 **New Year's(1/1)가 토요일인 해만 미관측**(nyse.com 2028 각주 verbatim
  "no New Year's Day holiday is observed" + 2000·2005·2011·2022 선례 4건 일치).
- **10개 정기 휴일**: New Year's(1/1)·MLK(1월 3째 월)·Washington's Birthday(2월 3째 월)·Good Friday
  (부활절−2일)·Memorial(5월 마지막 월)·Juneteenth(6/19)·Independence(7/4)·Labor(9월 1째 월)·
  Thanksgiving(11월 4째 목)·Christmas(12/25). 고정일 4종(1/1·6/19·7/4·12/25)만 관측 규칙 적용.
- **Good Friday = 결정적 계산 가능**: 서방 그레고리력 부활절 computus(Meeus/Jones/Butcher) −2일.
  검증 3/3: 2026 부활절 4/5→GF 4/3 · 2027 3/28→3/26 · 2028 4/16→4/14 = nyse.com 공표값 일치.
- **단축장(13:00 ET 마감) 3조건**(성문 아님 — 다년 실증 귀납·확신도 높음):
  ①Black Friday(추수감사절 다음 금) = **매년 무조건** ②7/3 = **7/3이 월~목 평일일 때만**(7/4=토면
  7/3 자체가 관측 휴장·7/4=일이면 7/2는 정규 전일장[2021 실증]) ③12/24 = **12/24가 월~목일 때만**
  (12/24=금이면 12/25 토 관측으로 12/24 휴장·12/24=토/일이면 없음[2022 실물 캘린더 확인]).
- **2026/2027/2028 확정치**(nyse.com + ICE 보도자료 교차): 2026 휴장 10일(7/3 포함)·단축장
  11/27·12/24 — 2027 휴장 10일(12/24 포함)·단축장 **11/26만** — 2028 휴장 9일(1/1 토 미관측)·단축장
  7/3·11/24. **V2 정적 테이블(`STOCKBOT_V2/utils/market_calendar.py:75-113`)과 전 항목 일치**
  (독립 2소스 교차 통과).
- **규칙 불가 항목 = 임시 휴장**(National Days of Mourning·재해 — 예: 2025-01-09 카터 장례,
  2012 Sandy 2일): 정적 override 테이블 + 연 1회 nyse.com 공표 캘린더 대조가 유일한 방어.

## §2. KIS 해외 read-only TR 3종 (open-trading-api 공식 샘플 verbatim — 2026-07-12 재확정)

| TR | 경로 | 요청 params | 응답 (파싱 대상) |
|---|---|---|---|
| **현재가 `HHDFS00000300`** | `/uapi/overseas-price/v1/quotations/price` | AUTH(빈값)·EXCD·SYMB | `output` 11필드: rsym·zdiv(소수점자리수)·base(전일종가)·pvol·last(현재가)·sign·diff·rate·tvol·tamt·ordy — probe ③ 실측(2026-07-06 3/3·마감 시 last-close)과 정합 |
| **일봉 `HHDFS76240000`** | `…/quotations/dailyprice` | AUTH·EXCD·SYMB·GUBN(0=일)·BYMD(기준일)·MODP(1=수정주가)·KEYB | `output2[]`(NEWEST-FIRST): xymd(일자)·open·high·low·clos·tvol·tamt(+pbid/pask 등) — V2 프로덕션 파싱(`kis_api.py:583-680`)과 동일 형상 |
| **분봉 `HHDFS76950200`** | `…/quotations/inquire-time-itemchartprice` | AUTH·EXCD·SYMB·NMIN·PINC(**전일포함여부** 0당일/1전일포함 — V2 주석 "현재가포함"은 오독·공식이 정본)·NEXT·NREC(최대 120)·FILL·KEYB(YYYYMMDDHHMMSS 커서) | `output1`: stim/etim(현지 장시작/종료)·next·more·nrec / `output2[]`: xymd·xhms(**현지=ET**)·kymd·khms(KST)·open·high·low·last(종가)·evol(체결량)·eamt |

- **EXCD(시세계) = `NAS`/`NYS`/`AMS`** — 공식 샘플 3종 전부 동일 열거. **V2의 `NASD/NYSE/AMEX`는
  주문계 코드 혼용**(프로덕션 작동은 실증됐으나 비정본 — V3는 정본 채택). probe ③도 NAS/NYS 사용.
- **분봉 시각 축**: xymd/xhms(현지 ET) vs kymd/khms(KST) 동시 제공 — V3 US는 ET 앵커(us_session)이므로
  **xymd/xhms 정본** 채택(V2는 kymd/khms 사용 — KST 봇 시계였기 때문).
- 인증·전송·rate-limit = KIS 국내와 동일 스택(아래 §3-C).

## §3. 내부 지형 (researcher 실사 — 재사용/신설 판정)

- **A. V2 캘린더 = 데이터만 재사용, 코드는 신설**: V2 `market_calendar.py`는 정적 frozenset
  (2026/2027만)·**미커버 연도 = 빈 셋 → 전 평일 개장 오판(침묵 지뢰)**. V3는 규칙 계산(§1)으로
  이 지뢰를 제거하고 V2 값은 pin 테스트 대조군으로만 쓴다.
- **B. Protocol·세션 커널 전부 재사용**: `TradingDayCalendar.is_open_day(yyyymmdd)->bool|None`
  (`trade/shared/market_session.py:36-44` — None=모름→요일 fallback 규약)·`us_session_phase(now,*,
  is_trading_day,early_close)`·`latest_completed_us_session(now,trading_days,*,early_close_days)`
  (`trade/shared/us_session.py:62·86`). **early_close 소스 공백(§3-b② 선결)** = US 캘린더 provider가
  `is_early_close_day(date)`를 Protocol **가산 메서드**로 노출해 해소(Protocol 자체는 무변경).
- **C. KIS 스택 재사용**: `KisReadOnlyClient.query(*, tr_id, path, params)`(client.py:73) seam이
  TR-agnostic — 해외 경로 구조적 통과. `KisQuoteOnlyConfig`(계좌 필드 없음=주문 구조 불가)·
  `from_trader_quote_settings`(KIS_QUOTE_* split 우선)→`from_quote_settings` fallback·
  `KisTokenManager`(디스크 토큰 캐시)·`KisRateLimiter` 전부 재사용. **신설 = US provider 모듈만**
  (TR 상수·params 빌더·파서). KR `build_quote_client`(trade/observe — KR 코어)는 경계상 import 불가
  → us_trade 쪽 **미러 빌더**(동일 shared 프리미티브 조립).
- **D. `DailyBar` 계약 재사용**: `trade/shared/contracts/daily_bar.py` — generic OHLCV
  (date=YYYYMMDD 거래소-로컬·"오늘 partial 봉 포함 가능" 소비자 책임 규약 그대로 승계).
  분봉은 KR `MinuteBar`가 trade/observe(KR 코어) 소속이라 재사용 불가 → US 전용 record 신설.
- **E. TraderEnvGuard 충돌 없음**(본문 직접 확인 env_loader.py:256-286): KIS_ENV/BASE_URL/
  ENABLE_TRADING만 검사 — US 프로세스 재사용 가능(plan §2 전제 성립).
- **F. 테스트 관행**: transport 레벨 = `httpx.MockTransport` 라우터(test_kis_client.py:22-48) ·
  client-소비 레벨 = duck-type `_StubClient`(test_holiday_calendar.py:34-45 — probe 실측 envelope
  충실 모사). US도 동일 2패턴.

## §4. probe 잔여 (미확인 — 설계에 사실로 박지 않은 것)

| # | 항목 | 왜 열림 | 닫힘 |
|---|---|---|---|
| P-U2-1 | 분봉 KEYB 다일 소급 커서의 정확한 semantics(현지/KST 어느 축·경계 off-by-one) | 공식 샘플은 단일 호출만 시연·V2도 단일 페이지(NREC=120)만 사용 | U3 유니버스/백필 착수 시 read-only 실측 probe(마감 시간대) |
| P-U2-2 | 해외 시세 rate-limit이 국내와 합산 카운트인지 별도인지 | 공식 문서 명시 미발견 | 동일 — U3 스캔 부하 설계 전 실측 |
| P-U2-3 | 임시 휴장(mourning) 실시간 감지 | 규칙 불가(§1) — override 테이블은 사후 수동 | U5 심야 무인 방어(plan §6-5)의 "데이터 무수신 = 보수 처리" 게이트가 흡수 + 연 1회 캘린더 대조 |

### 검수 latent (quant-reviewer 2026-07-12 MERGE-OK — 전부 S3·귀속 확정)

| # | latent | 해소 메커니즘 | 귀속 |
|---|---|---|---|
| L1 | ~~분봉 "completed" 워딩 과claim~~ | ✅ 즉시 정직화(UsMinuteBar docstring에 DailyBar 동형 partial caveat) | 해소 |
| L2 | `is_early_close_day` duck-check 서명 미강제 — 미래 2번째 US 캘린더 구현체가 다른 서명으로 동명 메서드 노출 시 오작동 | 2번째 구현체 등장 시 Protocol 확장(또는 서명 pin 테스트) — 현재 단일 구현체라 무해 | Protocol 확장 결정 시점 |
| L3 | 일/분봉 파서가 close≤0만 필터 — low=0 같은 병리적 부분-제로 행 통과 시 range/ATR 왜곡 가능(KIS zero-row는 통상 전필드 0이라 미관측·V2 동일 거동) | U3 측정 하드닝에서 bars_finite_valid류 검증 소비(디텍터 책임 규약과 정합) | U3 |
| L4 | 분봉 dedupe 부재 — KEYB 페이지 병합 시 커서 겹침 중복행 위험 | P-U2-1 pagination probe와 동시 해소(병합기 소관) | U3(P-U2-1) |

주: 구 probe ②(현재가 TR 정본)·③(국내 appkey 해외 도달) = **해소**(§2 — 2026-07-06 실측 + 공식 원문).
