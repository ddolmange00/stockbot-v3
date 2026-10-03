# scripts/parity

Regenerates the Rust ports' Python-parity fixtures by running the **real** `stockbot/` originals over a fixed input grid and recording what they returned (never a hand-computed value).

```bash
.venv/Scripts/python.exe scripts/parity/gen_policy_parity.py      # -> rust/stock-position/tests/fixtures/policy_parity.json
```

The script is deterministic: re-running it on an unchanged `stockbot/` must leave the fixture byte-identical, so a diff here means the Python original moved.

`rust/stock-execution/tests/fixtures/reconcile_parity.json` is frozen: its originals (`stockbot/execution/order_reconciler.py`, `order_state_machine.py`, `position_ownership.py`, `brokers/broker_order_view.py`) and their generator were deleted in STR-25 S1, so the committed fixture is the reference.
