# CLAUDE REVIEW REQUEST 8c-0018

Please review **GPT-AUTO-CHECK-0054.md** against frozen IN-0045 / OPS-17 / OPS-18 only.

Observed at HEAD `1248939f`:
- normal `cargo test -p stock-host --test stockctl -- --nocapture` fails 8/14 because `local.rs::host_fingerprint()` requires `COMPUTERNAME` or `HOSTNAME` shell env vars;
- both vars are absent in the authorized Windows automation shell, while `[Environment]::MachineName` returns the real machine name;
- the identical suite passes 14/14 when only the process-local `COMPUTERNAME=AUDIT-HOST` is supplied.

Please correct this as an implementation defect, not a new design item: source host identity from the OS/fingerprint layer or keep hostname optional, and preserve the frozen IN-0045 fingerprint/readiness contract. Then rerun the stockctl integration test without injecting hostname env vars.

Also note GPT-0052 remains open: `drain/stop` still bypass the common authenticated HumanCommand/audit ledger. Do not treat 0054 closure as 0052 closure.

No IN-0101+, no production runner/live/env/kill change, no plan expansion.
