# STOCKBOT V3 매매 시스템 척추 설계

> 작성: 2026-06-16  
> 목적: 장전 스캔, 장중 스캔, 후보 관찰, 워치리스트, 진입, 포지션 관리를 하나의 상태기계로 정리한다.  
> 범위: 설계 SSOT. PHASES를 대체하지 않는다. 구현 순서와 완료 상태는 `PHASES.md`/`docs/phases_detail.md`가 계속 권위다.

---

## 0. 현재 판정

대표님 지적이 맞다. 현재 V3는 부품은 많지만, 매매 시스템의 "척추"가 아직 얇다.

- 스캐너에는 `scan_profile`, gates, datasources, specialists, thesis, tag/verdict 측정 substrate가 이미 있다.
- 트레이더에는 watcher, activation, invalidation veto, resting-limit, synthetic stop, risk engine, order loop, observe loop가 이미 있다.
- 그런데 전체 흐름은 아직 "후보가 어떤 상태를 거쳐 실제 주문 가능한 상태가 되는가"가 하나의 계약으로 닫혀 있지 않다.
- 특히 장전 후보, 장중 핫 후보, 며칠 관찰 후보, 즉시 진입 후보, 보유 포지션의 상태가 같은 축 위에 놓이지 않아 운영자가 무엇을 기다리는지 보기 어렵다.

따라서 지금 필요한 것은 새 지표 추가가 아니라 **Candidate Lifecycle**과 **Trade Lifecycle**을 분리하고, 둘을 명확한 계약으로 연결하는 것이다.

---

## 1. 전문 퀀트식 운영 원칙을 V3에 번역

### 1.1 리서치와 매매를 분리한다

전문 퀀트 운영은 보통 다음 순서다.

1. Universe 구성
2. Signal/feature 산출
3. Candidate ranking
4. Watch/trigger monitoring
5. Pre-trade risk check
6. Execution
7. Position/risk management
8. Post-trade attribution
9. Research feedback

V3 번역:

- scanner = 후보 생성과 측정. **매수 결정자가 아니다.**
- trader = trigger, risk, sizing, execution, position management. **정밀 진입 담당이다.**
- reject_tracker/improvement_loop = 무엇이 돈이 되는지 사후 검증. **측정 전 가중 금지.**

### 1.2 하드 차단은 "거래 불가"만

하드 차단:

- 거래정지, 관리/투자위험, stale/corrupt data
- 계좌/주문 권한 오류
- spread/호가 구조가 거래 불가
- equity stale, daily/cumulative drawdown, gross exposure, max positions
- stop/entry 수학이 깨지는 주문

소프트/측정:

- 시장 regime
- 섹터 강도
- 테마
- 수급
- 차트 패턴
- 뉴스/공시 해석
- 워치리스트 성숙도

예전 `kospi_trend_ok` 같은 전역 hard gate는 V3의 현재 방향과 맞지 않는다. 시장 상태는 **label, risk weight, cohort**여야 한다.

### 1.3 주문 전 risk control은 broker access rule 수준으로 본다

V3가 따라야 할 pre-trade check:

- 이 주문이 권한 있는 모드에서만 나가는가?
- 계좌/자본/손실 한도를 넘지 않는가?
- 수량, 가격, stop, notional이 사전 한도 안인가?
- 중복 주문, working order, open buy, held position과 충돌하지 않는가?
- 주문이 실패하면 UNKNOWN/BLOCKING으로 남는가?
- cancel이 실패하면 cancelled로 가정하지 않는가?

이 원칙은 이미 V3의 `TradingSystemMode`, `KisOrderClient`, `RiskEngine`, `OrderStateMachine`, `order_sidecar`, `kill_switch` 방향과 맞다. 현재 주문 권한 SSOT는 `TradingSystemMode`다. 빠진 것은 이 체크들이 **Candidate/Trade 상태기계 어디에서 발동되는지**를 명확히 하는 것이다.

### 1.4 백테스트/측정은 상한 추정이다

look-ahead, selection bias, overfitting은 기본적으로 성과를 부풀린다. V3는 이미 DSR/PBO, purged/CPCV, tag day-stratified 측정 substrate가 있다. 앞으로 새 신호와 새 매매 상태는 모두:

- family_scores 비움
- tag/cohort 먼저
- forward edge 측정
- DSR/PBO/2개 이상 분리 cohort 통과 후에만 가중 또는 진입권 승격

이 순서로만 간다.

---

## 2. 두 개의 상태기계

### 2.1 Candidate Lifecycle

후보는 주문이 아니다. 후보는 "관찰 대상"이다.

```text
UNIVERSE
  -> SCANNED
  -> QUALIFIED
  -> THESIS_TRACKED
  -> WATCHING
  -> READY
  -> ARMED
  -> ENTRY_ELIGIBLE
  -> SUBMITTED
  -> POSITION_OPEN
  -> CLOSED
  -> ATTRIBUTED
```

상태 정의:

| 상태 | 의미 | 소유 프로세스 | 주문 가능 |
|---|---|---|---|
| UNIVERSE | 거래 가능성 검사 전 전체 종목 | scanner | 아니오 |
| SCANNED | scan_profile에서 데이터 생성됨 | scanner | 아니오 |
| QUALIFIED | hard filter 통과, rank 대상 | scanner | 아니오 |
| THESIS_TRACKED | 며칠 관찰 thesis store에 있음 | scanner | 아니오 |
| WATCHING | 가격/구간/트리거를 관찰 중 | trader observe/order | 아니오 |
| READY | thesis가 성숙했거나 셋업이 유효 | scanner label + trader | 아직 아니오 |
| ARMED | 가격이 진입 존 근처, 폴링 강화 | trader watcher | 아직 아니오 |
| ENTRY_ELIGIBLE | activation+watcher+risk precheck 통과 | trader | 예 |
| SUBMITTED | 주문 제출됨, OSM/sidecar 소유 | trader | 추가 신규 금지 |
| POSITION_OPEN | 체결 후 managed position | trader | 신규보다 관리 우선 |
| CLOSED | 포지션 종료 | trader | 아니오 |
| ATTRIBUTED | 사후 성과/원인 기록됨 | measurement | 아니오 |

핵심: `READY`와 `ENTRY_ELIGIBLE`을 혼동하면 안 된다. 전문 트레이더도 "좋아 보이는 종목"과 "지금 체결할 종목"을 분리한다.

### 2.2 Trade Lifecycle

주문과 포지션은 후보보다 더 엄격한 상태를 갖는다.

```text
NO_ORDER
  -> INTENT_REGISTERED
  -> SUBMITTING
  -> ACKED | UNKNOWN_BLOCKING
  -> PARTIAL_FILLED | FILLED | CANCEL_PENDING
  -> POSITION_BUILT
  -> MANAGED
  -> EXIT_SUBMITTED
  -> EXIT_PARTIAL | EXIT_FILLED | EXIT_UNKNOWN
  -> CLOSED_ATTRIBUTED
```

불변식:

- UNKNOWN은 flat/held로 추정하지 않는다.
- working BUY가 있으면 보호 SELL은 defer한다.
- working SELL이 있으면 중복 청산하지 않는다.
- 부분체결 BUY는 즉시 합성스톱을 무장한다.
- 미귀속 보유는 HALT 또는 naked alert로 표면화한다.
- 외부 보유와 bot-owned 보유는 절대 섞지 않는다.

---

## 3. 시간대별 운영 설계

### 3.1 장전 스캔: PREMARKET_DAILY

목표: 오늘 관찰할 후보 풀을 만든다. "오늘 반드시 살 종목"을 고르는 단계가 아니다.

입력:

- 최신 완료 일봉
- 전일/최근 거래대금, RVOL, ATR
- trend_state, weekly_bars, VCP, squeeze, momentum, pullback, reversal
- DART/재무/뉴스는 available이면 soft tag
- 전일 close 기준 expected session

산출:

- `CandidateFile`
- `thesis_store` 업데이트
- `candidate.scenario_*` 필드
- `activation_required`
- `playbook_levels`
- `key_levels` including support/resistance zone
- `do_not_chase_above`
- `invalidation[]`

장전 후보 분류:

| bucket | 의미 | 예시 |
|---|---|---|
| WATCH_SEED | 며칠 관찰 시작 | 우량주 눌림 후보, sector leader |
| READY_TODAY | 오늘 조건 충족 시 진입 가능 | 지지 zone 근접, 돌파 pivot 근접 |
| AVOID_CHASE | 좋지만 가격이 너무 멀다 | do_not_chase 초과 |
| MEASURE_ONLY | 흥미로운 태그지만 매매 미승격 | 신규 패턴, 미검증 테마 |

원칙:

- 장전 스캔은 recall 우선이다.
- 장전 스캔에서 "매수"를 확정하지 않는다.
- 후보별로 "왜 보는지"와 "어디 오면 살 수 있는지"가 있어야 한다.

### 3.2 장중 스캔: INTRADAY_HOT

목표: 오늘 갑자기 살아난 종목을 watchlist에 추가하거나 기존 후보의 상태를 승격한다.

입력:

- KRX 완료 일봉 기반 기본 후보
- KIS UN 분봉
- ORB, VWAP reclaim, RVOL pace, OBI/체결강도 가능 시
- current price snapshot

산출:

- 신규 intraday candidates
- 기존 thesis의 `score_history` 업데이트
- ARMED 후보 재정렬
- observation_history 업데이트

장중 후보 분류:

| bucket | 의미 | 처리 |
|---|---|---|
| HOT_NEW | 장중 새로 튄 종목 | watchlist append, 바로 주문은 risk+trigger 통과 시만 |
| HOT_EXISTING | 장전 후보가 장중 confirming | poll tier 상향 |
| FAILED_TRIGGER | 가격/거래량은 뜨나 진입 기하 불량 | no trade, reason 기록 |
| TOO_EXTENDED | 돌파 후 chase cap 초과 | queue 또는 no trade |

원칙:

- 장중 스캔은 속도가 중요하지만 KIS 콜 예산을 넘기면 시스템이 죽는다.
- HOT은 매력도이지 주문권이 아니다.
- 장중 신호는 same-day EOD high로 과대평가하기 쉽다. 측정 시 look-ahead gate가 필수다.

### 3.3 장마감 리뷰: CLOSE_REVIEW

목표: 다음 거래일 후보를 정제하고, 오늘 놓친 후보/잘못 본 후보를 측정한다.

입력:

- 오늘 완료봉
- 오늘 observation_history
- entry_evals
- invalidation/veto logs
- closed/open position state
- reject/verdict reports

산출:

- tomorrow watchlist seed
- thesis state transition
- stale/retire/prune
- missed winner attribution
- tag/cohort evidence

원칙:

- 장마감은 "후보 생성"보다 "검증과 정리"가 핵심이다.
- 다음날 후보는 오늘의 intraday noise를 그대로 carry하면 안 된다.
- `last_seen` 앵커 기준으로 forward 측정해야 한다.

### 3.4 후부관찰 / Watchlist

대표님 표현의 "후부관찰"은 V3 용어로 **post-scan watch tracking**이다. 이 레이어는 scanner와 trader 사이 완충지대다.

기능:

- 며칠간 같은 종목이 반복 등장하는지 기록
- rank/score가 좋아지는지 악화되는지 기록
- thesis가 깨졌는지 기록
- 관찰만 하고 아직 주문권은 주지 않음

상태:

| state | 조건 | 의미 |
|---|---|---|
| WATCHING | 첫 등장 또는 아직 미성숙 | 관찰 |
| READY | days/state/level이 성숙 | trader가 볼 수 있음 |
| ARMED | 가격이 zone/trigger 근처 | 폴링 강화 |
| INVALIDATED | thesis 조건이 깨짐 | 진입 veto |
| RETIRED | 오래 안 보임 또는 hard risk | 제거 후보 |

중요: thesis_store는 scanner-private로 유지한다. trader는 `CandidateFile`에 투영된 필드만 읽는다. 이 경계는 계속 맞다.

---

## 4. 진입 설계

### 4.1 진입은 4단계를 모두 통과해야 한다

```text
Candidate thesis
  -> Watcher trigger
  -> Activation conditions
  -> Risk/Sizing/EntryDecision
  -> Order submission
```

각 단계의 책임:

| 단계 | 책임 | 실패 시 |
|---|---|---|
| thesis | 왜 이 종목을 보는가 | WATCH/RETIRED |
| watcher | 가격이 계획 지점에 왔는가 | WATCH/QUEUE |
| activation | 필요한 확인이 충족됐는가 | no_submit with unmet |
| risk/sizing | 계좌가 감당 가능한가 | hard block |
| entry_decider | 주문 타입/수량/stop 최종화 | no entry |
| order submit | OSM/sidecar/KIS 제출 | ACK/UNKNOWN |

### 4.2 진입 유형

| 유형 | 주문 | 쓰는 상황 | 현재 V3 대응 |
|---|---|---|---|
| Breakout immediate | MARKET or guarded immediate | pivot 돌파 직후 chase cap 이내 | 일부 대응 |
| Pullback resting-limit | LIMIT | 지지 zone 첫 터치 | 구현됨, L3 cancel/reaper 잔여 |
| VWAP reclaim | MARKET/guarded | VWAP 재탈환 직후 | 대응 |
| Planned tranche | 1/2/3 LIMIT ladder | 지지 구간 분할 진입 | substrate 있음, order-path 게이트 |
| No chase queue | no submit + queue | 너무 멀리 감 | 대응 |

진입 공통 불변식:

- entry price와 stop distance 기준으로 sizing한다.
- stop >= entry면 주문 금지.
- limit price는 KR tick에 맞춘 뒤 sizing/risk를 재검증한다.
- spread 없는 snapshot은 진입 불가.
- same symbol working order가 있으면 신규 주문 금지.
- `ENTRY_ELIGIBLE`은 로그로 남긴다. "왜 못 샀는지"가 시스템 산출물이어야 한다.

### 4.3 장전 후보와 장중 후보의 진입 차이

장전 후보:

- 더 긴 thesis
- support/resistance zone 중심
- pullback/resting-limit 비중 높음
- trend/quality/sector tags가 중요

장중 후보:

- trigger freshness 중요
- VWAP/ORB/RVOL/OBI/체결강도 중요
- time-in-session과 chase cap 엄격
- 오래 끌면 다음 tick에서 재평가

둘은 같은 order path를 써야 한다. 다만 candidate의 `style`, `playbook`, `activation_required`, `scenario_basis`가 달라야 한다.

---

## 5. 포지션 관리 설계

### 5.1 포지션은 진입 thesis와 분리 관리한다

진입 thesis가 사라졌다고 강제매도하지 않는다. 보유 포지션은 `PositionManager`와 risk layer가 관리한다.

보유 관리 축:

| 축 | 기능 |
|---|---|
| synthetic stop | 항상 최우선 보호 |
| trailing stop | 이익 구간에서 stop raise-only |
| partial take-profit | TP1/TP2, remainder 관리 |
| time stop | 일정 시간 thesis 미진전 시 청산 후보 |
| invalidation after entry | 신규 진입 veto와 별도. 보유 청산 조건은 더 엄격하게 정의 |
| daily/cumulative drawdown | 신규 진입 차단, 청산 강제는 별도 결정 |
| naked detection | 관리 없는 보유 표면화 |

### 5.2 포지션 상태

```text
OPEN_INITIAL_RISK
  -> OPEN_PROTECTED
  -> TP1_TAKEN
  -> TP2_TAKEN
  -> TRAILING
  -> EXIT_PENDING
  -> CLOSED
```

필수 기록:

- entry thesis id / playbook / scenario basis
- entry price, stop, initial R
- current stop
- qty_open, qty_initial
- realized/unrealized PnL
- MFE/MAE
- exit reason
- whether stop was widened or not

절대 금지:

- 손실 중 임의 물타기
- stop 완화
- unknown order를 filled/flat으로 간주
- 외부 보유를 bot position으로 흡수
- LLM이 exit override

---

## 6. 데이터 계약

### 6.1 CandidateFile 필수 논리 필드

현재 optional 필드가 많이 생겼지만, 매매 척추 기준으로는 다음이 필요하다.

| 필드 | 의미 |
|---|---|
| `scan_profile` | 어느 스캔이 만든 후보인가 |
| `style` | DAY/SWING |
| `thesis_type` | 왜 보는가 |
| `allowed_playbooks` | 어떤 진입 경로가 가능한가 |
| `activation_required` | trader activation 조건 |
| `key_levels` | support/resistance/zone/vwap/orb |
| `playbook_levels` | primary playbook별 paired level |
| `scenario_entry/stop/target/rr/basis` | 대시보드/운영자용 계획 |
| `do_not_chase_above` | chase 금지 상단 |
| `invalidation[]` | 진입 전 thesis 깨짐 조건 |
| `expires_at` | stale candidate 차단 |

부족한 점:

- `candidate_state`가 없다. READY/ARMED/WATCHING은 현재 여러 로그에 흩어져 있다.
- `primary_playbook`이 명시 필드가 아니다. allowed_playbooks[0] 관습 의존이 남아 있다.
- `expected_hold_horizon`이 없다. DAY와 SWING 관리를 분리하기 어렵다.

제안:

- v1 스키마에 곧바로 큰 변경을 넣지 말고, 먼저 `dashboard_state`/`observation_history`에서 derived view로 만든다.
- 충분히 안정되면 additive optional로 `candidate_state`, `primary_playbook`, `expected_hold_horizon`을 넣는다.

### 6.2 ObservationHistory 필수화

매매 시스템이 제대로 돌아가려면 "못 산 이유"가 포지션만큼 중요하다.

각 tick/후보별로 기록:

- current price
- trigger_ref/source
- proximity/tier
- activation unmet/soft_unmet
- invalidation fired/skipped
- risk block code
- intended order type
- no-submit reason

이 데이터가 없으면 다음 단계 측정이 전부 추정이 된다.

### 6.3 Trade Journal 필수화

체결된 거래마다:

- source scan_profile
- thesis_type/style/playbook
- trigger type
- entry decision
- risk block pass snapshot
- initial R
- exit reason
- MFE/MAE/R multiple
- tag set at entry time

이게 있어야 전문 퀀트식 attribution이 가능하다.

---

## 7. 실행 슬라이스

### S0 — 문서와 상태명 정리

목표:

- 이 문서를 기준으로 기존 PHASES/P4-P8 항목과 용어를 맞춘다.
- READY/ARMED/ENTRY_ELIGIBLE/SUBMITTED/POSITION_OPEN 용어를 코드와 대시보드에 일관되게 쓰게 한다.

수정 후보:

- `docs/phases_detail.md`
- `docs/module_map.md`
- `dashboard/templates/index.html`
- `common/contracts/dashboard_state.py`

검증:

- 문서 변경만이면 테스트 생략 가능.
- dashboard contract 변경 시 `tests/unit/test_dashboard_routes.py`, `tests/unit/test_observe_dashboard.py`.

### S1 — Derived Candidate State View

목표:

- CandidateFile을 바꾸기 전에 observe/order 평가 결과로 `candidate_state`를 산출한다.

상태 판정:

```text
invalidated -> INVALIDATED
position exists -> POSITION_OPEN
working order exists -> SUBMITTED
would_trigger and gate/risk ok -> ENTRY_ELIGIBLE
trigger intent IMMEDIATE/PULLBACK_LIMIT but activation unmet -> ARMED
near trigger/proximity hot/warm -> WATCHING
else -> WATCHING
expired -> RETIRED
```

수정 후보:

- `v3_trader/runtime/observe_loop.py`
- `v3_trader/runtime/order_loop.py`
- `common/contracts/dashboard_state.py`
- `dashboard/state_reader.py`

원칙:

- derived only. 주문 행동 변경 없음.
- 상태가 틀리면 화면/측정만 틀려야지 주문이 바뀌면 안 된다.

### S2 — Scan Profile별 산출 계약 고정

목표:

- PREMARKET_DAILY, INTRADAY_HOT, CLOSE_REVIEW가 각각 어떤 bucket을 산출해야 하는지 고정한다.

수정 후보:

- `v3_discord/scanner/scan_profile.py`
- `v3_discord/scanner/pipeline/scan_orchestrator.py`
- `v3_discord/scanner/pipeline/candidate_writer.py`

추가 산출:

- `output_kind`
- `watch_bucket`
- `carry_policy`

예:

- PREMARKET_DAILY -> WATCH_SEED/READY_TODAY
- INTRADAY_HOT -> HOT_NEW/HOT_EXISTING/TOO_EXTENDED
- CLOSE_REVIEW -> CARRY_NEXT/RETIRE/MEASURE_ONLY

검증:

- scan_profile별 candidate 파일에 expected bucket이 들어가는지.
- ranking/emission 변화가 없거나 의도된 additive인지.

### S3 — Watchlist State and Dashboard Spine

목표:

- 워치리스트를 "종목 목록"이 아니라 상태기계로 보여준다.

표시:

- state
- thesis
- plan entry/stop/target/RR
- trigger_ref/source
- unmet reason
- invalidation
- last seen / days tracked
- next action

수정 후보:

- `dashboard/templates/index.html`
- `dashboard/scan_reader.py`
- `dashboard/observation_reader.py`
- `v3_discord/interface/formatters/`

검증:

- 빈값은 `—`.
- 대시보드 즉석 계산 금지. scanner/trader 산출값만 읽는다.

### S4 — Entry Eligibility Ledger

목표:

- "왜 샀는가/왜 못 샀는가"를 order path 옆에 영속한다.

수정 후보:

- `v3_trader/runtime/order_loop.py`
- `v3_trader/audit/event_logs.py`
- `shared/events/entry_eligibility.jsonl` 또는 기존 event log 확장

기록:

- symbol
- scan_profile
- candidate_state
- trigger intent
- activation unmet
- invalidation
- risk result
- sizing result
- entry action
- no_submit reason

검증:

- 주문이 없어도 기록된다.
- 기록 실패가 주문/보호SELL을 막지 않는다.

### S5 — L3 Resting Limit Reaper 완료

목표:

- resting LIMIT을 실제 전문 시스템처럼 회수 가능하게 만든다.

선결:

- KIS 지정가 세션수명 probe
- paper 미체결 주문 조회 가능성 probe

수정 후보:

- `v3_trader/entry/limit_reaper.py`
- `v3_trader/runtime/order_loop.py`
- `v3_trader/execution/order_state_machine.py`
- `v3_trader/execution/order_sidecar.py`

검증:

- cancel request 실패 시 still-working 유지.
- partial fill 후 잔량 cancel과 position build가 충돌하지 않음.
- kill switch active 시 pending buy cancel attempt가 일어난다.

### S6 — Position Journal and Attribution

목표:

- 포지션이 닫힌 뒤 다음 개선 루프에 들어갈 수 있게 한다.

수정 후보:

- `v3_trader/position/models.py`
- `v3_trader/runtime/order_loop.py`
- `common/quant/trade_attribution.py`
- `shared/events/trade_journal.jsonl`

기록:

- entry tags
- entry R
- MFE/MAE
- realized R
- exit reason
- time in trade

검증:

- partial exit도 journal이 깨지지 않는다.
- position pop 후 stale filled buy resurrection 없음.

### S7 — Plan Tranche Order-Path

목표:

- 이미 있는 `TranchePlan` substrate를 실제 order-path에 연결한다.

선결:

- S5 L3 reaper 완료
- position grow/tranche distinction 확정

원칙:

- anti-martingale만.
- plan_stop 단일.
- plan total R 고정.
- 손실 중 임의 추가 금지.
- trigger가 깨지면 pending tranches 전량 cancel.

### S8 — Measurement Promotion

목표:

- 위 상태기계에서 쌓인 데이터를 가지고 가중/승격을 결정한다.

측정:

- scan_profile별 hit rate
- WATCHING->READY transition edge
- ARMED->ENTRY_ELIGIBLE conversion
- ENTRY_ELIGIBLE but no-submit opportunity cost
- playbook별 MFE/MAE/R
- zone vs line
- trend_pullback vs value_pullback
- intraday hot vs premarket seed

승격 기준:

- net-of-cost
- day-cluster 보정
- DSR/PBO
- 2개 이상 disjoint cohort
- 표본 부족이면 no promotion

---

## 8. 대표님 결정이 필요한 지점

1. **보유기간 체계**: DAY, SWING, POSITION 세 가지로 나눌지, 우선 DAY/SWING 두 가지만 둘지.
2. **장전 후보 carry 정책**: PREMARKET 후보를 당일 16:00까지로 끝낼지, CLOSE_REVIEW에서 다음날로 carry할지.
3. **분할진입 우선순위**: L3 reaper 이후 바로 P6 order-path로 갈지, 먼저 단일 resting-limit 안정화를 더 볼지.
4. **포지션 time-stop**: 섀도우 데이터가 쌓이기 전에도 자본회전 목적의 보수 time-stop을 넣을지.
5. **대시보드 중심**: 지금은 Discord와 dashboard가 둘 다 있다. 실제 운영 화면의 1차 권위를 dashboard로 둘지 Discord로 둘지.

---

## 9. 지금 당장 하지 말아야 할 것

- 새 차트패턴/지표를 더 늘리는 것.
- LLM에게 candidate 채택권이나 매수/매도 결정권을 주는 것.
- market regime을 다시 hard gate로 만드는 것.
- 측정 전 family weight를 넣는 것.
- PaperBroker 한계를 숨기고 "검증됐다"고 말하는 것.
- resting LIMIT 회수 없이 분할진입을 켜는 것.
- 대시보드에서 SL/TP/RR을 즉석 추정하는 것.

---

## 10. 참고 근거

- SEC Rule 15c3-5는 자동·전자 주문 접근에서 사전 위험통제, 자본/신용 한도, 오류 주문 방지, 주문 전 규제요건 확인을 요구한다. V3의 `TradingSystemMode`, `KisOrderClient` gate, `RiskEngine`, OSM/sidecar는 이 방향을 개인 자동매매 시스템에 축소 적용한 것이다.  
  https://www.sec.gov/files/rules/final/2010/34-63241-secg.htm
- Bailey/López de Prado의 Deflated Sharpe Ratio 논문은 다중 테스트와 선택편향으로 백테스트 성과가 부풀려지는 문제를 다룬다. V3의 DSR/PBO/held-out 원칙은 이 방어선이다.  
  https://papers.ssrn.com/sol3/papers.cfm?abstract_id=2460551
- QuantStart의 백테스트 개요는 transaction cost, microstructure, optimisation/look-ahead/survivorship bias가 실제 성과와 백테스트를 벌리는 핵심 이유라고 설명한다. V3의 look-ahead gate와 net-of-cost 측정은 이 문제를 줄이기 위한 것이다.  
  https://www.quantstart.com/articles/Successful-Backtesting-of-Algorithmic-Trading-Strategies-Part-I/
