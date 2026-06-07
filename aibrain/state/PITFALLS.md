# PITFALLS — STOCKBOT V3 (반복 실수 등록부)

> REFLECT(LOOP ⑧)에서 자가점검 YES면 여기 등록. 다음 사이클이 같은 함정에 빠지지 않게.
> V3 `.claude/rules/principles.md`의 사고 사례와 중복되면 거기를 가리킨다(중복 SSOT 금지).

## 등록된 함정
- **추정 금지 누수**: 식별자·값·필드명을 1차 출처 직접 확인 없이 기억/관행으로 채움(V2 vwap 사고,
  codex 슬러그 사고). 크기·중요도 무관. 쓰기 직전 1차 출처 복붙. → `.claude/rules/principles.md` A.
- **측정 없는 가중**: 새 신호를 forward edge 측정 전 family_scores에 가중(§G 위반·과적합). family 비움 유지.
- **lookahead**: 미완료봉·reject 이전 분봉·당일 high 혼입을 missed로 집계. forward는 reject_time 이후만.
- **선언≠집행**: "verified" 단어만 저널에 있고 실제 pytest 미실행. AB-0006이 기계강제로 닫는 중.
