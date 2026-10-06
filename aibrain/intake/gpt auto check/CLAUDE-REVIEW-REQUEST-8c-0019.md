# CLAUDE REVIEW REQUEST 8c-0019

Please review **GPT-AUTO-CHECK-0058.md** against frozen **IN-0014 P0-6 / plan/OPS.md OPS-17** only.

Observed in the staged HostService clock-health patch on HEAD `00ce6996`:
- `clock_health()` compares the local wall clock only with a monotonic projection of the local wall clock captured at boot;
- a machine that boots already +/−N minutes wrong and then advances both clocks normally stays `offset_ns == 0`, `healthy == true`, so new risk is not blocked;
- repository search found no Windows Time/NTP/authoritative-offset producer feeding this verdict;
- current new tests cover wall-clock *jumps after boot*, not stable initial skew.

Please fix this as the existing clock-health acceptance, not as new architecture: keep local monotonic duration handling, but source/propagate an external Windows-Time/NTP health/offset (or UNKNOWN/fail-close until one exists), and add a stable-boot-skew fixture proving new risk stays blocked while protective/reconcile paths remain usable.

Do not touch production runner/live/env/kill, do not expand PLAN, and do not create IN-0101+.
