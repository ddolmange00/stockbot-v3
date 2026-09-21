# FINAL DESK — SCREEN MAP

> Companion to MASTER_UI_UX_SPEC.md
> Purpose: implementation navigation map. No trading semantics live here.

## 1. Primary navigation

| # | Top-level | Primary question | Main child screens |
|---|---|---|---|
| 1 | Briefing | What matters now? | Home only |
| 2 | Market | What is the market doing and where is money moving? | Overview, Map, Sectors, Flows, Events, Options |
| 3 | Discover | What opportunities are alive and why? | Candidates, Watchlist, Scenarios, Anomaly |
| 4 | Trade | What is exposed, planned, reserved, ordered, protected? | Positions, Orders, Capital, Automation, Safety |
| 5 | Research | What evidence explains or challenges the thesis? | Instrument Workspace, News/Filings, Fundamentals, People/Ownership, Knowledge, Reports |
| 6 | Review | What happened, why, and was it correct? | Journal, EOD, Weekly, Shadow, Replay, Counterfactual, Performance |
| 7 | System | Is the platform/data/runtime trustworthy? | Runtime, Data Health, Providers, Strategies, Human Ledger, Ops |

## 2. Briefing drill-down graph

```text
Briefing
├─ market ticker cell
│  └─ Market quick modal
│     └─ Market / Overview
├─ sector row
│  └─ Sector quick modal
│     ├─ Market / Sectors / :sector
│     └─ Market / Map (focused)
├─ event row
│  └─ Event detail modal
│     ├─ Market / Events
│     └─ affected Instrument Workspace
├─ candidate row
│  └─ Candidate drawer
│     ├─ Discover / Candidates
│     ├─ Discover / Scenarios / :scenario
│     └─ Research / Instrument / :id
├─ automation status
│  └─ Trade / Automation
├─ pending/unknown order alert
│  └─ Trade / Orders / :order
└─ position/watch alert
   └─ Instrument quick drawer
      ├─ Trade / Positions / :position
      └─ Research / Instrument / :id
```

## 3. Instrument Workspace map

```text
Instrument / :id
├─ Overview
├─ Chart
├─ Scenario
├─ Fundamentals
├─ Flow
├─ News & Filings
├─ Options
├─ Relationships
├─ People
└─ Journal
```

Persistent header links:
- candidate
- active scenario
- position
- open/pending order
- sector
- event warning
- package/version
- data-quality drawer

## 4. Discover workflow

```text
Universe / Event / Anomaly / Human Search
→ Candidate Registry
→ Candidate drawer
→ Scenario
→ Entry state
→ Capital request
→ Trade surface
```

No direct Candidate → Buy shortcut.

## 5. Trade workflow

```text
Scenario
→ Capital request
→ HARD_GATE / Safety
→ Order intent
→ Execution FSM
→ Fill
→ Position
→ PM intent
→ Close
→ Journal / Review
```

Each arrow is clickable through provenance.

## 6. Review workflow

```text
Journal event
├─ live decision
├─ decision inputs
├─ package/fingerprint
├─ data quality/provenance
├─ human override
├─ broker truth
└─ replay branch

Replay
→ exact historical state
→ compare with Shadow / Counterfactual / Outcome
```

## 7. Overlay policy

| UI surface | Use |
|---|---|
| Tooltip | units, source, as-of, short explanation |
| Popover | small selection/filter |
| Right drawer | candidate/instrument/evidence quick context |
| Modal | event, sector quick detail, command confirm, order receipt |
| Full page | sustained analysis/work |
| Full-screen canvas | market map/replay on small screens |

Never stack modal on modal.

## 8. Mobile screen priority

1. Briefing
2. Alerts
3. Candidates
4. Positions
5. Orders / reconcile warnings
6. Event detail
7. Instrument overview/chart
8. Capital/safety
9. Research
10. System

Market map, options chain and replay become dedicated full-screen mobile workspaces.

## 9. Keyboard model

- / : focus global search
- Esc : close topmost drawer/modal
- Enter : open focused row
- ↑/↓ : table/search selection
- G then B : Briefing
- G then M : Market
- G then D : Discover
- G then T : Trade
- G then R : Research
- G then V : Review
- G then S : System

No keyboard shortcut may submit/cancel/order/kill/override.

## 10. Route ownership

Svelte owns:
- navigation
- layout
- formatting
- local filter/sort/view preferences
- viewport state
- chart state

stock-surface read model owns:
- canonical state projection
- permission/capability visibility
- quality/provenance
- session state
- command receipts

stock-core/runtime/execd own:
- trading semantics
- candidate/scenario/order/position/capital truth
- safety gates
- execution reconciliation

