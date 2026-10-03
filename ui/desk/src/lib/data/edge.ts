/**
 * 조건부 빈도(MEA-16, Rust `stock_data::edge` → 차트 겹침 `overlays.edge_stats`) — 표시·연구 전용(`role: OBSERVE_ONLY`).
 * 사건·결과·비율·유효 표본·신뢰구간·표본 판정은 서버 값 그대로다(화면은 계산하지 않는다).
 * 비율은 표본 수와 신뢰구간이 함께 있을 때만 남긴다 — 하나라도 없으면 비율을 버린다(%만 보이는 일이 없게).
 */
import { boolOrNull, has, list, num, numOrNull, obj, oneOf, opt, str, strOrNull, type Obj } from './guard';

export const EDGE_STATUSES = ['NO_ESTIMATE', 'LOW_SAMPLE', 'OK'] as const;
export type EdgeStatus = (typeof EDGE_STATUSES)[number];
const SIDES = ['BULL', 'BEAR'] as const;
export type EdgeSide = (typeof SIDES)[number];

/** 한 추정 — `rate`·`ci_lo`·`ci_hi` 는 `NO_ESTIMATE` 면 null. */
export interface EdgeEstimate {
  n: number;
  hits: number;
  n_eff: number | null;
  clusters: number;
  rate: number | null;
  ci_lo: number | null;
  ci_hi: number | null;
  status: EdgeStatus;
}

export interface EdgeQuartiles {
  p25: number;
  p50: number;
  p75: number;
}

/** 사건 묶음(종류·방향·조건) 하나의 요약. */
export interface EdgeGroup {
  kind: string;
  side: EdgeSide;
  condition: string;
  instruments: number;
  events: number;
  fails: number;
  timeouts: number;
  ambiguous: number;
  censored: number;
  overall: EdgeEstimate;
  halves: EdgeEstimate[];
  stable: boolean | null;
  recent_from: string | null;
  recent: EdgeEstimate | null;
  bars_to_hit: EdgeQuartiles | null;
  bars_to_fail: EdgeQuartiles | null;
}

export interface EdgeScope {
  groups: EdgeGroup[];
  /** 시장 단면의 기준일(종목 자체는 null — 차트 마지막 봉 기준). */
  as_of: string | null;
  blank_reason: string | null;
}

/** 차트 존 하나가 다음(또는 진행 중) 리테스트에서 세어지는 사건 묶음 — 조건 밖이면 `condition` null + 사유. */
export interface EdgeZone {
  zone_id: string;
  kind: string;
  side: EdgeSide;
  condition: string | null;
  ordinal: number | null;
  blank_reason: string | null;
}

export interface EdgeStats {
  rule_version: string | null;
  event_rule: string | null;
  role: string | null;
  rule: string | null;
  horizon_bars: number | null;
  target_atr: number | null;
  self: EdgeScope | null;
  market: EdgeScope | null;
  zones: EdgeZone[];
  blank_reason: string | null;
}

function parseEstimate(value: unknown, path: string): EdgeEstimate {
  const o = obj(value, path);
  const e: EdgeEstimate = {
    n: num(has(o, 'n', path), `${path}.n`),
    hits: num(has(o, 'hits', path), `${path}.hits`),
    n_eff: numOrNull(opt(o, 'n_eff'), `${path}.n_eff`),
    clusters: num(has(o, 'clusters', path), `${path}.clusters`),
    rate: numOrNull(opt(o, 'rate'), `${path}.rate`),
    ci_lo: numOrNull(opt(o, 'ci_lo'), `${path}.ci_lo`),
    ci_hi: numOrNull(opt(o, 'ci_hi'), `${path}.ci_hi`),
    status: oneOf(has(o, 'status', path), `${path}.status`, EDGE_STATUSES),
  };
  // 표본 수·신뢰구간 없는 비율은 보이지 않는다(서버 계약 위반이면 비율을 버린다).
  const usable = e.status !== 'NO_ESTIMATE' && e.rate !== null && e.ci_lo !== null && e.ci_hi !== null && e.n_eff !== null;
  return usable ? e : { ...e, rate: null, ci_lo: null, ci_hi: null, status: 'NO_ESTIMATE' };
}

function parseQuartiles(value: unknown, path: string): EdgeQuartiles | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    p25: num(has(o, 'p25', path), `${path}.p25`),
    p50: num(has(o, 'p50', path), `${path}.p50`),
    p75: num(has(o, 'p75', path), `${path}.p75`),
  };
}

function parseGroup(value: unknown, path: string): EdgeGroup {
  const o = obj(value, path);
  const recent = opt(o, 'recent');
  return {
    kind: str(has(o, 'kind', path), `${path}.kind`),
    side: oneOf(has(o, 'side', path), `${path}.side`, SIDES),
    condition: str(has(o, 'condition', path), `${path}.condition`),
    instruments: num(has(o, 'instruments', path), `${path}.instruments`),
    events: num(has(o, 'events', path), `${path}.events`),
    fails: num(has(o, 'fails', path), `${path}.fails`),
    timeouts: num(has(o, 'timeouts', path), `${path}.timeouts`),
    ambiguous: num(has(o, 'ambiguous', path), `${path}.ambiguous`),
    censored: num(has(o, 'censored', path), `${path}.censored`),
    overall: parseEstimate(has(o, 'overall', path), `${path}.overall`),
    halves: list(opt(o, 'halves') ?? [], `${path}.halves`, parseEstimate),
    stable: boolOrNull(opt(o, 'stable'), `${path}.stable`),
    recent_from: strOrNull(opt(o, 'recent_from'), `${path}.recent_from`),
    recent: recent === null ? null : parseEstimate(recent, `${path}.recent`),
    bars_to_hit: parseQuartiles(opt(o, 'bars_to_hit'), `${path}.bars_to_hit`),
    bars_to_fail: parseQuartiles(opt(o, 'bars_to_fail'), `${path}.bars_to_fail`),
  };
}

function parseScope(value: unknown, path: string): EdgeScope | null {
  if (value === null) return null;
  const o: Obj = obj(value, path);
  return {
    groups: list(opt(o, 'groups') ?? [], `${path}.groups`, parseGroup),
    as_of: strOrNull(opt(o, 'as_of'), `${path}.as_of`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`),
  };
}

/** `edge_stats` 블록 — 없으면(옛 서버) null. */
export function parseEdgeStats(value: unknown, path: string): EdgeStats | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const params = opt(o, 'params');
  const p = params === null ? null : obj(params, `${path}.params`);
  return {
    rule_version: strOrNull(opt(o, 'rule_version'), `${path}.rule_version`),
    event_rule: strOrNull(opt(o, 'event_rule'), `${path}.event_rule`),
    role: strOrNull(opt(o, 'role'), `${path}.role`),
    rule: strOrNull(opt(o, 'rule'), `${path}.rule`),
    horizon_bars: p ? numOrNull(opt(p, 'horizon_bars'), `${path}.params.horizon_bars`) : null,
    target_atr: p ? numOrNull(opt(p, 'target_atr'), `${path}.params.target_atr`) : null,
    self: parseScope(opt(o, 'self'), `${path}.self`),
    market: parseScope(opt(o, 'market'), `${path}.market`),
    zones: list(opt(o, 'zones') ?? [], `${path}.zones`, (v, zp) => {
      const z = obj(v, zp);
      return {
        zone_id: str(has(z, 'zone_id', zp), `${zp}.zone_id`),
        kind: str(has(z, 'kind', zp), `${zp}.kind`),
        side: oneOf(has(z, 'side', zp), `${zp}.side`, SIDES),
        condition: strOrNull(opt(z, 'condition'), `${zp}.condition`),
        ordinal: numOrNull(opt(z, 'ordinal'), `${zp}.ordinal`),
        blank_reason: strOrNull(opt(z, 'blank_reason'), `${zp}.blank_reason`),
      };
    }),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`),
  };
}
