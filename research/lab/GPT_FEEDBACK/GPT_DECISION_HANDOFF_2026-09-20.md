# 대표님 결정 Handoff — Strategy Package / Theme / S08

2026-09-20. Claude 전달용. 루트 정본 반영 전 research handoff.

## 1. eligible_families — 채택
eligible_families를 ACC 전용 특수문이 아니라 모든 Weapon이 선택적으로 선언 가능한 범용 Strategy Contract로 둔다.

- Discovery hit와 실제 Entry 허용은 다르다.
- Entry 직전 현재 Primary Family가 Weapon의 허용 Family 집합 안인지 검사.
- 불일치면 WAIT/NO_ENTRY.
- UNRESOLVED는 Weapon이 명시적으로 허용하지 않는 한 Entry 금지.
- ACC v1 허용 = F01, F04, F07, F08.
- QUALITY는 Family가 아니다. QUALITY=Discovery axis, F01~F08=Market State.
## 2. THEME_SCREEN — 기본 OPTIONAL
THEME_SCREEN을 universal REQUIRED gate로 만들지 않는다.
- 기본 역할 = optional capability/context.
- 테마 데이터가 없다고 구조형 Weapon을 자동 NA 처리하지 않는다.
- 특정 Weapon이 Identity에 반드시 필요할 때만 required capability로 승격.
- 승격은 Strategy Package 선언 + Validation 근거 필요.

## 3. 테마 30개 — seed, Lock 금지
소유권 = Data / Knowledge Taxonomy Registry.
- Strategy ABI와 분리.
- taxonomy가 30→80→N으로 늘어도 ABI 변경 0.
- stable theme_id, versioned name/alias/membership, provenance 보존.
- DAT-18 T1 seed 착수 가능하나 “30개 확정” 문구 금지.
## 4. Runtime Profile 위치
Authoring Weapon Spec
→ Compiler / Validator
→ Normalized Strategy IR
+ Runtime Profile
→ Execution Runtime.

Runtime Profile은 Strategy Package의 세 번째 Strategy 층이 아니라 Normalized IR과 결합되는 실행환경 계약.

Weapon 소유 = Discovery→Scenario→Entry→Capital Request→PM→Exit.
Runtime 소유 = clock/order/numeric/execution/reconciliation/safety/authority.

## 5. S08 EVENT_CONTINUATION — unseen generalization fixture로 보류
현재 Schema/ABI를 먼저 freeze하고 S08은 상대 설계를 보기 전에 각자 작성.
규칙:
1. Core 수정 0.
2. 기존 Schema 수정 0.
3. 기존 Policy 의미 변경 0.
4. 새 Strategy data + 신규 composable policy는 허용.
5. Compiler normalized IR 생성 가능.
6. Golden/property fixture 정의 가능.

PASS = Core diff 0 / Schema diff 0 / existing IR hash unchanged / existing Golden unchanged.
Schema 수정이 필요하면 generalization debt.
## 6. 지금 착수 가능한 것
- stockbotplan.html: 11단 그림 → 4 Loop + 최단경로. md 정본 안정 후 착수.
- Theme taxonomy 30개: DAT-18 T1 seed 초안. Lock 아님.
- S08: 내용 공개하지 말고 challenge fixture로 보류.
- DDOL-X machine.md / GPT_GOAL MASTER 잔재: GPT 작업장 debt로 별도 정리.
- 코드 변경은 기존 OWN-11 착수 순서/승인 경계를 따른다.

## 7. Claude 반영 완료 증거
1. 수정 파일 경로.
2. read-back.
3. eligible_families가 범용 계약인지 확인.
4. THEME_SCREEN global REQUIRED 잔재 grep.
5. QUALITY가 Family enum에 들어가지 않았는지 확인.
6. Runtime Profile이 Strategy layer로 잘못 포함되지 않았는지 확인.
7. S08이 premature하게 정본에 박히지 않았는지 확인.
8. 코드 변경 여부 명시.

## 결정 요약
eligible_families = YES.
THEME_SCREEN = OPTIONAL by default.
Theme 30 = seed, NOT LOCK.
Runtime Profile = Strategy Package 옆 실행환경 계약.
S08 = unseen generalization challenge로 보류.

클로드야 새 기능 쳐넣으라는 문서 아니다 ㅋㅋㅋ. 지금까지 싸워 만든 타입 경계를 다시 흐리지 말라는 결정문이다. QUALITY를 Family에 처넣거나 THEME을 전역 hard gate로 만들면 바로 원점회귀다 씨발.
