---
description: non-Claude 로컬 모델(ollama deepseek-r1)에게 모델-독립 적대검수를 위임한다(codex 대체·외부 전송 0). 인자=파일경로들 또는 --diff
---

너는 **모델-독립 검수 채널**을 소환한다. codex(gpt-5.5) 막힘/일몰 후, *너(Claude)와 다른 모델*(non-Claude)의
시각으로 맹점을 잡는 게 목적이다. 도구 = `scripts/llm/independent_review.py`.
- **표준 = 로컬 ollama `deepseek-r1:7b`** — 코드가 기기 밖으로 안 나감 = 유출 0·무료·키 불필요.
- **⛔ 외부 전송 없음.** STOCKBOT 정책(2026-06-27): 외부 무료 LLM 검수는 frontier 미달 + Claude Code classifier 가
  repo 코드 송출을 hard-block 해 폐기됨([[reference-codex-free-alternative-20260627]]). 외부 frontier 가 필요하면 대표님 ChatGPT-웹 수동검수.
- **`/deep-review` 와의 관계**: deep-review = 다관점 Claude(맥락-독립이나 *모델-독립 아님*). indie-review = 진짜 다른 모델
  (모델-독립이나 *추론력은 약함*). **둘은 순수 가산** — order-path 고위험은 둘 다 돌려 커버리지를 겹쳐라.

## 대상
$ARGUMENTS
(비어 있으면 `--diff` 로 working-tree 변경 검수. 특정 파일이면 경로 나열. 옵션: `--focus order-path|scanner-side|general`, `--context "의도 한 줄"`.)

## 실행
Bash 로 호출:
```
.venv/bin/python scripts/llm/independent_review.py <파일들|--diff> [--focus ...] [--context "..."]
```
- 로컬 ollama 가동 중이어야 함(`ollama list` 로 deepseek-r1:7b 확인). 외부 옵션 없음.
- read-only — 파일 수정 안 함. `.env`/secret/auth.json/.key 의심 파일은 전송 전 자동 차단.
- 출력 = `[S0~S3] file:line — 증상 — 근본원인 — 권고` + VERDICT + "S0 present?".
  (S0=실거래누수/정책위반/lookahead · S1=리스크오산/stoploss버그 · S2=logic/edge · S3=style/refactor)

## 검수 후 (맹신 금지 — 원칙 A/E)
deepseek-r1:7b 출력을 **그대로 믿지 마라.** Opus/gpt-5.5 보다 추론력이 약하고 환각도 한다. 각 지적을:
1. 실코드를 grep/Read 로 직접 대조해 사실 확인
2. **accepted / rejected / uncertain** 3분류 + 근거 1줄씩
3. accepted 를 S등급순으로 대표님께 보고. 수정 여부는 대표님 결정 후
4. **🚫 accepted S0 가 1개라도 있으면 해소 전 진행 금지.** S1 보완 우선, S2/S3 defer 가능
5. **정직 한계**: 이 채널은 모델-독립이나 *능력*은 frontier 미만. order-path 최고위험 S0 는 `/deep-review` 와 겹쳐 돌리고,
   verdict 에 커버리지(deep-review + indie 둘 다 / 한쪽만)를 명시하라.
