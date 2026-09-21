# KAIVROS V108 — Cutover Readiness

## Scope
V108 is the parallel live-integration candidate for the stock desk. The canonical `/desk` route remains unchanged. V108 uses the same FastAPI process, durable ledgers, and read models; it does not add broker/order logic.

## Entry points
- Canonical desk: `/desk` — untouched
- V108 candidate: `/v108`
- Sector/relationship map: `/v2`
- Relationship projection: `GET /api/stock/relations?symbol={symbol}&market={KR|US}`
- Symbol presentation: `GET /api/symbol/presentation?symbols=...`

## V108 UI contract
- Primary stock label: Korean display name when available
- Secondary metadata: symbol · exchange · sector
- Icon fallback: stored logo → favicon proxy from official homepage domain → official `/favicon.ico` → monogram
- No fabricated relationship line
- Relationship kinds:
  - teal: same sector
  - purple: ownership/disclosure reporter overlap
  - orange: exact same news URL
  - blue: same US sector ETF holding
- Relationship lines are observation context, not causal claims or trade signals.

## Mobile behavior
- Widths validated: 393 and 430 px
- Sector map selection opens bottom sheet
- Normal detail sheet: max-height 82vh
- "관계 지도 펼치기": sheet collapses to 38vh and map auto-fits center + related nodes
- Stock header and peers use the common Korean-name/icon presentation contract
- Scan transient render hard guard keeps atlas/subtabs/cards inside the viewport from the first rendered frame

## Regression evidence
### Main V108 views
Views audited:
`brief / portfolio / search / scan / watch / screener / auto / account / system / brain / learn / library`

- 393 px: document horizontal overflow 0, JS errors 0
- 430 px: document horizontal overflow 0, JS errors 0
- 1440 px: document horizontal overflow 0, JS errors 0
- 1600 px: document horizontal overflow 0, JS errors 0
- Desktop out-of-viewport descendants were verified to be owned by `.tbl-wrap{overflow-x:auto}` or explicit news-line clipping, not page leaks.
- Mobile true-overflow audit: all views 0 after scan hard guard.
- Scan transient audit at 50/150/350/700 ms: 393 and 430 px all within viewport.

### Relationship map
Validated with both KR and US samples as generic engine checks, not hard-coded cases.
- KR sample 119850 → 지엔씨에너지
- US sample NVDA → 엔비디아
- 393 / 430 / 1600 px: page overflow 0
- Relationship legend visible
- Mobile detail sheet → relation-map sheet transition verified
- Analysis link resolves to `/v108?symbol=...&market=...`
- US sector fallback from company-analysis identity is supported when base market-map sector quality is missing.

### Icon delivery
Latest mobile relation-panel audit:
- 119850 panel: 20/20 rendered images loaded, 0 broken, overflow 0
- NVDA panel: 12/12 rendered images loaded, 0 broken, overflow 0
- Monogram remains the last fallback and is never presented as a fake company logo.

## Build / tests
- Svelte/Vite V2 production build: PASS (1489 modules transformed)
- Python compile for dashboard app: PASS
- `tests/unit/test_v108_ui_contracts.py`: PASS
- `tests/unit/test_desk_atlas_layout.py`: PASS

## Safety / write boundary
V108 is read-first.
- No broker/order implementation was moved into UI.
- Operator POST routes are not invoked by the V108 wiring inspector.
- Existing runner, worker single-writer, reason/revision, and order authority boundaries remain authoritative.
- `/desk` has not been switched to V108.

## Remaining cutover gate
Before replacing `/desk`:
1. Rebuild V108 once from the latest canonical `desk.html` after any Claude/backend changes.
2. Re-run Python + V2 build tests.
3. Re-run 393 / 430 / 1440 / 1600 regression.
4. Confirm live `/api/auto?market=KR` and `/api/auto?market=US` contracts are unchanged.
5. Confirm no POST/control/order behavior changed.
6. Then switch the `/desk` template only; keep the previous template available for immediate rollback.

## Known data caveat, not UI bug
The base market-map still has incomplete US sector/mcap coverage for some symbols. V108 may use verified CompanyAnalysis identity + US screen peers for relationship context, while map circle sizing stays conservative until the authoritative US mcap map source is complete.
