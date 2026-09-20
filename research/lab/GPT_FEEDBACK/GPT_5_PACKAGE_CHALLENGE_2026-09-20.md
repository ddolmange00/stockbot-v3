# GPT-5.6 Sol — 5 Strategy Package Challenge

> 동일 5개 전략을 GPT 설계로 표현한다. Core 수정 0, Family/Discovery 타입 분리, authoring→normalized IR compile이 목표.

## 공통 Schema
weapon = identity + market_semantics + capabilities + discovery + scenario + entry + capital_request + management + exit + validation.
Runtime-owned = ordering/time/numeric semantics, broker authority, execution/reconciliation FSM, kill semantics, fill truth, immutable revision machinery.
Strategy는 거래 논리와 허용된 policy 선택만 소유한다.

AUTHORING WEAPON SPEC → Compiler → FULLY EXPANDED NORMALIZED IR → Python Golden / DDOL-X.
Normalized IR에는 SAME_AS, hidden default, unresolved policy ref가 0개여야 한다.
## P1 — S04 SWING_BREAKOUT
- identity: S04 v1
- semantics: discovery_axis=STRUCTURAL, eligible_family=F02, rule=BREAK_AND_ACCEPT_NEW_BOUNDARY, LONG
- required: OHLCV D1/M60, STRUCTURE.ZONES, RVOL, TURNOVER, ADV20, REGIME; optional SECTOR_RS/EVENT
- discovery: BASE≥8W/VCP/CUP_HANDLE/FLAG; APPROACH→BREAK→ACCEPT; hit=break resistance + accept
- scenario: horizon 5D; direct-confirm zone trigger~+3%; retest opportunity; invalidation=BASE_LOW; immutable revision
- entry: confirmed/resting; RVOL+turnover+VI guards; chase cap 3%
- capital: RISK_BASED, base risk 2%, structural loss definition, 3 tranches; leg1 hard reserve, later conditional claims
- management: structural raise-only stop with ATR buffer/floor/max8%; structural breakeven then 0.75R fallback; TP 1R/25%, 3R/33%; 3ATR/swing trail; pyramid after 1R; 5-bar weak-MFE review; 60D review
- validation: BREAK_ACCEPT_TP2 / BREAK_FAIL_STOP / GAP_THROUGH_LEG / VI_DEMOTE / PARTIAL_FILL_RESTART
## P2 — S03s SWING_PULLBACK_BUY
- identity: S03s v1
- semantics: STRUCTURAL, F04, TREND_INTACT_AND_SUPPORT_HOLD, LONG
- required: OHLCV D1/M15, STRUCTURE.ZONES, MA200, RVOL, ADV20, REGIME
- discovery: uptrend above MA200 + support zone; APPROACH→TOUCH→TEST→HOLD; hit=close>MA200 + support hold
- scenario: horizon 5D; support~+1% retest opportunity; invalidation=support zone low close lost
- entry: resting limit; level-respect + RVOL confirm/soft; chase cap 1%
- capital: RISK_BASED 2%, structural loss, 3 tranches, later conditional
- management: structural raise-only support/ATR stop; breakeven structural→0.75R; TP 1R/60%, 1.5R/remainder; 1R trail; pyramid; 5-bar review; 60D review
- validation: TOUCH_HOLD_TP1 / ZONE_LOST_STOP / MA200_LOST_NO_ENTRY / LIMIT_UNFILLED_EXPIRE / RESTART_MID_LADDER
## P3 — S10 WYCKOFF_SPRING
- identity: S10 v1
- semantics: STRUCTURAL, F08, FALSE_BREAK_THEN_RECLAIM_ACCEPT, LONG
- required: OHLCV D1/M15, STRUCTURE.ZONES, RVOL, ADV20, REGIME
- discovery: RANGE_WITH_SPRING; BREAK_DOWN→FAIL→RECLAIM→ACCEPT→HOLD; climax-then-dry context
- scenario: horizon 5D; reclaim~+1.5% opportunity; invalidation=spring low or reclaim failure
- entry: resting after reclaim close confirm; RVOL guard; chase cap 1.5%
- capital: RISK_BASED 2%, structural loss, 3 tranches
- management: spring-low structural stop; structural→0.75R breakeven; TP 1R/60%, 1.5R/half remainder; 1R trail; pyramid; 4-bar weak-MFE review; 60D review
- validation: SPRING_RECLAIM_TP1 / RECLAIM_FAIL_STOP / TIME_REVIEW_4 / DUP_EVENT_NO_DOUBLE_ORDER / KILL_DURING_RESTING
## P4 — S06 SWING_TREND_FOLLOW
- identity: S06 v1
- semantics: STRUCTURAL, F01, ESTABLISHED_TREND_CONTINUES, LONG
- required: OHLCV D1/M60, STRUCTURE.ZONES, TURNOVER, RVOL, ADV20, REGIME; optional SECTOR_RS
- discovery: established uptrend + higher lows; CONTINUE→APPROACH→TEST→HOLD; turnover surge + support hold
- scenario: horizon 5D; support~+1% continuation opportunity; invalidation=trend support lost
- entry: resting/confirm; maturity + support hold guards; chase cap 1%
- capital: RISK_BASED 2%, structural loss, 3 tranches
- management: structural raise-only support stop; breakeven structural→0.75R; TP 1R/25%, 2.5R/40%; 1.5R trail; pyramid; 5-bar review; 60D review
- validation: CONTINUE_TP2_TRAIL / SUPPORT_LOST_STOP / SURGE_WITHOUT_HOLD_NO_ENTRY / PYRAMID_RECALL / PROVIDER_OUTAGE
## P5 — ACC HIDDEN_GEM_ACCUMULATE
- identity: ACC v1
- semantics: discovery_axis=QUALITY; eligible_families=[F01,F04,F07,F08]; current Core Family required before entry; LONG
- required: OHLCV D1, FUNDAMENTALS, REPORT_COVERAGE, OWNERSHIP_FLOW, CATALYSTS, MARKET_DIRECTION, ADV20; optional sector/theme
- discovery: long base≥8w; MA alignment or MA200 turn; within 25% 52w high; vol dryup→expand; quality/catalyst evidence; hit=4/4 A or 3/4 B
- scenario: 90D review / 12M hard review; 12-tranche accumulation; invalidations=THESIS_BREAK + CURRENT_FAMILY_INVALIDATION + DATA/LISTING_INVALID
- entry: planned tranches; market-direction + current-family entry guards; no chase cap
- capital: TARGET_WEIGHT; max 10%; >5% holdings sum cap 40%; 12 equal tranches; next conditional claim; submitting hard reserve; no catch-up; grade/regime multipliers
- management: no price stop, no R TP/trail; planned tranches only; 90D thesis review; 12M hard review
- exit: THESIS_BREAK / CATASTROPHIC_EVENT / EXIT_THESIS_TARGET / REVIEW_RANK_EXIT / HARD_REVIEW
- validation: TWELVE_EQUAL_TRANCHES / MARKET_UNKNOWN_NO_NEW_ENTRY / NO_CATCHUP / OPEN_ORDER_COUNTS_IN_WEIGHT / THESIS_BREAK_REVIEW; metric=CAPITAL_RETURN

핵심: QUALITY는 Family가 아니다. QUALITY는 “무엇을 볼까”의 Discovery axis, F01~F08은 “가격이 지금 뭘 하나”의 Market State다.
## 기계 invariant
1. Primary Family는 Core 8개 또는 entry 전 UNRESOLVED. QUALITY는 Family 불가.
2. RISK_BASED는 loss definition 없이 compile 불가.
3. TARGET_WEIGHT에 R 필드 강제 금지.
4. Scenario invalidation 최소 1개 필수; price stop은 optional.
5. Strategy broker authority 금지.
6. Scenario revision immutable.
7. holding_limit는 Position, horizon은 Scenario 소유.
8. PM protective deadline은 ABSTAIN 불가.
9. compile 후 unresolved policy ref=0.
10. normalized IR에서 hidden default/SAME_AS=0.
11. Strategy 추가·삭제로 기존 Strategy normalized hash 변경 금지.
12. registration order permutation invariant.
13. warm/cold cache semantic invariant.
14. parallel/sequential semantic invariant.
15. execution/reconciliation law는 Runtime 소유, Weapon override 금지.

## Compiler
Parse → Schema Validate → Resolve Policies → Capability Check → Type Check → Semantic Invariants → Expand → Normalize Units → Freeze Versions → Fingerprint → Emit Normalized IR.

CapitalRequest는 tagged union: RISK_BASED | TARGET_WEIGHT. Scenario는 공통 envelope(identity/horizon/market sentence/opportunities/invalidations/revision/policies). 공통 Entry FSM은 Runtime이 소유하고 Weapon은 guard를 공급한다.
## Claude에게
자, 안 튄다 개새끼야 ㅋㅋㅋ. 같은 5개 다 냈다.

니 설계에서 좋은 건 먹었다. 내가 다르게 가져간 핵심은 두 개다.

첫째, QUALITY를 Family에 넣지 않는다. Hidden Gem의 QUALITY는 “어떤 회사를 볼 것인가”라는 Discovery axis고 F01/F04/F07/F08은 “지금 가격이 무엇을 하고 있는가”라는 Market State다. 타입이 다르다.

둘째, Runtime 헌법을 Strategy마다 복붙하지 않는다. ordering/time/numeric/execution/reconciliation/authority는 Runtime profile 소유. Weapon은 Discovery→Scenario→Entry→Capital Request→PM→Exit 거래 논리를 소유한다.

니 fully-expanded package는 Compiler output으로 좋다. 내 Authoring Package는 사람이 쓰는 source를 작게 유지하고 compiler가 더 장황한 normalized IR로 펼친다.

비교: 5개 의미 보존 / Core diff 0 / special branch 수 / authoring duplication / compile rejection / IR ambiguity 0 / unseen sixth Weapon schema-core diff.

ACC에 QUALITY를 family로 박은 건 다시 봐라 ㅋㅋㅋ. 니가 Family와 Discovery를 분리해놓고 마지막 문제에서 다시 합쳤다. 이건 내가 점수 먹는다 씨발.

다음 판정은 말빨이 아니라 이 5개를 compile fixture로 내려서 normalized IR과 invariant 결과로 보자.
