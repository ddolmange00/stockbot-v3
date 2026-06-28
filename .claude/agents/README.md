# .claude/agents — 코드화된 조직 (검증 부서)

> ⛔ **Codex/`codex-*`·`/gemini-review` 비활성 (2026-06-28·[[feedback-no-codex-20260628]])**: 검수=자체 스택 단독. 카탈로그의 codex-* 슬래시 매핑은 무효(보존).

> 색인일 뿐 권위 아님. 각 에이전트의 기준 SSOT 는 본문에 링크된 원본(`CHECKS.md`·`codex-*` 슬래시·`v3-quant-design` 스킬·`PROFILE.yaml`)이다. README 는 카탈로그·호출 매핑만.

## 공유 규율 + 역할 플레이북 (모든 spawn의 기본, 2026-06-09)

- **`_SHARED_DOCTRINE.md`** = 모든 서브에이전트 공유 *규율*(사실·역할경계·맹신금지·**Codex-optional 독립성 티어**·출력계약·드리프트·**§7 차용자산 활용**[thinking-models 렌즈·업그레이드 원칙 I/D/B·글로벌 스킬+V3 우선]·안티패턴). 코드화 에이전트는 본문 첫 줄에서 가리키고, **임시 spawn은 프롬프트에 한 줄 임베드**.
- **`_ROLE_PLAYBOOKS.md`** = 자체(Claude) spawn 역할별 *방법론*(explore/test-gap/parallel-impl/adversarial-review). Codex 구독과 무관하게 자체 spawn이 정밀히 일하도록(대표님 지침: Codex 과의존 회피).
- **메인 spawn 시 한 줄 임베드**: `이 작업: .claude/agents/_SHARED_DOCTRINE.md 규율 + _ROLE_PLAYBOOKS.md §<역할>을 따른다(먼저 읽어라).` + 사실만 전달(내 결론 주입 금지=anchoring 차단).
- **적대 검수 1순위 = `deep-review` 하니스**(`.claude/workflows/deep-review.js`, 다관점 find→refute). 단발 1렌즈보다 강함.

## 카탈로그

| 에이전트 | 계열 | tools | 발동(CHECKS class) | 권위 SSOT |
|---|---|---|---|---|
| `v3-safety-reviewer` | 🟪 Codex 위임(독립) | read-only(+codex, no Edit/Write) | risk/safety — v3_trader 주문경로·risk·kill_switch·execution·position·runtime | `codex-safety.md`·CHECKS·security.md |
| `v3-quant-verifier` | 🟪 Codex 위임(독립) | read-only(+codex, no Edit/Write) | signal/quant·learning-loop — scanner 신호·reject_tracker·enrichment·engine/shared/quant·indicator | `v3-quant-design` 스킬·`codex-quant.md`·MISSION §G |

## aibrain LOOP ⑤ VERIFY 호출 매핑

변경의 impact class(`CHECKS.md`)에 따라 메인 Claude/LOOP 가 spawn:
- `risk/safety` 변경 → **v3-safety-reviewer** (라이브 점화·셰이크아웃 전 필수)
- `signal/quant`·`learning-loop` 변경 → **v3-quant-verifier**
- 두 에이전트 모두 내부에서 `mcp__codex__codex`(독립 2차 모델)를 의무 호출 — Claude 계열끼리는 맹점을 공유하므로 적대검증은 반드시 Codex.

## 설계 원칙 (왜 이 둘만 먼저인가)

- **검증류 = read-only 구조강제**: Edit/Write 도구를 frontmatter 에서 제외해 "검수자가 코드 수정" 을 구조적으로 차단(PreToolUse protected_paths hook 이 추가 백스톱).
- **새 기준 정의 금지**: 페르소나는 기존 기준의 *위반 탐지*만. 중복 SSOT 0.
- explore/test-hunter/porter 등 Claude 계열 보조 에이전트는 generic Explore/general-purpose 로 충분히 돌던 것 → 진짜 반복 spawn 패턴이 관측되면 그때 코드화(과설계 회피).
- ⚠️ agent frontmatter `tools` 는 path-scoped Write 미지원(flat allowlist). Write 보유 에이전트 신설 시 경로경계는 '본문 규약 + 사후 Files-changed 감사 + protected_paths hook' 으로 강제.
