# 자료조사 — discovery/orchestration (← pipeline/{scan_orchestrator,provider_bundle} + live_providers)

> Stage 2 discovery 마무리. 펀넬 오케스트레이션 3모듈을 engine/discovery/orchestration로 이동.

## 1. 대상 (3 모듈)

| 모듈 | 줄 | 역할 |
|---|---|---|
| `scan_orchestrator.py` | 650 | 스캔 펀넬 오케스트레이터(01→05 배선·전 단계 조립) |
| `provider_bundle.py` | 93 | ScannerProviderBundle — enrich provider 객체 typed 컨테이너(skeleton §6 U1) |
| `live_providers.py` | 349 | settings → KIS/KRX authed provider 빌더(#3 sector_rs 가드 포함) |

## 2. 분석 (relocation — orchestration 배관)

- 3모듈 = **오케스트레이션/배선/빌더**(점수 가중·임계 없음) → 측정-게이트 대상 0 → byte-identical 이동.
- ⚠️ **과도기 ref 대량**: scan_orchestrator가 ~15 scanner 모듈 import — 대부분 **미이동**(candidate_ranker[04]·
  engine_router/specialist_runner/enrich_runner/market_context_builder/signal_enrichment[02]·candidate_writer[05]·
  reject_tracker[11]·thesis_store/thesis_tracker[04]·engine_registry[12]·sector_rs·dart_disclosure·close_strength·
  models). → engine.discovery.orchestration → v3_discord.scanner.* 일시 의존(각 stage 이동 시 해소·순환 금지 확인).
- live_providers는 engine.discovery.providers(이동완료) import = clean + 일부 scanner 모듈(과도기).

## 3. 이동 충격

- 소비처: scan_orchestrator 8 · provider_bundle 2 · live_providers 2.
- 재배선: `v3_discord.scanner.pipeline.scan_orchestrator`→`engine.discovery.orchestration.scan_orchestrator`,
  `…pipeline.provider_bundle`→`…orchestration.provider_bundle`, `v3_discord.scanner.live_providers`→`…orchestration.live_providers`.
- test_live_providers.py(직전 신규)·test_scan_runner.py 동반 갱신.

## 4. 검수

- Codex 적대 배치 스캔(650줄 orchestrator의 error-handling·fail-soft·부분실패 처리 — providers 때 partial-market 류 잠재결함 횡단).
