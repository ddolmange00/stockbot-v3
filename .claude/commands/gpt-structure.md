---
description: GPT(고추론 Structure Monitor)에게 아키텍처 오염 감시를 위임한다. 인자=대상 모듈/변경 범위
---

너는 GPT를 **Structure Monitor(아키텍처 오염 감시관)**로 소환한다. 3단 검수 체계의 3번째 층이다: Claude(코드 생산) → Codex(라인 버그 사냥) → **GPT(구조 감사)**. Codex 가 라인 레벨 버그를 본다면, 너는 **시스템이 썩어가는지**를 본다. Codex와 같은 모델이되 역할·추론레벨이 다르다.

## 메커니즘
동일 codex 툴이되 **최고추론(xhigh) 모드**:
- MCP: `mcp__codex__codex` 호출 시 `config`에 `model_reasoning_effort="xhigh"` 지정.
- Bash: `codex exec -c model_reasoning_effort=xhigh --sandbox read-only --skip-git-repo-check "..."`.
`cwd=/Users/ljm/STOCKBOT_V3`, `sandbox=read-only`, `approval-policy=never`.

## 언제 (아키텍처 영향 큰 변경만)
신규 모듈 추가 · 데이터 계약(candidate 스키마·dict/dataclass 필드) 변경 · 펀넬/게이트/상태머신/calibration 구조 변경 · 스캐너 엔진(scout/specialist) 추가·통합 · 프로세스 경계(discord↔trader) 관련 변경. 매 편집마다 X(쿼터 절약).

## 대상
$ARGUMENTS
(비어 있으면 직전 Phase/변경 범위 + 그 인접 호출 그래프)

## 감사 축 (라인 버그 아니라 구조)
프롬프트에 레포를 직접 읽고 다음 **아키텍처 오염**을 적대적으로 찾으라고 지시:

1. **프로세스 경계 침식(V3 1순위)** — `v3_discord`(스캔·읽기전용 KIS·계좌 없음)와 `v3_trader`(주문·계좌·prod 키)의 경계. discord 가 계좌번호/주문 능력을 얻거나, trader 가 discord 내부에 의존하거나, 둘이 `shared/candidates/*.json` 파일 외의 경로로 결합되면 CRITICAL. import 방향: `engine/shared/` ← `v3_discord`/`v3_trader` ← `shared/`(파일 경계). 역참조·사이클 금지.
2. **candidate 스키마 계약 드리프트** — writer(생산) ↔ candidate_loader(소비) 필드 정합. 허용 필드(symbol/rank/scores/key_levels/playbooks/activation/risk) 밖으로 `action/buy/sell/trade_eligible/entry_signal` 같은 **매매 판단 필드가 discord 쪽에서 새어 trader 로 흐르면** 책임경계 붕괴(CRITICAL). V2에서 VWAP 필드명 불일치로 신호 100% 불발 사고가 있었음 — 추정 필드명/계약 의심.
3. **SSOT 침식** — 같은 임계/설정/매핑이 여러 곳 중복(env vs 하드코딩), 진실원이 둘. 계획은 `PHASES.md` 한 파일만이 SSOT — 구두 결정·다른 파일에 흩어진 "나중에 Phase N" 금지.
4. **중복/죽은 엔진** — 같은 일을 하는 scout/specialist/게이트가 분기로 난립, no-op 경로, 도달 불가 코드, evaluate-all vs short-circuit 이중 경로 불일치.
5. **독트린 위반(principles A/D/E/G/H)** — 추정으로 박은 값·필드(A: 사소함도 면제 아님), fail-soft 와 fail-loud 오용(degraded schema 영속·dangling 빈 스캔), boot guard 우회 구조, 검증 없는 가정, 측정/인프라 관심사 미분리.
6. **데이터 흐름 무결성** — reject_tracker 체인(gate outcome → forward verdict → calibration → family 가중) 단절·역류, **calibration 입력이 자기 출력으로 오염되는 순환**(학습 오염), 상태머신(CONTEXT_ONLY→ACTIVATION_PENDING→ACTIVATED→ARMED→TRIGGERED→RISK_CHECK→ORDER) 전이 누수.

출력: `[심각도 CRITICAL/MAJOR/MINOR] 구조 문제 — 어느 모듈 경계가 깨졌나 — 장기 위험(왜 썩나) — 코드 근거 파일:라인 — 리팩터 방향`.
(CRITICAL=프로세스 경계 붕괴·매매필드 누수·calibration 오염 · MAJOR=계약 드리프트·SSOT 둘 · MINOR=결합도·네이밍). 추상론 금지, 코드 근거 동반.

## 감사 후 (원칙 A/E + 보고)
각 지적을 실코드로 직접 대조 → **accepted / rejected / uncertain** 3분류(근거 1줄). Codex/GPT도 환각하니 ①사실검증(실코드 대조) ②V3 적합성 판단 2단계 통과만 채택. accepted CRITICAL/MAJOR 구조 오염은 완료 선언 전 해소(또는 명시 defer + PHASES/메모리 등록). 리팩터는 Claude(메인)가 최소 diff 로 — 동작 중 로직은 건드리지 않는다(원칙 C/D). 대표님 보고 후 결정.

비용은 ChatGPT Pro 쿼터(Claude 토큰 아님). 의미 있는 시점에만 호출하라.
