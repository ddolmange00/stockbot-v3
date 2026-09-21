# FINAL DESK — UI READ MODELS & DATA CONTRACTS

> Companion to MASTER_UI_UX_SPEC.md
> These are UI projection contracts, not trading-domain SSOTs.
> Domain truth remains Rust stock-core / runtime / execd / canonical storage.

## 0. Transport

Initial page load:
- versioned read-model snapshot from stock-surface
- JSON allowed only for tiny metadata/control receipts
- Arrow IPC preferred for large tabular/map/history payloads

Realtime:
- Arrow WS delta for large/columnar updates
- typed small event/command status stream for lifecycle updates

No full-screen snapshot polling loop.

Every read model includes:
- schema_version
- generated_at
- revision
- source_revision(s)
- quality summary

## 1. Common datum envelope

Any decision-relevant datum must be able to expose:

```text
value
unit
occurred_at
available_at
ingested_at
decision_at? 
source/provider
quality: HEALTHY | DEGRADED | STALE | MISSING | UNSUPPORTED | CONFLICTED
revision
authority: REQUIRED | CONFIRMATORY | RISK_ONLY | CONTEXT_ONLY | OFF
evidence_refs[]
bundle_id?
```

The compact screen need not render every field, but the provenance drawer must.

## 2. ui.briefing.v1

Purpose: Home boot payload.

Fields:
- headline
- risk_appetite
- nearest_critical_event
- kr_session
- us_session
- index_strip[]
- sector_leaders[]
- sector_laggards[]
- event_radar[]
- top_candidates[]
- automation_summary
- exposure_summary
- alert_stream_head[]
- quality_summary
- provenance_revision

Update:
- snapshot boot
- delta by module
- headline only changes on meaningful state revision, not each tick

## 3. ui.index_strip.v1

Per instrument/index tile:
- instrument_id
- display_name
- market
- session_state
- official_cash_value
- official_cash_delta
- official_cash_asof
- spark_points[]
- secondary_context_type: NONE | FUTURES | DERIVATIVE_PROXY
- secondary_instrument_id?
- secondary_value?
- secondary_delta?
- secondary_asof?
- authority
- quality

Rules:
- cash close remains primary after close
- official futures may be secondary while open
- weekend proxy cannot replace official index value
- no manual day/night toggle

## 4. ui.sector_flow.v1

Per sector:
- sector_id
- market_scope
- name
- foreign_flow
- institutional_flow
- retail_flow?
- turnover
- relative_volume?
- sector_rs
- breadth
- recent_flow_heat[]
- leader_symbols[]
- laggard_symbols[]
- candidate_count
- open_position_exposure
- us_kr_linkage
- overheat_flag
- quality
- asof

Relationship strengths are separate:
- business_relationship_strength
- empirical_market_transmission_strength

Never merge them.

## 5. ui.event_radar.v1

Per event:
- event_id
- category
- title
- occurred_at?
- scheduled_at?
- available_at?
- countdown
- previous
- consensus
- model_nowcast?
- severity
- confidence
- affected_markets[]
- affected_sectors[]
- affected_symbols[]
- affected_thesis_refs[]
- impact_type
- contradiction_to_thesis
- requires_human_review
- evidence_refs[]
- source_type: FACT | SURVEY_CONSENSUS | MODEL_NOWCAST | DERIVATIVE_PROXY | DERIVED | INTERPRETATION
- authority
- quality

No SELL/BUY command field from Event Sentinel.

## 6. ui.candidate_row.v1

- candidate_id
- instrument_id
- symbol
- name
- market
- discovery_axis: STRUCTURAL | QUALITY | ANOMALY
- strategy_id
- strategy_version
- package_id
- package_hash
- family
- scenario_id
- scenario_revision
- candidate_state
- horizon
- expires_at?
- terminal_reason?
- grade/evidence_summary
- sector_rs
- trigger_distance
- invalidation_distance?
- volatility
- capital_eligibility
- why_not?
- last_meaningful_update
- quality
- evidence_bundle_id

Closed terminal reason may include:
- HORIZON_EXPIRED
- STRUCTURE_LOST
- EVIDENCE_STALE
- THESIS_INVALIDATED
- GRADE_DEMOTED
- SUPERSEDED

## 7. ui.scenario_detail.v1

- scenario_id
- revision
- candidate_id
- strategy/package identity
- family
- market_sentence
- horizon
- entry_opportunities[]
- invalidation[]
- can_arm state
- can_trigger state
- position_policy_ref
- exit_policy_ref
- capital_policy
- execution_requirements
- current_state
- prior_revision
- diff
- quality
- decision_feature_bundle_id

UI never mutates scenario state locally.

## 8. ui.position_row.v1

- position_id
- account_id
- market
- instrument_id
- strategy_id
- management_owner_strategy
- pinned_package_id
- pinned_package_version
- pinned_package_hash
- scenario_id
- scenario_revision
- entry_decision_id
- quantity
- avg_entry
- current_price
- unrealized_pnl
- realized_pnl?
- r_multiple?
- stop/invalidation view
- target/management view
- thesis_impact
- next_pm_intent?
- age
- quality
- protection_state
- human_override_active

## 9. ui.order_execution.v1

- intent_id
- order_id
- broker_order_id?
- account_id
- market
- instrument_id
- candidate_id?
- scenario_id?
- strategy_id?
- state
- requested_qty
- filled_qty
- remaining_qty
- order_type
- limit_price?
- submit_at?
- ack_at?
- cancel_requested_at?
- terminal_at?
- broker_truth_asof
- reconcile_state
- idempotency_key
- reservation_ref
- quality
- command_receipt?

States shown from backend, including:
- INTENT
- PREFLIGHT
- SUBMITTED
- ACK
- PARTIAL
- PendingCancel
- FILLED
- CANCELLED
- REJECTED
- UNKNOWN_RECOVERY

Rules:
- PendingCancel is non-terminal
- additional fill can occur while PendingCancel
- UI cannot infer CANCELLED
- UNKNOWN_RECOVERY cannot offer blind re-submit

## 10. ui.capital.v1

Per account:
- account_id
- market
- currency
- nav
- committed_deployed
- hard_reserved
- conditional_claim
- stressed_conditional_demand
- opportunistic
- idle_deployable_cash
- capital_occupancy_time
- denied_opportunity_cost
- concentration
- pending_exposure
- deposit_withdrawal_markers[]

Reservation instances expose TWO separate fields:

reservation_class:
- HARD_RESERVED
- CONDITIONAL_CLAIM
- OPPORTUNISTIC

lifecycle_state:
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

Never create combined strings as the only canonical value.

## 11. ui.automation.v1

- execution_mode
- runtime_heartbeat
- execd_heartbeat
- surface_heartbeat
- scanner_jobs
- scanner_mode
- hot_subscription_used
- hot_subscription_capacity?
- candidates_active
- scenarios_active
- positions_open
- orders_pending
- pending_cancel_count
- unknown_recovery_count
- capability_degradations[]
- deadline_misses[]
- reconcile_backlog
- trading_arm_by_account
- kill_by_account
- current_human_overrides[]

## 12. ui.safety.v1

hard_gates[]:
- gate_id
- status: PASS | FAIL | UNKNOWN
- scope
- affected_refs[]
- reason
- evidence_refs[]
- changed_at

warning_only[]:
- daily_loss
- drawdown
- portfolio_heat

stale_ladder:
- feed_age
- warning_5m
- new_risk_block_15m
- operator_escalation_30m

Kill:
- account scope
- active
- activated_at
- resting_buy_cancel_status
- protective_sell_continuity
- release_requires_manual

## 13. ui.instrument_overview.v1

- instrument identity
- quote/session
- quality
- badges: candidate/watch/position
- active_strategy/package
- active_scenario
- market_sentence
- thesis_summary
- evidence_summary
- counter_case
- why_not
- sector_context
- event_context
- position_summary
- order_summary
- next_required_condition
- provenance_revision

## 14. ui.instrument_chart.v1

Large payload:
- OHLCV Arrow table
- timeframe
- available timeframes
- current session
- structure overlays
- scenario zones
- invalidation
- stop/trail/targets
- fills
- events
- revisions
- probability bands?
- quality

Unsupported TF must be explicit.

## 15. ui.research_item.v1

- item_id
- instrument_refs[]
- category
- title
- source
- source_type
- occurred_at
- available_at
- ingested_at
- fact_fields
- interpretation?
- confidence?
- counter_case?
- thesis_impact?
- evidence_refs[]
- authority
- quality

Facts and interpretation must render in separate regions.

## 16. ui.relationship_graph.v1

nodes:
- node_id
- node_type
- instrument_id?
- sector_id?
- theme_id?
- person_id?
- label
- market
- status badges

edges:
- edge_id
- source
- target
- edge_type
- direction
- business_relationship_strength?
- empirical_market_transmission_strength?
- co_move_strength?
- evidence_refs[]
- asof
- quality

No edge without evidence/source metadata.

## 17. ui.journal_event.v1

- event_id
- event_type
- event_time
- knowledge_time
- engine_seq
- actor
- instrument_id?
- candidate_id?
- scenario_id?
- order_id?
- position_id?
- strategy/package
- before_state?
- after_state?
- reason_code
- evidence_refs[]
- data_quality
- human_command_id?
- replay_hash/fingerprint?

## 18. ui.counterfactual.v1

- counterfactual_id
- type: POLICY_COUNTERFACTUAL | CAPITAL_COUNTERFACTUAL | EXECUTION_COUNTERFACTUAL
- candidate_id
- strategy/version
- why_not
- missing_condition?
- data_quality
- capital_denial?
- competing_opportunity?
- eventual_outcome_label?
- label_available_at?
- created_at

why_not canonical:
- WAIT_TRIGGER
- WAIT_ACCEPT
- DATA_STALE
- CAPITAL_DENIED
- DEADLINE_MISS
- EXECUTION_PENDING
- UNRESOLVED_STRUCTURE

## 19. ui.runtime_health.v1

- process
- pid/session identity
- heartbeat_at
- health
- uptime
- lease/fencing_token where applicable
- queue_depth
- deadline_health
- last_restart
- memory metrics
- error summary

## 20. ui.data_health.v1

- capability
- market
- field
- primary_provider
- fallback_provider
- quality
- freshness
- coverage
- asof
- conflict_detail?
- affected_strategy_ids[]
- affected_position_ids[]

CONFLICTED must expose both provider values and timestamps.

## 21. ui.strategy_registry.v1

- package_id
- strategy_id
- version
- package_hash
- semantic_fingerprint
- compiler_version
- runtime_compatibility
- feature_contract
- execution_semantics
- runtime_state
- deployment_set
- active
- open_pinned_positions
- validation_status
- release_bundle_id?
- config_hash?

Activation controls are hidden/disabled unless the backend explicitly advertises permission.

## 22. ui.human_command.v1

- command_id
- actor
- created_at
- target_type
- target_id
- action
- scope
- reason
- note?
- before_revision
- durable_receipt
- execution_status
- result
- linked_event_ids[]

UI state:
- WRITING
- RECEIPT_CONFIRMED
- IN_PROGRESS
- SUCCEEDED
- FAILED
- UNRESOLVED

No optimistic “Done” before durable receipt/result.

## 23. Delta behavior

Delta messages identify:
- read_model
- revision
- operation
- keys
- changed columns/rows
- generated_at

UI applies only monotonic revisions.
Out-of-order/stale delta is ignored and logged.
Gap triggers scoped refresh for that read model, not whole-app reload.

## 24. Local preferences allowed

Browser may persist:
- column widths/order
- visible columns
- filters
- sorting
- chart timeframe
- map camera
- panel sizes
- theme/density
- dismissed non-critical tips

Browser may NOT persist as truth:
- scenario state
- order state
- capital state
- kill state
- live arm
- candidate state
- position state
- data quality

