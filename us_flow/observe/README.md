# us_flow/observe — 완료 시스템 설명 (U2 데이터/캘린더 + U3 스캐너 v1 · 2026-07-12)

> U2 산출: NYSE 규칙 캘린더 + KIS 해외 read-only 3TR provider + 세션 phase 배선. 검수 =
> quant-reviewer **MERGE-OK**(S0~S2 0·캘린더 규칙 2029~2039 독립 계산 반례 공격 전부 방어·latent
> 4건 중 L1 즉시 해소, L2~L4 research.md §4 귀속). verdict = `self-reviewed, no cross-model`
> (데이터/캘린더 계층 — Grok 고위험 예약 비대상). 코드가 SSOT.
> U3 산출(아래 두 번째 표): 스캐너 v1 — 유니버스(2축)→게이트→scout→후보 쓰기 + 수동 러너.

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

## U3 엔진 표 — 스캐너 v1 (2026-07-12)

| 엔진 | 뭘 하나 | 원리·근거 | 구현 세부 | 위치 |
|---|---|---|---|---|
| **kis_us_screener** | KIS 해외 스크리닝 TR 2종 — 조건검색 `HHDFS76410000`·거래대금순위 `HHDFS76320010` | 공식 verbatim + **라이브 실측**(research §5-F): 조건검색 = 100행 가격내림 캡(필터 축), pbmn = 거래대금 top-100(유동성 주축). 단위 교차 실측(avol==tamt=USD·valx=천USD) | `fetch_us_screen`(crec/trec 절단 표면화)·`fetch_us_trade_pbmn`(NDAY=0·PRC1)·`UsScreenRow` 단위 정규화·`is_probable_fund`(ename 토큰 — SGOV 저변동 왕관 실측 차단·IVZ 오탐 1건 수용 문서화) | `us_trade/observe/providers/kis_us_screener.py` |
| **fetch_us_daily_bars_paged** | 일봉 다페이지 백필(모멘텀 252봉) | **P-U2-1 probe 실측**: BYMD 자체가 커서·경계 포함(중복 1행) → date-dedupe 병합·no-progress 즉시 중단 | U2 provider에 additive 가산(기존 함수 무변경)·excd 고정으로 재스캔 방지 | `us_trade/observe/providers/kis_us_quote_feed.py` |
| **us_universe** | 2축 3거래소 유니버스 합집합 | pbmn 주축 ∪ 조건검색 보조(시총 유일 공급원 — mcap 정보 병합) → 펀드 제외 → 거래대금 내림차순 cut(V2 size-bias 교훈) | `UsUniverseParams` 검증·drop 전수 카운트(silent cap 0)·펀드 심볼은 조건검색 축 재유입 차단 | `us_trade/observe/us_universe.py` |
| **us_gates** | 데이터품질 + 유동성 게이트 | L3 해소(finite/positive·high≥low 전수)·**look-ahead 절단**(latest_completed 이후 봉 제거·최신 완료봉 일치 강제)·구멍 검출. 유동성 = $1 하한(상장유지 규칙)+ADV20 | 판정+사유 반환(무언 드롭 0)·하드컷 최소(soft-gate 철학 — 쓰레기/비유동만) | `us_trade/observe/us_gates.py` |
| **us_scout** | 통화중립 신호 5종 + 횡단면 결합 | 모멘텀 12-1(식 269 위험조정·skip월)·RVOL20·52w근접·저변동126·gap — **demeaned-rank 결합**(§3.6)·ordinal prior 가중(강2/중1/보조0.5 — §4 표·정밀수치 날조 금지)·**absent=중립 무벌점** | percentile(동순위 평균랭크)·SWING_BREAKOUT은 모멘텀 confluence 요구(평평계열 degenerate 차단)·votes provenance | `us_trade/observe/us_scout.py` |
| **us_candidate_writer** | candidate.v1 계약 조립·쓰기 | KR writer 규율 2종 verbatim 승계(파일명 규약·**쓰기 직전 parse round-trip self-validate**)·expires = ET 20:00(DST-안전)·`market_cap_krw` 절대 미주입(의미 오염 차단) | allowed_playbooks=()(U4 시드 소관)·run_id provenance·atomic write | `us_trade/observe/us_candidate_writer.py` |
| **us_scan + us_scan_runner** | 오케스트레이터 + 수동 CLI | 유니버스→gate→scout 상위 150 심층(3콜/종목 rate 예산)→typed만 후보(셋업 없는 종목 = 후보 아님)→top 25 기록. 퍼널 카운트 1급 출력 | 라이브 스모크 2회 실증: universe 390·quality 148·typed 65·후보 25(전부 개별주)·~110s | `us_trade/observe/us_scan.py`·`us_trade/infra/us_scan_runner.py` |

검증: 전체 pytest **10235 passed·2 skipped·실패 0**(+70 신규) · ruff clean · KR `trade/` diff 0 ·
라이브 read-only 스캔 스모크 → `data/us/observe/candidates/US_CLOSE_2026-07-12.json`(스키마 파서
round-trip 통과). probe 재현 수단 = `scripts/probe_kis_us_pagination.py`.

## 잔여/미해결

- research.md §4: **P-U2-1 ✅**(U3 실측 해소 — 일봉 BYMD 커서·분봉 NEXT/KEYB ET축 정답지)·
  **P-U2-2 ✅**(실측 관측 — 완전 합산 아닌 정황·보수적 합산 가정 유지)·**P-U2-3**(임시 휴장 감지 →
  U5 무인 방어 + 연 1회 캘린더 대조)·L3/L4(일봉) ✅ U3 해소·L2(Protocol 서명 pin) = Protocol 확장 시.
- research.md §6: **P-U3-3**(USD 시총 스키마 additive 확장 → U4)·**P-U3-4**(분봉 pagination 병합기 →
  U4)·**P-U3-5**(펀드 휴리스틱 잔여 커버리지 → 마스터파일 통합·U4 하드닝)·**P-U3-6**(장중 phase
  스캔 실관측 → 평일 재가동).
- KIS 실키 라이브 스모크(현재가 1콜)는 평일 재가동 절차에 포함 — U3에서 스크리닝/일봉/스캔 풀 경로는
  주말 라이브 실측 완료(직전 세션 데이터 기준·장중 거동은 P-U3-6).
