/**
 * `ui.rs_rotation.v1`(plan/UI.md §21.3 A·C) — 부모 대비 상대 추세(ratio)·추세 변화(momentum) 일별 시계열의 가드.
 *
 * 서버가 모든 값을 낸다: 상대 추세·추세 변화·사분면 코드·상대선·묶음 지수·k(뒤쪽 252세션)·빈 구간. 화면은
 * 이 배열을 고르고 그릴 뿐 나누거나 평균내지 않는다. 묶음 가중치는 지금 시총(FIXED_ASOF_CAP) — `scan_input: false`
 * 를 그대로 들고 다닌다(표시 전용).
 */
import { ATLAS_MARKETS, ATLAS_SCHEMA, type AtlasMarket } from './atlas';
import { arr, boolOrNull, date, dateOrNull, fail, has, intOrNull, list, numOrNull, obj, oneOf, oneOfOrNull, opt, parseEnvelope, str, strOrNull, timeOrNull, type Envelope } from './guard';

export const ROTATION_PATH = '/api/v1/atlas/rotation';
export const QUADRANTS = ['LEAD', 'WEAK', 'LAG', 'IMPR'] as const;
export type Quadrant = (typeof QUADRANTS)[number];
export type ParentKind = 'MARKET' | 'SECTOR' | 'FIELD';

export interface RotationRequest {
  market: AtlasMarket;
  parent: { kind: 'MARKET' } | { kind: 'SECTOR' | 'FIELD'; id: string };
  days?: number;
  limit?: number;
}

export function rotationPath(req: RotationRequest): string {
  const q = new URLSearchParams({ market: req.market, parent: req.parent.kind === 'MARKET' ? 'MARKET' : `${req.parent.kind}:${req.parent.id}` });
  if (req.days !== undefined) q.set('days', String(req.days));
  if (req.limit !== undefined) q.set('limit', String(req.limit));
  return `${ROTATION_PATH}?${q.toString()}`;
}

export interface RotationWindow {
  window: number;
  return_pct: number | null;
  vs_parent_pct: number | null;
  blank_reason: string | null;
}

export interface RotationGap {
  from: string;
  to: string;
  restarted: boolean;
}

export interface RotationChild {
  kind: 'SECTOR' | 'FIELD' | 'INSTRUMENT';
  id: string;
  code: string | null;
  name: string;
  mcap: number | null;
  share_of_parent_bp: number | null;
  share_blank_reason: string | null;
  /** 묶음 지수(첫날 100) — 종목은 null. */
  level: (number | null)[] | null;
  /** 상대선 L_c/L_p(첫날 100). */
  rel: (number | null)[];
  ratio: (number | null)[];
  momentum: (number | null)[];
  quadrant: (Quadrant | null)[];
  gaps: RotationGap[];
  windows: RotationWindow[];
  blank_reason: string | null;
}

export interface RotationData {
  market: AtlasMarket;
  parent: { kind: ParentKind; id: string; name: string };
  status: 'READY' | 'NOT_READY';
  blank_reason: string | null;
  as_of: string | null;
  computed_at: string | null;
  benchmark: { instrument_id: string | null; name: string | null } | null;
  weight_basis: { source: string | null; as_of: string | null; rule: string; use: string; scan_input: boolean; note: string | null } | null;
  params: { ema_fast: number; ema_slow: number; momentum_lag: number; tail_max: number; published: number; warmup: number; gap_restart_after: number; k_basis: string; k_window: number; k_min_sessions: number; min_members: number; days: number };
  rule: string;
  axis: string[];
  k: (number | null)[];
  parent_level: (number | null)[];
  children: RotationChild[];
  share_coverage: { known: number; count: number } | null;
  truncated: boolean;
}

export type RotationEnvelope = Envelope<'ui.rs_rotation.v1', RotationData>;

const count = (v: unknown, p: string): number => {
  const n = intOrNull(v, p);
  if (n === null) fail(p, '0 이상 정수', v);
  return n;
};

/** 축과 같은 길이의 null 허용 숫자 배열. */
function series(v: unknown, p: string, len: number): (number | null)[] {
  const a = arr(v, p);
  if (a.length !== len) fail(p, `${len}칸(축 길이)`, `${a.length}칸`);
  return a.map((x, i) => numOrNull(x, `${p}[${i}]`));
}

function parseRotationData(raw: unknown, p: string): RotationData {
  const o = obj(raw, p);
  const axis = list(has(o, 'axis', p), `${p}.axis`, date);
  for (let i = 1; i < axis.length; i++) if (axis[i] <= axis[i - 1]) fail(`${p}.axis[${i}]`, '오래된 순 서로 다른 날짜', axis[i]);
  const len = axis.length;
  const pr = obj(has(o, 'params', p), `${p}.params`);
  const pp = `${p}.params`;
  const params = {
    ema_fast: count(has(pr, 'ema_fast', pp), `${pp}.ema_fast`),
    ema_slow: count(has(pr, 'ema_slow', pp), `${pp}.ema_slow`),
    momentum_lag: count(has(pr, 'momentum_lag', pp), `${pp}.momentum_lag`),
    tail_max: count(has(pr, 'tail_max', pp), `${pp}.tail_max`),
    published: count(has(pr, 'published', pp), `${pp}.published`),
    warmup: count(has(pr, 'warmup', pp), `${pp}.warmup`),
    gap_restart_after: count(has(pr, 'gap_restart_after', pp), `${pp}.gap_restart_after`),
    k_basis: str(has(pr, 'k_basis', pp), `${pp}.k_basis`),
    k_window: count(has(pr, 'k_window', pp), `${pp}.k_window`),
    k_min_sessions: count(has(pr, 'k_min_sessions', pp), `${pp}.k_min_sessions`),
    min_members: count(has(pr, 'min_members', pp), `${pp}.min_members`),
    days: count(has(pr, 'days', pp), `${pp}.days`),
  };
  if (params.days !== len) fail(`${pp}.days`, `축 길이 ${len}`, params.days);
  const par = obj(has(o, 'parent', p), `${p}.parent`);
  const wb = has(o, 'weight_basis', p);
  const bench = has(o, 'benchmark', p);
  const cov = has(o, 'share_coverage', p);
  const children = list(has(o, 'children', p), `${p}.children`, (v, q): RotationChild => {
    const c = obj(v, q);
    const level = has(c, 'level', q);
    const quadrant = arr(has(c, 'quadrant', q), `${q}.quadrant`);
    if (quadrant.length !== len) fail(`${q}.quadrant`, `${len}칸(축 길이)`, `${quadrant.length}칸`);
    const share = intOrNull(has(c, 'share_of_parent_bp', q), `${q}.share_of_parent_bp`);
    if (share !== null && share > 10_000) fail(`${q}.share_of_parent_bp`, '0..10000', share);
    return {
      kind: oneOf(has(c, 'kind', q), `${q}.kind`, ['SECTOR', 'FIELD', 'INSTRUMENT'] as const),
      id: str(has(c, 'id', q), `${q}.id`),
      code: strOrNull(has(c, 'code', q), `${q}.code`),
      name: str(has(c, 'name', q), `${q}.name`),
      mcap: numOrNull(has(c, 'mcap', q), `${q}.mcap`),
      share_of_parent_bp: share,
      share_blank_reason: strOrNull(has(c, 'share_blank_reason', q), `${q}.share_blank_reason`),
      level: level === null ? null : series(level, `${q}.level`, len),
      rel: series(has(c, 'rel', q), `${q}.rel`, len),
      ratio: series(has(c, 'ratio', q), `${q}.ratio`, len),
      momentum: series(has(c, 'momentum', q), `${q}.momentum`, len),
      quadrant: quadrant.map((x, i) => oneOfOrNull(x, `${q}.quadrant[${i}]`, QUADRANTS)),
      gaps: list(has(c, 'gaps', q), `${q}.gaps`, (g, r) => {
        const x = obj(g, r);
        const restarted = boolOrNull(has(x, 'restarted', r), `${r}.restarted`);
        if (restarted === null) fail(`${r}.restarted`, '불리언', null);
        return { from: date(has(x, 'from', r), `${r}.from`), to: date(has(x, 'to', r), `${r}.to`), restarted };
      }),
      windows: list(has(c, 'windows', q), `${q}.windows`, (w, r) => {
        const x = obj(w, r);
        return {
          window: count(has(x, 'window', r), `${r}.window`),
          return_pct: numOrNull(has(x, 'return_pct', r), `${r}.return_pct`),
          vs_parent_pct: numOrNull(has(x, 'vs_parent_pct', r), `${r}.vs_parent_pct`),
          blank_reason: strOrNull(has(x, 'blank_reason', r), `${r}.blank_reason`),
        };
      }),
      blank_reason: strOrNull(has(c, 'blank_reason', q), `${q}.blank_reason`),
    };
  });
  return {
    market: oneOf(has(o, 'market', p), `${p}.market`, ATLAS_MARKETS),
    parent: {
      kind: oneOf(has(par, 'kind', `${p}.parent`), `${p}.parent.kind`, ['MARKET', 'SECTOR', 'FIELD'] as const),
      id: str(has(par, 'id', `${p}.parent`), `${p}.parent.id`),
      name: str(has(par, 'name', `${p}.parent`), `${p}.parent.name`),
    },
    status: oneOf(has(o, 'status', p), `${p}.status`, ['READY', 'NOT_READY'] as const),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
    as_of: dateOrNull(has(o, 'as_of', p), `${p}.as_of`),
    computed_at: timeOrNull(has(o, 'computed_at', p), `${p}.computed_at`),
    benchmark:
      bench === null
        ? null
        : (() => {
            const b = obj(bench, `${p}.benchmark`);
            return { instrument_id: strOrNull(has(b, 'instrument_id', `${p}.benchmark`), `${p}.benchmark.instrument_id`), name: strOrNull(has(b, 'name', `${p}.benchmark`), `${p}.benchmark.name`) };
          })(),
    weight_basis:
      wb === null
        ? null
        : (() => {
            const w = obj(wb, `${p}.weight_basis`);
            const q = `${p}.weight_basis`;
            const scan = boolOrNull(has(w, 'scan_input', q), `${q}.scan_input`);
            if (scan === null) fail(`${q}.scan_input`, '불리언', null);
            return {
              source: strOrNull(has(w, 'source', q), `${q}.source`),
              as_of: strOrNull(has(w, 'as_of', q), `${q}.as_of`),
              rule: str(has(w, 'rule', q), `${q}.rule`),
              use: str(has(w, 'use', q), `${q}.use`),
              scan_input: scan,
              note: strOrNull(opt(w, 'note'), `${q}.note`),
            };
          })(),
    params,
    rule: str(has(o, 'rule', p), `${p}.rule`),
    axis,
    k: series(has(o, 'k', p), `${p}.k`, len),
    parent_level: series(has(o, 'parent_level', p), `${p}.parent_level`, len),
    children,
    share_coverage:
      cov === null
        ? null
        : (() => {
            const c = obj(cov, `${p}.share_coverage`);
            const known = count(has(c, 'known', `${p}.share_coverage`), `${p}.share_coverage.known`);
            const total = count(has(c, 'count', `${p}.share_coverage`), `${p}.share_coverage.count`);
            if (known > total) fail(`${p}.share_coverage.known`, `≤ ${total}`, known);
            return { known, count: total };
          })(),
    truncated: (() => {
      const t = boolOrNull(has(o, 'truncated', p), `${p}.truncated`);
      if (t === null) fail(`${p}.truncated`, '불리언', null);
      return t;
    })(),
  };
}

export function parseRotation(raw: unknown): RotationEnvelope {
  return parseEnvelope(raw, ATLAS_SCHEMA.rotation, parseRotationData);
}

/** 그 자식이 마지막 날까지 같은 사분면에 머문 세션 수(서버 코드의 연속 길이를 셀 뿐) — 마지막 코드가 null 이면 null. */
export function quadrantStreak(child: RotationChild): { quadrant: Quadrant; sessions: number } | null {
  const q = child.quadrant;
  const last = q[q.length - 1] ?? null;
  if (last === null) return null;
  let n = 0;
  for (let i = q.length - 1; i >= 0 && q[i] === last; i--) n++;
  return { quadrant: last, sessions: n };
}
