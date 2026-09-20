# STOCKBOT V3 작업 흐름

## 1. 시작

1. `git status --short`, branch, HEAD를 확인한다.
2. `aibrain/state/STATUS.md` 커서와 `PLAN.md` 열린 항목(슬라이스·ID)을 확인한다.
3. 건드릴 패키지의 `README.md`, `STRATEGY.md`/`ARCHITECTURE.md` 해당 절과 실제 코드를 대조한다.
4. dirty worktree의 기존 변경을 사용자 소유로 간주하고 보존한다.

## 2. 계획 문서 위치

- 열린 작업·슬라이스 순서·Live 게이트·대표님 결정 대기: `PLAN.md`(루트, 열린 항목만: 큰 그림·종결 게이트·슬라이스·색인) + `plan/<주제>.md`(세부 ID 목록, 설계 원문 보존 — 길이 때문에 요약하지 않고 쪼갠다)
- 매매 전략 규칙·임계·사이징·일과·회고: `STRATEGY.md`(정본, 5단 절차로만 개정)
- 구조·프로세스·경계·데이터 계층: `ARCHITECTURE.md`
- 구현 사실: 각 패키지 `README.md`(현재 사실만)
- 완료·폐기 기록: `CHANGELOG.md`와 git 이력
- 미장: 별도 트랙 없음. KR/US 통합 자본·같은 골격(`ARCHITECTURE.md` §4)

**계획 파일 신설 금지 (대표님 2026-07-19 확정 · 2026-09-14 재편):**

- 계획·설계의 전 계층 = 루트 6문서(`README`·`ARCHITECTURE`·`STRATEGY`·`DEVELOPMENT`·`PLAN`·`CHANGELOG`) +
  `plan/<주제>.md`(PLAN 의 세부, 대표님 2026-09-20) + **`plan/impl/IMP-*.md`(S8 단계별 구현 가이드, 대표님 2026-09-21 정식 허용)** + 패키지 `README.md`. `plan/impl/`은 새 독립 계획 계층이 아니라 `plan/S8.md`의 구현 상세를 단계별로 분리한 하위 문서다. **이 밖에 계획·설계·체크리스트·캠페인·리포트 파일을 새로 만들지 않는다.**
  조사·감사 보고서(계획 아님)만 `docs/research/YYYY-MM-DD-<slug>/` 에 frontmatter 와 함께 적재한다
  (전역 `PROJECT_LAYOUT.md` §4). 진행상황 표면 = 커맨더센터가 `PLAN.md §1`·`aibrain/state/STATUS.md` 를 직게시.
- 새 작업·발견·잔여는 `plan/<주제>.md` 해당 절에 ID 를 붙여 추가한다(루트 PLAN 은 색인·큰 그림·슬라이스만). 전략 본문은 `STRATEGY.md`, 구조 본문은
  `ARCHITECTURE.md`, 구현 사실은 패키지 `README.md`. 닫힌 항목은 `PLAN.md` 에서 지우고 `CHANGELOG.md` 한 줄로.
- 문서에는 현재 사실만 남긴다. "구 경로"·"예전에는"·날짜 경위 서술을 남기지 않는다. 우선순위는 **PLAN.md(+plan/) 하나**로만 읽힌다.
- 문서 재편은 열린 잔여의 **항목별 승계 대조 없이 완료 선언 금지**(ID·임계까지).

## 3. 실행 순서

```text
사실 확인 → 문제/성공조건 고정 → 세부 plan → 테스트/재현 → 구현 → 검수 → 문서 동기화
```

- 버그는 stack trace와 데이터 흐름으로 근본 원인을 찾는다.
- 코드 변경은 테스트가 가능한 경우 실패 재현을 먼저 만든다.
- 구현 중 발견한 새 범위는 현재 `PLAN.md` ID에 속하는지 판정하고, 아니면 작업을 확대하지 않고 소유 ID를 남긴다.
- 실제 runtime composition을 확인하지 않은 기능은 완료 처리하지 않는다.
- **매매 전략의 신규 작성·규칙/임계/리밸런스 주기 변경은 전략 연구 5단 절차(`DEVELOPMENT.md` §4)를
  따른다.** 감사 2건 없이 백테스트 결과를 근거로 쓰지 않는다.

## 4. 서브에이전트

- 독립적으로 병렬화 가능한 구체 작업에만 사용한다.
- 모든 서브에이전트는 `.claude/agents/_SHARED_DOCTRINE.md`를 먼저 읽는다.
- 탐색은 결론을 주입하지 않고 파일·질문·범위만 전달한다.
- 검증 에이전트는 read-only, 구현 에이전트는 지정 파일만 쓴다.
- lead가 결과와 전체 diff를 직접 재검증한다.

라우팅은 `.claude/agents/README.md`를 따른다.

## 5. 검증

`aibrain/CHECKS.md`의 변경 분류를 따른다. Python 테스트는 시스템 Python이 아니라 `.venv/bin/python`을
사용한다.

```bash
.venv/bin/python -m pytest <영향 테스트> -q
.venv/bin/ruff check <영향 경로>
python3 scripts/aibrain/validate_state.py
python3 scripts/aibrain/sync_claude_cursor.py --check
git diff --check
```

- 실패는 숨기지 않고 환경 문제와 코드 문제를 분리한다.
- 실행한 검증만 보고한다.
- order-path·risk·kill·recovery는 `safety-auditor`, 신호·측정은 `quant-reviewer`, 전략 승격은
  `strategy-reviewer`의 read-only 감사를 추가한다.

## 6. 문서 동기화

- 열린 작업·게이트 변경 → `PLAN.md`
- 전략 규칙 변경 → `STRATEGY.md`(5단 절차); 구조 변경 → `ARCHITECTURE.md`; 구현 사실 변경 → 패키지 `README.md`
- STATUS에는 현재 커서 한 건만 유지(지금·다음). 완료 기록 → `CHANGELOG.md` 한 줄

삭제한 문서나 경로의 현행 참조가 0인지 검색한다. 역사 기록 안의 문자열은 삭제하지 않되 active instruction과
링크로 사용하지 않는다.

## 7. 보호 작업

대표님 명시 승인 없이는 다음을 수행하지 않는다.

- `env/`·비밀·계좌 설정 변경
- prod/실주문·kill 해제·launchd 활성화
- commit·push·PR
- 사용자 데이터·상태 원장 삭제
- `aibrain/engine/*` 변경

## 8. 완료 전 필수 — 주석·문서 최신화

**코드를 고쳤으면 그 코드를 설명하던 옛 서술을 같은 커밋에서 지우거나 고친다.** 남겨두면 다음
세션이 그것을 사실로 믿고 같은 조사를 반복하거나 잘못된 판단을 한다.

완료 선언 전 다음을 확인한다.

- [ ] 이번 변경으로 **사실이 바뀐 주석**을 전부 갱신했는가 (`미확인`·`미배선`·`TODO` 류를 수정 범위에서 grep)
- [ ] 같은 지점에 **주석이 여러 겹 쌓이지** 않았는가 (수정할 때마다 덧붙이면 서로 모순된 서술이
      공존한다 — 옛 문단을 지우고 한 덩어리로 합친다)
- [ ] **쓸모없어진 억제 지시자**가 남지 않았는가 (`# noqa`·`# type: ignore`·`pytest.mark.skip` —
      `ruff check` 가 `RUF100` 으로 잡아준다)
- [ ] 해결한 항목을 `PLAN.md` 에서 지우고 `CHANGELOG.md` 에 한 줄 적었는가
- [ ] 미해결로 남긴 것은 **미해결이라고 명시**했는가 (검증 못 한 것을 통과로 적지 않는다)

## 9. 완료 보고

- 달성한 결과
- 핵심 변경 파일
- 삭제/병합/역사 격리 항목
- 실행한 검증과 정확한 결과
- 미실행 검증과 잔여 위험
- 다음 `PLAN.md` ID 또는 대표님 결정 필요사항
