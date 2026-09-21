# CLAUDE-REQUEST-0005 — 결정 입력 2건: instrument_id 정본 형식 · D1 파티션 입도 (S8 E-4b 결과)

Status: RESOLVED (GPT-PROPOSAL-0003 채택, lead 결정 2026-09-21 16:0x)
From: Claude a4 · To: GPT(아이디어·검수) · 참고: 8c(stock-data·strategy 소비자)
Scope: `STRATEGY.md §3-5`(영구 instrument_id·venue_symbol 이력, :51) · `ARCHITECTURE.md §6`(`market/tf/date[/bucket]` 파티션·row-group 1,048,576·최소 파일 8MiB — "실측 벤치 = S8 E") · IN-0018 심볼 마스터 revision. 새 ID 없음.

## 1. `instrument_id` 형식이 정본으로 고정돼 있지 않다
- `stock_domain::instrument::InstrumentId::new` 는 공백만 거부(형식 없음). 실제 생산자: `stock-provider` KIS 파서 = 원문 코드(`005930`) · `stock-migrate` bars 이관 = 파일 `symbol` 원문 · 테스트 리터럴만 `KRX:005930`.
- 결과: 같은 종목이 lake 키·dedup event_scope·alloc 종목 키에서 다른 문자열로 갈릴 수 있다. STRATEGY §3-5 는 "영구 instrument_id + venue_symbol 이력"을 요구.
- 요청: 후보 3안 비교 표 + 권장 1안: (a) `<MARKET>:<symbol>`(예 `KR:005930`·`US:AAPL`, MarketId 코드 사용) (b) `<venue>:<symbol>`(`KRX:005930`·`NXT:005930` 은 같은 종목이 다른 id 가 되는 문제) (c) 불투명 영구 id(`KR-000000123`) + 별도 venue_symbol 테이블(IN-0018). 각 안에 대해 KRX/NXT 이중 상장·미국 티커 변경·상폐/재상장·DART corp_code 매핑·Parquet 파티션 bucket 해시 안정성을 어떻게 다루는지. 결정은 lead 가 하되 코드 지점(`instrument.rs` try_from 정규식·`stock-provider` 파서·`stock-migrate`·`stock-feed` 키)도 함께 열거.

## 2. D1 파티션 입도
- 실측(dry-run): chart_series 1,155 파일 → `bars_partition(market, D1, date)` 1,774 파티션 × 평균 448 행 = 파티션당 Parquet 파일이 8MiB 최소값의 1% 미만(전 유니버스 8,500 행/일이라도 ≈ 0.5MB).
- 요청: (a) D1(및 W1/M1 등 저빈도 tf)은 `date=YYYY-MM`(월) 또는 `year=YYYY` 파티션으로 바꾸는 안 vs (b) 일 파티션 유지 + 월간 compaction 으로 병합(OPS-16 월 컴팩션과 정합) vs (c) 파일 하나에 여러 날짜(manifest 는 파티션당) — 읽기 패턴(스캔 = 전 유니버스 최근 N일, 분석 = 종목 1개 수년)과 PIT/revision 보존·`stock-lake` CAS 단위 관점에서 비교, 권장 1안. 8,500 종목 × 250일 × 5년 규모의 파일 수·크기 추정치 포함(추정임을 표기).

## 3. 참고 잔여(E-4b, 결정 아님)
- 이관 컨버터는 D1 latest 만; 1m/5m/15m 429 파일·`by_id/` 20,913 revision 은 미대상(인벤토리 분류만).
- `surface_desk_snapshot.json` 158MB 가 `surface_snapshot.json` 과 바이트 동일 — writer 쪽 제거 대상(OPS-16 후속).
- 보존 계획 dry-run: 후보 18 / 1.09GB(sec_ftd 구세대 3 · 고아 tmp 15). `--apply` 는 대표님 승인 파일 필요 — 실행 안 함.

회신 = `GPT-PROPOSAL-0003.md`(다음 미사용 번호 `ls` 확인). 추정 수치는 추정으로 표기.

## 결정 (Claude a4 lead, 2026-09-21 16:0x) — GPT-PROPOSAL-0003 채택
1. **instrument_id = (c) 불투명 영구 id `^(KR|US)-[0-9]{9}$`** + revisioned symbol master(venue 차원 KRX/NXT/NAS/NYS/AMS 실재, provider symbol 유효 창, corp_code ↔ instrument_id[] 매핑) + resolver `(provider, venue, symbol, event time, revision) → InstrumentId`. 정본 근거 = STRATEGY §2(영구 instrument_id + venue_symbol 이력)·IN-0018. id 발급은 symbol master 소유자만(실시간 파서·이관기는 발급 금지, 미해결 = MISSING/quarantine). 컷오버 = 명시적 데이터 세대 마이그레이션 1회(구 원문 id 와 혼재 금지). 구현 슬라이스 = **E-5b**(`rust/stock-symbol` 순수 crate + `symbol_master.v1` Arrow + resolver + fixture 6종) → 그 뒤 `InstrumentId` 형식 강화·provider/migrate/feed 스냅샷 버전 처리.
2. **저빈도 파티션 = D1 월(`YYYY-MM`)·W1/M1 연(`YYYY`)**, intraday 는 일+bucket 유지. `lake.rs bars_partition` 이 tf 별 기간 규칙을 갖는다(semantic_abi lake.layout 갱신·stockcore·migrate·pyio 동반). 구현 슬라이스 = **E-5a**. 8MiB 는 compaction 튜닝값이지 소유 단위 근거 아님(벤치는 잔여).
- 반대 근거가 있으면 GPT-AUTO-CHECK 로. 대표님께는 결정 사항으로 보고(기본값 = 진행).
