---
name: brainstorming
description: 비자명한 STOCKBOT V3 기능·아키텍처·전략 설계 전에 현재 코드와 계획을 확인하고 선택지를 비교해 현행 plan에 설계를 기록한다.
---

# STOCKBOT V3 Brainstorming

## 권위

- 열린 작업·슬라이스: `PLAN.md`(루트)
- 전략 설계: `STRATEGY.md` · 구조 설계: `ARCHITECTURE.md`
- 근거: `plan/<주제>.md` 해당 절과 코드·테스트 증거
- 구현 사실: 해당 `README.md`

별도 `docs/superpowers`나 임의 계획 파일을 만들지 않는다. 역사 문서와 삭제된 구 경로를 현행 설계
근거로 사용하지 않는다.

## 절차

1. 관련 `PLAN.md` ID, `plan/<주제>.md` 절, 실제 producer/consumer/runtime을 읽는다.
2. 문제·제약·성공조건·금지범위를 사실로 고정한다.
3. 2~3개 선택지를 장단점·안전·운영비용·되돌림 기준으로 비교한다.
4. 추천안을 객관적으로 제시하고 대표님 결정이 필요한 정책만 분리한다.
5. 확정 설계를 `STRATEGY.md`/`ARCHITECTURE.md` 해당 절에 기록하고 `PLAN.md` ID에 연결한다.
6. 구현 후 `aibrain/CHECKS.md`에 맞게 검증하고 계층 README를 갱신한다.

단순 문서 교정·기계적 변경·이미 plan에 잠긴 작업에는 이 절차를 강제하지 않는다.
