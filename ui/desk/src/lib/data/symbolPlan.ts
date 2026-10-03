/**
 * 종목 조건부 계획 — `ui.symbol_plan.v1`(`GET /api/v1/instrument/plan?market=&symbol=`, Rust `surface_http/symbol_plan.rs`).
 *
 * - 러너의 S04 규칙이 지금 무엇을·어디서 기다리는지, 그 자리의 근거(존·구조·조건부 빈도), 손절(현행 산식 값 그대로), 진입 사다리
 *   (활성 판본 · 사다리 판본 활성 시), 손익·무효화·만료·반대 근거. 문장은 서버의 코드 틀(LLM 없음), 숫자는 서버 값만.
 * - 화면은 문장을 그대로 보이고 코드는 사전(glossary)으로만 옮긴다 — 판정·점수·가격을 만들지 않는다. 없는 값은 서버 사유.
 * - Worker 캐시를 거치지 않는다(요청 때 계산 — 종합 전망과 같은 무거운 조회).
 */
import { has, list, numOrNull, obj, oneOf, opt, parseEnvelope, str, strOrNull, type Envelope, type Obj } from './guard';
import { requestJson, type Result } from './http';
import { HEAVY_REQUEST_TIMEOUT_MS } from './protocol';
import { decimalOrNull } from './runtime';
import { parseZone, type SrZone } from './zones';

export const SYMBOL_PLAN_SCHEMA = 'ui.symbol_plan.v1' as const;
export const PLAN_STATUSES = ['PLAN', 'NO_PLAN', 'NOT_READY'] as const;
export type PlanStatus = (typeof PLAN_STATUSES)[number];
export const PLAN_LEGS = ['STARTER', 'MAIN', 'LEG2', 'LEG3'] as const;
export type PlanLeg = (typeof PLAN_LEGS)[number];

export interface PlanLine {
  id: string;
  text: string;
}

/** 계획 존(서버 존 목록과 같은 모양) + 그 존에 붙은 시장구조 근거 이름. */
export interface PlanZone extends SrZone {
  structure_sources: string[];
}

export interface PlanEstimate {
  n: number | null;
  n_eff: number | null;
  rate: number | null;
  ci_lo: number | null;
  ci_hi: number | null;
  status: string | null;
}

export interface PlanEdgeItem {
  id: string;
  label: string;
  meaning: string | null;
  kind: string | null;
  side: string | null;
  condition: string | null;
  self: PlanEstimate | null;
  market: PlanEstimate | null;
  self_blank_reason: string | null;
  market_blank_reason: string | null;
  text: string;
}

export interface PlanCondition {
  code: string;
  expression: string | null;
  text: string | null;
  blank_reason: string | null;
}

export interface PlanRow {
  leg: PlanLeg;
  price: string | null;
  price_to: string | null;
  share: string;
  source: string | null;
  condition: string;
}

export interface PlanStarter {
  eligible_now: boolean | null;
  reason: string | null;
  band_bp: number | null;
  band_lo: string | null;
  band_basis: string | null;
}

export interface PlanLadder {
  active: boolean;
  version: string | null;
  tranche_policy: string | null;
  rows: PlanRow[];
  starter: PlanStarter | null;
  refusal: { code: string; text: string } | null;
  if_active: { version: string | null; tranche_policy: string | null; rows: PlanRow[]; starter: PlanStarter | null; refusal: { code: string; text: string } | null; text: string | null } | null;
  share_rule: string | null;
  text: string | null;
  blank_reason: string | null;
}

export interface PlanChartLine {
  key: string;
  role: string;
  price: string;
  label: string;
}

export interface PlanChartZone {
  key: string;
  role: string;
  label: string;
  zone_id: string | null;
  lo: string;
  hi: string;
  from: string | null;
}

export interface SymbolPlanData {
  market: 'KR' | 'US';
  symbol: string;
  name: string | null;
  rule: string | null;
  status: PlanStatus;
  status_reason: { code: string | null; reason: string | null } | null;
  basis: { last_trade_date: string | null; last_close: string | null; coordinates: string | null; fresh: boolean | null; evaluated_at: string | null } | null;
  package: { strategy_id: string | null; version: string | null; tranche_policy: string | null; plans_starter: boolean | null; ladder_version: string | null } | null;
  summary: PlanLine[];
  now: {
    scenario_state: string | null;
    runner: { status: string | null; tracked: boolean | null; candidate_id: string | null; state: string | null; entry_state: string | null; family: string | null; family_eligible: boolean | null; family_blank_reason: string | null; candidate_blank_reason: string | null };
    grade: { grade: string | null; starter_grade: string | null; playbook_score: number | null; axes_hit: string[]; axes_missing: { axis: string; why: string | null }[]; source_tags: string[]; blank_reason: string | null };
  } | null;
  wait: { trigger: string | null; arm_price: string | null; chase_limit: string | null; distance_bp: number | null; zone: PlanZone | null; zone_blank_reason: string | null; conditions: PlanCondition[]; nearest_resistance: PlanZone | null; text: string | null } | null;
  evidence: { items: PlanEdgeItem[]; rule: string | null; last_swing_break: { type: string; direction: string; level: string; at: string | null } | null; text: string | null } | null;
  stop: { price: string | null; source: string | null; floor: string | null; width_bp_from_trigger: number | null; width_bp_from_limit: number | null; max_width_bp: number | null; formula: string | null; zone: PlanZone | null; text: string | null; blank_reason: string | null } | null;
  ladder: PlanLadder | null;
  reward: { target: string | null; take_profit: { rung: string; r: number | null; fraction: number | null; price: string | null }[]; text: string | null; blank_reason: string | null } | null;
  invalidation: { kind: string; spec: string; price: string | null; evaluated_by_runner: boolean; text: string }[];
  expiry: { at: string | null; local: string | null; expired: boolean | null; text: string | null; blank_reason: string | null } | null;
  against: { code: string; text: string }[];
  chart: { lines: PlanChartLine[]; zones: PlanChartZone[] };
  gaps: { field: string; reason: string }[];
}

export type SymbolPlanEnvelope = Envelope<typeof SYMBOL_PLAN_SCHEMA, SymbolPlanData>;

const s = (o: Obj, k: string, p: string) => strOrNull(opt(o, k) ?? null, `${p}.${k}`);
const n = (o: Obj, k: string, p: string) => numOrNull(opt(o, k) ?? null, `${p}.${k}`);
const b = (o: Obj, k: string): boolean | null => {
  const v = opt(o, k);
  return typeof v === 'boolean' ? v : null;
};
const d = (o: Obj, k: string, p: string) => decimalOrNull(opt(o, k) ?? null, `${p}.${k}`);
const maybe = (value: unknown): Obj | null => (value !== null && typeof value === 'object' && !Array.isArray(value) ? (value as Obj) : null);
const strs = (value: unknown, path: string): string[] => (value === null || value === undefined ? [] : list(value, path, (v, p) => str(v, p)));

function zone(value: unknown, path: string): PlanZone | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return { ...parseZone(o, path), structure_sources: strs(opt(o, 'structure_sources'), `${path}.structure_sources`) };
}

function estimate(value: unknown, path: string): PlanEstimate | null {
  const o = maybe(value);
  if (!o) return null;
  return { n: n(o, 'n', path), n_eff: n(o, 'n_eff', path), rate: n(o, 'rate', path), ci_lo: n(o, 'ci_lo', path), ci_hi: n(o, 'ci_hi', path), status: s(o, 'status', path) };
}

function rows(value: unknown, path: string): PlanRow[] {
  return list(value ?? [], path, (v, p) => {
    const o = obj(v, p);
    return {
      leg: oneOf(has(o, 'leg', p), `${p}.leg`, PLAN_LEGS),
      price: d(o, 'price', p),
      price_to: d(o, 'price_to', p),
      share: str(has(o, 'share', p), `${p}.share`),
      source: s(o, 'source', p),
      condition: str(has(o, 'condition', p), `${p}.condition`),
    };
  });
}

function starter(value: unknown, path: string): PlanStarter | null {
  const o = maybe(value);
  if (!o) return null;
  return { eligible_now: b(o, 'eligible_now'), reason: s(o, 'reason', path), band_bp: n(o, 'band_bp', path), band_lo: d(o, 'band_lo', path), band_basis: s(o, 'band_basis', path) };
}

function refusal(value: unknown, path: string): { code: string; text: string } | null {
  const o = maybe(value);
  if (!o) return null;
  return { code: str(has(o, 'code', path), `${path}.code`), text: str(has(o, 'text', path), `${path}.text`) };
}

function ladder(value: unknown, path: string): PlanLadder | null {
  const o = maybe(value);
  if (!o) return null;
  const ia = maybe(opt(o, 'if_active'));
  const ip = `${path}.if_active`;
  return {
    active: b(o, 'active') === true,
    version: s(o, 'version', path),
    tranche_policy: s(o, 'tranche_policy', path),
    rows: rows(opt(o, 'rows'), `${path}.rows`),
    starter: starter(opt(o, 'starter'), `${path}.starter`),
    refusal: refusal(opt(o, 'refusal'), `${path}.refusal`),
    if_active: ia
      ? {
          version: s(ia, 'version', ip),
          tranche_policy: s(ia, 'tranche_policy', ip),
          rows: rows(opt(ia, 'rows'), `${ip}.rows`),
          starter: starter(opt(ia, 'starter'), `${ip}.starter`),
          refusal: refusal(opt(ia, 'refusal'), `${ip}.refusal`),
          text: s(ia, 'text', ip),
        }
      : null,
    share_rule: s(o, 'share_rule', path),
    text: s(o, 'text', path),
    blank_reason: s(o, 'blank_reason', path),
  };
}

export function parseSymbolPlanData(value: unknown, path: string): SymbolPlanData {
  const o = obj(value, path);
  const reason = maybe(opt(o, 'status_reason'));
  const basis = maybe(opt(o, 'basis'));
  const pkg = maybe(opt(o, 'package'));
  const now = maybe(opt(o, 'now'));
  const wait = maybe(opt(o, 'wait'));
  const ev = maybe(opt(o, 'evidence'));
  const stop = maybe(opt(o, 'stop'));
  const reward = maybe(opt(o, 'reward'));
  const expiry = maybe(opt(o, 'expiry'));
  const chart = obj(has(o, 'chart', path), `${path}.chart`);
  const np = `${path}.now`;
  const runner = now ? obj(has(now, 'runner', np), `${np}.runner`) : null;
  const grade = now ? obj(has(now, 'grade', np), `${np}.grade`) : null;
  const edge = ev ? maybe(opt(ev, 'edge')) : null;
  const structure = ev ? maybe(opt(ev, 'structure')) : null;
  const lastBreak = structure ? maybe(opt(structure, 'last_swing_break')) : null;
  const scen = now ? maybe(opt(now, 'scenario')) : null;
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    symbol: str(has(o, 'symbol', path), `${path}.symbol`),
    name: s(o, 'name', path),
    rule: s(o, 'rule', path),
    status: oneOf(has(o, 'status', path), `${path}.status`, PLAN_STATUSES),
    status_reason: reason ? { code: s(reason, 'code', path), reason: s(reason, 'reason', path) } : null,
    basis: basis
      ? { last_trade_date: s(basis, 'last_trade_date', path), last_close: d(basis, 'last_close', path), coordinates: s(basis, 'coordinates', path), fresh: b(basis, 'fresh'), evaluated_at: s(basis, 'evaluated_at', path) }
      : null,
    package: pkg
      ? { strategy_id: s(pkg, 'strategy_id', path), version: s(pkg, 'version', path), tranche_policy: s(pkg, 'tranche_policy', path), plans_starter: b(pkg, 'plans_starter'), ladder_version: s(pkg, 'ladder_version', path) }
      : null,
    summary: list(has(o, 'summary', path), `${path}.summary`, (v, p) => {
      const x = obj(v, p);
      return { id: str(has(x, 'id', p), `${p}.id`), text: str(has(x, 'text', p), `${p}.text`) };
    }),
    now:
      now && runner && grade
        ? {
            scenario_state: scen ? s(scen, 'state', np) : null,
            runner: {
              status: s(runner, 'status', np),
              tracked: b(runner, 'tracked'),
              candidate_id: s(runner, 'candidate_id', np),
              state: s(runner, 'state', np),
              entry_state: s(runner, 'entry_state', np),
              family: s(runner, 'family', np),
              family_eligible: b(runner, 'family_eligible'),
              family_blank_reason: s(runner, 'family_blank_reason', np),
              candidate_blank_reason: s(runner, 'candidate_blank_reason', np),
            },
            grade: {
              grade: s(grade, 'grade', np),
              starter_grade: s(grade, 'starter_grade', np),
              playbook_score: n(grade, 'playbook_score', np),
              axes_hit: strs(opt(grade, 'axes_hit'), `${np}.grade.axes_hit`),
              axes_missing: list(opt(grade, 'axes_missing') ?? [], `${np}.grade.axes_missing`, (v, p) => {
                const x = obj(v, p);
                return { axis: str(has(x, 'axis', p), `${p}.axis`), why: s(x, 'why', p) };
              }),
              source_tags: strs(opt(grade, 'source_tags'), `${np}.grade.source_tags`),
              blank_reason: s(grade, 'blank_reason', np),
            },
          }
        : null,
    wait: wait
      ? {
          trigger: d(wait, 'trigger', path),
          arm_price: d(wait, 'arm_price', path),
          chase_limit: d(wait, 'chase_limit', path),
          distance_bp: n(wait, 'distance_bp', path),
          zone: zone(opt(wait, 'zone'), `${path}.wait.zone`),
          zone_blank_reason: s(wait, 'zone_blank_reason', path),
          conditions: list(opt(wait, 'conditions') ?? [], `${path}.wait.conditions`, (v, p) => {
            const x = obj(v, p);
            return { code: str(has(x, 'code', p), `${p}.code`), expression: s(x, 'expression', p), text: s(x, 'text', p), blank_reason: s(x, 'blank_reason', p) };
          }),
          nearest_resistance: zone(opt(wait, 'nearest_resistance'), `${path}.wait.nearest_resistance`),
          text: s(wait, 'text', path),
        }
      : null,
    evidence: ev
      ? {
          items: edge
            ? list(opt(edge, 'items') ?? [], `${path}.evidence.edge.items`, (v, p) => {
                const x = obj(v, p);
                return {
                  id: str(has(x, 'id', p), `${p}.id`),
                  label: s(x, 'label', p) ?? '',
                  meaning: s(x, 'meaning', p),
                  kind: s(x, 'kind', p),
                  side: s(x, 'side', p),
                  condition: s(x, 'condition', p),
                  self: estimate(opt(x, 'self'), `${p}.self`),
                  market: estimate(opt(x, 'market'), `${p}.market`),
                  self_blank_reason: s(x, 'self_blank_reason', p),
                  market_blank_reason: s(x, 'market_blank_reason', p),
                  text: str(has(x, 'text', p), `${p}.text`),
                };
              })
            : [],
          rule: edge ? s(edge, 'rule', path) : null,
          last_swing_break: lastBreak
            ? { type: str(has(lastBreak, 'type', path), `${path}.type`), direction: str(has(lastBreak, 'direction', path), `${path}.direction`), level: str(has(lastBreak, 'level', path), `${path}.level`), at: s(lastBreak, 'at', path) }
            : null,
          text: s(ev, 'text', path),
        }
      : null,
    stop: stop
      ? {
          price: d(stop, 'price', path),
          source: s(stop, 'source', path),
          floor: d(stop, 'floor', path),
          width_bp_from_trigger: n(stop, 'width_bp_from_trigger', path),
          width_bp_from_limit: n(stop, 'width_bp_from_limit', path),
          max_width_bp: n(stop, 'max_width_bp', path),
          formula: s(stop, 'formula', path),
          zone: zone(opt(stop, 'zone'), `${path}.stop.zone`),
          text: s(stop, 'text', path),
          blank_reason: s(stop, 'blank_reason', path),
        }
      : null,
    ladder: ladder(opt(o, 'ladder'), `${path}.ladder`),
    reward: reward
      ? {
          target: d(reward, 'target', path),
          take_profit: list(opt(reward, 'take_profit') ?? [], `${path}.reward.take_profit`, (v, p) => {
            const x = obj(v, p);
            return { rung: str(has(x, 'rung', p), `${p}.rung`), r: n(x, 'r', p), fraction: n(x, 'fraction', p), price: d(x, 'price', p) };
          }),
          text: s(reward, 'text', path),
          blank_reason: s(reward, 'blank_reason', path),
        }
      : null,
    invalidation: list(opt(o, 'invalidation') ?? [], `${path}.invalidation`, (v, p) => {
      const x = obj(v, p);
      return { kind: str(has(x, 'kind', p), `${p}.kind`), spec: str(has(x, 'spec', p), `${p}.spec`), price: d(x, 'price', p), evaluated_by_runner: b(x, 'evaluated_by_runner') === true, text: str(has(x, 'text', p), `${p}.text`) };
    }),
    expiry: expiry ? { at: s(expiry, 'at', path), local: s(expiry, 'local', path), expired: b(expiry, 'expired'), text: s(expiry, 'text', path), blank_reason: s(expiry, 'blank_reason', path) } : null,
    against: list(opt(o, 'against') ?? [], `${path}.against`, (v, p) => {
      const x = obj(v, p);
      return { code: str(has(x, 'code', p), `${p}.code`), text: str(has(x, 'text', p), `${p}.text`) };
    }),
    chart: {
      lines: list(opt(chart, 'lines') ?? [], `${path}.chart.lines`, (v, p) => {
        const x = obj(v, p);
        return { key: str(has(x, 'key', p), `${p}.key`), role: str(has(x, 'role', p), `${p}.role`), price: str(has(x, 'price', p), `${p}.price`), label: str(has(x, 'label', p), `${p}.label`) };
      }),
      zones: list(opt(chart, 'zones') ?? [], `${path}.chart.zones`, (v, p) => {
        const x = obj(v, p);
        return {
          key: str(has(x, 'key', p), `${p}.key`),
          role: str(has(x, 'role', p), `${p}.role`),
          label: str(has(x, 'label', p), `${p}.label`),
          zone_id: s(x, 'zone_id', p),
          lo: str(has(x, 'lo', p), `${p}.lo`),
          hi: str(has(x, 'hi', p), `${p}.hi`),
          from: s(x, 'from', p),
        };
      }),
    },
    gaps: list(opt(o, 'gaps') ?? [], `${path}.gaps`, (v, p) => {
      const x = obj(v, p);
      return { field: str(has(x, 'field', p), `${p}.field`), reason: str(has(x, 'reason', p), `${p}.reason`) };
    }),
  };
}

export function parseSymbolPlan(raw: unknown): SymbolPlanEnvelope {
  return parseEnvelope(raw, SYMBOL_PLAN_SCHEMA, parseSymbolPlanData);
}

export type { RequestError } from './http';

export function symbolPlanPath(m: 'KR' | 'US', symbol: string): string {
  return `/api/v1/instrument/plan?market=${m}&symbol=${encodeURIComponent(symbol)}`;
}

/** 계획 한 번(lake 일봉은 종합 전망과 같은 캐시 — 같은 세대면 수십 ms). */
export function fetchSymbolPlan(m: 'KR' | 'US', symbol: string): Promise<Result<SymbolPlanEnvelope>> {
  return requestJson(symbolPlanPath(m, symbol), { method: 'GET' }, parseSymbolPlan, { timeoutMs: HEAVY_REQUEST_TIMEOUT_MS });
}
