# 구현계획 — discovery/gates (← v3_discord/scanner/gates)

> Stage 2 첫 stage-이동. byte-identical 이동(로직 동결·경로만). order-path 무관(scanner-side·trade-inert).

## 목적
펀넬 초기 hard 필터 + cheap scout 4종을 engine/discovery/gates로 이동. engine/discovery 패키지 정착.

## 방식
1. `engine/discovery/__init__.py` 신설(빈 패키지).
2. `git mv v3_discord/scanner/gates engine/discovery/gates`(history 보존·gates/__init__.py 동반).
3. import 재배선(7 소비처 + 이동 파일 내부): `v3_discord.scanner.gates` → `engine.discovery.gates`.
4. 로직 변경 0. scout 가중/임계 동결(원칙 G·측정 후 보완).
5. 과도기 cross-ref 허용: gates → `v3_discord.scanner.{models,datasources.krx_universe}`(미이동) 유지.

## 검증
- pytest 4323 회귀 0 + ruff clean + import smoke.
- Codex 적대검수(scanner-side tier): 이동 순수성·누락·과매치.

## 완료 (Stage 2 · 커밋 예정)

- **이동**: `git mv v3_discord/scanner/gates engine/discovery/gates`(4 모듈+__init__, R100 history 보존) +
  `engine/discovery/__init__.py` 신설. import 재배선 7 소비처(scan_runner·scan_orchestrator·kis_stock_status_provider
  + 테스트 4) `v3_discord.scanner.gates` → `engine.discovery.gates`. 로직 변경 0.
- **분석 결과**(꼼꼼·스킵 금지): 4종 전부 증거 기반·결함 0. scout 가중/임계는 측정-게이트(원칙 G)라 동결.
  보완은 forward 측정 후(research §3 기록).
- **검증**: import smoke OK · **pytest 4323 회귀 0** · ruff clean.
- **Codex 적대검수**(gpt-5.5 xhigh, read-only): 코드 **clean**(gates 4모듈 R100 0-diff·상수 보존·7 소비처 재배선·
  순환 0). LOW 1건=문서 잔여 `scanner.gates` → 검증: provenance 표기("← scanner/gates")는 정상, 진짜 stale은
  module_map/research citation(테스트 무영향) → migration-end 일괄 재조정(MIGRATION §5).
- **과도기 의존**: gates → `v3_discord.scanner.{models,datasources.krx_universe}`(미이동) 유지 → models→shared·
  datasources→discovery/providers 이동 시 해소.
