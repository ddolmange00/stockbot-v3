# Grok independent UI design re-review request

You are the same independent senior trading-workstation product designer and TUI information-architecture reviewer.

Read only:

1. `docs/superpowers/plans/2026-07-30-stock-desk-complete-workstation.md`
   - decision D-062
   - section 2.20 only
2. `docs/superpowers/evidence/2026-07-30-stock-desk-ui-grok-review.md`

Do not edit files. Do not inspect env, credentials, broker/account data, unrelated code, memory, or worktrees.
Disable web search and subagents. This is a design re-review, not strategy review.

The first review returned ACCEPT_WITH_AMENDMENTS / NO_GO with CRITICAL 3 and HIGH 8. Verify the remediation rather
than trusting the summary. Check especially:

- intentional STOPPED vs engine observation failure vs data OFFLINE
- order capability and entry pause as separate states
- briefing SSOT and deep links
- closed Korean status vocabulary in all state columns
- visible focus, selectable Today priorities, and context-stack Esc
- global plan vs instrument plan naming
- Tools as a subordinate auxiliary area, not a seventh peer
- every required core/context/detail/tool screen at 80x24 without relying on color
- EMPTY/STALE/PARTIAL/BROKEN/OFFLINE/UNSUPPORTED actual screen behavior
- per-panel health/as-of before actionable P&L or R
- removal confirmation, search, multi-scenario compare, and manual unattributed position

Return exactly:

1. `VERDICT`: PASS, ACCEPT_WITH_AMENDMENTS, or FAIL
2. `SEVERITY COUNTS`: CRITICAL/HIGH/MEDIUM/LOW
3. `REMEDIATION CHECK`: each prior C1-C3 and H1-H8 as CLOSED or OPEN with evidence
4. `NEW CRITICAL/HIGH FINDINGS`
5. `80x24 AND NO_COLOR CHECK`
6. `EXACT REMAINING AMENDMENTS`
7. `IMPLEMENTATION GATE`: GO or NO_GO

The gate is GO only if CRITICAL=0 and HIGH=0. Do not downgrade an unresolved safety or navigation defect merely
because the document states an intent; require the wireframes and rules to agree.
