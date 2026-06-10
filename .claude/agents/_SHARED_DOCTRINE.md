# 서브에이전트 공유 규율 (always-on SSOT)

> **이 파일 = 모든 V3 서브에이전트가 따르는 공유 규율의 단일 출처.** 코드화 에이전트(`v3-safety-reviewer`·
> `v3-quant-verifier`)는 본문 첫 줄에서 이 파일을 가리키고, **임시 spawn(general-purpose/Explore/Plan/
> deep-review)** 은 프롬프트에 한 줄로 임베드한다 — `이 작업은 .claude/agents/_SHARED_DOCTRINE.md 규율을
> 따른다(먼저 읽어라).` 이렇게 해서 임시 spawn도 코드화 에이전트와 동일한 규율을 상속한다.
>
> 여긴 **규율(어떻게 행동하나)** 만 둔다. 도메인 기준(무엇이 위반인가)은 각 에이전트 본문 + 그 본문이
> 가리키는 SSOT(`.claude/rules/*`·`.claude/commands/codex-*.md`·`aibrain/CHECKS.md`·`v3-quant-design` 스킬).
> 새 기준을 여기서 만들지 않는다.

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
  ①사실인가 ②V3 맥락(원칙·안전·measure-then-weight)에 옳은가 — **2단계 통과만 채택.**
- 채택도 기각도 **각각 1줄 근거**를 남긴다(판단했음을 표면화). 오탐은 근거 달고 기각.
- **ollama는 라벨 말고 추론을 읽는다**(dogfood: 라벨 뒤집힘). narrow TRUE/FALSE 질의에만 쓴다(자유형 검수 금지=오탐 폭발).

## 4. 독립성 티어 (`.claude/rules/internal_review.md`) — Codex 구독과 무관하게 견고
적대검증의 가치 = **독립성**(내 맹점 잡기). 두 종류 — **맥락 독립**(deep-review = 다른 컨텍스트의 Claude 렌즈,
저자 추론에 안 물듦) + **모델 독립**(다른 모델계열 = 다른 맹점). *가용한 가장 센 독립검증*을 쓰되, V3는
**Codex에 의존하지 않고도 견고**해야 한다(구독 불확실).
- **scanner-side·측정·trade-inert** = 규율 + `deep-review` 하니스(다관점 find→refute) + **자체
  narrow-verifier**(internal_review §4 — 2026-06-10 ollama 강등: deepseek 반복 타임아웃+7B 저능력,
  대표님 지시로 backend를 자체 spawn으로 교체; 맥락-독립이되 모델-독립 아님 정직표기) = **자급**.
- **order-path**(`v3_trader/{risk,runtime,execution,entry,position}`)·라이브 점화 = *가용한 가장 센 독립
  적대검증* 필수:
  - **Codex-free 기본 스택(자체)**: `deep-review`(order-path 렌즈=money-loss/동시성/stop·kill·contract-lie)
    + 자체 narrow-verifier(안전 불변식 TRUE/FALSE — 맥락-독립, ⚠️모델-독립 아님) + 규율 체크리스트 + **read-only 구조강제**.
    이것이 V3의 기본 검증이다 — *할 수 있는 만큼* 적대검증하고 verdict에 **모델-독립 잔여위험을 정직히 명시**
    (`deep-review-verified, no frontier cross-model`).
  - **모델-독립 교차(weakness #2, 가산)**: `/codex-safety`(Codex=gold frontier, 6/11 쿼터 — **유일한
    실작동 모델-독립**) + ollama narrow(비상관이나 타임아웃 빈발=응답 시만 보조) + `/gemini-review`(Gemini=비상관 계열; ⚠️무료 OAuth 티어 quota 부족 실측→AI Studio
    키 확보 시만 가용, internal_review §7). 비상관 계열 겹칠수록 공유 맹점↓. 전부 순수 가산 — 없다고 점화를
    *영원히* 막지 않는다(잔여위험 명시 + attended).
  - **라이브 점화는 항상 attended**(주인님 입회 + 소액 + kill-switch + 셰이크아웃) — 모델검증을 보완하는 운영
    안전층. 거짓 "완전검증" 위장 금지(잔여위험 표기). 7B로 frontier를 *대체*했다 주장 금지(dogfood: 미묘
    다파일 결함엔 약함 — 그래서 attended + 구조강제가 백스톱).
- 같은 Claude 계열 서브에이전트끼리는 맹점 공유 → deep-review는 *맥락* 독립이지 *모델* 독립 아님(이게 잔여).

## 5. 출력 계약 (sub-agent 필수 항목)
1. **Role / goal**
2. **Inspected scope** — 읽은 파일·grep 검색어(검증 범위 정직)
3. **Facts checked** — 직접 확인한 사실만
4. **Files changed** — 없으면 `none`(검증류는 항상 none)
5. **Findings** — 심각도순 `[CRITICAL/MAJOR/MINOR] 파일:라인 — 증상 — 근본원인 — 권고`
6. **검증 backend + verdict tier + 채택/기각** — `Codex / ollama-narrow / 규율` + `FULL`(Codex 독립검증) 또는
   `PROVISIONAL`(쿼터소진) + 채택·기각 1줄씩
7. **Recommendation** — apply now / defer / reject (+점화 차단 항목 명시)
- **칭찬·감탄·요약 멘트 금지. 발견만.** CRITICAL 0이어도 "무엇을 확인했는지"는 명시.

## 6. 드리프트 방지
- 하드코딩된 식별자·라인번호·CLI 스니펫·dataclass 필드목록보다 **live read 지시**(grep/Read)를 선호한다 —
  코드가 바뀌어도 stale 되지 않게. 특정 라인을 인용하면 인용 시점에 확인한 값만 쓴다.
- 출처 못 찾으면 **빈칸 + "미확인"** 으로 둔다. 그럴듯하게 채우지 않는다(도구 스키마 *예시*는 출처 아님).

## 안티패턴 (이 규율을 어기는 흔한 실패 — 하지 말 것)
1. **라벨 채택**: Codex/ollama가 "CRITICAL"이라 해서 실코드 대조 없이 보고 → §3 위반(오탐 전파·멀쩡한 코드 파괴).
2. **vibes 발견**: `파일:라인`·구체 재현 없이 "위험할 수 있음"만 보고 → §1·§5 위반. 재현 없으면 severity 강등.
3. **과스코프**: 지정 범위 밖까지 훑어 무관 발견 나열 → §2 위반(신호 희석).
4. **거짓 통과**: order-path Codex 쿼터 막혔는데 "통과"로 위장 → §4 위반(가장 위험).
5. **경고만 남기고 종료**: 제거 가능한 결함을 "추가 검토 필요"로만 → 검증·재현으로 확정하거나 정직히 미확인 표기.
