# STOCKBOT V3 검수 규칙

## 원칙

- 검수는 도구 이름이 아니라 **독립된 관점, 재현 가능한 근거, 실제 코드 대조**로 판정한다.
- 외부 모델 호출은 의무가 아니다. 사용하지 않은 backend를 사용했다고 표기하지 않는다.
- reviewer finding은 자동 채택하지 않고 accepted/rejected/uncertain으로 재판정한다.
- 문서 의도·정적 wiring·테스트 wiring·실제 runtime composition을 구분한다.

## 변경별 검수

| 변경 | 필수 |
|---|---|
| docs-only | 링크·삭제 참조·권위 드리프트·diff check |
| 일반 로직 | 영향 pytest·ruff·import + 필요 시 deep-review |
| 신호/측정 | 위 검증 + `quant-reviewer` |
| 주문/리스크/복구 | 위 검증 + `safety-auditor` + adversarial review |
| 전략/사이징/승격 | `strategy-reviewer` + quant/safety 소관 분리 |
| Live 점화 | Phase 게이트·대표님 승인·owner-gated probe·rollback 증거 |

## deep-review

`.claude/commands/deep-review.md`와 `.claude/workflows/deep-review.js`를 사용한다. reviewer에게 저자의
결론을 주입하지 않고 계약·파일·diff만 제공한다. 찾은 문제는 메인이 실제 코드로 재검증한다.

## 완료 보고

```text
검토 범위
실행 명령과 정확한 결과
accepted findings
rejected findings와 기각 근거
uncertain / 미실행 검증
runtime composition 근거
잔여 위험과 다음 owner
```

“완전 검증”, “안전 보장” 같은 표현은 실제 범위를 넘어 사용하지 않는다.
