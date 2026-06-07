# .claude/agents — 코드화된 조직 (검증 부서)

> 색인일 뿐 권위 아님. 각 에이전트의 기준 SSOT 는 본문에 링크된 원본(`CHECKS.md`·`codex-*` 슬래시·`v3-quant-design` 스킬·`PROFILE.yaml`)이다. README 는 카탈로그·호출 매핑만.

## 카탈로그

| 에이전트 | 계열 | tools | 발동(CHECKS class) | 권위 SSOT |
|---|---|---|---|---|
| `v3-safety-reviewer` | 🟪 Codex 위임(독립) | read-only(+codex, no Edit/Write) | risk/safety — v3_trader 주문경로·risk·kill_switch·execution·position·runtime | `codex-safety.md`·CHECKS·security.md |
| `v3-quant-verifier` | 🟪 Codex 위임(독립) | read-only(+codex, no Edit/Write) | signal/quant·learning-loop — scanner 신호·reject_tracker·enrichment·common/quant·indicator | `v3-quant-design` 스킬·`codex-quant.md`·MISSION §G |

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
