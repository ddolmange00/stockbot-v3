# flow_V2 — Phase 1 문서 인덱스

> 제품 전체 순서와 승격 조건은 [PHASES.md](../PHASES.md), 현재 Shadow 작업 큐는
> [PLAN.md](PLAN.md)가 단일 SSOT다.

## 문서 구조

```text
PLAN.md                   Phase 1 열린 작업·순서·완료 게이트
FLOW_MAP.md               실제 끝→끝 producer → consumer → runtime 지도
SYSTEM_CHECKLIST.md       시스템 완전성 판정표

<layer>/plan.md           해당 SH-ID의 세부 작업계약
<layer>/README.md         현재 코드가 실제로 하는 일
```

빈 `goal.md`·`research.md`, 완료 캠페인 로그 전용 문서, 중복 세부 계획은 2026-07-19에 위 구조로
통합했다. 과거 원문이 필요하면 [docs/phases_archive.md](../docs/phases_archive.md)의 Git 이력 포인터를
사용하며 현재 작업 근거로 직접 재사용하지 않는다.

## 계층

| 계층 | 세부 계획 | 구현 사실 | 주 소유 SH |
|---|---|---|---|
| observe | [plan](observe/plan.md) | [README](observe/README.md) | SH-2, SH-5.3 |
| levels | [plan](levels/plan.md) | [README](levels/README.md) | SH-2.4, SH-3.1 |
| strategy | [plan](strategy/plan.md) | [README](strategy/README.md) | SH-1, SH-3, SH-5 |
| entry | [plan](entry/plan.md) | [README](entry/README.md) | SH-3 |
| risk | [plan](risk/plan.md) | [README](risk/README.md) | SH-4.2, SH-7 |
| execute | [plan](execute/plan.md) | [README](execute/README.md) | SH-4.1, SH-4.5 |
| manage | [plan](manage/plan.md) | [README](manage/README.md) | SH-4.3~4.5 |
| learn | [plan](learn/plan.md) | [README](learn/README.md) | SH-5, SH-7 |
| infra | [plan](infra/plan.md) | [README](infra/README.md) | SH-2.1, SH-6 |
| shared | [plan](shared/plan.md) | [README](shared/README.md) | 공통 계약 |
| surface | [plan](surface/plan.md) | [README](surface/README.md) | Phase 1 최소 관측·알림 |

## 갱신 규칙

- 열린 작업·우선순위 변경: `PLAN.md`
- 계층 세부 계약 변경: 해당 `plan.md`
- 구현·런타임 사실 변경: 해당 `README.md`
- 완료 장문 로그: 파일을 새로 만들지 말고 git 이력 또는 압축 archive 인덱스
- 새 문서는 위 세 파일로 표현할 수 없는 독립 책임이 검증된 경우에만 만든다.
