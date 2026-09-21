# scripts/parity

Regenerates the Rust ports' Python-parity fixtures by running the **real** `stockbot/` originals over a fixed input grid and recording what they returned (never a hand-computed value).

```bash
.venv/Scripts/python.exe scripts/parity/gen_reconcile_parity.py   # -> rust/stock-execution/tests/fixtures/reconcile_parity.json
.venv/Scripts/python.exe scripts/parity/gen_policy_parity.py      # -> rust/stock-position/tests/fixtures/policy_parity.json
```

Both scripts are deterministic: re-running them on an unchanged `stockbot/` must leave the two fixtures byte-identical, so a diff here means the Python original moved.
