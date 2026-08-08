# STOCK DESK current-state acceptance evidence — 2026-07-30

This evidence was collected without starting the bot, enabling launchd, accessing a broker account,
or changing env files.

## Captured truth

- Source: `data/observe/surface_snapshot.json`
- Source digest and byte size: `manifest.json`
- Captured state: `STALE`, mode `shadow`, runtime `NOT_OBSERVED`
- Captures:
  - `home-44x10.txt`
  - `auto-90x24.txt`
  - `positions-90x24.txt`
  - `system-160x40.txt`

Regenerate:

```bash
.venv/bin/python scripts/capture_stock_desk.py \
  --snapshot data/observe/surface_snapshot.json \
  --output-dir docs/superpowers/evidence/2026-07-30-stock-desk-current \
  --capture HOME:44x10 --capture AUTO:90x24 \
  --capture POSITIONS:90x24 --capture SYSTEM:160x40
```

봇 OFF 상태의 canonical interactive Desk 실행:

```bash
.venv/bin/python scripts/run_stock_desk.py
```

이 launcher는 `[M]` annotation 저장 뒤 credential-free local projection만 수행한다. network enrichment와
MarketBrief archive는 끈다. stale Surface 상태를 writer 증거로 쓰지 않고 공용 nonblocking writer lock 안에서
현재 heartbeat를 확인하며, active runtime writer가 있으면 다음 producer snapshot을 기다린다.

## Runtime and launch audit

- No `trade.infra.runner` or `surface.desk` process was present.
- `data/state/runtime_manifest.json` was missing.
- Launchctl disabled overrides existed for every STOCKBOT label inspected. This matches the operator's
  intentional bot-off decision.
- Installed-only stale files remained for:
  - `com.stockbot.v3.discord.scan.plist`
  - `com.stockbot.v3.discord.scan.intraday.plist`
  - `com.stockbot.v3.discord.scan.measurement.plist`
- Installed `com.stockbot.v3.discord.bot.plist` differed materially from the repository copy and still
  referenced deleted module `v3_discord.main`. It is disabled, so this is an activation-time defect,
  not a currently running process.
- Installed digest plist differed only in XML layout/key ordering in the inspected diff.
- The old `data/state/runtime_watchdog.json` contained `last_result=healthy` without an observation
  timestamp. It is not current health evidence. The runtime writer/projection now stamps
  `updated_at_utc` and accepts only evidence no older than three minutes as `FRESH`; legacy unstamped
  state projects as `NOT_OBSERVED`.

## Honest acceptance verdict

Offline workflow and bounded rendering are verified. Runtime adoption is not verified because the bot
is intentionally disabled and no current manifest exists. Installed launch drift must be reconciled
before any later activation. This current-state capture alone is not a Phase verdict; the Phase 2
offline gate is supported by the requirement matrix and deterministic acceptance fixtures, while
runtime adoption remains a separate Phase 4 gate.
