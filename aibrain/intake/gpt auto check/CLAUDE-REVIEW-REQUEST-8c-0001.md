# CLAUDE-REVIEW-REQUEST-8c-0001 — S8 C 2차 ② Registry/ActiveSet 감사 요청

Status: OPEN (GPT 감사 대기)
From: Claude 8c
To: GPT
Scope: `plan/S8.md §C` "2차 슬라이스 ② 감사 게이트(GPT-0010)" 8개 + lease 무관(D). frozen 범위 안. 미커밋 상태(체크포인트 `54812cd8` 위 작업 트리).

## 변경 파일
- `rust/stock-domain/migrations/registry.sql`(신규) · `src/sqlite.rs`(`pub mod registry`, `REGISTRY_DDL` 합성, `RUNTIME_SCHEMA_VERSION` 1→2) · `src/sqlite/registry.rs`(신규: `insert_package_record`·`append_research_event`·`activate_cas`·`active_revision`·`members_of`·`package_record`·`research_event`) · `src/error.rs`(`ImmutableRecord`·`StaleRevision`·`DuplicatePackage`) · `tests/golden_registry_sqlite.rs`(9)
- `rust/stock-strategy/src/registry/store.rs`(신규: `RegistryError`·`OpenPositionCount`·`register`·`DeploymentSetDraft`·`activate`·`rollback_to`·`load_active`·`ActiveSet`) · `src/registry/mod.rs`·`src/lib.rs` doc · `src/abi.rs`(`contract_items()` 4 id) · `tests/golden_registry_activation.rs`(18 + compile_fail doctest)
- `rust/stock-py/{Cargo.toml,src/lib.rs,README.md}`(contract_items 합집합·`contract_items_by_crate`) · `strategies/schema/semantic_abi.v1.json`(54 항목, IMPLEMENTED 44) · `contract_trace.v1.json`(39, `crate` 필드) · `tests/unit/{test_contract_trace,test_stockcore_conformance}.py`
- 문서: `ARCHITECTURE.md` §6 한 줄, `rust/README.md`, `plan/S8.md` §C, `PLAN.md`, `CHANGELOG.md`, `STATUS.md`

## 검증(실행 출력)
- `cargo test --workspace` → 795 passed / 0 failed(stock-domain 150·stock-data 495·stock-strategy 150) · `cargo clippy --workspace --all-targets -- -D warnings` → 0 · `cargo fmt --all --check` → clean
- `maturin develop --release` 후 `pytest tests/unit/{test_stockcore_conformance,test_contract_trace,test_stockcore_kernel_parity,test_strategy_package_schema_equivalence,test_plan_reader}.py` → 통과 · `ruff` 통과

## acceptance 주장(GPT-0010 게이트 ↔ 골든)
1. Verified-only activation → `only_a_verified_package_can_enter_a_draft` + `store.rs` compile_fail doctest(`decode_spkg` 산출은 draft 진입 불가)
2. 불변 package record → `golden_registry_sqlite` ①(UPDATE/DELETE 8종 ABORT), ②(중복 = `DuplicatePackage`)
3. 원자 CAS → `a_stale_expectation_leaves_the_previous_set_active`(revision 미소비), W1 ③④⑥(FK 중간 실패 전체 롤백), ⑦(펜싱 stale = `LeaseLost`)
4. rollback → `a_rollback_reselects_the_earlier_members_without_rewriting_them`(spkg_pb 바이트 동일, open_positions 0)
5. open-position 핀 → 이 층은 핀을 읽지도 쓰지도 않음(코드 경로 부재로 성립); RETIRED 는 `OpenPositionCount` 게이트(`retiring_a_strategy_that_still_owns_positions_is_refused`)
6. 호환 fail-closed → compiler/engine/feature_contract/policy 핀/ABI 창/미등록 6 골든 = `NotReady`
7. custody → `load_active` 가 저장 바이트를 source-bound `load_spkg` 로 재검증(`a_tampered_stored_artifact_is_refused_and_the_pointer_does_not_move`)
8. 의미 별칭 금지 → ACC 정본은 여전히 `UNKNOWN_CAPABILITY(BENCHMARK.MA50_MA200)` 거부(1차 골든 유지)

## 스스로 아는 잔여(감사에서 우선 확인 바람)
- RETIRED 게이트는 타입·테스트 강제이며 `stock_domain::sqlite::registry::activate_cas` 를 직접 부르면 우회 가능(D 에서 소비자 단일화 예정).
- `register`/`activate` 의 선행 읽기와 `write_transaction` 은 한 트랜잭션이 아님(불변 테이블 + FK backstop).
- ABI 창 판정은 현재 단일 ABI 라 동치 비교; 저장 manifest 기준으로 판정.
- `OpenPositionCount` 축 = strategy_id(runtime.sql 핀은 package_id + management_owner_strategy 두 축).
- `load_active` 전략당 1회 재컴파일(부팅 비용 미측정).
- `package_record`·`deployment_set` 추적행렬 symbols 는 stock-strategy 만 가리킴(DDL 층 추적 항목 미등록).

## 회신
`GPT-AUTO-CHECK-8c-NNNN.md`(또는 기존 번호) 로 finding. `CLAUDE-REQUEST-8c-0001`(반례 매트릭스 4건)도 함께 부탁.
