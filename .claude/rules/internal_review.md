# 자체 감사·검수·리서치 티어드 시스템 (Codex 외부제약 자급화)

> ⛔ **CODEX 티어 비활성 (대표님 2026-06-28 — 비용·"없는 셈 쳐"·[[feedback-no-codex-20260628]])**: 이 문서의
> **Codex/GPT Pro 티어(§1 4번째 행·§3 모델-독립 교차·§6·§7 "Codex 가산")는 전부 비활성**. `mcp__codex__*`·
> `/codex-*`·`/gemini-review`(유료 미보유) 호출 금지. **현행 검수 표준 = 자체 스택 단독**: 규율 체크리스트 +
> `/deep-review`(§7) + 자체 narrow-verifier(§4) + pytest/ruff/import-smoke + 직접 grep/Read 대조. 모든 verdict에
> `self-reviewed, no cross-model`(모델-독립 부재) + 잔여위험 정직 표기. 아래 §들의 "Codex 가용 시 가산/의무"
> 서술은 **무효** — 단, Codex 재도입 가능성 대비 **본문은 보존**(복구 시 이 banner 제거 + 각 §의 Codex 문구 부활).
> 핵심은 §0·§2·§4·§7(자체 스택)이며 그대로 유효.

> 대표님 지시(2026-06-09): Codex/GPT Pro 쿼터에 막히지 않는 자체 감사 시스템 구축.
> **정직성 선언(원칙 0/A)**: "Codex 이상 능력의 Claude 내부 에이전트"는 만들 수 없다 — 같은 모델계열은
> 내 맹점을 공유하고(독립성 부재), 로컬 7B는 능력이 낮다. 이 문서는 *대체*가 아니라 **각 티어가 실제로
> 잘하는 것만 시켜 자급을 최대화하고, 진짜 critical만 Codex에 예약**하는 정책이다.

## 0. 실측 근거 (dogfood 2026-06-09, 멀쩡한 코드 검수)
- **qwen2.5-coder:7b**: 자유형 적대검수 → **전부 오탐**(거짓 CRITICAL, `len(set())` idempotency를 "버그"라 오독). 맹신 시 멀쩡한 코드 파괴. → **자유형 검수 backend로 금지.**
- **deepseek-r1:7b**: 좁은 TRUE/FALSE → **추론 정확**(3/3), 라벨 1개 뒤집힘. → **narrow-check backend로만, 추론 읽고 실코드 대조.**
- 함의: 로컬 7B는 독립이되 저능력 → **좁은 검증가능 질문 + 인간/Claude 재검**에서만 가치. 미묘한 다파일 안전결함은 못 잡음.

## 1. 4 티어 (각 역할 고정 — 2026-06-10 대표님 지시: ollama 강등, narrow 교차도 자체 에이전트로)
| 티어 | 자원 | 잘하는 것 | 쓰는 곳 | 비용 |
|---|---|---|---|---|
| **규율** | 체크리스트(모델 무관) | 누락 방지·일관성 | 모든 검수의 뼈대 | 0 |
| **Claude narrow-verifier** | 자체 spawn(general-purpose, blind 프레이밍·좁은 TRUE/FALSE) | **좁은 불변식 교차**(맥락-독립, 단 모델-독립 아님) | scanner-side·focused 불변식 | Claude 토큰 |
| **Claude 서브(deep-review)** | general-purpose/Explore ×N | 병렬 넓이·find→refute 적대 | 다파일 탐색·커버리지·적대검수 | Claude 토큰 |
| **Codex/GPT Pro** | `mcp__codex__codex`(gpt-5.5) | **미묘한 다파일 적대추론**·독립 frontier | **order-path·고위험·라이브 점화** | Pro 쿼터(희소) |

> ⚠️ **ollama 강등(2026-06-10 대표님 지시 + 실측)**: deepseek-r1:7b narrow가 L1·L2/M4 검수에서
> **반복 타임아웃**(MCP -32001) + 7B 저능력(dogfood). → narrow 교차의 기본 backend를 **자체 Claude
> narrow-verifier**(아래 §4)로 교체. **정직 한계**: Claude 서브는 모델-독립이 아니다(맹점 공유) —
> blind 프레이밍이 주는 것은 *맥락-독립*뿐. 따라서 **유일한 실작동 모델-독립 교차 = Codex**(가용 시
> 의무 가산), ollama는 응답하면 보조 신호로 여전히 허용(권위 아님).

## 2. 철칙 (모든 티어 공통)
1. **맹신 금지(원칙 A/E) — 라벨 신뢰 금지**: 모든 finding(Codex·ollama·Claude 무관)을 실코드 grep/Read로 직접 대조. ①사실인가 ②V3 맥락 옳은가 2단계 통과만 채택. 채택·기각 각 1줄 근거. ollama는 **라벨 말고 추론**을 읽는다(dogfood: 라벨 뒤집힘).
2. **narrow는 narrow-only**(backend 무관 — 자체 narrow-verifier·ollama 공통): 특정 주장 1개를 TRUE/FALSE+이유로 좁혀 질의. 자유형 "이 코드 검수해줘" 금지(오탐 폭발). 권위 아닌 보조 신호.
3. **의미 있는 코드는 Codex 및 자체 에이전트로 꼼꼼히 (대표님 지시)**: scanner-side·order-path 구분 없이, 의미 있는 변경은 `deep-review` 하니스(다관점 find→refute) + 자체 narrow-verifier(§4) + Codex 적대검수를 **둘 다** 받는다. order-path(`v3_trader/{risk,runtime,execution,entry,position}`)·risk·kill_switch는 검수 강도 **최상**. **Codex 구독 중이면 gold(모델-독립 frontier, 순수 가산)**, 없어도 V3는 자체 스택으로 견고해야 함(자급). ⚠️자체 스택엔 모델-독립 교차 부족 → verdict에 명시, Codex/gemini 가용 시 가산.
4. **정직 표기, 거짓 통과 금지**: Codex가 없거나 막히면 자체 스택으로 *할 수 있는 만큼* 검수하고 verdict에 **모델-독립 잔여위험을 명시**(`deep-review-verified, no frontier cross-model`). 절대 "완전검증/통과"로 위장 금지.

## 3. 라우팅 (검수)
- **scanner-side·측정·focused 불변식**(reject_tracker·thesis_store·signal·indicator): 규율 + `deep-review` + 자체 narrow-verifier(§4) + Codex 적대검수 — **Codex와 자체 둘 다(대표님 지시)**. (자체 스택으로 자급 가능하나 Codex 가용 시 반드시 가산.)
- **order-path·risk·kill_switch**(`v3_trader/{risk,runtime,execution,entry,position}`): 검수 강도 **최상** — `deep-review` order-path 렌즈[blind 포함] + 자체 narrow-verifier + 규율 + read-only 구조강제, 그리고 **모델-독립 교차** `/codex-safety`(Codex gold) + `/gemini-review`(Gemini=비상관, authed 시)를 **함께**. 자체 스택은 맥락-독립이되 모델-독립 아님 → 잔여위험 명시. ⚠️ gemini 미인증 시 UNAVAILABLE 정직 표기·codex 폴백.
- **순수 발산·체크리스트**: ollama_chat 무료.

## 4. narrow-check 패턴 (2026-06-10 backend 교체: ollama → 자체 Claude narrow-verifier)
**기본 backend = 자체 spawn** (`Agent(general-purpose)`), blind·narrow 프롬프트:
```
역할: 좁은 불변식 검증자(blind). 아래 코드/주장 외 어떤 맥락도 받지 않았다.
규칙: ①주어진 CLAIM 1개만 TRUE/FALSE + 근거 3줄 이내 ②버그 발명 금지(7B 오탐 해독제와 동일 규율)
③확신 없으면 UNCERTAIN ④재현 스케치 없으면 단정 금지.
CODE: <스니펫 또는 파일:라인 — Read로 직접 확인 지시>
CLAIM: <검증할 구체 주장 1개>. True?
```
→ 메인이 **근거를 읽고**(라벨 맹신 금지) 실코드 대조. 여러 주장은 spawn을 나눠 각각 narrow하게
(병렬 OK). **정직 표기**: 이 교차는 *맥락-독립*이지 *모델-독립*이 아니다 — verdict에
`self-narrow-verified, no cross-model` 명시. 모델-독립이 필요한 order-path 핵심 불변식은 Codex
가용 시 거기로. (구) ollama deepseek 패턴은 응답할 때만 보조 신호로 허용 — 타임아웃 재시도 금지.

## 5. 리서치 티어
- **루틴 자료조사**: `mcp__ollama__ollama_web_search`(무료·무제한) + ollama_chat 합성.
- **심층/critical**(데이터소스·API 스펙·시장구조): GPT Pro deep-research(쿼터 예약). 결과는 원칙 G(봇 로직 반영 전 측정).

## 6. 적용
- **공유 규율 SSOT = `.claude/agents/_SHARED_DOCTRINE.md`**(모든 서브에이전트 임베드), **역할 방법론 = `.claude/agents/_ROLE_PLAYBOOKS.md`**(자체 spawn explore/test-gap/parallel-impl/adversarial-review). 메인 spawn 시 한 줄 임베드.
- reviewer 서브에이전트(`v3-safety-reviewer`·`v3-quant-verifier`)가 doctrine §4 백엔드 라우팅 참조: deep-review + 자체 narrow-verifier + 규율 + read-only 구조강제 + Codex 적대검수 — **Codex와 자체 둘 다(가용 시 의무 가산)**. 모델-독립 잔여위험 명시.
- 실측 근거 memory = `reference-internal-review-tiers-20260609`.

## 7. deep-review 하니스 (Claude 서브 병렬 티어의 표준 프로토콜, 2026-06-09 대표님 지시로 강화)
> 배경: 단발 3~4 렌즈 self-review는 약했다. "에이전트 수 늘리기"는 함정 — **질**(다양성·반증강제·완전성)이 적발률을 올린다.
> 자산 = `.claude/workflows/deep-review.js`. 호출 = `Workflow({scriptPath:".../deep-review.js", args:{files,context,design_refs,focus}})` (⚠️ `name` 레지스트리 미등록 실측 → **scriptPath**로; args는 JSON 문자열로 와도 정규화됨).

**무엇이 더 센가 (6 규율):**
1. **다양한 실패모델 페르소나**(중복 아닌 다양성): order-path={money-loss·동시성/재시작/부분체결·stop/kill·contract-lie·coverage·boundary}, scanner-side={look-ahead·원칙G·measurement-integrity·contract-lie·coverage·boundary}. **렌즈 정식화 = `thinking-models` 스킬**(글로벌, ~/aibrain cc-thinking 차용): 페르소나를 ad-hoc로 짜지 말고 order-path는 pre-mortem+red-team+inversion+margin-of-safety, scanner-side는 bayesian+first-principles+second-order+steel-manning을 references에서 읽어 적용(맹신 금지·렌즈는 권위 아님).
2. **반증 강제**: 모든 finding은 **구체 재현**(입력·시퀀스·failing test) 의무. 못 내면 UNPROVEN+severity MINOR 상한(7B 오탐 폭발 해독제).
3. **find→refute 2단**: 모든 finding을 독립 skeptic이 반증 시도(refuted/inflated 폐기).
4. **completeness critic**: 안 본 차원·미검증 주장·안 읽은 파일·최고 잔여위험 표면화.
5. **cold·적대 프레이밍**: 저자의 self-assessment("SOUND" 결론·커밋메시지)를 reviewer에 **먹이지 않는다**(권위/anchoring 편향 차단). args.context엔 의도·계약만, 결론 금지.
6. **메인이 전부 ground-truth**(맹신 금지, 원칙 A/E): 살아남은 finding을 실코드 grep/Read로 직접 재검 후에만 채택.

**한계(정직 선언, 정책 §2-3과 정합):** deep-review는 **맥락 독립**을 준다(저자 추론에 안 물듦) — 그러나 **모델 독립은 아니다**(같은 Claude 계열=상관된 맹점). **order-path의 미묘 안전결함**은 비상관 2차 모델이 잡는다 → confirmed 항목은 **Codex + `/gemini-review`(비상관 계열)** 교차를 함께(가용 시 의무 가산), 없으면 모델-독립 잔여위험 명시. deep-review는 Codex의 *대체*가 아니라 *상시 기본 + 모델-독립 가산*이다.

**호출 예:** `Workflow({scriptPath:"/Users/ljm/STOCKBOT_V3/.claude/workflows/deep-review.js", args:{files:["<abs>"...], context:"<무엇·계약·불변식, 결론 제외>", design_refs:["<abs §>"...], focus:"order-path"|"scanner-side"|"general"}})` → confirmed/refuted/could_not_break/completeness 반환.

### GitHub 검색 후속 (2026-06-10) — 분야 수렴 + 채택/연기
대표님 지시로 GitHub 서브에이전트/멀티에이전트 리뷰 자료 조사(gh search ground-truth + README fetch 검증). **분야가 일관 수렴**: 좋은 리뷰 하니스는 ①**다른 모델 계열 다수**(Claude+Codex+Gemini) 독립 리뷰 ②적대 교차검증/디베이트 ③코드 대조 검증(환각 제거). 실재 검증 출처: `yeameen/claude-code-review-council`(Claude Code 플러그인: Codex GPT-5.5 + Gemini 3.1 Pro + 5 Claude 스페셜리스트 병렬→synthesis verify), `heurema/signum`(Claude+Codex+Gemini independent + adversarial isolation + proofpack), `alecnielsen/adversarial-review`(Claude↔Codex 4-phase 디베이트, arxiv 2410.04663), `ejentum/agent-teams`(anti-deception 스캐폴드). → **내 deep-review 설계(find→refute+verify)가 검증됐고, 빠진 단 하나 = 다른 모델 계열(특히 Gemini, Codex와도 비상관)**.
- **채택(무료, 적용됨)**: ①**blind 렌즈**(council 패턴) — context/intent/out-of-scope 노트 **없이** raw 코드만 받는 리뷰어 1개 추가(deep-review.js). intent 노트가 "by design/out of scope"로 reviewer를 가려, 정작 하드닝 갭을 숨기는 anchoring 차단. ②find→refute는 이미 디베이트의 cross-review 핵심을 포함(독립 skeptic이 반증).
- **모델 다양성(weakness #2) — 설치+실측 완료(2026-06-10), 무료 티어 실가치 낮음**: `@google/gemini-cli`(v0.45.2) 설치 + `/gemini-review`(codex-* 동형, 맹신금지) + AI Studio `GEMINI_API_KEY` 영속(`~/.zshenv` 0600, Bash 자동 상속). **⚠️ 실측 정직 결론**: ⓐOAuth(Code Assist) 무료 = quota 거의 0(첫 PONG만). ⓑAI Studio 키 = **단발 인라인 콜은 작동**(L1·L2 리뷰 5건 산출)**, 그러나 `--yolo`(파일 직접읽기=다수콜)는 quota 소진(13 retry, 출력0)**. ⓒ단발 인라인은 **context-blind** → L1·L2 5건 **전부 오탐**(transport/position_factory/caller 방어를 못 봐서; 맹신금지 재검이 전부 걸러냄). **결론: 무료 티어 gemini-review = context-aware 리뷰 불가(--yolo 소진) → 단발은 false-positive 노이즈. 실가치는 유료 티어(--yolo 해금) 또는 방어표면 전체 인라인 시.** **맥락-인지 모델-독립 렌즈는 Codex(MCP 전체 repo read, 6/11)가 여전히 유일하게 작동.** Gemini는 유료 업그레이드 시 가산. **이번 exercise의 순수 free 이득 = blind 렌즈(deep-review)** — 즉시 작동.
