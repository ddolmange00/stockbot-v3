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
1. **D4-S1 reader 관용화 ✅**(봇-off·쓰기경로 무접촉): `trade_event_partition_paths`(legacy 단일 + `*-<date>.jsonl`·
   결정론 정렬) + `read_trade_events_span`(파일별 malformed 합산·손상 raise). 소비처 전환: run_eod_cohort(span),
   dashboard ShadowPerfReader(span·라이브 UI 라 손상 honest-skip 유지·cohort 의 raise 와 대비). D7 ShadowBook 복원은
   trade_events 가 아니라 `shadow_book.json`(단일 state)을 읽으므로 무관(plan §2 표현 정정).
2. **D4-S2 trade_events writer 날짜파티션 ✅**: `trade_events_filename(session_date)`(파일명 1소스·date 검증 fail-loud)
   + `TradeJournalWriter(session_date=None default=legacy byte-identical)`. **date 주입 = run context trading_date(KST)**:
   - order_loop = 부팅 sink None 생성 + **order_tick 매 틱 `journal.bind_session_date(trading_date)`**(이미 산출한
     trading_date 재사용·now_fn 추가 read 0=per-tick 1-read 불변식 보존·cross-midnight 자동 회전·순수 경로 스왑 I/O 0).
   - ShadowBook = 부팅 초기값 + **consider_entry/manage 매 패스 `_rotate_partition(now)`**(observe 24/7 데몬이라
     overnight swing 관리가 자정 횡단 → 회전 필수). order-path 가산성: `test_journal_sink_does_not_change_order_path`
     (rep_a==rep_b 제출/포지션/realized). round-trip(writer 날짜파티션→span→build_closed_trades) + cross-day E2E.
   **검수 = 자체 v3-safety-reviewer(order-path 렌즈·blind)**: 5 claim 전부 confirmed·CRITICAL/MAJOR 0·byte-additive.
   `self-reviewed, no cross-model`(Codex 영구중단). pytest 4522→4549·ruff clean.
3. **D4-S3 retention 배치 + launchd ✅**(2026-06-29): 순수 planner `engine/exit_attribution/retention.py`
   (`RetentionPolicy`·`plan_file`/`plan_partition_dir`·결정론·I/O 무접촉) + 래퍼 `scripts/run_retention.py`
   (os.stat mtime + gzip/unlink·**dry-run 기본**·`--apply` 시에만 변경·`--today` 주입 결정론·.done 멱등 마커).
   **trade_events 삭제 금지 코드-집행**: `TRADE_EVENTS_POLICY.delete_after_days=None` → DELETE 액션 0(+plan_partition_dir
   assert 로 불변식 재확인)·90d後 gzip 압축만(가역). **활성 가드 2중**: 파일명 date >= today **OR** mtime date >= today
   → SKIP_ACTIVE(장수명 데몬 방어). **legacy 미접촉**(date 없는 `trade_events.jsonl`=닫힘 판정 불가·planner 미매칭).
   압축본 .gz 는 raw-only reader 미포함=아카이브(plan §39 결정·90d+ 데이터는 rolling cohort 밖·gunzip 복구). gitignore
   `*.gz`+`.retention/` 추가. 신규 28테스트(policy 검증·planner 전 분기·script dry-run/apply/active/never-delete/멱등/
   legacy/no-op)·pytest 4524→4552. **launchd plist=주인님 승인 대기**(`com.stockbot.v3.trader.retention`·평일 03:30 KST=
   cohort 03:00 後 순서보장·--apply·scripts/launchd 보호경로·스크래치패드 보존). 검수=자체(dead-code/batch·order-path 무관·
   never-delete 불변식 테스트+assert·dry-run 기본·self-reviewed no cross-model).
4. **나머지 로그 클래스 + reject ✅**(2026-06-29·owner "4개 전부 + reject gzip"): 공통 헬퍼
   `engine/shared/utils/log_partition.py`(dated_log_filename/partition_paths·kst_partition_date·append_dated_jsonl)
   1소스화(trade_events 위임). **risk_score/rvol_band**=DynamicThresholdTracker record(partition_date) write +
   span read(rolling-window threshold **불변** 증명)·policy compress30/delete90. **alerts/reconciliation**=
   record-ts 자기-라우팅(append_dated_jsonl·per-tick bind 불요·cross-midnight 정확·make_alert_sink+reconcile
   finding_sink)·policy alerts(c7/d30)·reconciliation(c30/no-delete). **reject_records**=이미 KR_<date>.jsonl
   파티션 → RetentionPolicy.separator("_") 일반화 + REJECT_POLICY(c90/d180)·run_retention reject_dir 스캔.
   **reject parquet 롤업 ✅(graceful-optional)**: `engine/measurement/reject_rollup.py`(순수 build_reject_rows[중첩→
   JSON 평탄화]·merge_dedup[first-wins·scan_id/symbol/reject_time] + parquet I/O[pyarrow lazy]) + run_retention
   `--parquet-rollup`(압축/삭제 前 실행=raw 보존 後 cutoff·pyarrow_available 선체크 → 미설치 graceful skip=배치 생존·
   gzip 그대로). 누적+dedup 으로 180d raw drop 後에도 이력 보존. owner gzip dep-free 결정 존중(pyarrow 선택·활성화=
   `pip install pyarrow`). gitignore .gz/.parquet 확장. 신규 34테스트·pytest 4522→4582(+2 skip pyarrow).

## 검수 (자체 스택·Codex 영구중단)
S2 = order-path 인접(shadow sink write) → `/deep-review` order-path 렌즈 + 자체 narrow + byte-동작 grep
(order/shadow emit 1bit 불변 실증) + pytest 회귀 0. `self-reviewed, no cross-model` 정직 표기.

## 잔여/주의
- 활성(오늘) 파티션 미접촉 불변식(압축은 닫힌 날짜만).
- gitignore `shared/logs/**/*.jsonl`(46)·`*.json`(47) = 신규 `*-<date>.jsonl`·`.gz` 커버 확인 필요(.gz 추가 검토).
- D6(Gen1 retire+dashboard Gen2)와 독립이나 dashboard reader 도 span-glob 필요(D6 연계).
