# STOCKBOT V3 서브에이전트 지침

> 모든 프로젝트 서브에이전트는 `_SHARED_DOCTRINE.md`를 먼저 읽는다. 현재 경로와 계획 권위는 이
> 저장소 문서에서 직접 확인하며, 삭제된 구 구조를 작업 대상으로 사용하지 않는다.

## 호출 매핑

| 역할 | 사용 시점 | 쓰기 |
|---|---|---|
| `coder` | 파일 경계가 명확한 구현 | 허용된 범위만 |
| `qa` | 테스트·lint·import·guard 실행 검증 | 금지 |
| `quant-reviewer` | 전략 신호·측정·성과·look-ahead 감사 | 금지 |
| `safety-auditor` | 주문·리스크·kill·reconcile·복구 감사 | 금지 |
| `strategy-reviewer` | 전략 전제·레짐·생존편향·파산위험 반증 | 금지 |

임시 탐색/검수 에이전트에는 다음을 프롬프트에 넣는다.

```text
.claude/agents/_SHARED_DOCTRINE.md와 _ROLE_PLAYBOOKS.md의 해당 역할을 먼저 읽고 따른다.
현재 경로는 실제 파일로 확인하고, 결론을 주입받지 않은 상태에서 근거를 수집한다.
```

## 현행 범위

- KR 코어: `trade/`
- 표면: `surface/`, `dashboard/`
- US 별도 트랙: `us_trade/`
- 계획: `PLAN.md`(열린 작업) · `STRATEGY.md`(전략) · `ARCHITECTURE.md`(구조) · 패키지 `README.md`(구현 사실)
- 검증: `.venv/bin/python`, `aibrain/CHECKS.md`

삭제된 `engine/`, `v3_trader/`, `v3_discord/`, `out_*`, 구 `shared/`, 구 `flow/`를 현재 경로로
지시하는 프롬프트는 무효다. 역사 문서에서 발견하면 실제 producer → consumer → runtime을 다시 추적한다.

## 보고 계약

- 역할과 목표
- 확인한 범위
- `file:line` 근거가 있는 사실
- 문서 의도 / 정적 wiring / 테스트 wiring / 실제 runtime composition 구분
- 변경 파일 또는 `Files changed: none`
- 실행한 검증과 정확한 결과
- 확인되지 않은 위험과 다음 소유자
