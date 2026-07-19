# aibrain 인테이크 (자료 분류·라우팅 레이어)

> 대표님 지시(2026-06-14): "내가 자료 던져주거나 자체적으로 자료파일 생성할 때 각 자료를 어떤 모듈/
> 어떤 시스템에 적용할지 분류해서 정리." 들어오는 자료를 분류·인덱싱·승격추적해 "한눈에" 관리한다.

## 역할 (≠ backlog · ≠ ideas · ≠ META_LOG)

| 레이어 | 무엇 | 위치 |
|---|---|---|
| **intake** (여기) | 원자료/아이디어 **카탈로그·분류** (무엇이 들어왔나·어디에 쓸까, 다대다) | `aibrain/intake/IN-*.md` |
| backlog | **실행 계약** (언제 누가 구현, 승격된 것만) | `aibrain/state/backlog/AB-*.md` |
| ideas | 원칙F **세션 raw 발산** (정제 전 brainstorm) | `aibrain/knowledge/ideas/` |
| research | 외부 자료 **원본 dump** (raw 1차출처, intake가 `source_ref`로 가리킴) | `aibrain/research/` |
| META_LOG | 거버넌스 **원장**(hash-chain) — 자료 카탈로그 아님 | `aibrain/state/META_LOG/` |

> ⚠️ 사실 정정(검수): `aibrain/research/`는 git-tracked 1차출처 dump다(untracked 아님). 진짜 갭은
> "원본 위에 **분류·라우팅 레이어가 없어** 자료가 어디에 쓰일지 추적이 안 됨" — intake가 그 레이어다.

## 흐름

```
자료 수신(research 스캔 / 대표님 drop / session-idea)
  → IN-NNNN.md 생성(분류: target_modules·applies_to_systems·status=new)   [필수필드 5종만]
  → intake_index.py --generate (INDEX.md 한눈 대시보드 갱신)
  → triage(status=triaged, 선택필드 채움)
  → 실행 가치 확정 시 승격: AB-*(실행계약) 또는 PHASES/슬라이스
       + IN 항목 linked_backlog/linked_slices 역참조 + status=applied
  → 미채택 = status=rejected/superseded (terminal — INDEX 하단 접힘)
```

## 규칙

1. **필수 5종만으로 입수**(id·source_ref·summary·target_modules·status). 나머지는 triage 시 — 입수 마찰 최소화.
2. **승격은 단방향**: intake(다대다 카탈로그) → backlog(승격된 실행계약). 같은 항목 양쪽 중복 누적 금지
   — 승격 후 IN `status=applied`로 라이프사이클 종결, `linked_backlog`로 양방향 추적.
3. **측정 게이트 이관(검수 fix)**: `measurement_gate`는 intake에선 *명시*만 한다(데이터 평면=강제력 0).
   승격 시 해당 AB-*의 `verification_required`/trial contract(validate_state가 실제 강제)로 **이관**되어야
   실효. 원칙 G: forward edge 측정 통과 전 family 가중 0(외부 백테스트 ≠ 우리 환경).
4. **라이프사이클 종료**: applied/rejected/superseded는 INDEX 하단 `<details>`로 접힘(누적 비대화 방지).
5. **라이선스**: 유료/제한 자료(예 mlfinlab All-Rights-Reserved)는 `license_note` 필수 — 코드 차용 전 LICENSE 직접 확인(research/00_index 경고 계승).
6. **engine 무접촉**: intake는 데이터 평면. `aibrain/engine/*` 강제기 무수정. `intake_index.py`는 manifest
   핀 대상 아님(boot 게이트 무손상). 검증은 별도 경량 `--check`.
7. **구 구조 제안 실행 금지**: 2026-07-19 이전 IN 항목은 삭제된 패키지 구조를 전제로 작성되어
   `superseded` 처리했다. 본문은 연구 이력일 뿐 실행 지침이 아니다. 다시 채택하려면 현재 코드를 재검증하고,
   현재 경로와 `flow_V2/PLAN.md`의 SH-ID를 가진 새 IN/AB 계약으로 재등록한다.

## 자료 던지는 법 (대표님)

- 간단: `aibrain/research/`에 raw 파일 두고 알려주시면 제가 IN-NNNN으로 분류.
- 또는 직접 `IN-NNNN.md`(필수 5종) 생성 후 `intake_index.py --generate`.

## 운영

- IN-* 추가/변경 후 `python3 scripts/aibrain/intake_index.py --generate` (INDEX 갱신).
- CI/세션종료 게이트(선택, owner 결정): `--check`로 스키마·INDEX drift 검출(exit≠0).
  ⚠️ 미배선 시 잔여위험 = INDEX drift 방치 가능(검수 missing 항목).
