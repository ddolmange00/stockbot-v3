# 자체 감사·검수·리서치 티어드 시스템 (Codex 외부제약 자급화)

> 대표님 지시(2026-06-09): Codex/GPT Pro 쿼터에 막히지 않는 자체 감사 시스템 구축.
> **정직성 선언(원칙 0/A)**: "Codex 이상 능력의 Claude 내부 에이전트"는 만들 수 없다 — 같은 모델계열은
> 내 맹점을 공유하고(독립성 부재), 로컬 7B는 능력이 낮다. 이 문서는 *대체*가 아니라 **각 티어가 실제로
> 잘하는 것만 시켜 자급을 최대화하고, 진짜 critical만 Codex에 예약**하는 정책이다.

## 0. 실측 근거 (dogfood 2026-06-09, 멀쩡한 코드 검수)
- **qwen2.5-coder:7b**: 자유형 적대검수 → **전부 오탐**(거짓 CRITICAL, `len(set())` idempotency를 "버그"라 오독). 맹신 시 멀쩡한 코드 파괴. → **자유형 검수 backend로 금지.**
- **deepseek-r1:7b**: 좁은 TRUE/FALSE → **추론 정확**(3/3), 라벨 1개 뒤집힘. → **narrow-check backend로만, 추론 읽고 실코드 대조.**
- 함의: 로컬 7B는 독립이되 저능력 → **좁은 검증가능 질문 + 인간/Claude 재검**에서만 가치. 미묘한 다파일 안전결함은 못 잡음.

## 1. 4 티어 (각 역할 고정)
| 티어 | 자원 | 잘하는 것 | 쓰는 곳 | 비용 |
|---|---|---|---|---|
| **규율** | 체크리스트(모델 무관) | 누락 방지·일관성 | 모든 검수의 뼈대 | 0 |
| **ollama narrow** | deepseek-r1:7b (`mcp__ollama__ollama_chat`) | **좁은 TRUE/FALSE** 독립 교차 | scanner-side·focused 불변식 | 0(무제한) |
| **Claude 서브** | general-purpose/Explore ×N | 병렬 넓이·red-team 프레이밍 | 다파일 탐색·커버리지 | Claude 토큰 |
| **Codex/GPT Pro** | `mcp__codex__codex`(gpt-5.5) | **미묘한 다파일 적대추론**·독립 frontier | **order-path·고위험·라이브 점화** | Pro 쿼터(희소) |

## 2. 철칙 (모든 티어 공통)
1. **맹신 금지(원칙 A/E) — 라벨 신뢰 금지**: 모든 finding(Codex·ollama·Claude 무관)을 실코드 grep/Read로 직접 대조. ①사실인가 ②V3 맥락 옳은가 2단계 통과만 채택. 채택·기각 각 1줄 근거. ollama는 **라벨 말고 추론**을 읽는다(dogfood: 라벨 뒤집힘).
2. **ollama는 narrow-only**: 특정 주장 1개를 TRUE/FALSE+이유로 좁혀 질의. 자유형 "이 코드 검수해줘" 금지(오탐 폭발). 권위 아닌 보조 신호.
3. **고위험은 Codex 비타협**: order-path(`v3_trader/{risk,runtime,execution,entry,position}`)·라이브 점화는 **Codex 독립검증 필수**. 7B로 대체 불가(dogfood 실증).
4. **쿼터 소진 시 정직 보류, 거짓 통과 금지**: Codex 필요한 고위험 변경이 쿼터로 막히면 → 규율+ollama narrow+Claude 서브로 *할 수 있는 만큼* 검수하되 verdict를 **PROVISIONAL**로 표기하고 **order-path live 점화는 차단 유지**("Codex independent verification REQUIRED before ignition — currently quota-blocked"). 절대 "통과"로 위장 금지.

## 3. 라우팅 (검수)
- **scanner-side·측정·focused 불변식**(reject_tracker·thesis_store·signal·indicator): 규율 + ollama narrow(deepseek) + Claude 재검 = **자급(쿼터 0)**. Codex는 미묘한 케이스만.
- **order-path·risk·kill_switch·라이브 점화**: **Codex 필수**. 쿼터 소진 → PROVISIONAL + 점화 차단.
- **순수 발산·체크리스트**: ollama_chat 무료.

## 4. ollama narrow-check 패턴 (복붙용)
```
mcp__ollama__ollama_chat(model="deepseek-r1:7b", options={"temperature":0.1,"num_ctx":16384},
  messages=[{role:"user", content:
    "Reason from the code. Answer TRUE/FALSE + one-line reason. Do NOT invent bugs.\n"
    "Q: <코드 스니펫 인라인> ... CLAIM: <검증할 구체 주장 1개>. True?"}])
```
→ 반환 **추론을 읽고**(라벨 무시) 실코드 대조. 여러 주장은 질문을 나눠 각각 narrow하게.

## 5. 리서치 티어
- **루틴 자료조사**: `mcp__ollama__ollama_web_search`(무료·무제한) + ollama_chat 합성.
- **심층/critical**(데이터소스·API 스펙·시장구조): GPT Pro deep-research(쿼터 예약). 결과는 원칙 G(봇 로직 반영 전 측정).

## 6. 적용
- reviewer 서브에이전트(`.claude/agents/v3-safety-reviewer.md`·`v3-quant-verifier.md`)가 이 정책의 백엔드 라우팅 참조: Codex 우선(고위험 필수) → 쿼터 소진 시 ollama narrow + 규율 + PROVISIONAL 보류.
- 실측 근거 memory = `reference-internal-review-tiers-20260609`.
