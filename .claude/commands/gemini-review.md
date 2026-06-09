---
description: Gemini CLI(다른 모델 계열=Claude·Codex와 비상관)에게 적대적 코드 검수를 위임한다 — order-path 모델-독립 교차의 핵심. 인자=선택적 검수 범위
---

너는 **Gemini CLI**(`gemini`, Gemini 3.1 Pro)를 독립 적대 검수자로 소환한다. 가치 = **모델 독립**: Gemini는 Claude와도 Codex와도 다른 계열이라 두 모델이 *공유하는* 맹점을 잡는다(deep-review[Claude]·codex 검수가 못 메우는 weakness #2). order-path·라이브 점화 전 비상관 교차에 특히 쓴다.

## 전제 (auth — 1회, 대표님)
`gemini`는 인증 필요: `GEMINI_API_KEY`(무료, https://aistudio.google.com/apikey) 환경변수 또는 `gemini` 1회 OAuth 로그인(GCA). 미인증이면 호출이 "Please set an Auth method" 에러 → **검수 불가**: verdict를 `UNAVAILABLE (gemini unauthed)`로 정직 표기하고 codex/ollama narrow로 폴백(거짓 통과 금지). `command -v gemini` + `[ -n "$GEMINI_API_KEY" ] || ls ~/.gemini/oauth_creds.json`로 사전 확인.

## ⚠️ 무료 티어 quota 실측 (2026-06-10) — 단발만 작동, context-aware 불가
`GEMINI_API_KEY`는 `~/.zshenv`에 영속(Bash 자동 상속). 실측: ①OAuth(Code Assist) 무료 = quota 거의 0. ②AI Studio 키 = **단발 인라인 콜 작동**(`-p`로 코드를 프롬프트에 다 넣고 1콜), **그러나 `--yolo`(Gemini가 파일 직접 읽기=다수 콜)는 quota 소진**(retry 폭주, 출력 0). **함의**: 단발 인라인은 너가 인라인한 스니펫만 봐서 **context-blind** → 다른 파일의 방어(transport 예외래핑·position_factory build 가드·caller MAX_POSITIONS/dedup)를 못 봐 **false-positive를 낸다**(실측 L1·L2 5건 전부 오탐). → **무료 티어에선 실가치 낮음**: 쓰려면 (a)방어 표면까지 전부 인라인(거대 프롬프트) 또는 (b)유료 티어로 `--yolo` 해금. 맥락-인지 모델-독립이 필요하면 **Codex(`/codex-safety`, MCP 전체 repo read)** 우선. 그래도 쓸 땐 `-p`(no `--yolo`) 단발 + 방어 표면 인라인 + verdict에 "context-blind 한계" 명시. exhausted면 `UNAVAILABLE`→codex/ollama 폴백.

## 실행 (non-interactive, bounded)
검수 대상 diff/파일 + 계약·불변식을 모은 프롬프트로 호출. macOS엔 `timeout` 없음 → 백그라운드+sleep+kill로 상한(검수는 수 분 소요):
```bash
( gemini --yolo -p "$(cat <<'EOF'
You are an ADVERSARIAL code reviewer. Read the actual files (cite file:line). Try to BREAK these
safety/correctness invariants — find a REAL defect with a concrete repro, not vibes:
<여기에 대상 파일 경로 + 계약/불변식을 박는다. order-path면: naked/합성스톱·이중주문·EXIT 무게이트·
env 게이트 우회·체결가 날조·MAX_POSITIONS. 결론은 주입하지 않는다(anchoring 차단).>
Output: [CRITICAL/MAJOR/MINOR] file:line — invariant — repro — fix. Findings only, no praise.
EOF
)" > /tmp/gemini_review.out 2> /tmp/gemini_review.err & echo $! > /tmp/gemini_pid ) ; sleep 480 ; kill "$(cat /tmp/gemini_pid)" 2>/dev/null ; cat /tmp/gemini_review.out
```
(`--yolo`=관련 파일 읽기 tool-confirm 안 막힘. 대상이 작으면 sleep 단축.)

## 검수 후 (맹신 금지, 원칙 A/E/I)
Gemini도 환각한다 — 각 지적을 **실코드 grep/Read로 직접 대조**(①사실 ②V3 안전/맥락 옳은가 2단계). 진짜만 채택, 오탐 기각(각 1줄 근거). 채택 결함은 버그 4요소로 정리·대표님 보고. 이 결과는 deep-review(Claude 다관점)·codex 교차를 **대체 아닌 보강**(독립 시각 가산). order-path면 CRITICAL은 라이브 점화 전 해소 + verdict에 검증 backend(gemini/codex/deep-review/ollama) 명시.

$ARGUMENTS
