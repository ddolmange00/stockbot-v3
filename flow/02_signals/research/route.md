# 자료조사 — signals/route (← pipeline/{engine_router,specialist_runner})

> Stage 3. 펀넬 라우팅·specialist 실행 2모듈을 engine/signals/route로 이동.

## 1. 대상
| 모듈 | 줄 | 역할 |
|---|---|---|
| engine_router | 48 | classified 후보 → specialist 엔진 라우팅(engine_registry 파생) |
| specialist_runner | 211 | specialist 엔진 실행(fan-in) |

## 2. 분석 (relocation)
- 둘 다 **라우팅/실행 배관**(점수 가중 없음·specialists가 계산) → byte-identical 이동.
- 과도기 ref: scanner.{engine_registry[12]·models[shared]·specialists.adapters[02/specialists 미이동]} → 일시 유지.
- 검수: specialist_runner의 엔진 실행 fail-soft·None/빈 vote 처리 div0 배치(Codex).

## 3. 이동 충격
- 소비처 ~7: orchestration/scan_orchestrator(이동완료) + 테스트(algorithm_inventory·close_strength·engine_registry·
  new_signal_adapters·ranking_honesty·specialist_adapters).
- ⚠️ **패키지-import 스타일 2건**(test_new_signal_adapters·test_specialist_adapters: `from pipeline import engine_router`)
  → dot 패턴 외 별도 수정 + pytest collection 적발.
- 재배선: `v3_discord.scanner.pipeline.{engine_router,specialist_runner}` → `engine.signals.route.{…}`(dot + package-import).

## 4. 검수
- Codex 적대: 이동 순수성 + 패키지-import 잔여 0 + specialist_runner fail-soft/div0/None 배치.
