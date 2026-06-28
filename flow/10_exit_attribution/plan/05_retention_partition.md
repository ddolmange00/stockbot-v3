# flow D4 — retention/라이프사이클 (날짜파티션 + 클래스별 티어) plan

> SSOT 상위 = `flow/DATA_LIFECYCLE.md §5 D4`. owner 결정(2026-06-29): **날짜파티션 방식**(option A) — 활성
> jsonl 쓰기경로를 `<name>-YYYY-MM-DD.jsonl` 로 전환 → 닫힌 날짜=immutable → 클래스별 안전 압축/cutoff 삭제.
> ⚠️ **활성 섀도우 sink 쓰기경로 + cohort reader(04) + D7 ShadowBook 인접** → 신중·byte-동작 보존·새 세션.

## 문제 (자료조사 확정·실코드)
- 트레이더 jsonl 전부 **단일 누적 append 파일**(trade_events·alerts·risk_score_log·rvol_band_log·
  reconciliation_log) → "N일 지난 레코드 삭제"식 retention **구조적 불가**(파일 일부 삭제 불가·활성 파일
  압축은 append race).
- 기존 `scripts/aibrain/housekeeping.py` = jsonl 미접촉(ACTIVE_LOG 권고만)·gzip만·**수동·미스케줄**.
- ⇒ 클래스별 age-retention 하려면 **날짜파티션이 선결**(닫힌 날짜 파일=immutable→안전).

## 핵심 메커니즘 결정 (다음 세션 owner 확인 사항 = ★)
1. **writer 캡슐화**: 파일명 날짜파티션을 **writer 내부**에 둔다(call-site 무변경 → order_loop/observe/shadow
   emit 경로 byte-동작 보존). 즉 `TradeJournalWriter`/`EventLogWriter`/order_loop·observe 의 jsonl 헬퍼가
   `<name>-<date>.jsonl` 로 쓰되, 호출부 시그니처 불변.
   - ★ **date 소스**: emit wall-clock(KST)인가 event ts 파생인가. 권고 = **session_date(KST) 주입**(hidden-clock
     금지·결정론·테스트가능 — writer 생성 시 `session_date` 또는 clock 주입). order_loop/observe 는 이미 세션
     날짜 보유(run context). swing CLOSE(day-3)는 그날 파티션에 — 의도된 cross-day span(D7·builder가 event_id
     페어링이라 무관).
2. **reader span-glob**: `read_trade_events`(D3·04)와 D7 ShadowBook 복원이 **레거시 단일 `trade_events.jsonl`
   ∪ 신규 `trade_events-*.jsonl` 전체를 read**(정렬·event_id dedup은 build_closed_trades 가 이미 멱등 처리).
   전환 중 데이터 orphan 0(reader 먼저 관용화 → writer 전환 = transition-safe 순서).
3. **scope ★**: 1차 = **trade_events 만**(학습루프·D3/D7/대시보드 의존) 날짜파티션 + reader span. 나머지
   (alerts/risk_score/rvol_band/reconciliation)는 2차 슬라이스(동형·독립). reject_records 는 이미 날짜 파일명
   (`KR_<date>.jsonl`)·verdict 도 → 측정 스택은 이미 부분 파티션.
4. **retention 배치**: 신규 `scripts/run_retention.py`(+ launchd 03:00 KST·D3 cohort 슬롯 인접·멱등 `.done`
   마커). 3단계 = ①닫힌 날짜 파티션 zstd/gzip 압축(active=오늘 파티션 미접촉) ②측정 집계 롤업(reject→parquet
   는 후속) ③cutoff raw 삭제(클래스별 티어). **trade_events=무한 보존**(90d後 압축만·삭제 금지·감사필수).

## 클래스별 티어 (DATA_LIFECYCLE §5 D4 표)
| 데이터 | raw 보존 | 집계후 삭제 | 메커니즘 |
|---|---|---|---|
| trade_events | 무한·90d後 압축 | **금지** | 날짜파티션→90d後 zstd |
| reconciliation | 1–2년 | 아니오 | 30–90d後 압축 |
| alerts | 14–30일 | 아니오 | cutoff後 삭제 |
| risk_score·rvol_band | 30–90일 | 선택(요약 롤업) | 요약後 raw drop |
| reject_records | 90–180일 | 예(edge/cohort 롤업) | parquet→180d後 drop |
| thesis | 30d prune ✓ | — | 유지 |

## 구현 순서 (transition-safe·한 슬라이스/세션)
1. **D4-S1 reader 관용화**(봇-off·쓰기경로 무접촉): `read_trade_events`/D7 복원이 legacy ∪ `*-<date>.jsonl`
   span-glob. dangling 회피 위해 S2 와 **묶어 원자적**(reader 먼저 머지하되 같은 세션 S2 writer 전환).
2. **D4-S2 trade_events writer 날짜파티션**(★date 주입·call-site 무변경·order_loop/shadow byte-동작 보존).
   검수 최상(order-path 인접·shadow sink). round-trip(writer 날짜파티션→reader span→build_closed_trades).
3. **D4-S3 retention 배치 + launchd**(압축/cutoff·멱등·trade_events 삭제금지·dry-run 기본).
4. (후속) 나머지 로그 클래스 날짜파티션·reject parquet 롤업.

## 검수 (자체 스택·Codex 영구중단)
S2 = order-path 인접(shadow sink write) → `/deep-review` order-path 렌즈 + 자체 narrow + byte-동작 grep
(order/shadow emit 1bit 불변 실증) + pytest 회귀 0. `self-reviewed, no cross-model` 정직 표기.

## 잔여/주의
- 활성(오늘) 파티션 미접촉 불변식(압축은 닫힌 날짜만).
- gitignore `shared/logs/**/*.jsonl`(46)·`*.json`(47) = 신규 `*-<date>.jsonl`·`.gz` 커버 확인 필요(.gz 추가 검토).
- D6(Gen1 retire+dashboard Gen2)와 독립이나 dashboard reader 도 span-glob 필요(D6 연계).
