# IMP-95-100-RELEASE — LEGACY RETIRE / PLATFORM-100 구현 사양

## 목적

95에서 옛 경로를 끄고, 100에서 "이 빌드가 이 증거로 검증됐다"를 machine-readable하게 확정한다.

## 1. ReleaseBundle

예 manifest:

    {
      "release_bundle_id": "rb-20260920-001",
      "source": {
        "git_tree": "...",
        "git_commit": "...",
        "dirty": false
      },
      "rust": {
        "toolchain": "1.97.1",
        "cargo_lock_sha256": "...",
        "stock_runtime_sha256": "...",
        "stock_execd_sha256": "...",
        "stock_surface_sha256": "..."
      },
      "python": {
        "version": "3.12.x",
        "uv_lock_sha256": "...",
        "stockcore_wheel_sha256": "..."
      },
      "ui": {
        "pnpm_lock_sha256": "...",
        "asset_manifest_sha256": "..."
      },
      "schemas": {
        "semantic_abi_sha256": "...",
        "strategy_package_schema_sha256": "...",
        "proto_sha256": "..."
      },
      "package_set_hash": "...",
      "config_schema_hash": "...",
      "built_at": "...",
      "target": "x86_64-pc-windows-msvc"
    }

dirty build는 promotion 불가.

## 2. DeploymentSet

    DeploymentSet {
      revision,
      release_bundle_id,
      strategy_packages,
      config_hash,
      activated_by,
      activated_at,
    }

activation은 CAS transaction.

    expected_revision == current_revision
      -> validate compatibility
      -> persist new set
      -> atomic active pointer swap

실패 시 old set 유지.

## 3. rollback

rollback 입력:
- previous deployment revision

절차:
- new risk drain
- compatibility/reconcile
- old artifact 존재/checksum
- active pointer swap
- service restart if required
- broker reconcile
- Ready

새 build를 만들어 "rollback"하지 않는다.

## 4. old path retire

95에서 검증:
- stockbot/app legacy runner auto-start 없음
- old Python KIS write path 없음
- surface_export authority 없음
- atomic_json 신규 runtime write 없음
- .venv long-lived trading daemon 없음
- old scheduled task/service disabled
- reboot 후 old daemon count 0

삭제 전에 parity evidence/rollback archive 확보.

## 5. verify_repo

권장 단일 entry:

    scripts/verify_repo.py

실행:
1. git diff/check + dirty policy
2. Rust build/test/clippy/fmt
3. Python pytest/ruff/mypy
4. schema/proto/DDL conformance
5. UI typecheck/build
6. doc/state validation
7. dependency vulnerability scan
8. impl-guide static checks

각 단계:
- PASS
- FAIL
- NOT_RUN

NOT_RUN != PASS.

## 6. verify_platform_100

입력:
- ReleaseBundle id
- canonical check registry
- evidence root

출력:

    platform_acceptance.v1.json

예:

    {
      "release_bundle_id": "rb-...",
      "status": "FAIL",
      "checks": [
        {
          "check_id": "P100.CONTRACT.001",
          "status": "PASS",
          "evidence": ["..."],
          "artifact": "rb-..."
        },
        {
          "check_id": "P100.SOAK.005",
          "status": "NOT_RUN",
          "evidence": []
        }
      ]
    }

하나라도 required FAIL/NOT_RUN이면 platform 100 FAIL.

## 7. traceability registry

각 check:

    CheckRecord {
      check_id,
      requirement_refs,
      ladder_stage,
      implementation_paths,
      test_ids,
      evidence_refs,
      release_bundle_id,
      status,
      owner,
      last_verified_at,
    }

코드 변경이 implementation path를 건드리면 연결 evidence를 STALE로 되돌린다.

## 8. evidence freshness

PASS 영구 아님.

다음 변경 시 stale:
- linked code
- schema
- package compiler
- execution model
- cost model
- provider semantic contract
- ReleaseBundle

문서 typo만 바꿨다고 execution soak stale로 만들지는 않음.
영향 graph로 계산.

## 9. platform acceptance grouping

10 Contract
20 Kernel
30 Strategy
40 Lifecycle
50 Data
60 Human/Ops
70 Validation
80 Shadow
90 Fault/Soak
95 Legacy/Release
100 Composite

각 그룹 최소 하나의 canonical evidence artifact.

## 10. LIVE_READY_DRY

필수:
- broker auth/read
- balances
- buying power
- orders/fills/cancel read
- preflight
- would-submit payload
- reconcile
- execution mode/approval guard
- protective policy
- broker error taxonomy
- market/session matrix

실 submit count 0.

## 11. SHADOW_COMPLETE

필수:
- KR E2E
- US E2E
- restart
- duplicate
- package install
- package disable
- old position pin
- capability missing isolation
- why-not/provenance surface
- realistic/stressed fill

## 12. one-command cold boot

목표 인터페이스:

    stockctl start
    stockctl health
    stockctl drain
    stockctl stop
    stockctl reconcile
    stockctl verify-platform-100 --release rb-...

실제 구현은 PowerShell/service wrapper여도 의미는 동일.

## 13. post-100

변경 분류:
- Strategy Change
- Tier-B Extension
- Hotfix
- Platform Revision
- Research

Strategy Change:
- package/evidence only

Tier-B:
- stable plugin ABI

Hotfix:
- targeted regression
- live-dry
- rollback

Platform Revision:
- ABI/market/broker/execution semantics 변경
- migration + new soak

## 14. final completion checklist

PLATFORM-100 PASS 조건:
- canonical P0 unresolved 0
- required P1 policy satisfied
- verify_repo PASS
- ReleaseBundle fixed
- traceability complete
- 5-day soak PASS
- SHADOW_COMPLETE PASS
- LIVE_READY_DRY PASS
- legacy path authority 0
- required capability READY
- S0/S1/S2 defects 0
- broker write still physically locked

## 금지

- 사람이 문서 읽고 "대충 다 됨" 선언
- NOT_RUN을 PASS 처리
- soak 후 rebuild하고 같은 evidence 사용
- dirty tree artifact promote
- old Python auto-start 남긴 채 100 선언
- live enable을 source code patch로 구현
