# PITFALLS — STOCKBOT V3 (반복 실수 등록부)

> REFLECT(LOOP ⑧)에서 자가점검 YES면 여기 등록. 다음 사이클이 같은 함정에 빠지지 않게.
> V3 `.claude/rules/principles.md`의 사고 사례와 중복되면 거기를 가리킨다(중복 SSOT 금지).

## 등록된 함정
- **추정 금지 누수**: 식별자·값·필드명을 1차 출처 직접 확인 없이 기억이나 관행으로 채움.
  크기·중요도와 무관하게 쓰기 직전 현재 코드와 계약을 직접 확인한다. → `.claude/rules/principles.md` A.
- **측정 없는 가중**: 새 신호를 forward edge 측정 전 family_scores에 가중(§G 위반·과적합). family 비움 유지.
- **lookahead**: 미완료봉·reject 이전 분봉·당일 high 혼입을 missed로 집계. forward는 reject_time 이후만.
- **선언≠집행**: "verified" 단어만 저널에 있고 실제 검증 명령을 실행하지 않음. 완료 보고에는
  실행 명령과 결과가 함께 있어야 한다.
- **동시 writer 레이스(2026-06-08 실측)**: 같은 working tree/`.git/index`에서 attended 세션 + 무인 `/goal`(또는 다수 세션)이 동시에 쓰면, 한 쪽 `git add -A`가 다른 쪽 **반쪽 상태를 커밋**한다(실측: 하드닝 이전 취약 guard가 커밋됨). aibrain lock(LOOP §1)이 강제되지 않으면 발생. → 쓰기 사이클은 한 번에 하나. 무인 `/goal`은 attended 세션과 동시 실행 금지(또는 lock 획득 후만). 커밋은 `git add -A` 대신 **명시 pathspec**으로 자기 변경만 격리.
