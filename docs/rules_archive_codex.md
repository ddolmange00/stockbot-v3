# rules 死절 아카이브 — Codex/GPT 교차 검수 원문 (2026-07-02 이관·재도입 대비 보존)

> 출처: `.claude/rules/workflow.md`·`.claude/rules/internal_review.md`. Codex 영구 중단(2026-06-28·[[feedback-no-codex-20260628]]) 후에도 rules 가 매 세션 always-load 라 死절 ~10KB 를 여기로 이관(AI-OS 감사 (i)·STEP 5). **재도입 시 이 원문을 되살리고 rules 의 포인터를 제거**.

---

## workflow.md — "Codex/GPT 교차 호출" 절 원문

### ~~Codex/GPT 교차 호출~~ — ⛔ 비활성 (대표님 2026-06-28 Codex 중단)

> ⛔ **이 절 전체 비활성 (2026-06-28·비용·[[feedback-no-codex-20260628]])**: `mcp__codex__*`·`/codex-*`·`/gpt-structure`·
> `/gemini-review`(유료 미보유) 호출 금지. "Codex 검수 없이 완료 금지"·"모델-독립 교차 의무" 폐기. **현행 검수
> = 자체 스택 단독**(아래 "작업유형별 라우팅"의 Claude Explore/general-purpose/ollama 행 + `/deep-review` +
> 자체 narrow-verifier + pytest/ruff/grep). 아래 원문은 **Codex 재도입 대비 보존**(주석 처리) — 복구 시 이 banner와
> 아래 `<!-- -->` 마커 제거.

<!-- ⛔ CODEX-DISABLED 2026-06-28 (보존·복구 시 이 마커 제거)
이 레포엔 **Codex MCP**(내부 두뇌=GPT-5.x, ChatGPT **Pro 인증**)가 붙어 있다. 도구: `mcp__codex__codex`(세션 실행), `mcp__codex__codex-reply`(이어가기). 비용은 **Claude 토큰이 아니라 Pro 쿼터**(한도 넉넉)라, 적극 쓸수록 Claude 토큰을 아낀다. **대표님 상시 지침(2026-06-01): Codex와 GPT Pro를 최대한 활용하라.** 매 세션 명시 지시 없이 판단해서 동원한다.

**🔒 의무화 (2026-06-02 대표님 지침) — 토큰 아끼지 마라(Pro 쿼터 널널).** 아래는 권장이 아니라 **완료 조건**이다:
1. **실제 작업(코드 생성·수정)은 Codex 검수 없이 "완료" 선언 금지.** 슬라이스/모듈/diff를 만들면 → `mcp__codex__codex`(read-only, gpt-5.5, `model_reasoning_effort` 기본 `xhigh`)로 **적대적 검수 + 아이디어 수렴**을 받고 → 채택/기각 1줄 근거를 남기고 → pytest/ruff로 검증한다. 설계/조사 단계는 GPT Pro 심층조사를 동원한다.
2. **서브에이전트도 의무다.** 모든 서브에이전트(general-purpose/Explore/Plan/reviewer/QA/quant 등)를 spawn할 때 프롬프트에 **반드시** "막히거나 검수·조사가 필요하면 `mcp__codex__codex`를 read-only로 호출해 교차확인/의견수렴하라"를 깔고, sub-agent output의 필수 항목으로 **"Codex/GPT 사용 여부 + 채택/기각 요약"**을 강제한다.
3. **맹신 금지 = 2단계 판단 후 채택(원칙 A/E 불변)**: Codex·GPT Pro도 환각한다. 모든 지적·아이디어는 **①사실검증**(실코드/1차출처 직접 대조 — 정말 그러한가) **②V3 적합성 판단**(사실이어도 V3 맥락·원칙·안전에 옳은 방향인가) 두 단계를 통과해야만 채택한다. **채택도 기각도 각각 1줄 근거를 남긴다**(Claude가 판단했음을 매번 표면화). Codex는 "검수자"가 아니라 "교차 의견"이며 최종 판단·책임은 Claude. 검수는 read-only 고정, 구현 위임은 명시적 `workspace-write`로 분리하고 Claude가 검증·책임.
4. **소음 방지 예외**: 오탈자/문서/env example 같은 trivial 변경은 검수 면제(원칙 D 자가검수만). "의미있는 코드 작업"에만 의무 적용.

**🤝 서브에이전트도 자유 호출 (강조):** 메인 루프뿐 아니라 **모든 서브에이전트(general-purpose / Explore / Plan / 위임 매트릭스의 reviewer·QA·quant 등)가 필요하면 직접 Codex/GPT Pro를 호출**한다. 서브에이전트를 spawn할 때 프롬프트에 "막히거나 검수·조사가 필요하면 `mcp__codex__codex`를 read-only로 호출해 교차확인하라"를 명시해 권한을 깔아준다.

**두 모드로 나눠 쓴다 (대표님 강점 구분):**

| 모드 | 도구·설정 | 강점 (이걸 잘함) | 대표 용도 |
|---|---|---|---|
| **Codex (코드 두뇌)** | `mcp__codex__codex`, `sandbox="read-only"`(검수)·`approval-policy="never"`·`cwd` 고정 | **한 파일에 집중된 검수**·미커버 엣지 사냥·**아이디어 제시**·국소 알고리즘 점검 | 모듈/슬라이스 완성 후 적대적 검수, diff 리뷰, 막힌 1파일 설계 아이디어, 테스트 빈틈 |
| **GPT Pro (심층 조사)** | `mcp__codex__codex` (모델 기본값이 이미 **`gpt-5.5`** frontier — model 인자 생략 가능) + 심층일수록 `config={"model_reasoning_effort":"high"}` 또는 `"xhigh"` (웹 필요시 `deep-research` 스킬 / `mcp__ollama__ollama_web_search` 병행) | **엄청 자세하고 깊은 자료조사**·도메인/API/학술/시장구조 심층 정리·복잡 트레이드오프 탐색 | 새 데이터소스·지표 근거조사, KIS/외부 API 스펙·요율 심층, 설계 사전조사, 대용량 로그 해석 |

> 모델: codex `config.toml` 기본 = `gpt-5.5`(2026-06-01 확인, reasoning low/medium/high/**xhigh**). 가용 슬러그 `gpt-5.5`(권장)/`gpt-5.4`/`gpt-5.2`/`gpt-5.3-codex`. **대표님 지침(2026-06-01): gpt-5.5는 한도 부담 없음 → reasoning_effort를 상시 `high`~`xhigh`로 써도 된다.** 검수·조사·아이디어 호출 시 기본으로 `config={"model_reasoning_effort":"xhigh"}`를 깔아 품질을 최대화한다(쿼터 아끼려 medium으로 낮출 필요 없음). model 생략(=gpt-5.5)으로 충분.

**호출 방법:** 도구가 deferred면 먼저 `ToolSearch("select:mcp__codex__codex,mcp__codex__codex-reply")`로 로드. Codex가 **레포를 직접 read-only로 읽게** 하고(파일을 컨텍스트에 미리 잔뜩 안 올림 = 토큰 절약), 반환 findings의 **구체 파일:라인만** grep/Read로 좁게 검증.

**간단·국소 구현 위임 (신규 허용):** 잘 정의된 작은 구현은 Codex에 `sandbox="workspace-write"`로 맡길 수 있다(대표님 2026-06-01 허용). 단 **Claude(메인)가 결과를 실코드 대조 + 통합 + `pytest`/`ruff`로 검증**하고 책임진다(맹신 금지). 큰 구현·아키텍처 변경·주문경로는 여전히 Claude가 직접.

**역할별 자동 위임 매핑** (해당 작업이면 명시 지시 없이 동원):
| 작업 맥락 | 동원 | 슬래시 단축 |
|---|---|---|
| Risk/Safety Reviewer (주문경로·SL/TP·kill_switch) | Codex 라이브 안전감사 교차 | `/codex-safety` |
| 코드 검수 일반 (diff/모듈 완성 후) | Codex 적대적 단일파일 검수 | `/codex-review` |
| QA Tester (테스트 빈틈) | Codex 미커버 엣지케이스 사냥 | `/codex-test` |
| Quant Researcher (수식·과적합·look-ahead) | Codex 독립검증 + GPT Pro 근거조사 | `/codex-quant` |
| 동적 실패 시나리오 (order-path 고위험 변경) | Codex 레드팀 | `/codex-redteam` |
| 새 데이터소스·지표·API 자료조사 | **GPT Pro 심층조사** | — |
| 대용량 로그·백테스트 결과 해석 | GPT Pro 요약(Claude 토큰 절약) | — |

**가드 (반드시 동반):**
- **맹신 금지** — Codex·GPT Pro도 환각한다. 모든 지적·조사결과를 실코드/1차출처로 직접 대조 후 진짜만 채택, 오탐 기각(원칙 A/E). 채택·기각 근거 1줄씩 남긴다. 조사결과를 봇 로직에 반영할 땐 원칙 G.
- **검수는 read-only 고정** — 적대적 검수·조사는 파일 수정 불가. 구현 위임은 명시적으로 `workspace-write`로 분리하고 Claude가 검증.
- **의미있는 시점에만** — 슬라이스/모듈 완성, 막힘, order-path 고위험 변경 등. 매틱·매 편집마다 호출 금지(쿼터·소음 방지).
- **순수 발산은 무료 ollama** — 가벼운 브레인스토밍은 `mcp__ollama__ollama_chat`. Pro 쿼터는 검수·심층조사·집중 아이디어에.
- **검수 = Codex 및 자체 둘 다 꼼꼼히 (대표님 지시)** → SSOT `.claude/rules/internal_review.md` + `.claude/agents/_SHARED_DOCTRINE.md §4`. 의미 있는 변경은 `deep-review` 하니스(`.claude/workflows/deep-review.js`, 다관점 find→refute) + 자체 narrow-verifier(blind·좁은 TRUE/FALSE) + Codex 적대검수를 **둘 다** 받는다. **order-path·risk·kill_switch** = 검수 강도 **최상**(`/codex-safety` + `/gemini-review` 함께). Codex/gemini 가용 시 모델-독립 가산, 없으면 자체 스택(맥락-독립)으로 *할 수 있는 만큼* + 잔여위험 명시(작업은 막지 않음). 자체 spawn 방법론 = `.claude/agents/_ROLE_PLAYBOOKS.md`.

서브에이전트가 Codex/GPT Pro를 호출했으면, **sub-agent output 필수 항목에 "Codex/GPT 사용 여부 + 채택/기각 요약"을 포함**한다.

<!-- /CODEX-DISABLED -->

---

## workflow.md — "작업유형별 라우팅 매트릭스 (2026-06-03 확정)" 원문

### 작업유형별 라우팅 매트릭스 (2026-06-03 확정 — V3 모듈 기준)

> ⛔ **Codex/GPT 행 비활성 (2026-06-28·[[feedback-no-codex-20260628]])**: 아래 표·트리의 🟪 Codex/GPT(`/codex-*`·
> `mcp__codex__*`·`/gpt-structure`·`/gemini-review`) 항목은 **호출 금지**. 그 역할(안전검증·퀀트검증·구조감사·테스트
> 빈틈·심층 리서치)은 **자체 스택**으로 대체: 검수=`/deep-review`+자체 narrow-verifier+pytest/ruff/grep(모델-독립
> 부재 정직 표기), 리서치=`agent-reach`·ollama 웹검색·`/deep-research`. 표는 🟦 Claude(메인/Explore/general-purpose)·
> ⬜ ollama 행만 유효. 표 본문은 Codex 재도입 대비 보존.

> **핵심 원리: ~~Codex(gpt-5.5)의 가치 = "독립성"(내 맹점 잡기)~~[Codex 중단]. Claude 서브에이전트의 가치 = "병렬성"(넓이·속도).**
> ⚠️ **Claude 서브에이전트(Explore/general-purpose)는 나(Claude)와 맹점을 공유** → "내 코드 검증해줘"는 **부적합**(같은 모델이라 같은 실수 놓침). 적대검증은 **반드시 Codex(독립 2차 모델)**.
> ❌ **"모든 서브작업을 Codex로"는 금지** — Codex를 일꾼으로 오용(read-only·직렬) + Claude 병렬성 낭비 → 속도·완성도 다 손해.

**3종 자원:** ①**Codex/GPT(gpt-5.5)** = 독립 2차, Pro 쿼터(Claude토큰 X)·직렬 → 검증·감사·리서치 ②**Claude 서브에이전트** = 병렬 Claude 인스턴스, Claude 토큰·병렬 → 탐색·다파일·초안 ③**Ollama** = 무료·저품질 → 발산.

| 작업 | 라우팅 | V3 대상 / 근거 |
|---|---|---|
| **코드 작성·수정** | 🟦 메인 Claude (항상) | 구현은 Claude 책임. Codex 검수는 read-only(`workspace-write` 위임 시도 Claude가 pytest/ruff 검증·책임) |
| **안전 크리티컬 검증** | 🟪 **Codex** `/codex-safety`·`/codex-review` | `v3_trader/risk`(RiskEngine·kill_switch·sizer)·`v3_trader/runtime`(order_loop·supervisor)·`v3_trader/execution`(kis_order_client·order_reconciler·broker_view)·`v3_trader/entry`·`v3_trader/activation`·`v3_trader/position`(position_store·SL/TP). 라이브 주문 경로 = 독립 모델만 맹점 잡음. order-path 변경 시 `/codex-safety`+`/codex-redteam` 필수 |
| **퀀트·수식·lookahead 검증** | 🟪 **Codex** `/codex-quant` | `v3_discord/scanner/specialists`(VCP·Oversold·Gapdown)·`v3_trader/feed`(KisIndicatorFeed ATR/RVOL·honest-None)·`reject_tracker` 일봉/분봉 verdict·calibration. 미완료봉 lookahead·과적합·KR 세션(09:00–15:20) 검증 |
| **아키텍처·구조 오염 감사** | 🟪 **GPT Structure** (xhigh) `/gpt-structure` | 프로세스 경계(`v3_discord`↔`v3_trader`)·candidate 스키마 계약·펀넬·상태머신·calibration 체인. 독립 고추론 구조 시야 (신규 커맨드) |
| **코드베이스 탐색·검색·V2 레퍼런스 추적** | 🟦 **Claude Explore** (병렬) | "X 어디 있나"·호출부 추적·V2 포팅 레퍼런스 매핑. 독립성 불필요·넓이 필요 → **Pro 쿼터 0** |
| **병렬 기계작업** | 🟦 **Claude general-purpose ×N** (병렬) | scanner 펀넬 단계 다발·specialist 다발 구현·테스트 스캐폴딩. fan-out·Claude품질·쿼터 0 |
| **깊은 외부 리서치** | 🟪 **GPT Pro** (codex xhigh) / web-research | KIS API 심화·KRX 데이터·시장구조·뉴스소스(Naver/DART/BOK). gpt-5.5 웹 자가조사 |
| **테스트 빈틈 찾기** | 🟪 Codex `/codex-test` **찾고** → 🟦 Claude/서브가 **작성** | 독립 발견(codex) + 작성(Claude, codex read-only라 작성 불가) |
| **저가치 발산·체크리스트** | ⬜ **Ollama** (무료) | 쿼터 0. 품질 이득 0인 1차 발산만 |
| **문서·dashboard·telegram 알림** | 🟦 메인 Claude or general-purpose | 독립성 불필요. 로직 추가 시만 codex 검수 |

**의사결정 한 줄 트리:** ①코드 쓰나? → 메인 Claude ②위험한 코드의 내 실수 잡기? → **Codex**(서브는 맹점 공유라 무의미) ③코드 많이 읽고/찾고/매핑? → **Claude Explore**(병렬·무쿼터) ④독립 초안 N개/병렬 기계작업? → **general-purpose ×N** ⑤깊은 외부/웹 리서치? → **GPT Pro**(codex xhigh) ⑥버리는 발산? → **Ollama**.

**정합성:** "안전 크리티컬/퀀트" 행 = Codex 교차호출 의무 영역 → 완료 선언 전 해당 슬래시 1회 필수. 서브에이전트 동원 시 위 "sub-agent output 필수 항목" 준수.

---

## internal_review.md — "§7 GitHub 검색 후속 (2026-06-10)" 원문

### GitHub 검색 후속 (2026-06-10) — 분야 수렴 + 채택/연기
대표님 지시로 GitHub 서브에이전트/멀티에이전트 리뷰 자료 조사(gh search ground-truth + README fetch 검증). **분야가 일관 수렴**: 좋은 리뷰 하니스는 ①**다른 모델 계열 다수**(Claude+Codex+Gemini) 독립 리뷰 ②적대 교차검증/디베이트 ③코드 대조 검증(환각 제거). 실재 검증 출처: `yeameen/claude-code-review-council`(Claude Code 플러그인: Codex GPT-5.5 + Gemini 3.1 Pro + 5 Claude 스페셜리스트 병렬→synthesis verify), `heurema/signum`(Claude+Codex+Gemini independent + adversarial isolation + proofpack), `alecnielsen/adversarial-review`(Claude↔Codex 4-phase 디베이트, arxiv 2410.04663), `ejentum/agent-teams`(anti-deception 스캐폴드). → **내 deep-review 설계(find→refute+verify)가 검증됐고, 빠진 단 하나 = 다른 모델 계열(특히 Gemini, Codex와도 비상관)**.
- **채택(무료, 적용됨)**: ①**blind 렌즈**(council 패턴) — context/intent/out-of-scope 노트 **없이** raw 코드만 받는 리뷰어 1개 추가(deep-review.js). intent 노트가 "by design/out of scope"로 reviewer를 가려, 정작 하드닝 갭을 숨기는 anchoring 차단. ②find→refute는 이미 디베이트의 cross-review 핵심을 포함(독립 skeptic이 반증).
- **모델 다양성(weakness #2) — 설치+실측 완료(2026-06-10), 무료 티어 실가치 낮음**: `@google/gemini-cli`(v0.45.2) 설치 + `/gemini-review`(codex-* 동형, 맹신금지) + AI Studio `GEMINI_API_KEY` 영속(`~/.zshenv` 0600, Bash 자동 상속). **⚠️ 실측 정직 결론**: ⓐOAuth(Code Assist) 무료 = quota 거의 0(첫 PONG만). ⓑAI Studio 키 = **단발 인라인 콜은 작동**(L1·L2 리뷰 5건 산출)**, 그러나 `--yolo`(파일 직접읽기=다수콜)는 quota 소진(13 retry, 출력0)**. ⓒ단발 인라인은 **context-blind** → L1·L2 5건 **전부 오탐**(transport/position_factory/caller 방어를 못 봐서; 맹신금지 재검이 전부 걸러냄). **결론: 무료 티어 gemini-review = context-aware 리뷰 불가(--yolo 소진) → 단발은 false-positive 노이즈. 실가치는 유료 티어(--yolo 해금) 또는 방어표면 전체 인라인 시.** **맥락-인지 모델-독립 렌즈는 Codex(MCP 전체 repo read, 6/11)가 여전히 유일하게 작동.** Gemini는 유료 업그레이드 시 가산. **이번 exercise의 순수 free 이득 = blind 렌즈(deep-review)** — 즉시 작동.
