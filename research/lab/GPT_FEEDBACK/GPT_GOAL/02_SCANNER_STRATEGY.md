# 02 SCANNER / STRATEGY — Discussion Baseline

현행 목표: Universe→후보, 플레이북별 자기 신호→채점→A/B/C 등급, scenario(trigger/stop/target)로 연결. 현행 계획에는 다수 플레이북과 stop_source/YES-WATCH-DISCARD 완결성이 목표로 잡혀 있다.

## 차세대 구조 초안
`Universe → F0 eligibility → F1 cheap liquidity/market masks → Shared Features → F2 strategy masks → Candidate Union → F3 expensive enrichment → strategy-specific score/rank → WARM/HOT`

## 원칙
- 전략마다 universe를 처음부터 재스캔하지 않는다.
- 공통 RSI/ATR/RVOL/EMA/RS 등은 1회 계산 후 전략들이 공유.
- 같은 단계의 cheap filter는 vectorized mask로 동시 적용.
- expensive corporate/options/semantic 데이터는 필요한 후보에 뒤에서 붙인다.
- Options/Corporate는 전략별 `HARD_GATE | SCORE_MODIFIER | INFO_ONLY` 역할을 별도 검증.
- Scanner는 종목 발견/등급까지만. 실제 매수 시점은 ENTRY 책임.

## 시간축
- PRE: full scan/baseline.
- INTRADAY: delta scan으로 신규 승격/악화 탐지.
- CLOSE: close-specific setup/ranking.

## 토론 필요
- 실제 전략 family/playbook 목록
- F0/F1/F2/F3 정확한 정의와 순서
- Candidate Union 후 중복/상충 전략 처리
- strategy score와 cross-sectional rank 결합 방식


## MASTER EXTRACT — Candidate / Discovery 확장
Candidate는 `symbol + candidate_id + strategy/thesis` 단위이며 동일 symbol이 복수 thesis를 동시에 가질 수 있다.
축은 `STATUS / HORIZON / THESIS_TYPE / ATTENTION / SETUP_PROXIMITY / EVIDENCE_STATE`로 분리한다. Candidate Attention은 Data Temperature와 다른 개념이다.
시간 경과만으로 기본 invalidation하지 않고 review 시 evidence/thesis를 재평가한다. hard expiry는 이벤트처럼 의미가 소멸하는 경우에만 둔다.

Intraday discovery는 장전 full strategy scan 반복이 아니라 lightweight anomaly radar를 기본으로 한다. Price/volume/RVOL/range shock → catalyst resolution → strategy routing이며 anomaly 자체에는 Entry 권한이 없다.
장중 필요 시 전체 universe의 싼 market features를 reconciliation할 수 있으나 expensive enrichment는 candidate requirement에 따라 선택적으로 붙인다.

Discovery family 확장 후보: premarket strategy scan, intraday anomaly/catalyst, event discovery, close-bet, long-term/Hidden Gem, manual research.
Hidden Gem은 좋은 theme/sector와 실질 사업 exposure, company quality, market confirmation, attention/pricing gap을 깊게 검증하는 별도 discovery/accumulation family로 둔다.

## Candidate Registry 보충
`Candidate Registry`는 단기 후보와 장기 watch 관심을 중복 저장하지 않는 Brain의 working-memory registry다. Scanner가 discovery/candidate를 생성·갱신하되 authoritative candidate lifecycle은 Registry가 소유한다.
Entry의 ARMED/TRIGGERED/ORDER 상태와 Candidate 상태를 섞지 않는다.

## Scanner vNext Skeleton — Structural Candidate Architecture
Scanner의 목표는 완성된 BUY 신호가 아니라 `볼 가치가 있는 구조적 Candidate`를 높은 recall로 발견하는 것이다. Runtime 핵심 흐름은 `Family → Structural Scan Rule → Structure → Candidate Registry → Playbook → Scenario → Entry`로 둔다.

`Thesis`는 별도 runtime 객체로 강제하지 않는다. 각 Playbook 내부의 검증 가능한 주장/근거 필드로 흡수한다. 동일 symbol은 독립적으로 무효화 가능한 구조/목적이 여러 개면 복수 Candidate를 가질 수 있다.

Structural Scan Rule은 너무 많은 후속 evidence를 hard gate로 넣지 않는다. Price/volume/basic structure 등 저비용 구조 판별로 Candidate를 넓게 확보하고, Sector/Event/Options/Graph/Historical Analogue/Forecast 등은 Candidate 이후 선택적으로 보강한다.

별도 `Anomaly Radar`는 Volume/Price/Volatility/Gap/Event shock을 감지한다. Anomaly 자체는 매수 신호가 아니며 원인 resolution 후 기존 Candidate를 강화하거나 새 structural candidate/discovery를 만든다.

## Structural Geometry / Multi-Timeframe Context
각 TF의 raw OHLCV를 Pivot/Swing → Structural Polyline → Support/Resistance Zone → Trend/Channel Geometry → normalized shape signature로 표현하는 방향을 연구한다. 지지/저항은 exact price 한 줄보다 zone + strength/touch/rejection/role-reversal metadata를 기본 후보로 둔다.

Timeframe은 동일 역할이 아니다. 각 Scanner/Playbook은 `PRIMARY_TF / CONTEXT_TF / TRIGGER_TF`를 가진다. 예: Swing은 4H를 Primary로 두고 1D/1W/1M을 Context, 1H/15m를 Trigger 후보로 사용할 수 있다.

상위 TF level은 기본 hard gate가 아니라 Structural Context다. 예: `APPROACHING_HTF_RESISTANCE`, `BREAKING_HTF_RESISTANCE`, `HTF_BREAK_CONFIRMED`, `HTF_RETESTING`, `HTF_RETEST_HELD`, `HTF_REJECTED`, `OPEN_SPACE_ABOVE` 같은 관계 state로 표현한다.

TF별 구조 재계산 cadence도 분리한다. Monthly/Weekly/Daily 구조는 해당 close/major event 중심, 4H/1H는 각 bar close 중심으로 갱신하고, 구조 자체가 변하지 않았을 때는 현재가격과 level 거리/관계만 DELTA update한다. Candidate/Entry/Position에 필요한 lower TF만 HOT하게 유지한다.

## Historical Lab / Probability Layer — 설계 예약
모든 Structural Rule, Playbook trigger, HTF relationship, Evidence 조합은 향후 초고속 Historical Lab에서 point-in-time replay/ablation 대상으로 만든다. 지금 단계에서는 threshold/weight/probability를 감으로 고정하지 않는다.

Historical Lab이 산출할 후보: 구조별 forward return distribution, MFE/MAE, time-to-target/invalidation, HTF 관계별 conditional outcome, evidence incremental value, regime/sector/liquidity별 성능, sample size/calibration.

Live에서는 검증된 Historical/Forecast 결과를 `확률적 Evidence`로 Scenario에 공급할 수 있게 인터페이스만 미리 둔다. Historical probability가 단독 Entry authority가 되지는 않는다.

현재 Crypto LAB의 초고속 replay 연구 결과가 확정되면 코드 복붙이 아니라 Data Layout / Kernel / State Compression / Event Materialization / Cache / Parallelism 원리를 분해해 Stock Scanner Compute Architecture에 적용·벤치마크한다. Logic Architecture와 Compute Architecture를 분리한다.

## Registry Lifecycle — LOCK v0.1
Registry는 등급표가 아니라 서로 다른 수명의 객체다.
- `WATCHLIST`: 계속 볼 가치가 있는 Symbol의 수명.
- `CANDIDATE`: 현재 살아 있는 Opportunity/Scenario의 수명.
- `POSITION`: 실제 자본 노출의 수명.

이동은 단방향 승급이 아니다: `WATCHLIST ⇄ CANDIDATE → POSITION`, Position 종료 후 Quality/Watch thesis가 살아 있으면 WATCHLIST로 복귀할 수 있다.
Candidate는 날짜 고정 TTL로 삭제하지 않는다. `Scenario Horizon + Opportunity/Structural Validity + Evidence Freshness`로 유지/종료를 판단한다.
Horizon은 intraday/days/weeks/months 등 Scenario가 정의한다. 기간 안이고 구조/근거가 유효하면 Candidate를 유지한다.
Horizon 종료 시 기존 Scenario를 사후 연장하지 않는다. 종료/재평가 후 새로운 근거가 있으면 새 Scenario/Candidate Instance를 생성하고 provenance를 끊는다.
Position 보유 중 Horizon 도달 시 기계적 청산이 아니라 Scenario Review를 수행하며 EXIT/HOLD-RENEW/REDUCE/새 Scenario 전환을 명시적으로 기록한다.

## Scanner Logic v1 — Core Family / Plugin Boundary LOCK
Python v1은 다음 8개 Core State Family를 기본 vocabulary로 사용한다.
1. `TREND_CONTINUATION` — 이미 형성된 방향성의 지속.
2. `BREAKOUT_CONTINUATION` — 의미 있는 경계를 넘어 새로운 가격영역을 확보/유지.
3. `BREAKOUT_FAILURE` — 새로운 영역 확보 시도의 실패.
4. `PULLBACK_CONTINUATION` — 기존 추세 안의 조정 후 원방향 재개.
5. `STRUCTURAL_BREAKDOWN` — 기존 핵심 구조/영역의 상실.
6. `REVERSAL` — 기존 방향성 자체의 전환.
7. `RANGE_STATE` — 명확한 범위/균형 상태 내부의 행동. (`RANGE_ROTATION`을 일반화)
8. `RECLAIM_RECOVERY` — 상실했던 핵심 구조/영역의 회복.

Family는 Strategy 개수가 아니다. Structure/Context/Evidence/Transition 조합으로 각 Family 안에서 다양한 Strategy/Weapon이 존재할 수 있다.
Compression, HTF relation, divergence, accumulation/distribution-like behavior, exhaustion, gap, volatility expansion, sector/event context 등은 기본적으로 Family를 늘리지 않고 Context/Evidence/Structure로 표현한다.
HALT, bad data, liquidity failure, market closed/limit state 등은 Family가 아니라 Market/System Condition이다.
새 Family는 현재 8개로 자연스럽게 표현되지 않고 독립적인 행동정책/결과 특성이 Historical Lab에서 검증될 때만 추가한다.

## Market Sentence / Context Contract — LOCK v0.1
시장 사실과 Brain 행동상태를 분리한다. 기본 표현은 `ENTITY + HORIZON + PRIMARY_TF + STRUCTURE + RELATIONSHIP[] + TRANSITION_SEQUENCE[] + CONTEXT[] + EVIDENCE[] + MARKET_CONDITION[]`이다.
- Structure: 차트의 큰 모양/geometry.
- Relationship: support/resistance/HTF level 등 대상과의 위치관계.
- Transition: `APPROACH / TOUCH / TEST / BREAK / ACCEPT / RETEST / HOLD / REJECT / RECLAIM / FAIL / INVALIDATE / CONTINUE` 중심의 행동 sequence.
- Context: 큰 Family 안의 세부 시장 스토리. 여러 개 동시 부착 가능.
- Evidence: RSI/MACD/RVOL/flow/RS 등 raw/normalized 관측값. 가능한 원본값을 보존한다.
- Market Condition: 거래/해석 환경 자체의 상태.

원칙: 새로운 Pattern/Context/Evidence가 생겼다고 새 Strategy/Family를 자동 생성하지 않는다. 애매한 시장을 기존 vocabulary에 억지로 정규화하지 않는다.
Family는 적고 안정적으로, Context는 풍부하고 확장 가능하게, Evidence는 가능한 원본 그대로 유지한다.
Market fact와 Candidate/Playbook/Scenario/Position 같은 Brain interpretation/action state는 별도 객체/필드로 유지한다.

## Discovery / Registry Contract — LOCK v0.1
Discovery는 `STRUCTURAL / QUALITY / ANOMALY` 세 축을 기본으로 한다.
Quality discovery는 `WATCH_REASON → WAITING_FOR → OPPORTUNITY_REASON → CANDIDATE` 흐름을 사용한다.
Watch Reason은 왜 Symbol을 계속 볼 가치가 있는지, Opportunity Reason은 왜 지금 거래 후보로 볼 이유가 생겼는지를 뜻한다.
자동 전체시장, Watchlist, 사용자 지정 종목은 별도 거래모드가 아니다. 동일 Scanner Core에 `Universe`와 `Enabled Strategy Set`만 다르게 입력한다.
Hit 이후 Candidate → Scenario → Risk/Capital → Entry/PM 경로는 동일하다. 사용자 지정 Strategy가 현재 조건에 Hit하지 않으면 거래하지 않는다.

## Family Spec Template / Strategy Plugin Contract v0.1
각 Core Family 및 향후 Lab 승격 Family는 동일 spec template을 따른다: `Definition / Boundary / Compatible Structures / Transition Grammar / Context Matrix / Discovery Rules / Candidate Creation / Scenario Factory / Entry Opportunity / Invalidation / Position Policy / Exit-Trailing / Horizon / Historical Lab Contract / Context-Evidence Hooks`.

Strategy/Weapon은 Family와 동일하지 않다. Strategy는 특정 Family/Context에서 `Discovery Contract + Scenario Factory + Entry Policy + Invalidation + PM Policy + Exit Policy`를 정의하는 교체 가능한 Plugin이다.
Scanner Core는 Strategy 내부 의미론을 하드코딩하지 않는다. Core 책임은 `Universe 입력 → shared features → enabled plugins 실행 → hits 수집 → Candidate Registry → Scenario handoff`다.
새 Strategy는 기존 Scanner Core/Registry/Risk/PM 파이프라인 수정 없이 등록/비활성화/교체 가능해야 한다.

Python v1에서는 threshold/weight/probability를 이론적으로 과도하게 고정하지 않는다. 명확한 public/known setup과 현재 검증된 규칙을 baseline으로 사용하고, 상세 threshold/context incremental value는 Historical Lab의 PIT replay/OOS/ablation 결과로 갱신한다.

Scanner Logic v1의 목표는 모든 미래 전략을 미리 만드는 것이 아니라, 검증된 Strategy/Weapon을 계속 넣고 빼도 전체 Market Brain이 흔들리지 않는 Grammar + Registry + Plugin Contract를 제공하는 것이다.
