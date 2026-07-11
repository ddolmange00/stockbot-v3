# trade/entry — 시나리오 큐·진입 결정 (흐름 4)

> S0 골격. 상세 설계(큐 상태기계·activation gate)는 S4에서 채운다. candidate 파일 프로세스 경계를
> in-process 시나리오 큐로 대체하는 핵심 폴더.

## 역할
strategy가 낸 시나리오를 **시나리오 큐**에 적재(즉시 진입 아님·끝물 FOMO 차단) → activation gate로 감시
승격 → 워처가 zone 도달 감시 → 진입 결정(action) 산출. "언제 진입 조건이 실제로 충족됐나"를 소유.

## 입력 → 출력
- 입력: strategy의 랭킹 후보 + 부착 전략 + 시나리오, levels의 LevelMap, observe의 실시간 시세.
- 출력: zone 도달·조건 충족 시 진입 요청 → **risk/**(evaluate 단일 게이트). risk 통과분만 execute로.
- 인접 계약: entry는 "진입 조건 충족" 판정까지, 실제 발주 승인은 risk, 발주는 execute(역할 경계).

## 이주 소스 (engine/ 현 위치)
- `engine/entry/` (~22) — entry_decider·conviction·tranche_plan·loose_entry·limit_reaper·assembly/
  (position_factory·signals_assembler) · execution/(entry_gate·order_state_machine·order_reconciler 등 —
  KIS 브로커 스택은 execute/로 분리 귀속).
- `engine/activation/` (~17) — activation/(activation_engine·rvol_band·conditions) · watch/(watcher·watch_queue·
  entry_confirm·invalidation·engine_lens) · candidate_loader/(loader — **파일경계 대체 시 재설계**).
- 대략 ~39파일(execute 귀속 KIS 스택 제외).

## 불변식 / red line
- **시나리오 큐 불변식**: zone 도달 전 발주 금지(끝물 FOMO 차단). candidate 계약의 정신("매수 신호 아님·
  계획서") 승계 — 시나리오 적재 ≠ 매수 결정(MASTER R4·§2-B).
- **candidate 파일경계 폐기**: 구 `shared/candidates/*.json` + C1~C10 게이트(stale/만료/재로드) → in-process
  큐 + 크래시 복구 영속(`data/state/scenario_queue.json` atomic + lock). 프로세스 경계가 아니라 crash-only 내부 상태.
- 진입·증액은 반드시 risk evaluate 선행(주문 단일경로).
- SL no-retreat·anti-martingale(충동 물타기 금지·계획 사다리 허용)·1R 불변(진입 사이징 계약).

## 귀속 스테이지
S4(진입·집행 직결 — 파일경계 폐기·시나리오 큐 in-process). order-path 최상검수 + Grok 교차 의무.

## 미해결 설계 질문
- candidate_loader C1~C10 게이트(stale/만료/재로드) 중 in-process 전환 후에도 필요한 불변식(예: 데이터
  stale 시 진입 억제)과 소멸할 게이트(파일 만료·재로드) 구분 → S4에서 게이트별 전수 분류(원칙 H).
- 시나리오 큐 상태기계(WATCH→APPROACH→ENTER·TTL·쿨다운) 정의 — 크립토 scenario_queue 패턴 참조하되 KR/KIS
  시맨틱으로 재정의 → S4.
