# flow_V2 — 매매 엔진 설계·구현 사전 (계층별 = trade/ 미러)

> **구조(owner 2026-07-12 재편)**: flow_V2는 이제 **재설계 과정 일지**(구 S0~S7 단계)가 아니라, **trade/ 코드
> 계층을 그대로 미러**한 **엔진 사전**이다. 각 계층 폴더 = trade/ 의 같은 이름 폴더에 대응하고, 그 안 `README.md`
> 하나가 **그 층 엔진들이 뭘 하는지 · 어떤 전략/원리로 작동하는지 · 자료조사 근거 · 최종 구현 세부**를 담는다.
> 코드가 SSOT, 이 문서는 미러(각 엔진 행에 `file:line`) — 엔진을 추가·변경하면 그 커밋에서 해당 계층 문서도 갱신.

## 계층 지도 (매매 흐름 순)

| flow_V2 계층 | ↔ trade/ | 무엇을 담나 | 문서 |
|---|---|---|---|
| **observe** | trade/observe (55) | 유니버스 스캔 펀넬·데이터 provider·시장맥락 — "무엇을 후보로 볼까" | [observe/README.md](observe/README.md) |
| **levels** | trade/levels (11) | 지지/저항 좌표 생산(수평·이평·피보·빗각 추세선) | [levels/README.md](levels/README.md) |
| **strategy** | trade/strategy (92) | **스캔 전략(검색식 15)·탐지 엔진 58·진입 전략(playbook 11)·매트릭스** — 결정핵 | [strategy/README.md](strategy/README.md) |
| **entry** | trade/entry (23) | 활성화·트리거 감시·진입 결정·시나리오 큐·사다리 | [entry/README.md](entry/README.md) |
| **risk** | trade/risk (10) | 리스크 사이징·kill_switch·포트폴리오 heat·Allocator | [risk/README.md](risk/README.md) |
| **execute** | trade/execute (11) | 발주 유일 지점·주문 상태기·reconcile·체결 모델 | [execute/README.md](execute/README.md) |
| **manage** | trade/manage (12) | 포지션 관리(손절 트레일·부분익절·time-stop·피라미딩) | [manage/README.md](manage/README.md) |
| **learn** | trade/learn (38) | 측정·귀인·forward 검증·reject 추적·환류 | [learn/README.md](learn/README.md) |
| **infra** | trade/infra (23) | 단일 러너·런타임 루프·표면 export·알림 sink·영속 | [infra/README.md](infra/README.md) |
| **shared** | trade/shared | 계약(contracts)·KIS 스택·경로 SSOT·유틸 | [shared/README.md](shared/README.md) |
| **surface** | surface/ | 운영표면(discord 무키·telegram sink) | [surface/README.md](surface/README.md) |

## 각 계층 문서의 공통 형식

1. **계층 역할** — 이 층이 매매 흐름에서 하는 일 + 입력→출력 + 불변식/red line.
2. **엔진 표** — 엔진(파일)별: 뭘 하나 · 어떤 전략/원리 · 자료조사 근거 · 구현 세부 · `file:line`.
3. **잔여/미해결** — 열린 백로그 항목(prior 조정·평일 probe·후속 슬라이스).

## 흐름·작업 계획 SSOT (2026-07-14)

| 문서 | 역할 |
|---|---|
| **[FLOW_MAP.md](FLOW_MAP.md)** | 끝→끝 매매 흐름 + **스캔전략×시나리오 완전성 감사**(playbook 11·SCREENER 15·갭 G1–G10) |
| **[PLAN.md](PLAN.md)** | **통일 작업 계획** — Phase S(시나리오)→E(진입전)→M(측정)→A(스캔알파)→P(관리)→L(점화) |
| **[BACKLOG.md](BACKLOG.md)** | 열린 항목 포인터(본문은 PLAN §7) |

## 설계 이력·상세 plan

- **아키텍처 결정(D1~D5)** = [00_MASTER_PLAN.md](00_MASTER_PLAN.md) (단일 프로세스·워치리스트 SSOT·전략 결정핵·
  표면 디커플·data/ 4계층). 요약은 [.claude/rules/architecture.md](../.claude/rules/architecture.md).
- **외부 아이디어 차용** = [02_external_ideas.md](02_external_ideas.md).
- **관리 21결정·conviction** = [manage/plan.md](manage/plan.md) (작업 순서 귀속 = PLAN Phase P).
- **구조 스탑 TF** = [strategy/plan_stop_placement.md](strategy/plan_stop_placement.md) (작업 순서 = PLAN S1).
- 구 S0~S7 **과정 일지**(단계별 plan/research/result)는 재편 시 제거 — 자료조사·구현 내용은 위 계층 문서로
  흡수됐고, 과정 기록은 git 이력(`git log -- flow_V2/`)에 보존된다.
