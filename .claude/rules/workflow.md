# 작업 워크플로우 원칙 (상세)

## 토큰 효율 — Read 습관

**grep 먼저, Read는 범위 좁혀서.**

```bash
# Step 1: 위치 확인 (토큰 0)
grep -n "def parse_candidate\|class CandidateFile" engine/shared/contracts/candidate_schema.py

# Step 2: 해당 줄만 Read
Read("engine/shared/contracts/candidate_schema.py", offset=155, limit=40)
```

전체 파일 Read는 최후 수단. 400줄 파일을 통째로 읽으면 ~300 토큰 즉시 소비.
필요한 함수/클래스 줄 번호를 grep으로 먼저 확인 후 offset 지정.

## 토큰 효율 — 세션 분리 기준

세션은 작업 단위(flow stage 또는 슬라이스)로 분리한다 — 한 세션에 한 단위(자료조사→구현계획→갈아엎기→검수).

| 세션 | 내용 |
|---|---|
| 세션 A | flow stage 1개 완결 (자료조사→구현계획→갈아엎기→검수) |
| 세션 B | 다음 stage 완결 |
| 세션 C | 다음 stage 완결 |

한 세션에 두 stage 이상 담지 않는다.
세션이 길어지면 컨텍스트 압축이 발생해 이전 결정이 뭉개진다.

세션 시작 루틴:
1. CLAUDE.md 섹션 "현재 단계" 읽기 (포인터만 따라가면 됨)
2. 필요한 rules/*.md를 그때그때 Read
3. 바로 작업 진입

## 토큰 효율 — CLAUDE.md 200줄 상한

CLAUDE.md는 "지금 뭘 해야 하는지"만 담는다.
200줄 초과 시 관련 내용을 `.claude/rules/` 로 이관 후 포인터 한 줄로 대체.

```markdown
원칙 상세 → .claude/rules/principles.md 참조
보안 상세 → .claude/rules/security.md 참조
```

세션마다 CLAUDE.md 전체가 컨텍스트에 올라오므로, 여기에 원칙 전문을 두면
Phase가 쌓일수록 매 세션 수백 토큰씩 낭비된다.

## 서브 에이전트 위임 매트릭스

**원칙:** 독립 검증 / 컨텍스트 보호 / 진짜 병렬 — 세 가지 중 하나라도 해당할 때만 spawn.

### 에이전트 종류 및 트리거

| 에이전트 | spawn 조건 | 금지 사항 |
|---|---|---|
| **Risk/Safety Reviewer** | risk_engine / kill_switch / order_state_machine / PositionManager SL·TP 수정 후 | 코드 수정 금지, 검토만 |
| **QA Tester** | OrderStateMachine / paper loop / ProtectiveOrderManager 완성 후 | 구현 범위 밖 파일 수정 금지 |
| **Quant Researcher** | scanner 알고리즘 설계 / family score 가중치 결정 / activation gate 조건 결정 시 | 코드 수정 금지, 분석만 |
| **Code Mapper (Explore)** | V2/V2_1 참조 탐색 / 영향 범위 파악 / 메인 컨텍스트 오염 방지 | 코드 수정 금지 |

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

### 단일 패스로 처리하는 것

- engine/shared/ 스키마·유틸 수정
- env_loader, atomic_json 같은 독립 유틸
- 오탈자, 문서, env example 수정
- 테스트 파일 추가 (신규 모듈과 같이 작성할 때)

### sub-agent output 필수 포함 항목

1. Role / goal
2. Inspected scope (파일, 함수, grep 검색어)
3. Facts checked (직접 확인한 사실만)
4. Files changed (없으면 `none`)
5. Risks found
6. 검증 backend + 채택/기각 (deep-review / narrow-verifier + 채택·기각 1줄씩, 맹신 금지 · ⛔ Codex 중단 2026-06-28)
7. Recommendation: apply now / defer / reject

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

### 차용 글로벌 스킬 (2026-06-26, ~/aibrain) + V3 우선 규칙

대표님 "공격적 차용" 지시로 외부 ~/aibrain의 superpowers·sovereign·cc-thinking 팩을 글로벌 설치(`~/.claude/skills/`, 자동로드). 유용 스킬: **systematic-debugging**(root-cause-tracing·defense-in-depth 기법)·**test-driven-development**·**writing-plans**/**executing-plans**·**verification-before-completion**·**dispatching-parallel-agents**·**subagent-driven-development**·**requesting/receiving-code-review**·**using-git-worktrees**·**code-autopsy**·**pre-push**(push 전 시크릿 12패턴 차단=V3 누출 paranoia와 정합)·**session-checkpoint**·**scope**/**freeze**(스코프 락)·**stepback**·**goal-lock**·**project-check/init**·**thinking-models**(38 멘탈모델)·프로젝트 **brainstorming**(V3-적응).

⚠️**이들은 raw 업스트림 = 다른 하니스 철학**. 호출해 따르되, **V3 SSOT가 항상 우선**(충돌 시 V3 승):
- **불가침 floor 무시 금지**: 시크릿/KIS키/ENABLE_TRADING 방화벽·order-path 안전(합성스톱·kill·naked)·원칙 A(날조 금지)·원칙 G(미측정 팩터 라이브 가중 금지). 스킬이 이걸 건드리면 floor 우선.
- **자율루프**: 스킬의 "유저 승인 전 코드 금지" HARD-GATE는 `/loop` 자율권한과 충돌 → autonomous 모드선 설계기록·자가검토만 하고 진행([[feedback-autonomous-loop-20260621]]).
- **계획 SSOT**: spec/plan은 스킬 기본경로(`docs/superpowers/...`)가 아니라 **`flow/NN_*/plan`**. 별도 계획파일 금지.
- **검수 SSOT**: requesting/receiving-code-review·verification은 보조. order-path 검수는 ⛔Codex 중단(2026-06-28) → `/deep-review` order-path 렌즈 다보트 + 자체 narrow-verifier + read-only 구조강제(internal_review.md 최상 강도·모델-독립 부재 정직 표기). (옛 `/codex-safety`+`/codex-redteam` 의무는 폐기·[[feedback-no-codex-20260628]].)
- `using-superpowers`(세션 시작 탈취 메타스킬)는 ⛔세션 대기 프로토콜과 충돌 → **비활성**.

---

## PHASES 업데이트 규칙 (2026-06-14 3파일 체계)

> **진행도 한눈에 = `PHASES.md`**(트랙 상태·카운트·다음 1액션). **상세 작업계약 = `docs/phases_detail.md`**(P별 목표/작업/게이트/검증; 살아있는 미완 작업). **완료 박제 = `docs/phases_archive.md`**(역사·근거, 완료 단일 SSOT). 이 셋 외 별도 계획 파일 금지. 진행 커서(이번 턴·baseline)=`aibrain/state/STATUS.md`(별개 SSOT).

**대화 중 "Phase N에서 고려" 언급이 나오면 즉시 `docs/phases_detail.md` 해당 절에 항목 추가.**
말로만 언급하고 파일 미업데이트 = 잊어버린 것과 같다.

업데이트 트리거(→ `docs/phases_detail.md`):
- "Phase N에서 ~해야 한다" 발언
- 설계 결정으로 파생된 후속 작업
- 대표님이 나중에 하자고 결정한 항목
- 리스크 발견 → 해당 절 주의사항 추가

**완료 시 이관 규칙**: 작업 완료 시 `docs/phases_detail.md` 본문에 장황한 완료 로그를 누적하지 말고 → 1줄 `[x]` 처리 후 상세는 `docs/phases_archive.md` 하단에 verbatim 이관(완료 근거는 archive에 보존, detail은 슬림 유지). 큰 블록은 추정 재작성 대신 `sed`로 원본 추출(원칙 A).

**진행도 갱신**: `PHASES.md` 트랙 표는 `docs/phases_detail.md`의 `[x]`/`[~]`/`[ ]` 마커 수에서 **손집계**(자동화=과설계). **`[~]`(부분=게이트 대기)는 완료에 합산 금지**(진척 과대표시 차단).

---

## 작업 완료 보고 필수 필드

코드/문서/검증에 영향을 준 작업 완료 시:

- **변경 범위**: 수정 파일 + 핵심 함수/모듈
- **검증**: 실행 명령 + PASS/FAIL 수치
- **shared/ 영향**: 변경 여부 또는 tmp_path 사용 여부
- **boot guard 확인**: discord/trader env guard 정상 여부
- **다음 작업**: Phase 로드맵 기준 다음 항목

## 세션 종료 의무 체크리스트

```
□ aibrain/state/STATUS.md '현재:' 커서 갱신 (진행 커서 단일 SSOT) → python3 scripts/aibrain/sync_claude_cursor.py (CLAUDE §1 미러 자동)
□ 신규 모듈은 docs/module_map.md 추가 (CLAUDE §3 = 슬림 포인터)
□ pytest -q baseline 업데이트
□ memory/MEMORY.md 인덱스 갱신
□ Phase 완결 시 git 커밋 + `git status` clean 확인 (Phase 단위로 커밋, 미커밋 누적 금지)
□ 커밋 후 커밋된 상태에서 pytest 재실행 = baseline 일치 확인
```

**왜 커밋 확인이 의무인가 (2026-05-29 사고):** Phase 0+1만 커밋된 채 Phase 2~4 작업 전체가
미커밋으로 쌓여, working tree는 490 passed였으나 커밋된 HEAD는 37 fail이었다(테스트가 추적 안 된
shared 샘플 파일을 읽음). baseline 기록은 working tree 기준이라 "기록 vs 커밋된 실제"가 어긋났다.
→ working tree 통과 ≠ 커밋된 실제. Phase 완결마다 커밋하고 커밋된 상태로 재검증해야 한다.

## 자가 점검 (종료 전)

1. 추측 발언("아마 ~일 것")을 한 번이라도 했는가?
2. root cause 추적 없이 우회로 끝냈는가?
3. 검증 없이 "완료" 선언했는가?
4. shared/candidates/ 파일을 테스트 코드에서 직접 수정했는가?
5. env 비밀값을 출력했는가?
6. boot guard 없이 주문 관련 코드를 작성했는가?
7. 부재 주장 시 grep 검색어와 inspected scope를 남겼는가?
8. Phase 완결 작업을 커밋하지 않고 working tree에만 남겼는가?

하나라도 YES → 정정 후 종료.
