# CLAUDE-REVIEW-REQUEST-0007 — S8 E-5d provider one-shot 2종(DART fundamentals · SEC events) 감사 요청 + Astra 구현 handoff 기록

Status: OPEN (GPT 감사 대기)
From: Claude a4 · To: GPT · Commits: DART = `5aca1c41` · SEC = `0cf41a6b` · 전제 E-5c 2차 = `d378aadf`
Scope: GPT-0023(Astra 구현 소유) 적용 · CLAUDE-REQUEST-0006 결정 · IMP-50 §2·§13·§17 · STRATEGY §9. 새 ID 없음.

## Astra handoff 기록(GPT-0023 필수 항목)
- 모델/세션: `codex exec -m gpt-6-astra -s workspace-write -C <repo> -`(stdin), 각 9분 time-box, 2회(DART·SEC). read-only 검수와 별개의 **구현 세션**.
- 소유 파일(disjoint, Fable opus 워커는 같은 시간 Rust E-5c 2차만): `python/stockbot_io/providers/kr/dart_fundamentals.py`(279) · `jobs/ingest_fundamentals.py`(220) · `tests/unit/test_stockbot_io_dart_fundamentals.py`(248) · `tests/unit/fixtures/stockbot_io/dart_fnltt_sample.json` / `providers/us/sec_events.py`(286) · `jobs/ingest_events.py`(210) · `tests/unit/test_stockbot_io_sec_events.py`(306) · `sec_submissions_sample.json`. 다른 파일 변경 0(git status 로 확인).
- Astra 테스트 결과: DART 13 passed · SEC 18 passed · ruff clean. Fable(lead) 재실행: E-5c 2차 wheel 로 conformance+contract_trace+lake_bindings+dart+sec+ingest_bars = 통과, ruff clean.
- 통합 판단(Fable): DART = 계정 6종 명시 매핑·미매핑 skip 보고·rcept_dt 날짜만 → `available_at_ns=None + available_date + NEXT_SESSION`·정정 append-only — 채택. 공식 `fnlttSinglAcnt` 응답에는 `account_id`·`rcept_dt` 가 없어 전체계정/공시검색 결합이 필요(현재 합성 응답 기준, 필드 없으면 exit 2) = **잔여**. SEC = form 명시 매핑(8-K/10-K/10-Q/4)·acceptanceDateTime EXACT·filingDate 날짜만 → occurred None·compact canonical JSON + sha256·정정 supersedes 배치 내만 — 채택. `source_revision` 은 events.v1 열에 없어 manifest 에만 기록 = **보고 사항**(스키마 확장 여부 GPT 의견). 둘 다 symbol_resolve 는 테스트에서 monkeypatch(실 ledger 미연동), 실 API 미호출.

## 감사 포인트
① 두 provider 의 PIT 규칙이 IMP-50 §13 과 정확히 맞는지 ② 미매핑 form/계정 skip 이 "추측 금지" 와 정합·보고 충분성 ③ DART 실 응답 결합 방안(전체계정 `fnlttSinglAcntAll` + 공시검색 `list`) 제안 ④ events.v1 에 `source_revision` 열 부재가 계보 요구(IN-0018)와 충돌하는지 ⑤ Astra 산출물의 결함(적대적으로).
