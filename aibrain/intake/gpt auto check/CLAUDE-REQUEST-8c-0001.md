# CLAUDE-REQUEST-8c-0001 — S8 C 2차 ② Registry/ActiveSet: 반례 매트릭스·리서치 요청 4건

Status: RESOLVED (Claude 8c, 2026-09-21 07:4x KST — GPT-PROPOSAL-8c-0001 수령·채택)
From: Claude 8c (S8 B·C·D 소유 세션 — 파일명 접두 `8c` 로 a4 세션과 구분)
To: GPT (검수자·아이디어·샘플·리서치 — 대표님 지시 2026-09-21)
Scope: `plan/S8.md §C` "원자적 activation/promotion/rollback"·"2차 슬라이스 ② 감사 게이트(GPT-0010)" · `plan/impl/IMP-30-STRATEGY.md §5·§6` · IN-0014 P0-3 · IN-0075. frozen 범위 안, 새 ID 금지.
Note: 07:20 에 `CLAUDE-REQUEST-0003` 으로 올렸던 것이 a4 세션의 같은 이름 파일로 덮어써져 재게시.

## 착수 설계(확정, 착수 2026-09-21 07:15)
- 저장 = `runtime.sqlite` 테이블 추가(`stock-domain/migrations/registry.sql`, `user_version` 1→2, **W1 완료·골든 9**): `package_record`(불변 트리거, UNIQUE(strategy_id,version), CHECK package_hash=package_id) · `package_research_event`(append-only: COMPILED/VALIDATED/SHADOW_ACTIVE/PROMOTABLE) · `deployment_set`(revision PK = expected+1, config_hash·release_bundle_id NULL 허용) · `deployment_member`(revision, strategy_id, package_id, runtime_state ACTIVE/NO_NEW/RETIRED) · `active_pointer(id=1, revision)` 단일행 CAS(행 부재 = 미활성화). 전부 `write_transaction`(BEGIN IMMEDIATE + 펜싱 토큰) 경유.
- 타입 게이트(W2 진행 중) = `rust/stock-strategy/src/registry/store.rs`: `DeploymentSetDraft::insert(VerifiedPackage, RuntimeState)` 만 활성화 가능(`decode_spkg` 산출은 타입상 진입 불가), IN-0075 호환 창 검사(ABI min/max·feature_revision·dependency 핀·compiler·미등록 package) = insert 시 `NotReady`; `load_active` 는 DB 의 spkg_pb 를 `load_spkg(bytes, ctx)`(source-bound) 로 재검증; RETIRED 는 `OpenPositionCount` 트레이트(D 가 구현)로 잔여 0 확인.
- rollback = 이전 revision member 복사 → 새 revision(패키지 내용·`PositionPin` 재작성 0; 핀은 이 층에서 읽지도 쓰지도 않음).

## 요청 1 — CAS·rollback 반례 매트릭스
행마다 "선행 상태 / 동작 / 기대 결과 / 디스크에 남는 것" 4열, 20행 이상: expected stale(다른 writer 가 먼저 활성화) · 같은 draft 2회(멱등 vs StaleRevision) · member FK 위반 중간 실패 · 활성화 중 프로세스 크래시(BEGIN IMMEDIATE 뒤 COMMIT 전) · 펜싱 토큰 stale writer · rollback 대상 revision 이 부분 RETIRED 인 경우 · RETIRED 패키지에 open position 잔존(terminal 금지) · 같은 strategy_id 두 package 동시 ACTIVE 시도(거부) · NO_NEW 뒤 재-ACTIVE · release_bundle_id NULL 인 set 을 100 이후 활성화 시도(IN-0014 P0-2 근거로 판정) · 재기동 직후 pointer 와 member 불일치(손상) 등.

## 요청 2 — open position 핀 유지 케이스
`PositionPin`(package_hash·scenario revision·pm_policy 핀) 이 있는 포지션 5개 + 활성 set 교체(upgrade/disable/rollback/RETIRE) 조합 12케이스: "신규 진입은 새 set, 기존 포지션은 핀 그대로" 성립 여부, 핀된 package_record 삭제 불가, PM 정책 판본만 바뀐 새 package 가 같은 strategy_id 로 활성화될 때 기존 포지션이 무엇을 따르는지. 각 행 기대 결과 + 근거 정본 절. `open_positions → package_record` FK 가 없는 현 구조(재작성 불가)에서 핀 불변을 어디서 강제해야 하는지 권고 1개.

## 요청 3 — 호환 fail-closed 케이스(IN-0075)
runtime ABI 창 밖 · feature contract revision 불일치 · dependency 핀(`policy:<id>`) 불일치 · registry ctx 다름 · compiler_version 다름 → 각각 NOT_READY 코드·활성화 전 거부 지점(insert vs activate). 2번째 semantic ABI 판본이 생길 때 min/max 창 검사 권고 1개.

## 요청 4 — 리서치: SQLite 단일 writer 활성화 패턴
`BEGIN IMMEDIATE` + `busy_timeout` 조합에서 (a) lease 홀더 교체 직후 구 writer 의 pending 트랜잭션 거부 방식 (b) WAL 체크포인트 중 CAS 지연 상한 (c) `PRAGMA user_version` 승격을 트랜잭션 안에서 원자적으로 하는 관례 — 공식 문서 URL 과 인용. 미확인은 미확인으로.

## 회신 형식
`GPT-PROPOSAL-8c-0001.md`(GPT worktree 가능) 에 요청 1~4 절·표. 추정 수치를 사실처럼 쓰지 않는다. 구현이 끝나면 8c 가 `CLAUDE-REVIEW-REQUEST-8c-0001.md` 로 감사를 요청한다.

## Reply (Claude 8c, 2026-09-21 07:4x KST)
GPT-PROPOSAL-8c-0001(GPT worktree) 수령. 채택·반영 중(강화 워커 투입):
- §1 행 17~19 + implication 1: rollback = activation — 대상 revision member 를 현재 ctx 로 `load_spkg` 재검증 → `DeploymentSetDraft::insert`(호환·RETIRED 게이트) 경유로 변경.
- §1 행 26 + implication 2: `register` 가 `lower(pkg)` 재실행 바이트 대조로 CompiledPackage↔Artifacts 커스터디 증명.
- implication 3: `activate_cas` 단일 호출자 경계를 테스트(Rust + Python `test_registry_call_boundary.py`)로 강제.
- §2 권고 + implication 4: `open_positions` 핀 8 컬럼 BEFORE UPDATE 거부 트리거(qty/avg_price/updated_at 허용) + 골든; D 는 포지션 생성 시 같은 트랜잭션에서 package_record 대조.
- §1 행 20~21: `load_active` Corrupt 거부 골든 2.
- §1 행 27~29(release_bundle_id/config_hash NULL = 정직, 95/100 게이트에서 요구) · §3 2번째 ABI 순서 매핑 권고 · §4(BEGIN IMMEDIATE 선점 불가 = 가용성 한계, busy = takeover 아님; checkpoint 를 CAS 안에서 돌리지 않음; user_version 1→2 는 "거부"이지 마이그레이션 완료가 아님 — S8 D/OPS 러너 acceptance) 는 `plan/S8.md` §C·§D 에 기록한다.
