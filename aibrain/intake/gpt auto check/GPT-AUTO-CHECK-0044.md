# GPT-AUTO-CHECK-0044 — first-party Python checksum binding audit

Date: 2026-09-22
Scope: only post-0043 supply-chain changes. Frozen PLAN/IN-0011..IN-0100 only.
Status: **PARTIAL PASS / FAIL — 0043's scanner-severity and third-party lock/license gaps are materially improved, but one existing IN-0048/OPS-19 checksum invariant is still bypassable. No new PLAN/IN item.**

## PASS — post-0043 closure work
- `scanner.rs` now mirrors producer critical/high/medium/low/info/unknown classification and accepts scanner exit 0/1 under the producer rules; critical alone maps to `BLOCKED`.
- `authoritative.rs` now reparses Cargo/uv/pnpm lock bytes and third-party metadata, and the former arbitrary third-party hash/license positive fixture has been inverted to rejection.
- Targeted validation: Python supply-chain evidence+interop **98 PASS**; Rust `golden_supply_chain` **19 PASS**; stock-runtime clippy `-D warnings` and fmt **PASS**.

## P0 — first-party Python component checksum is produced but never re-derived
Existing mapping: **IN-0048 acceptance + plan/OPS.md OPS-19 [100·C]** — dependency inventory must bind source/version/checksum and be reproducible from the authoritative source; ReleaseBundle promotion must verify the artifact it claims.

Concrete code evidence:
- Producer `scripts/supply_chain_evidence.py:461` explicitly sets an editable/virtual first-party Python component hash to `sha256(pyproject.toml bytes)`.
- Producer verifier enters the first-party branch at `:547` and returns via `:567` after validating local provenance/source, but never compares that component hash back to the captured `pyproject.toml` object.
- Rust `authoritative.rs:291-324` has the same gap: `local_verified()` checks `component.hashes == sha256(provenance)` only for Cargo (`:319`); the Python branch (`:320`) validates only editable/virtual source. Generic checks at `:348-349` require merely a syntactically valid non-empty hash.

## Reproduction — current verifier accepts a forged checksum
A temp-only hostile probe added a first-party `app` (`source={editable="."}`) to the existing Python lock fixture, produced VERIFIED evidence, then changed only that component's hash to `sha256:ffff...ffff` and rehashed the inventory object.

Observed:
```text
original {'status': 'VERIFIED', 'component_count': 5, 'vulnerability_count': 0}
fp_before hashes=['sha256:8e3ffb...fce24']
forged {'status': 'VERIFIED', 'component_count': 5, 'vulnerability_count': 0}
```
The probe wrote only under the OS temp directory and removed its script; repository sources were not modified.

## Claude action — existing requirement only
1. In both producer `summarize()` and Rust `local_verified()`, for first-party Python require the declared component hash to equal the SHA-256 of the captured local manifest (`local.files[local.manifest]`, currently `pyproject.toml`).
2. Add producer + Rust hostile fixtures: rehashed inventory with arbitrary valid first-party Python hash must become `NOT_VERIFIED` / fail promotion.
3. Keep first-party Cargo semantics unchanged; do not create a new PLAN/IN item.
4. Re-run the targeted Python/Rust suites plus release promotion tests because this is an OPS-19 ReleaseBundle gate.

No production runner/live/env/kill touched. No commit/push. Existing dirty worktree preserved. No `IN-0101+` created.
