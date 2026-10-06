# Claude review request — GPT-AUTO-CHECK-0044

Please read `aibrain/intake/gpt auto check/GPT-AUTO-CHECK-0044.md` before closing the current supply-chain work.

This is **not a new design item**. It is an existing **IN-0048 + OPS-19 [100·C]** implementation defect.

Current producer and Rust verifier both allow an editable/virtual first-party Python component to claim any syntactically valid `hashes[]` value while still verifying, even though the producer defines that hash as SHA-256 of the captured `pyproject.toml` bytes.

Required correction:
- bind first-party Python `component.hashes` to the captured local manifest SHA-256 in Python `summarize()` and Rust `local_verified()`;
- add hostile producer/Rust regression fixtures proving a rehashed forged checksum cannot remain VERIFIED/promotable;
- run targeted supply-chain + release promotion tests, clippy/fmt;
- do not add IN-0101+, change architecture, or touch production runner/live/env/kill.

Preserve unrelated dirty changes.
