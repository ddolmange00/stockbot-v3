# scripts/parity

Held the generator of the Rust ports' Python-parity fixtures: it ran the **real** `stockbot/` originals over a fixed input grid and recorded what they returned (never a hand-computed value).

`gen_policy_parity.py` is frozen (STR-25 sweep, 2026-10-04): part of its originals (`stockbot/position/take_profit_manager.py`, `time_stop.py`, `trail_defer.py`) are deleted, so the committed `rust/stock-position/tests/fixtures/policy_parity.json` is the reference. To regenerate, check out revision `e7229a5d` (the one that wrote the committed bytes — re-run there on 2026-10-04 it rewrites them byte for byte) into a scratch worktree and run the generator from that revision:

```bash
git worktree add <dir> e7229a5d
cd <dir> && PYTHONPATH="python;." <repo>/.venv/Scripts/python.exe scripts/parity/gen_policy_parity.py
```

(the repository venv; `PYTHONPATH` points at the checked-out revision so its `stockbot/` is the one imported).

At HEAD the file imports nothing and exits 2; no test runs it. The generators under `rust/*/tests/fixtures/gen_*.py` follow the same rule (each names its revision); the four that regenerate fixtures of **still-live** Python producers (`stock-host/tests/fixtures/{analysis/gen_sources,legacy/gen_session_briefs,refdata/gen_refdata,semantic/gen_semantic_sources}.py`) keep running from HEAD on purpose — their fixtures must follow the producer.

`rust/stock-execution/tests/fixtures/reconcile_parity.json` is frozen: its originals (`stockbot/execution/order_reconciler.py`, `order_state_machine.py`, `position_ownership.py`, `brokers/broker_order_view.py`) and their generator were deleted in STR-25 S1, so the committed fixture is the reference.
