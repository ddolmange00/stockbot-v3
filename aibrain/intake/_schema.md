# IN-* frontmatter 스키마 (SSOT)

> `aibrain/intake/IN-NNNN.md` 1개 = 자료 1건. 이 파일이 frontmatter 필드·허용 vocabulary의 단일 SSOT.
> `scripts/aibrain/intake_index.py --check` 가 이 파일의 `vocab` 블록 기준으로 검증한다.

## 필드

**필수 5종** (입수 마찰 최소화 — 나머지는 triage 시 채움):
- `id` — `IN-NNNN` (4자리 순번, AB-*와 독립 네임스페이스)
- `source_ref` — 1차 출처 경로(+섹션). 예: `aibrain/research/github_2026-06-14/05_entry_exit_scenario.md#2-1`
- `summary` — 1줄 요약(무슨 자료·무엇에 쓸까)
- `target_modules` — 적용 대상 코드 경로 리스트. 예: `[v3_trader/entry, v3_trader/position]`
- `status` — 라이프사이클(아래 vocab)

**선택**(triage/승격 시 채움):
- `source` — `research` | `owner-dropped` | `session-idea` | `external-paper`
- `date` — `YYYY-MM-DD`
- `applies_to_systems` — 논리 시스템 라벨 리스트(vocab). 코드 import 아님(방화벽 무관, 분류 라벨일 뿐)
- `priority` — `P0`~`P3`
- `measurement_gate` — 측정 게이트 종류(vocab). ⚠️ intake는 데이터 평면이라 강제력 없음 — 승격 시
  backlog(AB-*)의 `verification_required`/trial로 **이관**되어야 실효(README 승격 규칙)
- `linked_backlog` — 승격된 AB-* 리스트. 예: `[AB-0003]`
- `linked_slices` — 연결 PHASES/슬라이스. 예: `[PHASES §P5, docs/refactor_plan.md slice 4]`
- `license_note` — 라이선스 경고(코드 차용 전 LICENSE 확인. 예: mlfinlab 유료 All-Rights-Reserved)
- `tags` — 자유 태그 리스트

## 허용 vocabulary (intake_index.py --check 가 파싱)

`applies_to_systems` 라벨은 실측 코드 구조 기반(원칙 A). 폴더 리팩토링 시 여기만 갱신.

```vocab
status: new, triaged, applied, rejected, superseded
priority: P0, P1, P2, P3
measurement_gate: forward-verdict, tag-lift, none-substrate
systems: scanner.universe, scanner.filter, scanner.scout, scanner.classifier, scanner.router, scanner.specialist, scanner.signal-enrichment, scanner.family-aggregator, scanner.ranker, scanner.writer, trader.activation, trader.entry, trader.risk, trader.position, trader.execution, trader.feed, trader.watch, trader.loop, trader.telegram, measurement.reject_tracker, measurement.thesis_cohort, measurement.verdict, measurement.backtest, infra.aibrain, infra.dashboard, infra.data-source, llm.ollama-advisor, llm.candidate-brief
```

## 예시

```
---
id: IN-0001
source: research
source_ref: aibrain/research/github_2026-06-14/05_entry_exit_scenario.md#2-1
date: 2026-06-14
summary: time-stop / peak-giveback / same-level-block 청산 4종 (V3 미구현)
target_modules: [v3_trader/entry, v3_trader/position]
applies_to_systems: [trader.entry, trader.position]
status: new
priority: P2
measurement_gate: tag-lift
linked_backlog: [AB-0003]
license_note: IlJuniorlI/TradingBot — MIT 확인 필요
tags: [exit-logic, position-management]
---
본문: 4기법 요약 + V3 격차 + 측정 계획(family 비운 채 forward verdict).
```
