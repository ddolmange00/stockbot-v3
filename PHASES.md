# STOCKBOT V3 — 제품 전체 로드맵

> **이 파일의 역할:** 대표님이 확정한 제품 전체 순서와 Phase 승격 조건의 단일 SSOT.
> 현재 Phase 안의 구체 작업 순서와 완료 정의는 해당 Phase 계획으로 내려보낸다.
> 현재 실행 Phase는 **Phase 1 — Shadow 자동매매 완성**이며, 상세 실행 큐는
> [`flow_V2/PLAN.md`](flow_V2/PLAN.md)다.
>
> 마지막 사실 대조: 2026-07-19 · branch `main` · HEAD `ae6ea9e`

## 1. 문서 권위와 읽는 순서

```text
PHASES.md
  제품 전체 순서 · Phase 목표 · 진입/완료/승격 조건

└─ flow_V2/PLAN.md
   Phase 1 Shadow의 열린 작업 · 우선순위 · 검증 게이트

   └─ flow_V2/<layer>/plan.md
      코드 실사 근거 · 함수·분기표·테스트를 포함한 세부 작업계약

   └─ flow_V2/<layer>/README.md
      현재 코드가 실제로 하는 일의 검증된 설명
```

- 현재 실행 커서만: `aibrain/state/STATUS.md`
- 끝→끝 런타임 지도: `flow_V2/FLOW_MAP.md`
- 시스템 완전성 판정표: `flow_V2/SYSTEM_CHECKLIST.md`
- 완료·폐기·과거 캠페인 근거: `docs/phases_archive.md`와 git 이력
- 미장 프로그램: `us_flow/plan.md`. 현재 제품 Phase를 자동으로 앞당기지 않는 별도 보류 트랙이다.

## 2. 전체 승격 순서

| Phase | 목표 | 현재 판정 |
|---|---|---|
| **1** | 원하는 매매 시스템을 주문 없는 Shadow로 완성 | **진행 중** |
| **2** | Shadow의 판단·상태·성과를 그대로 보여주는 증권사급 Dashboard | 대기 · 부분 코드 존재 |
| **3** | 중요 알림과 이동 중 조회를 제공하는 Telegram 모바일 관제 | 대기 · 알림 기반 일부 존재 |
| **4** | 실계좌 연결과 주문 전 과정을 실발주 없이 검증하는 Live 환경 | 대기 · 안전 기반 일부 존재 |
| **5** | 외부 사용자용 Discord 분석·브리핑·스캔 표면 | 후순위 · 기존 부분 구현 동결 |
| **6** | 검증된 최소 시드 Micro-live | **잠금** |
| **7** | 재검증을 통과할 때만 단계적으로 증액 | **잠금** |

**승격 원칙:** 일부 코드가 존재한다는 이유로 Phase를 완료 처리하지 않는다. 아래 완료 게이트를
전부 통과하고 대표님이 다음 단계 진입을 승인해야 상태를 올린다.

## 3. Phase 1 — Shadow 자동매매 완성

### 목표

대표님이 원하는 매매 체계를 다음 폐회로로 완성한다.

```text
관찰 → 스캔 → 시나리오 → 진입 판단 → 가상 체결
     → 포지션 관리 → 청산 → 비용 반영 → 귀인·성과 → 개선
```

### 현재 검증된 사실

- `trade.infra.runner`가 `TRADE_MODE` 기본값 `shadow`로 실제 가동한다.
- Shadow는 주문 client를 만들지 않는 구조적 no-order 경로다.
- 스캔 → 후보 → 시나리오 큐 → Shadow 진입·관리 → 영속 원장의 기본 배선은 존재한다.
- 부분 구현·평일 실측·운영 신뢰성·성과 승격 기준은 아직 모두 닫히지 않았다.

### 완료 게이트

- [ ] 대표님이 원하는 전략·진입·관리·청산 범위를 목록화하고 각 항목을 구현/보류/제외로 확정
- [ ] 모든 필수 전략이 `관찰 → 시나리오 → 진입 → 관리 → 청산 → 측정`으로 실제 관통
- [ ] 매수·미진입·추가매수·부분청산·완전청산의 이유와 입력 provenance 영속
- [ ] 세금·수수료·슬리피지와 갭 체결을 반영한 net 성과
- [ ] 재시작·손상 상태·stale data·프로세스 hard-death의 복구 및 탐지
- [ ] Shadow와 향후 Live가 공유하는 판단 계약의 parity 검증
- [ ] 평일 장중 probe와 미배선 provider를 소유 작업으로 닫음
- [ ] 시장 국면별 최소 표본·net expectancy·MDD·연속손실·집중도 기준을 사전에 고정
- [ ] 정해진 관측기간 동안 무인 가동 안정성과 위 성과 기준을 통과

상세 작업·현재 우선순위는 [`flow_V2/PLAN.md`](flow_V2/PLAN.md)만 갱신한다.

## 4. Phase 2 — 증권사급 Dashboard

### 목표

봇이 실제로 판단하고 기록한 정본을 그대로 보여주는 1인 운영 관제실을 만든다. Dashboard가
별도 분석·판단을 만들면 안 된다.

### 완료 게이트

- [ ] 계좌·포지션·손익·시나리오·후보·종목분석·판단 타임라인 제공
- [ ] 날짜·종목·전략·시장 국면별 검색과 과거 거래 재생
- [ ] “왜 샀나 / 왜 안 샀나 / 왜 더 샀나 / 왜 팔았나”를 같은 원장에서 연결
- [ ] 화면 수치와 snapshot/ledger를 자동 대조하고 stale·broken·offline을 구분
- [ ] 시스템 프로세스·데이터·브로커·알림 건강 상태 제공
- [ ] STOCKBOT Dashboard 상주 실행·재시작·healthcheck 운영 배선
- [ ] localhost 접근통제·Host 검증·민감정보 redaction·보안 회귀 테스트
- [ ] 실제 브라우저에서 주요 화면과 오류 상태 시각 검증

현재 `dashboard/` read-only API와 화면 코드는 있으나 STOCKBOT 상주 Dashboard는 운영 배선되지 않았다.

## 5. Phase 3 — Telegram 모바일 관제

### 목표

이동 중에는 중요한 사건을 즉시 받고, 필요한 현황을 조회한다. 초기 Telegram은 조회·알림 전용이며
주문·취소·kill 해제 권한을 갖지 않는다.

### 완료 게이트

- [ ] 진입·추가매수·부분청산·완전청산 알림
- [ ] kill·data stale·상태 손상·주문 불일치·프로세스 사망/복구 알림
- [ ] `/status`, `/positions`, `/today`, `/scan`, `/symbol`, `/alerts`, `/health` 조회
- [ ] durable 기록 선행 → bounded 비동기 전송 → 실패 재시도 → 성공 후 dedup
- [ ] active mode·boot ID·PID를 확인하는 외부 watchdog 운영 배선
- [ ] 메시지에서 토큰·계좌·민감 경로가 노출되지 않는 회귀 테스트

현재 비동기 notifier와 일부 critical fan-out은 존재하지만 조회형 봇과 외부 watchdog 운영은 미완성이다.

## 6. Phase 4 — Live 환경 무발주 검증

### 목표

운영자는 env에서 모드를 명확히 선택하고, 시스템은 실계좌·실잔고·주문 전 과정을 검증하되
`live_dry_run`에서는 주문 제출 능력을 구조적으로 갖지 않는다.

```text
shadow → live_dry_run → micro_live → scale_live
```

`live_dry_run`은 아직 구현된 모드가 아니라 이 Phase의 산출물이다. 현재 runner는 `shadow|live`만 허용한다.

### 완료 게이트

- [ ] `shadow / live_dry_run / live` 모드·쓰기 파티션·부트 가드 계약
- [ ] live-dry-run에서 실잔고·주문가능현금·보유·미체결·체결·취소 조회
- [ ] 주문 제출 client를 만들지 않고 `would_submit` intent만 영속
- [ ] Shadow 결정과 would-submit의 입력·수량·가격·거절 사유 parity
- [ ] prod 주문별 조회 → OSM reconcile → durable sidecar → 재시작 복원
- [ ] 부분체결·응답유실·중복응답·재시작·unknown 주문 fail-closed 검증
- [ ] kill 발동 시 모든 미체결 BUY 취소·취소확인·불명확 상태 동결
- [ ] 주문가능현금과 미체결 예약금을 반영한 buying-power gate
- [ ] prod TR ID·필수 필드·조회·취소 응답을 owner-gated probe로 확인하고 fixture 고정
- [ ] env 전환 전 자동 preflight와 명확한 rollback 절차

Phase 4가 끝나도 실발주는 자동으로 열리지 않는다.

## 7. Phase 5 — Discord 외부 사용자 표면

### 목표

Dashboard·Telegram이 검증한 같은 분석 정본을 외부 사용자가 보기 좋은 형태로 제공한다. Discord 안에
새 분석 로직이나 브로커 제어 로직을 만들지 않는다.

### 완료 게이트

- [ ] 종목분석·장전/장마감 브리핑·스캔·축약 포지션·사후 회고
- [ ] Dashboard/Telegram과 동일한 정본을 읽는 renderer/adapter 구조
- [ ] 계좌·실현손익·내부 경로 등 공개 금지 필드 제거
- [ ] guild/channel/user/role allowlist와 명령별 cooldown
- [ ] 일반 사용자 기능과 operator 기능 권한 분리
- [ ] 주문·취소·kill 해제 등 브로커 제어 경로 구조적 금지

현재 Discord 코드와 데몬은 일부 존재하지만 기능 확장은 Phase 5까지 동결한다.

## 8. Phase 6–7 — 자본 승격

### Micro-live 진입 조건

- [ ] Phase 1–4 전부 완료
- [ ] 사전에 고정한 Shadow 표본·시장 국면·net 성과·MDD 기준 통과
- [ ] 장기 무인운영·복구·알림·reconcile 기준 통과
- [ ] live-dry-run parity 기준 통과
- [ ] 최소 시드·종목당 한도·일손실·DD·동시 포지션 제한 확정
- [ ] 대표님 명시 승인

### Scale-live 원칙

기간이나 감으로 증액하지 않는다. 각 증액 단계마다 성과·운영 안정성·reconcile·손실 한도를 다시
검증하고 대표님이 승인해야 한다. 기준 미달이면 직전 시드 또는 live-dry-run으로 즉시 강등한다.

## 9. 변경 규칙

- 전체 순서·Phase 완료 게이트 변경: `PHASES.md`
- Phase 1 열린 작업·순서 변경: `flow_V2/PLAN.md`
- 계층 세부 설계·실사 근거: 해당 `flow_V2/<layer>/plan.md`
- 구현 완료 사실: 해당 `README.md`
- 완료 로그·폐기된 계획: 압축 인덱스 `docs/phases_archive.md` 또는 git 이력
- `STATUS.md`는 가장 최신 실행 커서 하나만 유지하며 계획을 복제하지 않는다.
