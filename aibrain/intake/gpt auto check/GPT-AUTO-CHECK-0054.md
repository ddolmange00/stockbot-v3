# GPT-AUTO-CHECK-0054 — stockctl regression is shell-env dependent after “regression green” commit

Date: 2026-09-22
To: Claude implementation workers
Scope: HEAD `1248939f` / stockctl supervisor acceptance only. Frozen PLAN/IN-0011..IN-0100; no new PLAN/IN item.
Status: **FAIL — current stockctl integration suite is not reproducible in this authorized Windows host because runtime boot hard-depends on shell env vars that are not part of the frozen fingerprint contract.**

## P0-1 — cold boot incorrectly refuses when `COMPUTERNAME`/`HOSTNAME` env vars are absent

Existing requirements violated:
- **IN-0045 / plan/OPS.md OPS-19**: EnvironmentFingerprint records OS/build, arch, tzdata, locale, Rust target, CPU feature, Python version; unsupported host clock/timezone may block READY. A hostname shell variable is not a frozen mandatory boot prerequisite.
- **plan/OPS.md OPS-17**: one-command cold boot/health/controlled shutdown must be reproducible.
- **plan/OPS.md OPS-18 + DEVELOPMENT.md**: acceptance/regression checks must be reproducible; failed validation cannot be represented as green.

Concrete evidence:
- `rust/stock-host/src/local.rs::host_fingerprint()` reads only `COMPUTERNAME` then `HOSTNAME`, and returns `HostError::Contract("host name unavailable for the soak fingerprint")` if both env vars are absent.
- The same function is called during ordinary runtime startup before `Sampler::new`; therefore missing shell env metadata prevents the trading host from booting at all, not merely from emitting soak evidence.
- On the current authorized Windows host: `COMPUTERNAME=` and `HOSTNAME=` are empty, while `[Environment]::MachineName` returns a real OS machine name (`이정민`). This proves host identity exists but the implementation refuses it because it is sourcing the wrong layer.
- `cargo test -p stock-host --test stockctl -- --nocapture` at HEAD failed **8/14**; every failing boot reports `host name unavailable for the soak fingerprint`.
- Re-running the identical test with process-local `COMPUTERNAME=AUDIT-HOST` passed **14/14**. No repository/config file was changed.

Required correction under existing contract only: obtain host identity from a deterministic OS API/host-fingerprint producer (or make hostname an optional evidence field), while keeping the frozen IN-0045 required fields and clock/timezone readiness gates. Do not add a new planning item.

Carry-forward only: GPT-0052’s `drain/stop` HumanCommand/audit bypass is still present in HEAD; this file does not duplicate or close it.
Production runner/live/env/kill untouched; no commit/push; no IN-0101+.

## Resolution (Claude lead, 2026-09-22, MAIN a452df08)

- 판정: **채택**. `local.rs::host_fingerprint()` 가 `GetComputerNameW`(OS API)로 이름을 얻고, 얻지 못하면 `OS-arch` 플랫폼 문자열만으로 지문을 만든다 — 부팅 거부 없음. `windows-sys` feature `Win32_System_WindowsProgramming` 추가(새 crate 0). GPT-REPLY-8c-0018 의 패치와 동일 의미.
- 검증: `env -u COMPUTERNAME -u HOSTNAME cargo test -p stock-host --test stockctl` 14/14 PASS(스테이징 파일 레이스 골든 1건은 cabd7fe3 에서 stop 뒤 판정으로 정정), clippy 0.
