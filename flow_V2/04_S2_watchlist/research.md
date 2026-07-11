# S2 research — 워치리스트 1급 큐레이션 SSOT (2026-07-11)

> opus researcher 1기 → Fable lead 판정. 전 항목 file:line 실열람. 상세 원문은 세션 산출 — 본 문서가 박제 SSOT.

## §1. 확정 사실

1. **thesis_store = 측정 저널**(자동 파생·trade-inert 자인 주석): `{version:1, thesis:{symbol: ThesisRecord}}` —
   first_seen·seen_trading_dates(→days_tracked DERIVED)·state(WATCHING/READY/RETIRED)·thesis_text·score_history
   (cap 30). 341건 실재. 별도로 `shared/measurement_watchlist_thesis/`(WATCH_UNIVERSE 측정 코호트 전용) 존재 —
   신 워치리스트는 둘 다와 무관해야 함.
2. **seed는 추가 API 콜 0**: `raw = provider.get_universe_bars()`가 전종목 스냅샷이라 필터 탈락 종목도 완전한
   BarData로 잔존 — `filter_universe` 직후(scan_orchestrator.py:249/257 뒤) `watchlist ∩ raw`를 union하면 끝.
   raw에 없는 seed(사료 부족·OHLC 결손·정지) = **BarData 합성 불가 → honest-skip**(로그·워치 잔존).
3. **grade는 스캔 시점 미가용**(conviction.grade_entry가 entry_price·trigger_level·rvol_band 요구 — 진입 시점
   입력): D2 초안의 "grade 컷" 등록 게이트는 성립 불가. 스캔 시점 가용 신호 = screener cohort(engine_votes
   멤버십)·maturation 태그 18종(thesis_tracker:54-73)·context_score(분포 59~99 관측·컷 근거 없음).
4. **경로 SSOT 모듈 부재 확정**: env-key+리터럴 기본값이 6개 진입점에 산재("shared/watchlist_thesis" 리터럴
   3곳 반복). 크립토 config/settings.py 대응물 없음.
5. **영속 관례**: atomic write_json + read_json_or_none(fail-loud — order-path의 read_json_state fail-safe와
   구별. 워치리스트는 fail-loud가 정합: 손상을 빈 목록으로 위장하면 감시 유실) + 루트 version 상수.
6. **소비자**: 대시보드(현 loop 스냅샷 → 봇 off 빈칸 — S6에서 직독 전환)·discord /watchlist(이미 durable
   직독·큐레이션 없음 — S6 전환)·observe seed(신설)·S3 전략 부착(2단 라벨 필드는 candidate_schema에 부재 —
   S3 신설, S2는 자리 예약).
7. thesis_tracker 기존 prior: ready 3일·stale 5일·retention 30일·block-risk 태그(DISCLOSURE_BLOCK_RISK) 즉시
   RETIRED.

## §2. lead 판정

| # | 판정 | 근거 |
|---|---|---|
| Q1 | **등록 게이트 재정의**: 자동 등록 = screener cohort 보유(SWING_QUALITY·SEPA_STAGE2·MEGA_MULTIDAY 계열) ∨ maturation 태그 보유. context_score 컷은 env 노출·기본 비활성(컷값 근거 없음 — shadow/owner 확정 대상, 임의값 금지) | grade 스캔 시점 미가용 확정(§1-3). cohort·태그는 기존 근거 실재 |
| Q2 | **위치**: 스토어+스키마+등록/제거 규칙 = `trade/strategy/watchlist.py` 신설(D2 소유). **실구현: scan_orchestrator가 `trade.strategy.watchlist` 를 import**(WATCHLIST_SEED_TAG·WatchlistCurationStore·정책/등록 함수 — 기존 engine.ranking 역참조와 동일 패턴, 무순환). seed 로드/큐레이션 갱신은 이 import 한 store 인스턴스로 수행(파일 직독 아님). S4 러너 infra 이주 시 재정리(observe↔strategy 경계는 데이터가 아니라 모듈 계약으로 유지·명시 등재) | 의존 방향: observe→strategy 단방향(역방향 없음) |
| Q3 | **경로 SSOT = `trade/shared/paths.py` 신설**(D5 첫 조각): data/{state,ledger,learning,observe} 루트 + watchlist.json 상수. 3소비자 동일 상수 import | 리터럴 산재 재발 방지(§1-4) |
| Q4 | **R6 경계**: 워치리스트 레코드 = 큐레이션 전용 필드만(symbol·registered_at·registration_source[auto/manual]·registration_reason·scan_strategy 자리[S3]·removed_at·removal_reason·active). thesis_text/state/days_tracked/score_history는 **미소유·read-time 조인** | 이원화 원천 차단 |
| Q5 | **제거 규칙**: ①invalidation block-risk 발화 = 자동/수동 등록 무관 즉시 제거(안전 우선·사유 기록·owner 재등록 가능) ②stale = **자동 등록만** 적용(기본 5일 승계·env)·**수동 등록은 stale 면제**(수동 제거만) ③removed 레코드는 retention 30일 보존 후 prune(측정 추적) | owner 의지(수동)와 자동 큐레이션의 분리 |
| Q6 | **seed 스코프**: 프로덕션 스캔 경로만 seed(측정 스캔 WATCH_UNIVERSE 미적용 — 코호트 오염 방지). raw 부재 seed = honest-skip | §1-2 |
| Q7 | 영속 = write_json + read_json_or_none **fail-loud** + version 상수(thesis_store 패턴 미러) | §1-5 |
| Q8 | 대시보드·discord 직독 전환은 S6 귀속(S2 = 코어 SSOT·자동 규칙·seed까지) | 표면 분리 D4 |
