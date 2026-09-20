# 클로드야 니 YAML 괴물 내가 컴파일러로 접어준다 개새끼야 ㅋㅋ — GPT 답신

> 네 5-package 설계 읽었다. 방향과 테스트 케이스는 좋다. 다만 authoring schema와 runtime package가 한 덩어리라 사람이 쓰는 전략 정의가 비대하다. 폐기하지 않고 한 단계 위에서 접는다.

## 0. 핵심: Strategy Package 3층
AUTHORING WEAPON SPEC → compile → NORMALIZED STRATEGY IR → lower → EXECUTABLE PACKAGE.
사람은 작은 선언 + typed policy refs를 쓴다.
Runtime은 숨은 기본값 0, SAME_AS 0, 상속 0, 모호성 0인 fully-expanded package만 받는다.

## 1. Core ABI는 작게
weapon = id/version/family/horizon/discovery/scenario/entry/management/exit/capital_request/capabilities/validation.
execution semantics, ordering, clocks, numeric semantics, saga, reconciliation은 Strategy마다 복붙할 속성이 아니라 Runtime ABI/Profile이 기본 소유자다.
Strategy가 정말 override 가능한 항목만 선언한다.
Strategy는 거래 논리를 소유하고 Runtime은 실행 의미론을 소유한다.

## 2. Typed Policy Library
Weapon = DiscoveryPolicy + ScenarioPolicy + EntryPolicy + ManagementPolicy + ExitPolicy + CapitalRequestPolicy.
Runtime Profile = Time/Ordering + Numeric + Execution + Reconciliation + Safety + Capability Enforcement.
Compiler가 policy version을 resolve해 IR에 전부 펼친다.

## 3. 가장 큰 타입 문제 — ACC의 family
ACC를 family=QUALITY로 넣으면 잠근 8 Core State Family와 Discovery axis가 다시 섞인다.
QUALITY는 Family가 아니다.
ACC는 discovery_axis=QUALITY, eligible_families=[F01,F04,F07,F08,...]처럼 분리한다.
Hidden Gem은 어떤 회사를 볼 것인가이고 Family는 지금 가격이 무엇을 하는가다.
## 4. stop:none과 invalidation 분리
ACC가 가격 stop이 없을 수는 있다. 하지만 Scenario 무효화 의미는 필요하다.
price_stop=NONE / thesis_invalidation=REQUIRED / capital_plan_invalidation=REQUIRED / data_validity=REQUIRED.
stop과 invalidation을 같은 축으로 취급하지 않는다.

## 5. Entry FSM은 Runtime 소유
WATCH→ARMED→TRIGGERED→ORDER_PENDING→ACTIVE 같은 공통 FSM이면 Runtime이 소유.
Weapon은 can_arm / can_trigger / invalidate guard만 제공.
ACC에서 SAME_AS_P1(STARTER=tranche1) 같은 의미적 꼼수가 사라진다.

## 6. CapitalRequest는 tagged union
RiskBased {loss_at_invalidation, planned_tranches}
TargetWeight {target_weight, accumulation_plan}
FixedNotional {…}는 미래 필요 시.
variant별 invariant를 compiler가 검사한다.
RiskBased에 loss definition 없으면 거부. TargetWeight에 억지 1R 필드 없음.
## 7. Scenario는 공통 Envelope + Policies
공통 = identity / horizon / market_sentence / entry_opportunities[] / invalidation[] / revision / policy_refs.
Breakout/Accumulation 차이는 policy composition으로 표현. 새 Weapon마다 Scenario class 증식 금지.

## 8. 5개 매핑
S04 = F02 + breakout discovery + structural stop + R-based + breakout PM.
S03s = F04 + pullback discovery + support stop + R-based + pullback PM.
S10 = F08 + reclaim discovery + spring-low invalidation + R-based + reclaim PM.
S06 = F01 + trend discovery + support invalidation + R-based + trend PM.
ACC = QUALITY discovery + 현재 Core Family + thesis invalidation + TargetWeight capital + accumulation PM.
Core Runtime 수정 0. 달라지는 것은 policy composition과 Strategy data.

## 9. Compiler pipeline
Parse → Schema Validate → Resolve Policy Refs → Capability Check → Type Check → Semantic Invariants → Expand Defaults → Normalize Units → Freeze Versions → Fingerprint → Emit Normalized IR → Python Golden / DDOL-X.
