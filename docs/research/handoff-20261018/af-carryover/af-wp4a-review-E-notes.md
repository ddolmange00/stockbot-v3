# review-E 작업 메모 (af, 2026-10-13) — 확인한 것만

## E1 (stock-data ingest/intraday, hot_set, bars) — 검수자 1차 → af 확인
- E1-2 확인 P2: intraday.rs:515-520 session_elapsed_fraction = D1 구간(KR 09:00–15:30 = 390분), 분자·기준선은 2026-10-05 이후 연속매매(09:00–15:20 = 380분). KR tick_rvol 장중 +2.6 % (12:10: 1.0263 vs 1.0000), 15:20 에 1/0.974 = 1.026 뒤 15:30 에 1.0 으로 내려감. derive.rs:194-196 문서는 "legacy linear pace over the 390-minute session" 유지라고 적어 의도 여부 모호 → 결정 필요(US 는 390=390 무영향).
- E1-1 확인 P2(조건부 P1): intraday.rs:156-162 거래대금 없는 분봉 하나 → 세션 거래대금 None 끝까지. 실시간 S1 은 체결마다 거래대금 계산(stock-provider aggregate.rs:356,387) → 평소 장중 무영향. 영향: (a) regular_sessions.rs:584-596 과거 날 비-HEALTHY 분봉 거래대금 제거 → 그날 None → KR X-1 하한 표본에서 빠짐(universe.rs eligible_turnovers). 실측 KR M1 최근 12세션: 종목·일 5.4 % 에 신뢰 못할 분봉 ≥1(분봉 0.03 %) — 무작위라 하한 치우침 작음. (b) 장중 재기동 때 오늘 세션을 lake 분봉으로 다시 채우면 X-1 이 남은 세션 내내 판정 불가 — 빈도 미확인.
- E1-3 확인 P2: bars_ingest/scan.rs:73-86 turnover_ranking 이 HEALTHY 거르기 → 최고 revision 순서. 정정본이 DEGRADED 면 옛 HEALTHY 값으로 순위. 영향 = 분봉 백필 상위 N 선택만.
- E1-4, E1-5: 도달 가능성 미확인(검수자도 UNCONFIRMED). 문서에 '미확인 P2'로.

## E2 (host lake readers/truth/quotes)
- E2-1 확인 P1(다음 릴리스 전 필수): lake_daily.rs:1737 sessions.absorb, :1915 로그만. d1_session SessionReport.unknown(규칙 5)·superseded_gaps(규칙 7)가 refuse_session 으로 가지 않음. bars.rs 에는 빠진 달력 세션 검출이 없음 → 그 세션이 D1/W1 lane 의 조용한 구멍 → 수익률·ATR·주봉이 구멍을 건너 계산. 현재 설치본 d1-session.2026-10-07.1, KR unknown 0 (stack.20261013 DAILY_BACKFILL_SESSIONS) → 지금은 무영향. 다음 릴리스의 규칙 7(af SB-18, US 공백 실측 2019-06 8 · 2024-08 71 · 2026 10)이 공백을 만든다.
- E2-2 확인 P2(잠재): lake_daily.rs:875-890 '달력 거래일 아님'·'달력 판정 없음' 거부도 :1717-1726 refuse_session → lane 이 그 날 이후만 읽음(전 이력 숨김). 최근 로그에 refused 이벤트 없음 → 현재 발생 0으로 보임.
- E2-3 확인 P2: lake_daily.rs:960 read_committed_bars(시점 없음)로 d1_session 규칙(1·3·7)이 until_ns 뒤 커밋 행까지 보고 고른 뒤 :1689·:1701 에서 ingested>read_ns 행을 미룬다 → 재생 시점에 아직 모르는 원천 행이 이미 알려진 이관 행을 밀어내 구멍. 부팅(read_ns≈now)에는 미래 행이 없어 무영향, 재생/재시작 경로 한정. 탐침 경로(:1439-1445)는 Some(until_ns) 로 맞게 함.
- E2-4 확인 P2: lake_intraday.rs:463-481 읽을 세션 수를 전 종목 공통으로 한 번 정함, :622-626 한 행 이상이면 그 종목·날 통째로 버림 → 버려지거나 그 파티션에 없는 종목은 옛 세션으로 물러서지 않아 시드 0.
- E2-5 원리 확인, 영향 미확인(C 영역): truth.rs:2430-2437 within_freshness 가 세션 시간(intraday.rs:432-457)으로 나이를 잼 → 밤·주말 0. 개장 직후 어제 마지막 장중 봉(M15/H1)이 신선도 안에 있음. 진입 트리거가 개장 첫 봉 완료 전에 어제 봉으로 판정하는지는 scan.rs(C) 확인 필요 → C 담당(c2)·교차(2a)에 넘김.
- E2-6 미확인 P2(D 영역): quotes.rs:355-391 품질에 장 구분 없음 → 개장 직후 최신 행이 08:59 동시호가 호가일 수 있음(수집기 창은 open_auction 부터). CROSSED/LOCKED 면 이미 None/DEGRADED. 사이징이 동시호가 호가를 쓰는지 D 담당(2a)에 넘김.
- E2-7 확인 P2: regular_sessions.rs:91 GENERATIONS_BACK=16, :505-541 캐시 없이 기준 시각 뒤 세대 >16 이면 NOT_YET_KNOWABLE → 그 날 기준선에서 빠짐. (a) 캐시 (날짜, 세대) 신뢰에 committed_at 대조 없음(세대 번호 재사용 시) (c) 규칙 문자열 수동. 실제 빈도 낮음.

## E4 (Python 수집 잡)
- E4-1(E-1) 코드 확인 P1, 발동 미확인: krx_daily.py:186-209 두 보드(stk/ksq) 응답 각각의 행 수 확인 없음(base.require_rows 는 빈 list 통과), ingest_bars.py:601-606 symbols=None 이면 COVERAGE_SCOPE_ALL, :644 rows 0 만 거부 → 한 보드가 빈 날도 ALL 표지 → ingest_daily 가 다시 안 받음 → 그 시장 종목 그날 영구 결손. KRX 가 두 보드를 다른 시각에 발행하는지 미확인.
- E4-2(E-2) 코드 확인, P2 로 낮춤: backfill_minute_bars.py:349-355 일봉 행 없음 → 거래량 0 → structural_no_trade → 분봉 안 받고 exit 0. ETF 사례는 해당 없음(KR ETF 는 원래 분봉 대상 아님, US 기준 ETF 만 — :493-501; lake KR D1·M1 에 069500 등 0행 확인). 남는 경우 = 일봉 MISSING 표지 날을 거래 없음으로 숨김. bars_daily_panel 의 d1_sessions.no_trade 를 써야 함.
- E4-3(E-3) 코드 확인 P1(과잉 제외, 소리는 남): ingest_bars.py:593 normalize_report(raw) 에 malformed_as_missing 미전달 → krx_daily.py:205-207 한 종목 손상 행이 그날 전체 거부(exit 2) → 다음 날 아침 KR 전 종목 D1 결손, 5세션 창 지나면 수동 백필 전까지 영구.
- E4-4~E4-9: 아래 확인 진행.

## E3 (stock-stream)
- E3-1 코드 확인 P1(잠재): stock-provider aggregate.rs:96-101 Trade::new size<=0 거부, pipeline.rs:1070/1087 `?`, :847 route `?` → on_frame 밖, collector.rs:1714 `?` → 수집기 serve 종료, 미기록 대기 봉(최대 5 초·512행)·열린 호가 초 손실. pipeline.rs:88-93 문서("lake 실패만 멈춘다")와 모순. 러너 truth.rs:2172 → input.rs:82 도 같은 경로(운영 사용 여부 미확인). 수집기·스택 로그에 trade size/NonPositive 0건 → 발생 이력 없음.

## F-8 (33 검수 F, E 영역) — 진행 중(우선순위 변경으로 멈춤 03:xx)
- poll_adverse_disclosures.py:437-470 US: 실행마다 ledger.reserve() 1 (티커 지도, 캐시돼도 예약) + 대상 CIK 마다 1. 5분마다(하루 288회).
- data/state/disclosure_poll/US_2026-10-12.json calls=20000. runner_inputs 로그: 13:30Z 까지 rows=0, 13:36Z~ rows 40→71, 16:00Z 'SEC daily call cap 20000 reached' → 13:30Z~16:00Z 약 30회 실행에 20,000 = 실행당 ≈ 660 호출. 대상(행 71)보다 훨씬 많음 → 대상 집합이 hot_demand 의 의도(보유·대기 주문·PENDING_ENTRY·priority 1 ENTRY_NEAR)보다 큼(전 후보?) 또는 --universe 혼입 — 미확인. 다음: hot_demand.v1.json US 클레임 수 세기, runner_inputs.py 인자 확인.
- 고침 후보: 대상 CIK 수 실측 → 의도 집합으로 줄이기, CIK 별 마지막 acceptance 캐시(If-Modified-Since/ETag) 또는 SEC 'latest filings' 전체 피드 1회로 대체, 실행당 상한, ledger 를 다른 SEC 잡과 공유하는지 확인(8-K 마스터 굶김 여부).

## E-X1 (33 교차, MISSING 일봉 = 표시 없는 구멍) — af 실측 2026-10-13
- 방법: canonical bars D1 각 파티션의 CURRENT 매니페스트 lineage(coverage:D1 날짜, bar-status NO_TRADE/MISSING)와 parquet 행(instrument_id, ts_ns) 대조. 종목별 첫 행~마지막 행 사이의 커버된 세션 중 행도 NO_TRADE 도 없는 날 = 구멍. 스크립트 scratchpad/af-wp4a/ex1_missing.py (읽기 전용).
- KR (2024-09-02~2026-10-08): 커버 세션 508, 종목 2,921, 레인 종목·일 1,362,481 → 구멍 0 (명시 MISSING 0).
- US (2024-09-03~2026-10-09): 커버 세션 528, 종목 6,261, 레인 종목·일 3,032,130 → 구멍 3,827 (0.13 %), 148 종목, 명시 MISSING 0(전부 '수집됐는데 행 없음').
- US 유니버스(US_LIQUIDITY_FLOOR@2026-10-06, 2,549) 안: 5 종목·478 일 — AKTS 244 (2025-01-21~2026-01-08), GOLD 122 (2025-06-09~12-01), ARIS 63 (2025-11-17~2026-02-18), B 48 (2025-03-03~05-08), MPT 1 (2024-12-04). 앞 넷 = 티커 재사용·변경의 수개월 공백, MPT 만 하루 결손. 2025-09 이후 3 종목 217 일.
- 고침 방향(advisor 검토): 공백 길이로 가른다. DEFAULT_GAP_DAYS 이상 연속 MISSING = refuse_session(사유 MISSING, 절단); 짧은 결손 = 절단하지 않고 창의 원인 표지(사소한 결손이 종목을 빼지 않게, SB-45). E2-1(unknown·superseded_gaps → refuse_session)과 같은 길이라 함께.
