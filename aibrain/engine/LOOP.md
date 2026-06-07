# LOOP — 자율 OODA 사이클 기동 지침

> 심장(수동 /loop 또는 cron)이 세션을 깨우면 **이 파일을 읽고 시작**한다.
> Claude는 무상태다. 연속성은 전적으로 `state/`의 파일에서 온다.
> 한 번의 기동 = 한 사이클 = 백로그 **1건** 처리 (욕심내지 않는다).

---

## 0. 기동 직후 부트 (먼저 읽을 것)

순서대로 읽는다. 추측 금지 — 실제 파일을 읽는다.

1. `aibrain/CHARTER.md` — 이 프로젝트가 추구하는 것·금지구역
1.5 `aibrain/MISSION.md` (있으면) — 주인님이 건 상시 사명. "내 개입 최소"의 핵심: 매번 지시 없어도 이 사명을 향해 일한다.
2. `aibrain/AUTHORITY.md` — 이 프로젝트의 active 권위 파일이 무엇인지
3. `aibrain/PROFILE.yaml` — test 명령·protected path·source root
4. `engine/POLICY.md`, `engine/APPROVAL.md` — 가드레일·승인 경계
5. `state/STATUS.md` — 지난 사이클이 어디서 멈췄나 (커서)
6. `state/PITFALLS.md` 최근 항목 — 같은 실수 반복 방지

이걸 안 읽고 행동하면 0-A(추정 금지) 위반이다.

### 0-A. 상태 검증 + 복구 (boot pre-flight — 강제, Codex S1-1/S1-2)
부트 직후, 행동 전 **불변식 검증기**를 돌린다(선언 아닌 기계 강제):
- `python3 scripts/aibrain_validate_state.py` — backlog 스키마·lock-claim·verification class·STATUS drift 검사.
- `python3 scripts/aibrain_manifest.py --verify` — 엔진 무결성(sync 표류 탐지).
- **위반 발견 시 reconcile 먼저**: stale `in-progress`(claimed_by 없거나 죽은 lock) → `backlog`로 복원(crash/중단 회복). 그 다음에야 새 작업 착수.
- 이 검증이 LOOP의 "선언≠집행" 갭을 닫는다. (위반 잔존 상태로 새 ACT 금지.)

---

## 1. 락 획득 (쓰기 세션이면 필수)

- 이번 기동이 코드/상태를 **쓰는** 사이클이면 `state/locks/project.lock`을 확인한다.
- 살아있는 lock(TTL 내, 다른 session id)이 있으면 → **쓰기 진입 금지**. read-only 관측만 하거나 종료.
- 없으면 atomic하게 lock 생성(`session_id`, `acquired_at`, `lease_until`). 사이클 끝/종료 시 해제.
- lock 규격은 `engine/STATE_SCHEMA.md` 참조.

---

## 2. OODA 사이클

### ① OBSERVE — 관측 (사실만 수집)
- `AUTHORITY.md`가 가리키는 결과/저널, 최근 `state/JOURNAL/`, 테스트 상태, 도메인 관측치(대시보드/로그)를 읽는다.
- "무엇이 바뀌었나 / 무엇이 깨졌나 / 무엇이 검증 안 됐나"만 적는다. 해석은 다음 단계.

### ② ORIENT — 진단
- 관측에서 **신호**를 뽑는다: 실패 테스트, 회귀, 미달 지표, 막힌 dependency, 반복되는 pitfall.
- 가설은 가설로 표기한다(0-D). 단정은 근거(파일:라인/수치) 있을 때만.

### ③ DECIDE — 1건 선정 (상태 기반, 모델 직관 아님)
선정은 **고정 우선순위**를 따른다. "흥미로운 개선"이 blocker를 밀어내지 못한다.
```
1순위  owner-pinned (주인님이 고정한 항목)
2순위  safety / 실거래·보안·정책 관련 결함
3순위  실패 중인 검증(failing checks) 복구
4순위  blocker dependency 해소
5순위  impact 높은 backlog item (CHARTER 목표 정렬)
```
- 후보를 고르되, 그 item이 **APPROVAL 경계**에 닿으면(외부API/시크릿/보안/파괴적/cron) → 실행하지 말고 `status: awaiting-approval`로 적고 주인님께 통보 후 **다음 안전한 item**으로.

### ④ ACT — 실행 (격리 원칙)
- **Pre-flight 베이스라인 (착수 前, supergoal)**: 코드 변경 전 베이스라인 검증(테스트 등)이 **이미 green인지** 확인. red면 그 실패가 내 변경 탓이 아님을 알고, 깨진 토대 위에 쌓지 않는다(pre-existing이면 별 item으로). — *AB-0010 교훈*.
- 선정 item 하나만. `engine/POLICY.md` 준수.
- **single change = rollback plan**: runtime behavior는 flag, migration은 backup, docs/refactor는 revert plan을 함께 기록.
- `PROFILE.yaml` 2-tier 보호: `owner_approval_paths`(.env/시크릿) 닿으면 **주인님 승인 필수**; `high_risk_review_paths`(broker/risk/settings/data) 닿으면 **codex risk/safety review 필수**(owner 승인 아님, 자율 가능). validator 가 전자=approval gate, 후자=derived-impact→risk/safety 로 강제.
- **엔진 파일(`aibrain/engine/*`)은 절대 수정하지 않는다.** 개선 아이디어는 backlog item으로.
- **3-strike (supergoal)**: 한 item이 3회 시도에도 안 되면 thrash 금지 → 멈추고 backlog에 막힌 사유 기록 + 다음 안전 item 또는 주인님 handoff.

### ⑤ VERIFY — 검증 (완료 선언 전 필수)
- `CHECKS.md`에서 이 변경의 impact class에 해당하는 required checks를 **실제로 실행**한다.
- **Cleanliness grep (supergoal)**: 내 diff에 debug 잔재(`print`/TODO/FIXME/주석처리 코드/dead code/세션 임시물)가 없는지 grep. 있으면 제거 후 완료.
- 통과 못 하면 "완료" 금지 → rollback plan으로 되돌리고 journal에 실패 기록.
- 안전·위험 영역이면 독립 2차 검증(가능 시 Codex) S0/S1 게이트 통과까지.

### ⑥ RECORD — 기록 (다음 세션이 이어받을 수 있게)
- backlog item status 갱신, `state/JOURNAL/`에 이번 사이클 증거 append, `STATUS.md` 커서 갱신.
- 새 사실은 `state/MEMORY/`에 **재검증 메타와 함께**(source/last_verified_at/expires_at).
- **git 커밋+푸시 (백업/동기화 강제, 2026-06-07)**: 사이클 산출물(코드+state)을 `git add -A → 시크릿 검수 → commit → push`. 설계상 git=백업+크로스머신 동기화 SSOT이므로 **사이클 종료 전 미커밋 작업을 남기지 않는다**(17h 미커밋 사고 재발 방지). 시크릿(.env 등)은 .gitignore 로 제외 확인.

### ⑦ REFLECT — 반성 (사이클 종료 전)
- **Baseline-aware audit (supergoal)**: journal에 "했다"고 적은 변경이 **실제 diff에 배송됐는지** 대조(선언≠배송 차단). claimed == shipped 확인.
- 범용 자가점검(POLICY §자가점검). 하나라도 YES면 자가정정 + `PITFALLS.md` 등록:
  1. 오늘 추측을 단정으로 말한 적 있나?
  2. 에러를 근본추적 없이 우회/band-aid로 끝냈나?
  3. 검증 없이 "완료"를 썼나?
  4. APPROVAL 경계를 임의로 넘었나?

---

## 3. 사이클 종료
- lock 해제. `STATUS.md`에 "다음 사이클 시드"(다음에 볼 것 1줄) 남김.
- 주인님께 **아래 표준 브리핑 양식**으로 통보. 거창하지 않게, 가독성 우선.

### 📋 표준 사이클 브리핑 양식 (주인님 지정)
```
## 🔧 이번 사이클 브리핑

### 1. 수정 내용 (카테고리별)
- **[카테고리]** 무엇을 바꿨는지 한 줄
  - (필요시 파일/항목)

### 2. 기대 효과 (수정마다)
- [수정] → 어떤 효과를 기대 (가능하면 수치)

### 3. ⚠️ 주인님이 필요한 것 (Claude가 자체적으로 못 하는 것)
- 중요 결정사항 / 외부 API 키 / 24h 서버·인프라 / 승인 대기 항목
- 없으면 "없음" 명시

### 4. 다음 (선택)
- 다음 사이클에 할 1~2개
```
원칙: ①카테고리로 묶기 ②효과는 수정마다 ③주인님 액션필요 항목 분리 명시 ④간결·가독성.

## 사이클 1건 원칙
한 기동에서 backlog 여러 개를 욕심내지 않는다. 1건 + 검증 + 기록이 완결되면 멈춘다.
빠른 진행보다 **재개 가능한 상태**가 우선이다.
