# UI PROTOTYPES / FINAL DESIGN INDEX

## Canonical design docs

1. `MASTER_UI_UX_SPEC.md`
   - product principles
   - full page specification
   - visual/motion/realtime/mobile/safety/provenance rules
   - definition of done

2. `SCREEN_MAP.md`
   - route tree
   - drill-down flow
   - modal/drawer/page rules
   - ownership boundaries

3. `UI_READ_MODELS.md`
   - proposed UI projection contracts
   - data quality/provenance fields
   - briefing/sector/event/candidate/order/capital/runtime models
   - Arrow WS delta behavior

4. `UI_IMPLEMENTATION_PLAN.md`
   - implementation phases UI-0 → UI-10
   - acceptance matrices
   - regression fixtures
   - Claude handoff order

5. `FINAL_UI_UX_BLUEPRINT.html`
   - interactive visual map of the seven final product areas

## Iteration prototypes

- `briefing-main-v1.html` — rejected card-heavy direction
- `briefing-main-v2.html` — flat dense board exploration
- `briefing-main-v3.html` — rejected explicit session toggle experiment
- `briefing-main-v4.html` — compact auto-session briefing direction

## Implementation authority

These docs define HUMAN presentation only.

Trading semantics remain owned by canonical Rust/domain contracts. If backend canonical state changes, update this design and UI mapping together; do not compensate with client-side invented semantics.

## Claude implementation read order

```text
MASTER_UI_UX_SPEC.md
→ SCREEN_MAP.md
→ UI_READ_MODELS.md
→ UI_IMPLEMENTATION_PLAN.md
→ current S8 slice/backend contract
```
