# STOCKBOT V3 알고리즘 시스템 통합 설계

> 작성: 2026-06-16  
> 목적: env 토글, scanner engine, provider-backed enrichment, trader activation/risk 파라미터가 따로 노는 구조를 하나의 알고리즘 실행 계약으로 정리한다.  
> 범위: 설계 계약. 구현 순서와 완료 상태는 `PHASES.md`/`docs/phases_detail.md`가 계속 권위다.

---

## 0. 현재 코드 기준 판정

대표님이 지적한 "여러 env 토글로 흩어져서 따로 노는 알고리즘"은 코드상 사실이다. 다만 모든 env를 없애면 안 된다. 현재 env에는 세 종류가 섞여 있다.

| 구분 | 예 | 처리 |
|---|---|---|
| 안전/환경 게이트 | `KILL_SWITCH_PATH`, KIS/KRX key, quote split, 실행 인자 `--system-mode` | 유지. 알고리즘 토글과 섞으면 안 됨 |
| 운영 예산/임계 | `SCAN_TOP_N`, `INTRADAY_FETCH_TOP_N`, `ORDER_CANDIDATE_SNAPSHOTS_PER_TICK`, risk/activation params | 유지하되 typed config로 묶음 |
| 알고리즘 선택 | `SCAN_DISABLED_ENGINES`, provider별 enrich 조립, `OLLAMA_ENABLED`성 display/advisor | 중앙 registry/runtime config로 통합 |

확인된 코드 사실:

- `v3_discord/scanner/engine_registry.py`에는 이미 `ENGINE_REGISTRY`와 `SCAN_DISABLED_ENGINES` 기반 `EngineToggleConfig`가 있다.
- `ALWAYS`/`DAILY_STRUCTURE` 엔진은 `v3_discord/scanner/pipeline/specialist_runner.py`의 `_ENGINES` 함수 테이블과 drift guard 테스트로 묶여 있다.
- `ENRICH` 엔진은 registry에는 등록되어 있지만 실제 실행은 `v3_discord/scanner/pipeline/scan_orchestrator.py`의 개별 provider 인자와 `if _enrich_on(...)` 분기문에 흩어져 있다.
- live provider 조립은 `v3_discord/scan_runner.py`와 `v3_discord/scanner/live_providers.py`에서 profile별 조건문으로 증가 중이다.
- trader 쪽은 candidate file만 읽고 `v3_discord`를 import하지 않는 경계 테스트가 있다. 이 경계는 유지해야 한다.
- `v3_trader/runtime/order_loop.py`는 risk/sizing/decider/manage/activation/stale params를 env에서 직접 로드한다. 이것은 주문 파라미터 배선이지 scanner engine 토글과 같은 층이 아니다.

핵심 문제:

```text
새 지표/엔진 추가
  -> EngineSpec 추가
  -> 함수 추가
  -> provider Protocol 추가
  -> scan_orchestrator 인자 추가
  -> scan_runner provider 조립 추가
  -> enrich 분기문 추가
  -> tests 별도 추가
```

이 과정이 반복되면 "함수만 추가하고 on"이 아니라 매번 오케스트레이터 시그니처와 live wiring을 손대게 된다.

---

## 1. 통합 목표

목표는 "모든 알고리즘이 바로 매매에 영향"이 아니다.

정확한 목표:

```text
pure function 추가
  -> registry에 선언
  -> profile/provider 조건에 맞으면 자동 실행
  -> candidate에는 tag/level/context로 기록
  -> 측정 전에는 ranking/entry authority 없음
  -> 측정 통과 후 명시 promotion으로만 weight/activation/entry에 연결
```

따라서 `on`의 의미를 4단계로 나눈다.

| 단계 | 의미 | 주문 영향 |
|---|---|---|
| OBSERVE_ON | tag/context만 생산 | 없음 |
| MEASURE_ON | reject/verdict/journal에 cohort로 기록 | 없음 |
| REFERENCE_ON | trader dashboard/activation context에 참고값 노출 | 직접 주문 없음 |
| TRADE_ELIGIBLE | activation/risk/entry에서 사용 가능 | 명시 promotion 필요 |

기본값은 새 알고리즘 전부 `OBSERVE_ON + MEASURE_ON`이다. `TRADE_ELIGIBLE`은 절대 자동 승격하지 않는다.

### 1.0 시스템 기본 실행 모드

STOCKBOT V3의 기본 운영 모드는 **섀도우 기록 모드**다.

이유:

- KIS 모의투자 계좌는 실제 체결/호가/잔고 재현이 완전한 시장 진실이 아니다.
- 모의계좌 기반 주문을 기본값으로 두면 호가창, 주문상태, 체결/잔고 반영 지연 같은 paper-only 오류가 알고리즘 성과로 오염될 수 있다.
- 따라서 기본은 실제 시장 데이터를 읽고, 후보/trigger/activation/risk/sizing/가상 주문 의사결정을 기록하되, 주문 제출은 하지 않는 모드여야 한다.

운영 모드 구분:

| runtime mode | 의미 | 주문 제출 | 기본 여부 |
|---|---|---|---|
| SHADOW_RECORD | live data로 평가하고 모든 의사결정을 기록 | 없음 | 기본 |
| PAPER_EXECUTION | KIS 모의투자 계좌에 주문 제출 | 있음 | attended/명시 점화 |
| PROD_READONLY | 실계좌 조회 only | 없음 | Phase 9 이후 |
| PROD_EXECUTION | 실계좌 주문 | 있음 | 장기 게이트 |

불변식:

- 알고리즘의 `TRADE_ELIGIBLE`은 곧바로 주문 제출을 의미하지 않는다. runtime mode가 `SHADOW_RECORD`면 "주문했을 의사결정"만 기록한다.
- `PAPER_EXECUTION`은 기본값이 아니라 명시 점화 모드다. paper 계좌의 호가/체결 이상은 측정 오염 가능성이 있으므로 shadow 기록과 구분한다.
- 섀도우 기록은 후보, activation, risk, sizing, would-order, no-submit reason을 모두 남겨야 의미가 있다. 기록이 없으면 shadow가 아니라 미실행이다.

### 1.1 운영 중 engine off의 정확한 목적

대표님이 말한 engine on/off의 목적은 **성과가 나쁜 진입 엔진을 시스템 전체에서 제거하는 것**이 아니라, 그 엔진이 매매에 영향을 주지 않게 잠시 격리한 뒤 검수와 보완을 할 수 있게 만드는 것이다.

따라서 off 상태도 하나가 아니다.

| 상태 | 의미 | 후보 파일 | trader 영향 | 용도 |
|---|---|---|---|---|
| ENABLED | 정상 생산 | 일반 vote/tag/level 생산 | promotion 상태만큼 반영 | 정상 운용 |
| TRADE_DISABLED | 엔진을 꺼서 산출/측정 축적까지 중단 | 생산 안 함 | 주문 영향 0 | 성과 저하 엔진 임시 격리 |
| SHADOW_ONLY | 새 버전/수정 버전을 별도 shadow output으로만 기록 | production vote에는 미반영 | 주문 영향 0 | 업그레이드 검수 |
| FULL_OFF | 산출 자체 중단 | 아무것도 생산 안 함 | 주문 영향 0 | 장애/비용/데이터 오류 차단 |

초기 `SCAN_DISABLED_ENGINES`의 현재 의미는 산출을 멈추는 `TRADE_DISABLED`/`FULL_OFF`에 가깝다. 대표님 기준에서는 **꺼둔 엔진은 데이터가 안 쌓여도 된다**. 계속 비교하고 싶은 경우에만 별도 `SHADOW_ONLY`로 명시해서 기록한다.

불변식:

- `TRADE_DISABLED` 엔진은 vote/tag/level을 만들지 않고, playbook, entry level, activation requirement, risk sizing, order submit에도 영향을 주면 안 된다.
- `SHADOW_ONLY` 엔진은 production `engine_votes`와 `allowed_playbooks`에 섞이면 안 된다.
- shadow 결과는 별도 필드나 별도 measurement output에 남겨야 한다.
- 안전 엔진이 아니라 entry setup 엔진을 끄는 경우, 그 엔진이 단독으로 만든 후보는 `MEASURE_ONLY` 또는 `WATCHING`으로 내려가야지 주문권을 유지하면 안 된다.
- 여기서 `SHADOW_ONLY`는 **알고리즘 검수 상태**다. 시스템 runtime 기본값인 `SHADOW_RECORD`와 구분한다.

---

## 2. 알고리즘 레이어 모델

### 2.1 레이어

| layer | 소유 | 역할 |
|---|---|---|
| SCANNER_SPECIALIST | `specialist_runner` | 일봉/항상 실행 setup/context vote |
| SCANNER_ENRICH | `signal_enrichment` | provider-backed soft tag |
| SCAN_CONTEXT | scan-level | market breadth/regime 같은 후보 공통 context |
| TRADER_ACTIVATION | `v3_trader.activation` | 진입 전 조건 확인 |
| TRADER_RISK | `RiskEngine` | hard block/soft penalty |
| POSITION_MANAGEMENT | `PositionManager` | stop/TP/trailing/time-stop |
| ADVISOR_ONLY | LLM/brief | 설명/요약, 결정권 없음 |

중요:

- scanner registry가 trader order path를 직접 켜면 안 된다.
- trader는 scanner-private store를 읽지 않는다.
- trader가 읽는 유일한 scanner 산출물은 `CandidateFile`과 그 안의 additive fields다.

### 2.2 중앙 선언 단위

현재 `EngineSpec`을 바로 폐기하지 말고 확장 방향을 둔다.

제안 타입:

```python
@dataclass(frozen=True)
class AlgorithmSpec:
    name: str
    layer: AlgorithmLayer
    role: AlgorithmRole
    cadence: AlgorithmCadence
    input_contract: str
    output_contract: str
    provider_key: str | None
    run_profiles: frozenset[str]
    default_state: AlgorithmState
    measured: bool
    promotion_state: PromotionState
    safety_scope: SafetyScope
```

초기 구현은 새 dataclass를 크게 넣기보다 `EngineSpec`에 다음 필드만 additive로 붙이는 방식이 안전하다.

- `layer`
- `provider_key`
- `run_profiles`
- `output_contract`
- `default_state`
- `promotion_state`

이렇게 하면 기존 registry/tests를 살리면서 ENRICH까지 같은 선언 테이블에서 실행할 수 있다.

---

## 3. 실행 구조

### 3.1 현재 구조

```text
engine_registry
  -> route()
  -> specialist_runner._ENGINES[name](candidate)

scan_orchestrator
  -> if supply_provider and enrich_on("supply_short")
  -> if news_provider and enrich_on("news_velocity")
  -> if intraday_provider and enrich_on("intraday_signals")
  -> ...
```

문제:

- registry가 ENRICH 실행을 완전히 소유하지 않는다.
- provider 인자가 `run_scan`에 계속 늘어난다.
- 새 enrich는 orchestration code를 매번 수정해야 한다.
- profile별 조립 조건이 `execute_live_scan`에 계속 늘어난다.

### 3.2 목표 구조

```text
AlgorithmRegistry
  -> AlgorithmRuntimeConfig
  -> ProviderBundle
  -> AlgorithmRunner
       - run_specialists(candidate)
       - run_enrichers(candidate, providers, profile)
       - run_scan_context(providers, profile)
  -> CandidateFile / observation / measurement
```

핵심 객체:

| 객체 | 책임 |
|---|---|
| `AlgorithmRuntimeConfig` | disabled/enabled state, profile, measurement/trade promotion state |
| `ProviderBundle` | provider 객체를 이름으로 보관. `run_scan` 시그니처 폭증 차단 |
| `AlgorithmRunner` | registry를 순회하며 profile/provider/toggle 조건을 평가 |
| `AlgorithmOutput` | vote/tag/key_level/context/diagnostic을 표준화 |

초기에는 `ProviderBundle`만 도입해도 효과가 크다.

```python
@dataclass(frozen=True)
class ScannerProviderBundle:
    supply: SupplyFlowProvider | None = None
    short: ShortInterestProvider | None = None
    news: NewsVelocityProvider | None = None
    intraday: IntradayBarsProvider | None = None
    order_book: OrderBookProvider | None = None
    sector_rs: SectorRsProvider | None = None
    rs_rating: RsRatingProvider | None = None
    fundamentals: FundamentalsProvider | None = None
    disclosure: DisclosureProvider | None = None
    credit: CreditBalanceProvider | None = None
    broker: BrokerFlowProvider | None = None
    residual_momentum: ResidualMomentumProvider | None = None
    dynamic_momentum: DynamicMomentumProvider | None = None
    market_breadth: MarketBreadthProvider | None = None
```

그 다음 `ENRICH_RUNNERS` 테이블로 개별 분기문을 대체한다.

```python
ENRICH_RUNNERS = {
    "supply_short": EnrichRunner(provider_keys=("supply", "short"), fn=run_supply_short),
    "news_velocity": EnrichRunner(provider_keys=("news",), fn=run_news),
    "intraday_signals": EnrichRunner(provider_keys=("intraday",), fn=run_intraday, top_n_capped=True),
}
```

---

## 4. 새 함수 추가 규칙

대표님이 원하는 최종 개발 경험:

```text
1. pure detector/enricher 함수 작성
2. registry spec 작성
3. provider가 필요하면 provider_key 지정
4. default_state=OBSERVE_ON
5. tests 추가
6. env/ops에서 disabled list로 끄거나 켬
```

### 4.1 scanner specialist 추가

필수:

- 순수 함수
- input: `ClassifiedCandidate` 또는 typed bars
- output: `SpecialistVote | None`
- `family_scores={}` 기본
- `EngineSpec` 등록
- `_ENGINES` 또는 후속 `AlgorithmRunner` 함수 테이블 등록
- drift guard 테스트 통과

금지:

- 외부 API 직접 호출
- 현재 시각 직접 읽기
- 측정 전 family score 부여
- playbook 없는 엔진이 entry setup처럼 행동

### 4.2 scanner enrich 추가

필수:

- provider Protocol
- provider 없음이면 `[]`
- provider exception은 해당 후보 soft omit, scan abort 금지
- 모든 vote는 `family_scores={}`
- `EngineSpec`/`AlgorithmSpec`에 `provider_key`, `run_profiles`, `cadence` 선언
- systemic provider failure는 scan 후 loud log

금지:

- `run_scan` 시그니처에 provider를 계속 직접 추가
- profile 조건을 `execute_live_scan`에 ad hoc으로 계속 늘림
- scan-level context를 per-candidate tag로 찍어 per-tag promotion을 오염

### 4.3 trader reference algorithm 추가

필수:

- scanner 산출물은 `CandidateFile` additive field를 통해서만 전달
- activation/risk/position manager 중 어느 단계가 소비자인지 명시
- 기본은 dashboard/reference만
- 주문 영향은 promotion 이후 별도 작업

금지:

- scanner registry를 trader가 import
- scanner-private thesis store를 trader가 읽음
- `on` 했다는 이유만으로 order submit 조건에 직접 추가

---

## 5. env 정리 원칙

### 5.1 남겨야 하는 env

안전/환경:

- KIS/KRX/DART/NAVER credentials
- quote split keys
- `KILL_SWITCH_PATH`
- order-loop 실행 인자 `--system-mode`
- state/log/candidate dir

운영 예산:

- `SCAN_TOP_N`
- `INTRADAY_FETCH_TOP_N`
- `ORDER_CANDIDATE_SNAPSHOTS_PER_TICK`
- KIS rate-limit

typed params:

- `RiskParams`
- `ActivationParams`
- `SizingParams`
- `ManageParams`
- `DeciderParams`
- `StaleProtectionParams`

### 5.2 중앙화할 env

알고리즘 선택:

- `SCAN_DISABLED_ENGINES`는 유지하되, 이름을 scanner-only처럼 보이지 않게 후속에서 `ALGO_DISABLED`로 확장할 수 있다.
- 초기에는 호환을 위해 `SCAN_DISABLED_ENGINES`를 계속 읽고, 새 key는 additive alias로 둔다.
- 성과 저하 엔진의 운영 격리는 단순 disabled보다 세분화해야 한다. 후속 key 후보:
  - `ALGO_FULL_OFF`: 산출 자체 중단.
  - `ALGO_TRADE_DISABLED`: 성과 저하 엔진을 꺼서 산출/측정 축적까지 중단.
  - `ALGO_SHADOW_ONLY`: 새 구현 검수용. production vote와 분리.

알고리즘 promotion:

- env로 바로 `TRADE_ELIGIBLE`을 켜면 안 된다.
- promotion state는 측정 결과 파일이나 명시 config로 관리한다.
- 운영자가 일시 disable은 가능하지만, 일시 enable이 검증을 우회하면 안 된다.

### 5.3 잘못된 통합 예

```text
ALGO_X_ENABLED=true -> activation hard gate 즉시 반영
```

이건 금지다. 올바른 흐름은:

```text
ALGO_X OBSERVE_ON
  -> forward verdict 누적
  -> promotion review
  -> REFERENCE_ON
  -> paper/shadow 검증
  -> TRADE_ELIGIBLE
```

---

## 6. 구현 슬라이스

### U0 — inventory guard

목표:

- 현재 env/engine/provider/runner 연결을 코드로 뽑아 drift를 본다.
- 동작 변경 없음.

작업:

- `tests/unit/test_algorithm_inventory.py` 추가
- registry names, specialist runner names, enrich runner names, provider keys를 비교
- `SCAN_DISABLED_ENGINES` unknown name 처리 현 정책을 명시

검증:

- `pytest tests/unit/test_engine_registry.py tests/unit/test_algorithm_inventory.py`

### U1 — ProviderBundle 도입

목표:

- `run_scan`과 `run_scan_once`의 provider 인자 폭증을 멈춘다.
- 기존 인자는 당장 지우지 말고 bundle을 내부 생성하는 호환 경로를 둔다.

작업 후보:

- `v3_discord/scanner/pipeline/provider_bundle.py`
- `v3_discord/scanner/pipeline/scan_orchestrator.py`
- `v3_discord/scan_runner.py`

검증:

- 기존 scan_orchestrator 테스트 전부 통과
- provider 미주입 시 기존 behavior 유지

### U2 — ENRICH_RUNNERS 테이블화

목표:

- `scan_orchestrator`의 enrich `if` 분기문을 registry-driven loop로 바꾼다.

작업:

- `EnrichRunnerSpec` 추가
- `run_enrichers(candidate, bundle, config, profile, cap_set)` 작성
- 기존 `enrich_*` 함수는 그대로 재사용

검증:

- disabled `intraday_signals`가 tag를 완전히 제거
- provider exception이 candidate production을 abort하지 않음
- intraday cap 선택 키가 ranker와 계속 일치
- family_scores 변화 없음

### U3 — live provider assembly table

목표:

- `execute_live_scan`의 profile별 provider 조립 조건을 선언 테이블로 이동한다.

주의:

- auth probe, shared quote client reuse, systemic failure log는 그대로 보존한다.
- INTRADAY_HOT의 minute_bars 필수성은 capability gate로 유지한다.
- OBI/broker 같은 additive provider가 intraday auth 실패점을 추가로 만들면 안 된다.

검증:

- INTRADAY_HOT KIS auth probe fail-fast 유지
- daily profile에서 intraday provider 미조립
- PREMARKET_DAILY에서 RS/factor만 조립

### U4 — AlgorithmRuntimeConfig

목표:

- `EngineToggleConfig`를 확장해 enabled/full-off/trade-disabled/shadow-only/promotion/profile state를 한 객체로 모은다.

작업:

- `SCAN_DISABLED_ENGINES` 호환
- 새 `ALGO_DISABLED` alias는 additive
- `ALGO_FULL_OFF`, `ALGO_TRADE_DISABLED`, `ALGO_SHADOW_ONLY` 중 최소 하나의 명확한 state model 확정
- unknown algorithm name은 현재처럼 enabled가 아니라 invalid/ignored 정책을 테스트로 고정

검증:

- 기존 `/engines` 표시와 scan toggle 동작 유지
- disabled name이 SPECIALIST/ENRICH 양쪽 모두에 적용
- `TRADE_DISABLED` 엔진이 production candidate의 vote/tag/level/entry authority를 만들지 않음
- `SHADOW_ONLY` 엔진이 production `engine_votes`와 `allowed_playbooks`에 섞이지 않음

### U5 — Candidate algorithm output contract

목표:

- 후보 파일에 알고리즘 산출물을 "엔진 vote 문자열 더미"가 아니라 계약화한다.

초기 additive 필드 후보:

```json
"algorithm_outputs": [
  {
    "name": "intraday_signals",
    "state": "OBSERVE_ON",
    "role": "CONTEXT",
    "tags": ["INTRADAY_VWAP_RECLAIM"],
    "levels": {},
    "provider_status": "OK",
    "measured": false
  }
]
```

주의:

- 기존 `engine_votes`는 바로 제거하지 않는다.
- dashboard/Discord는 새 필드를 읽되, 구버전 파일 호환 필요.

### U6 — trader reference bridge

목표:

- trader가 algorithm output을 직접 import 없이 candidate contract로 소비한다.

가능한 소비:

- dashboard lens
- observation state
- activation context의 참고 신호
- risk soft penalty 후보

금지:

- 측정 전 hard block
- 측정 전 size up
- scanner registry import

검증:

- `tests/unit/test_process_boundary.py` 유지/확장
- order submit 테스트에서 algorithm reference가 없어도 기존 동작 유지

### U7 — promotion gate

목표:

- 측정된 알고리즘만 REFERENCE_ON/TRADE_ELIGIBLE로 승격한다.

승격 입력:

- tag verdict
- entry eligibility ledger
- trade journal
- net-of-cost
- day-cluster 보정
- 표본 수

검증:

- unmeasured engine은 family_scores 비움
- measured=false인데 activation/risk에 hard 연결된 엔진이 있으면 테스트 실패

---

## 7. 위험 지점

1. **섀도우 기본과 paper execution 기본이 섞이는 것**  
   기본 운영은 `SHADOW_RECORD`다. KIS 모의투자 주문 제출은 `PAPER_EXECUTION`으로 명시 점화해야 하며, paper 호가/체결 오류가 shadow 성과로 섞이면 안 된다.

2. **통합하다가 안전 env까지 알고리즘 토글로 빨려 들어가는 것**  
   `--system-mode`, kill switch는 알고리즘 registry 밖에 둔다.

3. **새 함수 on = 주문권 on으로 오해하는 것**  
   기본 on은 관찰과 측정만이다. 매매 영향은 별도 promotion이다.

4. **provider table화 중 auth probe 의미가 바뀌는 것**  
   INTRADAY_HOT은 minute provider auth 전면 실패 시 파일을 쓰기 전에 실패해야 한다.

5. **scanner/trader import boundary 붕괴**  
   trader는 `v3_discord`를 import하지 않는다. 후보 계약만 읽는다.

6. **market-wide context를 per-candidate edge로 오승격하는 것**  
   market breadth/regime은 scan-level cohort다. candidate tag promotion과 섞으면 안 된다.

7. **시그니처 축소 중 systemic failure alert 손실**  
   credit/status/intraday/orderbook/broker systemic failure log는 운영 안전장치다.

---

## 8. 완료 기준

최소 완료:

- runtime 기본값이 `SHADOW_RECORD`로 명시되고, paper/mock 주문 제출은 별도 attended 모드로 분리된다.
- 새 enrich 알고리즘을 추가할 때 `scan_orchestrator.run_scan` 시그니처를 수정하지 않는다.
- 새 provider-backed 신호를 추가할 때 profile 조건과 provider key가 registry/table에 선언된다.
- `/engines` 또는 동등한 운영 화면에서 모든 SPECIALIST/ENRICH의 on/off, measured, role, profile을 볼 수 있다.
- `FULL_OFF` algorithm은 SPECIALIST/ENRICH 어디서든 vote/tag/level을 만들지 않는다.
- `TRADE_DISABLED` algorithm은 산출/측정 축적을 멈추고 ranking, activation, allowed_playbooks, sizing, order submit에 영향을 주지 않는다.
- `SHADOW_ONLY` algorithm은 production output과 분리되어 검수/비교만 가능하다.
- unmeasured algorithm은 ranking, sizing, risk hard block, order submit에 직접 영향을 주지 않는다.
- process boundary test가 trader의 scanner import/read 누수를 계속 막는다.

최종 완료:

- "함수 추가 + registry spec + provider key"만으로 관찰/측정 경로에 붙는다.
- promotion을 통과한 신호만 trader reference 또는 trade-eligible 경로에 명시 연결된다.
- env는 안전/환경, 운영 예산, typed params, algorithm disabled list로 분리된다.

---

## 9. 다음 1액션

바로 대규모 리팩토링으로 들어가지 않는다.

다음 구현은 **U0 inventory guard + U1 ProviderBundle**이 맞다. 이 두 단계는 주문 행동을 바꾸지 않으면서 현재 연결 상태를 테스트로 고정하고, 이후 ENRICH runner table화의 작업면을 줄인다.
