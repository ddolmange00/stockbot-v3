# us_flow/observe — 완료 시스템 설명 (U2 데이터/캘린더 · 2026-07-12)

> U2 산출: NYSE 규칙 캘린더 + KIS 해외 read-only 3TR provider + 세션 phase 배선. 검수 =
> quant-reviewer **MERGE-OK**(S0~S2 0·캘린더 규칙 2029~2039 독립 계산 반례 공격 전부 방어·latent
> 4건 중 L1 즉시 해소, L2~L4 research.md §4 귀속). verdict = `self-reviewed, no cross-model`
> (데이터/캘린더 계층 — Grok 고위험 예약 비대상). 코드가 SSOT. U3(스캐너)는 이 계층 위에 얹는다.

## 엔진 표

| 엔진 | 뭘 하나 | 원리·근거 | 구현 세부 | 위치 |
|---|---|---|---|---|
| **us_calendar** (커널 4호) | 임의 연도 NYSE 개장일·13:00 단축장 판정 — U1 us_session이 주입받는 캘린더의 소스(§3-b② 선결 해소) | 100% 규칙 계산(research §1 — Rule 7.2 관측 규칙·New Year's 토 미관측 특례·computus Good Friday·단축장 3조건). V2 정적 테이블(미커버 연도 = 빈 셋 → 전 평일 개장 오판)의 침묵 지뢰 제거 — 공표 캘린더 2026/2027/2028은 pin 테스트로 박제 | `us_market_holidays(year)`·`us_early_close_days(year)`(둘 다 cache)·`US_AD_HOC_CLOSURES` override(임시 휴장 — 공표 시 추가)·`UsTradingCalendar`: `is_open_day(yyyymmdd)->bool\|None`(**TradingDayCalendar Protocol 만족**·None=형식오류만)+가산 `is_early_close_day(date)`+`trading_days_between` | `trade/shared/us_calendar.py` |
| **kis_us_quote_feed** | KIS 해외 read-only 시세 3종 — 현재가 `HHDFS00000300`·일봉 `HHDFS76240000`·분봉 `HHDFS76950200` | 필드명·params 전부 공식 open-trading-api verbatim(research §2 — 원칙 A). EXCD = 시세계 정본 `NAS/NYS/AMS`(V2의 주문계 NASD류 혼용 비승계). 분봉 시각축 = xymd/xhms(현지 ET — V3 US는 ET 앵커) | `build_us_quote_client`(KR 빌더 미러 — KIS_QUOTE_* split 우선·계좌 없는 KisQuoteOnlyConfig=주문 구조 불가·**토큰 캐시 KR과 공유**=단일 발급으로 EGW00133 회피[검수 byte-identical 도출 실증])·`fetch_us_quote`(NAS→NYS→AMS 순회·honest-None)·`fetch_us_daily_bars`(shared `DailyBar` 계약 재사용·NEWEST-FIRST→오름차순·close≤0 필터)·`fetch_us_minute_bars`(단일 페이지 ≤120봉·KEYB pass-through — pagination은 P-U2-1 probe 후) | `us_trade/observe/providers/kis_us_quote_feed.py` |
| **us_market_clock** | "지금 phase가 뭔가·최근 완료 거래일이 언제인가" — 캘린더를 순수 세션 커널에 배선하는 glue | us_session(U1)은 의도적으로 캘린더-blind(주입식) — 이 모듈이 caller. Protocol 규약 준수: is_open_day None = 요일-only fallback(휴장 날조 금지)·가산 메서드 없는 캘린더 = 전일장 보수 가정 | `us_phase(now, calendar)`(ET date 산출→캘린더 판정→us_session_phase 위임)·`latest_completed_session(now, calendar)`(단축장 = 13:00 완료 — look-ahead 경계 검수 통과: KST 03:01 = ET 13:01 실증)·naive datetime = ValueError | `us_trade/observe/us_market_clock.py` |

재사용(신설 0): `TradingDayCalendar` Protocol·`us_session_phase`/`latest_completed_us_session`·
`DailyBar` 계약·KIS transport/auth/config/rate_limiter 전 스택. 테스트 39(캘린더 12·피드 11·clock 12·
경계 가드 기존 2 재통과) — stub은 공식 envelope verbatim 미러(원칙 D).

## 검증 (완료 게이트 증거)

- 전체 `pytest tests/` = **10165 passed·2 skipped·실패 0**(U1 재기준 대비 +35 = 신규분 일치).
- `ruff check` 전 대상 = **All checks passed**.
- KR 커널·코어 **diff 0**(검수 `git diff --stat HEAD -- trade/` 공란 실증 — 순수 additive).
- 캘린더 정확성 = pin(2025~2028 공표치) + 검수 독립 계산 2029~2039 대조(관측 특례·cross-year 12/31 포함).

## 잔여/미해결

- research.md §4: **P-U2-1**(분봉 KEYB 커서 semantics → U3 probe)·**P-U2-2**(해외 rate-limit 합산 여부
  → U3)·**P-U2-3**(임시 휴장 감지 → U5 무인 방어 + 연 1회 캘린더 대조)·**latent L2~L4**(Protocol 서명
  pin·partial-zero 행·dedupe → U3/Protocol 확장 귀속). L1(분봉 completed 과claim)은 즉시 정직화 완료.
- KIS 실키 라이브 스모크(현재가 1콜)는 평일 재가동 절차에 포함(주말 구현 — 계약은 probe ③ 2026-07-06
  실측과 공식 원문으로 고정).
