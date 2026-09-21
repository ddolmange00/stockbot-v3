# FINAL DESK — UI IMPLEMENTATION PLAN

> Companion to MASTER_UI_UX_SPEC.md
> Goal: Claude can implement without inventing product structure.

## 0. Freeze rules before implementation

Do not begin deep backend wiring until these are stable enough:
- S8 D order/position/capital state contracts
- S8 E canonical data quality/provider/session contracts
- S8 F stock-surface read-model and command receipt shape

Design and mock implementation may proceed earlier.

Never block UI shell/design work on live-order permission.

## 1. Directory target

Final intended shape:

```text
ui/desk/
├─ src/
│  ├─ app/
│  ├─ routes/
│  ├─ components/
│  ├─ features/
│  ├─ charts/
│  ├─ map/
│  ├─ state/
│  ├─ transport/
│  ├─ format/
│  └─ design/
├─ tests/
└─ fixtures/
```

Current `stockbot/surface/dashboard/v2` is migration source, not final owner.

## 2. Component layers

### Layer A — design primitives
- Hairline
- SplitPane
- Metric
- Delta
- Sparkline
- QualityBadge
- AuthorityBadge
- StateBadge
- AsOf
- EmptyState
- LoadingRows
- ErrorInline
- Tooltip
- Popover
- Drawer
- Modal
- ConfirmSheet

### Layer B — domain presentation
- SessionStatus
- IndexTickerCell
- SectorFlowRow
- EventRow
- CandidateRow
- ScenarioStateRail
- OrderStateRail
- CapitalClassBadge
- CapitalSagaRail
- PositionRow
- EvidenceList
- ProvenanceDrawer
- HumanCommandReceipt
- SafetyGateRow

### Layer C — feature modules
- BriefingHeadline
- IndexTickerStrip
- SectorFlowModule
- EventRadar
- CandidateModule
- AutomationSummary
- AlertStream
- MarketMap
- InstrumentChart
- OrderExecutionPanel
- CapitalPanel
- ReplayTimeline

No feature may bypass Layer B state mapping and reinterpret raw enums ad hoc.

## 3. Implementation phases

### Phase UI-0 — shell and tokens

Deliver:
- global shell
- top nav
- global search placeholder
- route skeletons
- design tokens
- flat surface/hairline system
- responsive breakpoints
- modal/drawer framework
- canonical quality/authority badges

Acceptance:
- no large rounded-card visual language
- keyboard focus works
- reduced-motion works
- 1440 and 390 widths render
- quality states have text and semantic color

### Phase UI-1 — Briefing with fixtures

Deliver:
- decision headline
- automatic-session index ticker strip
- sector flow
- event radar
- candidate table
- automation summary
- alert stream
- quick drawers/modals

Acceptance:
- no manual day/night switch
- first viewport answers decision-first questions
- index charts are secondary
- no duplicated home summary below every drill-down
- fixture contains HEALTHY/STALE/MISSING/CONFLICTED examples

### Phase UI-2 — Market

Deliver:
- market overview
- deck.gl market map
- sector pages
- flow pages
- event calendar
- options context page

Reuse existing:
- MapCanvas principles
- search
- selected node drawer
- semantic zoom
- map fixture infrastructure

Replace:
- excessive glass/rounded styling
- limited quality enum
- local-only badges with canonical read model

Acceptance:
- 8,500-node fixture usable
- missing relation data does not render fake edges
- node selection stable under delta
- map drawer links instrument workspace

### Phase UI-3 — Discover

Deliver:
- candidates registry
- watchlist
- scenarios
- anomaly radar
- candidate drawer
- revision diff

Acceptance:
- candidate and scenario are distinct objects
- why_not is canonical code
- anomaly has no BUY/SELL
- expiry/closed reasons visible
- all candidate rows expose quality and strategy version

### Phase UI-4 — Instrument Workspace

Deliver:
- overview
- Lightweight Charts
- scenario
- fundamentals
- flow
- news/filings
- options
- relationships
- people/ownership
- journal

Acceptance:
- package/scenario revisions visible
- facts separated from interpretation
- unsupported TF explicit
- chart overlay layers toggle without changing domain state
- event/thesis impact uses typed backend values

### Phase UI-5 — Trade

Deliver:
- positions
- orders/execution
- capital
- automation
- safety

Acceptance critical:
- PendingCancel non-terminal
- UnknownRecovery has no blind retry
- reservation class vs saga separate
- KR/US capital separate
- pinned package visible per position
- stale 5/15/30 ladder visible
- warning-only loss/DD/heat not shown as auto-kill
- kill page states protective SELL continuity

### Phase UI-6 — Research

Deliver:
- news/filings inbox
- fundamentals explorer
- people/ownership radar
- knowledge search
- reports library

Acceptance:
- source_type visible
- authority visible
- available_at/PIT accessible
- LLM interpretation never styled as fact

### Phase UI-7 — Review

Deliver:
- journal
- EOD/weekly
- shadow
- replay
- counterfactual
- performance

Acceptance:
- same domain components reused in replay
- REPLAY unmistakable
- event/knowledge/engine clocks distinguishable
- why_not canonical
- package/version/filterable cohorts

### Phase UI-8 — System/Ops

Deliver:
- runtime
- data health
- provider registry
- strategy registry
- human ledger
- ops

Acceptance:
- CONFLICTED diff
- capability → affected strategy/position linkage
- command receipt visible
- dangerous controls separated
- no control appears enabled without backend permission

### Phase UI-9 — transport migration

Replace fixture / legacy JSON paths with:
- read-model boot snapshot
- Arrow IPC
- Arrow WS delta
- command receipt channel

Acceptance:
- no whole-screen 10/15s polling
- delta revision monotonic
- gap recovery scoped
- selection/view state survives refresh

### Phase UI-10 — legacy retire

Only after parity:
- retire old `desk.html`
- retire `atlas.html` as production surface
- retire `v2_desk.html` bundle path
- retire legacy dashboard JSON snapshot readers
- preserve only fixtures/reference screenshots if useful

## 4. Visual regression matrix

Capture desktop:
- 1440×900
- 1920×1080
- 2560×1440

Mobile:
- 390×844
- 430×932

States:
- normal cash session
- cash closed/futures live
- weekend/official closed
- stale
- conflicted
- candidate empty
- many candidates
- order partial
- pending cancel
- unknown recovery
- kill active
- replay

## 5. Interaction regression matrix

Must test:
- global search → symbol
- Briefing sector → modal → full sector
- Candidate → drawer → scenario → instrument
- map node → drawer → instrument
- order partial → pending cancel → filled/cancelled/unknown
- capital reservation update
- kill confirmation receipt
- stale transition 5→15→30
- Human override receipt
- provider CONFLICTED
- replay step/pause
- browser reconnect
- Arrow delta gap

## 6. State story fixtures

Create fixture stories for every canonical state.

Quality:
- HEALTHY
- DEGRADED
- STALE
- MISSING
- UNSUPPORTED
- CONFLICTED

Order:
- ACK
- PARTIAL
- PendingCancel
- FILLED
- CANCELLED
- REJECTED
- UNKNOWN_RECOVERY

Capital:
- each reservation class
- each saga state
- partial fill remainder
- recovery lock

Candidate:
- active
- waiting trigger
- data stale
- capital denied
- closed each terminal reason

Safety:
- normal
- stale warn
- new-risk block
- operator escalation
- kill active with resting BUY cancellation
- protective SELL continuity

## 7. Command UX acceptance

For any dangerous command:
- [ ] no action on row click
- [ ] confirmation sheet
- [ ] scope visible
- [ ] consequence visible
- [ ] reason input where override
- [ ] durable receipt before success indication
- [ ] command id copyable
- [ ] Human Ledger link
- [ ] failure/unresolved state remains visible

## 8. Data honesty acceptance

For decision-relevant widgets:
- [ ] quality visible or one click away
- [ ] source visible or one click away
- [ ] as-of visible
- [ ] no MISSING→0
- [ ] no CONFLICTED silent winner
- [ ] proxy labeled
- [ ] interpretation separated from fact
- [ ] unsupported feature explicit
- [ ] stale age explicit

## 9. Layout acceptance

Briefing:
- [ ] no giant index chart
- [ ] sector flow has highest data density
- [ ] event radar chronological
- [ ] candidates visible without decorative cards
- [ ] automation state visible
- [ ] page may scroll
- [ ] first viewport not required to contain every module

Detail:
- [ ] no unrelated summary block
- [ ] charts expand to available area
- [ ] tables use virtualization if needed
- [ ] secondary nav only within context

## 10. Mobile acceptance

- [ ] Briefing usable one-handed read
- [ ] index ticker wraps or horizontal micro-strip without losing labels
- [ ] candidate rows become list
- [ ] position/order warnings readable
- [ ] modal becomes full-screen sheet where needed
- [ ] map/replay/options get dedicated mobile view
- [ ] no dangerous swipe controls
- [ ] search always reachable

## 11. Performance instrumentation

Instrument:
- boot snapshot bytes
- first content paint
- Arrow decode time
- table filter time
- map layout time
- map FPS
- WS delta lag
- memory
- reconnect time
- scoped refresh count

Do not set final pass/fail numbers until target hardware benchmark.

## 12. Claude handoff rule

Claude implementation must read in order:

1. MASTER_UI_UX_SPEC.md
2. SCREEN_MAP.md
3. UI_READ_MODELS.md
4. UI_IMPLEMENTATION_PLAN.md
5. current backend contracts for the slice being wired

If implementation conflicts with canonical backend state:
- backend canonical state wins
- UI spec is updated in the same change
- do not invent a client workaround that changes meaning

