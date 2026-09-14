# CHARTER — STOCKBOT V3

> 자율 작업이 따라야 하는 프로젝트 목표·범위·금지사항. 슬라이스 순서는 `PLAN.md` §1이 우선한다.

## 목표

현재 목표는 **Phase 1 Shadow 자동매매 완성**이다. `PLAN.md`의 STR/DAT/MEA/OPS 항목을 따라 다음 폐회로를
실데이터·주문 0 환경에서 완성한다.

```text
관찰 → 스캔 → 시나리오 → 진입 판단 → 가상 체결
     → 관리 → 청산 → net 성과·귀인 → 개선
```

Live·실자본은 `PLAN.md` §6 LIVE 게이트를 앞지르지 않는다.

## 범위

- KR 코어: `trade/`
- 표면: `surface/`, `dashboard/`
- US 코어: `us_trade/`(통합 자본, 같은 골격)
- 계획·구현 설명: `PLAN.md`, `STRATEGY.md`, `ARCHITECTURE.md`, 패키지 `README.md`
- 운영·검증: `scripts/`, `tests/`, `aibrain/`

삭제된 `engine/`, `v3_trader/`, `v3_discord/`, `out_*`, 구 `shared/`, 구 `flow/`는 현재 범위가 아니다.

## 절대 금지

- 대표님 승인 없는 prod 점화·실주문·env 비밀 변경·kill 해제·launchd 활성화
- 주문 게이트·kill·reconcile·buying-power·position ownership 우회
- 측정 결과를 좋게 만들기 위한 표본·기간·성과 기준 사후 변경
- stale/unknown/corrupt 상태를 정상이나 빈 상태로 강등
- `aibrain/engine/*` 자율 수정

## 완료 판정

문서·정적 registry·테스트 wiring·실제 runtime composition을 구분한다. 코드가 존재한다는 이유만으로
구현 완료나 운영 완료로 판정하지 않는다. 실행 증거와 `PLAN.md` §6 LIVE 게이트가 필요하다.
