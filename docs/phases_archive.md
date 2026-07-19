# STOCKBOT V3 — 완료·폐기 기록 압축 인덱스

> 이 파일은 **현재 계획이 아니다.** 제품 순서는 [PHASES.md](../PHASES.md), Phase 1 실행 큐는
> [flow_V2/PLAN.md](../flow_V2/PLAN.md), 구현 사실은 계층별 README가 우선한다.

## 원문 복구

2026-07-19 이전 3,157줄·약 468KB의 verbatim 로그는 Git에 보존돼 있다.

```bash
git show ae6ea9e:docs/phases_archive.md
git log --follow -- docs/phases_archive.md
```

과거 로그의 경로·모델명·완료 수치·작업 우선순위는 당시 스냅샷이다. 현재 코드에서 다시 확인하지
않고 작업 근거로 사용하지 않는다.

## 문서 체계 변천

| 시기 | 당시 구조 | 현재 판정 |
|---|---|---|
| 2026-05~06 | `v3_discord`·`v3_trader`·`engine` 중심 Phase 0~5 | 패키지와 계획 체계 모두 폐기 |
| 2026-06 | SCAN·Track A/B·R-track·P1~P9 캠페인 | 완료·부분완료가 섞인 역사 기록 |
| 2026-07 초 | `trade/` 단일 KR 코어로 이주 | 현재 코드 경계의 출발점 |
| 2026-07-17 | UPGRADE_CAMPAIGN W1~W7 | 구현 로그는 Git/계층 README, 열린 일만 현행 plan으로 이관 |
| 2026-07-19 | Shadow 중심 제품 로드맵 재정의 | `PHASES.md → flow_V2/PLAN.md → layer plan/README` 확정 |

## 2026-07-17 캠페인 결과 요약

아래는 완료 로그의 압축 색인이다. 세부 diff·테스트 결과는 Git 커밋과 현재 코드를 직접 확인한다.

- **W1 Entry:** retest 상태, setup invalidation, 확정 사건, re-intake와 watchlist lane 배선 보강
- **W2 Strategy:** situation·target·leg2·tranche split·style별 stop floor 계약 보강
- **W3 Observe:** provider·coverage·시장 컨텍스트 관측 보강
- **W4 Manage:** stop/partial/time-stop/rescenario와 상황 bias 보강
- **W5 Execute/Infra/Learn:** 파일명 정리, scan runner 분리, deny/attribution 측정 보강
- **W6 Surface:** Shadow R/MFE/MAE·시나리오·퍼널·cohort 표시 보강
- **W7 Runtime:** 부팅·주기 re-intake와 2-lane scenario 흐름 보강

이 캠페인에서 `[x]`였다는 사실은 현재 Phase 1 전체 완료를 뜻하지 않는다. 필수 전략 전체의
producer→consumer→runtime 관통, 평일 실측, 장기 운영, 승격 기준은 `flow_V2/PLAN.md`에서 다시 판정한다.

## 2026-07-19 종결 확인

- AB-0001: OOS 학습·측정 하니스 구 계획 종결
- AB-0008: portfolio allocator 런타임 소비 확인 후 종결
- AB-0009: conviction·watcher intent 차별화 소비 확인 후 종결
- Discord 기능·채널 구성은 제품 Phase 5로 보류
- 과거 intake 10건은 삭제된 패키지 경로를 전제로 해 `superseded` 처리

## 2026-07-19 문서 통합

다음 파일의 현재 유효 내용은 새 SSOT에 병합하고 원본은 삭제했다.

| 삭제한 문서군 | 병합 위치 |
|---|---|
| `flow_V2/00_MASTER_PLAN.md`, `BACKLOG.md`, `UPGRADE_CAMPAIGN.md` | `PHASES.md`, `flow_V2/PLAN.md`, 이 압축 인덱스 |
| 계층별 빈 `goal.md`, `research.md` | 계층 `plan.md`의 목표·근거·완료 조건 |
| strategy 세부 plan 3개 | `flow_V2/strategy/plan.md` |
| entry `design_C1.md` | `flow_V2/entry/plan.md`, `entry/README.md` |
| manage 세부 plan 2개 | `flow_V2/manage/plan.md`, `manage/README.md` |
| `plan_desk_report.md` | observe/entry/manage/learn/surface plan·README |
| `02_external_ideas.md` | 채택 전 후보만 관련 계층 plan의 보류 후보로 압축 |

## 현재로 승계한 미완 영역

정확한 체크박스와 순서는 [flow_V2/PLAN.md](../flow_V2/PLAN.md)가 소유한다.

- SH-1 필수 전략·관리·청산 범위 잠금과 1:1 런타임 추적
- SH-2 provider·limiter·NXT·provenance·호출 예산
- SH-3 시나리오 완전성·사건 발화·평일 실측·미진입 이유·parity
- SH-4 체결 충실도·risk·계획 추가매수·동적 관리·복구
- SH-5 비용 차감 성과·귀인·거절 코호트·prior 환류·정책 경계
- SH-6 장기 무인운영·watchdog·복구·알림·환경·품질 게이트
- SH-7 사전 고정 표본·성과·안정성 승격 기준

## 폐기된 규칙

- 특정 외부 모델이나 특정 명령을 완료의 필수 조건으로 삼는 규칙
- 삭제된 패키지 경로를 현재 구현 대상으로 사용하는 규칙
- Dashboard·Telegram·Discord가 매매 코어와 별도 판단을 만드는 구조
- 코드 존재·정적 등록·테스트 전용 배선을 실제 런타임 완료로 간주하는 판정
- 과거 완료 로그를 현재 backlog로 자동 재등재하는 운영

## archive 유지 규칙

- 새 장문 완료 로그를 이 파일에 verbatim으로 붙이지 않는다.
- 현재 결과는 계층 README, 열린 후속은 계층 plan, 전체 순서는 `PHASES.md`에만 기록한다.
- 세부 실행 증거는 Git diff·테스트 결과·aibrain journal에 남긴다.
- archive는 월별 압축 인덱스 수준만 유지한다.
