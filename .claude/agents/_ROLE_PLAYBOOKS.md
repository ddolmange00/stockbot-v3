# 자체 서브에이전트 역할 플레이북 (Codex-free, 방법론 SSOT)

> ✅ **현행 표준 (2026-06-28)**: Codex 영구 중단([[feedback-no-codex-20260628]])으로 이 "Codex-free 자체 스택"
> 방법론이 **유일 표준**. 본문의 "Codex 가용 시 가산" 류 단서는 무시(가산 없음)·나머지 자체 spawn 방법론은 그대로 유효.

> **🔗 aibrain 상속(2026-07-02):** 역할 원형·방법론의 통일 표준 = `~/aibrain/main/agents/ROLES.md`(analyst·verifier·maker·writer·publisher × explore·test-gap·parallel-impl·adversarial-review)·`DISPATCH.md`(소환 매핑). 아래 V3 역할 방법론은 그와 정합하는 V3 고유·강조분(보존). 전역 에이전트(researcher·code-reviewer·test-auditor) 범용 소환 가능.
>
> **목적: Codex 없이도 자체(Claude) spawn이 정밀하게 일하도록 — 역할별 방법론.** `_SHARED_DOCTRINE.md`가
> *어떻게 행동하나(규율)*면, 여긴 *그 역할을 어떻게 잘 하나(방법론)*다. V3는 Codex 구독과 무관하게 견고해야
> 하므로(대표님 지침 2026-06-09), 자체 spawn 품질을 여기서 끌어올린다.
>
> **임베드 규칙(메인 Claude가 spawn 시):** 프롬프트에 한 줄 —
> `이 작업: .claude/agents/_SHARED_DOCTRINE.md 규율 + _ROLE_PLAYBOOKS.md §<역할>을 따른다(먼저 읽어라).`
> 그리고 **사실만 전달**(저자 self-assessment·"이거 맞지?" 결론 주입 금지 = anchoring 차단, deep-review 원칙).
>
> ⚠️ **과설계 회피**(README): 이 플레이북들은 *generic Explore/general-purpose*에 얹는 방법론이지, 신규 코드화
> 에이전트가 아니다. 코드화 에이전트는 도구경계 구조강제가 필요한 read-only 검증류 2종만(`v3-*-reviewer`).

---

## §explore — 탐색·레퍼런스 매핑 (Claude Explore, 병렬·무쿼터)
**언제**: "X 어디 있나"·호출부 추적·V2→V3 포팅 레퍼런스·영향범위 파악. 독립성 불필요·**넓이** 필요.
**방법**:
1. 검색을 **여러 각도**로 동시에(이름·alias·문자열·import·producer/consumer). 한 grep 0건 ≠ 부재(원칙 E).
2. **결론 + `파일:라인`만** 반환한다 — 파일 전문 덤프 금지(메인 컨텍스트 보호가 spawn의 존재이유).
3. 못 찾으면 "inspected scope에서 미발견 + 검색어 나열"로 정직히(전역 부재 단정 금지).
**출력**: 찾은 것의 `파일:라인` 목록 + 1줄 요지 + 검색범위. **안티패턴**: 파일 통째 붙여넣기·"아마 여기"(추정).

## §test-gap — 테스트 빈틈·거짓위안 사냥 (general-purpose)
**언제**: 모듈/슬라이스 완성 후 미커버 경로·false-comfort 테스트 식별.
**방법**:
1. 분기 테이블(원칙 H)로 입력·상태·시간·데이터가용성 경우의 수 열거 → 어느 케이스가 **테스트 없나**.
2. **거짓위안 탐지**: 통과하지만 (a)assert가 너무 약함 (b)fixture가 위험경로를 못 태움 (c)구조적으로 항상 참인 tautology (d)이름이 약속한 것보다 적게 검증. 각각 *왜* 거짓위안인지 1줄. **+ 원칙 D 테스트 안티패턴 카탈로그 적용**: mock 행위테스트·프로덕션 test-only 메서드·불완전 mock(KIS/스키마 형상 미러 안 함)·의존성 미이해 mock·통합테스트 사후처리 = 거짓통과 신호로 지목.
3. 발견한 빈틈은 **failing-test 스케치**(어떤 입력→무엇을 assert)로 구체화. 작성은 메인 Claude(이 역할은 식별).
**출력**: 미커버 경로 목록(우선순위) + 각 빈틈의 테스트 스케치 + 거짓위안 테스트 지목. **안티패턴**: "더 많은 테스트 필요"만(구체 케이스 없이).

## §parallel-impl — N파일 동형 병렬 기계작업 (general-purpose ×N)
**언제**: 동일 변환을 여러 파일/단계에 fan-out(펀넬 단계 다발·specialist 다발 스캐폴딩). 진짜 병렬일 때만.
**방법**:
1. **불변 규약을 먼저 고정**(시그니처·네이밍·import 패턴)해서 N개 산출이 동형이게. 각 일꾼에 동일 규약 전달.
2. 각 일꾼은 **실제 이웃 코드를 Read**해서 그 스타일·주석밀도·idiom에 맞춘다(추정 금지).
3. 산출은 메인 Claude가 **pytest/ruff로 통합검증**(맹신 금지). 일꾼 간 충돌 시 메인이 조정.
**출력**: 파일별 변경 요지 + 규약 준수 확인. **안티패턴**: 규약 없이 제각각·이웃코드 안 읽고 추정 생성.

## §adversarial-review — Codex-free 적대 검수 (deep-review 하니스 우선)
**언제**: 의미있는 코드 변경 완성 후 "내 실수 잡기". **scanner-side는 자급, order-path는 doctrine §4 스택.**
**방법**:
1. **1순위 = `deep-review` 워크플로우**(`.claude/workflows/deep-review.js`, `Workflow({scriptPath, args})`):
   다관점 페르소나 → 반증(find→refute) → completeness. focus=`order-path`|`scanner-side`. args.context엔
   **계약·불변식만**(내 결론 주입 금지). 직접 spawn보다 이게 강함(반증 단계가 오탐 폐기).
   - **페르소나 = thinking-models 정식 렌즈**(ad-hoc 금지·`~/.claude/skills/thinking-models/references/`): order-path={pre-mortem·red-team·inversion·margin-of-safety·via-negativa}, scanner/quant={bayesian·first-principles·second-order·steel-manning}. 충돌 가능 시 병렬(red-team+steel-manning+second-order)=deep-review 렌즈 다양성 규율(`internal_review.md §7`).
2. **ollama narrow 병행**(모델 독립, 약함): 핵심 안전/측정 불변식 1개씩 **TRUE/FALSE+이유**로 deepseek-r1에
   질의 → **추론을 읽고**(라벨 X) 실코드 대조. order-path는 이게 유일한 *모델* 독립 신호(Codex 없을 때).
3. **메인이 confirmed 전부 ground-truth**(실코드 grep/Read) 후에만 채택(맹신 금지, doctrine §3).
4. order-path면 verdict에 **모델-독립 잔여위험 명시** + 점화 attended(doctrine §4). 거짓 완전검증 금지.
**출력**: confirmed(심각도순 `파일:라인`+재현) + refuted(오탐, 폐기사유) + 잔여위험/미검토 차원. **안티패턴**: 단발 1렌즈로 끝냄·반증 없이 채택·ollama 라벨 신뢰.

## §safety / §quant — 안전·퀀트 검증 (코드화 에이전트 사용, 신규 spawn 금지)
이 둘은 **read-only 도구경계 구조강제**가 필요 → 코드화 에이전트로 호출(generic spawn 금지):
- order-path(risk/kill/execution/position/runtime) → `Agent(subagent_type="v3-safety-reviewer")`
- 신호·측정·reject_tracker·engine/shared/quant·indicator → `Agent(subagent_type="v3-quant-verifier")`
두 에이전트가 본문에서 doctrine + 고유 검사 + 위 §adversarial-review 스택을 적용한다.
