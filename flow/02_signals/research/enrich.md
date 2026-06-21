# 자료조사 — signals/enrich (← signal_enrichment/ + pipeline/enrich_runner)

> Stage 3. enrich 도메인 패키지(signal_enrichment 6 + enrich_runner)를 engine/signals/enrich로 이동.

## 1. 대상

- `signal_enrichment/`(패키지, 168줄 __init__ + 6 서브모듈): flow(315)·momentum(236)·intraday(215)·
  fundamentals(161)·news(65)·**breadth(30)**. __init__이 6 서브모듈 공개 API(*_vote·enrich_*·TAG_*)를 **re-export**(소비처 경로 불변).
- `pipeline/enrich_runner.py`(146): provider-gated soft enricher 실행 테이블.

## 2. ⚠️ breadth 처리 (2-step)

- breadth.py = **scan-level 시장폭**(MIGRATION상 **03 market_context** 소속, "breadth 제외"). 그러나 signal_enrichment
  `__init__` re-export에 breadth가 엮여 있어 **breadth만 분리하면 __init__ 수술 + breadth용 잔여 __init__ 필요 = 위험**.
- **결정**: 패키지째 engine/signals/enrich로 이동(breadth transitional 동거) → **03 market_context 유닛에서**
  `engine/signals/enrich/breadth` → `engine/market_context/breadth` 재이관(__init__ breadth re-export도 그때 정리). 안전·byte-identical.

## 3. 분석 (relocation·동결)
- 6 enrich 모듈 = leaf 신호(flow_signals/factors/fundamentals/event·이동완료) 소비 → SpecialistVote 태그 합성. soft·family={} measure-then-weight.
- 이미 engine.signals.{flow_signals,factors,fundamentals,event}.* import(직전 이동들로 재배선됨) → engine→engine. 임계 동결(원칙 G).
- 과도기 ref: enrich_runner/__init__이 미이동 scanner 모듈 import(engine_registry[12]·intraday_signals/market_breadth/sector_rs[02/03]·models[shared]) → 일시 유지.

## 4. 이동 충격
- 소비처 다수(~25): orchestration(scan_orchestrator·provider_bundle·live_providers 이동완료)·scan_runner·reject_tracker
  (flow_cohort·sector_cohort·signal_unit_registry)·quality_reversal_cohort·테스트 다수.
- 재배선: `v3_discord.scanner.signal_enrichment` → `engine.signals.enrich` (패키지+전 서브모듈) ·
  `v3_discord.scanner.pipeline.enrich_runner` → `engine.signals.enrich.enrich_runner`.

## 5. 검수
- Codex 적대: 이동 순수성(__init__ re-export 보존) + 순환(enrich↔leaf signals) + div0/None 배치.
