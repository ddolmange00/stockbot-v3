# STOCKBOT-V3 FINAL DESK — MASTER UI/UX SPEC

> Status: TARGET / implementation-ready design
> Owner: GPT UI/UX design lane
> Grounding: ARCHITECTURE.md, STRATEGY.md, PLAN.md, plan/S8.md, current dashboard readers/routes, Atlas, v2 market-map prototype
> Runtime target: TypeScript + Svelte 5 UI served by Rust/Axum stock-surface; Arrow IPC/WS deltas; Lightweight Charts; deck.gl
> Rule: this document defines HUMAN presentation and interaction. It MUST NOT reimplement trading semantics that belong to Rust stock-core.

---

## 0. Product definition

This desk is not a generic stock dashboard. It is the HUMAN surface of the Stock Market Brain.

The product has one job:

> Within seconds, tell the operator what changed, where capital is flowing, what the engine is watching, what it intends to do, what risk is active, and why.

The desk is a consumer of canonical runtime state. It never invents missing values, never converts UNKNOWN to neutral, and never decides trading semantics in TypeScript.

### 0.1 Decision-first questions

Every primary screen must answer one or more of these:

1. What is the market doing now?
2. Where is capital flowing?
3. What changed since the previous meaningful state?
4. What opportunities are alive?
5. Why did an opportunity appear or disappear?
6. What positions/orders/capital are currently exposed?
7. What is the engine planning next?
8. What event could invalidate or strengthen the thesis?
9. Is the data trustworthy enough to act?
10. Can the exact decision be replayed and explained?

Anything that answers none of these is secondary or hidden behind drill-down.

---

## 1. Non-negotiable UX principles

### 1.1 No card soup

- Base page is one continuous dark surface.
- Structure comes from whitespace, hairline separators, typography and alignment.
- Default radius: 0–4 px.
- Modals/drawers may use 6–8 px.
- Large rounded floating cards are forbidden except temporary overlays.
- Pills are used only for finite states/quality/authority, never as decoration.

### 1.2 Density means visual compression, not smaller text

Use the correct visual primitive:

- current numeric state → compact number + delta
- short trend → sparkline
- long trend → line/candlestick chart
- composition → donut only when parts sum to a meaningful whole
- rank/comparison → table + inline bars/heat
- flow over time → cumulative line/stacked area
- relationship → graph/map
- probability → calibrated band + confidence, not gauge
- market temperature → one compact gauge is allowed
- event severity → severity bar + countdown
- state machine → ordered state rail
- data quality → canonical quality badge + source/as-of

### 1.3 Summary once, detail where requested

- Home/Briefing is the only page that summarizes everything.
- Detail pages do NOT repeat unrelated home summaries.
- A sector page spends its space on sector detail.
- A stock page spends its space on the stock.
- An orders page spends its space on orders and reconciliation.
- Breadcrumb/context remains, duplicate overview blocks do not.

### 1.4 KR + US are one desk, not two products

- Shared shell, shared Briefing, shared search, shared Candidate semantics.
- Market-specific account/capital/execution remain separated.
- KR KRW capital and US USD capital are never merged for authority.
- FX-converted totals are display-only and labeled as display-only.

### 1.5 Session awareness is automatic

There is no “day/night/weekend” user toggle.

The surface resolves exchange/session state from Session Engine/time:

- active cash session → cash/index truth
- cash closed + official futures trading → close remains visible; futures delta shown as secondary live context
- official futures closed → last official close remains; optional 24/7 risk proxy is explicitly DERIVATIVE_PROXY/CONTEXT_ONLY
- proxy must never masquerade as index/futures truth

### 1.6 Fail-honest presentation

Canonical datum quality shown directly:

- HEALTHY
- DEGRADED
- STALE
- MISSING
- UNSUPPORTED
- CONFLICTED

Never replace these with 0, “neutral”, fake values or silent omission when the value matters to a decision.

### 1.7 Authority is visible

Any non-canonical intelligence must show authority:

- REQUIRED
- CONFIRMATORY
- RISK_ONLY
- CONTEXT_ONLY
- OFF

LLM, Graph, News interpretation, options intelligence and probability surfaces do not silently become entry authority.

### 1.8 Dangerous controls are visually separated from observation

Observational UI and trading-control UI are never visually interchangeable.

Dangerous actions:
- arm/disarm live trading
- kill switch
- cancel all resting BUY
- manual override
- package activation/rollback
- process restart/shutdown

require:
1. explicit button
2. confirmation sheet
3. exact target scope (KR/US/account/strategy/symbol)
4. command receipt
5. Human Decision Ledger entry
6. durable-before-action acknowledgement

No destructive action is bound to a swipe, double-click, row click, keyboard shortcut, or hover control.

---

## 2. Global information architecture

Primary navigation:

1. **브리핑 (Briefing)**
2. **시장 (Market)**
3. **탐색 (Discover)**
4. **매매 (Trade)**
5. **리서치 (Research)**
6. **회고 (Review)**
7. **시스템 (System)**

Global stock search is always available.

### 2.1 Route tree

```text
/
└─ briefing

/market
├─ overview
├─ map
├─ sectors
├─ flows
├─ events
└─ options

/discover
├─ candidates
├─ watchlist
├─ scenarios
└─ anomaly

/trade
├─ positions
├─ orders
├─ capital
├─ automation
└─ safety

/research
├─ instrument/:instrument_id
├─ news-filings
├─ fundamentals
├─ people-ownership
├─ knowledge
└─ reports

/review
├─ journal
├─ eod
├─ weekly
├─ shadow
├─ replay
├─ counterfactual
└─ performance

/system
├─ runtime
├─ data-health
├─ providers
├─ strategies
├─ human-ledger
└─ ops
```

### 2.2 Instrument Workspace secondary navigation

A selected instrument opens the persistent Instrument Workspace:

```text
Overview | Chart | Scenario | Fundamentals | Flow |
News & Filings | Options | Relationships | People | Journal
```

This secondary navigation exists only inside an instrument context.

---

## 3. Global shell

### 3.1 Desktop shell

Target: 1440–1920 px wide.

Top bar: 48 px.

Left-to-right:
- KAIVROS / product identity
- primary navigation
- contextual breadcrumb
- global search
- market-session compact status
- data-health indicator
- automation/live mode indicator
- user/ops menu

No permanent left sidebar on the main desktop shell; it wastes horizontal density.

### 3.2 Global search

Search scopes:
- symbol/name
- sector/theme
- event
- report
- strategy
- order/position ID where relevant

Results grouped by type.

Selecting a symbol:
- if current page supports contextual drawer → open instrument quick drawer
- otherwise → navigate Instrument Workspace / Overview

ON-DEMAND HOT behavior is backend-owned. UI may request refresh but must never evict trading HOT subscriptions.

### 3.3 Global status strip

Compact, not a dashboard panel.

Always available:
- KR session status
- US session status
- execution mode: REPLAY / SHADOW / LIVE_DRY_RUN / LIMITED_LIVE / PRODUCTION_LIVE
- data health aggregate
- kill state per account
- stock-runtime / stock-execd / stock-surface heartbeat

If all healthy, one line.
If degraded, expand only the affected item.

---

## 4. Briefing — home screen

The Briefing is a scrollable command brief, not a six-tab landing page.

First viewport must answer:

1. market direction / temperature
2. KR + US headline context
3. where capital is flowing
4. nearest critical event
5. top opportunities
6. automation/exposure warnings

### 4.1 Section order

#### A. Decision headline

One generated/derived sentence, maximum 2 lines.

Example structure:
- US driver
- KR transmission
- risk qualifier
- action posture

Below it:
- Risk appetite
- nearest critical event countdown
- KR foreign/institution flow
- active candidates
- active scenarios
- risk warnings

Only one compact market-temperature gauge is allowed.

#### B. Compact market ticker strip

One thin strip, 60–72 px high.

KR:
- KOSPI
- KOSDAQ
- KOSPI 200
- KOSDAQ 150

US:
- NASDAQ
- S&P 500
- Dow
- SOX

Each cell:
- name
- current/last official value
- delta
- 20–40 point sparkline
- session-aware secondary text

After cash close:
- official cash close stays primary
- live official futures delta appears secondary

Weekend:
- official close stays primary
- proxy may appear only as “24/7 risk proxy · context only”

The strip never becomes a large chart section.

#### C. Sector Flow — primary home module

Highest visual weight after headline.

Rows:
- sector/theme
- 12-cell recent-flow heat
- foreign flow
- institutional flow
- turnover/relative volume
- sector RS
- US↔KR linkage indicator
- overheat/risk flag

Default rows: top 5 leaders + bottom 2 laggards.

Click:
- quick sector modal
- “open full sector” → Market / Sectors

#### D. Event Radar

Dense chronological list, not large cards.

Each row:
- countdown/time
- event
- expected/previous when applicable
- impact severity
- affected markets/sectors
- data quality
- “why this matters” one line

Click → Event Detail modal.

Critical event examples:
- CPI/PPI/PCE/NFP/FOMC
- earnings
- options expiry
- corporate actions
- regulatory/legal events
- thesis-relevant filings

#### E. Today Candidates

Top 8–12.

Columns:
- rank
- symbol
- market
- sector/theme
- strategy/family
- candidate state
- current scenario state
- why now
- signal/evidence strength
- volatility
- nearest invalidation / entry distance
- quality

Click → Candidate Quick View.
“View all” → Discover / Candidates.

#### F. Portfolio & Automation summary

Compact status, not decorative cards.

Show:
- KR open positions
- US open positions
- pending orders
- PendingCancel
- UnknownRecovery
- HARD_RESERVED
- conditional demand
- deployable cash
- current kill state
- stale warnings
- active Human overrides

#### G. Watch/Alert stream

Only meaningful changes:
- candidate state changed
- scenario revised
- entry armed/triggered
- order ack/partial/pending-cancel/unknown
- position thesis impact changed
- provider capability degraded
- event became material
- human command receipt

This is a compact event stream, newest first.

---

## 5. Market area

### 5.1 Market / Overview

Purpose: deeper cross-market view without becoming a chart wall.

Modules:
- compact index matrix
- breadth
- volatility
- rates/FX
- KR/US lead-lag context
- market regime
- sector leadership matrix
- event risk
- market flow history

Use small multiples.
No index gets a huge default chart.

### 5.2 Market / Map

Full-screen deck.gl canvas.

Existing market-map prototype evolves into the canonical relationship explorer.

Layers:
1. market → sector → instrument hierarchy
2. market-cap node size
3. candidate/watch/position badges
4. flow heat
5. theme/relationship edges
6. empirical transmission edges
7. event-affected neighborhood
8. user-pinned layout overrides

Semantic zoom:
- zoomed out: sector clusters only
- mid: leaders + largest nodes
- close: individual instruments + edges

Right drawer:
- selected node identity
- current status
- data quality
- flow/RS
- active candidates/scenarios/positions
- top relationships
- evidence/as-of
- “open instrument workspace”

No invented edge. Missing relationship data is visible as MISSING.

### 5.3 Market / Sectors

Primary sector research page.

Layout:
- left: ranked sector table
- center: relative performance / flow chart
- right: leader/laggard list
- lower: relationship graph, event exposure, candidate distribution

Time presets:
- intraday
- 1D
- 5D
- 20D
- custom

Sector detail shows:
- KR and US related sectors
- foreign/institution flow
- turnover
- RS
- breadth
- leader concentration
- candidate count
- position exposure
- related events/news
- business_relationship_strength
- empirical_market_transmission_strength

The two edge strengths must never be merged.

### 5.4 Market / Flows

Dedicated flow page:
- foreign/institution/retail
- program flow if available
- ETF/sector flow
- short/credit axes where available
- market-wide capital concentration
- sector rotation timeline

Missing provider support uses UNSUPPORTED/MISSING, not blank charts.

### 5.5 Market / Events

Calendar + impact view.

Modes:
- agenda
- week
- month
- event-impact timeline

Event categories:
- macro
- earnings
- filings
- corporate actions
- policy/regulation
- derivatives calendar

### 5.6 Market / Options

Options Intelligence is CONTEXT_ONLY/OFF until validated.

UI must visibly state:
- authority = CONTEXT_ONLY or OFF
- source
- stale/as-of
- no direct entry authority

Views:
- implied vol term/skew
- open interest concentration
- put/call
- gamma exposure if supported
- expiry map
- event-linked expected move

No fake options data if provider is unsupported.

---

## 6. Discover area

### 6.1 Candidates

This is the working opportunity registry.

Primary table columns:
- candidate_id
- symbol
- market
- discovery axis: STRUCTURAL / QUALITY / ANOMALY
- strategy_id/version
- family
- scenario_id/revision
- state
- horizon/expiry
- grade/evidence
- sector RS
- distance to trigger
- data quality
- capital eligibility
- why-not if not actionable
- last meaningful update

Filters:
- KR/US
- strategy
- family
- discovery axis
- sector/theme
- state
- quality
- trigger proximity
- event exposure
- capital denied
- expired/closed

Row click → Candidate Quick View drawer.

### 6.2 Candidate Quick View

Must answer:
- why created
- what evidence supports it
- what is missing
- what must happen next
- what invalidates it
- current scenario coordinates
- capital request state
- related event/thesis impact
- package/fingerprint
- exact why-not code when not entering

Actions:
- open Instrument Workspace
- open Scenario detail
- add/remove watchlist
- request research
- human annotate

No manual “buy” button here.

### 6.3 Watchlist

Watchlist is not a second candidate list.

Shows:
- reason watched
- source: human / scanner / position-closed recycle
- last research
- current candidate status
- relevant event freshness
- change since watched
- ON-DEMAND HOT status
- next review date

### 6.4 Scenarios

Scenario registry view.

Columns:
- scenario_id
- candidate_id
- strategy
- revision
- entry opportunities
- invalidation axes
- horizon
- state
- policy refs
- current trigger distance
- capital policy
- package version

Revision history opens as diff.

### 6.5 Anomaly Radar

Authority = observation/discovery only.

Signals:
- price jump
- volume/RVOL
- volatility expansion
- gap
- unusual flow
- event shock
- relationship divergence

Each anomaly shows:
- metric
- z/relative magnitude
- affected instruments
- known event explanation
- whether it strengthened an existing candidate
- whether it created a new structural candidate

Anomaly itself is never displayed as “BUY/SELL”.

---

## 7. Trade area

### 7.1 Positions

Top-level split KR / US, never combined for authority.

Position row:
- symbol
- strategy owner
- scenario id/revision
- package id/version/hash
- quantity
- avg entry
- current
- unrealized P&L
- R where applicable
- current stop/invalidation
- next management action
- thesis impact
- data quality
- age
- management owner

Expand:
- lot/tranche timeline
- fills
- PM state transitions
- stop/trail/TP history
- event impacts
- human overrides
- decision provenance

### 7.2 Orders & Execution

Execution is a first-class screen because UNKNOWN/PendingCancel must be operable.

Order FSM rail:

```text
INTENT → PREFLIGHT → SUBMITTED → ACK
                       ├→ PARTIAL
                       ├→ PendingCancel
                       ├→ FILLED
                       ├→ CANCELLED
                       ├→ REJECTED
                       └→ UNKNOWN_RECOVERY
```

For every order:
- client/order id
- broker id
- account/market
- strategy/candidate/scenario attribution
- quantity / filled / remaining
- limit/market details
- reservation state
- timestamps
- last broker truth
- reconcile status
- idempotency key
- command provenance

PendingCancel:
- amber, non-terminal
- cancel requested at
- additional fills while cancel in-flight
- capital remains reserved

UnknownRecovery:
- red/amber critical operational state
- never offer “retry submit” before reconcile
- expose reconcile timeline

### 7.3 Capital

KR and US separate tabs/columns.

Show five core quantities:
- committed/deployed capital
- HARD_RESERVED
- CONDITIONAL_CLAIM demand
- stressed conditional demand
- idle deployable cash

Reservation class and saga lifecycle are two orthogonal axes.

Reservation class:
- HARD_RESERVED
- CONDITIONAL_CLAIM
- OPPORTUNISTIC

Lifecycle:
- REQUESTED
- PREPARED
- SUBMITTING
- BROKER_ACK
- PARTIAL
- REJECT
- UNKNOWN
- COMMITTED
- RELEASED
- RECOVERY_LOCK

Do not flatten these into one status.

Additional views:
- capital occupancy time
- denied opportunity cost
- strategy allocation
- concentration
- pending exposure
- deposit/withdrawal flow-adjusted markers

### 7.4 Automation

Operational brain summary.

Sections:
- runtime loop status
- scanner mode FULL/DELTA/EVENT/STREAM
- HOT subscriptions
- candidate/scenario counts
- pending intent
- protected positions
- current execution mode
- live trading arm
- capability degradation
- deadline misses
- reconcile backlog

Human controls are in a separate guarded Control Zone at bottom.

### 7.5 Safety

Show HARD_GATE and warning-only separately.

HARD_GATE status:
- pass/fail/unknown
- scope
- affected candidate/position
- evidence
- last change

Warning-only:
- daily loss
- drawdown
- portfolio heat

These are explicitly labeled warning/review, not auto-kill.

Stale ladder:
- <5m normal
- ≥5m warning
- ≥15m new-entry/pyramid block
- ≥30m operator escalation

Kill:
- KR and US independent
- protective SELL continuity visibly guaranteed
- resting BUY cancel progress shown
- manual deactivation only

---

## 8. Instrument Workspace

The Instrument Workspace is the deepest single-symbol surface.

Persistent header:
- name/symbol/market
- live/last price
- session
- candidate/watch/position badges
- quality
- active strategy/scenario
- event warning
- as-of

### 8.1 Overview

Decision-focused summary:
- current market sentence
- candidate status
- scenario state
- thesis summary
- strongest evidence
- counter-case
- sector/market context
- position/order status
- next required condition
- why-not

### 8.2 Chart

Lightweight Charts.

Layers:
- candles
- volume
- structure levels
- scenario entry zones
- invalidation
- stop/trail
- target
- fill markers
- event markers
- revision markers
- optional p10/p50/p90 probability band

Probability band:
- authority shown
- calibration/confidence shown
- no implication that p50 is a target

Timeframes depend on package capabilities.
Unavailable TF is UNSUPPORTED/MISSING, not synthesized.

### 8.3 Scenario

Show:
- strategy/package identity
- family
- scenario revision
- horizon
- entry opportunities
- can_arm/can_trigger
- invalidation axes
- capital policy
- PM/exit policy refs
- current state
- change history

Revision diff is essential.

### 8.4 Fundamentals

- earnings/revenue/margins
- balance sheet/cash
- valuation
- estimates
- revisions/restatements
- filing provenance
- PIT availability

Restatements are revisions, never silently overwrite history.

### 8.5 Flow

- foreign/institution/retail
- volume/RVOL
- liquidity
- short/credit if supported
- sector-relative flow
- historical flow chart

### 8.6 News & Filings

Each item:
- occurred_at
- available_at
- ingested_at
- source
- FACT / SURVEY_CONSENSUS / MODEL_NOWCAST / DERIVATIVE_PROXY / DERIVED / INTERPRETATION
- Event Sentinel impact
- affected thesis refs
- severity/confidence
- evidence
- counter-case
- human-review requirement

LLM interpretation is visually separated from facts.

### 8.7 Options

Same authority rules as Market / Options.
Instrument-specific term/skew/OI/gamma/expected move where supported.

### 8.8 Relationships

Graph centered on instrument.

Edge types must be distinct:
- supplier/customer
- theme/taxonomy
- business relationship
- empirical market transmission
- co-move
- ownership/people where applicable

Direction and strength shown separately.

### 8.9 People / Ownership

Context:
- major shareholders
- insiders/management
- institutional ownership
- key public figures tied to filings/news

No speculative personality/competence scoring.

### 8.10 Journal

All decisions involving this instrument:
- candidate created
- scenario revised
- capital reserved/denied
- intent
- order
- fill
- PM intent
- close
- human override
- no-trade counterfactual

---

## 9. Research area

### 9.1 News & Filings inbox

Cross-market research inbox.

Filters:
- KR/US
- watch/candidate/position
- event type
- impact
- unread/new since last view
- thesis contradiction

### 9.2 Fundamentals explorer

Cross-sectional screen for comparing companies.
Research only, never direct order authority.

### 9.3 People / Ownership radar

Detect change:
- new ownership filing
- insider transaction
- major-holder change
- management event

### 9.4 Knowledge

LanceDB-backed knowledge search.

Search result must show:
- original source
- evidence excerpt
- date/availability
- entity links
- related instruments
- quality
- interpretation separately

### 9.5 Reports library

Existing report library evolves into:
- generated briefs
- uploaded reports
- weekly reviews
- research memos
- strategy research
- decision attachments

---

## 10. Review area

### 10.1 Journal

Decision-event ledger, not generic log.

Timeline types:
CandidateCreated · ScenarioRevised · CapitalReserved · EntryIntent · OrderSubmitted · FillObserved · PMIntent · PositionClosed · HumanOverride · CapabilityDegraded

Search by:
- symbol
- candidate
- scenario
- order
- strategy
- package
- decision id
- date

### 10.2 EOD / Weekly

Show:
- what changed
- realized/unrealized
- missed opportunities
- warnings
- top decisions
- data incidents
- human overrides
- next review items

### 10.3 Shadow

- shadow positions/orders
- live-vs-shadow divergence where applicable
- strategy attribution
- cost-adjusted R
- data quality
- parity status

### 10.4 Replay

Replay controls:
- event time
- knowledge time
- engine sequence
- speed
- step
- pause

Replay shows the exact same UI components where possible, driven by historical event state.

A visible “REPLAY” banner prevents confusion with live.

### 10.5 Counterfactual / Why Not

Three populations:
- POLICY_COUNTERFACTUAL
- CAPITAL_COUNTERFACTUAL
- EXECUTION_COUNTERFACTUAL

Canonical why_not codes:
- WAIT_TRIGGER
- WAIT_ACCEPT
- DATA_STALE
- CAPITAL_DENIED
- DEADLINE_MISS
- EXECUTION_PENDING
- UNRESOLVED_STRUCTURE

UI/LLM may explain but may not invent a different reason.

### 10.6 Performance

Views:
- strategy
- family
- sector
- market
- regime
- candidate source
- package version
- cohort

Always distinguish intent attribution from executed attribution.

---

## 11. System area

### 11.1 Runtime

Processes:
- stock-runtime
- stock-execd
- stock-surface
- Python one-shot jobs
- Toss thin adapter

Show:
- heartbeat
- lease/fencing token where relevant
- uptime
- queue/deadline state
- restart history

### 11.2 Data Health

Canonical quality matrix by capability/provider.

Columns:
- capability
- market
- provider
- primary/fallback
- quality
- freshness
- coverage
- as-of
- affected strategies/positions

CONFLICTED gets a dedicated diff view.

### 11.3 Providers

Provider registry presentation:
- field/capability
- primary
- fallback
- entitlement
- latest health
- rate/budget
- timestamp semantics
- PIT suitability

### 11.4 Strategies

Strategy package registry:
- strategy_id
- version
- package hash
- semantic fingerprint
- runtime compatibility
- state
- active deployment set
- open pinned positions
- validation status

Activation/rollback belongs to guarded control zone and requires explicit authorization.

### 11.5 Human Decision Ledger

Every durable HumanCommand:
- command id
- actor
- time
- target
- before state
- requested action
- receipt
- result
- linked decisions/orders/positions

### 11.6 Ops

- alerts
- supervisor status
- storage
- WAL/lease issues
- Arrow WS health
- delta lag
- UI performance telemetry
- graceful restart
- controlled shutdown

Operational logs are drill-down, not the first screen.

---

## 12. Modal / drawer / page rules

### Modal

Use when:
- one question can be answered without losing parent context
- event detail
- sector quick detail
- index quick detail
- command confirmation
- order receipt

### Right drawer

Use when:
- selecting an item from a dense table/map
- candidate quick view
- instrument quick view
- evidence/provenance
- graph node detail

### Full page

Use when:
- task needs sustained exploration
- instrument workspace
- market map
- full candidates
- positions
- orders/reconciliation
- capital
- replay
- options chain
- system health

Nested modal-on-modal is forbidden.

---

## 13. Visual system

### 13.1 Surface

- base: near-black neutral
- one unified surface
- hairline separators
- limited elevation
- no decorative gradients except chart fills
- no glow except active live status or critical alert

### 13.2 Radius

- table/panel: 0–2 px
- input/button: 3–5 px
- modal/drawer: 6–8 px
- circular only for status dots/gauges

### 13.3 Typography

Primary: platform-native/Pretendard-like sans.
Numbers: tabular monospace.

Desktop scale:
- 24–30: page/brief headline
- 14–18: page title
- 11–13: primary table/body
- 9–10: secondary/meta
- <9 only for labels that are not decision-critical

Critical state text may never depend on tiny 7 px copy.

### 13.4 Color semantics

Color is semantic, not decorative.

- green: favorable/healthy/positive, never “safe” by color alone
- red: adverse/critical/rejected
- amber: warning/pending/degraded
- violet: proxy/model/interpretation
- blue: US/context
- gold: focus/selected/primary intelligence

Quality labels include text/icon, not color alone.

---

## 14. Chart rules

### Lightweight Charts

Use for:
- instrument candles
- index time series
- flow series
- replay timelines

### deck.gl

Use for:
- market map
- relationship graph when node count is large
- semantic zoom / picking

### Inline SVG/spark

Use for:
- 20–60 px trends
- table rows
- index ticker strip

### Never

- large chart for every index on Briefing
- decorative pie charts
- gauge collections
- chart with no axis/as-of/source when precision matters
- auto-rescaled comparison that visually exaggerates tiny moves without label

---

## 15. Motion system

Motion exists only to preserve spatial continuity or indicate update.

Timings:
- hover: 80–120 ms
- drawer: 140–180 ms
- modal: 120–160 ms
- page transition: none or ≤120 ms
- live number flash: 350–500 ms subtle background only

Rules:
- no bouncing cards
- no springy financial numbers
- no perpetual animated gradients
- no scrolling ticker that makes values hard to read
- respect prefers-reduced-motion

Market map fly-to may use 250–450 ms because spatial continuity matters.

---

## 16. Realtime behavior

Initial state:
- HTTP/Arrow snapshot

Incremental:
- Arrow WS delta

Never:
- whole-screen JSON snapshot polling every 10/15 seconds

Delta update rules:
- update value in place
- do not reorder lists on every tick
- ranking reorder uses debounce/batch
- selected row stays selected
- expanded drawer does not close on refresh
- chart viewport does not jump on delta

Stale:
- stop pretending live
- show stale age
- retain last known value with stale styling
- expose source/quality

---

## 17. Empty / loading / degraded states

Loading:
- skeleton rows matching final geometry
- no spinner-only full screen after shell exists

MISSING:
- “데이터 없음” + source/as-of/expected reason

UNSUPPORTED:
- “현재 provider 계약에서 지원 안 함”

STALE:
- last value + age + stale threshold

DEGRADED:
- what is degraded + what functionality remains

CONFLICTED:
- show primary/fallback disagreement and disable silent merge

Fatal:
- only when the whole requested task cannot be performed

Partial page failure must not blank unrelated healthy modules.

---

## 18. Mobile UX

The user frequently checks from mobile; mobile is a first-class read/triage surface.

Mobile priority:
1. Briefing
2. alerts
3. candidates
4. positions
5. orders/reconcile warnings
6. event detail
7. instrument quick view

Complex pages:
- map
- options
- replay
- system matrix

use full-screen mobile workspaces, not crushed desktop grids.

Mobile rules:
- no horizontal scrolling for core briefing
- tables become ranked list rows
- dense metadata hidden behind expansion
- dangerous controls remain explicit and confirmed
- no gesture-only trading action

---

## 19. Accessibility / input

- full keyboard navigation desktop
- Esc closes top overlay
- focus-visible
- ARIA labels on state controls
- color not sole signal
- tabular numeric fonts
- reduced-motion support
- zoom to 125–150% without losing core controls

---

## 20. Safety and command UX

HumanCommand sequence:

```text
User clicks explicit action
→ Confirmation sheet
→ scope + consequences
→ durable command write
→ receipt id returned
→ action begins
→ state transition stream updates
→ final result / unresolved state
```

If receipt is not durable, UI must not show “done”.

### 20.1 Kill UX

Kill modal shows:
- account scope KR/US
- new risk will stop
- resting BUY cancel will be requested
- protective SELL continues
- pending cancel may remain non-terminal
- manual release required

### 20.2 UnknownRecovery UX

Never use a generic retry button.
Offer:
- inspect broker truth
- reconcile
- open execution timeline
- acknowledge/escalate

### 20.3 Human override UX

Override requires:
- target
- reason
- optional note/evidence
- before state
- intended branch
- replay branch marker

---

## 21. Provenance contract on screen

Any value that affects a decision must be able to reveal:

- value
- unit
- occurred_at
- available_at
- ingested_at
- decision_at where relevant
- provider/source
- quality
- revision
- bundle_id
- authority
- package/version when strategy-derived

This may live in tooltip/drawer, not all visible inline.

Decision screens include a “Why / Provenance” affordance.

---

## 22. UI does not own semantics

Forbidden TypeScript behavior:

- calculate a new trading score not supplied by canonical read model
- infer Filled from cancel sent
- release capital because UI believes cancel succeeded
- convert missing stop into zero
- change scenario state locally
- merge conflicting providers
- decide live vs shadow
- synthesize unsupported timeframe
- invent why-not reason
- infer event impact from raw headline client-side

UI formats and filters canonical state. It does not create trading truth.

---

## 23. Performance design

Target environment: local workstation, ~8,500 instruments.

Performance principles:
- virtualize long tables
- Web Worker for large filtering/aggregation
- DuckDB-WASM for local ad-hoc market-map filtering
- Arrow arrays rather than large object graphs where practical
- deck.gl viewport culling
- lazy-load heavy research/options/replay modules
- never mount every deep stock panel on Briefing

Measurement, not assumption:
- first paint
- snapshot bytes
- delta bytes/sec
- map FPS
- input latency
- table filter latency
- memory growth over session

Exact acceptance numbers are benchmark-owned, not invented here.

---

## 24. Final build sequence

### UI-0 — Design system + shell
- tokens
- typography
- separators
- global nav
- search
- quality/authority/state components
- modal/drawer
- responsive skeleton

### UI-1 — Briefing
- headline
- auto-session ticker strip
- sector flow
- event radar
- candidates
- automation/exposure
- alert stream

### UI-2 — Market
- overview
- map
- sectors
- flows
- events
- options context

### UI-3 — Discover + Instrument Workspace
- candidates
- watchlist
- scenarios
- anomaly
- instrument all tabs

### UI-4 — Trade
- positions
- orders/reconciliation
- capital
- automation
- safety

### UI-5 — Research
- news/filings
- fundamentals
- ownership/people
- knowledge
- reports

### UI-6 — Review
- journal
- EOD/weekly
- shadow
- replay
- counterfactual
- performance

### UI-7 — System/Ops
- runtime
- data health
- providers
- packages
- human ledger
- ops controls

### UI-8 — Hardening
- Arrow WS
- degraded states
- keyboard/accessibility
- mobile
- performance
- replay parity
- visual regression

---

## 25. Definition of done for the HUMAN surface

The UI is not complete until:

1. Home answers the decision-first questions without opening logs.
2. KR/US sessions switch automatically without user toggles.
3. Every actionable item can expose why/provenance/data quality.
4. Missing/stale/conflicted data is visible and never coerced.
5. Candidate → Scenario → Capital → Order → Position provenance is traceable.
6. PendingCancel and UnknownRecovery are first-class.
7. Reservation class and saga lifecycle are displayed separately.
8. Existing positions show pinned package/version.
9. Human override has durable receipt and ledger entry.
10. Kill UX shows protective SELL continuity.
11. Replay uses the same presentation components where practical.
12. No full-snapshot polling remains.
13. Large map/table interaction remains responsive on target hardware.
14. Mobile can perform briefing/triage without desktop.
15. Old dashboard readers/templates are removed only after parity and shadow acceptance.

---

## 26. Current design decision summary

Approved direction from user feedback:

- Briefing is one scrollable home, not six summary tabs.
- KR and US appear together on Briefing.
- Index charts are compact micro-charts, never giant default panels.
- Session mode is automatic.
- Whole page does not switch to “night mode”; only data labels/sources adapt.
- Sector flow is a primary visual module.
- Detail opens in modal/drawer first, full page when exploration is deep.
- Card-heavy rounded AI-style dashboard is rejected.
- Flat surface + hairlines + dense, purposeful visualization is the target.
- UI design is completed before deep production wiring; production wiring waits for D/E contracts to stabilize.
- Legacy UI/runtime is removed only after new path acceptance.

