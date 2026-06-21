# 구현계획 — discovery/orchestration

> Stage 2 discovery 마무리. 3모듈 byte-identical 이동(orchestration 배관·점수 없음).

## 방식
1. `engine/discovery/orchestration/__init__.py` 신설 + `git mv` 3파일(scan_orchestrator·provider_bundle·live_providers).
2. import 재배선: `…pipeline.scan_orchestrator`/`…pipeline.provider_bundle`/`…live_providers` → `engine.discovery.orchestration.*`.
3. pipeline/__init__.py 잔여 참조 정리(있으면). 로직 변경 0.
4. 과도기 ref(scan_orchestrator → 미이동 scanner 모듈) 유지·순환 0 확인.

## 검증
- pytest 4327 회귀 0 + ruff clean + import smoke. Codex 적대 배치 스캔(error-handling·부분실패).

## 완료 (Stage 2 discovery 마무리 · 커밋 예정)
- **이동**: 3모듈 `git mv` → engine/discovery/orchestration(R100/R98 history 보존)+`__init__`. import 재배선
  (scan_orchestrator 8·provider_bundle 2·live_providers 2 소비처 + test). 로직 변경 0.
- **검증**: import smoke OK · pytest 4327 회귀 0 · ruff clean(7 isort).
- **Codex 적대검수**(gpt-5.5 xhigh): A)이동 순수성 **clean**(R100/R98·코드 잔여 0·재배선 완전) B)순환참조 **0**
  (engine.discovery.orchestration → v3_discord.scanner.* 과도기 의존이 cycle 안 만듦·import smoke 확인)
  C)scan_orchestrator(650줄) error-handling 배치 스캔 = **LOW 1건**(아래 §5b deferred).
- **Codex C 검증(맹신 금지)**: ScanReport.candidate_count/reject accepted_count가 `min(len(ranked),top_n)` 사전계산인데
  candidate_writer가 whitelist 위반 후보를 quarantine(`_to_candidate_item`→None)→**다음 후보 backfill**. 불일치는
  **quarantine ∧ backfill 부족(thin ranked)** 조건만 = 실재하나 LOW(quarantine 희귀). 근본=writer가 path만 반환.
  → **05 candidate_writer 마이그레이션 시 수정**(writer 실제 count 반환+orchestrator 배선·회귀테스트, 반환계약 변경은
  그 유닛이 clean). MIGRATION §5b 추적. 이번 이동은 byte-identical이라 무관.

## ⇒ discovery stage 완료 (gates·classify·providers·orchestration ✅)
잔여: #1 krx_bar(owner 결정)·C count(05 deferred). 다음 stage = 02 signals.
