# Grok independent UI design review request

You are an independent senior trading-workstation product designer and TUI information-architecture reviewer.

Read only these repository sources:

1. `docs/superpowers/plans/2026-07-30-stock-desk-complete-workstation.md`
   - decision `D-062`
   - section `2.20 한글 중심 UI 재설계안`
2. `docs/superpowers/evidence/2026-07-30-stock-desk-tui-readability.md`
3. `surface/desk/tui.py` only when needed to distinguish the current interim UI from the proposed design.

Do not edit files. Do not read env files, credentials, broker data, account data, memory, git worktrees, or unrelated code.
Do not use web search, external sources, or subagents. Review the proposed design, not profitability or strategy quality.

User complaint to test against:

- The current screen looks like internal code names pasted into a terminal rather than a polished program.
- English/internal enums and raw identifiers reduce readability.
- Nine equal global pages and many one-letter shortcuts make secondary features look as important as core trading work.
- Left/right cyclic page navigation feels lightweight and gives poor location awareness.
- Every main function should have a reviewed example screen before implementation.

Required review questions:

1. Does the six-menu hierarchy match a personal trader workflow: briefing -> candidates -> analysis -> plan -> position?
2. Are global pages, contextual instrument workspace, scenario detail, position detail, and tools separated cleanly?
3. Do Korean labels preserve exact safety meaning, or do any translations overstate readiness or hide uncertainty?
4. Can a user understand current state, primary decision, and next action within three seconds on every core screen?
5. What must remain at 80x24, and what should collapse or move into detail?
6. Are empty, stale, partial, broken, and offline states distinguishable without color?
7. Does navigation avoid shortcut overload while remaining efficient for keyboard-only use?
8. Identify every CRITICAL or HIGH issue that must be fixed before implementation.

Return exactly these sections:

1. `VERDICT`: PASS, ACCEPT_WITH_AMENDMENTS, or FAIL
2. `SEVERITY COUNTS`: CRITICAL/HIGH/MEDIUM/LOW
3. `WHAT WORKS`
4. `CRITICAL/HIGH FINDINGS`
5. `PAGE-BY-PAGE REVIEW`: Today, Market/Candidates, Watchlist, Trade Plans, Positions, System, Instrument Workspace, Tools
6. `80x24 MINIMUM CONTRACT`
7. `EXACT DOCUMENT AMENDMENTS`: numbered, concrete changes to section 2.20
8. `IMPLEMENTATION GATE`: GO or NO_GO, with conditions

Treat this as a read-only independent design audit. Do not praise the document generically; identify concrete interaction and information-density failures.
