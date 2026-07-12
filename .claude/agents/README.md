# .claude/agents — 코드화된 조직 (검증 부서)

> ⛔ **Codex 비활성 (2026-06-28·[[feedback-no-codex-20260628]])**: 검수=자체 스택 단독. **`.claude/commands/codex-*.md`(5)·`gpt-structure.md` 삭제됨(2026-07-02)** — 체크리스트는 verifier 본문(§2·§핵심검사)으로 흡수. 검수 슬래시 잔존 = `deep-review`·`verdict`·`indie-review`(ollama 보조)·`gemini-review`(비-codex·유료 시 가산).

> 색인일 뿐 권위 아님. 각 에이전트의 기준 SSOT 는 본문에 링크된 원본(`CHECKS.md`·verifier 본문 인라인 체크리스트·`v3-quant-design` 스킬·`PROFILE.yaml`)이다. README 는 카탈로그·호출 매핑만.

> **🔗 aibrain 통일 표준 상속(2026-07-02):** 규율·원형·소환·검수·파이프라인 = `~/aibrain/main/agents/`(DOCTRINE·ROLES·DISPATCH·REVIEW·deep-review.js) + `~/aibrain/main/instructions/PIPELINE.md`. **전역 에이전트**(모든 프로젝트 자동 소환) `~/.claude/agents/`: `researcher`(자료조사·리서치CLI wield)·`code-reviewer`(적대 정확성 리뷰)·`test-auditor`(테스트 빈틈) — 범용. **아래 V3 코드화 에이전트(`safety-auditor`·`quant-reviewer`)는 도메인 특화라 전역이 대체 못 함**(보존, 이름충돌 시 프로젝트 우선). 5단계 파이프라인 자료조사=researcher(전역), 검수=code-reviewer/test-auditor(전역)+v3-*(도메인).

## 공유 규율 + 역할 플레이북 (모든 spawn의 기본, 2026-06-09)

- **`_SHARED_DOCTRINE.md`** = 모든 서브에이전트 공유 *규율*(사실·역할경계·맹신금지·**Codex-optional 독립성 티어**·출력계약·드리프트·**§7 차용자산 활용**[thinking-models 렌즈·업그레이드 원칙 I/D/B·글로벌 스킬+V3 우선]·안티패턴). 코드화 에이전트는 본문 첫 줄에서 가리키고, **임시 spawn은 프롬프트에 한 줄 임베드**.
- **`_ROLE_PLAYBOOKS.md`** = 자체(Claude) spawn 역할별 *방법론*(explore/test-gap/parallel-impl/adversarial-review). Codex 구독과 무관하게 자체 spawn이 정밀히 일하도록(대표님 지침: Codex 과의존 회피).
- **메인 spawn 시 한 줄 임베드**: `이 작업: .claude/agents/_SHARED_DOCTRINE.md 규율 + _ROLE_PLAYBOOKS.md §<역할>을 따른다(먼저 읽어라).` + 사실만 전달(내 결론 주입 금지=anchoring 차단).
- **적대 검수 1순위 = `deep-review` 하니스**(`.claude/workflows/deep-review.js`, 다관점 find→refute). 단발 1렌즈보다 강함.

## 카탈로그

| 에이전트 | 계열 | tools | 발동(CHECKS class) | 권위 SSOT |
|---|---|---|---|---|
| `coder` | 🟦 maker (V3 배포 2026-07-02) | Read·Edit·Write·Grep·Glob·Bash | 좁은범위 구현(lead 파일목록 기반) — order-path 인접은 byte-identity 증명·lead 승인 | `_SHARED_DOCTRINE`·aibrain `ROLES §maker`·principles A~I·security.md |
| `qa` | 🟦 verifier (V3 배포 2026-07-02) | read-only(+Bash RO, no Edit/Write) | 구현 후 실행검증 — pytest·ruff·import smoke·boot guard·kill_switch state | `_SHARED_DOCTRINE`·aibrain `ROLES §test-gap`·workflow.md |
| `safety-auditor` | 🟦 자체 스택(⛔Codex 중단) | read-only(no Edit/Write) | risk/safety — v3_trader 주문경로·risk·kill_switch·execution·position·runtime | 본문 §2 안전 불변식·CHECKS·security.md |
| `quant-reviewer` | 🟦 자체 스택(⛔Codex 중단) | read-only(no Edit/Write) | signal/quant·learning-loop — scanner 신호·reject_tracker·enrichment·engine/shared/quant·indicator | `v3-quant-design` 스킬·본문 §핵심검사·MISSION §G |
| `strategy-reviewer` | 🟦 자체 스택(⛔Codex 중단) | read-only(no Edit/Write) | 전략·사이징·유니버스 변경·라이브 승격 전 — 생존편향·레짐 knife-edge·**사이징 파산(S0)**·premise_audit(quant-reviewer/safety-auditor 미커버 4갭) | 본문 §핵심검사 4갭·`_ROLE_PLAYBOOKS §adversarial-review`(aibrain domains/invest 템플릿 각색) |

> **build 팀 완전배선(2026-07-02)**: `coder`(maker)·`qa`(실행검증)·`safety-auditor`+`quant-reviewer`(적대검증)·전역 `code-reviewer`·`test-auditor`. **backtester 미배포** — V3는 backtest.py 없음(prior-first 조정 루프=pytest+shadow forward+verdict/cohort). "숫자 증거"는 `qa`+`quant-reviewer`+`/verdict` 커버(존재않는 harness 참조 회피·원칙 A).

## aibrain LOOP ⑤ VERIFY 호출 매핑

변경의 impact class(`CHECKS.md`)에 따라 메인 Claude/LOOP 가 spawn:
- `risk/safety` 변경 → **safety-auditor** (라이브 점화·셰이크아웃 전 필수)
- `signal/quant`·`learning-loop` 변경 → **quant-reviewer**
- `전략·사이징·유니버스` 변경 또는 **라이브 승격 전** → **strategy-reviewer** (생존편향·레짐·사이징 파산 S0·premise_audit — quant-reviewer/safety-auditor 미커버 4갭만)
- 두 에이전트 모두 내부에서 `mcp__codex__codex`(독립 2차 모델)를 의무 호출 — Claude 계열끼리는 맹점을 공유하므로 적대검증은 반드시 Codex.

## 설계 원칙 (왜 이 둘만 먼저인가)

- **검증류 = read-only 구조강제**: Edit/Write 도구를 frontmatter 에서 제외해 "검수자가 코드 수정" 을 구조적으로 차단(PreToolUse protected_paths hook 이 추가 백스톱).
- **새 기준 정의 금지**: 페르소나는 기존 기준의 *위반 탐지*만. 중복 SSOT 0.
- explore/test-hunter/porter 등 Claude 계열 보조 에이전트는 generic Explore/general-purpose 로 충분히 돌던 것 → 진짜 반복 spawn 패턴이 관측되면 그때 코드화(과설계 회피).
- ⚠️ agent frontmatter `tools` 는 path-scoped Write 미지원(flat allowlist). Write 보유 에이전트 신설 시 경로경계는 '본문 규약 + 사후 Files-changed 감사 + protected_paths hook' 으로 강제.
