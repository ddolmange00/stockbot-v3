# STOCKBOT V3 — 제품 전체 로드맵

> **이 파일의 역할:** 대표님이 확정한 제품 전체 순서와 Phase 승격 조건의 단일 SSOT.
> 현재 Phase 안의 구체 작업 순서와 완료 정의는 해당 Phase 계획으로 내려보낸다.
> 현재 실행 Phase는 **Phase 2 — Research Desk**이며, 상세 실행 큐는
> [`flow_V2/PLAN.md`](flow_V2/PLAN.md)다.
>
> 마지막 사실 대조: 2026-07-30 · branch `session/shadow-kis-dashboard-hardening-20260722`

## 1. 문서 권위와 읽는 순서

```text
PHASES.md
  제품 전체 순서 · Phase 목표 · 진입/완료/승격 조건

└─ flow_V2/PLAN.md
   현재 Phase Research 작업의 열린 작업 · 우선순위 · 검증 게이트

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
| **1** | 스캔·후보·시나리오가 동일 evidence identity로 연결되는 Research 데이터 기반 | **완료** |
| **2** | 종목분석·차트·워치리스트·브리핑·포지션 분석을 제공하는 Research Desk | **구현 게이트 충족 · 승격 승인 대기** |
| **3** | 미장·토스 조회와 Web·Telegram·Discord read-only 표면 | 별도 승인 트랙 |
| **4** | 승인된 시나리오를 소비하는 선택형 Shadow 자동매매·관제 | **의도적 중지 · 별도 승인** |
| **5** | 실계좌 연결과 주문 전 과정을 실발주 없이 검증하는 Live 환경 | 잠금 |
| **6** | 검증된 최소 시드 Micro-live | **잠금** |
| **7** | 재검증을 통과할 때만 단계적으로 증액 | **잠금** |

**승격 원칙:** 일부 코드가 존재한다는 이유로 Phase를 완료 처리하지 않는다. 아래 완료 게이트를
전부 통과하고 대표님이 다음 단계 진입을 승인해야 상태를 올린다.

## 3. Phase 1 — Research 데이터 기반

### 목표

자동매매가 나중에 그대로 소비할 수 있는 Research 정본을 다음 폐회로로 완성한다.

```text
원천 revision → ScanRunEvidence → CandidateEvidence
             → ScenarioMatchSet(supported/rejected receipt)
             → 동일 identity read projection
```

### 현재 검증된 사실

- 스캔 → 후보 파일 → 후보×지원 playbook `ScenarioMatchSet` → scenario queue → read-only surface/Desk가
  동일 scan/candidate/scenario identity를 보존한다.
- 각 playbook은 독립 strategy lineage·가격 좌표·leg와 confirmation/invalidation/timeout/freshness predicate를
  가지며 `SUPPORTED` 또는 `REJECTED(reason/evidence)` 하나로 귀결된다.
- provider 부분 실패는 candidate evidence의 결측·reject receipt로 남고 정상 후보를 빈 목록으로 지우지 않는다.
- 상주 자동매매 runner는 대표님이 성과·장세·CPU 부하를 이유로 의도적으로 중지했다. Phase 1 인수에는
  runner 재기동이나 Shadow 포지션 생성이 필요하지 않다.

### 완료 게이트

- [x] 모든 scan run과 candidate에 불변 ID, PIT cutoff, source revision·health·coverage·결측·reject 사유 영속
- [x] 같은 run의 후보와 화면 projection이 동일 `candidate_evidence_id`를 보존
- [x] 모든 후보×지원 playbook이 `SUPPORTED(scenario_id)` 또는 `REJECTED(reason/evidence)` 하나로 귀결
- [x] scenario가 strategy version, machine confirmation/invalidation/timeout, entry/stop/target, leg와
  freshness requirement를 가져 향후 자동매매가 UI 파싱 없이 소비 가능
- [x] stale·broken·offline·unsupported를 구분하고 일부 source 실패가 정상 섹션을 빈 값으로 덮지 않음
- [x] one-shot scan 또는 오프라인 fixture로 `AUTOMATION OFF` 끝→끝 재현
- [x] Desk와 향후 bot consumer의 evidence identity parity 계약 테스트

상세 작업·현재 우선순위는 [`flow_V2/PLAN.md`](flow_V2/PLAN.md)만 갱신한다.

## 4. Phase 2 — Research Desk와 Workstation 확장

### 목표

대표님이 후보를 빠르게 검토하고 종목을 깊게 분석해 시나리오와 워치리스트를 관리하는 1인 Research
Workstation을 만든다. CLI·Web·향후 bot은 Phase 1 정본을 다시 계산하지 않는다.

### 완료 게이트

- [x] 후보 목록의 빠른 종목요약과 `[D]` 전체 종목분석 6개 local tab
- [x] 기업·재무제표·공시·뉴스·가격·수급·차트의 source/as-of/revision/health 제공
- [x] 별도 시나리오 화면과 워치리스트 등록·제거·메모의 durable request/receipt
- [x] `PREMARKET/INTRADAY/POSTMARKET` 독립 브리핑과 장중 이력
- [x] 보유·가상·외부 수동 포지션을 소유권별로 분리한 비실행 Position Review 오프라인 계약
- [x] AUTO OFF에서 후보→분석→시나리오→워치리스트 왕복과 재시작 멱등 검증
- [x] 최소·일반·와이드 터미널과 stale·partial·broken·offline 시각 검증

현재 Research 데이터·Desk·브리핑과 ownership별 Position Review의 끝→끝 오프라인 인수는 완료됐다.
동일 종목의 `BOT_SHADOW`와 `MANUAL_EXTERNAL`을 독립 position ID·가격·원 시나리오·authority로 투영하는
통합 fixture와 목록/상세 캡처가 이 게이트를 닫는다. 토스 OpenAPI 1.2.5 기반 GET-only client, 계좌
redaction, `external_broker_snapshot.v1`, 별도 one-shot producer와 credential-free Desk refresh는 Phase 3
사전 구현일 뿐이다. 공식 OAuth env·등록 IP를 사용한 실제 holdings probe, stale 전환과 운영 채택은 아래
Phase 3 게이트이며 Phase 2 오프라인 Workstation 완료 조건이 아니다. 실제 snapshot이 없을 때는 계속
`NOT_WIRED`를 정상 상태로 유지한다.

## 5. Phase 3 — 별도 어댑터와 read-only 표면

### 목표

KR Research Desk 인수를 앞당기지 않는 별도 트랙으로 미장, 토스 수동포지션 조회, Web·Telegram·Discord
표면을 연결한다. 모든 표면은 Phase 1~2 정본의 adapter이며 새 신호·주문 경로를 만들지 않는다.

### 완료 게이트

- [ ] `us_flow/plan.md` 소유 미장 세션·달력·시세·비용·데이터 adapter
- [ ] 토스 공식 Open API의 accounts/holdings GET-only 격리 snapshot과 `MANUAL_EXTERNAL` ownership
- [ ] Web·Telegram·Discord가 동일 analysis/scenario/briefing identity를 읽는 renderer 구조
- [ ] 계좌·토큰·내부 경로 redaction과 주문·취소·kill 해제 경로 구조적 금지

각 트랙은 대표님 별도 승인 전 착수하지 않는다.

## 6. Phase 4 — 선택형 Shadow 자동매매 consumer

### 목표

Phase 1~2에서 승인된 `scenario_id/revision` cohort만 기존 RiskGate·Shadow 실행 경로에 연결한다.
자동매매는 Research 데이터를 재계산하거나 UI snapshot을 파싱하지 않는다.

### 완료 게이트

- [ ] `ApprovedScenarioManifest`가 scan run, scenario revisions, evidence identity와 expiry를 pin
- [ ] 같은 종목 복수 시나리오의 `FIRST_VALID_WINS` 원자적 claim과 결정적 tie-break
- [ ] 포지션은 하나의 `originating_scenario_id/revision`에 귀속하고 형제 좌표로 관리하지 않음
- [ ] confirmation 부족·execution block·invalidation·expiry를 분리해 fail-closed
- [ ] 봇 OFF가 신규진입 DISARM과 기존 포지션 MANAGE_ONLY를 분리
- [ ] 재기동·손상·stale·hard-death 복구와 판단·거부·effect 영속
- [ ] 대표님이 cohort를 명시 승인하기 전 주문 없는 상태 유지

## 7. Phase 5 — Live 환경 무발주 검증

### 목표

`shadow → live_dry_run → micro_live → scale_live` 순서에서 `live_dry_run`을 구조적 no-order로 검증한다.

### 완료 게이트

- [ ] `shadow / live_dry_run / live` 모드·쓰기 파티션·부트 가드 계약
- [ ] 실잔고·주문가능현금·보유·미체결·체결·취소 조회와 would-submit intent 영속
- [ ] 주문 제출 client 부재와 Shadow/would-submit 입력·수량·가격·거절 사유 parity
- [ ] 부분체결·응답유실·중복응답·재시작·unknown 주문 fail-closed
- [ ] env 전환 전 자동 preflight와 명확한 rollback

Phase 5가 끝나도 실발주는 자동으로 열리지 않는다.

## 8. Phase 6–7 — 자본 승격

### Micro-live 진입 조건

- [ ] Phase 1–5 전부 완료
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
- Phase 1 Research 데이터 열린 작업·순서 변경: `flow_V2/PLAN.md`
- 계층 세부 설계·실사 근거: 해당 `flow_V2/<layer>/plan.md`
- 구현 완료 사실: 해당 `README.md`
- 완료 로그·폐기된 계획: 압축 인덱스 `docs/phases_archive.md` 또는 git 이력
- `STATUS.md`는 가장 최신 실행 커서 하나만 유지하며 계획을 복제하지 않는다.
