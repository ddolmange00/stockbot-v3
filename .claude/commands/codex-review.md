---
description: Codex(독립 2차 모델)에게 적대적 코드 검수를 위임한다. 인자=검수 대상(파일/모듈/diff 설명)
---

너는 Codex MCP 에이전트(`mcp__codex__codex`)를 **독립 검수자**로 소환한다. Codex는 너와 다른 모델이라 너의 맹점을 잡는 것이 목적이다.

## 대상
$ARGUMENTS
(비어 있으면 현재 작업 중인 diff. `git diff main...HEAD` 또는 working tree 기준으로 범위를 먼저 확정해 Codex 프롬프트에 명시하라.)

## 실행
`mcp__codex__codex`를 호출한다:
- `cwd`: `/Users/ljm/STOCKBOT_V3`
- `sandbox`: `read-only` (검수는 절대 파일 수정 금지)
- `approval-policy`: `never`
- `prompt`: 아래를 채워 전달
  - 대상 파일/범위를 명시하고 "직접 읽어서" 검수하라고 지시
  - 검수 축: ① 정확성 버그 ② None/NaN/division-by-zero/lookahead ③ 호출부·반환값·필드명 정합성(이 레포는 V2에서 VWAP 필드명 불일치로 신호 100% 불발 사고가 있었음 — 추정 필드명을 의심하라) ④ 기존 기능 회귀 ⑤ 안전 불변식 위반
  - 출력 형식 요구: `[심각도 CRITICAL/MAJOR/MINOR] 파일:라인 — 증상 — 근본원인 — 권고` 리스트. 칭찬·요약 금지, 발견만.

## 검수 후 (중요 — 원칙 A/E)
Codex 출력을 **그대로 믿지 마라.** Codex도 환각한다. 각 지적을:
1. 실제 코드를 grep/Read로 직접 대조해 사실 확인
2. 진짜 결함만 채택, 오탐은 기각(기각 이유 1줄)
3. 채택 항목을 심각도순으로 정리해 대표님께 보고. 수정 여부는 대표님 결정 후 진행

비용은 ChatGPT Pro 쿼터(Claude 토큰 아님). 의미 있는 시점에만 호출하라.
