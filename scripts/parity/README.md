# scripts/parity

Held the generator of the Rust ports' Python-parity fixtures: it ran the **real** `stockbot/` originals over a fixed input grid and recorded what they returned (never a hand-computed value).

`gen_policy_parity.py` is frozen (STR-25 sweep, 2026-10-04): part of its originals (`stockbot/position/take_profit_manager.py`, `time_stop.py`, `trail_defer.py`) are deleted, so the committed `rust/stock-position/tests/fixtures/policy_parity.json` is the reference. To regenerate, check out revision `e7229a5d` (the one that wrote the committed bytes — re-run there on 2026-10-04 it rewrites them byte for byte) into a scratch worktree and run the generator from that revision:

```bash
git worktree add <dir> e7229a5d
cd <dir> && PYTHONPATH="python;." <repo>/.venv/Scripts/python.exe scripts/parity/gen_policy_parity.py
```

(the repository venv; `PYTHONPATH` points at the checked-out revision so its `stockbot/` is the one imported).

At HEAD the file imports nothing and exits 2; no test runs it. The generators under `rust/*/tests/fixtures/gen_*.py` follow the same rule (each names its revision); the four that regenerate fixtures of **still-live** Python producers (`stock-host/tests/fixtures/{analysis/gen_sources,legacy/gen_session_briefs,refdata/gen_refdata,semantic/gen_semantic_sources}.py`) keep running from HEAD on purpose — their fixtures must follow the producer.

Two generators here run from HEAD against an archived `stockbot/` tree of the revision where their originals lived (`--tree <dir> --state-dir <empty dir>`, the tree first on `sys.path`; each docstring has the `git archive` lines). Their `stockbot.*` imports do not resolve against HEAD — that is expected, not a broken import: without `--tree` they cannot run, and a static import check over HEAD should skip them:

- `gen_manage_grid_parity.py` → `rust/stock-position/tests/fixtures/manage_grid_parity.json`, tree `db8a9920` (exit forecast, ⑥.5, the manage lattice — its lattice cases carry the regime, the ① streak and the sector strength the runner now feeds). Re-run on 2026-10-04 its forecast and pyramid sections and its first nine lattice cases come out unchanged.
- `gen_forecast_inputs_parity.py` → `rust/stock-host/tests/fixtures/forecast_inputs/parity.json`, tree `13dc15eb` (the parent of the legacy runner's deletion `acdfdec0`): `KospiRegimeFeed.get_regime` → `effective_manage_regime` over synthetic KOSPI-like series and a scripted KIS holiday table (with the feed's `realized_vol_annual_pct`, the §5-3 `vol_mult` input), the ① `evaluate_anticipatory_exit` streak and exit (`anticipatory_exit`), and the ③ `close_confirm_window_due` + `decide_support_lost` judgement (`close_confirm`). Re-run on 2026-10-04 with those sections added, the regime and streak sections come out unchanged apart from the added `realized_vol_annual_pct` key.

`rust/stock-execution/tests/fixtures/reconcile_parity.json` is frozen: its originals (`stockbot/execution/order_reconciler.py`, `order_state_machine.py`, `position_ownership.py`, `brokers/broker_order_view.py`) and their generator were deleted in STR-25 S1, so the committed fixture is the reference.
