# STOCK DESK 완성형 증권 워크스테이션 구현계획

> **작업 에이전트 필독:** 작업별로 `executing-plans` 스킬을 사용한다. 이 문서는 `PHASES.md`와
> `flow_V2/PLAN.md`에 종속된 구현계획이며, 별도의 제품 상태 SSOT가 아니다. 해당 코드·테스트·런타임
> 증거가 모두 만들어진 뒤에만 Phase 상태를 갱신한다. 이 문서의 항목은 해당 권위 문서에 SH-ID 또는
> Phase 2 작업으로 편입되기 전에는 실행 큐가 아니다. 현재 Phase 2 오프라인 구현 게이트는 충족됐고
> 다음 Phase 진입은 대표님 승격 승인 대기 상태다. 실제 Toss OAuth 조회, runner 재기동과 자동매매
> consumer는 각각 Phase 3·4의 별도 승인 범위다.
>
> **독립검수:** 2026-07-30 Grok 읽기 전용 교차검수 판정은 `ACCEPT_WITH_MAJOR_AMENDMENTS`였다. 반영한
> 핵심 보완은 Phase 경계 분리, Desk 주문경로 경계 가드, 명령 receipt 원장, 섹션별 partial-failure UX,
> 현행 9-page 내비게이션 정합, US/LAB/AI 후순위화다.
> 2026-07-30 작업 6~7 구현 후 Grok 재검수는 `PASS (조건부)`, CRITICAL 0건이었다. 지적된 live
> `Position.run_id`와 journal entry-order ID 불일치는 별도 `journal_trade_id`의 생성·grow·crash recovery·
> 저장 round-trip으로 수정했다. AUTO Enter의 계획/실제 진입가 병렬 표시와 POSITIONS Enter/P 상세 원천
> 통일도 반영했다. 비용·stop rule provenance와 관리 미선택 대안 원장은 생산자 부재로 계속 미완료다.
> 2026-07-30 토스 수동포지션 최신 슬라이스 Grok 읽기 전용 재검수는 `PASS`, CRITICAL/HIGH 0건이었다.
> LOW 2건(annotation 저장소 손상 가시성, isolation violation CLI 정형 실패)을 로컬 실패 테스트로 재현해
> 각각 `ANNOTATION_STORE_BROKEN` fail-closed projection과 typed `TossIsolationViolation`으로 수정했다.
> 검수 범위·판정·재현은 [evidence](../evidence/2026-07-30-stock-desk-current/grok-toss-manual-position-review.md)에 남겼다.
> bot-off `[M]` 즉시 재투영 확장안은 Grok 1차 재검수에서 stale `loop_running` 영구 defer와 TOCTOU로
> `FAIL`을 받았다. stale snapshot 판정을 제거하고 cross-process writer lock 안에서 현재 heartbeat를 확인하게
> 수정한 뒤 재검수는 `PASS`, CRITICAL/HIGH 0건이었다. [재검수 증거](../evidence/2026-07-30-stock-desk-current/grok-local-reprojection-review.md)
>
> **대표님 제품 우선순위 결정(2026-07-30):** 상주 자동매매 봇은 의도적으로 중지한다. 당장 완성할 1차
> 목적은 `스캔 후보 생성 + 종목분석 + 매매 시나리오 생성 + 워치리스트 등록·제거`이며, 포지션 분석과
> 브리핑은 이 정본을 활용하는 다음 Workstation 확장이다. 자동매매는 해당 데이터 계약과 운영 품질이
> 검증된 뒤 별도 승인으로 연결하는 후속 consumer다. 이 결정은 기존 `PHASES.md`의 Shadow-first 순서와
> 다르므로 실제 기능 착수 전에 `PHASES.md`와 `flow_V2/PLAN.md`를 이 순서로 재기준선화한다.
>
> **구현 전환 승인(2026-07-30):** 대표님이 이 계획을 기준으로 실제 구현을 시작하고, 구현 중 발견되는
> 문제를 근본 수정하며 완성할 것을 승인했다. 현재 허용 범위는 Research 데이터·Desk 코드와 해당 문서·
> 테스트다. 대표님 별도 승인 없는 env·launchd·runner 재기동·kill 해제·실주문·commit/push는 계속 금지한다.

**목표:** STOCKBOT V3를 전체 화면 개인 **Research & Decision Workstation**으로 발전시킨다. 대표님이
필요할 때 스캔을 실행하거나 예약 결과를 열고, 종목을 발굴·검색해 회사·재무·차트를 분석하고, 매칭된
복수 시나리오와 포지션 관리 판단, 시장·워치리스트 브리핑을 확인하게 한다. Shadow 자동매매는 이 산출물을
검증한 뒤 선택적으로 연결하는 후속 consumer다. 실제 주문은 계속 승인된 브로커 경로나 대표님의 토스
앱에서만 이뤄지며 UI가 별도의 주문 경로를 소유해서는 안 된다.

**아키텍처:** 가격봉·재무·공시·뉴스·수급을 생산자 계층에서 정규화한 불변 `InstrumentEvidence`와 그
revision을 정본으로 둔다. 봇 판단과 Desk 분석은 이 동일 evidence identity를 각각 타입화된 자동매매
feature와 사람용 `InstrumentWorkspace`로 투영한다. **봇이 UI snapshot을 읽거나 UI가 같은 지표를 다시
계산하는 구조가 아니다.** 상태 변경은 기존 러너가 소비하는 타입화된 요청·결과 명령을 통해서만 이뤄진다.
종목분석은 터미널·Discord·향후 웹 화면이 공유하는 하나의 애플리케이션 유스케이스로 만든다. 워치리스트와
자동매매 후보 지정은 큐레이션·시나리오 경계까지만 도달하며, 모든 진입은 계속
`Observe -> Scenario -> RiskGate -> Execution -> Manage -> Learn`을 통과한다. 토스 동기화는 자격증명을
가진 별도 조회 프로세스가 영속 snapshot만 내보내고 Desk와 자동매매는 그 자격증명이나 API client를
import하지 않는다. LLM은 출처가 명시된 사실을 설명할 뿐 신호·주문 권한을 갖지 않는다.

상주 runner는 제품 전제가 아니다. 스캔·브리핑 producer는 one-shot 또는 제한된 예약 작업으로 실행하고
종료하며, Desk는 로컬 영속 산출물을 읽는다. 선택 종목의 무거운 재무·공시·차트 보강은 요청형 캐시로
분리해 전체 universe에 반복 호출하지 않는다. 실시간 polling은 Shadow 자동실행을 명시적으로 켠 경우에만
별도 프로세스가 소유한다.

**기술 구성:** Python 3.11, 현행 curses + Rich, 터미널 캔들 렌더러(Plotext 도입 여부는 작업 3 spike로
결정), 기존 웹 `lightweight-charts`, 확장된 `surface_snapshot`, 후보·시나리오·런타임 저장소, pytest, ruff.

---

## 1. 제품 완료 기준

다음 운영 흐름 전체는 **최종 제품 완료 기준**이다. 현재 KR Phase 1 안전·관측 슬라이스의 완료와
LAB·AI·미장까지 포함한 최종 제품 완료를 같은 판정으로 묶지 않는다.

```text
증권 데스크 실행
  -> 마지막 스캔·데이터 정체성과 신뢰 상태 확인
  -> 필요하면 one-shot 스캔 실행 또는 예약 스캔 결과 선택
  -> 국장 또는 미장 브리핑 확인
  -> 후보 탐색 또는 원하는 종목 검색
  -> 회사·재무·차트·분석 근거와 데이터 신선도 확인
  -> 매칭된 복수 시나리오와 미매칭·탈락 사유 확인
  -> 영속 명령과 처리 결과를 통해 워치리스트 등록·제거
  -> 보유·가상 포지션과 원 시나리오 기준 관리 판단 확인
  -> 선택적으로 토스 수동매매 포지션 동기화·분석·관리 제안 확인
  -> LAB에서 동일 전략·관리 계약 Replay
  -> 필요할 때만 이미 검증된 사실의 LLM 요약 요청
  -> 별도 승인 시에만 Scenario -> RiskGate -> Shadow 자동실행 연결
```

반드시 지켜야 할 불변식:

- Desk는 브로커·주문 제출·리스크 변경·포지션 변경 모듈을 직접 import하지 않는다.
- `surface.desk`는 `trade.execute`, `trade.risk`, runner, scan orchestration을 import하지 않으며
  `tests/unit/test_process_boundary.py`의 기계적 경계 가드가 이 불변식을 고정한다.
- UI 선택은 매수가 아니다. 큐레이션 요청 또는 평가 요청만 생성한다.
- `STALE`, `BROKEN`, `OFFLINE`, `UNSUPPORTED` 상태를 서로 구분해 표시한다.
- 국장과 미장은 공통 애플리케이션 계약을 사용하고 시장별 데이터 어댑터만 분리한다.
- 표시되는 순위·점수·손익·상태·설명에는 데이터 출처와 기준 시점 정체성이 있어야 한다.
- 같은 종목·시점에 대해 Desk와 봇은 동일 `evidence_set_id`, `bar_set_id`, `fundamentals_revision`을
  참조한다. 서로 다른 원천을 사용했으면 같은 분석인 것처럼 합치지 않고 차이를 표시한다.
- 워치리스트 제거는 활성 시나리오 취소가 아니며, 토스 포지션은 자동매매 소유 포지션으로 승격되지 않는다.
- 단위 테스트만 통과했다고 운영 배선 완료로 판정하지 않는다. 실제 프로세스 채택과 다음 사이클 증거까지
  확인해야 한다.

### 1.1 목표 인도 순서와 기존 Phase 재기준선 게이트

아래 표는 2026-07-30 대표님 결정에 따른 **목표 순서**다. 현재 권위 문서에는 아직 Shadow-first가 남아
있으므로 코드 착수 전에 `PHASES.md`와 `flow_V2/PLAN.md`를 갱신해 두 권위가 서로 다르지 않게 한다.

| 구분 | 범위 | 착수 조건 |
|---|---|---|
| **P0 데이터 기반** | 기존 diff 검증, one-shot 스캔, Scan/Candidate Evidence, 후보 전수 conversion receipt | `PHASES.md`·`flow_V2/PLAN.md` 우선순위 재기준선 완료 |
| **P1 Research Desk** | KR 종목분석·차트, 복수 시나리오 생성·탈락 사유, 워치리스트 등록·제거, read-only Desk | P0 identity와 오프라인 끝→끝 fixture 통과 |
| **P2 Workstation 확장** | KR 브리핑, 포지션 분석, 시나리오 타임라인, LAB 기반 스캔·전략 측정 | P1 운영 채택과 데이터 품질 게이트 통과 |
| **P3-A 별도 트랙** | 미장 어댑터와 미장 Desk | `us_flow/plan.md`에서 별도 승인; KR 인수의 크리티컬 패스가 아님 |
| **P3-B 별도 트랙** | 토스 수동포지션 조회 동기화와 관리 제안 | 토스 Open API 사용 승인·자격증명 격리 설계·보안 게이트 승인 뒤 착수 |
| **P4 자동매매 후속** | 승인된 시나리오를 읽는 선택형 Shadow consumer, RiskGate·감독·제어면 | P1·P2 산출물 안정화 뒤 대표님 별도 승인 |

영구 제외: Desk의 직접 PID kill, 토스 주문·조건주문·주문취소, 토스 앱/웹 세션·쿠키 scraping 또는
브라우저 자동매매, kill 해제, 리스크 파라미터 변경, LLM 출력을 신호나 주문 입력으로 사용하는 기능.
화면에 버튼을 숨기는 수준이 아니라 import·HTTP method/path·자격증명·capability 경계로 차단한다.

### 1.2 스캔 중심 실행 전략

이 프로젝트의 현재 제품 코어는 **스캔에서 사람의 분석·선별까지 이어지는 Research 폐회로**다. 자동매매
보완을 병행하지 않고, 생산자에서 화면과 워치리스트까지 한 종류의 증거가 관통하는 다음 수직 슬라이스를
먼저 닫는다. 자동매매는 이 표의 선행 산출물을 다시 계산하지 않고 읽는 후속 consumer로만 둔다.

| 순서 | 수직 슬라이스 | 코어 산출물 | Desk 산출물 | 완료 게이트 |
|---:|---|---|---|---|
| 0 | 실행 기준선 재확정 | 코드·설정, 최신 scan slot과 원장 상태, 의도된 `AUTOMATION OFF` | preflight에 실제 상태 표시 | 현재 diff 검증, 마지막 산출물과 자동실행 상태를 구분 |
| 1 | 스캔 Evidence | `ScanRunEvidence`, `CandidateEvidence`, 원천 revision·결측·reject 사유 | 스캔 run·후보·근거 상세 읽기 | 같은 run을 재현하는 fixture와 producer/consumer identity 일치 |
| 2 | 종목분석 | 동일 Evidence의 기업·재무·공시·가격봉·수급 projection | 기업분석·차트 | UI 계산 0, 후보/검색 종목이 같은 분석 계약 사용 |
| 3 | 후보→시나리오 | candidate identity를 보존한 `ScenarioMatchSet`, conversion/skip receipt | 지원·탈락 시나리오와 근거 읽기 | 매 후보×지원 playbook이 supported/rejected 중 정확히 하나로 귀결 |
| 4 | 사람 큐레이션 | watchlist typed request/receipt와 독립 membership | 등록·제거·메모·분류 | 자동매매 effect 0, 재시작 멱등, 분석·시나리오 링크 보존 |
| 5 | Research Desk 폐회로 | 위 네 산출물의 동일 evidence identity projection | 후보→분석→시나리오→워치리스트 왕복 | `AUTOMATION OFF` fixture에서 끝→끝 사용 가능 |
| 6 | Workstation 확장 | briefing·position review·replay 측정 evidence | 브리핑·포지션·LAB | P1 데이터 계약을 재계산하거나 복제하지 않음 |
| 7 | 자동매매 consumer | 승인된 scenario revision과 기존 RiskGate·effect | AUTO·POSITIONS 관제 | 대표님 별도 승인 전 착수 금지, 새 데이터 계산 경로 금지 |

#### 슬라이스 0 — 현재 기준선 게이트

2026-07-30 읽기 전용 점검에서는 runner 프로세스가 관측되지 않았고, `surface_snapshot.json`과
`scenario_queue.json`은 약 17.9시간 전 산출물, 후보 95건·활성 시나리오 26건이었으며
`runtime_manifest.json`은 없었다. 대표님 확인 결과 runner 중지는 장세·성과·CPU 부하를 고려한
**의도된 운영 상태**다. 따라서 `BOT STOPPED`를 장애로 판정하지 않고 `AUTOMATION OFF`와 마지막 스캔
시각을 별도 축으로 표시한다.

- 현재 변경분 전체와 테스트를 먼저 검증하고 어떤 코드가 미채택 상태인지 분리한다.
- 상주 runner 재기동은 Workstation 인수 조건이 아니다. 필요한 검증은 주문 능력이 없는 one-shot scan과
  오프라인 fixture로 먼저 닫는다.
- 자동실행 재개를 별도 승인받은 뒤에만 새 boot identity, 다음 scan slot, candidate 파일, scenario intake,
  queue, surface snapshot이 같은 실행 계보인지 확인한다.
- 오래된 파일은 마지막 스캔 기록으로 읽을 수 있지만 “현재 시장”이나 “현재 봇이 보고 있다”로 표현하지 않는다.

#### 슬라이스 1 — 스캔 정본

- `trade/observe/orchestration/scan_orchestrator.py`가 만든 각 run에 불변 `scan_run_id`, profile, PIT cutoff,
  universe/filter/scout/candidate 수, provider별 source/as-of/health/coverage, latency, reject counts를 남긴다.
- `candidate_writer.py`의 각 후보는 `candidate_evidence_id`, scan run, 원천 rank, feature revision,
  fundamentals/disclosure/bar revision과 결측 목록을 보존한다.
- 점수·임계값을 먼저 조정하지 않는다. 후보가 왜 들어오고 빠졌는지, 비싼 enrichment가 어느 범위에만
  적용됐는지부터 측정한다.
- Desk는 후보 파일을 그대로 읽어 스캔별 결과와 evidence를 표시하며 새로운 점수나 등급을 계산하지 않는다.

#### 슬라이스 2 — 종목분석 정본

- 후보 여부와 무관하게 지원 종목은 하나의 `AnalyzeSymbol` 계약으로 분석한다. 단, 원천 capability가
  없으면 값을 추정하거나 다른 종목·기간으로 대체하지 않고 `UNSUPPORTED` 또는 `STALE`로 남긴다.
- 기업 정체성·사업·재무제표·공시·가격봉·수급은 각각 source/as-of/revision/health를 가지며, 섹션 하나의
  실패가 다른 섹션의 마지막 정상값을 빈 값으로 덮지 않는다.
- 후보 화면에서 연 분석과 종목 검색으로 연 분석은 같은 `evidence_set_id`와 PIT cutoff를 사용한다.
- 차트·비율·증감률은 생산자 계층에서 계산된 타입화된 값만 읽고 Desk가 자체 fetch·재계산하지 않는다.

#### 슬라이스 3 — 후보와 시나리오의 전수 대응

- 현행 `scenarios_from_candidates()`와 `ScenarioQueueStore`의 실동작을 기준으로 변환 경로를 정규화하되,
  자동매매 queue를 시나리오 생성의 정본으로 만들지는 않는다.
- 각 후보×지원 playbook은 `SUPPORTED(scenario_id)` 또는 `REJECTED(reason/evidence)` receipt 하나를 가져야
  하며, 단순 집계가 아니라 후보·전략 단위로 역추적 가능해야 한다.
- 시나리오에는 원본 `candidate_evidence_id`, analysis/evidence identity, playbook/strategy mapping,
  entry/stop/target source, confirmation, invalidation, expiry와 data-quality coverage를 남긴다.
- 스캔 후보 외 종목은 대표님의 명시적 `EVALUATE_SCENARIOS` 요청이 있을 때 같은 matcher로 평가할 수 있다.
  이 요청은 워치리스트 등록이나 자동매매 ARM이 아니며, 필수 구조가 없으면 시나리오를 합성하지 않고
  `REJECTED` 근거를 반환한다.
- 구조 좌표와 전략 판정은 Desk에 복제하지 않는다. RiskGate·주문·포지션 진입 상태는 P4 자동매매
  consumer가 연결되기 전까지 시나리오 생성 완료 게이트에 포함하지 않는다.

#### 슬라이스 4~5 — 워치리스트로 닫는 Research 폐회로

- 워치리스트 등록·제거·메모·분류는 자동매매 후보 지정과 다른 typed request/receipt를 사용한다.
- 워치리스트 항목은 등록 당시 `candidate_evidence_id`, `analysis_id`, 선택한 `scenario_id/revision`을 선택적으로
  참조하되, 이후 새 스캔에서 무엇이 변했는지 revision diff로 보여준다.
- 종목분석에서 등록하고 워치리스트에서 다시 분석·시나리오 화면을 열며, 분석 결과에 따라 제거할 수 있다.
- 이 전 과정은 `AUTOMATION OFF`에서도 네트워크 busy-loop나 주문 capability 없이 독립 동작해야 한다.

#### 슬라이스 6 이후 — 확장은 정본 재사용, 최적화는 측정 뒤

- 브리핑·포지션 분석·LAB은 P0~P1 산출물의 consumer로 추가하고 동일 지표를 별도 계산하지 않는다.
- 스캔 후보 수, 점수 가중치, 전략 매칭, 진입 임계 최적화는 funnel·거부·성과 계측으로
  replay/walk-forward를 수행한 뒤에만 한다. 화면상 결과가 마음에 들지 않는다는 이유로 임계값을 완화하거나
  후보를 늘리지 않는다.
- AUTO/POSITIONS 자동매매 관제와 runner 연결은 데이터 폐회로 인수 후 대표님의 별도 구현 승인이 있을 때만
  구체화한다. 현재 설계된 scenario state·충돌·leg 계약은 후속 consumer 제약으로 보존한다.

### 1.3 Workstation의 다섯 코어와 자원 예산

1. **Scanner:** 전체 universe에는 저비용 1차 필터를 적용하고, 통과 후보에만 분봉·호가·수급·재무 같은
   고비용 enrichment를 적용한다. 기존 `intraday_top_n` cap과 provider cache를 보존한다.
2. **Instrument Analysis:** 선택 종목은 후보 여부와 무관하게 기업·재무·공시·가격·수급을 깊게 조회하되
   cache TTL과 source health를 지키고 동일 요청을 반복 호출하지 않는다.
3. **Scenario Matcher:** 후보 하나에 하나의 답만 강요하지 않고 `ScenarioMatchSet`으로 지원되는 시나리오와
   탈락한 대안을 함께 반환한다. 향후 ARM된 각 지원 시나리오는 자기 identity로 RiskGate까지 평가하며,
   실제 동시 진입 가능 여부는 1.4절의 conflict policy가 결정한다.
4. **Position Review:** `position_id + originating_scenario_id + evidence_set_id`를 기준으로 보유·가상·토스
   수동 포지션을 분석한다. 최초 thesis가 없으면 현재 차트만 보고 stop·목표를 소급 생성하지 않는다.
5. **Briefing:** 시장 구조, 최신 scan 변화, 신규·이탈 후보, scenario 변화, watchlist와 position 위험을
   동일 snapshot 기준으로 요약한다. LLM 없이 결정론적 브리핑이 먼저 완성돼야 한다.

#### Research 정본과 사람·자동매매 투영 계약

자동매매 구현을 뒤로 미뤄도 Research 데이터를 사람 전용으로 설계하지 않는다. 정본과 소비 관계는 다음과
같으며 CLI 화면 문자열이나 LLM 요약은 어떤 단계에서도 정본이 아니다.

```text
Source revisions ──> InstrumentEvidence
                         |
                         +──> CandidateEvidence ──> ScenarioMatchSet
                         |                              |
                         |                              +──> ScenarioSummaryView (사람)
                         |                              +──> ApprovedScenarioManifest (향후 봇)
                         |
                         +──> CompanyAnalysis
                                +──> QuickAnalysisView (사람)
                                +──> FullAnalysisView  (사람)

WatchlistRecord ── references evidence/analysis/scenario IDs; copies no market calculations
```

- `QuickAnalysisView`와 `FullAnalysisView`는 같은 immutable `CompanyAnalysis` revision의 projection이다.
  요약 화면이 별도 API 호출·점수 계산·재무 계산을 하지 않는다.
- `ScenarioHypothesis`는 사람용 설명뿐 아니라 versioned strategy ID, 입력 evidence key, 타입화된
  confirmation predicate, entry/stop/target, invalidation, timeout, leg plan, freshness requirement를 갖는다.
- 향후 대표님이 자동매매 cohort를 승인하면 `ApprovedScenarioManifest`가 정확한 `scenario_id/revision`,
  `evidence_set_id`, strategy version과 유효기간을 pin한다. 봇은 이 manifest와 정본 evidence만 읽고
  `ScenarioSummaryView`, 터미널 텍스트나 UI snapshot을 파싱하지 않는다.
- 지금 단계의 계약 테스트는 Scenario 직렬화 round-trip, 필수 machine field 결측 거부, 동일 evidence
  identity parity까지 포함한다. 주문 제출·RiskGate 실행·ARM은 P4까지 구현하지 않는다.

자원 완료 기준:

- Desk idle 상태는 네트워크 호출 0, 지속 polling 0이며 파일 변경 감지 또는 수동 새로고침만 수행한다.
- one-shot scan은 종료 뒤 child process·thread를 남기지 않고 run별 wall time·provider call count·peak RSS를
  receipt에 남긴다.
- 전체 universe deep-analysis를 금지하고 비싼 provider는 top-N 또는 대표님이 연 상세 종목에만 호출한다.
- 동일 source key의 동시 요청은 single-flight로 합치며 rate limit·timeout 시 CPU busy-loop를 만들지 않는다.
- AUTO OFF에서도 scan·analysis·scenario·position review·briefing은 독립적으로 사용 가능해야 한다.

스캔 점수 표시 규칙:

- 후보 통과와 높은 `context_score`는 **현재 스캔 규칙 안에서 상대적으로 우선 검토할 가치가 있다**는 뜻이다.
  승률·상승확률·수익확률로 표시하지 않는다.
- 확률을 표시하려면 전략·시장국면·보유기간별 out-of-sample calibration 표본과 reliability curve가 있어야
  한다. 그 전에는 `selection_score`, percentile, coverage, 데이터 품질, forward 표본 수만 표시한다.
- 시나리오까지 붙었다는 것은 playbook·좌표·손익비·데이터 게이트를 추가 통과했다는 뜻이지 매수 확정이나
  고승률 보장이 아니다. RiskGate와 장중 confirmation은 별도다.

현재 배선 실사(2026-07-30):

- `scan_strategy -> SCAN_ENTRY_MATRIX -> entry_strategy`와 engine vote 기반 `allowed_playbooks`가 존재하고,
  `ScenarioRecord`는 `scan_strategy`, `entry_strategy`, primary `playbook`, 원본 `candidate_view`를 보존한다.
- Shadow/live는 `eligible_setup_playbooks()`로 primary 외 secondary setup도 전략별 watcher·stop source·
  context policy로 평가한다. 따라서 모든 종목을 완전히 같은 전략으로 취급하는 구조는 아니다.
- 그러나 `scenarios_from_candidates()`는 `select_primary_playbook()` 하나만 골라 후보당 영속
  `ScenarioRecord` 한 건을 만든다. secondary setup은 별도 scenario ID가 없고 일부 경로에서 후보 공통
  `scenario_entry`를 참조한다. **복수 setup 실행 표면과 영속 시나리오 정본이 비대칭**이므로 자동실행
  재개 전에 후보×playbook별 `ScenarioHypothesis`로 정규화한다.
- 마지막 보존 스캔(2026-07-29)은 후보 95건 중 playbook 보유 71건, 복수 playbook 16건이었다. intake는
  47건(49.47%)만 시나리오로 변환됐고 48건은 `no_primary_playbook=24`, `no_entry_or_stop_coords=19`,
  `rr_below_floor=5`로 탈락했다. 따라서 “스캔 통과=시나리오 존재=고확률”로 합쳐 표시하면 거짓이다.

### 1.4 종목당 복수 시나리오 계약

**확정:** 한 종목은 같은 스캔에서 여러 playbook과 시나리오에 동시에 해당할 수 있다. Workstation과
자동실행은 primary 하나만 남겨 나머지를 버리는 대신 `ScenarioMatchSet` 전체를 장중에 운반한다.

```text
CandidateEvidence 005930 / scan-run-391
  |
  +-- ScenarioHypothesis sc-breakout-1  SWING_BREAKOUT
  |     MATCHED -> WAIT_BREAKOUT_CONFIRM -> READY_LEG1 -> ENTERED_LEG1
  |                                          |
  |                                          +-> WAIT_RETEST -> READY_LEG2
  |                                                -> ENTERED_FULL -> MANAGING
  |     any pre-entry phase -> INVALIDATED | EXPIRED | SUPPRESSED_BY_WINNER
  |
  +-- ScenarioHypothesis sc-pullback-1  SWING_PULLBACK_BUY
  |     MATCHED -> WATCHING -> READY_LEG1 -> ENTERED_LEG1 | INVALIDATED | EXPIRED
  |
  +-- ScenarioHypothesis sc-orb-1       INTRADAY_ORB
        REJECTED(no_intraday_structure)
```

여기서 `SWING_BREAKOUT`과 `SWING_PULLBACK_BUY`는 스캔 시점에 함께 보존할 수 있는 **대안 가설**이다.
반면 돌파가 확인된 뒤 retest band로 눌릴 때 추가 진입하는 것은 새 `SWING_PULLBACK_BUY` 시나리오로
갈아타는 것이 아니라, 사전에 정의된 `SWING_BREAKOUT` 시나리오의 `LEG2`다. 시나리오와 진입 차수(leg)를
분리하지 않으면 진입 후 전략 귀속·stop·최초 1R이 바뀌는 오류가 생긴다.

각 `ScenarioHypothesis`의 필수 필드:

| 영역 | 필드 |
|---|---|
| 정체성 | `scenario_id`, `scenario_revision`, `match_set_id`, `scan_run_id`, `candidate_evidence_id` |
| 전략 계보 | `scan_strategy`, `playbook`, `strategy_id`, `style`, `archetype` |
| 매칭 근거 | `matched_evidence`, `missing_evidence`, `rejected_reason`, `coverage` |
| 진입 계약 | `entry_strategy`, `phase_graph`, `transition_predicates`, `trigger_chain`, `entry_band`, `required_confirmations` |
| 차수 계획 | `legs`, 차수별 `size_fraction`, `entry_rule`, `cancel_rule`, `max_total_risk` |
| 위험 계약 | `stop`, `stop_source`, `target_policy`, `invalidation_rules`, `timeouts`, `expiry`, `planned_1r`, `reentry_policy` |
| 장중 상태 | `state`, `last_transition_at`, `current_distance`, `unmet_confirmations`, `risk_gate_result` |
| 충돌 계약 | `execution_group_id`, `conflict_policy`, `ready_at`, `scenario_priority`, `suppressed_by_scenario_id` |

장중 운반 규칙:

- 스캔이 `MATCHED`와 `REJECTED` 시나리오를 모두 영속한다. 탈락 대안도 이유와 evidence를 남긴다.
- 자동실행을 ARM하면 그 시점의 명시적 `scenario_id + revision` 집합만 장중 watcher가 읽는다.
- 장중 가격·거래량·수급은 confirmation과 거리·RiskGate를 갱신하지만 스캔 당시 entry/stop/target을
  조용히 덮어쓰지 않는다. 구조가 달라져 새 좌표가 필요하면 새 `scenario_revision`을 만들고 재승인한다.
- 한 시나리오가 무효화돼도 다른 시나리오는 자기 조건이 유효하면 계속 감시한다.
- 포지션이 열리면 `position_id`에 정확한 `scenario_id`, `strategy_id`, entry evidence와 최초 1R을 고정한다.
  이후 같은 종목이라는 이유로 다른 시나리오의 stop·목표·관리정책으로 바꾸지 않는다.

#### 시나리오 템플릿과 진입 차수 계약

각 playbook 템플릿은 모호한 문장 대신 다음을 기계적으로 판정 가능하게 정의한다.

- `phase_graph`: 허용된 단계와 단계 간 전이. 현재 단계에서 허용되지 않은 전이는 거부한다.
- `required_confirmations`: 가격·거래량·수급·시장/섹터·유동성·손익비 중 해당 전략에 필요한 확인 근거.
- `invalidation_rules`: 논지의 구조를 깨는 가격·시간·공시·시장 조건과 적용 단계.
- `timeouts`: 확인 신호가 정해진 bar/시간 안에 오지 않을 때 `EXPIRED_NO_FOLLOW_THROUGH`로 끝낼 조건.
- `legs`: 첫 진입과 추가 진입의 좌표·비중·선행 단계·취소 조건. 장중에 즉석으로 새 차수를 만들지 않는다.
- `reentry_policy`: 무효화·청산 뒤 같은 revision으로 재진입할 수 있는지 여부. v1 기본값은 금지다.

돌파 템플릿의 구체 예시는 다음과 같다. 이는 모든 전략에 같은 임계값을 강제한다는 뜻이 아니며, 실제
가격·거래량 임계값과 시간창은 전략별 검증 결과로 채운다.

| 단계 | 진입하지 않고 확인할 것 | 다음 단계 | 실패 처리 |
|---|---|---|---|
| `WAIT_BREAKOUT_CONFIRM` | trigger 돌파·유지, 요구 거래대금/상대거래량, 시장·섹터 충돌 없음, spread·추격가격·R:R 허용 | `READY_LEG1` | 확인 전에는 매수하지 않는다. 구조 파괴면 `INVALIDATED`, 시간창 종료면 `EXPIRED_NO_FOLLOW_THROUGH` |
| `ENTERED_LEG1` | 주문·체결과 포지션 귀속 확인 | `WAIT_RETEST` 또는 `MANAGING` | 미체결 종료면 실행권 해제, 일부/전부 체결이면 해당 시나리오에 귀속 |
| `WAIT_RETEST` | 사전 retest band 진입, 돌파 기준/무효화선 유지, 매도 압력 조건과 재가속 확인 | `READY_LEG2` | 지지 구조 파괴면 2차 진입 취소 후 사전 관리/청산 규칙 적용 |
| `READY_LEG2` | 총위험·포트폴리오 RiskGate 재검증 | `ENTERED_FULL` | 좌표 변경이 필요하면 즉석 보정하지 않고 새 revision·재승인 |

`LEG1`과 `LEG2`는 같은 `scenario_id`, `strategy_id`, `position_id`에 귀속한다. 각 차수에 1R을 따로 주는
것이 아니라 **모든 계획 차수의 최악 손실 합계가 시나리오의 최초 `planned_1r` 이내**여야 한다. LEG2 전에
무효화되면 예약된 LEG2는 취소하고, 이미 보유한 LEG1은 시나리오에 미리 정의된 관리·청산 규칙만 따른다.

#### 확인 부족·차단·무효화·만료의 구분

“생각보다 안 따라온다”를 하나의 불명확한 신호로 두지 않는다. 같은 무매수 결과라도 원인과 후속 행동을
분리한다.

| 판정 | 의미 | 주문 행동 | 시나리오 후속 |
|---|---|---|---|
| `UNMET_CONFIRMATION` | 돌파 가격은 닿았지만 요구 거래량·유지시간·수급 등 일부 확인이 아직 없음 | 진입 금지 | 시간창 안에서 계속 감시 |
| `BLOCKED` | 데이터 stale/missing, VI, spread, 포트폴리오 heat 등 현재 실행이 안전하지 않음 | fail-closed | block이 풀리면 같은 좌표와 유효기간을 다시 평가 |
| `INVALIDATED` | 실패선 이탈, 지지/저항 구조 파괴, 허용 R:R 소실, 전략 논지와 충돌하는 확정 근거 | 주문 취소·신규진입 금지 | 해당 revision은 terminal |
| `EXPIRED_NO_FOLLOW_THROUGH` | 구조는 깨지지 않았지만 정해진 bar/시간 안에 확인 신호가 오지 않음 | 진입 금지 | 해당 revision은 terminal |
| `REJECTED` | 스캔/생성 단계의 필수 조건을 처음부터 충족하지 못함 | ARM 대상에서 제외 | 탈락 evidence 보존 |

데이터 장애나 포트폴리오 RiskGate 거부는 시장 가설이 틀렸다는 뜻이 아니므로 `INVALIDATED`로 기록하지
않는다. 반대로 단순히 가격이 trigger에 닿았다는 이유로 거래량·유지·유동성 확인을 생략하지 않는다.
`required_confirmations`, `invalidation_rules`, `timeouts`는 모두 evidence key, 비교 연산자, 임계값,
관찰 시간창과 데이터 freshness를 가져야 하며 “강해 보임”, “수급이 별로임” 같은 비정형 판정은 실행
조건으로 사용할 수 없다.

#### 동일 종목 실행권 — `FIRST_VALID_WINS`

**확정:** 복수 가설은 함께 감시하되 먼저 유효하게 발화한 시나리오 하나만 진입한다. 여기서 “발화”는
trigger 하나가 참인 상태가 아니라 모든 `required_confirmations`와 RiskGate를 통과해 `READY`가 되고,
동일 `execution_group_id`의 원자적 실행권을 획득한 상태다.

1. 실행권이 비어 있을 때만 `READY` 시나리오가 compare-and-set으로 claim한다.
2. 먼저 관측된 `ready_at`이 우선한다. 같은 봉·tick에서 동시에 `READY`가 되면 사전 고정된
   `scenario_priority`, 그마저 같으면 `scenario_id` 순으로 결정한다. watcher 순회 순서에는 의존하지 않는다.
3. 주문 제출 실패 또는 노출 없이 주문이 최종 거절·취소되면 claim을 해제하고, 유효기간 안에 남은
   시나리오를 다시 평가한다.
4. 일부라도 체결되면 position이 flat이 될 때까지 claim을 고정하고 형제 시나리오는
   `SUPPRESSED_BY_WINNER`로 만든다. 열린 포지션을 다른 시나리오로 자동 전환하지 않는다.
5. 포지션이 flat이 된 뒤에도 기존 형제 revision을 자동 부활시키지 않는다. 새 scan/revision과 명시적
   재승인을 거쳐야 하며, 이는 연속 손실 뒤 자동 보복진입을 막는다.

경제적으로 돌파와 눌림이 같은 순간 완성되는 경우는 드물지만, 완성 봉·지연 데이터·겹치는 predicate를
읽는 프로그램에서는 둘이 같은 평가 주기에 `READY`가 될 수 있다. 따라서 이 원자적 실행권과 결정적
tie-break는 실제 매매 아이디어와 별개인 필수 동시성 안전장치다.

### 1.5 설계 결정 기록

| ID | 상태 | 결정 |
|---|---|---|
| D-001 | 확정 | 2026-07-30 구현 전환이 승인됐다. Research 데이터·Desk를 순차 구현하되 env·런타임·실주문·배포는 별도 승인 대상으로 유지한다. |
| D-002 | 확정 | 1차 인도 범위는 스캔 후보 생성·종목분석·복수 시나리오 생성·워치리스트 등록·제거다. |
| D-003 | 확정 | 한 종목의 복수 시나리오를 각각 독립 identity와 전략 계보로 장중 운반한다. |
| D-004 | 확정 | 자동실행은 후보 전체가 아니라 승인된 scenario ID/revision cohort만 소비한다. |
| D-005 | 확정 | 봇 OFF는 신규진입 DISARM과 포지션 MANAGE_ONLY를 먼저 적용한다. |
| D-006 | 확정 | 동일 종목은 `FIRST_VALID_WINS`를 적용해 모든 확인·RiskGate를 먼저 통과하고 원자적 claim을 얻은 시나리오 하나만 진입한다. |
| D-007 | 확정 | 돌파 뒤 눌림 2차 진입은 별도 눌림 시나리오가 아니라 사전 정의된 돌파 시나리오의 다음 leg다. |
| D-008 | 확정 | 확인 부족은 대기·무매수, 실행환경 문제는 차단, 구조 파괴는 무효화, 제한시간 초과는 만료로 분리한다. |
| D-009 | 확정 | 여러 진입 차수는 하나의 scenario/position과 최초 1R을 공유하며 장중 즉석 추가를 금지한다. |
| D-010 | 확정 | 자동매매 상세 구현은 Research 데이터 폐회로 인수 뒤 별도 승인으로 착수한다. 기존 자동매매 계약은 후속 consumer 제약으로만 보존한다. |
| D-011 | 확정 | 워치리스트 membership·시나리오 평가·자동매매 ARM은 서로 다른 명령이며 어떤 상태도 다른 상태를 묵시적으로 발생시키지 않는다. |
| D-012 | 확정 | 종목분석은 같은 `CompanyAnalysis`에서 파생되는 빠른 요약과 전체 워크스페이스의 2단계 UI로 제공한다. |
| D-013 | 확정 | 브리핑은 `PREMARKET`, `INTRADAY`, `POSTMARKET` 별도 immutable 문서로 저장하고 한 화면의 local tab에서 조회한다. |
| D-014 | 확정 | Research 시나리오는 향후 봇이 UI 파싱 없이 소비할 machine predicate와 identity를 지금부터 갖추되 ARM·RiskGate·주문 구현은 P4로 둔다. |
| D-015 | 확정 | `Enter`는 현재 페이지의 컨텍스트 상세, `D`는 전체 종목분석, `S`는 시나리오 상세, `P`는 포지션 상세, `C`는 차트로 의미를 분리한다. |
| D-016 | 확정 | 포지션은 하나의 originating scenario에만 귀속한다. AUTO 상세는 형제 시나리오 cohort도 보여주되 관리 권한이 있는 원 시나리오와 구분한다. |
| D-017 | 확정 | 모호한 예상 진입가 대신 시나리오의 `entry_band`와 체결 뒤 `actual_avg_entry`를 별도 표시하고 현재가·거리·기준시각을 함께 보여준다. |
| D-018 | 확정 | ChartSeries는 content-addressed `bar_set_id` revision을 불변 보존하고 종목별 latest 포인터와 분리한다. 2026-07-30 환경에는 Plotext가 설치돼 있지 않았고 순수 Unicode 렌더러의 200봉 1,000회 평균은 44/80/120칸에서 각각 0.045/0.081/0.131ms였다. 색상 비의존, 한글 폭·resize 회귀가 통과했으므로 새 의존성 없이 Unicode fallback을 채택한다. 포지션 차트는 `originating_scenario_id/revision/bar_revision`이 포지션 원장에 pin되기 전까지 같은 심볼의 후보·분석 차트를 빌려 표시하지 않는다. |
| D-019 | 확정 | Desk 워치리스트 명령은 `PENDING receipt -> disposable marker -> membership effect -> terminal receipt -> marker delete` 순서를 지킨다. 효과 저장 뒤 terminal receipt 저장이 실패하면 marker를 유지하고, 다음 tick은 현재 membership/note/classification이 요청 결과와 같은지 대조해 효과를 반복하지 않고 receipt만 닫는다. UI는 terminal receipt가 아니라 새 surface revision을 읽기 전 membership을 낙관적으로 바꾸지 않는다. |
| D-020 | 확정 | KR `MarketBrief`는 선택적 LLM 해석과 분리해 surface snapshot 저장 직후 생성한다. 장전·장중·장마감은 서로 다른 section vocabulary를 갖고, 장중 복수본은 sequence로 불변 보존한다. 평가 요청의 durable scenario transition/result는 장중 변화·장마감 결과에 연결한다. 아직 생산되지 않는 일반 candidate delta는 로그나 현재 상태로 역추정하지 않고 `UNSUPPORTED`로 둔다. |
| D-021 | 확정 | `[A]`는 주문이 아니라 지원 시나리오별 영속 `ScenarioEvaluationRequest`만 만든다. 동일 candidate/match set에서 가장 먼저 `READY` 또는 `ENTERED`에 도달한 시나리오가 winner이며 그 뒤 형제만 억제한다. |
| D-022 | 확정 | 상세 화면 명칭과 입력을 분리한다. AUTO `Enter`는 자동매매 상세, POSITIONS `Enter`는 포지션 상세, `D`는 전체 종목분석, `S`는 선택/원 시나리오, `T`는 거래 영화, `C`는 정확한 bar revision 차트다. |
| D-023 | 확정 | AUTO·POSITIONS 목록은 현재가와 계획/실제 진입값을 즉시 비교하게 하고, 각 `Enter` 상세도 현재가·as-of·health와 원 시나리오 identity를 반복 표시한다. 포지션 상세의 원 시나리오는 관리 권위 1건이며 형제 scenario cohort는 AUTO 상세에서만 비교용으로 표시한다. |
| D-024 | 확정 | Desk `/` 종목검색은 DART/KIS를 직접 호출하지 않고 영속 `ANALYZE_SYMBOL` job만 만든다. 별도 worker가 계정 없는 `KIS_QUOTE_*`와 DART로 같은 `CompanyAnalysis` producer를 실행하고 terminal receipt와 surface revision을 남긴다. |
| D-025 | 확정 | DISCOVER 후보의 `[I] 분석요청`은 후보의 `candidate_id/scan_run_id/bar_revision/current_price/as-of`를 job에 고정하고 저장된 정확한 ChartSeries를 재사용한다. 이 경로는 KIS 설정 조회·인증·시세 재조회를 하지 않는다. DART 재무·공시는 worker 실행시각 PIT로 수집하되 후보 시장근거의 원래 as-of를 보존한다. surface와 worker는 공용 mark freshness(현재 300초)를 사용하며, 분석 `price_bars`가 `LIVE`가 아니면 AUTO 평가후보 등록을 거부한다. |
| D-026 | 확정 | `InstrumentWorkspace`는 `CompanyAnalysis`를 anchor로 삼는 identity-only projection이다. candidate는 exact `candidate_id/bar_revision`, 시나리오는 exact `analysis_id/revision/evidence_set_id/bar_revision`이 모두 일치할 때만, 봇 포지션은 exact originating scenario revision과 bar까지 일치할 때만 연결한다. 같은 symbol fallback은 workspace가 존재하는 surface에서 금지하고 불일치는 오류 코드로 노출한다. 수동 외부 포지션은 `EXTERNAL_UNLINKED` overlay로만 싣고 봇 lineage로 승격하지 않는다. |
| D-027 | 확정 | 신규 `ScenarioEvaluationRequest`는 matcher의 confirmation predicate와 계약 버전을 영속한다. `TradingScenarioView`는 Research health, 진입구간·stop·target·expiry, 전체/미충족 confirmation, invalidation과 evidence revisions만 투영한다. 별도 ARM 근거가 없으면 `NOT_ARMED`이며 RiskGate·주문 상태를 합성하지 않는다. 구 레코드에 confirmation 계약 버전이 없으면 빈 조건으로 해석하지 않고 `LEGACY_MISSING`으로 표시한다. |
| D-028 | 확정 | 모든 Desk 페이지의 고정 안전 배너는 `mode/kill/entry_paused/order capability/snapshot as-of`를 같은 projection으로 표시한다. 누락된 필드는 안전한 값으로 추정하지 않고 `UNKNOWN`으로 fail-closed 표시하며, 주문 capability에는 credential·account 원문을 노출하지 않는다. |
| D-029 | 확정 | 페이지별 섹션 health는 `LOADING/EMPTY/PARTIAL/STALE/BROKEN/OFFLINE/UNSUPPORTED/PERMISSION_DENIED`를 보존한다. 접근 거부·손상·미지원 상태를 빈 목록으로 축약하지 않고 source/as-of/reason을 별도 표시한다. |
| D-030 | 확정 | `상세`은 만능 화면명이 아니다. `Enter`는 현재 페이지 소유 객체의 운영 상세, `D`는 기업·재무·공시를 포함한 종목분석, `S`는 단일 시나리오 계약, `P`는 단일 포지션 관리 상세다. AUTO 운영 상세만 동일 execution group의 시나리오 cohort와 현재가·계획 진입구간·실제 평균진입가를 함께 보여주며, 포지션에 관리 권위를 갖는 것은 originating scenario 한 건뿐이다. |
| D-031 | 확정 | 워치리스트 최초 등록 근거는 `WatchlistRegistrationProvenance`로 candidate/scan/bar/feature, workspace/analysis/evidence, scenario 또는 position 소유 ID만 참조한다. 가격·점수·재무 계산값은 복제하지 않는다. receipt→intake→WatchlistRecord가 같은 참조를 운반하며 active touch는 최초 provenance를 덮지 않고, 구 레코드의 None만 exact 참조로 backfill한다. |
| D-032 | 확정 | `[C]`와 `[B]`는 symbol 조인을 금지한다. localhost chart API는 `workspace_id/bar_set_id`를 기본으로, 후보 차트는 `candidate_id/match_set_id`, 시나리오는 `scenario_id/revision`, 포지션은 `position_id + originating scenario id/revision`까지 검증한다. 브라우저는 API가 반환한 exact overlay만 그리고, 같은 종목·같은 bar의 형제 시나리오라도 포지션 원 시나리오와 다르면 거부한다. |
| D-033 | 확정 | `surface_snapshot.v1`은 additive metadata envelope로 `snapshot_id`, `producer_revision`, `source_as_of`, `section_health`를 갖는다. 각 주요 섹션은 원 payload를 유지하면서 `health/source/as_of/blank_reason/error_code`를 공통으로 갖고, `as_of`의 fallback은 upstream 갱신 시각을 날조하는 값이 아니라 exporter가 durable store를 읽은 snapshot cutoff다. envelope 없는 기존 v1은 한 전환 기간 legacy로 읽지만 일부 metadata만 있는 불완전 envelope와 health index 불일치는 `BROKEN`으로 거부한다. |
| D-034 | 확정 | Desk 탐색은 producer 순위·점수를 재계산하지 않는다. `F`는 현재 페이지의 투영 행에만 문자열 필터를 적용하고 `Shift-F`는 해제하며, `Ctrl-G`는 exact symbol이 현재 snapshot에 있을 때 그 symbol 필터로 이동한다. query·cursor는 페이지별로 기억하고 `?` 도움말에서 `Enter/D/S/P/C`의 서로 다른 의미를 고정한다. 필터 상태에서도 상세·차트·명령은 반드시 화면에 보이는 동일 exact row를 사용한다. |
| D-035 | 확정 | Desk의 섹션 상태와 명령 receipt는 공통 컴포넌트로만 렌더한다. 섹션은 `LOADING/EMPTY/PARTIAL/STALE/BROKEN/OFFLINE/UNSUPPORTED/PERMISSION_DENIED`, 명령은 `PENDING/APPLIED/REJECTED/DROPPED/UNKNOWN`을 fixture로 고정한다. `UNKNOWN`은 durable `PENDING`과 함께 표시하고, 지원하지 않는 명령 상태나 필수 identity 결측은 성공·빈 상태로 폴백하지 않고 `COMMAND=BROKEN`으로 노출한다. |
| D-036 | 확정 | `DeskState`는 raw snapshot을 직접 대체 정본으로 만들지 않고 `DeskProjectionBundle`을 병행 보유한다. 런타임·브리핑·워치리스트·AUTO 시나리오·포지션·실험·명령 receipt는 최소 운영 identity를 강타입으로 투영하며 후보·종목분석은 기존 typed projection을 사용한다. 결측·손상 행은 `(section, error)`로 격리하고 같은 섹션의 건강한 형제 행을 유지한다. Desk는 이 과정에서 가격·순위·재무·시나리오 좌표를 재계산하지 않는다. |
| D-037 | 확정 | KR 사업설명은 OpenDART 공시목록의 `A001` 최신 사업보고서 접수번호를 PIT 범위에서 찾고, 해당 `document.xml` ZIP의 명시적 `II. 사업의 내용` 안 `<P>` 문장만 최대 5개 저장한다. 각 문장은 `rcept_no/source_revision`을 갖고 Desk 사업 탭에 함께 표시한다. 문서 없음·사업 섹션 없음은 `UNSUPPORTED`, API·ZIP·인코딩 오류는 `BROKEN`이며 회사 상식·경쟁력·전망·매출구성을 합성하지 않는다. 캐시는 목록 질의 identity와 문서 receipt/parser revision/source SHA256를 검증하고 ZIP 경로·파일 수·비압축 크기를 제한한다. ([공시검색 개발가이드](https://opendart.fss.or.kr/guide/detail.do?apiGrpCd=DS001&apiId=2019001), [공시서류원본파일 개발가이드](https://opendart.fss.or.kr/guide/detail.do?apiGrpCd=DS001&apiId=2019003)) |
| D-038 | 확정 | `AnalyzeSymbol` read contract는 후보 파일을 입력으로 요구하지 않고 durable `CompanyAnalysis` 한 건에서 같은 revision의 quick/full projection을 반환한다. Discord `/brief`도 최신 후보 파일·rank·진입조건을 직접 읽는 구형 경로 대신 이 quick projection만 표시한다. 저장된 분석이 없으면 job 실행이나 값을 합성하지 않고 분석 없음으로 반환하며, 회사·재무와 매매 시나리오를 한 설명으로 섞지 않는다. |
| D-039 | 확정 | `CompanyAnalysis`는 STALE payload 자체는 운영자 확인을 위해 보존하지만 해당 section을 `missing_capabilities`에도 포함한다. `UNSUPPORTED/BROKEN/OFFLINE`과 마찬가지로 stale 원천에서 점수·가격·시나리오 좌표를 합성하지 않으며, 후속 자동평가는 기존 freshness gate에서 별도로 거부한다. |
| D-040 | 확정 | scenario matcher는 새 전략 계산기를 만들지 않고 기존 `level_map`, `strategy_spec`, `scenario_template`, `trade_plan`, `thesis_classifier`를 직접 소비한다. 후보 writer가 생성한 match set과 exact evidence identity를 surface/Desk/nomination이 읽으며, Desk와 Discord는 전략 조건·재무·후보 점수를 재계산하지 않는다. |
| D-041 | 확정 | KR 뉴스 분석은 스캐너가 쓰는 Naver News의 검증 파서를 재사용하되, 스캐너용 fail-soft provider가 오류와 0건을 모두 `[]`로 합치는 계약은 재사용하지 않는다. 분석 producer는 예외가 보존되는 fetch seam으로 `UNSUPPORTED`(자격증명 없음), `LIVE` empty(검증된 0건), `BROKEN`(호출·파서 실패)을 구분한다. 종목명은 같은 DART profile에서 가져오고 PIT 이후 기사·빈 제목·비HTTP URL을 제외하며 최대 20건의 title/url/published_at/source revision만 저장한다. |
| D-042 | 확정 | 업종명은 스캐너의 KIS master/sector-name last-good 캐시를 worker가 read-only로 재사용한다. 분석 PIT 이후 taxonomy는 거부하고 이전 날짜 taxonomy는 sector 값을 보존하되 identity를 `STALE`로 표시한다. 비후보 시총은 같은 KIS 일봉 응답의 실측 `output1.hts_avls`를 억원→KRW로 변환해 추가 호출 없이 사용하고, 후보 시총은 `CandidateAnalysisPin`이 candidate ID/bar revision과 함께 exact KRW 값을 운반한다. 미확인 업종코드 이름·결측 시총은 만들지 않는다. |
| D-043 | 확정 | 종목 수급은 `KIS inquire-investor`의 최신 PIT 이내 행을 별도 `SupplySnapshot`으로 저장한다. 공식 절대단위가 확인되지 않은 `_tr_pbmn` 값을 `foreign_net_buy_krw`로 환산하지 않고 `source_unit=KIS_TR_PBMN` 원문 단위로 보존한다. `data_date/observed_at/source_revision`을 필수화하고 수급 파서 오류는 가격·봉 section과 분리해 `ownership=BROKEN`으로 격리한다. 후보 pin 분석도 별도 KIS 호출 없이 D-045의 scan-pinned raw snapshot만 사용하며 pin이 없으면 `ownership=UNSUPPORTED`다. |
| D-044 | 확정 | 스캐너 Piotroski는 OpenDART 연간보고서 한 접수본의 당기·전기 값으로 만든 whole bundle을 우선 사용한다. 두 기간은 동일 receipt·연결/별도 범위·통화·원 단위를 공유하고 접수일이 scan PIT 이후면 거부한다. DART의 한 필드만 KIS 비율 묶음에 덮어쓰지 않으며, DART bundle이 없을 때만 KIS 전체 묶음으로 강등한다. DART CFO 결측 시에도 같은 DART bundle의 영업이익만 proxy로 쓰고 `piotroski_source_dart`, `piotroski_cfo_proxy_used`, score·coverage를 trade-inert raw factor로 보존한다. |
| D-045 | 확정 | 후보 분석의 KIS 무재조회 계약을 유지하면서 수급을 잃지 않도록, 스캔 enrichment가 이미 읽은 in-memory winning series만 `peek`해 최신 PIT 행을 `CandidateEvidence.supply_snapshot`에 고정한다. `peek`는 신규 provider 호출을 절대 만들지 않고 KIS/KRX winning source를 각각 `KIS_TR_PBMN/KRW`로 보존한다. Desk의 typed `CandidateAnalysisPin`과 worker가 같은 revision을 `ownership` section으로 저장하며, enrichment에서 읽지 않은 후보는 계속 `UNSUPPORTED`다. |
| D-046 | 확정 | OpenDART `company.json` 공식 계약은 `induty_code`를 “업종코드”로만 정의하고 적용 분류체계·개정 버전·코드명 표를 제공하지 않는다. 따라서 DART 숫자코드를 현재 KSIC 코드명으로 임의 조인하지 않는다. 화면 업종명은 D-042의 같은 스캐너 KIS taxonomy cache에서 exact symbol로 확인된 값만 쓰고, 없으면 DART code만 보존한다. ([기업개황 개발가이드](https://opendart.fss.or.kr/guide/detail.do?apiGrpCd=DE001&apiId=AE00002)) |
| D-047 | 확정 | 전체 종목분석의 `[A]`는 durable `EVALUATE_SCENARIOS` Research job만 만든다. job은 exact `analysis_id/revision/evidence_set_id/bar_revision`과, 있을 때만 exact `candidate_id/scan_run_id`를 고정한다. worker는 provider·주문 호출 없이 영속 후보를 candidate ID로만 찾고 기존 match set 또는 같은 matcher를 사용한다. 필수 후보 근거·playbook·level이 없으면 좌표를 만들지 않고 `REJECTED/missing_capabilities`를 저장하며, 결과와 손상 격리 상태는 surface와 HOME에 재투영한다. DISCOVER 목록의 `[A] AUTO 지정`은 이미 생성된 지원 시나리오를 자동평가 대상으로 올리는 별도 명령이다. |
| D-048 | 확정 | 워치리스트 현재 레코드의 `registered_at/removed_at/reason/provenance`는 가격을 섞지 않은 `REGISTERED/REMOVED` lifecycle fact로 Surface에 투영한다. 저장소에 없는 장중 시각은 만들지 않고 `effective_date`만 사용한다. inactive membership은 목록에서는 숨기되 제거 사실은 버리지 않으며, 브리핑은 자기 `session_date`와 같은 사건만 소비한다. stale은 스캔 큐레이션이 확정한 removal reason이지 UI가 추론하는 별도 상태가 아니다. |
| D-049 | 확정 | 장중 수급 브리핑은 후보의 일반 문장이나 scan date를 수급 최신일로 재사용하지 않는다. board context provider가 실제 선택한 `kis|krx`와 winning series의 마지막 완료 거래일을 각각 `flow_source/flow_asof_session`으로 MarketContext에 영속하고, Surface `market_flows`는 두 필드가 모두 있는 board만 투영한다. 출처·근거일 결손은 `UNSUPPORTED`, 후보 스냅샷 stale은 `STALE`이며 브리핑은 그 health를 그대로 운반한다. |
| D-050 | 확정 | `MarketBrief`의 source digest는 자신을 다시 포함하는 `market_briefs` archive와 top-level surface projection metadata를 제외한 정확한 research-data cut으로 계산한다. `export_surface_snapshot`은 brief를 archive한 뒤 갱신된 catalog를 같은 atomic snapshot에 넣고 identity를 재확정해 one-shot worker 직후에도 Desk가 새 brief를 읽게 한다. 이전 snapshot ID를 다시 hash하지 않도록 finalize는 멱등이어야 한다. |
| D-051 | 확정 | 토스 canonical OpenAPI `1.2.5`의 endpoint schema를 우선한다. `/accounts`는 OAuth bearer만, `/holdings`는 bearer와 `X-Tossinvest-Account`를 보낸다. overview의 범주형 설명을 `/accounts`까지 과잉 적용하지 않는다. quantity·price·P&L·cost는 전부 decimal string→`Decimal`로 파싱하고 unknown enum은 원문을 보존한다. |
| D-052 | 확정 | 토스 원계좌번호는 client의 일시적 account lookup 밖으로 나가지 않는다. snapshot은 local salt HMAC 기반 `toss_acct_*`만 저장하며 모든 position은 `MANUAL_EXTERNAL/ADVISORY_ONLY`로 고정한다. Surface·Desk·execution/manage/risk graph는 credentialed Toss adapter를 import하지 않고 redacted snapshot contract만 소비한다. |
| D-053 | 확정 | 외부 포지션 변경 receipt는 snapshot보다 먼저 atomic-write한다. receipt 뒤 snapshot 교체 전 crash가 나도 event를 잃지 않으며, 재시작은 `(previous_snapshot_id,snapshot_id,position_id,event_type)` 기반 event ID를 기존 receipt와 대조해 중복 생성하지 않는다. 손상 receipt는 중복 가능성을 숨기지 않고 fail-loud한다. |
| D-054 | 확정 | `POSITIONS > MANUAL_EXTERNAL`에서 `Enter/P`는 현재가·실제평균가·비용·동기화 상태를 보여주는 포지션 상세이고 `D`는 별도 전체 종목분석이다. operator annotation이 없으면 planned entry·stop·target·R·시나리오를 만들지 않고 `UNATTRIBUTED`로 둔다. `PositionReview`는 동일 `InstrumentEvidence`와 로컬 annotation만 사용하는 `HOLD/REDUCE/EXIT/REVIEW` 비실행 조언이며 stale이면 `REVIEW`로 차단한다. |
| D-055 | 확정 | 토스 자격증명은 전용 `0600` env와 salt만 읽는 one-shot `sync_toss_positions.py` 프로세스에 격리한다. 허용 env 이름은 `TOSS_CLIENT_ID/TOSS_CLIENT_SECRET`뿐이고 legacy·추가 키는 거부한다. 매 시도는 실제 method/path·rate header·redacted 실패·마지막 snapshot identity를 `external_broker_sync_attempt.v1` receipt로 남기며, 실패 시 마지막 유효 snapshot을 교체하지 않는다. Surface 재투영은 자격증명·네트워크가 없는 `refresh_stock_desk.py`가 담당하고 UI refresh가 MarketBrief 사건을 만들지 않도록 archive를 끈다. |
| D-056 | 확정 | `POSITIONS > MANUAL_EXTERNAL`의 `[M]`은 `thesis | strategy | stop | target | horizon` 또는 `DELETE`만 받는 로컬 annotation 명령이다. 요청 ID·actor·시간을 audit history에 atomic 저장하고 중복 request ID의 다른 payload 및 손상 history는 fail-loud한다. BOT 소유 row에서는 명령 자체를 거부한다. canonical `run_stock_desk.py`는 stale snapshot 상태를 writer 증거로 쓰지 않고 공용 nonblocking lock 안에서 현재 heartbeat가 없는 경우에만 credential-free 재투영한다. active writer면 다음 producer snapshot으로 defer하며 저장 성공과 재투영 실패는 별도 표시한다. |
| D-057 | 확정 | annotation SSOT 손상을 미주석 상태로 강등하지 않는다. external lane은 broker snapshot의 LIVE/STALE 축을 보존하면서 별도 `annotation_status=BROKEN`과 redacted error를 내고 모든 row를 `ANNOTATION_STORE_BROKEN`, `REVIEW`, `BLOCKED`로 고정한다. 격리 producer가 허용되지 않은 HTTP method/path를 관측하면 typed `TossIsolationViolation`을 실패 attempt receipt와 secret 없는 CLI JSON으로 닫는다. |
| D-058 | 확정 | `surface/desk/**`에는 subprocess·signal·launchd·Toss·order capability를 추가하지 않는다. 로컬 projection 조립은 저장소의 canonical composition root `scripts/run_stock_desk.py`만 소유하고 `surface/desk/tui.py`에는 주입된 callback 계약만 둔다. 모든 exporter writer는 canonical snapshot별 동일 `flock`을 사용하고 local은 nonblocking, runner는 blocking으로 진입한다. 이 경계가 깨지면 process-boundary·writer-lock 테스트가 실패한다. |
| D-059 | 확정 | Phase 2 Position Review 완료 게이트는 무네트워크 fixture에서 동일 symbol의 `BOT_SHADOW`와 `MANUAL_EXTERNAL`을 별도 position ID·가격·원 시나리오·execution authority로 유지하고 실제 Desk 목록/상세가 이를 합성 없이 표시하는 오프라인 Workstation 계약이다. 토스 OAuth·등록 IP를 사용한 actual holdings snapshot, stale 전환과 운영 채택은 Phase 3 별도 승인 게이트이며 Phase 2 완료의 선행조건으로 역류시키지 않는다. |
| D-060 | 확정 | 토스 one-shot producer는 네트워크 전에 전용 env/salt를 같은 `O_NOFOLLOW` fd에서 regular-file·`0600`·current-owner·size 검증 후 읽고, snapshot/event/attempt write target을 probe한다. attempt는 `STARTED → COMMITTING → SUCCEEDED|FAILED`로 영속하며, `COMMITTING`은 snapshot/event identity를 포함해 terminal receipt 갱신 실패를 재조정 가능하게 한다. 허용되지 않은 HTTP 관측은 snapshot/event commit 전 guard에서 `TossIsolationViolation`으로 차단하고 다른 API 오류나 receipt-write 오류가 그 타입을 가리지 못한다. `CONTRACT_READY`는 local file contract만 뜻하며 OAuth/live readiness가 아니다. |
| D-061 | 확정 | curses TUI는 sparse page를 전체 높이의 빈 문자열로 채워 정상 0건과 렌더 실패를 구분하지 못하게 해서는 안 된다. 기존 헤더와 page footer를 외곽 패널의 상·하단으로 재사용해 본문 행 수를 줄이지 않고, 0건 화면에는 `EMPTY STATE/의미/다음 행동`을 표시한다. 조작 안내는 현재 화면 전용 `PAGE`와 공통 이동·갱신·종료 `GLOBAL`로 분리한다. 컬러 지원 시 header/safety/health/selected/empty/footer 역할을 구분하되, 컬러 미지원 시 bold/reverse/dim으로 같은 의미를 보존하고 색 자체를 상태 판정 근거로 사용하지 않는다. ([검증 증거](../evidence/2026-07-30-stock-desk-tui-readability.md)) |
| D-062 | 확정 | D-061은 빈 캔버스와 대비 문제를 막는 임시 가독성 기반선이지 최종 UI 승인이 아니다. 최종 전역 정보구조는 `오늘/시장·후보/관심종목/매매계획/포지션/시스템` 6개로 제한하고, 종목분석·시나리오·포지션 상세는 선택 종목 워크스페이스에, LAB·AI는 보조 `도구`에 둔다. 전역 좌우 순환과 1~9 코드형 탭을 제거하고 왼쪽 한글 메뉴의 위·아래 선택/Enter를 사용한다. 내부 enum·schema·revision은 기본 화면에서 폐쇄형 한글 상태어로 번역하고 원문은 `기술 정보`에서만 연다. 모든 핵심 화면의 `80x24` 무색상 와이어프레임, `EMPTY/STALE/PARTIAL/BROKEN/OFFLINE/UNSUPPORTED` 상태 매트릭스와 실제 상태 화면이 Grok 재검수에서 CRITICAL/HIGH 0건을 받고 대표님이 승인하기 전에는 이 정보구조를 코드에 구현하지 않는다. |
| D-063 | 확정 | D-062의 6개 전역 메뉴는 기능 객체를 평면 나열해 제품 핵심인 종목분석을 숨기므로 대체한다. 전역 주제는 `오늘/종목분석/자동매매/시스템` 네 개다. `종목분석`의 로컬 탭은 `스캔 후보/관심종목/매매 시나리오`이며 전체 기업분석은 선택 종목의 `D` 상세로 연다. `자동매매`의 로컬 탭은 `현황/포지션/수익률/봇 제어`이며 리서치 시나리오를 새로 계산하지 않고 승인된 원장만 이후 참조한다. 봇 제어는 request-only supervisor 계약을 유지한다. 내부 page code와 durable identity는 변경하지 않으며 D-062의 한글 상태어·무색상·좌우 순환 금지 계약은 계속 유효하다. |
| D-064 | 검토중 | 다음 제품 표면은 터미널 크기를 조정하는 TUI가 아니라 macOS 아이콘으로 실행되는 로컬 데스크톱 앱을 목표로 한다. 앱의 1차 목적은 `브리핑 → 스캔 후보 → 종목분석 → 관심종목/시나리오 → 보유 대응 → 매매복기` 의사결정 폐회로이며 자동매매는 같은 원장을 읽을 미래 소비자로 둔다. 전역 메뉴는 `오늘/브리핑/리서치/내 계좌/매매복기` 다섯 개만 두고 `시스템`은 보조 메뉴, `자동매매`는 실제 consumer 채택 전까지 `향후 업데이트` 읽기 전용 준비 화면으로 둔다. 실행 화면은 마지막 영속 브리핑을 즉시 보여주고 백그라운드 갱신과 데이터 나이를 별도로 표시한다. D-064와 2.21은 대표님 승인 전 제안이며, 승인 시 D-063의 최종 정보구조 지위를 대체한다. |

---

## 2. 제품 화면 설계

> 아래 화면은 **최종 목표 화면 예시**다. 현재 구현된 데이터만 표시되는 화면과 앞으로 배선할 기능을
> 한 문서에서 구분하기 위해 각 화면에 구현 단계를 함께 적는다. 와이어프레임의 수치와 종목은 배치 예시이며,
> 실제 실행에서는 반드시 snapshot과 영속 원장의 값만 표시한다.
>
> **2026-07-30 시각 설계 재정의:** 2.1~2.19는 기능·데이터 계약 참고로 유지하되 최종 정보구조,
> 사용자 문구와 탐색 방식의 현재 권위는 **2.20 한글 중심 UI 재설계안**이다. 2.20이 독립 디자인 검수를
> 통과하기 전에는 추가 화면 구현을 진행하지 않는다.

### 2.1 전체 정보구조

숫자키와 현행 `surface/desk/render.py::PAGE_ORDER`를 1:1로 고정한다. 종목분석과 거래 복기는 별도
숫자 탭이 아니라 목록에서 여는 상세 오버레이다. 시작 화면은 SYSTEM의 preflight 진입 상태다.

| 키 | 페이지 | 핵심 목적 | 상세/후속 화면 | 구현 단계 |
|---:|---|---|---|---|
| 1 | HOME | 시장·계좌·후보·포지션·시스템 요약 | 안전 배너 | 작업 1~2 |
| 2 | BRIEFING | 장전·장중·장마감 근거 브리핑 | KR 우선, US 후속, 종류별 이력 | 작업 5 |
| 3 | DISCOVER | 후보·전 종목 검색·필터·정렬 | 빠른 요약 + `[D]` 전체분석 + `[C]` 차트 + `[S]` 시나리오 | 작업 0~3 |
| 4 | WATCHLIST | 관심 종목·메모·평가 후보 | 명령 receipt 오버레이 | 작업 4 |
| 5 | AUTO | 시나리오·게이트·진입·거부·만료 | 자동매매 상세: cohort + position + 판단이력 | 작업 6 |
| 6 | POSITIONS | 봇·토스 수동 포지션 분리 관제 | 거래 복기 또는 관리 제안 | 작업 7·12 |
| 7 | LAB | Replay 실행·결과 조회 | P2 후속, 미배선은 `NOT WIRED` | 작업 9 |
| 8 | SYSTEM | bot·data·storage·watchdog health | 시작 preflight·통제 명령 | 작업 8 |
| 9 | AI | 검증된 사실의 요청형 설명 | P2 후속, 미배선은 `NOT WIRED` | 작업 10 |

### 2.2 공통 화면 골격

모든 화면은 터미널 안에서 같은 위치와 조작 규칙을 유지한다. 페이지 이동 때 새 출력이 아래로 쌓이지 않고
현재 프레임을 제자리에서 다시 그린다.

```text
┌──────────────────────────────────────────────────────────────────────────────┐
│ STOCK DESK │ SHADOW │ BOT RUNNING │ DATA LIVE │ 2026-07-30 09:21:18 KST     │
├──────────────────────────────────────────────────────────────────────────────┤
│ 1 홈  2 브리핑  3 후보  4 관심  5 자동매매  6 포지션  7 LAB  8 시스템  9 AI │
├──────────────────────────────────────────────────────────────────────────────┤
│                                                                              │
│                              현재 화면 본문                                  │
│                                                                              │
├──────────────────────────────────────────────────────────────────────────────┤
│ ↑↓ 이동  Enter 상세/선택  / 검색  F 필터  R 새로고침  ? 도움말  Q Desk 종료 │
└──────────────────────────────────────────────────────────────────────────────┘
```

종목이 선택된 화면의 공통 상세 키는 다음 의미로 고정한다. 페이지마다 `상세`이라는 이름으로 서로 다른
대상을 암묵적으로 열지 않는다.

| 키 | 의미 | AUTO에서 여는 대상 |
|---|---|---|
| `Enter` | 현재 페이지 컨텍스트 상세 | 선택 종목의 자동매매 상세: scenario cohort + position + 판단이력 + 근거 상태 |
| `D` | 전체 종목분석 | 회사·재무·공시·가격·수급 Research 워크스페이스 |
| `S` | 시나리오 상세 | 선택한 하나의 `scenario_id/revision` 계약과 상태 |
| `P` | 포지션 상세 | position이 있을 때 체결·현재 위험·관리 상태 |
| `C` | 차트 | 동일 `bar_set_id`와 허용된 scenario/position overlay |
| 전체 종목분석의 `A` | Research 시나리오 생성평가 | `EVALUATE_SCENARIOS` job만 저장, 주문·AUTO 지정 없음 |
| DISCOVER 목록의 `A` | AUTO 평가후보 지정 | 이미 생성된 지원 시나리오만 nomination, matcher 재실행 없음 |

`Enter` 결과는 현재 페이지에 따라 달라지지만 화면 제목에 반드시 `자동매매 상세`, `워치리스트 상세`,
`포지션 상세`처럼 소유 컨텍스트를 표시한다. 따라서 AUTO의 `상세`는 종목분석과 둘을 섞은 만능 화면이
아니다. 현재가·as-of·health, 계획 진입구간, 실제 평균진입가, 시나리오 cohort와 판단이력처럼 **운영 판단에
필요한 최소 시장·실행 문맥**만 함께 보여준다. 기업 설명·재무제표·공시·뉴스는 `D`, 단일 시나리오의
confirmation/invalidation/leg는 `S`, 체결·현재 위험·관리 권위는 `P`가 소유한다. `D/S/P/C`의 목적은
페이지가 달라도 바뀌지 않는다.

화면별 데이터 소유권은 다음처럼 고정한다. 같은 현재가를 여러 화면에 표시할 수는 있지만 모두 동일한
`price_revision/price_as_of/health`를 참조해야 하며, 각 화면이 가격이나 시나리오 좌표를 다시 계산하지 않는다.

| 화면 | 반드시 보여줄 것 | 이 화면에 넣지 않을 것 |
|---|---|---|
| `Enter` 자동매매 상세 | 현재가·기준시각·health, 평가 중인 scenario cohort, 대표 계획 `entry_band`, 포지션 유무, 실제 평균진입가, 판단·거부 이력 | 재무제표 원문, 사업·공시 전체 내용 |
| `Enter` 포지션 상세 | 현재가, 계획 `entry_band`, 실제 `actual_avg_entry`, 수량·손익·현재 R·stop, **관리 권위가 있는 originating scenario 1건**, 체결·관리 이력 | 형제 시나리오를 포지션 소유 시나리오로 표현하는 것 |
| `D` 전체 종목분석 | 기업·사업·재무·공시·뉴스·가격·수급과 evidence 품질 | 주문·체결 상태를 기업분석 사실처럼 혼합하는 것 |
| `S` 시나리오 상세 | 선택한 단일 `scenario_id/revision`의 진입조건·confirmation·invalidation·target·legs·근거 | 다른 시나리오 좌표 또는 종목 재무 전체를 복제하는 것 |

즉 “상세” 한 화면에 전부 넣는 구조가 아니라, AUTO/포지션 목록에서는 즉시 판단할 최소 가격 정보를
보여주고 `Enter`에서 운영 문맥을 펼친다. 더 깊은 기업 설명은 `D`, 원 시나리오 계약은 `S`, 포지션의
체결·위험·관리 상태는 `P`로 이동한다.

상단 상태 표시 규칙:

- `BOT RUNNING/STOPPED/RECOVERING/UNKNOWN`: manifest와 OS process identity를 함께 확인한 결과다.
- `DATA LIVE/PARTIAL/STALE/BROKEN/OFFLINE/UNSUPPORTED`: 전체 snapshot과 섹션별 데이터 상태다.
- `SHADOW/LIVE`: 현재 구현된 런타임 모드다. `LIVE_DRY_RUN`은 Phase 4에서 실제 구현된 뒤에만 표시한다.
- `ORDER CAPABILITY NONE/LOCKED/ENABLED/UNKNOWN`: 모드와 별도로 실제 주문 능력을 정직하게 표시한다.
  `ENABLED`여도 Desk에는 주문 action이 없고, `UNKNOWN`이면 모든 쓰기·통제 action을 비활성화한다.
- 상태가 나빠질수록 색만 바꾸지 않고 반드시 텍스트와 원인 코드를 같이 표시한다.

반응형 규칙:

- 110칸 이상: 목록과 상세 패널을 좌우로 동시에 표시한다.
- 70~109칸: 목록을 기본으로 표시하고 `Enter`로 전체 폭 상세 화면을 연다.
- 44~69칸: 핵심 필드만 한 줄씩 쌓고 긴 설명은 별도 상세 화면으로 보낸다.
- 세로 길이를 넘는 목록은 터미널 전체를 밀어내지 않고 본문 viewport 안에서만 스크롤한다.

### 2.3 시작 화면 예시

Desk를 실행했을 때 봇이 자동으로 시작되는 것처럼 오인시키지 않는다. 먼저 현재 상태를 확인하고 대표님이
관제만 열지, Shadow 봇을 시작할지 선택한다.

```text
┌──────────────────────────── STOCK DESK ──────────────────────────────────────┐
│                                                                              │
│                         PERSONAL EQUITY WORKSTATION                          │
│                                                                              │
│  Runtime       STOPPED              마지막 정상 종료  2026-07-30 06:12:44   │
│  Mode          SHADOW               실주문 capability  없음                  │
│  Data          STALE  3시간 08분     마지막 스캔       KR_PREMARKET          │
│  Build         code 81ac… / config 92bf… / schema surface_snapshot.v1        │
│                                                                              │
│   ▶ [1] Workstation 열기                                                     │
│     [2] one-shot 시장 스캔 후 열기                                            │
│     [3] LAB 열기                                                             │
│     [4] 종료                                                                 │
│                                                                              │
│  ※ 시작·종료는 durable request와 terminal receipt로 결과를 확인합니다.      │
└──────────────────────────────────────────────────────────────────────────────┘
```

프로그램 시작과 자동실행 시작을 결합하지 않는다. 기본은 Workstation 또는 one-shot scan이며, 자동실행은
브리핑·후보·시나리오를 검토한 뒤 AUTO 화면에서 별도로 켠다. 작업 8의 감독 단일경로와 receipt가 구현되기
전에는 자동실행 control을 `NOT WIRED`로 표시한다.

```text
┌─ SHADOW 자동실행 활성화 ─────────────────────────────────────────────────────┐
│ scan_run=scan-20260730-0921 · 후보 18 · 지원 시나리오 11 · 제외 7            │
│ engine=STOPPED · entry=DISARMED · order capability=NONE                      │
│ [1] 엔진 시작(MANAGE_ONLY)  [2] 이 시나리오 cohort 신규진입 ARM  [Esc] 취소 │
└──────────────────────────────────────────────────────────────────────────────┘
```

자동실행 제어는 한 개의 모호한 ON/OFF가 아니라 다음 두 축을 분리한다.

| 축 | 상태 | 의미 |
|---|---|---|
| Engine | `STOPPED/RUNNING/MANAGE_ONLY/UNKNOWN` | 프로세스와 포지션 관리 루프 상태 |
| Entry | `DISARMED/ARMED(scan_run_id, scenario_ids, expires_at)` | 신규 진입 허용 범위 |

- 대표님이 보는 “봇 켜기” UX는 `엔진 시작 -> 정확한 scan_run/scenario cohort ARM`의 두 receipt를 묶어
  안내할 수 있지만 내부 상태와 실패 결과는 분리한다.
- “봇 끄기”의 첫 동작은 신규진입 `DISARM`이다. 보유 포지션이나 미체결 주문이 있으면 엔진 전체를 죽이지
  않고 `MANAGE_ONLY`로 유지한다. 전 포지션·주문이 0일 때만 `STOPPED`를 허용한다.
- ARM 뒤 새 스캔이 생겨도 자동으로 범위를 넓히지 않는다. 새 `scan_run_id`와 새 scenario ID는 대표님이
  다시 승인해야 한다. 오래되거나 revision이 달라진 scenario는 `REJECTED_STALE`로 닫는다.
- TUI는 `scripts/restart_bot.sh`를 직접 실행하지 않고 supervisor request와 durable terminal receipt만
  사용한다. timeout은 성공으로 추정하지 않는다.

### 2.4 홈 관제센터 화면 예시

대표님이 프로그램을 켠 직후 가장 먼저 보는 화면이다. 장황한 로그 대신 지금 의사결정에 필요한 액기스만
배치하고, 각 카드에서 `Enter`를 누르면 해당 상세 화면으로 이동한다.

```text
┌─ 오늘의 시장 ───────────────────────┬─ 계좌·Shadow 성과 ─────────────────────┐
│ KOSPI  +0.84%  상승 612 / 하락 281 │ 실현손익       +128,400원               │
│ KOSDAQ -0.31%  반도체↑ 바이오↓     │ 미실현손익      +42,100원               │
│ 판정: 선택적 위험선호               │ 현재 Heat       2.4R / 한도 5.0R       │
│ 위험: 15:30 미국 CPI 예정           │ 보유 3 / 대기 시나리오 7               │
├─ 주목할 변화 ───────────────────────┼─ 시스템 ───────────────────────────────┤
│ 005930  돌파 구간 1.1% 접근         │ Observe   HEALTHY   09:21:17           │
│ 000660  거래량 확장 + 섹터 선도     │ Shadow    HEALTHY   09:21:16           │
│ 035420  thesis 무효화 위험 상승      │ Storage   HEALTHY   rev 1842           │
│ 후보 95 · 신규 12 · 이탈 8          │ Watchdog  ARMED     boot 4f72           │
└──────────────────────────────────────┴────────────────────────────────────────┘
```

### 2.5 시장 브리핑 화면 예시

`KR`과 `US`는 같은 envelope를 사용하되 시장별 세션·데이터·비용 규칙은 분리한다. 한 개의 “오늘 브리핑”을
계속 덮어쓰지 않고 `PREMARKET`, `INTRADAY`, `POSTMARKET`을 별도 immutable briefing으로 영속한다.
장중 브리핑은 하루에 여러 번 생성할 수 있으며 `sequence`와 `supersedes_briefing_id`로 최신본과 이력을
함께 보존한다.

| 종류 | 질문 | 반드시 포함할 근거 | 포함하면 안 되는 것 |
|---|---|---|---|
| `PREMARKET` 장전 | 오늘 무엇을 경계하고 어떤 후보를 우선 볼 것인가 | 전일 마감, 밤사이 외부시장, 예정 이벤트, 최신 scan/watchlist, 데이터 cutoff | 아직 발생하지 않은 당일 장중 수급·등락을 사실처럼 표현 |
| `INTRADAY` 장중 | 지금 시장 구조와 후보·시나리오가 장전 계획에서 어떻게 달라졌는가 | 현재 breadth·섹터·수급, 신규/이탈 후보, scenario 전이, watchlist 경고, 직전 briefing diff | 미완성 봉을 확정 신호로 위장하거나 stale 값을 현재값으로 표시 |
| `POSTMARKET` 장마감 | 오늘 무엇이 실제로 일어났고 다음 날 무엇을 넘길 것인가 | 확정 종가·시장폭, 후보 성과가 아닌 상태 결과, supported/rejected/expired 변화, watchlist 변경, 데이터 품질 | 장중 추정치를 종가 확정치와 혼합하거나 수익 가능성 단정 |

공통 `MarketBrief` envelope는 `briefing_id`, `briefing_type`, `market`, `session_date`, `sequence`,
`generated_at`, `data_cutoff`, `source_snapshot_ids`, `previous_briefing_id`, 섹션별 health를 갖는다. 생성 시간은
운영 설정이 소유하며 계약에 고정 시각을 박지 않는다. 해당 종류가 아직 생성되지 않았으면 이전 날짜 문서를
오늘 것으로 재사용하지 않고 `NOT_PRODUCED`와 마지막 정상 briefing 시각을 표시한다.

```text
┌─ MARKET BRIEFING ── [KR] US ── [장전] [장중 2/3] [장마감] ── 2026-07-30 ──┐
│ INTRADAY #2 · 11:31:08 KST · cutoff 11:30:59 · 이전 #1 대비                  │
│ 종합 판단  선택적 위험선호 · 지수 추격보다 반도체/전력기기 주도주 눌림 우선 │
│ evidence market=391 · scan=scan-… · scenarios=sm-… · watchlist=wl-… PARTIAL │
├──────────────────────────────────────────────────────────────────────────────┤
│ 시장 구조       KOSPI 상승 종목 비율 68% · KOSDAQ 43% · 대형주 우위         │
│ 강한 섹터       반도체 +2.4% · 전력기기 +1.8% · 방산 +1.3%                  │
│ 약한 섹터       바이오 -1.7% · 2차전지 -1.1%                                │
│ 외부 변수       USD/KRW 1,372 · 나스닥 선물 +0.5% · 외국인 현물 순매수      │
│ 예정 이벤트     15:30 CPI · 23:00 파월 발언                                 │
│ 운영 제안       신규 추격 금지 · 지지 확인 후보 6개 우선 감시               │
├─ 워치리스트 변화 ────────────────────────────────────────────────────────────┤
│ 000660 READY 접근 · 005930 거래량 확인 대기 · 035420 구조 무효화 경고        │
├──────────────────────────────────────────────────────────────────────────────┤
│ [←/→] 날짜  [1] 장전  [2] 장중 이력  [3] 장마감  [E] 근거  [Esc] 홈         │
└──────────────────────────────────────────────────────────────────────────────┘
```

장전과 장마감 탭도 같은 shell을 사용하지만 내용 계약은 장중과 분리한다.

```text
┌─ 장전 브리핑 PREMARKET ─────────────────────── 2026-07-30 · cutoff 08:20 ─┐
│ 밤사이       S&P500 … · NASDAQ … · USD/KRW … · 원자재 …                    │
│ 오늘 일정    국내 실적/공시 … · 경제지표 … · 이벤트 시각 …                 │
│ 전일 이월    신규 후보 12 · 유지 9 · 이탈 8 · watchlist 경고 3             │
│ 우선 검토    000660 근거 … · 005930 근거 … · 확인 전 추격 금지              │
│ 데이터 품질  overseas LIVE · events PARTIAL · scan as-of …                  │
│ [2] 장중으로  [E] 근거  [Enter] 후보목록  [Esc] 홈                          │
└──────────────────────────────────────────────────────────────────────────────┘

┌─ 장마감 브리핑 POSTMARKET ──────────────────── 2026-07-30 · cutoff 15:40 ─┐
│ 확정 시장     KOSPI … · KOSDAQ … · 상승/하락 … · 주도/약세 섹터            │
│ 후보 결과     신규 … · 유지 … · 이탈 … · supported/rejected/expired …      │
│ 관심 변화     등록 … · 제거 … · 구조 유지 … · 다음 날 재검토 …             │
│ 시나리오      확인 완료 … · 미발화 만료 … · 구조 무효 …                    │
│ 다음 날 이월  데이터 갱신 필요 … · 예정 이벤트 … · 우선 재평가 …           │
│ [1] 장전보기  [E] 근거  [W] 워치리스트  [Esc] 홈                            │
└──────────────────────────────────────────────────────────────────────────────┘
```

상단 세 종류는 한 화면 안의 local tab이며 전체 앱의 숫자 페이지를 늘리지 않는다. 110칸 이상에서는 선택한
브리핑과 직전 briefing diff를 좌우로 보여주고, 그 미만에서는 현재 briefing을 전체 폭으로 표시한 뒤 `[E]`로
근거와 revision을 연다.

### 2.6 후보 탐색 화면 예시

화면 행 순위와 원천 선정 순위를 절대 섞지 않는다. seed 후보는 숫자 대신 출처를 명확히 보여준다.

```text
┌─ 후보 탐색  95건 ── 필터: 전체 · 정렬: 화면순위 · 검색: 없음 ───────────────┐
│ #    종목       점수   유형          전략              상태/출처             │
│ 059  010060     26.4   SWING         VALUE_PULLBACK    UNIVERSE              │
│ 060  336260     25.0   DAY           BREAKOUT_WAIT     UNIVERSE              │
│▶061  131100     84.3   SWING         SUPPORT_HOLD      WATCHLIST SEED         │
│ 062  327260     81.4   SWING         SUPPORT_HOLD      WATCHLIST SEED         │
│ 063  007340     79.8   DAY           MOMENTUM          WATCHLIST SEED         │
│                                                                              │
│ 화면순위 61 · 원천선정순위 70 · 후보출처 watchlist_seed · snapshot 8a31…    │
└──────────────────────────────────────────────────────────────────────────────┘
```

조작 예시:

- `↑/↓`: 후보 이동
- `Enter`: 빠른 종목요약 열기
- `D`: 전체 종목분석 워크스페이스 열기
- `/`: 종목코드·종목명 검색
- `F`: 전략·스타일·등급·섹터·데이터 상태 필터
- `W`: 워치리스트 등록 요청
- `A`: Shadow 자동매매 평가 후보 지정 요청

### 2.7 종목분석 화면 예시

후보 여부와 무관하게 지원 시장 종목을 검색할 수 있다. 종목분석은 **빠른 요약과 전체 워크스페이스의
2단계**로 제공한다. 110칸 이상에서는 후보를 이동할 때 오른쪽에 빠른 요약을 자동 표시하고, 그 미만에서는
`Enter`로 같은 요약을 전체 폭 오버레이로 연다. 어느 크기에서든 `D`는 전체 워크스페이스, `S`는 별도
매매 시나리오, `C`는 차트로 이동한다.

빠른 요약은 “이 종목을 더 볼 가치가 있는가”를 짧게 판단하는 화면이며 다음 범위를 넘지 않는다.

```text
┌─ QUICK ANALYSIS 000660 SK하이닉스 ───────────── analysis=an-4c72… PARTIAL ─┐
│ 반도체/메모리 · 시총 144.5조 · 현재가 198,500 +2.31%                      │
│ 회사 한줄  공식 보고서 기준 DRAM·NAND 및 관련 반도체 사업                  │
├─ 재무 스냅샷 ─────────────────────┬─ 현재 관찰 포인트 ─────────────────────┤
│ 매출 YoY … · 영업이익률 …          │ scan BREAKOUT_WAIT · 원천순위 12        │
│ 순이익 … · 부채비율 … · FCF …      │ 지원 시나리오 2 / 탈락 1               │
│ 최근 3개년 방향 ↑/↓ · coverage …  │ 핵심 위험 … · 미충족 데이터 …          │
├──────────────────────────────────────────────────────────────────────────────┤
│ watchlist 미등록 · evidence cutoff … · 재무 … · 공시 … · bars …             │
│ [D] 전체분석  [S] 시나리오  [C] 차트  [W] 관심등록  [Esc] 목록             │
└──────────────────────────────────────────────────────────────────────────────┘
```

빠른 요약에는 기업 한줄 설명, 핵심 재무 방향, 현재 가격·수급 상태, 후보 provenance, 지원/탈락 시나리오 수,
핵심 위험과 data health만 표시한다. 장문의 사업 설명, 전체 재무제표, 전체 공시·뉴스, raw evidence는 넣지
않는다. `QuickAnalysisView`는 같은 `CompanyAnalysis` revision의 필드를 줄여 보여줄 뿐 별도 요약 점수나
별도 API 호출을 만들지 않는다.

`D`로 여는 전체 워크스페이스는 “모든 값의 무제한 dump”가 아니라 **지원되는 모든 분석 evidence와
provenance를 탐색 가능한 local tab으로 제공**한다. 상위 9-page 내비게이션은 그대로 유지하고 내부 탭은
`[1 요약] [2 사업] [3 재무] [4 공시·뉴스] [5 가격·수급] [6 근거·품질]`로 고정한다. `S` 시나리오는
기업 사실과 매매 판단을 섞지 않기 위해 계속 별도 화면으로 둔다.

| local tab | 표시 범위 | 주요 drill-down |
|---|---|---|
| `1 요약` | 빠른 요약보다 넓은 기업·재무·가격·위험 종합본 | 각 이상치에서 해당 상세 탭으로 이동 |
| `2 사업` | 공식 사업 설명, 사업부·제품·매출구성, 산업 민감 요인 | 문장별 DART 접수번호와 원문 근거 |
| `3 재무` | 기간별 손익계산서·재무상태표·현금흐름표, 비율·증감·coverage | 연간/분기, 연결/별도, 통화·단위 전환 없이 원 기준 비교 |
| `4 공시·뉴스` | 최신 공시·정정·주요 이벤트와 출처 있는 뉴스 | 날짜·접수번호·중복/정정 관계, 원문 링크 |
| `5 가격·수급` | 동일 `bar_set_id`의 가격·거래량·변동성·투자자 수급 | `[C]` 차트, 기간 변경, scenario overlay |
| `6 근거·품질` | 모든 source/as-of/revision/health, 결측·proxy·충돌 | raw receipt와 evidence identity, stale 원인 |

탭을 이동해도 `analysis_id`, `evidence_set_id`, PIT cutoff는 바뀌지 않는다. 새 데이터 갱신은 명시적
refresh로 새 analysis revision을 만든 뒤 전체 탭이 한 번에 새 revision을 채택한다. 일부 탭만 최신값으로
갈아끼워 한 화면에 서로 다른 시점이 섞이는 것을 금지한다.

```text
┌─ 전체 종목분석 000660 SK하이닉스 ─────────────────────── 09:21:04 KST ─────┐
│ 현재가 198,500 +2.31% │ KOSPI/반도체 │ 시총 144.5조 │ DATA PARTIAL        │
│ [1 요약] [2 사업] [3 재무] [4 공시·뉴스] [5 가격·수급] [6 근거·품질]       │
├─ 회사는 무엇을 하는가 ─────────────────┬─ 기업 정체성 ────────────────────────┤
│ 주력사업·제품·매출구성                 │ 설립일 · 결산월 · 대표자              │
│ 산업 내 위치와 실적 민감 요인          │ DART corp · 업종코드 · IR 링크         │
│ 각 문장에 공식 보고서 접수번호 표시     │ source=DART company/report             │
├─ 핵심 재무 3개년 ──────────────────────┴─────────────────────────────────────┤
│ 기간          2023A        2024A        2025A        추세/coverage            │
│ 매출액          —            —            —          YoY · source            │
│ 영업이익        —            —            —          영업이익률               │
│ 당기순이익      —            —            —          순이익률                 │
│ 자산총계        —            —            —          부채비율 · 유동비율       │
│ EPS             —            —            —          F-score 7/9 · proxy 2   │
├─ 확인된 위험·품질 ───────────────────────────────────────────────────────────┤
│ 최근 공시 위험 · 실적 변동 · 데이터 결측 · 연결/별도 · 연간/분기 기준       │
│ 재무 기준일 2025-12 · 공시접수 2026… · 조회시각 … · currency KRW             │
├──────────────────────────────────────────────────────────────────────────────┤
│ [C] 차트  [S] 매매 시나리오  [W] 관심등록·제거  [A] 평가후보  [Esc] 요약  │
└──────────────────────────────────────────────────────────────────────────────┘
```

`[C] 차트`는 동일 종목분석 evidence의 `bar_set_id`를 사용하는 터미널 빠른 차트를 연다. `[B]`는 같은
`bar_set_id`와 오버레이를 기존 localhost 웹 차트에서 정밀하게 연다.

```text
┌─ CHART 000660 ───── [1D] [5D] [1M] [3M] [1Y] ─── bar_set=bar-71c… LIVE ──┐
│ 204,000 ┤                              ╭─╮        ── 목표1                 │
│ 200,000 ┤                       │ ╭─╮  │█│                                 │
│ 198,000 ┤                 ╭─╮  ░│ │█│  ╰─╯        ▒ 진입구간              │
│ 194,000 ┤          ╭─╮   │█│  │░ ╰─╯             ── 무효화                │
│ 190,000 ┤  ╭─╮    │░│   ╰─╯                                                │
│          07-22   07-24   07-28   07-30       거래량 · 수급 보조패널        │
├──────────────────────────────────────────────────────────────────────────────┤
│ source=canonical KR bars · adjusted=true · gap=0 · scenario=sc-881          │
│ [←/→] 이동  [+/-] 확대  [T] 기간  [V] 거래량  [B] 웹 정밀차트  [Esc] 분석 │
└──────────────────────────────────────────────────────────────────────────────┘
```

지원 시나리오가 없으면 진입·무효화·목표선을 만들지 않는다. 토스 보유 포지션이면 평균매수가와 현재가를
표시할 수 있지만, 대표님이 별도 저장한 thesis·stop·target이 없으면 이를 추정해서 그리지 않는다.

`[S] 매매 시나리오`는 다음처럼 **별도 화면 계약**을 사용한다. 기업의 실적이 좋다는 사실이 진입 신호로
자동 변환되어서는 안 되며, 기본 화면은 `ScenarioMatchSet`의 Research 상태·근거·좌표를 읽는다. P4에서
자동매매가 연결된 뒤에만 별도 execution lane으로 RiskGate·ARM·진입 상태를 함께 투영한다.

```text
┌─ 매매 시나리오 000660 ─────────────────────────────── analysis=an-4c72… ────┐
│ Research SUPPORTED │ 전략 BREAKOUT_RETEST │ 데이터 LIVE │ 자동실행 NOT_ARMED │
├─ 진입 조건 ──────────────────────────┬─ 리스크·무효화 ───────────────────────┤
│ 진입구간 196,500 ~ 198,000           │ 구조 무효 192,500 종가 이탈           │
│ 확인사건 지지 유지 + RVOL 회복        │ RiskGate 미실행(P4) · 계획 1R …         │
│ 목표1 204,000 / 목표2 211,000         │ 현재가 추격 시 R:R 부족                │
├─ 판단 타임라인 ──────────────────────────────────────────────────────────────┤
│ MATCHED → CONFIRMATION 대기 · 미충족 RVOL · evidence revision …             │
├──────────────────────────────────────────────────────────────────────────────┤
│ [A] 평가후보 요청  [T] 전체 타임라인  [Esc] 기업분석으로                    │
└──────────────────────────────────────────────────────────────────────────────┘
```

지원 시나리오가 없으면 가격대를 새로 계산하거나 “매수 가능”을 합성하지 않고 `지원 매매 시나리오 없음`과
마지막 평가 시각만 표시한다. `[A]`는 주문이 아니라 작업 6의 평가후보 요청으로만 연결된다.

현재 데이터 사실과 보강 경계:

- **확인됨:** `trade/observe/providers/kis_fundamentals.py`는 KIS 연간 재무 5종에서 매출액·영업이익·
  당기순이익·자산총계·자본금·ROA·부채비율·유동비율·매출총이익률·EPS를 파싱한다.
- **확인됨:** 현재 KIS 재무는 scan-run 메모리 캐시에서 Piotroski/SUE 태그 생성에 소비되며 종목분석용
  원본·기간별 provenance가 `surface_snapshot.v1`에 영속되지 않는다.
- **확인된 한계:** KIS 값은 as-reported 연간치이고 filing-date PIT 가드가 없다. 영업현금흐름도 없어
  F-score 일부가 영업이익 proxy를 사용한다. proxy와 coverage를 숨기지 않는다.
- **보강:** OpenDART 공식 `company.json`의 기업개황과 `fnlttSinglAcntAll.json`의 연결/별도 재무상태표·
  손익계산서·현금흐름표를 receipt 번호·사업연도·보고서 코드와 함께 캐시한다.
  ([기업개황 개발가이드](https://opendart.fss.or.kr/guide/detail.do?apiGrpCd=DS001&apiId=2019002),
  [단일회사 전체 재무제표 개발가이드](https://opendart.fss.or.kr/guide/detail.do?apiGrpCd=DS003&apiId=2019020))
- 공식 사업보고서에서 검증된 사업부·제품·매출구성 추출이 없으면 회사 설명을 종목명이나 LLM 상식으로
  생성하지 않고 해당 블록을 `UNSUPPORTED`로 표시한다.

### 2.8 워치리스트 화면 예시

등록 사실과 자동매매 상태를 분리한다. 워치리스트 등록만으로 주문·시나리오 승인이 발생하지 않는다.

```text
┌─ 워치리스트 18건 ────────────────────────────────────────────────────────────┐
│ 종목       상태          진입구간 거리   변화                 자동평가        │
│▶000660     WATCHING      +0.6%          거래량 확장           미지정          │
│ 005930     READY_NEAR    +0.2%          지지 재확인           지정됨          │
│ 035420     RISK          -              무효화 가격 접근       중지            │
│ 012450     STALE         -              시세 8분 지연          평가 금지       │
├─ 선택 종목 이력 ─────────────────────────────────────────────────────────────┤
│ 07-28  등록: 반도체 섹터 선도                                                │
│ 07-29  WATCHING: 진입구간 미도달                                             │
│ 07-30  09:18 거래량 확장 · 진입구간 0.6% 접근                               │
├──────────────────────────────────────────────────────────────────────────────┤
│ [Enter] 워치리스트 상세  [D] 종목분석  [E] 메모  [X] 제거요청  [F] 필터    │
└──────────────────────────────────────────────────────────────────────────────┘
```

기업분석과 후보목록에서는 `[W]` 단일 membership toggle이 현재 상태에 따라 관심등록 또는 관심제거만
활성화한다. `[D]`는 항상 전체 종목분석이며 워치리스트 화면의 명시적 제거 요청은 `[X]`를 사용한다.
활성 시나리오가 있는 종목을 제거할 때는 (1) 워치리스트에서만 제거하거나 (2) 별도의 평가취소 요청까지
보낼지를 명확히 나눈다. 제거 자체가 시나리오·포지션을 묵시적으로 취소하거나 청산해서는 안 된다.

### 2.9 자동매매 관제 화면 예시

대표님이 후보를 지정한 뒤 봇이 어디까지 진행했고 왜 멈췄는지를 보여준다. `READY`와 `ENTERED`를 섞지
않고, 모든 거부·만료·재평가 사유를 표시한다. 목록에서도 현재가, 지원 시나리오 수, 대표 시나리오의
계획 진입구간과 현재 거리를 볼 수 있게 하되, 여러 좌표를 한 줄에 뭉개지 않고 `Enter` 자동매매 상세에서
scenario별로 펼친다.

```text
┌─ SHADOW 자동매매 관제 ───────────────────────────────────────────────────────┐
│ 상태      종목    현재가/as-of   시나리오  대표 계획진입(거리)   포지션       │
│▶ENTERED   005930  84,300 09:21   2개       82,000~82,300(+2.4%)  12주 +1.10R │
│ WATCHING  000660 198,500 09:21   3개      196,500~198,000(+0.3%) 없음        │
│ REJECTED  035720  61,200 09:21   0/2      지원 시나리오 없음       없음        │
│ EXPIRED   068270 168,400 09:20   1개       165,000~166,000(만료)   없음        │
├─ 005930 최근 판단 ───────────────────────────────────────────────────────────┤
│ 09:18:02 REQUESTED  operator nomination req-183                             │
│ 09:18:03 WATCHING   scenario sc-881 생성                                    │
│ 09:20:14 READY      retest + volume 확인                                    │
│ 09:20:16 ENTERED    12주 @ 82,100 · originating scenario sc-881             │
├──────────────────────────────────────────────────────────────────────────────┤
│ [Enter] 자동매매 상세  [D] 종목분석  [S] 시나리오  [P] 포지션  [C] 차트     │
└──────────────────────────────────────────────────────────────────────────────┘
```

여기서 `대표 계획진입`은 목록에 표시할 대표 시나리오 한 건의 `entry_band`다. 가격 하나를
“예상 진입가”로 합성하지 않는다. 체결 전에는 계획 진입구간과 현재가의 최근접 경계 거리를 표시하고, 체결
후에는 상세 화면에서 계획 구간과 실제 `actual_avg_entry`를 나란히 표시한다. 현재가는 반드시 `price_as_of`와
health를 함께 가지며 stale이면 거리와 손익 계산을 현재값처럼 표시하지 않는다.

`Enter`로 여는 화면은 종목분석이 아니라 다음 **자동매매 컨텍스트 상세**다. 종목명·현재가·데이터 시각처럼
판단 문맥에 필요한 최소 시장정보는 포함하지만 회사 사업·재무제표·공시 원문을 이 화면에 복제하지 않는다.
그 Research 정보는 `[D] 전체 종목분석`으로 이동해 같은 `evidence_set_id` 기준으로 본다.

```text
┌─ 자동매매 상세 005930 ─ execution_group=eg-551 ─ price 84,300 09:21:04 LIVE ┐
│ [1 시나리오 2] [2 포지션 1] [3 판단이력] [4 근거·데이터]                   │
├─ 시나리오 cohort ────────────────────────────────────────────────────────────┤
│ ★ sc-881 BREAKOUT_RETEST  ENTERED/WINNER                                    │
│   계획진입 82,000~82,300 · 실제평균 82,100 · 현재거리 체결후 +2.68%         │
│   무효화 80,100 · 목표 85,000/88,000 · confirmation 충족 · revision 4      │
│                                                                              │
│   sc-914 SUPPORT_HOLD     SUPPRESSED_BY_WINNER                              │
│   계획진입 81,200~81,700 · 무효화 79,800 · 자동 관리권한 없음               │
├─ 귀속 포지션 ────────────────────────────────────────────────────────────────┤
│ pos-203 · LONG 12주 · originating_scenario=sc-881 · current +1.10R          │
│ LEG1 8주 @82,050 · LEG2 4주 @82,200 · stop 82,300(TP1 lock)                 │
├──────────────────────────────────────────────────────────────────────────────┤
│ [S] 선택 시나리오 단독  [P] 포지션 상세  [D] 전체 종목분석  [C] 차트       │
│ [T] 전체 판단이력       [Esc] AUTO 목록                                    │
└──────────────────────────────────────────────────────────────────────────────┘
```

포지션은 복수 시나리오를 동시에 보유하지 않는다. `originating_scenario_id` 하나만 stop·target·leg·관리의
권위를 가지며, 형제 시나리오는 왜 선택되지 않았는지와 현재 상태를 비교하기 위해 cohort에 함께 표시한다.
형제 시나리오에 `SUPPRESSED_BY_WINNER`, `INVALIDATED`, `EXPIRED`, `REJECTED`를 명시하고 그 좌표를 현재
포지션 관리에 섞지 않는다. 포지션이 없으면 `[2 포지션 0]`에 `NO_POSITION`을 표시하고 planned entry만
보여주며, 지원 시나리오가 없으면 좌표를 합성하지 않는다.

따라서 “포지션이 들고 있는 시나리오”는 **포지션 상세 안의 originating scenario 카드 한 건**으로 항상
표시한다. 카드에는 `scenario_id/revision`, playbook, 계획 `entry_band`, 실제 `actual_avg_entry`, 현재가와
`price_as_of/health`, stop·target·현재 leg·invalidation을 함께 둔다. 같은 종목에서 함께 평가된 다른
시나리오는 포지션이 보유한 것으로 표현하지 않고 `[Enter] 자동매매 상세`의 cohort에서만 형제 상태로
보여준다. `[S]`는 이 originating scenario의 confirmation·invalidation·evidence를 더 깊게 여는 화면이다.

### 2.10 포지션 관리 화면 예시

Desk는 봇 소유 포지션과 토스 수동 포지션을 절대 합치지 않는다. 봇 lane은 관리 엔진의 결정과 실제
Shadow effect를 투영하고, 토스 lane은 조회 snapshot과 비실행 `PositionReview`만 표시한다.

```text
┌─ 포지션 ───────────────────────────── [BOT SHADOW]  TOSS MANUAL ────────────┐
│ 종목      방향  수량   진입가    현재가    현재R   Stop      관리상태          │
│▶005930    LONG  12     82,100    84,300    +1.10R  82,300    TP1_LOCKED       │
│ 000660    LONG   5    197,000   198,500    +0.42R 193,500    HOLD             │
│ 012450    LONG   3    412,000   405,000    -0.48R 398,000    RISK_REVIEW      │
├─ 선택 포지션 ────────────────────────────────────────────────────────────────┤
│ 초기 위험 24,000원 · 현재 잔여 위험 0원 · 실현 +0.55R · 미실현 +0.55R      │
│ Stop 출처 TP1 이후 BE_LOCK · protection revision 17 · owner fence 44        │
│ 최근 판단 HOLD — ADD 검토했으나 portfolio heat 부족으로 거부                │
├──────────────────────────────────────────────────────────────────────────────┤
│ [Enter] 포지션 상세  [T] 거래영화  [M] 관리판단  [D] 종목분석  [S] 원시나리오│
│ [C] 차트  [Esc] 뒤로                                                         │
└──────────────────────────────────────────────────────────────────────────────┘
```

`Enter`로 여는 BOT 포지션 상세는 다음처럼 원 시나리오와 가격 세 종류를 한 화면에서 대조한다. 여기서
가격 세 종류는 `현재가`, 시나리오가 계획한 `entry_band`, 실제 체결 원장의 `actual_avg_entry`이며 서로
대체하거나 하나의 “예상 진입가”로 합치지 않는다.

```text
┌─ 포지션 상세 005930 ─ pos-203 ─────────────────────────── BOT SHADOW ───────┐
│ 현재가 84,300 · 09:21:04 KST · LIVE │ 수량 12주 │ 미실현 +1.10R           │
│ 계획진입 82,000~82,300               │ 실제평균 82,100 │ 현재거리 +2.68%    │
├─ 관리 권위: originating scenario 1건 ──────────────────────────────────────┤
│ sc-881 rev4 · BREAKOUT_RETEST · ENTERED/WINNER                             │
│ LEG1 8주 @82,050 · LEG2 4주 @82,200 · 현재 MANAGING                        │
│ 최초 stop 80,100 · 현재 stop 82,300(TP1 lock) · 목표 85,000/88,000        │
│ 무효화/관리 계약 revision 4 · evidence an-4c72… / bars-8a13…               │
├─ 최근 관리 판단 ────────────────────────────────────────────────────────────┤
│ 10:14:31 TP1 체결 → stop BE_LOCK │ 11:03:42 ADD 거부: portfolio heat       │
├──────────────────────────────────────────────────────────────────────────────┤
│ [S] 원 시나리오 전체  [D] 종목분석  [C] 포지션 차트  [T] 거래영화         │
│ [Esc] 포지션 목록                                                           │
└──────────────────────────────────────────────────────────────────────────────┘
```

이 화면의 scenario 카드는 포지션이 실제로 들고 있는 복수 시나리오 목록이 아니라 **관리 원천 1건**이다.
같은 종목에서 함께 평가됐지만 진입권을 얻지 못한 형제 시나리오는 `[Enter] 자동매매 상세`의 cohort에서만
비교한다. 따라서 포지션 stop·target·추가진입 판단에 형제 시나리오 좌표가 섞이지 않는다.

```text
┌─ 포지션 ───────────────────────────── BOT SHADOW  [TOSS MANUAL] ────────────┐
│ 종목      수량    평균가    현재가    손익률    귀속/상태                     │
│▶000660       5   197,000   198,500    +0.76%   MANUAL_EXTERNAL · SYNC LIVE  │
│ 035420       2   213,000   207,500    -2.58%   UNATTRIBUTED · REVIEW NEEDED │
├─ 비실행 관리 제안 ───────────────────────────────────────────────────────────┤
│ 판단 REVIEW · 근거: thesis/stop/목표 미등록 · 분석 evidence an-4c72…        │
│ 토스 보유 snapshot 09:20:58 · 가격 snapshot 09:21:04 · 차이 6초             │
├──────────────────────────────────────────────────────────────────────────────┤
│ [Enter] 포지션 상세  [D] 종목분석  [C] 차트  [M] thesis 메모  [R] 관리제안 │
└──────────────────────────────────────────────────────────────────────────────┘
```

토스 lane의 `HOLD/REDUCE/EXIT/REVIEW`는 대표님이 토스에서 직접 판단·실행하기 위한 제안일 뿐 주문
명령이 아니다. 보유종목 API는 현재 합산 보유량·평균매수가를 제공하지만 매수 당시 thesis와 전략 귀속을
제공하지 않으므로, 로컬 주석이 없으면 현재 R이나 전략 stop을 합성하지 않고 `UNATTRIBUTED`로 둔다.

### 2.11 거래 복기·거래 영화 화면 예시

한 거래의 Detector부터 종료까지를 시간순으로 재생하고 각 단계에서 사용한 근거를 펼쳐본다.

```text
┌─ TRADE MOVIE 005930 / trade-20260730-018 ───────────── 최종 +1.84R ─────────┐
│ 09:02:11  후보 발화        BREAKOUT_RETEST · score 86.2                    │
│ 09:03:04  시나리오 생성    entry 82,000~82,300 · stop 80,100               │
│ 09:07:18  READY             retest 확인 · volume 1.7x                       │
│ 09:07:19  Risk 승인         1R 24,000원 · heat 1.8/5.0R                     │
│ 09:07:20  Shadow 체결       12주 @ 82,100 · 비용 164원                      │
│ 10:14:31  TP1              6주 감축 · stop BE 이동                          │
│ 11:03:42  ADD 검토          거부: portfolio heat 부족                        │
│ 14:48:05  EXIT             trailing stop · 최종 +1.84R                     │
├──────────────────────────────────────────────────────────────────────────────┤
│ 선택 단계: ADD 검토                                                         │
│ 선택 행동 HOLD · 대안 ADD · 거부 근거 heat 4.8R + requested 0.7R > 5.0R    │
│ evidence frame=… decision=… effect=… outcome=…                              │
└──────────────────────────────────────────────────────────────────────────────┘
```

### 2.12 LAB Replay·백테스트 화면 예시

전략 파일만 따로 흉내 내지 않고 전략·시나리오·리스크·포지션관리 manifest를 하나의 실험으로 실행한다.

```text
┌─ STOCK LAB ──────────────────────────────────────────────────────────────────┐
│ Experiment  exp-20260730-A         상태 FINISHED        증거등급 DIAGNOSTIC  │
│ 전략        BREAKOUT_RETEST        기간 2024-01-01 ~ 2026-06-30             │
│ 관리정책    TP1_BE_TRAIL           비용모델 KR_DEFAULT_v3                   │
├─ 데이터 검사 ──────────────────────┬─ 결과 ──────────────────────────────────┤
│ 일봉       ✓ 612 sessions          │ 거래 184 · 승률 48.9%                  │
│ 분봉       ✓ 391 sessions          │ PF 1.42 · 순손익 +36.8R                │
│ 수급       △ coverage 73%          │ MDD -8.4R · 연속손실 7                 │
│ 뉴스       ✗ replay unsupported    │ 평균 +0.20R · 비용 -6.1R               │
├─ 관리 반사실 ────────────────────────────────────────────────────────────────┤
│ 실제정책 +36.8R │ TP1 지연 +40.2R │ trailing 없음 +27.4R │ ADD 허용 +18.1R  │
├──────────────────────────────────────────────────────────────────────────────┤
│ [N] 새 실험  [Enter] 거래목록  [C] 비교  [E] 결과 내보내기                  │
└──────────────────────────────────────────────────────────────────────────────┘
```

### 2.13 시스템 관제 화면 예시

시작·종료·재시작은 TUI가 직접 PID를 죽이는 방식이 아니라 요청·receipt 계약을 통해 감독 계층이 수행한다.

```text
┌─ SYSTEM CONTROL ──────────────────────────────────────────────────────────────┐
│ Runtime   RUNNING  pid=42118  boot=4f72  mode=SHADOW  uptime=03:18:42        │
│ Identity  code=81ac… config=92bf… schema=17 dependency=118e… roster=71d0…   │
├─ 구성요소 ─────────────────────────┬─ 상태·진행 증명 ────────────────────────┤
│ Observe       HEALTHY              │ watermark 09:21:17 · backlog 0          │
│ Scenario      HEALTHY              │ revision 991 · pending 7                │
│ Shadow        HEALTHY              │ last effect 09:20:44 · unknown 0        │
│ Storage       HEALTHY              │ WAL 18MB · checkpoint 09:15             │
│ Watchdog      ARMED                │ restart 0/5 · last proof 09:21:15       │
├─ 제어 ───────────────────────────────────────────────────────────────────────┤
│ [S] 시작  [X] 정상 종료  [R] 통제된 재시작  [V] health 검증  [L] 로그 상세 │
│ 최근 요청 req-992 RESTART -> APPLIED -> VERIFIED 09:03:12                  │
└──────────────────────────────────────────────────────────────────────────────┘
```

### 2.14 요청 기반 AI 브리핑 화면 예시

AI 화면은 상시 호출하지 않는다. 현재 선택한 화면과 시간 범위를 대표님이 지정했을 때만 검증된 snapshot을
요약한다.

```text
┌─ AI BRIEFING ────────────────────────────────────────────────────────────────┐
│ 입력 범위  [현재 시장] [선택 종목] [보유 포지션] [오늘 전체]                │
│ 모델 상태  LOCAL OFFLINE · 결정론적 브리핑 사용 가능                        │
├──────────────────────────────────────────────────────────────────────────────┤
│ 요청 예시: "오늘 반도체 후보 중 추격 위험이 낮은 종목과 근거만 요약해줘"   │
│                                                                              │
│ 답변은 생성되면 각 문장 뒤에 [market.rev391], [candidate.000660.an4c72]      │
│ 같은 내부 증거 링크를 표시합니다. AI 설명은 자동매매 판단에 입력되지 않습니다.│
├──────────────────────────────────────────────────────────────────────────────┤
│ [Enter] 브리핑 요청  [H] 이전 요청  [Esc] 뒤로                              │
└──────────────────────────────────────────────────────────────────────────────┘
```

### 2.15 핵심 사용자 이동 흐름

```text
시작 화면
  ├─ 관제만 열기 ───────────────────────────────┐
  ├─ Shadow 시작 요청 -> receipt 확인 ──────────┤
  └─ LAB 바로가기                               │
                                                v
홈 관제센터 -> 시장 브리핑 -> 후보 탐색/전 종목 검색 -> 기업분석(개요·재무·공시)
                                                   ├─ [C] 동일 evidence 차트
                                                   ├─ [S] 매매 시나리오 열기
                                                   ├─ 워치리스트 등록·제거
                                                   └─ Shadow 평가 후보 지정
                                                |
                                                v
자동매매 관제 -> 포지션 관리 -> 거래 영화 -> LAB 비교
                    └─ TOSS MANUAL -> 종목분석 -> 비실행 관리 제안 -> 토스 앱에서 수동 실행
                                                |
                                                v
                                       학습 제안은 별도 검증 후 반영
```

### 2.16 공통 UI 상태·명령 계약

화면은 성공 상태만 설계하지 않는다. 같은 필드는 다음 상태를 공통 컴포넌트로 표현한다.

| 상태 | 표시 계약 | 허용 동작 |
|---|---|---|
| `LOADING` | 마지막 검증 snapshot의 기준 시각 + 새로고침 진행 표시 | 조회·취소 |
| `EMPTY` | `blank_reason`으로 정상 0건 사유 표시 | 탐색·새로고침 |
| `PARTIAL` | 실패 섹션명·마지막 정상 시각·원인 코드; 정상 섹션은 유지 | 실패 섹션 재조회 |
| `STALE` | 경과시간·원천 시각·stale 임계 표시 | 읽기만; 평가 요청 차단 |
| `BROKEN` | 손상 경로를 노출하지 않는 오류 ID·복구 안내 | 읽기/쓰기 차단 |
| `OFFLINE` | producer·watchdog 관측 부재와 마지막 증거 | 읽기 전용 |
| `UNSUPPORTED` | provider/capability 미지원 명시 | 대체 경로가 있을 때만 안내 |
| `PERMISSION_DENIED` | 요구 권한과 현재 capability의 차이 | 재시도 금지 |

명령 오버레이는 `request_id`, action, actor, created_at, `PENDING/APPLIED/REJECTED/DROPPED/UNKNOWN`,
terminal reason, 처리 시각을 표시한다. 타임아웃은 성공으로 바꾸지 않고 `UNKNOWN`으로 남기며 자동 재제출하지
않는다. 재시작 뒤에도 같은 request ID의 receipt를 다시 읽고, receipt 없이 marker만 사라진 경우는
`UNKNOWN`으로 표시한다.

접근성·인지부하 규칙:

- 색상 외에 텍스트·아이콘·원인 코드를 함께 사용하고 `NO_COLOR`에서도 판독 가능해야 한다.
- 위험·통제 action은 동일 위치의 확인 오버레이와 명시적 action 명칭을 사용한다.
- 숫자·통화·R·퍼센트는 단위와 부호를 고정하고, 정렬 기준과 활성 필터를 항상 헤더에 표시한다.
- 전역 안전 배너는 `mode`, `kill`, `entry_paused`, order capability, snapshot as-of를 고정 노출한다.
- 전체 화면을 하나의 `LIVE`로 위장하지 않고 섹션별 freshness를 보존한다.

### 2.17 사람과 봇의 단일 종목 데이터 계약

“같은 데이터를 본다”는 요구를 UI snapshot 공유로 잘못 구현하지 않는다. 생산자 계층이 만든 다음 정본과
revision을 사람용·봇용 소비자가 함께 참조한다.

```text
KIS/DART/news/flow/bar producers
              |
              v
InstrumentEvidence { evidence_set_id, symbol, market, PIT cutoff,
                     bars revision, fundamentals revision, disclosure revision,
                     source/as-of/health/gaps }
              |
      +-------+------------------+
      v                          v
BotFeatureFrame              InstrumentWorkspace
Scenario/RiskGate            회사·재무·차트·뉴스·공시
      |                          |
      +------- decision ---------+
              evidence refs
```

- `InstrumentWorkspace`는 정본 데이터를 복제 소유하지 않고 identity와 타입화된 projection만 갖는다.
- 자동 판단은 사용한 `evidence_set_id`, `bar_set_id`, `fundamentals_revision`, PIT cutoff를 영속한다.
  Desk의 “왜 이런 판단인가”는 그 identity를 역참조하며 최신값으로 과거 판단을 다시 꾸미지 않는다.
- 사람 화면에는 상세 원자료와 설명을 더 많이 보여줄 수 있고 봇에는 검증된 feature subset만 줄 수 있다.
  **표현 범위는 달라도 원천 revision은 같아야 한다.**
- 현재 `dashboard/stock_chart_reader.py`의 독립 pykrx fetch와 자동매매 시세봉은 같은 정본이 아니다.
  기존 웹 UI는 재사용하되 이 reader는 공통 `ChartSeries` 소비자로 전환하고, 전환 전에는
  `VISUAL_REFERENCE_ONLY`와 source 차이를 표시한다.

### 2.18 차트 구현 선택과 상호작용

외부 구현 조사를 통해 Python TUI에서 두 방식이 실제 사용됨을 확인했다. `finterm`은 Textual 위젯에서
Rich/Unicode 캔들을 직접 그리고, `stocksTUI`는 `textual-plotext`의 `PlotextPlot`으로 기간별 가격 차트를
그린다. Plotext 자체는 terminal candlestick·line·bar·datetime plot을 지원한다.

- **선택:** 현행 curses + Rich 셸은 유지한다. 작업 3의 짧은 spike에서 Plotext를 bounded string으로
  렌더할 때 resize·한글 폭·NO_COLOR·flicker 기준을 통과하면 채택하고, 실패하면 테스트 가능한 순수
  Rich/Unicode renderer를 사용한다. 차트 하나 때문에 전체 TUI를 Textual로 마이그레이션하지 않는다.
- **빠른 차트 `[C]`:** 44칸에서는 종가 line, 70칸 이상에서는 OHLC candlestick, 110칸 이상에서는
  거래량 보조패널을 사용한다. 좌우 이동·확대/축소·기간 전환은 데이터를 다시 계산하지 않고 선택한
  `ChartSeries` window만 바꾼다.
- **정밀 차트 `[B]`:** 기존 localhost dashboard와 `lightweight-charts`를 재사용한다. symbol만 넘기는
  새 독립 조회가 아니라 `bar_set_id`와 scenario/position overlay identity가 일치하는 URL/state를 연다.
- 가격봉에는 `interval`, `adjusted`, timezone, session, source, as-of, gap count를 필수로 두며 지원하지
  않는 기간 버튼은 숨기지 말고 `UNSUPPORTED`로 비활성화한다.
- 시나리오 진입구간·무효화·목표, 봇 체결·청산, 토스 평균매수가는 각 소유 원장의 overlay다. 없는 값을
  기술적 분석으로 즉석 생성하지 않는다.

참고 구현: [Plotext](https://github.com/piccolomo/plotext),
[textual-plotext](https://github.com/Textualize/textual-plotext),
[finterm chart](https://github.com/sahmadzai/finterm/blob/main/src/widgets/chart.py),
[stocksTUI chart](https://github.com/andriy-git/stockstui/blob/main/stockstui/ui/widgets/history_chart.py).

### 2.19 토스 수동포지션 동기화 경계

2026-07-30 공식 OpenAPI v1.2.5 기준 `GET /api/v1/accounts`와 `GET /api/v1/holdings`로 계좌와 국내·해외
통합 보유종목을 조회할 수 있다. holdings에는 symbol, marketCountry, currency, quantity, lastPrice,
averagePurchasePrice, 평가금액, 손익, 일간손익, 비용 정보가 있다. `GET /api/v1/candles`는 `1m`·`1d`,
adjusted flag와 pagination을 제공한다. 공식 overview의 현재 제공 방식은 REST이며, 마케팅 안내의 WebSocket
표현만 보고 실시간 socket 배선을 계획하지 않는다. ACCOUNT 기본 제한은 초당 1회, ASSET은 초당 5회,
MARKET_DATA_CHART는 초당 5회이고 실제 응답의 rate-limit header를 우선한다.

그러나 OAuth2 Client Credentials의 scope가 비어 있고 동일 bearer token·계좌 header로 주문 API도
접근한다. 따라서 토스 API는 **구조적으로 read-only credential이 아니다.** 다음 방어가 승인되기 전에는
연결하지 않는다.

```text
Toss Open API credential
        |
        v
isolated toss_position_sync process
  - GET-only HTTP transport
  - allowlist: /accounts, /holdings
  - account number redaction/hash
  - rate-limit/backoff/allowed-IP handling
        |
        v atomic external_broker_snapshot.v1
        |
        +--> Desk TOSS MANUAL lane
        +--> advisory-only PositionReview
        X--> order client / bot-owned Position / RiskGate execution
```

- Desk·Discord·주문 runner 환경에는 토스 자격증명을 주입하지 않고 snapshot 파일만 읽힌다.
- 구현된 one-shot producer는 전용 `0600` env·salt의 허용 키만 읽고, 성공·실패 모두 redacted attempt receipt를
  남긴다. Surface 갱신은 별도 credential-free one-shot이 snapshot과 로컬 annotation만 다시 투영한다.
- HTTP transport는 non-GET과 allowlist 밖 path를 코드 수준에서 거부하고 경계 테스트로 고정한다.
- 모든 토스 보유분은 `MANUAL_EXTERNAL/ADVISORY_ONLY`이며 기존 `declared_external`·
  `quarantine_external` 안전 의미를 확장한다. 자동매매가 채택·증량·감축·청산하지 않는다.
- sync diff는 `NEW/INCREASED/REDUCED/CLOSED/AVG_PRICE_CHANGED`로 receipt에 남긴다. staleness나 계좌
  불일치가 있으면 기존 snapshot을 LIVE로 위장하지 않고 관리 제안을 차단한다.
- 동일 symbol에 봇 포지션과 토스 포지션이 동시에 있어도 별도 position ID·수량·손익·소유권을 유지한다.
- 토스 공식 rate limit과 `X-RateLimit-*`, `429 Retry-After`, 등록 IP의 `403`을 구현·fixture로 검증한다.

공식 근거: [토스증권 Open API 안내](https://corp.tossinvest.com/ko/open-api),
[공식 개요](https://openapi.tossinvest.com/openapi-docs/overview.md),
[공식 OpenAPI schema](https://openapi.tossinvest.com/openapi-docs/latest/openapi.json).

### 2.20 한글 중심 UI 재설계안 — 현재 시각 권위·구현 전 검수 대상

> **권위 경계:** 2.1~2.19의 9개 영문 페이지·숫자키 구조는 현재 코드의 기능·데이터 계약을 설명하는
> 역사적 임시안이다. 최종 UI 구현자는 이를 새 정보구조로 사용하지 않는다. 2.20만 최종 시각 권위이며,
> D-061 화면 수정은 최종 UI 승인이 아니다.
> 2.20 안에서 넓은 설명용 화면과 `2.20.15-A/B` 골든이 충돌하면 **2.20.3 폐쇄형 사전과
> 2.20.15-A/B 골든이 우선**한다. 설명용 화면도 이 규칙에 맞아야 하며 다른 상태어나 안전 의미를 만들 수 없다.
> 2.20.5~2.20.13의 넓은 화면은 정보 배치 설명용이며 구현 골든이 아니다. 포커스·문자 폭·안전 크롬의
> 규범은 2.20.15-A/B와 2.20.3만 소유한다.

#### 2.20.1 문제 정의

현행 화면은 기능 계약을 구현했지만 사용자 경험은 다음 이유로 운영 프로그램보다 내부 상태 덤프에 가깝다.

- `HOME/AUTO/LAB/AI`, `OBSERVED/MANUAL_EXTERNAL` 같은 코드명을 기본 화면에 그대로 노출한다.
- 내부 모듈 9개를 전역 페이지 9개로 승격해 부가기능과 핵심 업무의 우선순위가 같다.
- 좌우 방향키가 페이지를 원형 순환해 명확한 위치감과 업무 흐름을 주지 못한다.
- 하단에 모든 단축키를 한꺼번에 나열해 지금 필요한 행동보다 키 암기가 먼저다.
- 데이터가 0건인 화면은 이유와 다음 행동보다 빈 공간이 더 크게 보인다.

재설계 목적은 색이나 테두리를 더하는 것이 아니라 **대표님이 지금 무엇을 판단하고 다음에 무엇을 할지**가
먼저 읽히는 개인 주식 워크스테이션을 만드는 것이다.

#### 2.20.2 전역 정보구조

```text
오늘
  ├─ 현재 브리핑·경고·우선 작업
  ├─ 장전/장중/장마감 브리핑 이력
  ├─ 새 후보·관심종목 변화
  ├─ 매매계획·포지션 경고
  └─ 자동매매·데이터 상태

시장·후보
  ├─ 오늘 브리핑의 한 줄 시장띠 → 오늘/브리핑 이력
  ├─ 스캔 후보
  └─ 종목 검색 → 종목 워크스페이스

관심종목 → 선택 종목 워크스페이스
매매계획 → 조건 감시/충족/제외/종료 → 선택 계획 상세
포지션 → 모의 자동매매/토스 직접매매 → 선택 포지션 상세·복기
시스템 → 자동매매 의도·엔진 관측·주문 능력·데이터 건강·기술 정보
── 보조 ──
도구 → 실험실/설명 도우미
```

전역 메뉴는 6개뿐이다. 종목분석은 독립 전역 페이지가 아니라 어떤 목록에서도 동일 종목을 선택해 여는
워크스페이스다. 시나리오·포지션 상세도 같은 문맥을 유지한다. 실험실과 설명 도우미는 일상 판단의 핵심
경로가 아니므로 6개 메뉴와 같은 시각 계층에 두지 않는다. **오늘이 브리핑의 유일한 소유자**다.
`시장·후보`는 한 줄 시장띠와 후보 원장만 소유하고 전체 브리핑·이력은 오늘로 deep-link한다.

#### 2.20.3 사용자 문구 사전 — 도메인 분리·폐쇄형 상태어

기본 화면은 왼쪽 사용자 문구만 표시한다. 내부 코드는 `기술 정보` 또는 `근거 보기`에서만 확인한다.

| 기본 표시 | 내부 코드 | 사용자에게 전달할 의미 |
|---|---|---|
| 모의운영 | `SHADOW` | 실제 주문 없이 판단·체결을 모의 기록 |
| 자동매매 중지됨 | `STOPPED` | 운영자가 의도적으로 엔진을 중지 |
| 엔진 관측 정상 · 중지 확인 | `OBSERVED` + `STOPPED` | 관측 경로가 정상이고 프로세스 중지를 확인 |
| 엔진 실행 확인 | `RUNNING` + `OBSERVED` | 프로세스 실행을 실제 관측; 관측 나이 병기 |
| 엔진 상태 확인 불가 | `UNKNOWN/OFFLINE` | 프로세스를 관측하지 못함; 중지로 추정 금지 |
| 엔진 복구 중 | `RECOVERING` | 복구 절차 진행 중 |
| 주문 잠김 | `DISABLED/LOCKED` | 주문 실행 불가 |
| 주문 능력 불명 | `UNKNOWN` | 능력을 확인하지 못해 실행 판단 차단 |
| 주문 가능 · Desk 비주문 | `ENABLED` | 외부 실행기는 가능하지만 Desk는 주문하지 않음 |
| 신규진입 중지 | `ENTRY_PAUSED` | 신규진입만 차단; 기존 포지션 관리는 별도 |
| 긴급중지 정상 | `kill=false` | 긴급중지가 발화하지 않음; 다른 주문 차단과는 별개 |
| 긴급중지 발화 | `kill=true` | 모든 신규 주문·effect를 차단; 해제는 별도 승인 작업 |
| 기준시각 내 (3분 전) | `LIVE` | freshness 범위 안; 경과시간 필수 |
| 갱신 필요 | `STALE` | 마지막 정상값은 있으나 현재 판단에는 오래됨 |
| 일부 데이터 부족 | `PARTIAL` | 정상 섹션과 누락 섹션이 함께 존재 |
| 데이터 오류 | `BROKEN` | 손상 또는 파싱 실패로 판단 차단 |
| 데이터 연결 끊김 | `OFFLINE` | 데이터 생산자에 연결할 수 없음 |
| 지원하지 않는 데이터 | `UNSUPPORTED` | 해당 공급원이 제공하지 않는 기능 |
| 원장 기준 확인 | `OBSERVED` | 영속 원장에서 상태를 읽음; 관측 나이 병기 |
| 항목 없음 | `EMPTY` | 오류가 아닌 검증된 0건 |
| 조건 감시 중 | `WATCHING` | 진입 전 확인 조건 대기 |
| 진입 조건 충족 | `READY` | Research 조건 충족, 주문 실행과는 별개 |
| 보유 중 | `ENTERED` | 해당 원 시나리오로 포지션 생성 |
| 제외됨 | `REJECTED` | 조건·근거 부족으로 평가 제외 |
| 유효기간 종료 | `EXPIRED` | 계획 유효시간 경과 |
| 토스 직접매매 | `MANUAL_EXTERNAL` | 대표님이 토스에서 직접 보유·실행 |
| 모의 자동매매 | `BOT_SHADOW` | 봇의 Shadow 소유 포지션 |
| 매매근거 미등록 | `UNATTRIBUTED` | thesis/stop/target을 확인할 수 없음 |
| 판단 지원 전용 | `ADVISORY_ONLY` | 주문 능력 없이 조회·검토만 제공 |

번역은 단순 치환이 아니다. 기본 화면에는 `schema_version`, `revision`, `request_id`, `evidence_set_id`를
나열하지 않고 `근거 기준시각 내(3분 전)/일부 부족/오류`처럼 판단 가능한 요약만 둔다. 정확한 ID는 상세의 `근거 보기`에서
원문 그대로 제공한다.

목록의 `상태` 열에는 아래 폐쇄형 값만 허용하고 자유문은 `이유/변화/메모` 열에만 둔다.

| 화면 | 허용 상태 |
|---|---|
| 시장·후보 | `새 후보`, `분석 필요`, `계획 평가됨`, `제외됨` |
| 관심종목 | `관찰 중`, `계획 있음`, `근거 갱신 필요`, `위험 확인 필요` |
| 매매계획 | `조건 감시 중`, `진입 조건 충족`, `보유 중`, `제외됨`, `유효기간 종료` |
| 포지션 | `보유 중`, `축소 검토`, `청산 검토`, `매매근거 미등록`, `동기화 확인 필요` |

`추격 주의`, `자세히 검토`, `진입구간 접근`, `재검토 필요`, `관리 중`은 상태가 아니라 이유 또는 판단 문장이다.
좁은 헤더에서만 `자동매매 중지됨→의도:중지`, `엔진 관측 정상·중지 확인→관측:중지확인`,
`엔진 실행 확인→관측:실행확인`, `엔진 상태 확인 불가→관측:불명`, `주문 잠김→주문:잠김`,
`신규진입 중지→진입:중지`, `긴급중지 정상→긴급:정상`, `기준시각 내→기준내` 약어를 허용한다.
축 자체를 생략하거나 `OBSERVED`와 `RUNNING`을 한 문구로 합치거나 다른 약어를 만들지 않는다.

#### 2.20.4 공통 데스크 골격

전역 이동은 좌우 순환이 아니라 왼쪽 메뉴에서 `↑/↓`로 선택하고 `Enter`로 연다. 초기 포커스는 `오늘`
본문의 첫 우선 작업이다. 목록의 `↑/↓`는 메뉴와 본문 중 현재 포커스에만 적용한다. `Tab`은 메뉴와 본문
포커스를 전환하고 제목의 `포커스: 메뉴|본문|상세`와 선택 행 `▶`를 색 없이 표시한다.

```text
┌─ STOCK DESK ────────────────────────────────────────────────────────────────┐
│ 모의|의도:중지|관측:불명|주문:잠김                                      │
│ 진입:중지|긴급:정상|데이터:[지연]12분                                  │
│ 위치: 오늘 · 포커스: 본문 · 선택: 우선 작업 1                           │
├──────────────┬──────────────────────────────────────────────────────────────┤
│ ● 오늘       │ 오늘의 판단                                                  │
│   시장·후보  │                                                              │
│   관심종목   │                 선택 화면 본문                               │
│   매매계획   │                                                              │
│   포지션     │                                                              │
│   시스템     │                                                              │
│              │                                                              │
│ ── 보조 ──   │                                                              │
│   도구       │                                                              │
├──────────────┴──────────────────────────────────────────────────────────────┤
│ 메뉴 이동 ↑↓ · 열기 Enter · 화면 안 이동 Tab · 뒤로 Esc · 새로고침 R    │
└─────────────────────────────────────────────────────────────────────────────┘
```

상태 색은 보조 수단이다. `[없음]/[지연]/[일부]/[오류]/[끊김]/[미지원]`, 경과시간과 다음 행동을 항상 텍스트로 함께 표시한다.
화면 하단에는 현재 문맥에서 가능한 행동 3~5개만 한글로 노출하고 전체 단축키는 도움말에서 본다.

#### 2.20.5 화면 1 — 오늘

```text
┌─ STOCK DESK ─ 모의운영 · 중지 · 엔진 확인 · 주문 잠김 · [기준내]1분 ┐
├──────────────┬──────────────────────────────────────────────────────────────┤
│ ● 오늘       │ 오늘의 판단 · 포커스: 본문                                  │
│   시장·후보  │ ┌─ 시장 [기준내]09:18 ────┬─ 계좌·위험 [기준내]09:20 ───┐│
│   관심종목   │ │ 선택적 위험선호           │ 모의 1건 · 토스 0건           ││
│   매매계획   │ │ 반도체 강세 · 바이오 약세 │ 오늘 실현손익 +128,400원      ││
│   포지션     │ │ 다음 일정 15:30 CPI       │ 현재 위험 2.4R / 한도 5.0R   ││
│   시스템     │ └───────────────────────────┴──────────────────────────────┘│
│              │ ┌─ 지금 볼 것 ─────────────────────────────────────────────┐│
│ ── 보조 ──   │ │▶1. 000660 계획 검토 · 거래량 확인 대기                    ││
│              │ │ 2. 005930 신규 시나리오 2개 · 하나는 조건 감시 중       ││
│              │ │ 3. 장중 브리핑 미생성 · 최신 시장 확인 필요             ││
│              │ └──────────────────────────────────────────────────────────┘│
├──────────────┴──────────────────────────────────────────────────────────────┤
│ 브리핑 열기 · 후보 보기 · 매매계획 보기 · 포지션 보기                     │
└─────────────────────────────────────────────────────────────────────────────┘
```

오늘 화면은 raw 로그와 ID를 보여주지 않는다. `지금 볼 것`은 선택 목록이며 `Enter`로 해당 후보·계획·포지션·
브리핑 이력을 연다. 숫자 1~3은 이 목록에 포커스가 있을 때만 동작하며 전역 이동에는 쓰지 않는다.
시장·계좌·위험 카드마다 독립 health와 기준시각을 표시한다. `[지연]/[일부]`일 때 정밀 손익·R 숫자는
`판단 보류 · 마지막 정상값은 상세에서 확인`으로 바꾸며 정상값처럼 표시하지 않는다.

#### 2.20.6 화면 2 — 시장·후보

```text
┌─ 시장·후보 ────────────────────────────────────────────────────────────────┐
│ 모의 · 엔진 확인 · 주문 잠김 · [일부] 스캔09:18 · 후보95                 │
├──────────────┬──────────────────────────────────────────────────────────────┤
│   오늘       │ 시장띠: 선택적 위험선호 · 전체 보기 → 오늘 브리핑            │
│ ● 시장·후보  │                                                              │
│   관심종목   │                                                              │
│   매매계획   ├──────────────────────────────────────────────────────────────┤
│   포지션     │ 순위  종목             관찰 이유              상태          │
│   시스템     │  1   000660 SK하이닉스  거래량 확장·업종 선도  분석 필요    │
│              │  2   005930 삼성전자    돌파 후 지지 확인 대기  계획 평가됨  │
│ ── 보조 ──   │  3   012450 한화에어로   변동성 과열             제외됨      │
│              │ 선택: 000660 · 현재가 198,500 · 근거 [기준내]2분 · 계획 2개│
├──────────────┴──────────────────────────────────────────────────────────────┤
│ 종목 요약 열기 · 전체 종목분석 · 관심등록 · 매매계획 보기 · 검색          │
└─────────────────────────────────────────────────────────────────────────────┘
```

이 화면의 시장 문장은 오늘 브리핑으로 가는 한 줄 시장띠이며 전체 브리핑을 중복 보관하지 않는다.
`BREAKOUT_WAIT`, `WATCHLIST_SEED`, `producer_order`는 기본 행에서 보이지 않는다. 대신 `돌파 후 지지 확인
대기`, `관심종목에서 편입`, `스캔 순위`처럼 의미를 풀어 쓴다. 원문 playbook과 candidate provenance는
`근거 보기`에 보존한다.

검증된 0건 화면:

```text
│ 후보가 없습니다                                                            │
│ 마지막 스캔은 정상 완료됐지만 조건을 충족한 종목이 0개입니다.              │
│ 다음 행동: 필터 초기화 · 스캔 근거 보기 · 새 스캔 완료 후 새로고침         │
```

#### 2.20.7 화면 3 — 관심종목

```text
┌─ 관심종목 ─ 모의 · 엔진 확인 · 주문 잠김 · [지연]8분 · 18개 ────────────┐
│ 보기: 전체 · 진입 접근 2 · 근거 갱신 필요 3 · 위험 1                       │
├──────────────┬──────────────────────────────────────────────────────────────┤
│   오늘       │ 종목             현재 상태           최근 변화              │
│   시장·후보  │ 000660 SK하이닉스 관찰 중            거래량 증가            │
│ ● 관심종목   │ 005930 삼성전자   계획 있음            지지 재확인            │
│   매매계획   │ 035420 NAVER      위험 확인 필요       무효화 가격 접근       │
│   포지션     │ 012450 한화에어로 근거 갱신 필요      시세 8분 지연          │
│   시스템     ├──────────────────────────────────────────────────────────────┤
│              │ 선택 종목 메모                                               │
│ ── 보조 ──   │ “반도체 업종 선도 유지 시 눌림 확인” · 등록 07/28            │
│              │ 관련 계획 2개 · 포지션 없음 · 최근 분석 09:12               │
├──────────────┴──────────────────────────────────────────────────────────────┤
│ 종목분석 열기 · 메모 수정 · 매매계획 보기 · 관심종목에서 제거             │
└─────────────────────────────────────────────────────────────────────────────┘
```

관심종목 제거는 `관심 목록에서만 제거`와 `평가 요청도 취소`를 확인창에서 분리한다. 제거가 포지션 청산이나
시나리오 무효화를 뜻하지 않는다.
`진입 접근/근거 갱신 필요/위험`은 상태 열 값이 아니라 폐쇄형 상태를 묶은 필터 이름이다.

```text
┌─ 관심종목 제거 확인 ──────────────────────────────────────────┐
│ 000660을 관심 목록에서만 제거합니다. 포지션·계획은 유지됩니다. │
│ [제거]  [평가 요청도 취소]  [취소]                            │
└───────────────────────────────────────────────────────────────┘
```

#### 2.20.8 화면 4 — 매매계획

```text
┌─ 매매계획 ─ 모의 · 엔진 확인 · 주문 잠김 · [기준내]3분 ─────────────────┐
│ 조건 감시 4 · 진입 조건 충족 1 · 보유 중 1 · 제외 3 · 종료 2             │
├──────────────┬──────────────────────────────────────────────────────────────┤
│   오늘       │ 상태             종목       현재가       대표 계획           │
│   시장·후보  │ 보유 중          005930     84,300       돌파 후 눌림        │
│   관심종목   │ 조건 감시 중     000660    198,500       지지 확인 대기      │
│ ● 매매계획   │ 제외됨           035720     61,200       거래량 확인 실패    │
│   포지션     │ 유효기간 종료    068270    168,400       계획 만료           │
│   시스템     ├──────────────────────────────────────────────────────────────┤
│              │ 000660 계획 요약                                             │
│ ── 보조 ──   │ 진입구간 196,500~198,000 · 현재 +0.3% · 시나리오 3개        │
│              │ 충족: 지지 유지 · 대기: 거래량 회복 · 무효: 192,500 이탈   │
├──────────────┴──────────────────────────────────────────────────────────────┤
│ 계획 상세 · 종목분석 · 차트 · 평가 제외 · 승인 범위 검토                  │
└─────────────────────────────────────────────────────────────────────────────┘
```

화면 제목은 `AUTO`가 아니라 `매매계획`이다. `READY`를 “매수 가능”으로 번역하지 않고 `진입 조건 충족`으로
표시하며, 실제 신규진입 허용 여부는 상단의 별도 승인 상태로 보여준다.

#### 2.20.9 화면 5 — 포지션

```text
┌─ 포지션 ─ 모의 · 엔진 확인 · 주문 잠김 · [기준내]1분 ──────────────────┐
│ lane: 모의[기준내]09:20 · 토스[기준내]09:20                             │
├──────────────┬──────────────────────────────────────────────────────────────┤
│   오늘       │ 보유주체       종목       수량   평균가   현재가   상태      │
│   시장·후보  │ 모의 자동매매  005930      12   82,100   84,300  보유 중    │
│   관심종목   │                                                              │
│   매매계획   │ 토스 직접매매 포지션이 없습니다.                            │
│ ● 포지션     │ 마지막 동기화 09:20:58 · 계좌 조회 정상 · 보유 0개          │
│   시스템     ├──────────────────────────────────────────────────────────────┤
│              │ 005930 현재 판단                                             │
│ ── 보조 ──   │ 모의[기준내]09:20 · +1.10R · 손절 82,300 · 최근 유지       │
│              │ 계획진입 82,000~82,300 / 실제평균 82,100                    │
├──────────────┴──────────────────────────────────────────────────────────────┤
│ 포지션 상세 · 원 시나리오 · 종목분석 · 차트 · 거래 복기                  │
└─────────────────────────────────────────────────────────────────────────────┘
```

토스가 0건을 반환하면 빈 화면이 아니라 계좌 조회 정상, 마지막 동기화 시각, 보유 0개를 명시한다. 봇과 토스의
동일 종목은 서로 다른 행과 보유주체로 유지한다.
각 lane이 `[지연]/[일부]/[오류]/[끊김]`이면 그 lane의 손익·R 숫자를 `손익·R 판단 보류`로 대체한다.

#### 2.20.10 화면 6 — 시스템

```text
┌─ 시스템 ─ 모의 · 엔진 확인 · 주문 잠김 · [일부]1분 ─────────────────────┐
│ 운영 의도: 자동매매 중지됨 · 신규진입: 신규진입 중지                     │
├──────────────┬──────────────────────────────────────────────────────────────┤
│   오늘       │ 구성요소         상태             마지막 확인               │
│   시장·후보  │ 운영 의도        자동매매 중지됨  확인 09:20               │
│   관심종목   │ 엔진 관측        중지 확인        [기준내]1분              │
│   매매계획   │ 주문 능력        주문 잠김        확인 09:20               │
│   포지션     │ 신규진입         신규진입 중지    확인 09:20               │
│ ● 시스템     │ 시장 데이터      [지연]           12분 전                   │
│              │ 긴급중지         긴급중지 정상    확인 09:20               │
│ ── 보조 ──   ├──────────────────────────────────────────────────────────────┤
│              │ 가능한 작업: 상태 다시 확인 · 데이터 새로고침              │
│              │ 보호된 작업: 엔진 시작/중지는 확인과 영수증이 필요          │
├──────────────┴──────────────────────────────────────────────────────────────┤
│ 상태 확인 · 데이터 새로고침 · 자동매매 통제 · 기술 정보                  │
└─────────────────────────────────────────────────────────────────────────────┘
```

시스템 본문은 반드시 `운영 의도`, `엔진 관측`, `주문 능력`, `신규진입`, `긴급중지`, `데이터 생산자`를 별도 행으로
보여준다. 의도적 중지와 확인 불가를 합치지 않는다. 기본 시스템 화면은 PID·digest·schema를 전면에
표시하지 않는다. `기술 정보`를 열면 현재 code/config digest,
boot ID, receipt ID와 원본 상태 code를 정확히 보여준다.

#### 2.20.11 종목 워크스페이스 — 목록 위의 공통 상세

```text
┌─ 000660 SK하이닉스 ─────────────────────────────────────────────────────────┐
│ 모의 · 엔진 확인 · 주문 잠김 · [일부]3분                                  │
│ 현재가 198,500 +2.31% · 데이터 일부 부족 · 마지막 분석 09:12              │
│ [요약]  기업·재무  공시·뉴스  가격·수급  이 종목 계획  차트  근거 보기   │
├──────────────────────────────────────────────────────────────────────────────┤
│ 한눈에 보기                                                                  │
│ 메모리 반도체 중심 · 반도체 업종 선도 · 스캔 후보 1위                      │
│                                                                              │
│ 핵심 재무                 현재 관찰                                          │
│ 매출/영업이익 최근 방향 ↑ 업종 상대강도 상위 · 거래량 회복 대기            │
│ 재무 coverage 75%         지원 계획 2 · 제외 계획 1                         │
│                                                                              │
│ 확인할 위험: 뉴스 데이터 없음 · 다음 공시 확인 필요                        │
├──────────────────────────────────────────────────────────────────────────────┤
│ 관심등록 · 전체 재무 보기 · 매매계획 보기 · 차트 열기 · 목록으로          │
└─────────────────────────────────────────────────────────────────────────────┘
```

종목 워크스페이스 탭 이름은 전부 사용자 언어다. 전역 `매매계획`과 구분해 종목 안에서는 `이 종목 계획`을
사용한다. revision과 evidence ID는 상단에 노출하지 않고 `근거 보기`에
둔다. 재무가 없으면 0이나 추정치를 채우지 않고 `재무 데이터 없음 · 다음 행동`을 표시한다.

#### 2.20.12 매매계획 상세와 포지션 상세

```text
┌─ 000660 매매계획 ─ 조건 감시 중 ───────────────────────────────────────────┐
│ 모의 · 엔진 확인 · 주문 잠김 · [기준내]2분                                │
│ 현재가 198,500 · 진입구간 196,500~198,000 · 구간 위 +0.3%                 │
├─ 진입 전에 확인할 것 ─────────────────┬─ 취소할 조건 ──────────────────────┤
│ ✓ 지지선 유지                         │ 192,500 종가 이탈                   │
│ … 거래량 회복 대기                    │ 업종 상대강도 급락                   │
│ … 장중 수급 확인 필요                 │ 데이터 갱신 실패                     │
├─ 진입 계획 ───────────────────────────┴─────────────────────────────────────┤
│ 1차 197,800 · 2차 돌파 후 눌림 확인 · 목표 204,000 / 211,000             │
│ 이 계획은 자동매매 신규진입 승인 범위에 포함되지 않았습니다.               │
├──────────────────────────────────────────────────────────────────────────────┤
│ 종목분석 · 차트 · 평가 제외 · 근거 보기 · 목록으로                        │
└─────────────────────────────────────────────────────────────────────────────┘

┌─ 005930 포지션 상세 ─ 모의 자동매매 · 보유 중 ────────────────────────────┐
│ 모의 · 엔진 확인 · 주문 잠김 · [기준내]1분                                │
│ 12주 · 현재가 84,300 · 실제평균 82,100 · 현재 +1.10R                     │
│ 계획진입 82,000~82,300 · 현재 stop 82,300 · 목표 85,000/88,000           │
├─ 이 포지션을 관리하는 원 계획 ─────────────────────────────────────────────┤
│ 돌파 후 눌림 · 2차 진입 완료 · 현재 관리단계: 1차 목표 이후 원금 보호     │
│ 최근 판단: 유지 · 추가진입은 전체 위험한도 부족으로 제외                  │
├─ 최근 변화 ────────────────────────────────────────────────────────────────┤
│ 10:14 1차 목표 체결 → stop을 평균가 위로 이동                             │
│ 11:03 추가진입 검토 → 제외                                                  │
├──────────────────────────────────────────────────────────────────────────────┤
│ 원 계획 보기 · 종목분석 · 차트 · 거래 복기 · 목록으로                    │
└─────────────────────────────────────────────────────────────────────────────┘
```

한 종목에 여러 시나리오가 평가돼도 포지션 상세는 관리 권위를 가진 원 시나리오 한 건만 보여준다. 형제
시나리오는 매매계획의 비교 보기에서만 노출한다. 목록 `Enter`는 선택 계획 상세, 워크스페이스의
`이 종목 계획`은 해당 종목의 복수 계획 비교, 포지션의 `원 계획 보기`는 관리 권위를 가진 단일 계획을 연다.

#### 2.20.13 보조 도구 메뉴

```text
┌─ 보조 > 도구 ──────────────────────────────────────────────────────────────┐
│ 모의 · 엔진 확인 · 주문 잠김 · [일부]3분                                  │
│ 실험실        저장된 데이터로 전략·관리정책을 재생하고 비교                │
│ 설명 도우미   현재 화면의 검증된 사실을 요청할 때만 자연어로 설명          │
│                                                                              │
│ 두 기능은 매매계획이나 주문 입력으로 사용되지 않습니다.                    │
└─────────────────────────────────────────────────────────────────────────────┘
```

`LAB`, `AI DESK`, `trade-inert`, `immutable receipt` 같은 구현 용어는 기본 도구 화면에 사용하지 않는다.
각 도구 내부 근거·감사 화면에서만 원문 계약을 제공한다. 도구는 사이드바의 `── 보조 ──` 아래 또는
도움말에서 열며 전역 숫자키를 갖지 않는다.

#### 2.20.14 탐색·조작 규칙

- 전역 페이지 좌우 순환을 제거한다. 왼쪽 메뉴는 `↑/↓ + Enter`, `Tab`은 메뉴/본문 포커스 전환이다.
- 본문 목록의 `↑/↓`는 행 선택만 담당한다. 선택 위치는 화면 상단에 한국어로 표시한다.
- 숫자·알파벳 키는 보조 shortcut이며 action bar에는 `종목분석 열기(D)`처럼 행동을 먼저 쓴다.
- 각 화면 action bar는 최대 5개만 표시하고 나머지는 `도움말` 또는 상세 안에 둔다.
- `Esc`는 진입 경로 스택을 한 단계 pop한다. `관심종목 → 워크스페이스 → 계획 상세`라면 역순으로 돌아가며,
  스택이 비면 현재 전역 페이지에 머문다. 오늘 이동은 명시적인 `오늘로`만 담당한다.
- 빈 상태에는 무엇이 0건인지, 오류인지 정상인지, 마지막 정상 시각, 다음 행동을 표시한다.
- 오류 상태에는 traceback·경로·secret 대신 한국어 원인, 오류 ID와 복구 행동을 표시한다.
- raw code, revision과 request ID는 삭제하지 않고 `근거 보기/기술 정보`로 이동한다.

#### 2.20.15 반응형 규칙

- `120x32` 이상: 왼쪽 고정 메뉴 + 목록/요약 2열 또는 카드 2열.
- `80x24~119x31`: 왼쪽 메뉴 + 단일 본문; 선택 상세는 전체 폭으로 연다.
- `60x20~79x23`: 메뉴를 `오늘/후보/관심/계획/포지션/시스템` 한 줄 요약으로 접고 본문만 표시한다.
- `60x20` 미만: 기능을 억지로 자르지 않고 요구 크기와 현재 크기를 한국어로 안내한다.
- 한글 폭, `NO_COLOR`, resize 후 선택 행·스크롤 위치·상세 문맥 보존을 캡처 테스트로 고정한다.

##### 2.20.15-A `80x24`·무색상 최소 계약

모든 화면에 `모드`, `운영 의도`, `엔진 관측`, `주문 능력`, `신규진입`, `긴급중지`, health+나이,
`위치/포커스`, 선택 대상, 한 줄 판단,
한 줄 다음 행동, 최대 5개 action이 남는다. 아래 골든은 색이 없어도 상태와 포커스가 보이며 각 블록을
`80x24` 안에서 여백과 함께 렌더해야 한다.
폭 계산은 한글·전각 문자를 2셀, 결합문자를 0셀로 계산하고 80셀을 넘는 문장은 말줄임이 아니라 상세로 이동한다.

다음은 메뉴·안전 크롬·본문·action bar를 합친 규범적 `80x24` 전체 화면이다.
이후의 6개 핵심 body 골든은 이 전체 골격의 본문 열만 교체한 것이다. 시장·후보·관심종목·매매계획·포지션·
시스템에서도 왼쪽 6메뉴와 `── 보조 ──/도구` 레일을 동일하게 재사용하며 별도 계층을 만들지 않는다.

```text
┌─ STOCK DESK ───────────────────────────────────────────────────────────┐
│ 모의|의도:중지|관측:중지확인|주문:잠김                                │
│ 진입:중지|긴급:정상|데이터:[지연]12분                                 │
│ 위치:오늘 | 포커스:본문 | 선택:우선1                                  │
├────────────┬───────────────────────────────────────────────────────────┤
│ 오늘       │ 시장 [일부]09:18 선택적 위험선호                         │
│ 시장·후보  │ 계좌 [지연]09:05 손익·R 판단 보류                        │
│ 관심종목   │ 지금 볼 것                                                │
│ 매매계획   │▶1 000660 계획 검토 → Enter                               │
│ 포지션     │ 2 장중 브리핑 미생성 → Enter                             │
│ 시스템     │ 판단: 정밀 위험수치는 갱신 전 사용하지 않음              │
│            │ 다음: 우선 작업 열기                                     │
│── 보조 ──  │                                                           │
│ 도구       │                                                           │
├────────────┴───────────────────────────────────────────────────────────┤
│ 열기(Enter) 브리핑(B) 후보(C) 새로고침(R) 도움말(?)                   │
└────────────────────────────────────────────────────────────────────────┘
```

```text
┌─ 오늘 ───────────────────────────────────────────────────────┐
│ 모의|의도:중지|관측:불명|주문:잠김                          │
│ 진입:중지|긴급:정상|데이터:[지연]12분                       │
│ 위치:오늘 | 포커스:본문 | 선택:우선1                        │
│ 시장 [일부]09:18  선택적 위험선호                           │
│ 계좌 [지연]09:05  손익·R 판단 보류                          │
│ 지금 볼 것                                                   │
│▶1 000660 계획 검토 → Enter                                  │
│ 2 장중 브리핑 미생성 → Enter                                │
│ 판단: 정밀 위험수치는 갱신 전 사용하지 않음                 │
│ 다음: 우선 작업 열기                                        │
├──────────────────────────────────────────────────────────────┤
│ 열기(Enter) 브리핑(B) 후보(C) 새로고침(R) 도움말(?)         │
└──────────────────────────────────────────────────────────────┘

┌─ 시장·후보 ──────────────────────────────────────────────────┐
│ 모의|의도:중지|관측:중지확인|주문:잠김                      │
│ 진입:중지|긴급:정상|데이터:[일부]스캔09:18                  │
│ 위치:시장·후보 | 포커스:본문 | 선택:000660                  │
│ 시장띠: 선택적 위험선호 → 오늘 브리핑                       │
│▶1 000660 분석 필요   거래량 확장·업종 선도                  │
│ 2 005930 계획 평가됨 돌파 후 지지 대기                      │
│ 3 012450 제외됨      변동성 과열                            │
│ 판단: 000660 근거 일부 부족                                 │
│ 다음: 종목 요약에서 누락 근거 확인                          │
├──────────────────────────────────────────────────────────────┤
│ 요약(Enter) 검색(/) 관심등록(W) 계획(P) 새로고침(R)         │
└──────────────────────────────────────────────────────────────┘

┌─ 관심종목 ───────────────────────────────────────────────────┐
│ 모의|의도:중지|관측:중지확인|주문:잠김                      │
│ 진입:중지|긴급:정상|데이터:[지연]8분                        │
│ 위치:관심종목 | 포커스:본문 | 선택:000660                   │
│▶000660 관찰 중       거래량 증가                            │
│ 005930 계획 있음      지지 재확인                            │
│ 035420 위험 확인 필요 무효화 가격 접근                      │
│ 메모: 업종 선도 유지 시 눌림 확인                           │
│ 판단: 현재 목록은 8분 전 원장 기준                          │
│ 다음: 종목분석 열기                                         │
├──────────────────────────────────────────────────────────────┤
│ 분석(Enter) 검색(/) 메모(M) 제거(X) 새로고침(R)             │
└──────────────────────────────────────────────────────────────┘

┌─ 매매계획 ───────────────────────────────────────────────────┐
│ 모의|의도:중지|관측:중지확인|주문:잠김                      │
│ 진입:중지|긴급:정상|데이터:[일부]3분                        │
│ 위치:매매계획 | 포커스:본문 | 선택:000660 계획2             │
│▶조건 감시 중 000660 지지 확인 대기                          │
│ 진입 조건 충족 005930 돌파 후 눌림                          │
│ 제외됨       035720 거래량 확인 실패                        │
│ 선택: 진입196,500~198,000 / 무효192,500                     │
│ 판단: 조건 충족은 주문 승인을 뜻하지 않음                   │
│ 다음: 계획 상세에서 미충족 조건 확인                        │
├──────────────────────────────────────────────────────────────┤
│ 상세(Enter) 종목(A) 비교(C) 제외(X) 새로고침(R)             │
└──────────────────────────────────────────────────────────────┘

┌─ 포지션 ─────────────────────────────────────────────────────┐
│ 모의|의도:중지|관측:중지확인|주문:잠김                      │
│ 진입:중지|긴급:정상|데이터:[일부]1분                        │
│ 위치:포지션 | 포커스:본문 | 선택:봇005930                   │
│ 모의 자동매매                                                │
│▶005930 12주 평균82,100 현재84,300 보유 중                   │
│ 토스 직접매매 [없음]0건 · 동기화09:20 정상                 │
│ 판단: 모의[기준내]09:20 · 원 계획1건 · 현재 +1.10R         │
│ 다음: 포지션 상세 열기                                      │
├──────────────────────────────────────────────────────────────┤
│ 상세(Enter) 계획(P) 분석(A) 복기(J) 새로고침(R)             │
└──────────────────────────────────────────────────────────────┘

┌─ 시스템 ─────────────────────────────────────────────────────┐
│ 모의|의도:중지|관측:불명|주문:잠김                          │
│ 진입:중지|긴급:정상|데이터:[일부]1분                        │
│ 위치:시스템 | 포커스:본문 | 선택:엔진 관측                  │
│ 운영 의도  자동매매 중지됨                                  │
│▶엔진 관측  엔진 상태 확인 불가 [끊김]                       │
│ 주문 능력  주문 잠김                                        │
│ 신규진입   신규진입 중지                                    │
│ 긴급중지   긴급중지 정상                                    │
│ 시세 [지연]12분 / 토스 [일부]09:20                         │
│ 판단: 중지와 관측 실패는 서로 다른 상태                     │
│ 다음: 엔진 상태 확인 요청                                   │
├──────────────────────────────────────────────────────────────┤
│ 상태확인(Enter) 기술(T) 요청내역(L) 새로고침(R)             │
└──────────────────────────────────────────────────────────────┘
```

##### 2.20.15-B `80x24` 문맥·상세·보조 화면

```text
┌─ 오늘>브리핑 이력 ──────────────────────────────────────────┐
│ 모의|의도:중지|관측:중지확인|주문:잠김                      │
│ 진입:중지|긴급:정상|데이터:[기준내]2분                      │
│ 위치:오늘>브리핑 | 포커스:본문 | 선택:장중09:15            │
│▶장중 09:15 [기준내] 선택적 위험선호 · 반도체 우위          │
│ 장전 08:20 [기준내] 갭 상승 추격 금지                      │
│ 전일 마감 15:40 [기준내] 외국인 반도체 순매수              │
│ 판단: 장중 브리핑이 현재 판단 기준                          │
│ 다음: 선택 브리핑 상세 열기                                 │
├──────────────────────────────────────────────────────────────┤
│ 상세(Enter) 후보(C) 새로고침(R) 뒤로(Esc)                   │
└──────────────────────────────────────────────────────────────┘
```

`장중 브리핑 미생성` deep-link는 같은 이력 화면에서 다음 블록을 선택 상태로 연다.

```text
┌─ [없음] 장중 브리핑 미생성 ──────────────────────────────────┐
│ 장전 브리핑은 정상 · 장중 브리핑은 아직 생산되지 않았습니다. │
│ 다음: 시장·후보 확인 또는 다음 브리핑 시각 후 새로고침       │
└──────────────────────────────────────────────────────────────┘
```

```text
┌─ 관심종목>000660 SK하이닉스 ─ [일부]분석09:12 ──────────────┐
│ 모의|의도:중지|관측:중지확인|주문:잠김                      │
│ 진입:중지|긴급:정상|데이터:[일부]3분                        │
│ 위치:관심>000660 | 포커스:본문 | 선택:요약                  │
│ [요약] 기업·재무 공시·뉴스 가격·수급 이 종목 계획 더보기   │
│ 한눈에: 메모리 반도체 중심 · 스캔 후보 1위                 │
│ 재무 [기준내]09:10  매출/영업이익 방향 ↑                   │
│ 뉴스 [없음]09:08     검증된 뉴스 0건                        │
│ 수급 [일부]09:11     거래량 회복 대기                       │
│ 판단: 뉴스 없음은 호재·악재 없음이 아님                     │
│ 다음: 누락 섹션 근거 확인                                   │
├──────────────────────────────────────────────────────────────┤
│ 탭(Tab) 계획(P) 차트(C) 근거(E) 뒤로(Esc)                   │
└──────────────────────────────────────────────────────────────┘

┌─ 계획상세>000660 지지 확인 ─ 조건 감시 중 ──────────────────┐
│ 모의|의도:중지|관측:중지확인|주문:잠김                      │
│ 진입:중지|긴급:정상|데이터:[기준내]2분                      │
│ 위치:매매계획>000660 | 포커스:상세 | 선택:계획 본문          │
│ 현재198,500|진입196,500~198,000|무효192,500                 │
│ 충족 ✓지지 유지 | 대기 …거래량 회복                         │
│ 취소: 종가192,500 이탈 / 업종 상대강도 급락                │
│ 1차197,800|2차 돌파 후 눌림|목표204,000/211,000            │
│ 승인: 신규진입 승인 범위 아님 · Desk 비주문                 │
│ 판단: 아직 진입하지 않음                                    │
│ 다음: 거래량 조건 갱신 확인                                 │
├──────────────────────────────────────────────────────────────┤
│ 종목(A) 비교(C) 제외(X) 근거(E) 뒤로(Esc)                   │
└──────────────────────────────────────────────────────────────┘

┌─ 포지션상세>봇005930 ─ 보유 중 ──────────────────────────────┐
│ 모의|의도:중지|관측:중지확인|주문:잠김                      │
│ 진입:중지|긴급:정상|데이터:[기준내]1분                      │
│ 위치:포지션>봇005930 | 포커스:상세 | 선택:관리 판단          │
│ 12주|평균82,100|현재84,300|+1.10R|[기준내]1분              │
│ 원 계획: 돌파 후 눌림 / 관리 권위 시나리오 1건              │
│ 손절82,300 | 목표85,000/88,000                              │
│ 최근 판단: 유지 · 추가진입은 위험한도 부족으로 제외         │
│ 판단: 원 계획 유효                                          │
│ 다음: 원 계획 또는 거래 복기 열기                           │
├──────────────────────────────────────────────────────────────┤
│ 원계획(P) 분석(A) 차트(C) 복기(J) 뒤로(Esc)                 │
└──────────────────────────────────────────────────────────────┘

┌─ 포지션상세>토스035420 ─ 매매근거 미등록 ───────────────────┐
│ 모의|의도:중지|관측:중지확인|주문:잠김                      │
│ 진입:중지|긴급:정상|데이터:[기준내]2분                      │
│ 위치:포지션>토스035420 | 포커스:상세 | 선택:미등록 근거      │
│ 5주|평균61,000|현재60,800|[기준내]동기화2분                │
│ 원 계획: [없음] 연결된 thesis/손절/목표 없음                │
│ 판단 지원 전용 · 시나리오를 추정해 대신 붙이지 않음         │
│ 판단: 계획 근거가 없어 손절·목표 판단 불가                  │
│ 다음: 직접 매매근거 등록 또는 미등록 유지                   │
├──────────────────────────────────────────────────────────────┤
│ 근거등록(M) 분석(A) 차트(C) 동기화(R) 뒤로(Esc)             │
└──────────────────────────────────────────────────────────────┘

┌─ 이 종목 계획>000660 비교 ─ 3건 ────────────────────────────┐
│ 모의|의도:중지|관측:중지확인|주문:잠김                      │
│ 진입:중지|긴급:정상|데이터:[기준내]2분                      │
│ 위치:000660>이 종목 계획 | 포커스:본문 | 선택:A             │
│▶A 조건 감시 중  지지 확인 대기   무효192,500               │
│ B 제외됨       즉시 돌파         거래량 부족               │
│ C 유효기간 종료 갭 추세 추종     07/29 종료                │
│ 판단: 먼저 유효하게 발화한 계획만 진입 권위 획득            │
│ 다음: A 상세에서 조건·무효화 확인                           │
├──────────────────────────────────────────────────────────────┤
│ 상세(Enter) 종목(A) 근거(E) 뒤로(Esc)                       │
└──────────────────────────────────────────────────────────────┘

┌─ 보조>도구 ─ [일부] ─────────────────────────────────────────┐
│ 모의|의도:중지|관측:중지확인|주문:잠김                      │
│ 진입:중지|긴급:정상|데이터:[일부]3분                        │
│ 위치:보조>도구 | 포커스:본문 | 선택:실험실                  │
│▶실험실      [없음] 저장된 재생 결과 0건                    │
│ 설명 도우미 [미지원] 모델 연결 없음                         │
│ 판단: 두 기능은 계획·주문 입력에 사용되지 않음              │
│ 다음: 실험실 설명 열기                                      │
├──────────────────────────────────────────────────────────────┤
│ 열기(Enter) 도움말(?) 새로고침(R) 뒤로(Esc)                 │
└──────────────────────────────────────────────────────────────┘
```

검색은 본문 위 한 줄 오버레이로 열고 입력 중임을 명시한다.
검색·제거 확인 오버레이가 열려도 부모 화면의 안전 크롬은 위에 그대로 남고, 오버레이만 최상위 포커스를 갖는다.

```text
┌─ 종목 검색 ──────────────────────────────────────────────────┐
│ 검색어: 000660_ | 결과 1건                                  │
│▶000660 SK하이닉스                                            │
│ 선택(Enter) 입력취소(Esc)                                    │
└──────────────────────────────────────────────────────────────┘
```

#### 2.20.16 디자인 승인 게이트

- [ ] 대표님이 D-063의 4개 전역 주제와 업무 흐름을 최종 승인한다.
- [x] 4개 전역 주제·로컬 탭·워크스페이스·계획 상세·봇/수동 포지션 상세·도구의 `80x24` 무색상 계약이 존재한다.
- [x] 제거 확인창, 검색, 복수 시나리오 비교, 수동 미귀속 포지션 화면이 존재한다.
- [x] 기본 화면에서 내부 코드명과 raw ID가 제거되고 한글 문구 사전으로 매핑된다.
- [x] 전역 좌우 순환이 없고 메뉴/본문/상세의 포커스 규칙이 명확하다.
- [x] `80x24`와 `NO_COLOR`의 최소 계약이 정의된다.
- [x] 구현 후 `80x24`, `120x32`, `160x42`, `NO_COLOR` 경계 검사를 통과하고 정적 캡처를 manifest digest와 함께 고정한다.
- [x] 모든 와이어프레임의 상태 열 문구가 폐쇄형 사전에 100% 포함된다.
- [x] 판단 가능한 손익·R에는 반드시 해당 패널 health와 기준시각이 함께 있다.
- [x] 모든 시스템 화면에서 의도적 중지, 엔진 확인 불가, 데이터 연결 끊김이 구분된다.
- [x] D-063 구현 캡처가 Grok 독립 디자인 재검수에서 CRITICAL/HIGH 0건과 `GO` 판정을 받는다.
- [ ] 검수 지적을 문서에 반영한 뒤 대표님이 최종 화면 설계를 다시 확인한다.

구현 증거(2026-07-30): `surface/desk/tui.py`, `surface/desk/launcher.py`,
`scripts/launch_stock_desk.command`, `tests/unit/test_stock_desk_tui.py`,
`tests/unit/test_stock_desk_launcher.py`,
`docs/superpowers/evidence/2026-07-30-stock-desk-final-ui/manifest.json`.
독립 재검수 판정은 `docs/superpowers/evidence/2026-07-30-stock-desk-topic-ia-grok-review.md`에 고정한다.
대표님 최종 시각 확인 항목은 실제 화면 확인 전까지 열린 상태로 유지한다.

Grok 검수 요청은 다음 질문을 강제한다.

1. 실제 개인 트레이더의 `브리핑 → 후보 → 분석 → 계획 → 포지션` 흐름과 맞는가?
2. 6개 전역 메뉴와 contextual workspace 사이에 중복·길찾기 문제가 있는가?
3. 한국어 문구가 내부 상태의 정확성을 잃거나 위험 상태를 과도하게 순화하는가?
4. `80x24`에서 반드시 남겨야 할 필드와 버려도 되는 필드는 무엇인가?
5. 각 화면의 첫 3초 안에 상태·주요 판단·다음 행동을 이해할 수 있는가?
6. 실제 구현 전 반드시 수정할 CRITICAL/HIGH 항목은 무엇인가?

#### 2.20.17 화면별 빈 상태·오류 상태 문구

| 화면 | 검증된 빈 상태 | 오류·갱신 실패 | 다음 행동 |
|---|---|---|---|
| 오늘 | `오늘 생성된 브리핑과 우선 검토 항목이 없습니다.` | `요약에 필요한 시장 데이터 일부를 읽지 못했습니다.` | 시장·후보 열기, 마지막 정상 시각 확인 |
| 시장·후보 | `스캔은 정상 완료됐지만 조건을 충족한 후보가 0개입니다.` | `최근 스캔 결과를 검증하지 못했습니다.` | 필터 초기화, 스캔 근거/오류 ID 보기 |
| 관심종목 | `등록된 관심종목이 없습니다.` | `관심종목 원장을 읽지 못했습니다. 기존 목록을 정상으로 간주하지 않습니다.` | 시장·후보에서 등록, 원장 상태 확인 |
| 매매계획 | `평가 중인 매매계획이 없습니다.` | `일부 계획의 근거 또는 상태 전이를 읽지 못했습니다.` | 후보에서 계획 생성, 손상 계획 격리 보기 |
| 포지션 | `모의 자동매매와 토스 계좌 모두 보유 0개입니다.` | `토스 동기화 실패 · 마지막 정상 snapshot은 보존됐지만 현재 판단은 차단됩니다.` | 다시 동기화, 마지막 정상 시각/오류 ID 확인 |
| 시스템 | `대기 중인 통제 요청이 없습니다.` | `자동매매 프로세스 상태를 확인할 수 없습니다. 꺼짐으로 추정하지 않습니다.` | 상태 확인 요청, supervisor 영수증 보기 |
| 종목 워크스페이스 | `저장된 종목분석이 없습니다.` | `재무/공시/가격 중 실패한 섹션을 명시하고 정상 섹션은 유지합니다.` | 분석 생성, 실패 섹션과 source health 확인 |

빈 상태와 오류 상태는 같은 회색 빈 화면을 사용하지 않는다. 빈 상태는 정상 0건의 근거와 기준시각, 오류는
차단 범위·마지막 정상 시각·오류 ID를 표시한다. 오류가 있어도 정상인 형제 섹션을 함께 지우지 않는다.

##### 2.20.17-A 공통 상태 매트릭스

| 상태 | 무색상 태그 | 화면에 남기는 것 | 차단하는 것 | 다음 행동 |
|---|---|---|---|---|
| `EMPTY` | `[없음]` | 정상 0건, 기준시각 | 없음 | 생성/등록 경로 |
| `STALE` | `[지연]` | 마지막 정상값+나이 | 정밀 현재판단 | 새로고침/원천 확인 |
| `PARTIAL` | `[일부]` | 정상 형제 섹션, 누락 목록 | 누락 근거 의존 판단 | 실패 섹션 열기 |
| `BROKEN` | `[오류]` | 오류 범위·ID·마지막 정상시각 | 손상 섹션 판단 | 복구/격리 보기 |
| `OFFLINE` | `[끊김]` | 대상 생산자·마지막 관측 | 현재값 판단 | 연결/프로세스 확인 |
| `UNSUPPORTED` | `[미지원]` | 미지원 기능명 | 해당 기능만 | 다른 근거로 이동 |

| 화면 | 대표 상태 | 유지 | 차단/다음 행동 |
|---|---|---|---|
| 오늘 | `[일부] 시장 정상 · 계좌 지연` | 우선 작업과 정상 시장 | 손익·R 판단 보류 / 계좌 갱신 |
| 시장·후보 | `[없음] 후보 0건` | 정상 스캔 시각·필터 | 후보 판단 없음 / 필터·근거 |
| 관심종목 | `[오류] 원장 읽기 실패` | 오류 ID·마지막 정상시각 | 과거 목록 현재 간주 금지 / 원장 확인 |
| 매매계획 | `[일부] 1건 격리` | 정상 계획들 | 손상 계획 진입 판단 / 격리 보기 |
| 포지션-봇 | `[오류] Shadow 원장 실패` | 토스 lane 정상 결과 | 봇 포지션 판단 / 원장 확인 |
| 포지션-토스 | `[끊김] 토스 동기화 실패` | 봇 lane, 마지막 토스 시각 | 토스 현재 판단 / 다시 동기화 |
| 시스템 | `[끊김] 엔진 관측 실패` | 운영 의도·주문 잠금 | 실행 여부 추정 / 상태 확인 요청 |
| 워크스페이스 | `[일부] 뉴스만 실패` | 재무·가격·수급 | 뉴스 의존 판단 / 뉴스 근거 확인 |
| 도구 | `[미지원] 모델 없음` | 실험실 | 설명 요청 / 연결 안내 |

##### 2.20.17-B 실제 상태 블록

아래 블록을 정상 본문의 해당 영역에 대체 삽입한다. 표의 문장을 임의로 줄이거나 정밀값을 뒤에 남기지 않는다.

```text
┌─ [없음] 후보 0건 ────────────────────────────────────────────┐
│ 스캔 정상 완료 09:18 · 조건 충족 종목이 없습니다.           │
│ 다음: 필터 초기화 또는 스캔 근거 보기                        │
└──────────────────────────────────────────────────────────────┘
┌─ [지연] 계좌 27분 전 ────────────────────────────────────────┐
│ 마지막 정상값은 보존하되 손익·R 현재 판단은 보류합니다.      │
│ 다음: 계좌 새로고침                                          │
└──────────────────────────────────────────────────────────────┘
┌─ [일부] 재무·가격 정상 / 뉴스 실패 ─────────────────────────┐
│ 정상 섹션은 유지합니다. 뉴스 기반 판단만 차단합니다.         │
│ 다음: 실패 섹션·오류 ID 보기                                 │
└──────────────────────────────────────────────────────────────┘
┌─ [오류] 관심 원장 검증 실패 ─────────────────────────────────┐
│ 마지막 정상 07/30 09:05 · 기존 목록을 현재로 간주하지 않음  │
│ 다음: 원장 상태 확인                                         │
└──────────────────────────────────────────────────────────────┘
┌─ [끊김] 토스 동기화 실패 ────────────────────────────────────┐
│ 봇 lane은 정상 · 토스 현재 포지션 판단만 차단                │
│ 다음: 다시 동기화                                            │
└──────────────────────────────────────────────────────────────┘
┌─ [미지원] 뉴스 공급 없음 ────────────────────────────────────┐
│ 뉴스 없음을 호재·악재 없음으로 해석하지 않습니다.            │
│ 다음: 지원되는 공시·가격 근거 보기                           │
└──────────────────────────────────────────────────────────────┘
```

#### 2.20.18 D-063 주제형 최종 정보구조

전역 rail은 다음 네 개 주제만 표시한다.

```text
● 오늘
  종목분석
  자동매매
  시스템

── 보조 ──
  도구
```

종목분석은 탐색부터 계획까지의 Research 원장을 한 화면군으로 묶는다.

```text
┌─ STOCK DESK · 종목분석 · 스캔 후보 ─────────────────────────┐
│ [1 스캔 후보] [2 관심종목] [3 매매 시나리오]               │
│ ▶ 068270  점수85.51  분석 필요                              │
│ 선택 요약 · 기업 요약 · 평가된 시나리오 수                  │
│ 다음: 전체 종목분석(D) 또는 관심등록(W)                     │
└──────────────────────────────────────────────────────────────┘
```

자동매매는 생성된 리서치 데이터를 소비하는 운용 관제만 소유한다.

```text
┌─ STOCK DESK · 자동매매 ─────────────────────────────────────┐
│ [1 현황] [2 포지션] [3 수익률] [4 봇 제어]                 │
│ 운영 의도: 중지 | 엔진 관측: 중지 확인 | 주문: 잠김         │
│ 보유 포지션 0건 | 당일 실현손익 판단 보류                   │
│ 봇 제어: 요청 전용 · Desk가 runner를 직접 실행하지 않음     │
└──────────────────────────────────────────────────────────────┘
```

`스캔 후보/관심종목/매매 시나리오`는 자동매매 메뉴가 아니다. 자동매매는 이 원장의 승인된
scenario identity를 참조할 뿐이며, 화면 진입이나 봇 시작으로 시나리오를 다시 만들지 않는다.

### 2.21 데스크톱 리서치 워크스테이션 화면 기획 — D-064 검토안

> 이 절은 2026-08-01 대표님 논의를 반영한 **구현 전 화면 기획안**이다. 기존 TUI는 운영·복구용
> 보조 표면으로 남기고, 사용자가 매일 쓰는 주 표면은 데스크톱 앱으로 전환한다. 대표님 승인 전에는
> D-063을 폐기하거나 이 정보구조를 코드에 구현하지 않는다.

#### 2.21.1 제품 한 문장과 운영 원칙

STOCK DESK는 증권사 주문창을 복제하는 프로그램이 아니라, **오늘 무엇을 보고 무엇을 피하며 어떤 종목을
어떤 조건에서 대응할지 결정하는 개인 트레이딩 리서치 데스크**다. 주문 실행보다 앞단의 데이터와 판단
원장을 완성하며, 미래 자동매매와 LLM은 사람 화면과 동일한 candidate/evidence/analysis/scenario/position
identity를 읽는다.

- 앱을 열었다고 스캔·LLM·주문을 동기 실행하지 않는다. 마지막 영속 결과를 먼저 표시하고 새 산출은 별도
  작업과 receipt로 갱신한다.
- 사실, 해석, 행동 제안을 시각적으로 분리한다. 해석에는 사용 근거와 기준시각이 반드시 따라간다.
- 화면은 순위·점수·가격·재무·시나리오를 재계산하지 않고 producer의 typed projection만 표시한다.
- 자동매매를 나중에 연결하더라도 화면 전용 복제 데이터가 아니라 동일 원장과 revision을 소비한다.
- `LIVE` 같은 section health는 값의 최신성을 뜻하지 않는다. 화면은 snapshot 생성시각과 각 source as-of를
  함께 비교해 `정상/일부/지연/오류/끊김/미지원`으로 표시한다.

#### 2.21.2 증권사형 사용자 업무 흐름

```text
앱 실행
  → 현재 장 단계 판정
  → 해당 장 단계의 마지막 브리핑 확인
  → 오늘 화면에서 집중/주의/데이터 공백 확인
  → 스캔 후보 비교
  → 선택 종목 빠른 요약 또는 전체 종목분석
  → 관심종목 등록/제거 또는 복수 시나리오 평가
  → 토스 보유종목 대응 검토
  → 장마감 후 매매복기·성향·자본관리 점검
  → [미래] 승인된 동일 시나리오 원장을 자동매매 consumer가 참조
```

주문창식 `종목 선택 → 즉시 매수`가 아니라 `시장 → 후보 → 근거 → 계획 → 보유 대응 → 복기` 순서를
기본 동선으로 강제한다. 후보 점수는 좋은 주식의 확률이나 수익 확률이 아니라 **해당 스캔 기준과 시장
맥락에 대한 상대 적합도**로 표기한다.

#### 2.21.3 전역 정보구조와 화면 목록

왼쪽 전역 메뉴는 다섯 개만 유지하고, 페이지 내부 탭으로 세부 기능을 묶는다.

| 전역 메뉴 | 내부 화면 | 사용자가 답을 얻는 질문 |
|---|---|---|
| 오늘 | 오늘의 데스크 | 오늘 집중할 것, 피할 것, 바로 확인할 다음 항목은 무엇인가? |
| 브리핑 | 장전 / 장중 / 장마감 / 이력 | 시장·이벤트·섹터·수급·후보·보유 상황을 종합하면 무엇인가? |
| 리서치 | 스캔 후보 / 관심종목 / 종목 워크스페이스 / 매매 시나리오 | 왜 뽑혔고, 기업은 무엇이며, 어떤 조건에서만 유효한가? |
| 내 계좌 | 토스 포지션 / 대응 계획 / 자본관리 | 지금 가진 종목을 어떻게 대응하고 총위험을 어떻게 제한할 것인가? |
| 매매복기 | 매매내역 / 계획 준수 / 성향 / 코칭 | 무엇을 반복해서 잘못했고 다음 매매에서 무엇을 금지할 것인가? |

우측 상단의 보조 메뉴는 `데이터 상태/설정/도움말`만 소유한다. `자동매매`는 실제 consumer·RiskGate·
supervisor 채택 전까지 여기에 `향후 업데이트` 카드로 둔다. 현재 단계에서 메인에 활성 `봇 시작/종료`
버튼을 두면 준비되지 않은 기능을 운영 기능처럼 오해하게 하므로 배치하지 않는다. 미래 활성화 시에도 Desk가
프로세스를 직접 kill/start하지 않고 D-063의 request-only supervisor receipt 계약을 그대로 사용한다.

#### 2.21.4 앱 실행과 로딩 화면

macOS `.app` 아이콘을 더블클릭하면 터미널을 열거나 해상도를 강제로 바꾸지 않고 고정 최소 크기 이상의
독립 창을 연다. 구현 후보는 기존 Python/FastAPI 자산을 재사용하는 **로컬 FastAPI read API + Web UI +
네이티브 WebView shell**이다. Tauri/Electron으로 코어를 이중화하지 않으며, 패키징 기술은 별도 spike에서
앱 종료·백엔드 정리·단일 인스턴스·코드서명 가능성을 검증한 뒤 확정한다.

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                              STOCK DESK                                    │
│                     나의 트레이딩 리서치 워크스테이션                      │
│                                                                            │
│  [장전 브리핑 · 마지막 생성 08:17]                       [데이터 일부]     │
│  오늘의 핵심  시장 변동성 확대 · 신규진입 규모 보수적 검토                │
│  집중할 것    전일 대비 강한 섹터와 시나리오 보유 후보 확인               │
│  조심할 것    수급 데이터 미지원 · 현재가 없는 후보로 즉시 판단 금지      │
│                                                                            │
│  저장된 브리핑을 불러왔습니다. 시장 데이터는 백그라운드에서 확인 중       │
│  ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━  데이터 상태 확인      │
│                                                                            │
│                                      [브리핑 전체 보기] [메인으로]         │
└────────────────────────────────────────────────────────────────────────────┘
```

로딩 막대는 인위적인 대기 시간이 아니다. `앱 shell/로컬 API/snapshot/브리핑 catalog`의 실제 준비 상태만
표시한다. 브리핑이 없으면 빈칸 대신 `해당 장 단계 브리핑 미생성`, 마지막 정상 데이터 시각, 생성 경로를
표시한다. 오래된 브리핑은 본문을 보존하되 `지연`으로 표시하며 현재 브리핑처럼 위장하지 않는다.

#### 2.21.5 화면 1 — 오늘의 데스크

첫 화면은 모든 원천을 나열하는 대시보드가 아니라 **결정 우선순위**를 보여준다.

```text
┌─ STOCK DESK ─ 오늘 · 장중 10:24 ─────────────── 데이터 일부 · 4분 전 ───┐
│ 오늘   브리핑   리서치   내 계좌   매매복기                 상태 · 설정 │
├──────────────────────────────────────────────────────────────────────────┤
│ 오늘의 판단                                                               │
│ [시장] 변동성 확대 / 코스닥 약세      [행동] 추격 금지 · 확인 후 진입      │
│                                                                          │
│ 집중할 사항                              조심할 사항                       │
│ 1. 선도 섹터 유지 여부                   1. 시장 수급 근거 미지원          │
│ 2. 발화 접근 시나리오 3건                2. 현재가 미관측 후보 7건         │
│ 3. 토스 보유종목 대응 검토 1건            3. 오늘 주요 이벤트 14:00        │
│                                                                          │
│ 시장 온도                    섹터 동향                    자금·수급        │
│ 코스피 횡보·고변동           상대강도 상위 3개            시장 수급 미지원 │
│ 코스닥 하락·고변동           ※ 자금유입과 다름             근거시점 없음   │
│                                                                          │
│ 우선 검토 종목                                                           │
│ 셀트리온 068270  테마 선도 85.51  돌파 후 되돌림  [분석] [관심등록]       │
│ 종목명 미확인 203650  스윙 돌파 84.42  돌파 후 되돌림  [분석]            │
│                                                                          │
│ 다음 행동   [전체 브리핑] [스캔 후보] [내 포지션] [데이터 공백]          │
└──────────────────────────────────────────────────────────────────────────┘
```

`오늘의 판단`은 자연어 한 문장만 보여주되 그 아래에 사실과 행동 제안을 분리한다. `집중할 사항`과
`조심할 사항`은 각각 최대 3개, `우선 검토 종목`은 최대 5개로 제한한다. 카드 클릭은 해당 브리핑 근거,
candidate identity, position identity로 deep-link한다. 오늘 화면에서 기술 ID·raw enum·긴 로그는 금지한다.

#### 2.21.6 화면 2 — 브리핑

브리핑 페이지는 장 단계별로 같은 골격을 유지하되 내용만 바꾼다.

```text
┌─ 브리핑 ─ 장중 ─────────────────────────────── 10:22 생성 · 데이터 일부 ─┐
│ [장전] [장중] [장마감] [이력]                         [근거·데이터 상태] │
├──────────────────────────────────────────────────────────────────────────┤
│ 한눈에 보기                                                               │
│ 시장 판단 · 오늘 집중 3개 · 금지/주의 3개 · 직전 브리핑에서 바뀐 점      │
├───────────────────────────────┬──────────────────────────────────────────┤
│ 시장·지수                    │ 섹터·자금                                 │
│ 레짐 / 변동성 / 시장 폭      │ 상대강도 / 실제 섹터 자금흐름 / 시장수급 │
│ 기준시각과 원천              │ 세 축의 기준시각을 각각 표시             │
├───────────────────────────────┼──────────────────────────────────────────┤
│ 일정·촉매                    │ 후보·시나리오 변화                       │
│ 실적 / 경제일정 / 공시·뉴스  │ 신규 / 탈락 / 접근 / 발화 / 무효         │
├───────────────────────────────┼──────────────────────────────────────────┤
│ 관심종목·보유 대응           │ 데이터 품질                               │
│ 변화·리스크·오늘 할 일       │ 정상 / 일부 / 지연 / 미지원과 차단 범위  │
└───────────────────────────────┴──────────────────────────────────────────┘
```

| 장 단계 | 필수 요약 |
|---|---|
| 장전 | 전일 미국장, 장전 위험, 당일 일정·실적, 전일 carry 후보·관심종목, 오늘 금지조건 |
| 장중 | 현재 지수·시장 폭, 선도/약화 섹터, 확인 가능한 수급, 후보·시나리오 변화, 보유 대응 경보 |
| 장마감 | 공식 종가 맥락, 섹터 결과, 후보·시나리오 성과, 관심종목 carry, 당일 매매와 다음 장 준비 |

브리핑의 `S+`는 마케팅 문구가 아니라 다음 배포 게이트로 정의한다.

1. 모든 사실에 source ID와 as-of가 있다.
2. `사실/해석/행동 제안`이 분리된다.
3. 필수 capability 누락·지연이 본문과 같은 화면에 보인다.
4. 직전 브리핑 대비 변경점이 identity로 연결된다.
5. 후보·시나리오·보유 카드는 원 객체로 deep-link된다.
6. LLM을 사용하더라도 저장된 사실만 설명하며 주문·스캔·시나리오를 생성하지 않는다.

이 게이트를 모두 통과하지 못한 보고서는 `고품질 완료`가 아니라 `일부`로 표시한다.

#### 2.21.7 리서치 화면군

`리서치`는 종목분석을 제품 중심에 두고 다음 네 화면을 한 흐름으로 연결한다.

| 화면 | 기본 표시 | 주요 행동 |
|---|---|---|
| 스캔 후보 | 종목명+코드, 선정 순위, 스캔 적합도, 한글 선정 유형, 시장/섹터 정렬, 현재가 상태, 시나리오 수 | 빠른 요약, 전체 분석, 관심등록 |
| 관심종목 | 최초 등록 근거, 등록 후 변화, 메모·분류, 유효 시나리오, 마지막 분석시각 | 재분석, 제거, 시나리오 비교 |
| 종목 워크스페이스 | 빠른 요약 / 기업·사업 / 재무 / 공시·뉴스 / 가격·차트 / 수급·공매도 / 시나리오 | 관심등록·제거, 분석 갱신, 시나리오 평가 |
| 매매 시나리오 | 가능한 복수 시나리오, 각각의 발화·진입·추가진입·무효·손절·목표·만료 조건 | 비교, 관찰 지정, 근거 보기 |

같은 종목에 복수 시나리오가 존재할 수 있지만 진입 권위는 먼저 유효하게 발화한 한 시나리오만 갖는다.
돌파 뒤 되돌림 2차 진입은 별개 동시 발화가 아니라 하나의 시나리오 안 순차 leg로 표현한다. 미발화·무효·
만료 시나리오를 `매수 가능`으로 번역하지 않는다.

#### 2.21.8 내 계좌와 매매복기

`내 계좌`는 토스 동기화 snapshot을 주문 권한 없는 `MANUAL_EXTERNAL/ADVISORY_ONLY` lane으로만 읽는다.
현재 토스 snapshot이 없으면 보유 0건으로 오해하지 않고 `연결 전`으로 표시한다.

- 토스 포지션: 종목명, 수량, 실제 평균가, 현재가와 시각, 평가손익, 총자산 대비 비중, 귀속 시나리오 여부.
- 대응 계획: `유지/축소/청산/재검토` 제안, 근거, 무효 조건, 다음 확인 시점. 시세가 지연되면 `재검토`만 허용.
- 자본관리: 종목별 위험, 동시 노출, 섹터 편중, 일/주 손실 한도, 신규진입 가능 위험예산. 산출 근거 없는 값은 숨김.

`매매복기`는 단순 손익표가 아니라 계획 준수 여부를 기준으로 코칭한다. 토스 매매내역과 당시 저장된
candidate/scenario/briefing identity가 연결된 거래만 정밀 평가하고, 연결되지 않은 거래는 `계획 근거 미확인`으로
분리한다. 쓴소리도 `추격매수 반복 3회`, `손절선 이탈 후 보유 2회`처럼 검증 가능한 행동 증거와 교정 규칙을
함께 제시하며 성격을 추측하지 않는다.

#### 2.21.9 한글 표시 사전 계약

내부 값은 저장·API·로그에서 그대로 보존하고, UI에서만 폐쇄형 1:1 사전으로 바꾼다.

| 내부 값 예시 | 기본 화면 문구 | 의미 |
|---|---|---|
| `SCREENER_THEME_LEADER` | 테마 선도 | 테마 선도 검색식에 부합 |
| `SWING_BREAKOUT` | 스윙 돌파 | 스윙 돌파 검색식에 부합 |
| `BREAKOUT_WAIT` | 돌파 확인 대기 | 돌파 확증 또는 되돌림 조건 대기 |
| `breakout_retest` | 돌파 후 되돌림 | 돌파 후 되돌림 순차 시나리오 |
| `LEADING` / `LAGGING` | 선도 섹터 / 약세 섹터 | 상대강도 기준이며 자금 유입 단정 아님 |
| `WATCH` / `APPROACH` / `TRIGGERED` | 관찰 / 진입구간 접근 / 조건 발화 | 시나리오 상태이며 주문 체결과 다름 |
| `STALE` / `BROKEN` / `UNSUPPORTED` | 지연 / 오류 / 미지원 | 데이터 건강 상태 |

미등록 값은 그럴듯한 한글을 만들지 않고 `알 수 없는 상태`로 표시하며 `기술 정보`에서 원문을 공개한다.
종목명은 canonical resolver/cache를 사용하고 실패하면 `203650 · 종목명 미확인`처럼 명시한다. 코드만
정상 종목명처럼 보여주거나 네트워크 실패를 빈 문자열로 만들지 않는다.

#### 2.21.10 현재 데이터 사실과 추가 producer

2026-07-30 06:33:20 UTC에 저장된 `surface_snapshot.v1`을 읽은 결과이며, 2026-08-01 현재 실시간 상태를
뜻하지 않는다.

| 요구 화면 데이터 | 현재 확인된 원천 | 판정 | 설계 처리 |
|---|---|---|---|
| 장 단계별 브리핑 | `market_briefs`, `build_market_brief` | 있음 | 저장 이력·source digest를 그대로 사용 |
| 후보·시장 맥락 | `candidates`, `market_context` | 있음 | 점수는 상대 적합도로 설명 |
| 후보→시나리오 | `scenario_queue`, `intake_funnel`, transition/result events | 있음 | 후보와 계획을 identity로 연결 |
| 종목분석·차트 workspace | `company_analysis`, `chart_series`, `instrument_workspaces` | 계약 있음, 관측 snapshot은 분석 0건 | EMPTY/BROKEN을 구분하고 분석 job과 연결 |
| 섹터 상대강도 | `sector_rs` | 있음 | `자금 이동`과 분리해 표시 |
| 시장 투자자 수급 | `market_flows` | 계약 있음, 관측 snapshot은 미지원 | provider/as-of 확보 전 수치 표시 금지 |
| 섹터별 자금 이동 | 전용 typed projection 없음 | 없음 | 섹터별 거래대금·등락 확산·주체별 순매수를 PIT 집계하는 producer 신규 설계 |
| 토스 보유 포지션 | `external_broker_snapshot` lane | 계약 있음, 관측 snapshot은 연결 전 | 0건과 연결 전을 분리 |
| 토스 매매내역 기반 복기 | 현 화면용 완결 원장 미확인 | 추가 실사 필요 | 주문내역 endpoint·pagination·정정/취소 identity 검증 후 별도 producer |
| 행동 코칭·자본관리 | 일부 trade events/position facts | 부분 | 계획 identity 연결률과 비용·자산 snapshot 확보 후 산출 |

`시장 자금·수급`과 `섹터 자금 이동`은 별도 capability다. 후자는 최소 `sector_id`, `window`,
`turnover_krw`, `turnover_change`, `advance_decline`, 가능한 경우 `foreign/institution net`, `as_of`,
`source_revision`, `member_coverage`를 가져야 한다. 일부 구성종목만 있는 경우 시장 전체 섹터 자금으로
표현하지 않는다.

#### 2.21.11 구현 묶음과 승인 순서

한 번에 전 화면을 구현하지 않고 아래 순서로 화면별 승인과 회귀 검증을 반복한다.

1. **기획 승인:** 본 절의 제품 목적, 전역 메뉴, 자동매매 후순위 판정을 대표님과 확정한다.
2. **디자인 시스템:** 글자 크기, 간격, 색, 카드, 표, 상태 배지, 빈/오류 화면을 실제 desktop mockup으로 확정한다.
3. **1차 화면:** 앱 실행/브리핑 미리보기 → 오늘 → 전체 브리핑을 fixture로 구현하고 캡처 검수한다.
4. **2차 화면:** 스캔 후보 → 종목 워크스페이스 → 관심종목 → 복수 시나리오를 연결한다.
5. **3차 화면:** 토스 포지션 → 대응 계획 → 자본관리 → 매매복기를 연결한다.
6. **데이터 보강:** 시장 수급 정상화, 섹터별 자금 이동, 매매내역 producer를 각각 독립 품질 게이트로 추가한다.
7. **자동매매 준비:** 동일 identity 원장의 consumer contract와 read-only readiness를 검증한다. 실제 시작/종료,
   RiskGate, 주문 채택은 대표님 별도 승인 없이는 구현·활성화하지 않는다.
8. **독립 검수:** 각 묶음은 실제 캡처, 빈/지연/오류 fixture, 좁은 창 반응형, 키보드·마우스 탐색을 Grok에
   독립 검수받고 CRITICAL/HIGH를 닫은 뒤 다음 묶음으로 이동한다.

#### 2.21.12 대표님 1차 확인 항목

- [ ] 주 표면을 TUI가 아니라 독립 데스크톱 앱으로 전환한다.
- [ ] 전역 메뉴를 `오늘/브리핑/리서치/내 계좌/매매복기`로 확정한다.
- [ ] 자동매매는 당분간 활성 제어가 아닌 `향후 업데이트` 준비 화면으로 둔다.
- [ ] 앱 실행 직후 현재 장 단계의 마지막 영속 브리핑을 먼저 보여준다.
- [ ] 1차 상세 설계·구현 범위를 `앱 실행/오늘/브리핑` 세 화면으로 제한한다.
- [ ] 섹터 상대강도와 실제 섹터 자금 이동을 별도 지표로 유지한다.

---

## 3. 구현 순서

**현재 구현 상태:** 작업 0~5의 Research 폐회로와 브리핑, 작업 7의 ownership 분리 Position Review,
작업 9의 receipt 기반 LAB, 작업 10의 trade-inert 요청형 설명까지 오프라인 계약을 구현했다. 작업 6·8에서
미리 구현된 평가후보·통제 요청 계약은 실제 RiskGate/Shadow consumer나 프로세스 활성화를 뜻하지 않는다.
실제 Toss OAuth 조회는 Phase 3, 자동매매 consumer·runner 채택은 Phase 4 별도 승인 범위다. 아래 후속 작업
정의나 코드가 존재한다는 사실만으로 운영 채택을 주장하지 않는다.

### 작업 0: 후보 순위 의미와 탐색 동작 교정

**대상 파일:**

- 수정: `trade/infra/surface_export.py`
- 수정: `surface/desk/tui.py`
- 수정: `tests/unit/test_surface_export.py`
- 수정: `tests/unit/test_stock_desk_tui.py`

- [x] 실제 후보 산출물로 60/61 경계 이상을 재현한다.
- [x] 후보 선정 계보 순위를 `selection_rank`로 보존한다.
- [x] 화면의 연속 순위를 `display_rank`, seed 유입 출처를 `candidate_origin`으로 내보낸다.
- [x] 설명 없는 두 번째 숫자 대신 seed 출처를 명시적으로 표시한다.
- [x] 실행 중인 snapshot을 변경하지 않고 실제 후보 파일을 새 exporter에 투영해 터미널 프레임에서
  60/61 경계를 검증한다.

### 작업 1: Desk 경계와 읽기 모델 스키마 확정

**대상 파일:**

- 생성: `surface/desk/contracts.py`
- 생성: `trade/shared/contracts/instrument_evidence.py`
- 수정: `trade/infra/surface_export.py`
- 수정: `surface/desk/state.py`
- 수정: `tests/unit/test_surface_export.py`
- 수정: `tests/unit/test_stock_desk.py`
- 수정: `tests/unit/test_process_boundary.py`

- [x] 런타임 정체성·브리핑·후보·종목분석·워치리스트·시나리오·포지션·실험·명령 처리 결과를 위한
  타입화된 화면 투영 계약을 정의한다.
- [x] `InstrumentEvidence`에 symbol/market/PIT cutoff와 가격봉·재무·공시·뉴스·수급 revision을 묶고,
  봇 판단과 사람 분석이 같은 identity를 참조하는 계약을 정의한다. surface snapshot을 정본으로 만들거나
  봇이 surface 패키지를 역방향 import하지 않는다.
- [x] `snapshot_id`, 생산자 revision, 원천 시각, 스키마 버전, 섹션별 health를 추가한다.
- [x] 각 섹션은 `as_of`, `source`, `health=LIVE|STALE|BROKEN|OFFLINE|UNSUPPORTED`, `blank_reason`,
  `error_code`를 갖고 한 섹션의 손상이 다른 섹션을 빈 목록으로 덮지 않게 한다.
- [x] 한 번의 스키마 전환 기간에는 구 snapshot 필드를 읽을 수 있게 유지하되, 지원하지 않는 버전을
  빈 값으로 조용히 채우지 말고 명확한 오류 상태로 표시한다.
- [x] 모든 페이지가 동일 snapshot만 사용하고 시장 계산을 직접 하지 않는다는 계약 테스트를 추가한다.
- [x] `surface.desk`가 broker/order/risk/position mutation, runner, scan orchestration을 import하면 실패하는
  경계 테스트를 `tests/unit/test_process_boundary.py`에 추가한다.

### 작업 2: 상세 패널·오버레이·운영자 탐색 기능

**대상 파일:**

- 수정: `surface/desk/tui.py`
- 생성: `surface/desk/components.py`
- 수정: `tests/unit/test_stock_desk_tui.py`

- [x] 고정된 터미널 프레임 안에 상세·도움말·명령 확인·오류·처리 결과 오버레이를 추가한다.
- [x] 검색·필터·정렬 기준 표시·페이지별 커서 기억·종목 바로가기를 추가한다.
- [x] DISCOVER 선택 행의 `QuickAnalysisView`와 `D` 전체 워크스페이스 이동을 분리한다. wide에서는 요약을
  우측 패널, medium/narrow에서는 같은 요약을 오버레이로 표시하며 화면 크기에 따라 키 의미를 바꾸지 않는다.
- [x] 목록 위치와 원천 선정 순위를 분리하고 상세 화면에서 candidate/scan/feature/bar/workspace/
  analysis/evidence provenance를 제공한다.
- [x] `LOADING/EMPTY/PARTIAL/STALE/BROKEN/OFFLINE/UNSUPPORTED/PERMISSION_DENIED` fixture와 명령
  `PENDING/APPLIED/REJECTED/DROPPED/UNKNOWN` 오버레이를 공통 컴포넌트로 렌더한다.
- [x] `mode/kill/entry_paused/order capability/snapshot as-of` 안전 배너를 모든 페이지에 고정한다.
- [x] 최소 44x10, 일반 80x20, 와이드 132x35, resize, 후보 100개 이상, 한글 전각 문자, 터미널
  범위 초과 없음, `NO_COLOR`, 키보드만으로 열기·취소·복귀까지 검증한다.

### 작업 3: 결정론적 기업분석과 분리된 매매 시나리오

**대상 파일:**

- 생성: `trade/application/analyze_symbol.py`
- 생성: `trade/application/analyze_symbol_jobs.py`
- 생성: `trade/application/evaluate_scenarios_jobs.py`
- 생성: `trade/application/build_instrument_workspace.py`
- 생성: `trade/shared/contracts/company_analysis.py`
- 생성: `trade/shared/contracts/trading_scenario_view.py`
- 생성: `trade/shared/contracts/scenario_match.py`
- 생성: `trade/strategy/scenario_matcher.py`
- 생성: `trade/shared/contracts/chart_series.py`
- 생성: `trade/observe/providers/dart_company_fundamentals.py`
- 수정: `trade/observe/providers/kis_fundamentals.py`
- 수정: `trade/observe/providers/dart_client.py`
- 수정: `dashboard/stock_chart_reader.py`
- 수정: `dashboard/app.py`
- 수정: `dashboard/templates/index.html`
- 수정: `surface/discord/bot/commands/ops.py`
- 수정: `trade/infra/surface_export.py`
- 수정: `surface/desk/tui.py`
- 생성: `scripts/analyze_stock.py`
- 생성: `scripts/evaluate_scenarios.py`
- 생성: `surface/desk/chart_renderer.py`
- 생성: `tests/unit/test_analyze_symbol.py`
- 생성: `tests/unit/test_scenario_matcher.py`
- 생성: `tests/unit/test_chart_series.py`
- 생성: `tests/unit/test_stock_desk_chart.py`
- 생성: `tests/unit/test_dart_company_fundamentals.py`
- 생성: `trade/observe/providers/dart_business_report.py`
- 생성: `trade/application/news_analysis_loaders.py`
- 생성: `tests/unit/test_dart_business_report.py`
- 생성: `tests/unit/test_naver_news_analysis.py`
- 생성: `tests/unit/test_evaluate_scenarios_jobs.py`
- 생성: `tests/unit/test_evaluate_scenarios_script.py`
- 수정: `tests/unit/test_kis_fundamentals.py`
- 수정: `tests/unit/test_ops_commands.py`

- [x] `CompanyAnalysis` 계약은 기업 정체성, 업종·시총, 검증된 사업 설명, 기간별 손익·재무상태·현금흐름,
  수익성·안정성·성장률, 공시 위험, 가격·수급·뉴스와 각 섹션의 source/as-of/health를 반환하며 결측
  capability를 명시한다.
- [x] 스캐너의 KIS 업종 last-good 캐시와 비후보 KIS 일봉 `hts_avls`, 후보 candidate market-cap pin을
  identity provenance에 연결한다. 미래 taxonomy는 거부하고 오래된 taxonomy는 `STALE`로 표시한다.
- [x] 비후보 분석에 KIS 종목 수급을 별도 `SupplySnapshot`으로 연결하고 미확인 절대단위를
  `KIS_TR_PBMN`으로 명시한다. 파서 실패는 가격·봉과 분리해 `ownership=BROKEN`으로 격리한다.
- [x] 후보 분석에 스캔 당시 raw supply identity를 exact pin한다. enrichment가 실제로 읽은 winning
  series만 `CandidateEvidence.supply_snapshot`으로 운반하고, 원천이 없으면
  `UNSUPPORTED/missing_capabilities`를 유지한다.
- [x] DART 산업코드는 원문 code로 보존하되 검증되지 않은 한글명을 합성하지 않는다. 화면 한글 업종명은
  스캐너의 exact KIS taxonomy cache에서 검증된 경우만 연결하고, 없으면 code만 표시한다(D-042, D-046).
- [x] Naver News 검색을 종목분석 news section에 PIT-safe하게 연결하고 자격증명 부재, 검증된 0건,
  provider 실패를 각각 `UNSUPPORTED`, `LIVE` empty, `BROKEN`으로 구분한다.
- [x] `QuickAnalysisView`와 `FullAnalysisView`를 같은 `CompanyAnalysis` revision에서 순수 projection으로
  만든다. 요약 생성 중 provider 호출·재무 재계산·별도 점수 생성을 금지하는 계약 테스트를 추가한다.
- [x] `TradingScenarioView`는 scenario ID, analysis identity, Research 상태, 진입조건, 무효화, 목표, expiry,
  미충족 confirmation과 evidence revision을 반환한다. 자동매매 미연결 상태는 `NOT_ARMED`이며 RiskGate·
  주문 상태를 합성하지 않는다. `CompanyAnalysis` 안에 진입·목표를 중복 저장하지 않는다. 신규 evaluation은
  matcher confirmation과 `predicate_refs.v1`을 보존하고, 구 evaluation은 `LEGACY_MISSING`으로 구분한다.
- [x] `ScenarioMatchSet`은 같은 candidate evidence에 대해 `SUPPORTED` 시나리오와
  `REJECTED(reason/evidence)` 대안을 모두 반환한다. 각 지원 시나리오는 독립 scenario ID와 좌표를 가지며,
  Desk가 점수나 우선순위를 새로 만들지 않는다. 실행 충돌 처리는 확정된 conflict policy만 소비한다.
- [x] 각 `ScenarioHypothesis`에 versioned strategy ID, machine-readable confirmation/invalidation/timeout
  predicate, leg plan, freshness requirement를 필수화하고 직렬화 round-trip과 결측 거부를 검증한다. 향후
  `ApprovedScenarioManifest`가 이 ID/revision을 pin할 수 있어야 하며 UI 텍스트는 입력 필드가 아니다.
- [x] `InstrumentWorkspace`가 `CompanyAnalysis`, exact `ChartSeries`, 현재 watchlist membership, 후보
  provenance, 영속 scenario evaluation reference와 수동 외부포지션 reference를 analysis
  `evidence_set_id` anchor 아래 조립한다. 정본 payload는 복제하지 않고 ID만 보유하며, 같은 symbol의 다른
  bar/analysis/candidate/scenario/position은 fail-closed 오류로 제외한다. 실제 Toss adapter와 계좌 snapshot
  producer는 작업 12 승인 전이므로 수동 외부포지션은 현재 `EXTERNAL_UNLINKED`만 지원한다.
- [x] 최신 후보에만 적용되는 Discord 브리핑 로직을 `AnalyzeSymbol`로 추출하되, 회사 설명과 재무를
  후보 점수의 해설로 축소하지 않는다.
- [x] 최신 후보 파일에 없는 지원시장 종목도 기업분석은 가능하게 한다. 시나리오는 기존 match set을 읽거나
  명시적 `EVALUATE_SCENARIOS` 요청으로 같은 matcher를 실행하며, 필수 evidence가 없으면 좌표를 합성하지
  않고 `REJECTED`와 사유를 반환한다. `/`는 저장 분석이 있으면 새 job을 중복 생성하지 않고 그 분석을 열며,
  전체 종목분석에서 `[A]` 평가요청과 `[W]` analysis-only 워치리스트 등록을 수행할 수 있다.
- [x] 기존 KIS 5종 원본을 기간별로 정규화해 매출액·영업이익·당기순이익·자산총계·자본금·ROA·
  부채비율·유동비율·매출총이익률·EPS와 YoY를 표시한다. 통화·단위·연간/분기·연결/별도·coverage·proxy를
  필수 필드로 둔다.
- [x] DART `company.json`과 `fnlttSinglAcntAll.json`의 순수 파서·상태코드 분기·일/보고서 단위 캐시를
  구현하고 `rcept_no/reprt_code/bsns_year/fs_div/currency`를 provenance로 보존한다.
- [x] 스캐너 Piotroski 입력에 DART 현금흐름을 연결한다. 같은 기간·범위·통화·단위가 검증된 DART 재무
  묶음만 독립 입력으로 사용하고 KIS/DART 기간이 다르면 합치지 않으며, DART CFO가 없을 때만 기존
  영업이익 proxy와 `proxy_used`를 유지한다.
- [x] 사업설명은 검증된 DART 보고서 근거가 있는 문장만 저장하고 문장별 접수번호를 연결한다. 근거 없는
  경쟁력·전망·매출구성은 생성하지 않고 `UNSUPPORTED`로 둔다.
- [x] 기존 스캐너·레벨·시나리오 템플릿·브리핑 입력을 재사용하고 Desk에 전략 조건이나 재무 계산을 복제하지 않는다.
- [x] 자동 판단에 사용한 bar revision을 `ChartSeries.bar_set_id`로 보존한다. 독립 pykrx fetch인 현행
  `dashboard/stock_chart_reader.py`는 공통 계약 consumer로 전환하고, 전환 전 응답은
  `VISUAL_REFERENCE_ONLY`로 표시해 자동매매와 같은 봉인 것처럼 보이지 않게 한다.
- [x] 현재 curses + Rich를 유지한 채 Plotext bounded-render spike를 수행한다. 최소/일반/와이드 크기,
  resize, NO_COLOR, 한글 폭, 200봉 렌더 지연 기준을 모두 통과할 때만 dependency를 채택하고 결과를
  decision record로 남긴다. 불통과면 순수 Rich/Unicode 캔들 렌더러로 닫는다.
- [x] `[C]` 터미널 차트와 `[B]` localhost 정밀 차트가 동일 bar/scenario/position overlay identity를
  사용함을 계약 테스트로 증명한다. 활성 시나리오나 로컬 thesis가 없으면 overlay를 합성하지 않는다.
  후보의 복수 Research scenario는 exact `candidate_id/match_set_id`, 평가 시나리오는 exact
  `scenario_id/revision`, 포지션은 exact `position_id/originating_scenario_id/revision/bar_revision`을
  사용한다. originating pin이 없으면 명시적으로 미표시하며 심볼 기준 추정 조인을 금지한다.
- [x] 후보 종목 분석과 검색 종목 분석은 동일 `CompanyAnalysis` producer·job·receipt 계약을 사용한다.
  검색 종목은 worker 실행시각에 account-less KIS market section을 취득하고, 후보 종목은 스캔 당시의
  `bar_revision/current_price/as-of`를 exact pin해 KIS 설정 조회·인증·재조회를 생략한다. DART 재무·공시는
  두 경로 모두 worker 실행시각 PIT로 취득하므로 후보의 과거 scan PIT로 backdate했다고 표시하지 않는다.
  후보 시장근거가 worker 시점에 `STALE`이면 분석 저장은 허용하되 AUTO evaluation nomination은 거부한다.
- [x] 비후보 종목의 필수 원천이 없거나 stale이면 점수를 합성하지 않고 `UNSUPPORTED` 또는 `STALE`과
  빠진 capability를 반환한다.
- [x] DISCOVER/WATCHLIST의 `Enter`는 해당 컨텍스트 요약, AUTO의 `Enter`는 자동매매 상세,
  POSITIONS의 `Enter`는 포지션 상세를 연다. `D`는 전체분석, `[1~6]`은 전체분석 local tab, `S`는
  선택/원 시나리오, `P`는 포지션, `C`는 exact bar 차트로 고정한다. `Esc`는 전체분석→컨텍스트 상세→목록
  순으로 돌아오며 `[A]`는 작업 6의 평가후보 요청만 생성한다는 키보드·경계 테스트를 둔다.

현재 `/` 입력은 6자리 KR 종목코드의 `PENDING` job만 저장하며 Desk 프로세스 안에서는 provider 호출이
발생하지 않는다. `scripts/analyze_stock.py --next-pending` 또는 `--request-id`가 동일
`produce_kr_company_analysis()`를 실행하고 `RUNNING -> SUCCEEDED | FAILED` receipt를 surface에 투영한다.
계정 필드가 있는 client는 DART/KIS 호출 전에 거부하며 실패 detail에는 provider exception 문자열이나
자격증명을 저장하지 않는다. 2026-07-30 격리 실데이터 인수에서 삼성전자 `analysis-job-live-005930`이
`analysis_418b8bd94650a300d2482d0a`로 종료됐고, DART 기업개황·2023~2025 연결재무·최근 공시와 KIS
현재가·일봉이 같은 PIT cutoff로 저장됐다. 주문 호출은 0건, 추가 시장 enrichment는 `NOT_REQUESTED`였다.
증거는 `docs/superpowers/evidence/2026-07-30-stock-desk-analysis-job-live/`에 둔다. 이 실데이터 probe 당시에는
사업보고서 문장과 뉴스가 `UNSUPPORTED`였다. 이후 사업보고서 문장은 D-037, 뉴스는 D-041의 결정론적
파서·생산자·Desk 배선을 계약 fixture로 검증했지만 두 provider 모두 새 실데이터 probe는 아직 수행하지
않았다. 자격증명이 없으면 계속 `UNSUPPORTED`이며 두 섹션 모두 종목명이나 LLM으로 합성하지 않는다.
AUTO 평가 지정은 같은 symbol이라는 이유로 분석을 붙이지 않는다. candidate `bar_revision`이 선택 scenario의
`evidence_keys`에 있고 `CompanyAnalysis.market_snapshot.bar_revision`과도 정확히 같을 때만 evaluation
request를 만들며, 분석의 `price_bars` health도 `LIVE`여야 한다. 셋 중 하나라도 없거나 다르거나 시장근거가
stale이면 주문 전 단계에서 `REJECTED`한다. DISCOVER의 `[I]`는 이 정합성을 만들기 위해 candidate pin을
영속 job에 저장하며, worker CLI도 pinned job에서는 KIS quote 설정과 인증을 전혀 시작하지 않는다.
`instrument_workspaces` surface는 이 identity chain을 사람 화면에도 그대로 투영한다. workspace section이
존재하는 snapshot에서 Desk는 symbol fallback을 사용하지 않으며 exact candidate/analysis/scenario/position
reference가 없으면 Research 연결을 비우고 `CANDIDATE_BAR_MISMATCH`, `SCENARIO_EVIDENCE_MISMATCH`,
`POSITION_SCENARIO_MISMATCH` 같은 오류 코드를 표시한다.

### 작업 4: 영속 워치리스트 명령과 상태 전환 알림

**대상 파일:**

- 생성: `surface/desk/commands.py`
- 생성: `trade/infra/surface_command_receipts.py`
- 수정: `trade/infra/surface_intake.py`
- 수정: `trade/strategy/watchlist.py`
- 수정: `trade/infra/surface_export.py`
- 수정: `surface/desk/tui.py`
- 생성: `tests/unit/test_stock_desk_commands.py`
- 수정: `tests/unit/test_watchlist.py`

- [x] 기존 Discord marker의 best-effort-once·실패 marker drop 의미는 유지하고, marker를 명령 정본으로
  사용하지 않는다. Desk는 marker 생성 전에 별도 receipt 원장에 `request_id/action/actor/created_at`과
  `PENDING`을 원자적으로 영속한다. `PENDING` 영속 실패 시 marker를 만들지 않는다.
- [x] 소비자는 `PENDING -> APPLIED | REJECTED | DROPPED` terminal receipt를 별도 원장에 남기고 동일
  request ID의 중복 적용을 차단한다. receipt 영속 실패는 성공으로 표시하지 않고 intake 재시도 대상으로 둔다.
- [x] 직접 매매 없이 워치리스트 등록·제거·메모·사용자 분류를 지원한다. 자동매매 평가 후보 지정은 이
  작업에 포함하지 않고 작업 6의 별도 명령으로만 둔다.
- [x] 자동 스캔 및 Desk 수동 등록은 최초 candidate/analysis/evidence/scenario/position identity를
  `WatchlistRegistrationProvenance`로 receipt와 membership 원장에 보존한다. 재확인 touch가 최초 근거를
  새 스캔으로 덮지 않으며 워치리스트 상세과 InstrumentWorkspace에서 같은 참조를 읽는다.
- [x] 현재 membership에 따라 add/remove action을 단일 토글로 제공한다. 이미 적용된 요청은 멱등 receipt로
  닫고, 화면 optimistic update 대신 생산자가 내보낸 새 revision을 채택한 뒤에만 상태를 바꾼다.
- [x] 활성 시나리오가 있는 종목 제거는 `REMOVE_WATCHLIST_ONLY`와 별도 `REQUEST_EVALUATION_CANCEL`을
  분리한다. 워치리스트 제거만으로 시나리오·포지션·주문 effect를 취소하지 않는 테스트를 추가한다.
- [x] 진입 구간 접근·셋업 확인·무효화·stale·제거 같은 상태 전환 사실을 발생시킨다. scenario queue의
  `APPROACH/RETEST_ARMED/IN_BAND → WATCHING`, `TRIGGERED → READY`, `ABORTED → INVALIDATED`, pinned
  expiry와 exact position lineage의 `ENTERED`를 durable evaluation timeline에 기록한다. 워치리스트는 자동
  stale/block-risk/시나리오 abort 및 수동 제거가 기록한 `removed_at/reason`을 등록 provenance와 함께
  `watchlist_transition_events`로 내보내되 가격·추정 시각을 사건에 섞지 않는다.
- [x] 재시작 후에도 영속 처리 결과를 읽어 명령 상태와 알림 사유를 표시한다.
- [x] 처리 제한시간을 넘긴 `PENDING`은 자동 재제출하지 않고 `UNKNOWN`으로 투영하며 운영자가 같은
  request ID의 원장·효과를 대조할 수 있게 한다.

### 작업 5: 단순 문장이 아닌 증거 기반 KR 브리핑과 공통 출력 계약

**대상 파일:**

- 수정: `trade/observe/market_context/interpretation_brief.py`
- 수정: `trade/infra/surface_export.py`
- 생성: `trade/application/build_market_brief.py`
- 수정: `surface/desk/tui.py`
- 수정: `tests/unit/test_interpretation_brief.py`
- 후속 수정: `tests/unit/test_us_market_brief.py`

- [x] 공통 `MarketBrief`에 `PREMARKET|INTRADAY|POSTMARKET`, market/session date/sequence/data cutoff,
  source snapshot IDs, previous/supersedes identity와 섹션별 health를 정의한다.
- [x] 장전은 전일·밤사이·예정 이벤트·최신 후보/관심계획, 장중은 breadth·섹터·수급·후보/시나리오 변화,
  장마감은 확정 종가·후보/시나리오 결과·관심 변화·다음 날 이월을 각각 독립 fixture로 검증한다.
  장전 계획·장중 breadth/sector·장마감 close/carry fixture와 durable 후보/시나리오 변화·결과,
  당일 워치리스트 등록·제거 변화/결과 fixture를 구현했다. 워치리스트 사건은 `effective_date`가 브리핑
  `session_date`와 같은 것만 포함해 과거 등록을 매일 반복하지 않는다. 장중 수급은 보드별 실제 선택
  provider와 마지막 완료 수급 거래일이 모두 있는 `market_flows`만 사용하고 결손·stale health를 별도
  fixture로 검증한다.
- [x] 장중 복수 생성본을 덮어쓰지 않고 sequence로 보존한다. 아직 생성되지 않은 종류는 이전 날짜 결과를
  재사용하지 않고 `NOT_PRODUCED`와 마지막 정상 생성 시각을 반환한다.
- [x] one-shot surface export가 새 kind brief를 archive한 뒤 같은 atomic output에 즉시 재투영한다. embedded
  archive를 source digest에서 제외해 자기참조를 막고, 재구성한 brief의 research source ID가 persisted
  snapshot과 같은지 검증한다.
- [x] BRIEFING 한 페이지 안에서 장전·장중 이력·장마감 local tab과 날짜 이동을 제공한다. 각 fixture에서
  다른 종류의 필드를 섞지 않고, 선택한 `briefing_id/data_cutoff/source_snapshot_ids`를 근거 화면까지
  유지하는 키보드·projection 테스트를 추가한다.
- [x] KR 출력 계약을 먼저 닫고, 미장 데이터 어댑터 연결은 작업 11의 별도 `us_flow` 후속으로 둔다.
- [x] 섹션별로 미지원 provider capability와 stale evidence를 명시한다.
- [x] 모든 브리핑 문장을 실제 사용한 후보·시장 사실과 연결한다.

### 작업 6: Shadow 자동매매 후보 지정과 판단 타임라인

**대상 파일:**

- 생성: `trade/application/nominate_candidate.py`
- 생성: `trade/application/build_auto_detail.py`
- 수정: `trade/entry/scenario_queue.py`
- 수정: `trade/infra/surface_intake.py`
- 수정: `trade/infra/surface_export.py`
- 수정: `surface/desk/tui.py`
- 생성: `tests/unit/test_nominate_candidate.py`
- 생성: `tests/unit/test_auto_detail.py`
- 수정: `tests/unit/test_scenario_queue.py`

- [x] 운영자가 지정한 후보를 주문 요청이 아닌 타입화된 시나리오 평가 요청으로 변환한다.
- [x] 현재 분석 identity·시나리오 좌표·만료·무효화·데이터 품질을 필수 입력으로 요구한다.
- [x] `REQUESTED -> WATCHING -> READY -> ENTERED | REJECTED | EXPIRED | INVALIDATED` 상태와 정확한
  게이트 사유·증거 revision을 표시한다.
- [x] `watching/entered` 합계만 보여주지 않고 `REJECTED/EXPIRED/INVALIDATED`를 별도 레인으로 내보낸다.
  생산 원장이 아직 해당 상태를 제공하지 않으면 빈 목록이 아니라 `UNSUPPORTED`로 표시한다.
- [x] AUTO 목록은 현재가·price as-of/health, 지원/탈락 시나리오 수, 대표 `entry_band`와 거리,
  포지션 존재 여부를 표시한다. stale 가격에는 거리·현재 R을 합성하지 않는다.
- [x] `BuildAutoDetail`은 동일 execution group의 scenario cohort, winner/suppression 사유, 선택 포지션의
  `originating_scenario_id`, `entry_band`와 `actual_avg_entry`, leg·stop·target, 판단이력을 조립한다.
  형제 시나리오 좌표가 포지션 관리 projection에 섞이지 않는 계약 테스트를 추가한다.
- [x] AUTO의 `Enter`는 자동매매 상세, `D`는 전체 종목분석, `S`는 선택 시나리오, `P`는 포지션, `C`는
  동일 bar identity 차트를 연다. 제목·뒤로가기·position 없음·복수 scenario·stale fixture를 검증한다.
- [x] AUTO `Enter`에도 목록과 동일한 현재가·price as-of·health·진입구간 거리를 운반한다. stale mark는
  현재가 자체만 표시하고 거리를 합성하지 않는다.
- [ ] 계획 1R의 equity/risk-budget 입력과 강등·loose-entry 사유 영속은 각각 `flow_V2/PLAN.md`의
  SH-4.3-plan-sizing·SH-3.0d 소유 작업에서 닫는다. Desk는 그 영속 결과만 표시하며 코어 결함을 복제해
  우회하지 않는다.
- [ ] 동일 후보의 강제 재평가 요청은 기본 지정·receipt·멱등 계약이 운영 채택된 뒤 P2 후속으로 둔다.
  후속 구현도 현재 analysis identity가 stale이면 `REJECTED`로 닫고 새 점수를 합성하지 않는다.
- [ ] 승인된 후보가 기존 RiskGate와 Shadow 실행 경로를 반드시 통과함을 증명한다.

### 작업 7: 포지션 관리 데스크와 거래 영화

**대상 파일:**

- 수정: `trade/infra/surface_export.py`
- 생성: `trade/application/build_trade_timeline.py`
- 수정: `surface/desk/tui.py`
- 생성: `tests/unit/test_trade_timeline.py`
- 수정: `tests/unit/test_position_manager.py`

- [x] 진입 leg·현재 stop 값의 영속 출처·목표 정책·현재 R·MFE/MAE·thesis pin·대기 중 effect를 표시한다.
  비용과 stop을 산출한 세부 rule source는 현재 원장에 없으므로 `UNSUPPORTED`로 표시하며 합성하지 않는다.
- [x] 각 bot position은 하나의 `originating_scenario_id/revision`을 필수로 pin하고, AUTO 상세에서 같은
  symbol의 형제 scenario를 표시하더라도 해당 포지션의 stop·target·관리정책으로 사용할 수 없게 한다.
- [x] POSITIONS의 `Enter`는 포지션 상세, `T`는 거래영화, `D`는 종목분석, `S`는 원 시나리오, `C`는
  차트로 고정한다. bot position과 `MANUAL_EXTERNAL` 각각의 비활성 키·뒤로가기 fixture를 검증한다.
- [x] POSITIONS 목록은 현재가·실제 평균진입가·원 시나리오 ID/revision을 함께 표시하고, `Enter` 상세에는
  계획 진입구간과 원 시나리오 playbook·stop·target 요약을 명시한다. 형제 시나리오 좌표는 포함하지 않는다.
- [x] 유지·증량·감축·보호·청산 판단마다 선택 결과와 검토했으나 선택하지 않은 대안·거부 사유를
  이벤트로 남긴다.
- [x] 투영 과정에서 stop 단조성·잔여 수량·소유권·1R parity를 보존한다.
- [x] 로그 텍스트를 역추정하지 않고 `trade_events`·closed ledger·시나리오 영속 이벤트로만 선택 가능한
  거래 영화를 구성한다. 필수 이벤트가 없으면 추정하지 않고 `MISSING`과 빠진 이벤트 종류를 표시한다.
- [x] POSITIONS를 `BOT_SHADOW`와 `MANUAL_EXTERNAL` lane으로 나누는 공통 projection을 정의하되,
  토스 API 배선은 작업 12 전까지 `NOT_WIRED`로 표시한다. 같은 symbol의 두 lane을 합산하지 않는다.
- [x] 동일 symbol을 두 lane에 동시에 둔 통합 fixture로 bot 쪽 pin된 시나리오·계획 진입가와 manual 쪽
  실제 평균가·현재가·operator thesis·`ADVISORY_ONLY` 제안을 각각 실제 목록/상세 renderer까지 검증했다.
  캡처 manifest와 화면은
  `docs/superpowers/evidence/2026-07-30-position-review-acceptance/`에 고정한다.

현재 신규 shadow/live 진입은 `originating_scenario_id/revision/bar_revision`을 함께 각인하고 AUTO·POSITIONS가
정확한 identity로만 조인한다. 구 포지션은 호환 복원 때문에 세 필드가 모두 없는 상태를 허용하되 화면에서
`MISSING`으로 드러낸다. 관리 코어는 실제로 평가한 게이트만 `reviewed_alternatives`에 기록하고 선택 행동과
거부 사유를 `MANAGE_DECISION` 이벤트로 live/shadow 거래 원장에 보존한다. 거래 영화는 이 원장을 그대로
표시하며 조기 반환 뒤의 미평가 대안은 합성하지 않는다.
Live 포지션의 거래 영화는 runner `run_id`를 거래 ID로 추정하지 않고 entry order ID인
`journal_trade_id`만 사용한다. 구 포지션에 이 필드가 없으면 거래 영화를 합성하지 않고 `MISSING`으로 둔다.

### 작업 8: 런타임 제어면과 health 증명

**대상 파일:**

- 생성: `trade/infra/runtime/control_requests.py`
- 수정: `trade/infra/runtime/runtime_manifest.py`
- 수정: `trade/infra/runtime/runtime_watchdog.py`
- 수정: `scripts/restart_bot.sh`
- 수정: `trade/infra/surface_export.py`
- 수정: `surface/desk/tui.py`
- 수정: `tests/unit/test_runtime_manifest.py`
- 수정: `tests/unit/test_runtime_watchdog.py`
- 수정: `tests/unit/test_stock_desk_commands.py`

- [x] 런타임 identity에 code/config/schema/dependency/strategy-roster digest를 추가한다.
- [x] 타입화된 `START_ENGINE/STOP_ENGINE/STATUS/ARM_ENTRY_COHORT/DISARM_ENTRY` 요청과 terminal receipt
  상태를 정의한다. ARM payload는 `scan_run_id`, 명시적 `scenario_ids`, evidence revision, expiry를 요구한다.
- [x] TUI는 PID signal·`scripts/restart_bot.sh`·launchd를 직접 호출하지 않는다. `control_requests.py`의
  단일 소비자가 기존 manifest `desired_state`와 watchdog 감독 경로를 통해서만 통제한다.
- [x] TUI 프로세스와 봇 프로세스를 분리해 화면 종료가 봇 종료를 뜻하지 않게 한다.
- [x] 종료·재시작 전 확인을 요구하고 PID·boot ID·desired state·observed state·통제된 복구 결과를
  표시한다.
- [x] `DISARM_ENTRY`는 신규진입만 즉시 차단하고 보유 관리·보호·청산을 멈추지 않는다. open position 또는
  working order가 있으면 `STOP_ENGINE`을 거부하거나 `MANAGE_ONLY`로 강등하는 회귀 테스트를 추가한다.
- [x] 새 scan run이 기존 ARM 범위를 자동 확장하지 않으며 stale/revision mismatch scenario를 실행하지
  못하는 cohort pinning 테스트를 추가한다.
- [ ] 운영 완료를 주장하기 전에 저장소의 launch 설정·실제 설치 상태·watchdog 상태·manifest를 함께
  대조한다.
- [x] SYSTEM에 마지막 scan slot의 `completed/gave_up/missing_marker`, 마지막 정상 시각과 alert receipt를
  표시한다. 생산 증거가 없으면 성공이나 정상으로 추론하지 않고 `NOT_OBSERVED`로 표시한다.
- [x] 감독 단일경로·권한·receipt 계약이 구현되기 전에는 START/STOP/RESTART를 `NOT WIRED`로 유지하고
  키 입력만으로 실행 가능한 가짜 버튼을 만들지 않는다.

현재 `runtime_control/requests`와 `runtime_control/receipts`는 기존 shadow 수동청산용
`control_requests`와 분리돼 있다. Desk는 PID signal·launchd·restart script 권한을 갖지 않으며 SYSTEM은
manifest의 PID/boot ID/desired state/identity digest와 heartbeat 기반 observed state, watchdog 마지막 결과를
표시한다. `STOP_ENGINE`은 현재 포지션·working-order 수가 증명되지 않으면 `REJECTED`, 노출이 있으면 신규진입을
먼저 disarm한 뒤 `MANAGE_ONLY`로 강등한다. watchdog 단일 소비자는 shadow의 partitioned durable book에서
포지션·pending limit·plan 수를 증명하고, flat STOP은 exact PID/boot identity에 graceful SIGINT 후 실제 소멸을
확인해야 terminal receipt를 쓴다. START도 새 boot ID 생존 확인 전에는 성공이 아니다. 다만 live working SELL은
로컬 runtime state만으로 증명할 수 없어 live STOP을 fail-closed 거부한다. ARM은 exact
`scan_run_id/match_set_id/scenario_id/scenario_revision/valid_until` cohort 실행 게이트를 observe/live 양쪽
fire marker 직전에 공유하며, Desk 키는 확인 뒤 요청만 저장한다. SYSTEM의 START/STOP/STATUS/DISARM은
supervisor terminal receipt 전에는 상태 변경으로 표시하지 않는다. 손상된 control request는 신규 통제를
fail-closed 차단하되 watchdog health 감독 자체를 중단시키지 않는다. scan alert는 현재 `REQUESTED` 사실만
있고 실제 전송 terminal receipt와 아직 조인되지 않았으므로 해당 인수 항목은 미완료다.

### 작업 9: LAB Replay·백테스트 실행기

**대상 파일:**

- 생성: `trade/application/run_experiment.py`
- 생성: `trade/shared/contracts/experiment.py`
- 재사용: `trade/learn/measurement/historical_replay.py`
- 재사용: `trade/learn/measurement/manage_resim_replay.py`
- 재사용: `trade/shared/quant/backtest.py`
- 생성: `scripts/run_stock_lab.py`
- 수정: `surface/desk/tui.py`
- 생성: `tests/unit/test_run_experiment.py`

- [x] 전략·시나리오·관리 manifest를 입력받고 실행 전 필수 데이터셋을 검증한다.
- [x] Shadow와 같은 판단 계약을 사용한다. 어댑터는 달라도 되지만 전략 로직은 달라지면 안 된다.
- [x] 1차 범위는 기존 `historical_replay`·`manage_resim_replay`·비용 모델을 호출하는 CLI와 영속 receipt,
  불변 experiment identity·coverage·lookahead 방지 증명까지다.
- [x] walk-forward·거래별 영화·반사실 포지션관리 비교의 전면 UI는 1차 LAB receipt가 실제 운영 채택된
  뒤 P2 후속으로 분리한다.
- [x] 실험은 별도 프로세스에서 실행해 Desk 반응성을 유지하고 진행률·결과는 영속 receipt로 표시한다.

LAB 요청은 candidate 파일 digest/size, PIT cutoff, strategy/scenario/manage revision, 실행 파라미터로
content-addressed `experiment_id`를 만들며 실행 직전 digest race와 미래 생성 데이터를 다시 거부한다.
별도 `scripts/run_stock_lab.py` worker만 기존 `manage_resim_replay.load_and_replay`를 호출하고 Desk는
worker/subprocess 권한 없이 surface snapshot의 `PENDING/VALIDATING/RUNNING/COMPLETED/FAILED` 진행 상태와
terminal result만 읽는다. 전면 walk-forward UI는 계획대로 후속 범위이며 현재 제공한다고 표시하지 않는다.

### 작업 10: 선택형 요청 기반 AI 브리핑

**대상 파일:**

- 생성: `trade/application/explain_snapshot.py`
- 수정: `surface/desk/tui.py`
- 수정: `surface/discord/bot/commands/ops.py`
- 생성: `tests/unit/test_explain_snapshot.py`

- [x] 대표님이 명시적으로 요청할 때만 LLM을 호출한다.
- [x] snapshot 섹션을 출처로 갖는 redaction·크기 제한·불변 사실만 입력으로 제공한다.
- [x] model/prompt/input digest·응답 시간·실패 종류를 기록하고 생성 문장을 신호로 사용하지 않는다.
- [x] 모델을 사용할 수 없으면 결정론적 브리핑으로 대체한다.

공통 `explain_snapshot`은 surface snapshot의 명시 whitelist만 최대 32KB로 직렬화하고 secret-shaped key,
과도한 깊이·목록·문자열을 경계에서 제거한다. 모든 명시 요청은 model/prompt/input digest, duration,
failure kind, source snapshot 시각과 `trade_inert=true` terminal receipt를 남긴다. TUI는 `E` 확인 뒤에만
요청하며 모델 client를 보유하지 않아 결정론적 fallback을 사용한다. Discord `/brief`의 기존 선택형 Ollama도
같은 감사 경계를 거치고, 모델 미사용·장애 시 기존 결정론적 7섹션만 표시한다. 이 영수증은 surface에만
투영되며 scanner/scenario/risk/order 모듈에서 소비하지 않는다.

### 작업 11: KR 최종 인수검증과 별도 미장 후속

**대상 파일:**

- 후속 수정: `us_flow/plan.md`
- 후속 수정: 작업 3·5에서 선택한 시장별 어댑터
- 증거 확보 후 수정: `PHASES.md`
- P0 SH 증거 확보 후에만 수정: `flow_V2/PLAN.md`
- 생성: `tests/integration/test_stock_desk_workflow.py`

- [x] KR 운영 흐름과 오류·stale 경로에 대해 끝→끝 오프라인 fixture를 실행한다.
- [x] 미장 어댑터는 KR 최종 인수의 필수 조건에서 제외하고 `us_flow/plan.md`의 별도 보류 트랙으로 둔다.
- [ ] 후속 착수 시 미장 현재가·이력·세션·달력·비용·뉴스·섹터 어댑터를 공통 Desk 출력 계약에 연결하되,
  시장별 세션과 비용 규칙을 검증하고 국장 가정을 복사하지 않는다.
- [x] 실주문을 활성화하지 않은 상태에서 범위가 제한된 실데이터 데스크 probe를 실행한다.
- [x] 최소·일반·와이드 터미널 크기의 화면 캡처를 남긴다.
- [x] KR Research Desk의 오프라인 fixture·제한 실데이터 read-only probe·반응형 화면 증거를 Phase 2 게이트와
  1:1 대조한 뒤 Phase 문서를 갱신한다.
- [ ] launch/watchdog/runtime 실제 채택과 일상 자동운영 준비 판정은 봇이 의도적으로 꺼진 현재 완료로
  주장하지 않으며 Phase 4 승인 뒤 저장소·설치본·live manifest를 함께 대조한다.

오프라인 인수 `tests/integration/test_stock_desk_workflow.py`는 공통 KR matcher의 복수 지원 시나리오,
evaluation 원장, 첫 READY 시나리오, exact ARM revision validator, AUTO list/detail과 44x10·90x24·160x40
bounded render를 한 흐름으로 검증한다. 전체 unit+integration 및 ruff/aibrain gate는 통과했고 실제
snapshot 기반 터미널 캡처와 설치상태 읽기 전용 감사까지 수행했다. 계좌 필드가 구조적으로 없는
`KIS_QUOTE_*` 분리 config로 삼성전자 한 종목의 현재가·일봉을 조회해
`ChartSeries -> CompanyAnalysis -> surface snapshot -> Desk`를 통과시키는 제한 실데이터 probe도 수행했다.
주문·잔고·계좌 호출은 0건이며 격리 evidence에 `LIVE_PROBE_ONLY`로 표시했다. 이 증거와 전체 오프라인
acceptance matrix로 Phase 2 구현 게이트는 닫았다. launch/watchdog/runtime의 새 코드 실제 채택 증거는
없으므로 Phase 4 자동운영 준비 판정은 갱신하지 않는다.

현재 실제 snapshot 캡처와 설치상태 읽기 전용 감사는
`docs/superpowers/evidence/2026-07-30-stock-desk-current/`에 source/capture digest와 함께 남겼다.
캡처는 STALE·AUTO/포지션 0건·runtime `NOT_OBSERVED`를 정직하게 표시한다. launchctl의 STOCKBOT
override는 모두 disabled지만 설치본에는 삭제된 scan plist 3개와 구 `v3_discord.main`을 가리키는 Discord
봇 plist가 남아 있다. 활성화 전 설치본 수렴이 필요하므로 Phase 4 운영 채택 항목은 계속 미완료다.
제한 실데이터 probe의 redacted receipt·격리 snapshot·Desk 화면은
`docs/superpowers/evidence/2026-07-30-stock-desk-live-probe/`에 남겼다.

### 작업 12: 선택형 토스 수동포지션 격리 동기화

**착수 전제:** 작업 11의 KR 인수와 별개다. 토스증권 계좌와 공식 Open API 사전 신청·승인이 준비되고,
대표님의 자격증명 격리 설계·등록 IP·운영 방식에 대한 명시 승인을 받은 뒤 P3-B로 착수한다. 이 계획만으로
env 변경이나 launchd 설치를 하지 않는다.

**2026-07-30 공식 문서 재검증:** canonical source는 토스증권 OpenAPI `1.2.5` JSON이며 계좌 목록은
`GET /api/v1/accounts`(`ACCOUNT`, 문서상 1 TPS), 보유 주식은 `GET /api/v1/holdings`(`ASSET`, 문서상
5 TPS)다. holdings는 OAuth bearer 외에 `X-Tossinvest-Account`가 필요하고 미등록 허용 IP 호출은 403으로
차단된다. 실제 호출 한도는 응답 `X-RateLimit-Limit/Remaining/Reset`과 429 `Retry-After`를 우선한다.
공식 스펙은 account enum unknown 허용을 명시하고 holdings의 quantity/price/P&L/cost를 decimal string으로
정의하므로 float 변환을 금지한다. 근거: `https://developers.tossinvest.com/llms.txt`,
`https://openapi.tossinvest.com/openapi-docs/overview.md`,
`https://openapi.tossinvest.com/openapi-docs/latest/openapi.json`.

**2026-07-30 구현 및 제한 실계좌 검증 상태:** 공식 JSON 전체 SHA256
`0f2cb7ef938fe1c50b7d69348705632ad488ea68d63fc762847f6c9485a3a111`과 accounts/holdings 계약 fixture를
pin했다. typed GET-only client, OAuth token cache, Decimal contract, pseudonymous snapshot, diff receipt,
Surface `MANUAL_EXTERNAL` lane, 로컬 annotation과 advisory-only `PositionReview`는 무네트워크 fixture로
구현했다. 이후 대표님 승인 아래 전용 `0600` env와 salt, 등록 허용 IP, `accountSeq=1`을 확인하고
token POST → accounts GET → holdings GET one-shot을 실행했다. attempt는 `SUCCEEDED`, 요청 path는 허용된
세 개뿐이고 `order_endpoint_calls=0`이며, 발행된 `LIVE` snapshot의 당시 포지션은 0개였다. credential-free
Desk 재투영도 완료했고 저장 산출물에 원계좌번호·token·client credential이 없음을 검사했다. 스케줄 설치와
자동매매 소비·운영 채택은 계속 미완료이며 별도 승인 대상이다. 실검증 증거는
[Toss live read-only probe](../evidence/2026-07-30-toss-live-readonly-probe.md)에 남긴다.
이 오프라인 구현 중 ownership 분리와 비실행 PositionReview 표시는 Phase 2 Workstation 수용 게이트를
충족한다. 반면 실제 OAuth holdings probe와 운영 채택은 Phase 3 완료 게이트로만 판정하며, 이를 이유로
Phase 2를 미완료 상태에 두지 않는다.

**대상 파일:**

- 생성: `trade/shared/contracts/external_broker_snapshot.py`
- 생성: `trade/integrations/toss/read_only_client.py`
- 생성: `trade/integrations/toss/sync_positions.py`
- 생성: `trade/application/review_external_position.py`
- 생성: `trade/infra/external_position_annotations.py`
- 생성: `scripts/sync_toss_positions.py`
- 생성: `scripts/refresh_stock_desk.py`
- 생성: `scripts/run_stock_desk.py`
- 수정: `trade/infra/surface_export.py`
- 수정: `surface/desk/tui.py`
- 생성: `tests/unit/test_toss_read_only_client.py`
- 생성: `tests/unit/test_toss_position_sync.py`
- 생성: `tests/unit/test_external_position_review.py`
- 생성: `tests/unit/test_sync_toss_positions_script.py`
- 생성: `tests/unit/test_refresh_stock_desk_script.py`
- 생성: `tests/unit/test_run_stock_desk.py`
- 수정: `tests/unit/test_process_boundary.py`

- [x] 공식 OpenAPI schema를 fixture로 pin하고 계좌·holdings 응답의 Decimal, 통화, marketCountry,
  비용 전/후 손익을 손실 없이 정규화한다. unknown enum은 거부하지 않고 명시 상태로 보존한다.
- [x] 계좌번호 원문은 snapshot·로그·오류에 남기지 않고 로컬 salt의 pseudonymous account ID만 내보낸다.
- [x] client의 public interface는 accounts/holdings GET만 제공하며 transport가 non-GET 및 allowlist 밖 path를
  실행 전에 거부한다. 주문/조건주문 schema·method를 import하면 실패하는 경계 테스트를 추가한다.
- [x] sync producer 실행 파일은 자격증명을 가진 별도 one-shot 프로세스로 격리하고
  `external_broker_snapshot.v1`을 atomic replace로 발행한다. Desk·Discord·자동매매 runner에는
  credential/client가 주입되지 않음을 환경·import 테스트로 고정한다. 실제 env·스케줄 설치와 운영 채택은
  제한 실계좌 probe 뒤 별도 항목으로 남긴다.
- [x] `--contract-check`는 네트워크 전에 secret file의 same-fd `O_NOFOLLOW`·mode·owner·size와 출력 경로
  쓰기 가능성을 검증한다. sync attempt는 `STARTED/COMMITTING/terminal` receipt를 남기고 금지 endpoint는
  event/snapshot commit 전 차단한다. malformed env와 terminal receipt 실패도 secret 없는 정형 상태로 닫는다.
- [x] 공식 ACCOUNT rate limit, 동적 `X-RateLimit-*`, `429 Retry-After`, 등록 IP `403`, token expiry,
  network timeout을 처리하되 마지막 snapshot을 LIVE로 연장하지 않는다.
- [x] snapshot diff `NEW/INCREASED/REDUCED/CLOSED/AVG_PRICE_CHANGED`와 sync receipt를 영속하고 재시작 뒤
  중복 event를 만들지 않는다.
- [x] 모든 토스 position을 `MANUAL_EXTERNAL/ADVISORY_ONLY`로 고정하고 기존 ownership classifier와
  rehydrate 경로가 이를 bot-owned로 채택하거나 자동청산하지 못함을 회귀 테스트한다.
- [x] 대표님이 thesis·strategy tag·stop·target·horizon을 로컬 주석으로 저장할 수 있게 하되 토스로
  전송하지 않는다. 주석이 없으면 R·stop·target을 추정하지 않고 `UNATTRIBUTED`를 표시한다.
- [x] annotation history가 손상되면 정상 미기록으로 강등하지 않고 lane·포지션 상세에
  `ANNOTATION_STORE_BROKEN`, `REVIEW/BLOCKED`를 투영한다. 격리 transport 위반은 typed 실패 receipt와
  redacted CLI JSON으로 닫는다.
- [x] canonical Desk launcher에서 봇 writer 부재 시 `[M]` 저장 직후 credential/network/MarketBrief 부작용
  없는 local Surface 재투영을 수행한다. active writer 주장은 stale snapshot에 남아 있어도 경쟁하지 않고
  defer하며, Desk package 자체에는 프로세스 제어 capability를 추가하지 않는다.
- [x] `PositionReview`는 동일 `InstrumentEvidence`를 참조한 `HOLD/REDUCE/EXIT/REVIEW` 비실행 제안과 근거,
  반대 근거, stale gate만 반환한다. 어떤 결과도 Scenario/RiskGate/Execution 입력으로 연결하지 않는다.
- [ ] 제한된 실계좌 probe는 대표님 승인 아래 holdings 조회만 수행하고, 요청 method/path·응답 redaction·
  주문 endpoint 호출 0건·Desk 표시·stale 전환 증거를 남긴다.

#### 작업 12 승인 후 제한 probe 순서

아래는 대표님이 실제 Toss 조회를 명시 승인한 뒤에만 실행한다. `TOSS_API_KEY`를 OAuth client ID나 secret로
추정·재사용하지 않는다. 전용 env는 정확히 `TOSS_CLIENT_ID`, `TOSS_CLIENT_SECRET` 두 키만 포함하고 env와
salt 모두 현재 사용자 소유 `0600` regular file이어야 한다. account sequence와 Toss 등록 허용 IP도 별도로
확정해야 한다.

```bash
# 1. 네트워크 0회 local contract check. 누락 디렉터리는 만들고 write probe 파일은 즉시 제거한다.
.venv/bin/python scripts/sync_toss_positions.py \
  --env-file env/toss-readonly.env \
  --salt-file env/toss-account.salt \
  --account-seq "$TOSS_ACCOUNT_SEQ" \
  --state-dir data/state \
  --ledger-dir data/ledger \
  --contract-check

# 2. 대표님 승인과 1번 통과 뒤에만 실제 token POST + accounts/holdings GET one-shot.
.venv/bin/python scripts/sync_toss_positions.py \
  --env-file env/toss-readonly.env \
  --salt-file env/toss-account.salt \
  --account-seq "$TOSS_ACCOUNT_SEQ" \
  --state-dir data/state \
  --ledger-dir data/ledger

# 3. 자격증명·네트워크 없는 local projection 후 Desk에서 MANUAL_EXTERNAL 확인.
.venv/bin/python scripts/refresh_stock_desk.py \
  --state-dir data/state --observe-dir data/observe \
  --ledger-dir data/ledger --learning-dir data/learning --trade-mode shadow
.venv/bin/python scripts/run_stock_desk.py
```

수용 증거는 attempt receipt의 실제 request path가 `/oauth2/token`, `/api/v1/accounts`,
`/api/v1/holdings`뿐이고 `order_endpoint_calls=0`인지, snapshot에 원계좌번호·token·client secret이 없는지,
POSITIONS의 `MANUAL_EXTERNAL/ADVISORY_ONLY`가 동일 pseudonymous account/position identity를 읽는지 확인한다.
`CONTRACT_READY`는 local contract 통과일 뿐 OAuth·등록 IP·계좌 조회 성공이 아니다. `COMMITTING`이 남으면
실패로 덮지 말고 snapshot/event identity를 대조해 commit 여부를 먼저 재조정한다.

---

## 4. 구현 규율

각 작업은 다음 순서로 수행한다.

```text
생산자와 소비자 실사
  -> 실패하는 계약 테스트 작성
  -> 가장 작은 수직 슬라이스 구현
  -> 집중 테스트 실행
  -> 인접 회귀 테스트 실행
  -> 실제 터미널 화면 확인
  -> 런타임 동작이 바뀌었다면 실제 프로세스 증거 기록
```

현재 열린 Phase 1 결함은 그 계약을 소유하는 작업에서만 흡수한다. UI 임시 문구로 숨기거나
`surface/desk` 내부에 별도 구현을 복제하지 않는다.

이 계획 이후의 실제 실행 순서는 다음과 같다.

```text
슬라이스 0: PHASES/flow PLAN 우선순위 재기준선 + 현재 diff·테스트·산출물 계보 재확정
  -> 슬라이스 1: ScanRunEvidence + CandidateEvidence + 작업 0/1 read projection
  -> 슬라이스 2: 작업 3 AnalyzeSymbol + 동일 ChartSeries
  -> 슬라이스 3: 후보×playbook ScenarioMatchSet + supported/rejected receipt
  -> 슬라이스 4: 작업 4 워치리스트 등록·제거·메모 명령+receipt
  -> 슬라이스 5: AUTO OFF 상태에서 후보→분석→시나리오→워치리스트 KR Research Desk 인수
  -> 슬라이스 6: 작업 5 브리핑 + 작업 7 ownership 분리 PositionReview + 작업 9 LAB 오프라인 인수
  -> P4 별도 승인 후 작업 6 평가후보 지정 + 기존 RiskGate/Shadow consumer 재연결·검증
  -> P4 통제면 승인 후 작업 8 자동실행 통제
  -> 요청형 AI 별도 승인 후 작업 10
  -> us_flow 별도 승인 후 미장 어댑터
  -> Phase 3 토스 Open API·격리 보안 별도 승인 후 실제 holdings probe·운영 채택
```

각 완료 판정에는 최소한 (1) 영향 테스트, (2) `test_process_boundary` Desk 가드, (3) `git diff --check`,
(4) 런타임 동작 변경 시 재기동 후 새 snapshot 채택과 다음 소비 사이클 증거가 필요하다. 실행하지 않은
probe·화면 캡처·live 채택은 통과로 기록하지 않는다.
