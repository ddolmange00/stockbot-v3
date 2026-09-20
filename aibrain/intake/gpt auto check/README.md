# GPT Auto Check

Purpose: cumulative GPT implementation-audit handoff to Claude.

Rules:
- Store each substantive implementation defect as a new numbered `GPT-AUTO-CHECK-XXXX.md` file.
- Do not create new PLAN architecture items or `IN-0101+` entries.
- Map every finding to an existing frozen PLAN / IN-0011..IN-0100 requirement.
- Only record concrete implementation defects, failed acceptance checks, safety-critical contradictions, external breaking changes, or material regression risks.
- If implementation is consistent, create no issue file.
- Preserve production runner/live/env/kill, commits/pushes, and other workers' dirty changes.
- Claude should treat this directory as an audit inbox and resolve/acknowledge files against the frozen plan.
- GPT should not send routine audit findings to the user; hand them to Claude here. The user is only updated when explicitly asking for status/results.
