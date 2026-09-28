/**
 * plan/UI.md §19.2 종목 종합 전망 — `ui.instrument_outlook.v1` 타입·가드와 요청 함수.
 *
 * - 사실은 전부 서버가 러너와 같은 함수·같은 lake 완료 일봉으로 만든다(패턴 · S04 시나리오 · 모아가기/꿀종목 · 지평 점수).
 *   세 결론(패턴 · 관점 비교 · 모아가기 편입 자격)은 서버의 판본 있는 규칙표(`rules`) 결과 코드다 — 화면은 판정하지 않고
 *   코드를 사전(glossary)으로 옮긴다.
 * - AI 요약(`summary`)은 로컬 LLM 해설(authority EXPLANATION_ONLY) — 문장마다 근거 사실 id 가 달려 있다. 없으면 없음과 사유.
 * - 쓰기는 `POST /api/v1/instrument/outlook/summary {market, symbol}` 하나(요약 요청 한 행 — 매매 명령 아님). 서버가 GET 으로
 *   준 토큰(`X-Desk-Token`)이 필요하다.
 * - Worker 캐시를 거치지 않는다(요약 진행은 캐시 대상이 아니다).
 */
import { parseScenarioRequest, type ScenarioRequestEnvelope } from './candidateDetail';
import {
  ContractError,
  has,
  intOrNull,
  list,
  numOrNull,
  obj,
  oneOf,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  type Envelope,
  type Obj,
} from './guard';

export const OUTLOOK_SCHEMA = 'ui.instrument_outlook.v1' as const;
export const OUTLOOK_STATUSES = ['READY', 'PARTIAL', 'NOT_READY'] as const;
export const SUMMARY_STATUSES = ['NONE', 'QUEUED', 'RUNNING', 'READY', 'FAILED', 'LLM_UNAVAILABLE', 'UNAVAILABLE'] as const;
export type SummaryStatus = (typeof SUMMARY_STATUSES)[number];

export interface OutlookFact {
  id: string;
  group: string;
  text: string;
  as_of: string | null;
  source: string | null;
}

export interface HorizonCompare {
  rule: string | null;
  code: string;
  reason_code: string | null;
  favored: string | null;
  top: string | null;
  second: string | null;
  lead: number | null;
  lead_min: number | null;
  reason: string | null;
}

export interface Conclusions {
  pattern: { code: string; tags: string[]; detector: string | null };
  scenario: { s04: { status: string | null; code: string | null; state: string | null }; acc: { code: string } };
  horizon: HorizonCompare | null;
  hidden_gem: { code: string; grade: string | null; chart: string | null; met: number | null };
}

export interface Verdict3 {
  key: string;
  verdict: string;
  rule: string | null;
  values: Record<string, string | number | null>;
}

export interface GemCondition {
  no: number | null;
  key: string;
  label: string;
  verdict: string;
  notes: string[];
}

export interface HorizonScore {
  horizon: string;
  status: string;
  score: number | null;
  grade: string | null;
  coverage: number | null;
  missing_evidence: string[];
}

export interface SummarySentence {
  text: string;
  fact_ids: string[];
}

export interface SummaryParagraph {
  topic: string;
  label: string;
  sentences: SummarySentence[];
}

export interface OutlookSummary {
  status: SummaryStatus;
  facts_digest: string;
  paragraphs: SummaryParagraph[];
  caveats: string | null;
  model: string | null;
  generated_at: string | null;
  elapsed_ms: number | null;
  blank_reason: string | null;
  request_state: string | null;
  worker_silent: boolean | null;
  worker_reason: string | null;
}

export interface OutlookData {
  market: 'KR' | 'US';
  symbol: string;
  name: string | null;
  status: (typeof OUTLOOK_STATUSES)[number];
  status_reason: { code: string | null; reason: string | null } | null;
  basis: {
    d1_count: number | null;
    last_trade_date: string | null;
    last_close: string | null;
    expected_session: string | null;
    fresh: boolean | null;
    stale_reason: string | null;
    benchmark: string | null;
    decision_date: string | null;
    evaluated_at: string | null;
  } | null;
  conclusions: Conclusions;
  pattern: {
    trend: { evaluated: boolean; verdict: string; items: Verdict3[]; blank_reason: string | null } | null;
    box: { verdict: string; reason: string | null; rule: string | null } | null;
    week52: { high: string | null; low: string | null; close: string | null; position_pct: number | null; blank_reason: string | null } | null;
  } | null;
  s04: ScenarioRequestEnvelope['data'] | null;
  acc: {
    gate: { benchmark: string | null; verdict: string | null; close: string | null; sma50: string | null; sma200: string | null; as_of: string | null; blank_reason: string | null } | null;
    conditions: GemCondition[];
    grade: string | null;
    gem_blank_reason: string | null;
    snapshot_as_of: string | null;
    eligibility: { verdict: string; parts: { part: string; label: string; verdict: string }[]; note: string | null } | null;
    tranche_text: string | null;
    package_state: string | null;
  } | null;
  horizons: {
    scores: HorizonScore[];
    pit_cutoff: string | null;
    age_hours: number | null;
    stale: boolean | null;
    analysis_basis: string | null;
    compare: HorizonCompare | null;
    blank_reason: string | null;
  };
  rules: Readonly<Record<string, unknown>> | null;
  facts: OutlookFact[];
  facts_digest: string;
  summary: OutlookSummary;
  csrf_token: string | null;
  answer: string | null;
}

export type OutlookEnvelope = Envelope<typeof OUTLOOK_SCHEMA, OutlookData>;

const s = (o: Obj, k: string, p: string) => strOrNull(opt(o, k) ?? null, `${p}.${k}`);
const n = (o: Obj, k: string, p: string) => numOrNull(opt(o, k) ?? null, `${p}.${k}`);
const b = (o: Obj, k: string): boolean | null => {
  const v = opt(o, k);
  return typeof v === 'boolean' ? v : null;
};
const strs = (value: unknown, path: string): string[] => (value === null || value === undefined ? [] : list(value, path, (v, p) => str(v, p)));
const maybe = (value: unknown): Obj | null => (value !== null && typeof value === 'object' && !Array.isArray(value) ? (value as Obj) : null);

function compare(value: unknown, path: string): HorizonCompare | null {
  const o = maybe(value);
  if (!o) return null;
  return {
    rule: s(o, 'rule', path),
    code: str(has(o, 'code', path), `${path}.code`),
    reason_code: s(o, 'reason_code', path),
    favored: s(o, 'favored', path),
    top: s(o, 'top', path),
    second: s(o, 'second', path),
    lead: n(o, 'lead', path),
    lead_min: n(o, 'lead_min', path),
    reason: s(o, 'reason', path),
  };
}

function values(value: unknown): Record<string, string | number | null> {
  const o = maybe(value);
  const out: Record<string, string | number | null> = {};
  if (!o) return out;
  for (const [k, v] of Object.entries(o)) {
    if (v === null || typeof v === 'string' || typeof v === 'number') out[k] = v;
  }
  return out;
}

function summary(value: unknown, path: string): OutlookSummary {
  const o = obj(value, path);
  const request = maybe(opt(o, 'request'));
  const worker = maybe(opt(o, 'worker'));
  return {
    status: oneOf(has(o, 'status', path), `${path}.status`, SUMMARY_STATUSES),
    facts_digest: str(has(o, 'facts_digest', path), `${path}.facts_digest`),
    paragraphs: list(opt(o, 'paragraphs') ?? [], `${path}.paragraphs`, (p, pp) => {
      const po = obj(p, pp);
      return {
        topic: str(has(po, 'topic', pp), `${pp}.topic`),
        label: s(po, 'label', pp) ?? str(has(po, 'topic', pp), `${pp}.topic`),
        sentences: list(has(po, 'sentences', pp), `${pp}.sentences`, (x, xp) => {
          const xo = obj(x, xp);
          return { text: str(has(xo, 'text', xp), `${xp}.text`), fact_ids: strs(has(xo, 'fact_ids', xp), `${xp}.fact_ids`) };
        }),
      };
    }),
    caveats: s(o, 'caveats', path),
    model: s(o, 'model', path),
    generated_at: s(o, 'generated_at', path),
    elapsed_ms: n(o, 'elapsed_ms', path),
    blank_reason: s(o, 'blank_reason', path),
    request_state: request ? s(request, 'state', `${path}.request`) : null,
    worker_silent: worker ? b(worker, 'silent') : null,
    worker_reason: worker ? s(worker, 'blank_reason', `${path}.worker`) : null,
  };
}

export function parseOutlookData(value: unknown, path: string): OutlookData {
  const o = obj(value, path);
  const co = obj(has(o, 'conclusions', path), `${path}.conclusions`);
  const cp = `${path}.conclusions`;
  const po = obj(has(co, 'pattern', cp), `${cp}.pattern`);
  const so = obj(has(co, 'scenario', cp), `${cp}.scenario`);
  const s04c = maybe(opt(so, 's04')) ?? {};
  const accc = maybe(opt(so, 'acc')) ?? {};
  const go = obj(has(co, 'hidden_gem', cp), `${cp}.hidden_gem`);
  const basis = maybe(opt(o, 'basis'));
  const pattern = maybe(opt(o, 'pattern'));
  const acc = maybe(opt(o, 'acc'));
  const ho = obj(has(o, 'horizons', path), `${path}.horizons`);
  const hp = `${path}.horizons`;
  const reason = maybe(opt(o, 'status_reason'));
  const trend = pattern ? maybe(opt(pattern, 'trend_template')) : null;
  const box = pattern ? maybe(opt(pattern, 'box')) : null;
  const w52 = pattern ? maybe(opt(pattern, 'week52')) : null;
  const gem = acc ? maybe(opt(acc, 'hidden_gem')) : null;
  const gate = acc ? maybe(opt(acc, 'market_gate')) : null;
  const elig = acc ? maybe(opt(acc, 'eligibility')) : null;
  const s04raw = opt(o, 's04');
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    symbol: str(has(o, 'symbol', path), `${path}.symbol`),
    name: s(o, 'name', path),
    status: oneOf(has(o, 'status', path), `${path}.status`, OUTLOOK_STATUSES),
    status_reason: reason ? { code: s(reason, 'code', path), reason: s(reason, 'reason', path) } : null,
    basis: basis
      ? {
          d1_count: intOrNull(opt(basis, 'd1_count') ?? null, `${path}.basis.d1_count`),
          last_trade_date: s(basis, 'last_trade_date', path),
          last_close: s(basis, 'last_close', path),
          expected_session: s(basis, 'expected_session', path),
          fresh: b(basis, 'fresh'),
          stale_reason: s(basis, 'stale_reason', path),
          benchmark: s(basis, 'benchmark', path),
          decision_date: s(basis, 'decision_date', path),
          evaluated_at: s(basis, 'evaluated_at', path),
        }
      : null,
    conclusions: {
      pattern: { code: str(has(po, 'code', cp), `${cp}.pattern.code`), tags: strs(opt(po, 'tags'), `${cp}.pattern.tags`), detector: s(po, 'detector', cp) },
      scenario: {
        s04: { status: s(s04c, 'status', cp), code: s(s04c, 'code', cp), state: s(s04c, 'state', cp) },
        acc: { code: s(accc, 'code', cp) ?? 'UNKNOWN' },
      },
      horizon: compare(opt(co, 'horizon'), `${cp}.horizon`),
      hidden_gem: { code: str(has(go, 'code', cp), `${cp}.hidden_gem.code`), grade: s(go, 'grade', cp), chart: s(go, 'chart', cp), met: n(go, 'met', cp) },
    },
    pattern: pattern
      ? {
          trend: trend
            ? {
                evaluated: b(trend, 'evaluated') === true,
                verdict: s(trend, 'verdict', path) ?? 'UNKNOWN',
                items: list(opt(trend, 'items') ?? [], `${path}.pattern.trend_template.items`, (x, xp) => {
                  const xo = obj(x, xp);
                  return { key: str(has(xo, 'key', xp), `${xp}.key`), verdict: str(has(xo, 'verdict', xp), `${xp}.verdict`), rule: s(xo, 'rule', xp), values: values(opt(xo, 'values')) };
                }),
                blank_reason: s(trend, 'blank_reason', path),
              }
            : null,
          box: box ? { verdict: s(box, 'verdict', path) ?? 'UNKNOWN', reason: s(box, 'reason', path), rule: s(box, 'rule', path) } : null,
          week52: w52
            ? { high: s(w52, 'high', path), low: s(w52, 'low', path), close: s(w52, 'close', path), position_pct: n(w52, 'position_pct', path), blank_reason: s(w52, 'blank_reason', path) }
            : null,
        }
      : null,
    s04: s04raw === null || s04raw === undefined ? null : parseScenarioRequest(s04raw, `${path}.s04`),
    acc: acc
      ? {
          gate: gate
            ? { benchmark: s(gate, 'benchmark', path), verdict: s(gate, 'verdict', path), close: s(gate, 'close', path), sma50: s(gate, 'sma50', path), sma200: s(gate, 'sma200', path), as_of: s(gate, 'as_of', path), blank_reason: s(gate, 'blank_reason', path) }
            : null,
          conditions: gem
            ? list(opt(gem, 'conditions') ?? [], `${path}.acc.hidden_gem.conditions`, (x, xp) => {
                const xo = obj(x, xp);
                return { no: n(xo, 'no', xp), key: str(has(xo, 'key', xp), `${xp}.key`), label: s(xo, 'label', xp) ?? '', verdict: str(has(xo, 'verdict', xp), `${xp}.verdict`), notes: strs(opt(xo, 'notes'), `${xp}.notes`) };
              })
            : [],
          grade: gem ? s(gem, 'grade', path) : null,
          gem_blank_reason: gem ? s(gem, 'blank_reason', path) : null,
          snapshot_as_of: gem && maybe(opt(gem, 'snapshot')) ? s(maybe(opt(gem, 'snapshot')) as Obj, 'as_of_date', path) : null,
          eligibility: elig
            ? {
                verdict: s(elig, 'verdict', path) ?? 'UNKNOWN',
                parts: list(opt(elig, 'parts') ?? [], `${path}.acc.eligibility.parts`, (x, xp) => {
                  const xo = obj(x, xp);
                  return { part: str(has(xo, 'part', xp), `${xp}.part`), label: s(xo, 'label', xp) ?? '', verdict: str(has(xo, 'verdict', xp), `${xp}.verdict`) };
                }),
                note: s(elig, 'note', path),
              }
            : null,
          tranche_text: maybe(opt(acc, 'tranche_rule')) ? s(maybe(opt(acc, 'tranche_rule')) as Obj, 'text', path) : null,
          package_state: maybe(opt(acc, 'package')) ? s(maybe(opt(acc, 'package')) as Obj, 'runtime_state', path) : null,
        }
      : null,
    horizons: {
      scores: list(opt(ho, 'scores') ?? [], `${hp}.scores`, (x, xp) => {
        const xo = obj(x, xp);
        return {
          horizon: str(has(xo, 'horizon', xp), `${xp}.horizon`),
          status: str(has(xo, 'status', xp), `${xp}.status`),
          score: n(xo, 'score', xp),
          grade: s(xo, 'grade', xp),
          coverage: n(xo, 'coverage', xp),
          missing_evidence: strs(opt(xo, 'missing_evidence'), `${xp}.missing_evidence`),
        };
      }),
      pit_cutoff: s(ho, 'pit_cutoff', hp),
      age_hours: n(ho, 'age_hours', hp),
      stale: b(ho, 'stale'),
      analysis_basis: s(ho, 'analysis_basis', hp),
      compare: compare(opt(ho, 'compare'), `${hp}.compare`),
      blank_reason: s(ho, 'blank_reason', hp),
    },
    rules: maybe(opt(o, 'rules')),
    facts: list(has(o, 'facts', path), `${path}.facts`, (x, xp) => {
      const xo = obj(x, xp);
      return { id: str(has(xo, 'id', xp), `${xp}.id`), group: s(xo, 'group', xp) ?? '', text: str(has(xo, 'text', xp), `${xp}.text`), as_of: s(xo, 'as_of', xp), source: s(xo, 'source', xp) };
    }),
    facts_digest: str(has(o, 'facts_digest', path), `${path}.facts_digest`),
    summary: summary(has(o, 'summary', path), `${path}.summary`),
    csrf_token: s(o, 'csrf_token', path),
    answer: s(o, 'answer', path),
  };
}

export function parseOutlook(raw: unknown): OutlookEnvelope {
  return parseEnvelope(raw, OUTLOOK_SCHEMA, parseOutlookData);
}

// ─────────────────────────────── 요청 ───────────────────────────────

export interface RequestError {
  status: number;
  code: string;
  message: string;
}

export type Result<T> = { ok: true; value: T; status: number } | { ok: false; error: RequestError };

async function readError(res: Response): Promise<RequestError> {
  try {
    const body = obj(await res.json(), '$') as Obj;
    return { status: res.status, code: String(body.error_code ?? res.status), message: String(body.error ?? res.statusText) };
  } catch {
    return { status: res.status, code: String(res.status), message: res.statusText || '응답 본문 없음' };
  }
}

async function call(url: string, init: RequestInit, timeoutMs: number): Promise<Result<OutlookEnvelope>> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), timeoutMs);
  try {
    const res = await fetch(url, { ...init, signal: ctrl.signal, cache: 'no-store', credentials: 'same-origin' });
    if (!res.ok) return { ok: false, error: await readError(res) };
    return { ok: true, value: parseOutlook(await res.json()), status: res.status };
  } catch (e) {
    const message = e instanceof Error ? e.message : String(e);
    const code = ctrl.signal.aborted ? 'TIMEOUT' : e instanceof ContractError ? 'CONTRACT' : 'NETWORK';
    return { ok: false, error: { status: 0, code, message } };
  } finally {
    clearTimeout(timer);
  }
}

export function outlookPath(m: 'KR' | 'US', symbol: string): string {
  return `/api/v1/instrument/outlook?market=${m}&symbol=${encodeURIComponent(symbol)}`;
}

/** 전망 한 번(첫 요청은 lake 일봉을 읽어 0.5~1초, 같은 세대면 수십 ms). */
export function fetchOutlook(m: 'KR' | 'US', symbol: string): Promise<Result<OutlookEnvelope>> {
  return call(outlookPath(m, symbol), { method: 'GET' }, 20_000);
}

/** 이 사실 묶음의 AI 요약을 요청한다(같은 묶음이 이미 있거나 진행 중이면 서버가 합친다). */
export function postOutlookSummary(token: string, m: 'KR' | 'US', symbol: string): Promise<Result<OutlookEnvelope>> {
  return call(
    '/api/v1/instrument/outlook/summary',
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Desk-Token': token },
      body: JSON.stringify({ market: m, symbol }),
    },
    20_000,
  );
}
