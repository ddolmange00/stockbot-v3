# CHECKS — STOCKBOT V3 검증 매트릭스

> impact/변경 class → 반드시 실행할 검증. `verification_required`(backlog frontmatter)의 값이 이 표의 class.
> validate_state가 `impact_scope ∪ touched_paths/tags 파생 impact`를 max-risk로 강제(자가태그 우회 차단).

## check class → 실제 검증 (PROFILE.yaml checks와 매핑)

> ⛔ **Codex 중단(2026-06-28·[[feedback-no-codex-20260628]])**: 아래 "독립 2차" 열의 `/codex-*` 슬래시는 **삭제됨(2026-07-02)**. 현행 적대검수 = **자체 스택**: `v3-safety-reviewer`/`v3-quant-verifier`(본문 체크리스트) + `/deep-review` 하니스 + 자체 narrow-verifier + pytest/ruff/grep. 모델-독립 부재는 verdict에 정직 표기(`self-reviewed, no cross-model`).

| check class | 무엇을 실행/확인 | 적대검수(자체 스택) |
|---|---|---|
| `docs-only` | 문서/주석만. 코드 영향 0. cleanliness grep만 | 불요 |
| `internal-logic` | `pytest`(영향 테스트) + `ruff`. 순수 로직·리팩터 | 선택(deep-review) |
| `signal/quant` | `pytest` + `ruff` + lookahead/과적합/NaN/division 점검 | **의무 `v3-quant-verifier`** |
| `risk/safety` | `pytest` + `ruff` + 주문경로 게이트·naked·합성스톱·kill_switch 점검 | **의무 `v3-safety-reviewer` + deep-review order-path 렌즈** |
| `learning-loop` | `pytest` + 측정 정직성(net-of-cost·forward look-ahead·표본하한·family 비움) | **의무 `v3-quant-verifier`** |
| `infra/config` | import smoke + boot guard(discord/trader env) 정상 + 영향 테스트 | 선택 |
| `external/security` | 비밀 미출력 + 키 스코프 격리 + boot guard | **의무 `v3-safety-reviewer`** |

## 공통 (모든 코드 변경 — POLICY 검증된-완료)
- `.venv/bin/pytest tests/ -q` green (또는 영향 범위 + 전체 1회).
- `.venv/bin/ruff check ...` 0 errors.
- cleanliness grep: `print(`/`TODO`/`FIXME`/`except: pass`/dead code 0.
- env 비밀값 출력 0. `shared/candidates` 직접 수정 0(tests는 tmp_path).
- boot guard 정상(discord=KIS_ACCOUNT_NO/ENABLE_TRADING 차단, trader=paper/prod 일치).

## impact_scope → 허용 check (validate_state IMPACT_ACCEPTABLE 미러)
- `learning` → {learning-loop}
- `safety` / `execution` → {risk/safety, external/security}
- `revenue` → {risk/safety, learning-loop, signal/quant, internal-logic, external/security}
- `infra` → {infra/config, internal-logic, risk/safety, learning-loop, external/security}
- `code-quality` / `docs` → 요구 없음(자유)

## 완료 선언 전 (CHARTER 도메인 검증 주의사항 재확인)
lookahead / division-by-zero / NaN 날조 / KR 세션·거래일 / net-of-cost / 프로세스 격리.

## RECORD/세션종료 — SSOT 동기화 (표류 차단, 2026-06-08)
- 진행 커서 갱신은 `aibrain/state/STATUS.md` 한 곳만(단일 SSOT). 갱신 후
  `python3 scripts/aibrain/sync_claude_cursor.py` → CLAUDE.md §1 미러 자동 동기화 후 **함께 커밋**.
- 커밋 전 `sync_claude_cursor.py --check` 통과(미러≠STATUS 면 exit≠0). `tests/unit/test_aibrain_state.py` 가 CI 게이트.
- 신규 모듈은 `docs/module_map.md`(CLAUDE §3 슬림 포인터). CLAUDE.md 에 진행 상세 직접 적지 말 것.
- backlog item done 전이는 `python3 scripts/aibrain/record_cycle.py --item AB-XXXX --pytest "<N passed>" [--commit <sha>]`
  → JOURNAL 증거(AB-id+verified+clean pytest) 생성 + frontmatter + STATUS 재생성을 한 번에(done-evidence 계약 자동 충족).
