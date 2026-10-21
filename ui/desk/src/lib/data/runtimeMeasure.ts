/**
 * `ui.runtime_measure.v1` — `plan/impl/TRADING-PIPELINE.md` §16 목표 측정(리드 46 2026-10-13, 정민님 목표 주 10–30 %):
 * 러너 장부(시장 기본 = 모의 계좌)를 정민님 목표에 대어 읽은 값, 시장 하나씩. 생산자 = `stock-surface`
 * `GET /api/v1/runtime/measure?market=KR|US[&account=]`(요청 때 판독 — `surface_http/runtime/measure.rs`).
 *
 * 규칙
 * - 판정·계산은 서버 몫이다. 화면은 숫자·밴드·사유를 그대로 보인다(주간 밴드 `BELOW`/`IN`/`ABOVE` 도 서버 판정).
 * - 값이 없으면 null + 사유(SB-52 — 응답 입구에서 문장으로 바뀐다). 가드는 null 을 0 으로 바꾸지 않는다.
 * - 블록이 통째로 null 이면(계좌 없음 등) 맨 위 `blank_reason` 이 이유다.
 */
import {
  blankReasonRequired,
  fail,
  has,
  intOrNull,
  list,
  num,
  numOrNull,
  obj,
  oneOf,
  oneOfOrNull,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  dateOrNull,
  date,
  type Envelope,
  type Obj,
} from './guard';

export const MEASURE_SCHEMA = 'ui.runtime_measure.v1';

const MARKETS = ['KR', 'US'] as const;

/** 주간 수익의 밴드(서버 `band_of` — 목표 10–30 %에 대어). */
export const MEASURE_BANDS = ['BELOW', 'IN', 'ABOVE'] as const;
export type MeasureBand = (typeof MEASURE_BANDS)[number];

/** R 통계를 자르는 축(서버 `AXES` + 구간 축 `INTERVAL_AXES` 순서 그대로). */
export const MEASURE_AXES = ['playbook', 'grade', 'regime', 'zone', 'sector_heat', 'high52w', 'zone_hold'] as const;
export type MeasureAxis = (typeof MEASURE_AXES)[number];

export interface MeasureWeek {
  /** `YYYY-Www`. */
  week: string;
  /** 앞 주 마지막 세션 마감 점(시작) — 없으면 null + 사유. */
  from_date: string | null;
  /** 이 주 마지막 세션 마감 점(끝). */
  to_date: string;
  /** 흐름 보정 NAV 수익률 % — 없으면 null + 사유. */
  return_pct: number | null;
  band: MeasureBand | null;
  blank_reason: string | null;
}

export interface MeasureWeekly {
  rows: MeasureWeek[];
  /** 목표 밴드 %(하한, 상한). */
  target_band_pct: [number, number];
  basis: string;
  blank_reason: string | null;
}

export interface WinnerShare {
  /** 가장 큰 lot 1개가 순실현 손익 합에서 차지하는 몫 % — 없으면 null + 사유. */
  top1_share_pct: number | null;
  top3_share_pct: number | null;
  n_lots: number;
  blank_reason: string | null;
}

export interface MeasureWinners {
  cumulative: WinnerShare;
  weekly: { rows: (WinnerShare & { week: string })[] | null; blank_reason: string | null };
  basis: string;
}

export interface RStatRow {
  /** 주(`YYYY-Www`) · 축 값 · `ALL` · `AXIS_NOT_STAMPED`(표지 전 lot). */
  key: string;
  n: number;
  n_without_r: number;
  win_rate_pct: number | null;
  win_rate_pct_blank_reason: string | null;
  mean_r: number | null;
  mean_r_blank_reason: string | null;
  payoff_ratio: number | null;
  payoff_ratio_blank_reason: string | null;
  expectancy_r: number | null;
  expectancy_r_blank_reason: string | null;
}

export interface MeasureRStats {
  all: RStatRow;
  weekly: RStatRow[];
  weekly_blank_reason: string | null;
  axes: Record<MeasureAxis, RStatRow[]>;
  basis: string;
}

export interface MeasureRecalibration {
  /** 항상 `LOCKED` — 여기서는 아무것도 돌리지 않는다. */
  status: 'LOCKED';
  min_n: number;
  cells: { playbook: string; regime: string; n: number; eligible: boolean }[];
  step_caps: { confidence: string; cap: number }[];
  step_caps_source: string;
  searches: number;
  searches_basis: string;
}

export interface MeasureCapacityWeek {
  week: string;
  sized: number;
  adv_binding: number;
  adv_absent: number;
  adv_binding_pct: number | null;
  adv_binding_pct_blank_reason: string | null;
  qty_over_ask5_pct_median: number | null;
  qty_over_ask5_pct_median_blank_reason: string | null;
  qty_over_ask10_pct_median: number | null;
  qty_over_ask10_pct_median_blank_reason: string | null;
  depth_measured: number;
  /** 원인 코드별 결정 수(서버 원문 코드). */
  depth_gaps: { code: string; n: number }[];
}

export interface MeasureCapacity {
  rows: MeasureCapacityWeek[];
  basis: string;
  lake_blank_reason: string | null;
}

/** 급등주 포착 집계(서버 `CaptureCounts` — 분모 = 러너가 돈 세션의 급등 종목, 포착 = 진입·보유). */
export interface CaptureCounts {
  sessions: number;
  movers: number;
  seen: number;
  not_seen: number;
  candidate_or_better: number;
  candidate_pct: number | null;
  candidate_pct_blank_reason: string | null;
  watch_or_better: number;
  watch_pct: number | null;
  watch_pct_blank_reason: string | null;
  caught: number;
  caught_pct: number | null;
  caught_pct_blank_reason: string | null;
  top_causes: { cause_source: string; cause_code: string; n: number }[];
}

/** 가장 최근 세션의 급등 종목 한 줄(생산자 열 그대로). */
export interface CaptureMover {
  instrument_id: string;
  runner_instrument: string | null;
  change_pct: number;
  /** NONE · CANDIDATE · WATCH · ENTRY · HELD. */
  stage: string;
  runner_seen: boolean;
  cause_source: string | null;
  cause_code: string | null;
  cause_detail: string | null;
  nearest_setup: string | null;
  nearest_distance_atr: number | null;
  first_rank_list: string | null;
  /** 칸별 빈 사유(서버 문장). */
  reasons: Record<string, string>;
}

export interface MeasureCapture {
  weekly: (CaptureCounts & { week: string })[] | null;
  cumulative: CaptureCounts | null;
  latest: { session: string; rows: CaptureMover[]; rows_total_count: number } | null;
  threshold_pct: number | null;
  rule: string | null;
  basis: string;
  blank_reason: string | null;
}

export interface RuntimeMeasureData {
  market: (typeof MARKETS)[number];
  account_id: string | null;
  currency: string | null;
  rule: string;
  weekly: MeasureWeekly | null;
  winners: MeasureWinners | null;
  r_stats: MeasureRStats | null;
  recalibration: MeasureRecalibration | null;
  capacity: MeasureCapacity | null;
  capture: MeasureCapture | null;
  /** 계약에 적힌 한계(코드·문장). */
  limits: { code: string; text: string }[];
  blank_reason: string | null;
}

export type RuntimeMeasureEnvelope = Envelope<typeof MEASURE_SCHEMA, RuntimeMeasureData>;

/** 0 이상 정수(필수 — null 이 아니다). */
function count(value: unknown, path: string): number {
  const n = intOrNull(value, path);
  if (n === null) fail(path, '0 이상 정수', value);
  return n;
}

function reason(o: Obj, key: string, path: string): string | null {
  return strOrNull(opt(o, key) ?? null, `${path}.${key}`);
}

function share(value: unknown, path: string): WinnerShare {
  const o = obj(value, path);
  return {
    top1_share_pct: numOrNull(has(o, 'top1_share_pct', path), `${path}.top1_share_pct`),
    top3_share_pct: numOrNull(has(o, 'top3_share_pct', path), `${path}.top3_share_pct`),
    n_lots: count(has(o, 'n_lots', path), `${path}.n_lots`),
    blank_reason: blankReasonRequired(o, path),
  };
}

function rStat(value: unknown, path: string): RStatRow {
  const o = obj(value, path);
  const cell = (key: string) => numOrNull(has(o, key, path), `${path}.${key}`);
  return {
    key: str(has(o, 'key', path), `${path}.key`),
    n: count(has(o, 'n', path), `${path}.n`),
    n_without_r: count(has(o, 'n_without_r', path), `${path}.n_without_r`),
    win_rate_pct: cell('win_rate_pct'),
    win_rate_pct_blank_reason: reason(o, 'win_rate_pct_blank_reason', path),
    mean_r: cell('mean_r'),
    mean_r_blank_reason: reason(o, 'mean_r_blank_reason', path),
    payoff_ratio: cell('payoff_ratio'),
    payoff_ratio_blank_reason: reason(o, 'payoff_ratio_blank_reason', path),
    expectancy_r: cell('expectancy_r'),
    expectancy_r_blank_reason: reason(o, 'expectancy_r_blank_reason', path),
  };
}

function weekly(o: Obj, path: string): MeasureWeekly {
  const band = list(has(o, 'target_band_pct', path), `${path}.target_band_pct`, (v, p) => num(v, p));
  if (band.length !== 2) fail(`${path}.target_band_pct`, '[하한, 상한] 두 값', band);
  return {
    rows: list(has(o, 'rows', path), `${path}.rows`, (v, p) => {
      const r = obj(v, p);
      return {
        week: str(has(r, 'week', p), `${p}.week`),
        from_date: dateOrNull(has(r, 'from_date', p), `${p}.from_date`),
        to_date: date(has(r, 'to_date', p), `${p}.to_date`),
        return_pct: numOrNull(has(r, 'return_pct', p), `${p}.return_pct`),
        band: oneOfOrNull(has(r, 'band', p), `${p}.band`, MEASURE_BANDS),
        blank_reason: blankReasonRequired(r, p),
      };
    }),
    target_band_pct: [band[0], band[1]],
    basis: str(has(o, 'basis', path), `${path}.basis`),
    blank_reason: blankReasonRequired(o, path),
  };
}

function winners(o: Obj, path: string): MeasureWinners {
  const wp = `${path}.weekly`;
  const w = obj(has(o, 'weekly', path), wp);
  const rows = has(w, 'rows', wp);
  return {
    cumulative: share(has(o, 'cumulative', path), `${path}.cumulative`),
    weekly: {
      rows:
        rows === null
          ? null
          : list(rows, `${wp}.rows`, (v, p) => ({ ...share(v, p), week: str(has(obj(v, p), 'week', p), `${p}.week`) })),
      blank_reason: blankReasonRequired(w, wp),
    },
    basis: str(has(o, 'basis', path), `${path}.basis`),
  };
}

function rStats(o: Obj, path: string): MeasureRStats {
  const ap = `${path}.axes`;
  const a = obj(has(o, 'axes', path), ap);
  const axes = {} as Record<MeasureAxis, RStatRow[]>;
  for (const axis of MEASURE_AXES) axes[axis] = list(has(a, axis, ap), `${ap}.${axis}`, rStat);
  return {
    all: rStat(has(o, 'all', path), `${path}.all`),
    weekly: list(has(o, 'weekly', path), `${path}.weekly`, rStat),
    weekly_blank_reason: reason(o, 'weekly_blank_reason', path),
    axes,
    basis: str(has(o, 'basis', path), `${path}.basis`),
  };
}

function recalibration(o: Obj, path: string): MeasureRecalibration {
  return {
    status: oneOf(has(o, 'status', path), `${path}.status`, ['LOCKED'] as const),
    min_n: count(has(o, 'min_n', path), `${path}.min_n`),
    cells: list(has(o, 'cells', path), `${path}.cells`, (v, p) => {
      const c = obj(v, p);
      const eligible = has(c, 'eligible', p);
      if (typeof eligible !== 'boolean') fail(`${p}.eligible`, '불리언', eligible);
      return {
        playbook: str(has(c, 'playbook', p), `${p}.playbook`),
        regime: str(has(c, 'regime', p), `${p}.regime`),
        n: count(has(c, 'n', p), `${p}.n`),
        eligible,
      };
    }),
    step_caps: list(has(o, 'step_caps', path), `${path}.step_caps`, (v, p) => {
      const c = obj(v, p);
      return { confidence: str(has(c, 'confidence', p), `${p}.confidence`), cap: num(has(c, 'cap', p), `${p}.cap`) };
    }),
    step_caps_source: str(has(o, 'step_caps_source', path), `${path}.step_caps_source`),
    searches: count(has(o, 'searches', path), `${path}.searches`),
    searches_basis: str(has(o, 'searches_basis', path), `${path}.searches_basis`),
  };
}

function capacity(o: Obj, path: string): MeasureCapacity {
  return {
    rows: list(has(o, 'rows', path), `${path}.rows`, (v, p) => {
      const r = obj(v, p);
      const gp = `${p}.depth_gaps`;
      const gaps = obj(has(r, 'depth_gaps', p), gp);
      return {
        week: str(has(r, 'week', p), `${p}.week`),
        sized: count(has(r, 'sized', p), `${p}.sized`),
        adv_binding: count(has(r, 'adv_binding', p), `${p}.adv_binding`),
        adv_absent: count(has(r, 'adv_absent', p), `${p}.adv_absent`),
        adv_binding_pct: numOrNull(has(r, 'adv_binding_pct', p), `${p}.adv_binding_pct`),
        adv_binding_pct_blank_reason: reason(r, 'adv_binding_pct_blank_reason', p),
        qty_over_ask5_pct_median: numOrNull(has(r, 'qty_over_ask5_pct_median', p), `${p}.qty_over_ask5_pct_median`),
        qty_over_ask5_pct_median_blank_reason: reason(r, 'qty_over_ask5_pct_median_blank_reason', p),
        qty_over_ask10_pct_median: numOrNull(has(r, 'qty_over_ask10_pct_median', p), `${p}.qty_over_ask10_pct_median`),
        qty_over_ask10_pct_median_blank_reason: reason(r, 'qty_over_ask10_pct_median_blank_reason', p),
        depth_measured: count(has(r, 'depth_measured', p), `${p}.depth_measured`),
        depth_gaps: Object.entries(gaps).map(([code, n]) => ({ code, n: count(n, `${gp}.${code}`) })),
      };
    }),
    basis: str(has(o, 'basis', path), `${path}.basis`),
    lake_blank_reason: reason(o, 'lake_blank_reason', path),
  };
}

function captureCounts(value: unknown, path: string): CaptureCounts {
  const o = obj(value, path);
  return {
    sessions: count(has(o, 'sessions', path), `${path}.sessions`),
    movers: count(has(o, 'movers', path), `${path}.movers`),
    seen: count(has(o, 'seen', path), `${path}.seen`),
    not_seen: count(has(o, 'not_seen', path), `${path}.not_seen`),
    candidate_or_better: count(has(o, 'candidate_or_better', path), `${path}.candidate_or_better`),
    candidate_pct: numOrNull(has(o, 'candidate_pct', path), `${path}.candidate_pct`),
    candidate_pct_blank_reason: reason(o, 'candidate_pct_blank_reason', path),
    watch_or_better: count(has(o, 'watch_or_better', path), `${path}.watch_or_better`),
    watch_pct: numOrNull(has(o, 'watch_pct', path), `${path}.watch_pct`),
    watch_pct_blank_reason: reason(o, 'watch_pct_blank_reason', path),
    caught: count(has(o, 'caught', path), `${path}.caught`),
    caught_pct: numOrNull(has(o, 'caught_pct', path), `${path}.caught_pct`),
    caught_pct_blank_reason: reason(o, 'caught_pct_blank_reason', path),
    top_causes: list(has(o, 'top_causes', path), `${path}.top_causes`, (v, p) => {
      const c = obj(v, p);
      return {
        cause_source: str(has(c, 'cause_source', p), `${p}.cause_source`),
        cause_code: str(has(c, 'cause_code', p), `${p}.cause_code`),
        n: count(has(c, 'n', p), `${p}.n`),
      };
    }),
  };
}

function captureMover(value: unknown, path: string): CaptureMover {
  const o = obj(value, path);
  const reasons: Record<string, string> = {};
  for (const [k, v] of Object.entries(o)) {
    if (k.endsWith('_blank_reason') && typeof v === 'string') reasons[k.slice(0, -'_blank_reason'.length)] = v;
  }
  const seen = has(o, 'runner_seen', path);
  if (typeof seen !== 'boolean') fail(`${path}.runner_seen`, '불리언', seen);
  return {
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    runner_instrument: strOrNull(has(o, 'runner_instrument', path), `${path}.runner_instrument`),
    change_pct: num(has(o, 'change_pct', path), `${path}.change_pct`),
    stage: oneOf(has(o, 'stage', path), `${path}.stage`, CAPTURE_STAGES),
    runner_seen: seen,
    cause_source: strOrNull(has(o, 'cause_source', path), `${path}.cause_source`),
    cause_code: strOrNull(has(o, 'cause_code', path), `${path}.cause_code`),
    cause_detail: strOrNull(has(o, 'cause_detail', path), `${path}.cause_detail`),
    nearest_setup: strOrNull(has(o, 'nearest_setup', path), `${path}.nearest_setup`),
    nearest_distance_atr: numOrNull(has(o, 'nearest_distance_atr', path), `${path}.nearest_distance_atr`),
    first_rank_list: strOrNull(has(o, 'first_rank_list', path), `${path}.first_rank_list`),
    reasons,
  };
}

/** 생산자 단계 어휘(`stock_analysis::capture::Stage` 순서 그대로). */
export const CAPTURE_STAGES = ['NONE', 'CANDIDATE', 'WATCH', 'ENTRY', 'HELD'] as const;

function capture(o: Obj, path: string): MeasureCapture {
  const weekly = has(o, 'weekly', path);
  const latest = has(o, 'latest', path);
  const cumulative = has(o, 'cumulative', path);
  const lp = `${path}.latest`;
  return {
    weekly:
      weekly === null
        ? null
        : list(weekly, `${path}.weekly`, (v, p) => ({ ...captureCounts(v, p), week: str(has(obj(v, p), 'week', p), `${p}.week`) })),
    cumulative: cumulative === null ? null : captureCounts(cumulative, `${path}.cumulative`),
    latest:
      latest === null
        ? null
        : (() => {
            const l = obj(latest, lp);
            return {
              session: date(has(l, 'session', lp), `${lp}.session`),
              rows: list(has(l, 'rows', lp), `${lp}.rows`, captureMover),
              rows_total_count: count(has(l, 'rows_total_count', lp), `${lp}.rows_total_count`),
            };
          })(),
    threshold_pct: numOrNull(has(o, 'threshold_pct', path), `${path}.threshold_pct`),
    rule: strOrNull(has(o, 'rule', path), `${path}.rule`),
    basis: str(has(o, 'basis', path), `${path}.basis`),
    blank_reason: blankReasonRequired(o, path),
  };
}

function block<T>(o: Obj, key: string, path: string, parse: (o: Obj, path: string) => T): T | null {
  const v = has(o, key, path);
  return v === null ? null : parse(obj(v, `${path}.${key}`), `${path}.${key}`);
}

export function parseRuntimeMeasure(raw: unknown): RuntimeMeasureEnvelope {
  return parseEnvelope(raw, MEASURE_SCHEMA, (value, path) => {
    const o = obj(value, path);
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      account_id: strOrNull(has(o, 'account_id', path), `${path}.account_id`),
      currency: strOrNull(has(o, 'currency', path), `${path}.currency`),
      rule: str(has(o, 'rule', path), `${path}.rule`),
      weekly: block(o, 'weekly', path, weekly),
      winners: block(o, 'winners', path, winners),
      r_stats: block(o, 'r_stats', path, rStats),
      recalibration: block(o, 'recalibration', path, recalibration),
      capacity: block(o, 'capacity', path, capacity),
      capture: block(o, 'capture', path, capture),
      limits: list(has(o, 'limits', path), `${path}.limits`, (v, p) => {
        const l = obj(v, p);
        return { code: str(has(l, 'code', p), `${p}.code`), text: str(has(l, 'text', p), `${p}.text`) };
      }),
      blank_reason: blankReasonRequired(o, path),
    };
  });
}
