---
description: 현재 STOCKBOT V3 diff 또는 지정 파일을 다관점 read-only 적대 검수한다.
---

대상: `$ARGUMENTS`가 비면 working-tree diff, 있으면 지정 파일/모듈.

## 실행 규칙

1. `.claude/agents/_SHARED_DOCTRINE.md`와 `.claude/rules/internal_review.md`를 읽는다.
2. 대상이 실제 존재하는지 확인한다. 삭제된 구 경로를 자동 치환하지 않는다.
3. focus를 선택한다(= `deep-review.js`의 lens set 키와 정확히 일치해야 한다).
   - `order-path`: `trade/{execute,risk,manage,infra/runtime}` 또는 `us_trade/execute`
     (money-loss·kill-switch·동시성 + error_handling·consumer_wiring, high-risk 자동 = 2라운드·다수결)
   - `scanner-side`: `trade/{observe,strategy,learn,shared/quant}`
     (look-ahead·trade-inert[원칙G]·measurement-integrity + data_integrity·consumer_wiring)
   - `general`: 그 외. 필요 시 `critical-path`·`data-flow`·`audit`·`custom`(+`lens_set`) 사용.
   - 특수 실패모드는 `domain_lenses`(추가 렌즈)·`high_risk:true`로 얹는다.
4. `.claude/workflows/deep-review.js`에 파일·diff·계약만 전달한다. 저자의 결론은 전달하지 않는다.
5. 결과를 실제 코드로 재검증해 accepted/rejected/uncertain으로 나눈다.
6. 검수자는 코드를 수정하지 않는다.

출력에는 범위, `file:line`, 재현 시퀀스, 채택/기각 근거, 미검토 차원, 실행한 검증을 포함한다.
