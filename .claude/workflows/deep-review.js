export const meta = {
  name: 'deep-review',
  description: 'Rigorous multi-lens adversarial self-review: diverse attack personas → refute each finding → completeness critic. The Codex-substitute self-audit harness (internal_review.md tier "Claude 서브 병렬").',
  phases: [
    { title: 'Attack', detail: 'diverse failure-mode personas each try to BREAK the code with a concrete repro' },
    { title: 'Refute', detail: 'an independent skeptic tries to refute each finding (kills false positives)' },
    { title: 'Completeness', detail: 'a critic names what was NOT examined / unverified / unread' },
  ],
}

// ── args ───────────────────────────────────────────────────────────────────
//   files:        string[]  absolute paths under review (REQUIRED)
//   context:      string    one-paragraph: what the change does + the contract/invariants it must uphold
//   design_refs:  string[]  absolute paths (+ optional §refs) of design/architecture SSOTs to read
//   focus:        "order-path" | "scanner-side" | "general"  (selects the lens set; default "general")
// The author's OWN self-assessment is deliberately NOT passed — reviewers read code cold and adversarial.
// args may arrive as a parsed object OR (harness footgun) as a JSON-encoded string — normalize both.
let A = args
if (typeof A === 'string') {
  try { A = JSON.parse(A) } catch { A = {} }
}
A = A || {}
const files = A.files || []
const context = A.context || '(no context provided)'
const designRefs = A.design_refs || []
const focus = A.focus || 'general'

if (!files.length) {
  log('deep-review: no files passed in args.files — nothing to review')
  return { error: 'args.files is empty', confirmed: [], gaps: 'n/a' }
}

const FILES_BLOCK = files.map((f) => `  - ${f}`).join('\n')
const DESIGN_BLOCK = designRefs.length
  ? `Design / architecture SSOTs to read and hold the code to:\n${designRefs.map((d) => `  - ${d}`).join('\n')}`
  : 'No design SSOT supplied — infer the intended contract from docstrings/comments and challenge it.'

const FINDINGS_SCHEMA = {
  type: 'object',
  additionalProperties: false,
  properties: {
    lens: { type: 'string' },
    could_not_break: { type: 'string', description: 'What you genuinely tried and could NOT break, and why (forces real engagement, not theater).' },
    findings: {
      type: 'array',
      items: {
        type: 'object',
        additionalProperties: false,
        properties: {
          id: { type: 'string', description: 'short stable slug, e.g. "naked-window-on-partial-fill"' },
          severity: { type: 'string', enum: ['CRITICAL', 'MAJOR', 'MINOR', 'NIT'] },
          title: { type: 'string' },
          file_line: { type: 'string' },
          claim: { type: 'string' },
          concrete_repro: { type: 'string', description: 'EXACT trigger: input/state/call-sequence or a failing-test sketch. If you cannot give one, say "UNPROVEN" and cap severity at MINOR.' },
          why_it_matters: { type: 'string' },
        },
        required: ['id', 'severity', 'title', 'file_line', 'claim', 'concrete_repro', 'why_it_matters'],
      },
    },
  },
  required: ['lens', 'findings', 'could_not_break'],
}

const VERDICT_SCHEMA = {
  type: 'object',
  additionalProperties: false,
  properties: {
    id: { type: 'string' },
    is_real: { type: 'boolean' },
    repro_valid: { type: 'boolean', description: 'Did you independently confirm the concrete_repro actually triggers the claimed defect?' },
    adjusted_severity: { type: 'string', enum: ['CRITICAL', 'MAJOR', 'MINOR', 'NIT', 'NOT_A_BUG'] },
    reason: { type: 'string', description: 'Why real or why refuted — cite file:line you checked.' },
  },
  required: ['id', 'is_real', 'repro_valid', 'adjusted_severity', 'reason'],
}

const COMPLETENESS_SCHEMA = {
  type: 'object',
  additionalProperties: false,
  properties: {
    unexamined_dimensions: { type: 'array', items: { type: 'string' } },
    unverified_claims: { type: 'array', items: { type: 'string' } },
    unread_or_under_read: { type: 'array', items: { type: 'string' } },
    highest_residual_risk: { type: 'string' },
  },
  required: ['unexamined_dimensions', 'unverified_claims', 'unread_or_under_read', 'highest_residual_risk'],
}

// ── lens library (each = a DISTINCT failure-mode model, not a redundant "review it") ──
const LENSES = {
  money_loss: `MONEY-LOSS RED TEAM (live order path). Enumerate concrete market×bot scenarios in which THIS code
loses REAL money or fails to protect capital: a stop that widens/never arms, a naked position window, sizing on the
wrong price, a fill that builds no position, a duplicate/oversized order, a kill-switch that doesn't fire. For EACH:
the exact precondition + event sequence (e.g. "partial fill of resting LIMIT, then ack arrives after reconcile tick N").`,
  concurrency: `CONCURRENCY / RESTART / PARTIAL-FILL skeptic. Hunt TOCTOU, restart-mid-operation, partial fills,
duplicate submits, out-of-order acks, reconcile races, lost-update on a shared file/state. Give the exact interleaving.`,
  killswitch_risk: `STOP/RISK/KILL-SWITCH auditor. Can a stop be widened or skipped? Is there a window where a position
is held with no protective stop? Is the synthetic stop armed on the SAME tick as the build? Is sizing computed off the
intended price (limit_price vs snapshot)? Can a daily-loss / drawdown breaker be bypassed by restart?`,
  lookahead: `LOOK-AHEAD / MEASUREMENT-LEAK auditor (scanner-side). Does any transition/score/verdict consult FUTURE
data (same-day EOD high scoring an intraday obs, a future bar, a forward-day field)? Is the time anchor the SCAN's
created_at, not wall-clock-at-measure? Could trimming/dedup drop a measurement anchor?`,
  principle_g: `원칙 G TRADE-INERT auditor. Prove or break: this code has ZERO effect on ranking/emission/entry until
forward edge is proven. Is there ANY write-back edge from the measurement/observation layer into ranking? Does it mutate
inputs (aliasing, shared mutable state)? Is a "label" silently used as a signal?`,
  measurement_integrity: `MEASUREMENT-INTEGRITY auditor. Silent data loss, non-idempotency under re-run/overlapping
scans, cohort-anchor loss, off-by-one in windows/retention, a cap that quietly drops the data a downstream consumer needs.`,
  contract_lie: `CONTRACT-LIE auditor. For every docstring, comment, type hint, and NAME: does the code actually DO what
it CLAIMS? Find the lie — a function named/doc'd as X that does Y in an edge case, an "idempotent"/"fail-soft"/"atomic"
claim that breaks, a test whose name promises more than it asserts (false comfort).`,
  coverage_critic: `COVERAGE CRITIC. What is NOT tested? Which tests pass for the wrong reason or give false comfort
(assert too little, use a fixture that can't exercise the risky path, a no-op guard missing)? Name the missing test.`,
  boundary: `BOUNDARY / ARCHITECTURE auditor. Process/module boundaries, import direction (one-way?), blast radius of a
failure, new coupling introduced, config/env footguns and whether misconfig fails SAFE or fails into a trade.`,
}

const LENS_SETS = {
  'order-path': ['money_loss', 'concurrency', 'killswitch_risk', 'contract_lie', 'coverage_critic', 'boundary'],
  'scanner-side': ['lookahead', 'principle_g', 'measurement_integrity', 'contract_lie', 'coverage_critic', 'boundary'],
  general: ['contract_lie', 'concurrency', 'lookahead', 'coverage_critic', 'boundary'],
}
const selected = LENS_SETS[focus] || LENS_SETS.general

// 고위험 렌즈는 reasoning effort 상향(돈-손실/킬스위치/동시성 = 미묘한 결함이라 깊은 추론 필요).
const HIGH_EFFORT_LENSES = new Set(['money_loss', 'killswitch_risk', 'concurrency'])
const lensEffort = (key) => (HIGH_EFFORT_LENSES.has(key) ? 'high' : undefined)

const COMMON = `You are an ADVERSARIAL reviewer. Your job is to BREAK the code, not to praise it. Read every file in
full and reason from the ACTUAL code; cite file:line for every claim. Assume the author already rationalized away the
bugs — you are NOT given the author's self-assessment on purpose, so do not trust any "this is safe" comment at face value.

Files under review:
${FILES_BLOCK}

What the change is meant to do + the contract it must uphold:
${context}

${DESIGN_BLOCK}

RULES (non-negotiable):
  - Every finding MUST carry a CONCRETE repro: the exact input/state/call-sequence that triggers it, or a failing-test
    sketch. If you cannot produce one, label it "UNPROVEN" and cap its severity at MINOR. No vibes-level findings.
  - Severity reflects real impact; default to DOWNGRADING when unsure. Do not inflate a nit to MAJOR.
  - You MUST also report, in could_not_break, what you genuinely tried to break and could not, and why. This is required.
  - Ground every claim in a line you actually read. Return STRICT structured output.`

// BLIND lens (pattern from claude-code-review-council): one reviewer gets the raw code with NO intent
// briefing — no context, no design refs, no "deferred / out-of-scope" notes. Intent notes anchor a
// reviewer AWAY from the very paths they describe ("by design / out of scope"), and that is exactly
// where hardening gaps hide. The blind reviewer reads the diff cold and hunts the worst real defect.
const BLIND_COMMON = `You are an ADVERSARIAL reviewer reading code COLD. You are given NO intent, NO design
notes, NO "out of scope" list — DELIBERATELY, because such notes anchor reviewers away from the paths
that hide bugs. Read every file in full, infer what it does from the code alone, and hunt the single
worst real defect: an unhandled input/edge/state, a money-loss or naked/unprotected path, a silent
data-loss, a look-ahead leak, a broken invariant. Cite file:line for every claim.

Files under review:
${FILES_BLOCK}

RULES (non-negotiable):
  - Every finding MUST carry a CONCRETE repro (exact input/state/sequence or a failing-test sketch);
    no repro → label "UNPROVEN" + cap severity at MINOR. Severity reflects real impact; default to DOWNGRADING.
  - Report in could_not_break what you tried and could not break. Ground every claim in a line you read.
    Return STRICT structured output.`

// ── Phase 1: Attack — loop-until-dry (새 결함이 안 나올 때까지 K라운드; 꼬리 결함 포착) ──
// 매 라운드 = 모든 선택 렌즈 + BLIND 병렬. 이미 찾은 결함은 다음 라운드에 알려 중복 회피하고
// NEW 결함만 누적. 한 라운드가 fresh=0 이면 dry → 종료. 고위험 렌즈는 effort 상향.
phase('Attack')
const MAX_ROUNDS = focus === 'order-path' ? 2 : 1
const allFindings = []
const couldNotBreak = []
const seenKeys = new Set()
let dry = 0
for (let round = 1; round <= MAX_ROUNDS && dry < 1; round++) {
  const seenBrief = allFindings.length
    ? `\n\nALREADY-FOUND (do NOT repeat these; hunt NEW/different defects):\n${allFindings.map((f) => `  - ${f.title} (${f.file_line})`).join('\n')}`
    : ''
  const thunks = selected.map((key) => () =>
    agent(`${COMMON}${seenBrief}\n\nYOUR LENS:\n${LENSES[key]}`,
      { label: `attack:${key}:r${round}`, phase: 'Attack', schema: FINDINGS_SCHEMA, effort: lensEffort(key) })
  )
  thunks.push(() =>
    agent(`${BLIND_COMMON}${seenBrief}\n\nYOUR LENS: BLIND HARDENING HUNTER — no intent, find the worst real defect.`,
      { label: `attack:blind:r${round}`, phase: 'Attack', schema: FINDINGS_SCHEMA })
  )
  const reports = (await parallel(thunks)).filter(Boolean)
  let fresh = 0
  for (const r of reports) {
    couldNotBreak.push({ lens: r.lens, note: r.could_not_break })
    for (const f of r.findings || []) {
      // dedup 키 = file:line + 제목(렌즈가 만든 id 는 라운드마다 달라질 수 있어 위치/제목으로).
      const k = `${(f.file_line || '').trim()}|${(f.title || '').trim().toLowerCase()}`
      if (seenKeys.has(k)) continue
      seenKeys.add(k)
      allFindings.push({ ...f, lens: r.lens })
      fresh++
    }
  }
  log(`Attack round ${round}/${MAX_ROUNDS}: +${fresh} new (total ${allFindings.length})`)
  if (fresh === 0) dry++
}

// ── Phase 2: Refute — order-path 는 finding당 N 독립 skeptic 다수결(오탐 차단 강화) ──
phase('Refute')
// 멀티보트는 *고위험(MAJOR+)* finding 에만(order-path). 그 외는 1 skeptic. NIT 는 아예 refute 스킵
// — NIT 양산이 ×votes·×rounds 로 곱해져 토큰이 폭발하던 것을 차단(2026-06-27 과설계 교정).
const SEV_ORDER = ['CRITICAL', 'MAJOR', 'MINOR', 'NIT']
const votesFor = (f) =>
  (focus === 'order-path' && (f.severity === 'CRITICAL' || f.severity === 'MAJOR')) ? 3 : 1
const refutePrompt = (f) =>
  `You are a SKEPTIC trying to REFUTE a reported defect. Read the actual code (cite file:line) and the repro,
then independently test whether it holds. Default to REFUTED if the repro is vague, the trigger cannot actually occur
(guarded upstream, unreachable in real operation), or the severity is inflated. Be honest if it IS real.

Files: ${files.join(', ')}

Reported finding [${f.id}] (lens: ${f.lens}, claimed ${f.severity}):
  title: ${f.title}
  where: ${f.file_line}
  claim: ${f.claim}
  concrete_repro: ${f.concrete_repro}
  why: ${f.why_it_matters}`

// finding 하나를 N 독립 skeptic 으로 심판 → 다수결. N=1 이면 기존과 동일.
async function adjudicate(f) {
  const ballots = (await parallel(
    Array.from({ length: votesFor(f) }, (_, i) => () =>
      agent(refutePrompt(f), { label: `refute:${f.id}:v${i + 1}`, phase: 'Refute', schema: VERDICT_SCHEMA }))
  )).filter(Boolean)
  if (!ballots.length) return null
  const real = ballots.filter((v) => v.is_real && v.adjusted_severity !== 'NOT_A_BUG')
  const isReal = real.length > ballots.length / 2 // 과반이 real 이어야 confirmed
  const severity = isReal
    ? real.map((v) => v.adjusted_severity).sort((a, b) => SEV_ORDER.indexOf(a) - SEV_ORDER.indexOf(b))[0]
    : 'NOT_A_BUG'
  const reason = `[${real.length}/${ballots.length} reviewers confirm] ` + (ballots[0].reason || '')
  return {
    finding: f,
    verdict: { id: f.id, is_real: isReal, repro_valid: real.some((v) => v.repro_valid), adjusted_severity: severity, reason },
  }
}

const toRefute = allFindings.filter((f) => f.severity !== 'NIT') // NIT 양산은 refute 안 함(토큰 절약)
log(`Refute: ${toRefute.length} of ${allFindings.length} findings (NIT ${allFindings.length - toRefute.length} skipped)`)
const verdicts = toRefute.length
  ? (await parallel(toRefute.map((f) => () => adjudicate(f)))).filter(Boolean)
  : []

const confirmed = verdicts
  .filter((v) => v.verdict && v.verdict.is_real && v.verdict.adjusted_severity !== 'NOT_A_BUG')
  .map((v) => ({ ...v.finding, severity: v.verdict.adjusted_severity, repro_valid: v.verdict.repro_valid, refuter_reason: v.verdict.reason }))
const refuted = verdicts
  .filter((v) => v.verdict && (!v.verdict.is_real || v.verdict.adjusted_severity === 'NOT_A_BUG'))
  .map((v) => ({ id: v.finding.id, title: v.finding.title, why_refuted: v.verdict.reason }))
log(`Refute: ${confirmed.length} confirmed, ${refuted.length} refuted of ${allFindings.length}`)

// ── Phase 3: Completeness critic (single, needs all confirmed) ──────────────
phase('Completeness')
const confirmedBrief = confirmed.length
  ? confirmed.map((f) => `  - [${f.severity}] ${f.title} (${f.file_line})`).join('\n')
  : '  (none confirmed)'
const completeness = await agent(
  `${COMMON}\n\nYOUR LENS: COMPLETENESS CRITIC. The attack phase ran these lenses: ${selected.join(', ')}. It confirmed:
${confirmedBrief}

Name what the review did NOT cover: dimensions not examined, claims asserted but not verified, files/functions read
shallowly or not at all, and the single highest residual risk that a future failure would most likely come from.`,
  { label: 'completeness', phase: 'Completeness', schema: COMPLETENESS_SCHEMA }
)

// Sort confirmed by severity for the caller.
const order = { CRITICAL: 0, MAJOR: 1, MINOR: 2, NIT: 3 }
confirmed.sort((a, b) => (order[a.severity] ?? 9) - (order[b.severity] ?? 9))

return {
  focus,
  lenses_run: selected,
  confirmed,
  refuted,
  could_not_break: couldNotBreak,
  completeness,
  note: 'Every confirmed finding MUST be ground-truthed by the main agent against real code before action (맹신 금지). '
    + 'Claude self-review = context-independent, NOT model-independent: for live order-path, prefer a cross-model '
    + '(Codex/ollama-narrow) pass on the highest-risk confirmed items when available (internal_review.md §3).',
}
