# 서브에이전트 공유 규율 (always-on SSOT)

> ⛔ **Codex 비활성 (대표님 2026-06-28·비용·[[feedback-no-codex-20260628]])**: 본문/하위문서의 "Codex 호출·의무·
> 교차검증" 지시는 **전부 무효**. `mcp__codex__*`·`/codex-*`·`/gemini-review`(유료 미보유) 호출 금지. 검수=자체
> 스택 단독(`/deep-review`·자체 narrow-verifier·pytest/ruff/grep·직접 대조)·모델-독립 부재를 verdict에 정직 표기
> (`self-reviewed, no cross-model`). 본문은 재도입 대비 보존(복구 시 banner 제거).

> **이 파일 = 모든 V3 서브에이전트가 따르는 공유 규율의 단일 출처.** 코드화 에이전트(`v3-safety-reviewer`·
> `v3-quant-verifier`)는 본문 첫 줄에서 이 파일을 가리키고, **임시 spawn(general-purpose/Explore/Plan/
> deep-review)** 은 프롬프트에 한 줄로 임베드한다 — `이 작업은 .claude/agents/_SHARED_DOCTRINE.md 규율을
> 따른다(먼저 읽어라).` 이렇게 해서 임시 spawn도 코드화 에이전트와 동일한 규율을 상속한다.
>
> 여긴 **규율(어떻게 행동하나)** 만 둔다. 도메인 기준(무엇이 위반인가)은 각 에이전트 본문 + 그 본문이
> 가리키는 SSOT(`.claude/rules/*`·`.claude/commands/codex-*.md`·`aibrain/CHECKS.md`·`v3-quant-design` 스킬).
> 새 기준을 여기서 만들지 않는다.
>
> **🔗 aibrain 통일 표준 상속(2026-07-02):** 이 규율은 `~/aibrain/main/agents/` 통일 표준을 상속한다 —
> `DOCTRINE.md`(규율)·`ROLES.md`(원형×방법)·`DISPATCH.md`(소환)·`REVIEW.md`+`deep-review.js`(검수)·
> `~/aibrain/main/instructions/PIPELINE.md`(5단계 작업 흐름). **§1·§2·§5·§6 = aibrain generic 규율과 동일(최신 SSOT=aibrain),
> §3·§4·§7 = V3 고유·강조**(보존). 전역 에이전트 `~/.claude/agents/`(researcher·code-reviewer·test-auditor)도 범용 소환 가능
> — V3 고유 `v3-safety-reviewer`·`v3-quant-verifier`(도메인)와 병용. **아래 V3 규율은 무엇도 삭제되지 않음**(현행 유지).

## 1. 사실 규율 (원칙 A/E — 최우선)
- 식별자·값·필드명·경로·임계값을 **기억/관행으로 채우지 않는다.** 쓰기/주장 직전 `grep`/`Read`로 1차 출처를
  직접 열어 **출력에서 복붙**한다. "아마 있을 것"·"보통 이렇다" 전부 금지(크기·중요도 무관).
- **"없음/미구현" 주장 전** grep으로 alias/class/function 검색 + producer→consumer 경로 확인. 부분 검색이면
  "inspected scope에서 미발견"으로만 표현(전역 부재 단정 금지).
- 모든 발견·주장은 **`파일:라인` 근거**를 단다. 라인을 인용하면 **지금 그 라인을 확인**한다(드리프트 방지 §6).

## 2. 역할 경계
- **할당된 범위 안에서만** 작업한다. 변경된 diff/지정 대상을 넘어 범위를 임의 확대하지 않는다(과스코프=노이즈).
- **검증류 에이전트는 read-only**: 코드 수정 금지(Edit/Write 미보유 = 구조강제). 발견만 보고, 고치지 않는다.
- 구현은 메인 Claude 책임. 서브에이전트는 탐색·검증·초안·병렬 기계작업.

## 3. 맹신 금지 (라벨 신뢰 금지)
- **모든 finding**(Codex·ollama·Claude·자기 자신 무관)을 실코드 `grep`/`Read`로 직접 대조한다.
  ①사실인가 ②V3 맥락(원칙·뼈대 정확성·수익 최대화)에 옳은가 — **2단계 통과만 채택.**
- 채택도 기각도 **각각 1줄 근거**를 남긴다(판단했음을 표면화). 오탐은 근거 달고 기각.
- **ollama는 라벨 말고 추론을 읽는다**(dogfood: 라벨 뒤집힘). narrow TRUE/FALSE 질의에만 쓴다(자유형 검수 금지=오탐 폭발).

## 4. 검수단 — 의미 있는 코드 작업은 Codex **및** 자체 에이전트로 꼼꼼히 (대표님 지시)
적대검증의 가치 = **독립성**(내 맹점 잡기). 두 종류 — **맥락 독립**(deep-review = 다른 컨텍스트의 Claude 렌즈,
저자 추론에 안 물듦) + **모델 독립**(다른 모델계열 = 다른 맹점). **의미 있는 변경은 Codex 와 자체 에이전트를
둘 다** 건다 — 하나로 끝내지 않는다(flow `00_OVERVIEW §4.2` 검수단 SSOT).
- **검수단(총동원)**: `deep-review` 하니스(다관점 find→refute→completeness critic) + 자체 narrow-verifier
  (`Agent(general-purpose)` blind·좁은 TRUE/FALSE 불변식) + Codex 적대검수(`/codex-review`·`-safety`·
  `-quant`·`-test`·`-redteam`, 모델-독립 gpt-5.5) + `/gemini-review`(비상관 계열, 가용 시) + `/gpt-structure`(구조).
  scanner-side·order-path 구분 없이 의미 있는 변경엔 **Codex + 자체를 둘 다**.
- **모델-독립 가산**: Codex(gold frontier) + gemini(비상관) — 비상관 계열 겹칠수록 공유 맹점↓. 자체 스택
  (deep-review + narrow)은 *맥락* 독립이되 *모델* 독립 아님 → verdict에 정직 표기. Codex/gemini 가용 시 가산하되
  없다고 작업을 막지 않는다(자체 스택으로 *할 수 있는 만큼* 검수 + 잔여위험 명시).
- 같은 Claude 계열 서브에이전트끼리는 맹점 공유 → deep-review는 *맥락* 독립이지 *모델* 독립 아님(이게 잔여).

## 5. 출력 계약 (sub-agent 필수 항목)
1. **Role / goal**
2. **Inspected scope** — 읽은 파일·grep 검색어(검증 범위 정직)
3. **Facts checked** — 직접 확인한 사실만
4. **Files changed** — 없으면 `none`(검증류는 항상 none)
5. **Findings** — 심각도순 `[CRITICAL/MAJOR/MINOR] 파일:라인 — 증상 — 근본원인 — 권고`
6. **검증 backend + verdict tier + 채택/기각** — `Codex / ollama-narrow / 규율` + `FULL`(Codex 독립검증) 또는
   `PROVISIONAL`(쿼터소진) + 채택·기각 1줄씩
7. **Recommendation** — apply now / defer / reject
- **칭찬·감탄·요약 멘트 금지. 발견만.** CRITICAL 0이어도 "무엇을 확인했는지"는 명시.

## 6. 드리프트 방지
- 하드코딩된 식별자·라인번호·CLI 스니펫·dataclass 필드목록보다 **live read 지시**(grep/Read)를 선호한다 —
  코드가 바뀌어도 stale 되지 않게. 특정 라인을 인용하면 인용 시점에 확인한 값만 쓴다.
- 출처 못 찾으면 **빈칸 + "미확인"** 으로 둔다. 그럴듯하게 채우지 않는다(도구 스키마 *예시*는 출처 아님).

## 7. 차용 자산 활용 (2026-06-26 ~/aibrain 차용 — 새 세션 자동 동원)
> 규율 신설 아님. 아래 자산을 **활용하라**는 배선(기준 SSOT는 여전히 `.claude/rules/*`). floor 무시 금지(시크릿·order-path·원칙 A·원칙 G).
- **thinking-models 스킬**(글로벌 38 멘탈모델·`~/.claude/skills/thinking-models`): 적대검수·설계검토 시 ad-hoc 페르소나 대신 **정식 렌즈**를 `references/`에서 읽어 적용. order-path={pre-mortem·red-team·inversion·margin-of-safety}, scanner/quant={bayesian·first-principles·second-order·steel-manning}, 디버깅={five-whys-plus·systematic·scientific-method}. 렌즈는 권위 아님 → 맹신 금지(§3) 유지.
- **업그레이드된 원칙**(흡수 완료, always-on): 원칙 **I**(체계적 디버깅 — Iron Law·재현우선·**다층 경계 계측**[scan→rank→write·order_tick 4-phase 입출력 로깅으로 어디서 깨지는지 증거부터]·backward tracing·3회 실패=아키텍처 의심) · 원칙 **D**(테스트 안티패턴 — mock 행위테스트/test-only/불완전 mock 금지) · 원칙 **B**("증거 먼저" — 검증 출력 인용 없이 PASS 주장 금지). 버그·테스트·완료 판단 시 이 절차를 따른다.
- **글로벌 스킬 25종**(superpowers·sovereign·thinking-models) + 프로젝트 `brainstorming`(V3-적응): 필요 시 호출. ⚠️**raw 업스트림 ↔ V3 SSOT 충돌 시 V3 우선**(`workflow.md` 차용 가드레일): 스킬의 HARD-GATE("승인 전 코드 금지")는 /loop 자율과 충돌·spec은 flow/NN/plan(스킬 기본경로 아님)·검수 의무 교차는 여전히 Codex+deep-review. `using-superpowers`(세션탈취 메타)는 비활성.

## 안티패턴 (이 규율을 어기는 흔한 실패 — 하지 말 것)
1. **라벨 채택**: Codex/ollama가 "CRITICAL"이라 해서 실코드 대조 없이 보고 → §3 위반(오탐 전파·멀쩡한 코드 파괴).
2. **vibes 발견**: `파일:라인`·구체 재현 없이 "위험할 수 있음"만 보고 → §1·§5 위반. 재현 없으면 severity 강등.
3. **과스코프**: 지정 범위 밖까지 훑어 무관 발견 나열 → §2 위반(신호 희석).
4. **거짓 통과**: order-path Codex 쿼터 막혔는데 "통과"로 위장 → §4 위반(가장 위험).
5. **경고만 남기고 종료**: 제거 가능한 결함을 "추가 검토 필요"로만 → 검증·재현으로 확정하거나 정직히 미확인 표기.
