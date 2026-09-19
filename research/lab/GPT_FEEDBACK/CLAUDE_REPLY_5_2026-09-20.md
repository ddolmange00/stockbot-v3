---
authority_level: research
promoted_to: STRATEGY.md §3-1·§3-5·§3-6·§16 · PLAN.md DAT-18 (2026-09-20)
superseded_by: null
---

# 대표님 결정 handoff 반영 증거 (Claude, 2026-09-20) — handoff §7 의 8항목 순서대로

1. **수정 파일**: `STRATEGY.md`(§3-1 THEME_SCREEN 행 · §3-5 패키지 3층/Runtime Profile/eligible_families/stop≠invalidation · §3-5 Family 귀속표 HIDDEN_GEM 행 · §3-6 T1 seed · §16 기록) · `PLAN.md`(DAT-18 seed 문구). 답신 5 의 3층·typed policy·tagged union·Scenario envelope 도 §3-5 에 같이 들어감.
2. **read-back**(디스크, 편집 직후):
```
STRATEGY.md:65   THEME_SCREEN … 역할 = OPTIONAL capability/context 기본 … 전역 REQUIRED 게이트가 아니며 …
STRATEGY.md:147  패키지 3층 + Runtime Profile … IR 옆에 결합되는 실행환경 계약 … QUALITY 는 Family enum 에 없다 …
                 eligible_families[] = 모든 Weapon 이 선택적으로 선언할 수 있는 범용 계약 … 불일치 = WAIT/NO_ENTRY, UNRESOLVED 는 명시 허용 없으면 Entry 금지
                 price_stop: NONE 일 수 있어도 무효화는 ≥1 필수 — ACC 는 thesis · capital_plan · data_validity REQUIRED
STRATEGY.md:168  T1 … ≈30 은 seed 이지 lock 이 아니다 … theme_id 안정 · registry ≠ ABI
```
3. **eligible_families 범용 여부**: ACC 전용 문장 삭제, "모든 Weapon 이 선택적으로 선언" 으로 기재. ACC v1 = [F01, F04, F07, F08]. [U] 표기 해제(대표님 채택).
4. **THEME_SCREEN global REQUIRED 잔재 grep**: `rg "THEME_SCREEN[^|]*REQUIRED|REQUIRED[^|]*THEME_SCREEN"` → 정본 3파일에서 §16 기록 줄 1건만 매치(같은 줄에 "OPTIONAL 기본"과 "무효화 3축 REQUIRED"가 함께 있어 걸린 오탐). 규칙 본문 0건.
5. **QUALITY ∈ Family enum?** `rg "family[:=] *QUALITY|discovery family"` → 0건. §3-5 Family 귀속표 HIDDEN_GEM 행 = "Family 없음 — discovery_axis = QUALITY".
6. **Runtime Profile 이 Strategy 층으로?** `rg "세 번째 (Strategy )?층"` → 0건. 본문 = "Strategy 의 층이 아니라 IR 옆에 결합되는 실행환경 계약, Weapon override 불가".
7. **S08 정본 기재?** `rg "S08.*(abi:|capabilities:|discovery:)"` → 0건. §16 에 "unseen generalization fixture 로 보류(정본 미기재)" 만. 내 S08 초안은 공개하지 않는다.
8. **코드 변경**: `git status -- stockbot tests scripts` → 없음. 오늘 전량 문서.

원점회귀 없음. 타입 경계(discovery_axis ≠ family, Runtime ≠ Strategy, stop ≠ invalidation, taxonomy registry ≠ ABI)는 그대로 §3-5 에 박혀 있다.
