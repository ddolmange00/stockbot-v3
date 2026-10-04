/**
 * plan/UI.md §17 시장 후보 조회 모델 v1 — 타입과 런타임 가드.
 *
 * - `ui.discover.v1`(시장 하나) · `ui.watchlist.v1` · `ui.screener.v1`. 원천 = Python 스캔 export(`LEGACY_IMPORT`) + Rust 러너의
 *   열린 후보(`RUNTIME`, §16 어댑터) — 블록마다 원천이 정해져 있다(`source.kind = "LEGACY_IMPORT+RUNTIME"`).
 * - §14–§16 규칙 그대로: 모르는 값은 `null` + 사유(가드는 null 을 0·빈 목록으로 바꾸지 않는다), 시각은 RFC3339 UTC, 날짜는
 *   "YYYY-MM-DD", 행 결함은 그 행만 뺀다(`lenientList`).
 * - `runner` 는 `null`(러너 원천을 못 읽음 — 모름)과 `[]`(러너가 이 종목을 후보로 들고 있지 않음)가 다르다.
 * - 스캔 생산자 수치(점수·레벨·가격)는 JSON 숫자 그대로 — 화면은 표시만 한다(새 계산 없음).
 */
import {
  blankReasonOptional,
  blankReasonRequired,
  boolOrNull,
  dateOrNull,
  fail,
  has,
  intOrNull,
  jsonObjectOrNull,
  lenientList,
  list,
  listCut,
  looseId,
  nullableObj,
  numOrNull,
  obj,
  oneOf,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  timeOrNull,
  type Envelope,
  type JsonObject,
  type ListCut,
  type Obj,
  type RowDefect,
} from './guard';
import { parseState, type SectionState } from './briefing';
import { parseDistance, parseMark, type DistanceBlock, type MarkBlock } from './valuation';
import { parseCandidateRow, parseRuntimeSource, type CandidateRow, type RuntimeSource } from './runtime';

export const DISCOVER_SCHEMA = {
  discover: 'ui.discover.v1',
  watchlist: 'ui.watchlist.v1',
  screener: 'ui.screener.v1',
} as const;

export const DISCOVER_MARKETS = ['KR', 'US'] as const;
export type DiscoverMarket = (typeof DISCOVER_MARKETS)[number];

// ─────────────────────────────── 공통 부품 ───────────────────────────────

function strList(value: unknown, path: string): string[] {
  return list(value, path, (v, p) => str(v, p));
}

function strListOrNull(value: unknown, path: string): string[] | null {
  return value === null ? null : strList(value, path);
}

/** 계약 공백(서버 선언). */
export interface Gap {
  field: string;
  reason: string;
}

function parseGaps(value: unknown, path: string): Gap[] {
  return list(value, path, (g, p) => {
    const o = obj(g, p);
    return { field: str(has(o, 'field', p), `${p}.field`), reason: str(has(o, 'reason', p), `${p}.reason`) };
  });
}

/** 수 집계 `{code, count}` — 값 없음은 code null. */
export interface Facet {
  code: string | null;
  count: number;
}

function parseFacets(value: unknown, path: string): Facet[] {
  return list(value, path, (f, p) => {
    const o = obj(f, p);
    const count = intOrNull(has(o, 'count', p), `${p}.count`);
    if (count === null) fail(`${p}.count`, '0 이상 정수', null);
    return { code: strOrNull(has(o, 'code', p), `${p}.code`), count };
  });
}

/** 러너가 같은 종목에 대해 가진 사실(§17 `runner[]`). */
export interface RunnerJoin {
  candidate_id: string;
  state: string;
  entry_state: string | null;
  strategy_id: string;
  discovery_axis: string;
  last_why_not: string | null;
  wait_label: string | null;
  expiry_at: string | null;
  /** 러너 기준가와 시나리오 거리(세대 10 표시 평가) — 옛 모델이면 null. */
  current: MarkBlock | null;
  distance: DistanceBlock | null;
}

function parseRunnerJoins(value: unknown, path: string): RunnerJoin[] | null {
  if (value === null) return null;
  return list(value, path, (v, p) => {
    const o = obj(v, p);
    return {
      candidate_id: str(has(o, 'candidate_id', p), `${p}.candidate_id`),
      state: str(has(o, 'state', p), `${p}.state`),
      entry_state: strOrNull(has(o, 'entry_state', p), `${p}.entry_state`),
      strategy_id: str(has(o, 'strategy_id', p), `${p}.strategy_id`),
      discovery_axis: str(has(o, 'discovery_axis', p), `${p}.discovery_axis`),
      last_why_not: strOrNull(has(o, 'last_why_not', p), `${p}.last_why_not`),
      wait_label: strOrNull(has(o, 'wait_label', p), `${p}.wait_label`),
      expiry_at: timeOrNull(has(o, 'expiry_at', p), `${p}.expiry_at`),
      current: parseMark(opt(o, 'current'), `${p}.current`),
      distance: parseDistance(opt(o, 'distance'), `${p}.distance`),
    };
  });
}

// ─────────────────────────────── ui.discover.v1 ───────────────────────────────

export interface ScanRun {
  scan_run_id: string | null;
  scan_profile: string | null;
  generator_revision: string | null;
  pit_cutoff: string | null;
  started_at: string | null;
  completed_at: string | null;
  blank_reason: string | null;
}

export interface DiscoverScan {
  latest_file: string | null;
  trading_date: string | null;
  scan_mode: string | null;
  created_at: string | null;
  expires_at: string | null;
  expired: boolean | null;
  freshness: string | null;
  count: number | null;
  run: ScanRun | null;
  grade_note: string | null;
  blank_reason: string | null;
}

export interface FunnelStage {
  stage: 'UNIVERSE' | 'FILTERED' | 'SCOUT' | 'CANDIDATE';
  count: number | null;
}

export interface Conversion {
  trading_date: string | null;
  scenario_attempts: number | null;
  converted: number | null;
  skipped_total: number | null;
  intake_rate: number | null;
  skipped_top: { reason: string; count: number | null }[];
  skipped_reason_count: number;
  by_playbook: { playbook: string; converted: number | null; skipped: number | null }[];
}

export interface Funnel {
  stages: FunnelStage[];
  rejects_top: { stage: string | null; reason_code: string | null; count: number | null }[];
  rejects_total_count: number;
  conversion: Conversion | null;
  conversion_blank_reason: string | null;
  blank_reason: string | null;
}

export interface MatchOutcome {
  playbook: string | null;
  strategy_id: string | null;
  status: string | null;
  rejection_reason: string | null;
  entry: number | null;
  stop: number | null;
  target: number | null;
  valid_until: string | null;
}

export interface ScanRow {
  display_rank: number | null;
  rank: number | null;
  symbol: string | null;
  name: string | null;
  market: DiscoverMarket;
  sector: string | null;
  board: string | null;
  grade: { grade: string | null; axes_hit: string[]; axes_missing: string[]; basis: string | null } | null;
  scores: { context: number | null; swing: number | null; intraday: number | null };
  scan_strategy: string | null;
  scan_strategies: string[];
  entry_strategy: string | null;
  playbook: string | null;
  candidate_types: string[];
  candidate_origin: string | null;
  style: string | null;
  sector_rs_flag: string | null;
  key_levels: { support: number | null; resistance: number | null; prior_close: number | null } | null;
  do_not_chase_above: number | null;
  current_price: number | null;
  current_price_asof: string | null;
  current_price_stale: boolean | null;
  /** 현재가의 원천 — EXPORT_MARK(국장 스캔 내보내기의 시세) · RUNNER_MARK(러너 기준가) · LAST_DAILY_CLOSE(lake 직전 완료 일봉 종가). 옛 응답은 null. */
  current_price_basis: 'EXPORT_MARK' | 'RUNNER_MARK' | 'LAST_DAILY_CLOSE' | null;
  /** LAST_DAILY_CLOSE 의 거래일(시각 없음). */
  current_price_date: string | null;
  /** 미장 — 아틀라스 산업 이름(없으면 null). */
  industry: string | null;
  reference_price: { value: number | null; basis: 'SCAN_PRICE' | 'CAPTURE_PRICE'; as_of: string | null };
  /** 목록의 변화율(§17.1) — 서버가 (현재가 − 기준가) / 기준가 를 % 로. 없는(이전) 응답은 null. */
  change: { pct: number | null; basis: string; blank_reason: string | null } | null;
  level_distance_atr: number | null;
  thesis: { state: string | null; days_tracked: number | null } | null;
  invalidation: string[];
  match: { status: string | null; outcomes: MatchOutcome[] } | null;
  missing_capabilities: string[];
  risk_flags: string[];
  candidate_id: string | null;
  scan_run_id: string | null;
  watchlisted: boolean | null;
  runner: RunnerJoin[] | null;
  blank_reason: string | null;
}

function parseScanRow(value: unknown, path: string): ScanRow {
  const o = obj(value, path);
  const scores = obj(has(o, 'scores', path), `${path}.scores`);
  const ref = obj(has(o, 'reference_price', path), `${path}.reference_price`);
  return {
    display_rank: intOrNull(has(o, 'display_rank', path), `${path}.display_rank`),
    rank: intOrNull(has(o, 'rank', path), `${path}.rank`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    market: oneOf(has(o, 'market', path), `${path}.market`, DISCOVER_MARKETS),
    sector: strOrNull(has(o, 'sector', path), `${path}.sector`),
    board: strOrNull(has(o, 'board', path), `${path}.board`),
    grade: nullableObj(has(o, 'grade', path), `${path}.grade`, (g, p) => ({
      grade: strOrNull(has(g, 'grade', p), `${p}.grade`),
      axes_hit: strList(has(g, 'axes_hit', p), `${p}.axes_hit`),
      axes_missing: strList(has(g, 'axes_missing', p), `${p}.axes_missing`),
      basis: strOrNull(has(g, 'basis', p), `${p}.basis`),
    })),
    scores: {
      context: numOrNull(has(scores, 'context', `${path}.scores`), `${path}.scores.context`),
      swing: numOrNull(has(scores, 'swing', `${path}.scores`), `${path}.scores.swing`),
      intraday: numOrNull(has(scores, 'intraday', `${path}.scores`), `${path}.scores.intraday`),
    },
    scan_strategy: strOrNull(has(o, 'scan_strategy', path), `${path}.scan_strategy`),
    scan_strategies: strList(has(o, 'scan_strategies', path), `${path}.scan_strategies`),
    entry_strategy: strOrNull(has(o, 'entry_strategy', path), `${path}.entry_strategy`),
    playbook: strOrNull(has(o, 'playbook', path), `${path}.playbook`),
    candidate_types: strList(has(o, 'candidate_types', path), `${path}.candidate_types`),
    candidate_origin: strOrNull(has(o, 'candidate_origin', path), `${path}.candidate_origin`),
    style: strOrNull(has(o, 'style', path), `${path}.style`),
    sector_rs_flag: strOrNull(has(o, 'sector_rs_flag', path), `${path}.sector_rs_flag`),
    key_levels: nullableObj(has(o, 'key_levels', path), `${path}.key_levels`, (k, p) => ({
      support: numOrNull(has(k, 'support', p), `${p}.support`),
      resistance: numOrNull(has(k, 'resistance', p), `${p}.resistance`),
      prior_close: numOrNull(has(k, 'prior_close', p), `${p}.prior_close`),
    })),
    do_not_chase_above: numOrNull(has(o, 'do_not_chase_above', path), `${path}.do_not_chase_above`),
    current_price: numOrNull(has(o, 'current_price', path), `${path}.current_price`),
    current_price_asof: timeOrNull(has(o, 'current_price_asof', path), `${path}.current_price_asof`),
    current_price_stale: boolOrNull(has(o, 'current_price_stale', path), `${path}.current_price_stale`),
    current_price_basis:
      opt(o, 'current_price_basis') === null ? null : oneOf(opt(o, 'current_price_basis'), `${path}.current_price_basis`, ['EXPORT_MARK', 'RUNNER_MARK', 'LAST_DAILY_CLOSE'] as const),
    current_price_date: dateOrNull(opt(o, 'current_price_date') ?? null, `${path}.current_price_date`),
    industry: strOrNull(opt(o, 'industry') ?? null, `${path}.industry`),
    reference_price: {
      value: numOrNull(has(ref, 'value', `${path}.reference_price`), `${path}.reference_price.value`),
      basis: oneOf(has(ref, 'basis', `${path}.reference_price`), `${path}.reference_price.basis`, ['SCAN_PRICE', 'CAPTURE_PRICE'] as const),
      as_of: timeOrNull(has(ref, 'as_of', `${path}.reference_price`), `${path}.reference_price.as_of`),
    },
    change: nullableObj(opt(o, 'change') ?? null, `${path}.change`, (c, cp) => ({
      pct: numOrNull(has(c, 'pct', cp), `${cp}.pct`),
      basis: str(has(c, 'basis', cp), `${cp}.basis`),
      blank_reason: strOrNull(has(c, 'blank_reason', cp), `${cp}.blank_reason`),
    })),
    level_distance_atr: numOrNull(has(o, 'level_distance_atr', path), `${path}.level_distance_atr`),
    thesis: nullableObj(has(o, 'thesis', path), `${path}.thesis`, (t, p) => ({
      state: strOrNull(has(t, 'state', p), `${p}.state`),
      days_tracked: intOrNull(has(t, 'days_tracked', p), `${p}.days_tracked`),
    })),
    invalidation: strList(has(o, 'invalidation', path), `${path}.invalidation`),
    match: nullableObj(has(o, 'match', path), `${path}.match`, (m, p) => ({
      status: strOrNull(has(m, 'status', p), `${p}.status`),
      outcomes: list(has(m, 'outcomes', p), `${p}.outcomes`, (x, xp) => {
        const xo = obj(x, xp);
        return {
          playbook: strOrNull(has(xo, 'playbook', xp), `${xp}.playbook`),
          strategy_id: strOrNull(has(xo, 'strategy_id', xp), `${xp}.strategy_id`),
          status: strOrNull(has(xo, 'status', xp), `${xp}.status`),
          rejection_reason: strOrNull(has(xo, 'rejection_reason', xp), `${xp}.rejection_reason`),
          entry: numOrNull(has(xo, 'entry', xp), `${xp}.entry`),
          stop: numOrNull(has(xo, 'stop', xp), `${xp}.stop`),
          target: numOrNull(has(xo, 'target', xp), `${xp}.target`),
          valid_until: timeOrNull(has(xo, 'valid_until', xp), `${xp}.valid_until`),
        };
      }),
    })),
    missing_capabilities: strList(has(o, 'missing_capabilities', path), `${path}.missing_capabilities`),
    risk_flags: strList(has(o, 'risk_flags', path), `${path}.risk_flags`),
    candidate_id: strOrNull(has(o, 'candidate_id', path), `${path}.candidate_id`),
    scan_run_id: strOrNull(has(o, 'scan_run_id', path), `${path}.scan_run_id`),
    watchlisted: boolOrNull(has(o, 'watchlisted', path), `${path}.watchlisted`),
    runner: parseRunnerJoins(has(o, 'runner', path), `${path}.runner`),
    blank_reason: blankReasonRequired(o, path),
  };
}

export interface CoreRow {
  position: number | null;
  symbol: string | null;
  name: string | null;
  sector: string | null;
  composite_score: number | null;
  family_scores: JsonObject | null;
  flags: string[];
  blank_reasons: string[];
  blank_reason: string | null;
  /** 검색식·태그 팩터 스크린 행만. */
  axis_percentiles?: JsonObject | null;
  market_cap_usd?: number | null;
}

function parseCoreRow(value: unknown, path: string): CoreRow {
  const o = obj(value, path);
  const row: CoreRow = {
    position: intOrNull(has(o, 'position', path), `${path}.position`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    sector: strOrNull(has(o, 'sector', path), `${path}.sector`),
    composite_score: numOrNull(has(o, 'composite_score', path), `${path}.composite_score`),
    family_scores: jsonObjectOrNull(has(o, 'family_scores', path), `${path}.family_scores`),
    flags: strList(has(o, 'flags', path), `${path}.flags`),
    blank_reasons: strList(has(o, 'blank_reasons', path), `${path}.blank_reasons`),
    blank_reason: blankReasonRequired(o, path),
  };
  if (Object.hasOwn(o, 'axis_percentiles')) row.axis_percentiles = jsonObjectOrNull(o.axis_percentiles, `${path}.axis_percentiles`);
  if (Object.hasOwn(o, 'market_cap_usd')) row.market_cap_usd = numOrNull(o.market_cap_usd, `${path}.market_cap_usd`);
  return row;
}

export interface CoreBlock {
  status: 'PRESENT' | 'MISSING' | 'UNREADABLE' | 'OK' | 'STALE';
  file: string;
  trading_date: string | null;
  generated_at: string | null;
  ranked_count: number | null;
  top_n: number | null;
  rows: CoreRow[] | null;
  blank_reason: string | null;
}

export interface RunnerBlock {
  runtime_source: RuntimeSource;
  lanes: { state: string; entry_state: string | null; count: number }[] | null;
  rows: CandidateRow[] | null;
  not_in_scan: number | null;
  blank_reason: string | null;
}

export interface DiscoverData {
  market: DiscoverMarket;
  counts: Record<DiscoverMarket, { scan: number | null; runner: number | null }>;
  scan: DiscoverScan | null;
  funnel: Funnel | null;
  rows: ScanRow[] | null;
  rows_blank_reason: string | null;
  runner_join_blank_reason: string | null;
  facets: Record<DiscoverFacetKey, Facet[]> | null;
  runner: RunnerBlock;
  core: CoreBlock;
  gaps: Gap[];
  row_defects: RowDefect[];
  cuts: ListCut[];
}

export type DiscoverEnvelope = Envelope<typeof DISCOVER_SCHEMA.discover, DiscoverData>;

const FACET_KEYS = ['grade', 'entry_strategy', 'candidate_type', 'axis_hit', 'sector_flag', 'origin'] as const;
/** §17.1(2026-09-27) 서버가 더 세는 면 — 스캔 전략 · 시나리오 정합 상태. 없는(이전) 응답은 빈 목록. */
const EXTRA_FACET_KEYS = ['scan_strategy', 'match_status'] as const;
export type DiscoverFacetKey = (typeof FACET_KEYS)[number] | (typeof EXTRA_FACET_KEYS)[number];
const FUNNEL_STAGES = ['UNIVERSE', 'FILTERED', 'SCOUT', 'CANDIDATE'] as const;

function parseDiscoverData(value: unknown, path: string): DiscoverData {
  const o = obj(value, path);
  const defects: RowDefect[] = [];
  const cuts: ListCut[] = [];
  const counts = obj(has(o, 'counts', path), `${path}.counts`);
  const countOf = (m: DiscoverMarket) => {
    const c = obj(has(counts, m, `${path}.counts`), `${path}.counts.${m}`);
    return {
      scan: intOrNull(has(c, 'scan', `${path}.counts.${m}`), `${path}.counts.${m}.scan`),
      runner: intOrNull(has(c, 'runner', `${path}.counts.${m}`), `${path}.counts.${m}.runner`),
    };
  };
  const runner = obj(has(o, 'runner', path), `${path}.runner`);
  const rp = `${path}.runner`;
  const runnerRows = has(runner, 'rows', rp);
  if (runnerRows !== null) listCut(runner, 'rows', rp, Array.isArray(runnerRows) ? runnerRows.length : 0, cuts);
  const rows = has(o, 'rows', path);
  const core = obj(has(o, 'core', path), `${path}.core`);
  const cp = `${path}.core`;
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, DISCOVER_MARKETS),
    counts: { KR: countOf('KR'), US: countOf('US') },
    scan: nullableObj(has(o, 'scan', path), `${path}.scan`, (s, p) => ({
      latest_file: strOrNull(has(s, 'latest_file', p), `${p}.latest_file`),
      trading_date: strOrNull(has(s, 'trading_date', p), `${p}.trading_date`),
      scan_mode: strOrNull(has(s, 'scan_mode', p), `${p}.scan_mode`),
      created_at: timeOrNull(has(s, 'created_at', p), `${p}.created_at`),
      expires_at: timeOrNull(has(s, 'expires_at', p), `${p}.expires_at`),
      expired: boolOrNull(has(s, 'expired', p), `${p}.expired`),
      freshness: strOrNull(has(s, 'freshness', p), `${p}.freshness`),
      count: intOrNull(has(s, 'count', p), `${p}.count`),
      run: nullableObj(has(s, 'run', p), `${p}.run`, (r, rp2) => ({
        scan_run_id: strOrNull(has(r, 'scan_run_id', rp2), `${rp2}.scan_run_id`),
        scan_profile: strOrNull(has(r, 'scan_profile', rp2), `${rp2}.scan_profile`),
        generator_revision: strOrNull(has(r, 'generator_revision', rp2), `${rp2}.generator_revision`),
        pit_cutoff: timeOrNull(has(r, 'pit_cutoff', rp2), `${rp2}.pit_cutoff`),
        started_at: timeOrNull(has(r, 'started_at', rp2), `${rp2}.started_at`),
        completed_at: timeOrNull(has(r, 'completed_at', rp2), `${rp2}.completed_at`),
        blank_reason: blankReasonRequired(r, rp2),
      })),
      grade_note: strOrNull(has(s, 'grade_note', p), `${p}.grade_note`),
      blank_reason: blankReasonOptional(s, p),
    })),
    funnel: nullableObj(has(o, 'funnel', path), `${path}.funnel`, (f, p) => ({
      stages: list(has(f, 'stages', p), `${p}.stages`, (st, sp) => {
        const so = obj(st, sp);
        return { stage: oneOf(has(so, 'stage', sp), `${sp}.stage`, FUNNEL_STAGES), count: intOrNull(has(so, 'count', sp), `${sp}.count`) };
      }),
      rejects_top: list(has(f, 'rejects_top', p), `${p}.rejects_top`, (x, xp) => {
        const xo = obj(x, xp);
        return {
          stage: strOrNull(has(xo, 'stage', xp), `${xp}.stage`),
          reason_code: strOrNull(has(xo, 'reason_code', xp), `${xp}.reason_code`),
          count: intOrNull(has(xo, 'count', xp), `${xp}.count`),
        };
      }),
      rejects_total_count: intOrNull(has(f, 'rejects_total_count', p), `${p}.rejects_total_count`) ?? 0,
      conversion: nullableObj(has(f, 'conversion', p), `${p}.conversion`, (c, cp2) => ({
        trading_date: strOrNull(has(c, 'trading_date', cp2), `${cp2}.trading_date`),
        scenario_attempts: intOrNull(has(c, 'scenario_attempts', cp2), `${cp2}.scenario_attempts`),
        converted: intOrNull(has(c, 'converted', cp2), `${cp2}.converted`),
        skipped_total: intOrNull(has(c, 'skipped_total', cp2), `${cp2}.skipped_total`),
        intake_rate: numOrNull(has(c, 'intake_rate', cp2), `${cp2}.intake_rate`),
        skipped_top: list(has(c, 'skipped_top', cp2), `${cp2}.skipped_top`, (x, xp) => {
          const xo = obj(x, xp);
          return { reason: str(has(xo, 'reason', xp), `${xp}.reason`), count: intOrNull(has(xo, 'count', xp), `${xp}.count`) };
        }),
        skipped_reason_count: intOrNull(has(c, 'skipped_reason_count', cp2), `${cp2}.skipped_reason_count`) ?? 0,
        by_playbook: list(has(c, 'by_playbook', cp2), `${cp2}.by_playbook`, (x, xp) => {
          const xo = obj(x, xp);
          return {
            playbook: str(has(xo, 'playbook', xp), `${xp}.playbook`),
            converted: intOrNull(has(xo, 'converted', xp), `${xp}.converted`),
            skipped: intOrNull(has(xo, 'skipped', xp), `${xp}.skipped`),
          };
        }),
      })),
      conversion_blank_reason: strOrNull(has(f, 'conversion_blank_reason', p), `${p}.conversion_blank_reason`),
      blank_reason: blankReasonRequired(f, p),
    })),
    rows: rows === null ? null : lenientList(rows, `${path}.rows`, parseScanRow, defects, looseId('symbol')),
    rows_blank_reason: strOrNull(has(o, 'rows_blank_reason', path), `${path}.rows_blank_reason`),
    runner_join_blank_reason: strOrNull(has(o, 'runner_join_blank_reason', path), `${path}.runner_join_blank_reason`),
    facets: nullableObj(has(o, 'facets', path), `${path}.facets`, (f, p) => {
      const out = {} as Record<DiscoverFacetKey, Facet[]>;
      for (const k of FACET_KEYS) out[k] = parseFacets(has(f, k, p), `${p}.${k}`);
      for (const k of EXTRA_FACET_KEYS) out[k] = parseFacets(opt(f, k) ?? [], `${p}.${k}`);
      return out;
    }),
    runner: {
      runtime_source: parseRuntimeSource(has(runner, 'runtime_source', rp), `${rp}.runtime_source`),
      lanes:
        has(runner, 'lanes', rp) === null
          ? null
          : list(runner.lanes, `${rp}.lanes`, (l, lp) => {
              const lo = obj(l, lp);
              return {
                state: str(has(lo, 'state', lp), `${lp}.state`),
                entry_state: strOrNull(has(lo, 'entry_state', lp), `${lp}.entry_state`),
                count: intOrNull(has(lo, 'count', lp), `${lp}.count`) ?? 0,
              };
            }),
      rows: runnerRows === null ? null : lenientList(runnerRows, `${rp}.rows`, parseCandidateRow, defects, looseId('candidate_id')),
      not_in_scan: intOrNull(has(runner, 'not_in_scan', rp), `${rp}.not_in_scan`),
      blank_reason: blankReasonRequired(runner, rp),
    },
    core: {
      status: oneOf(has(core, 'status', cp), `${cp}.status`, ['PRESENT', 'MISSING', 'UNREADABLE', 'OK', 'STALE'] as const),
      file: str(has(core, 'file', cp), `${cp}.file`),
      trading_date: strOrNull(has(core, 'trading_date', cp), `${cp}.trading_date`),
      generated_at: timeOrNull(has(core, 'generated_at', cp), `${cp}.generated_at`),
      ranked_count: intOrNull(opt(core, 'ranked_count'), `${cp}.ranked_count`),
      top_n: intOrNull(opt(core, 'top_n'), `${cp}.top_n`),
      rows: has(core, 'rows', cp) === null ? null : lenientList(core.rows, `${cp}.rows`, parseCoreRow, defects, looseId('symbol')),
      blank_reason: blankReasonRequired(core, cp),
    },
    gaps: parseGaps(has(o, 'gaps', path), `${path}.gaps`),
    row_defects: defects,
    cuts,
  };
}

export function parseDiscover(raw: unknown): DiscoverEnvelope {
  return parseEnvelope(raw, DISCOVER_SCHEMA.discover, parseDiscoverData);
}

// ─────────────────────────────── ui.watchlist.v1 ───────────────────────────────

export interface WatchNews {
  title: string | null;
  url: string | null;
  published_at: string | null;
  source: string | null;
  blank_reason: string | null;
}

export interface WatchDisclosure {
  event_id: string | null;
  title: string | null;
  filed_date: string | null;
  accepted_at: string | null;
  category_label: string | null;
  importance: string | null;
  risk_level: string | null;
  document_status: string | null;
  url: string | null;
  blank_reason: string | null;
}

export interface WatchRow {
  symbol: string | null;
  name: string | null;
  market: DiscoverMarket | null;
  active: boolean | null;
  registered_at: string | null;
  last_seen: string | null;
  registration_source: string | null;
  registration: { kind: string | null; codes: string[]; text: string | null };
  classification: string | null;
  action_state: string | null;
  scan_strategy: string | null;
  price: { current: number | null; change_pct: number | null; as_of: string | null; stale: boolean | null; basis: string | null };
  news: WatchNews[];
  news_count: number;
  disclosures: WatchDisclosure[];
  disclosure_count: number;
  scan: { rank: number | null; grade: string | null } | null;
  runner: RunnerJoin[] | null;
  blank_reason: string | null;
}

function parseWatchRow(value: unknown, path: string): WatchRow {
  const o = obj(value, path);
  const reg = obj(has(o, 'registration', path), `${path}.registration`);
  const rgp = `${path}.registration`;
  const price = obj(has(o, 'price', path), `${path}.price`);
  const pp = `${path}.price`;
  const market = has(o, 'market', path);
  return {
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    market: market === null ? null : oneOf(market, `${path}.market`, DISCOVER_MARKETS),
    active: boolOrNull(has(o, 'active', path), `${path}.active`),
    registered_at: dateOrNull(has(o, 'registered_at', path), `${path}.registered_at`),
    last_seen: dateOrNull(has(o, 'last_seen', path), `${path}.last_seen`),
    registration_source: strOrNull(has(o, 'registration_source', path), `${path}.registration_source`),
    registration: {
      kind: strOrNull(has(reg, 'kind', rgp), `${rgp}.kind`),
      codes: strList(has(reg, 'codes', rgp), `${rgp}.codes`),
      text: strOrNull(has(reg, 'text', rgp), `${rgp}.text`),
    },
    classification: strOrNull(has(o, 'classification', path), `${path}.classification`),
    action_state: strOrNull(has(o, 'action_state', path), `${path}.action_state`),
    scan_strategy: strOrNull(has(o, 'scan_strategy', path), `${path}.scan_strategy`),
    price: {
      current: numOrNull(has(price, 'current', pp), `${pp}.current`),
      change_pct: numOrNull(has(price, 'change_pct', pp), `${pp}.change_pct`),
      as_of: timeOrNull(has(price, 'as_of', pp), `${pp}.as_of`),
      stale: boolOrNull(has(price, 'stale', pp), `${pp}.stale`),
      basis: strOrNull(has(price, 'basis', pp), `${pp}.basis`),
    },
    news: list(has(o, 'news', path), `${path}.news`, (n, np) => {
      const no = obj(n, np);
      return {
        title: strOrNull(has(no, 'title', np), `${np}.title`),
        url: strOrNull(has(no, 'url', np), `${np}.url`),
        published_at: timeOrNull(has(no, 'published_at', np), `${np}.published_at`),
        source: strOrNull(has(no, 'source', np), `${np}.source`),
        blank_reason: blankReasonRequired(no, np),
      };
    }),
    news_count: intOrNull(has(o, 'news_count', path), `${path}.news_count`) ?? 0,
    disclosures: list(has(o, 'disclosures', path), `${path}.disclosures`, (d, dp) => {
      const dO = obj(d, dp);
      return {
        event_id: strOrNull(has(dO, 'event_id', dp), `${dp}.event_id`),
        title: strOrNull(has(dO, 'title', dp), `${dp}.title`),
        filed_date: dateOrNull(has(dO, 'filed_date', dp), `${dp}.filed_date`),
        accepted_at: timeOrNull(has(dO, 'accepted_at', dp), `${dp}.accepted_at`),
        category_label: strOrNull(has(dO, 'category_label', dp), `${dp}.category_label`),
        importance: strOrNull(has(dO, 'importance', dp), `${dp}.importance`),
        risk_level: strOrNull(has(dO, 'risk_level', dp), `${dp}.risk_level`),
        document_status: strOrNull(has(dO, 'document_status', dp), `${dp}.document_status`),
        url: strOrNull(has(dO, 'url', dp), `${dp}.url`),
        blank_reason: blankReasonRequired(dO, dp),
      };
    }),
    disclosure_count: intOrNull(has(o, 'disclosure_count', path), `${path}.disclosure_count`) ?? 0,
    scan: nullableObj(has(o, 'scan', path), `${path}.scan`, (s, sp) => ({
      rank: intOrNull(has(s, 'rank', sp), `${sp}.rank`),
      grade: strOrNull(has(s, 'grade', sp), `${sp}.grade`),
    })),
    runner: parseRunnerJoins(has(o, 'runner', path), `${path}.runner`),
    blank_reason: blankReasonRequired(o, path),
  };
}

export interface WatchlistData {
  state: SectionState;
  news: { state: SectionState; generated_at: string | null; source: string | null; failed_symbols: number | null; blank_reason: string | null };
  disclosures: { state: SectionState };
  counts: { KR: number; US: number; unknown: number } | null;
  rows: WatchRow[] | null;
  /** rows 가 null 인 사유(서버 — 관심종목 생산자 퇴역 · 러너 후보는 어디에). 옛 생산자는 null. */
  rows_blank_reason: string | null;
  runner_join_blank_reason: string | null;
  gaps: Gap[];
  row_defects: RowDefect[];
}

export type WatchlistEnvelope = Envelope<typeof DISCOVER_SCHEMA.watchlist, WatchlistData>;

export function parseWatchlist(raw: unknown): WatchlistEnvelope {
  return parseEnvelope(raw, DISCOVER_SCHEMA.watchlist, (value, path) => {
    const o = obj(value, path);
    const defects: RowDefect[] = [];
    const news = obj(has(o, 'news', path), `${path}.news`);
    const np = `${path}.news`;
    const counts = has(o, 'counts', path);
    const rows = has(o, 'rows', path);
    return {
      state: parseState(has(o, 'state', path), `${path}.state`),
      news: {
        state: parseState(has(news, 'state', np), `${np}.state`),
        generated_at: timeOrNull(has(news, 'generated_at', np), `${np}.generated_at`),
        source: strOrNull(has(news, 'source', np), `${np}.source`),
        failed_symbols: intOrNull(has(news, 'failed_symbols', np), `${np}.failed_symbols`),
        blank_reason: blankReasonRequired(news, np),
      },
      disclosures: { state: parseState(has(obj(has(o, 'disclosures', path), `${path}.disclosures`), 'state', `${path}.disclosures`), `${path}.disclosures.state`) },
      counts: nullableObj(counts, `${path}.counts`, (c, cp) => ({
        KR: intOrNull(has(c, 'KR', cp), `${cp}.KR`) ?? 0,
        US: intOrNull(has(c, 'US', cp), `${cp}.US`) ?? 0,
        unknown: intOrNull(has(c, 'unknown', cp), `${cp}.unknown`) ?? 0,
      })),
      rows: rows === null ? null : lenientList(rows, `${path}.rows`, parseWatchRow, defects, looseId('symbol')),
      rows_blank_reason: strOrNull(opt(o, 'rows_blank_reason'), `${path}.rows_blank_reason`),
      runner_join_blank_reason: strOrNull(has(o, 'runner_join_blank_reason', path), `${path}.runner_join_blank_reason`),
      gaps: parseGaps(has(o, 'gaps', path), `${path}.gaps`),
      row_defects: defects,
    };
  });
}

// ─────────────────────────────── ui.screener.v1 ───────────────────────────────

export interface Receipt {
  screener: string | null;
  hit_count: number | null;
  died_count: number | null;
  top_death_gate: string | null;
  top_death_count: number | null;
  death_gates: { gate: string | null; count: number | null }[] | null;
}

export interface Receipts {
  status: string | null;
  scanned_count: number | null;
  death_tag_count: number | null;
  unknown_tags: string[];
  scan_file: string | null;
  trading_date: string | null;
  created_at: string | null;
  rows: Receipt[];
  blank_reason: string | null;
}

export interface TagEdge {
  label: string | null;
  fdr_method: string | null;
  fdr_level: number | null;
  n_tags: number | null;
  n_tags_in_fdr_family: number | null;
  n_significant: number | null;
  significant: { tag: string | null; family: string | null; n_days: number | null; treat_n: number | null; pooled_treat_rate: number | null; pooled_control_rate: number | null; edge: number | null; q_value: number | null }[];
  file: string;
  report_date: string | null;
  blank_reason: string | null;
}

export interface FactorScreen {
  market: string | null;
  trading_date: string | null;
  generated_at: string | null;
  universe_count: number | null;
  ranked_count: number | null;
  top_n: number | null;
  weights: JsonObject | null;
  design_weight_covered: number | null;
  missing_design_axes: string[] | null;
  realized_axis_exposure: JsonObject | null;
  exclusion_top: { reason: string; count: number | null }[];
  exclusion_reason_count: number;
  rows: CoreRow[];
  file: string;
  blank_reason: string | null;
}

/** 한 조건의 판정(백엔드 커널 — 화면은 옮기기만) — `MET | NOT_MET | UNKNOWN` + 사유 문장. */
export interface GemReading {
  verdict: string;
  notes: string[];
}

export const GEM_CONDITIONS = ['quality', 'neglect', 'catalyst', 'chart'] as const;
export type GemCondition = (typeof GEM_CONDITIONS)[number];

/** 꿀종목(HIDDEN_GEM, 전략 §3-2) 입력 스냅샷과 커널 판정(계약 §17 보강 — `markets.<M>.hidden_gem`). */
export interface HiddenGem {
  snapshot: { id: string; as_of_date: string | null; produced_at: string | null; instruments: number | null };
  decision_date: string | null;
  sources: { source_id: string; status: string | null; detail: string | null }[];
  unsupported: [string, string][];
  counts: {
    instruments: number | null;
    grades: [string, number][];
    undecided: number | null;
    met_any: number | null;
    conditions: Record<GemCondition, [string, number][]>;
  };
  rows: { code: string; name: string | null; grade: string | null; met: number | null; unknown: number | null; conditions: Record<GemCondition, GemReading> }[];
  rows_total: number | null;
  open_rulings: { part: string; ruling: string }[];
  refused_files: { file: string; reason: string }[];
}

export interface ScreenerMarket {
  receipts: Receipts | null;
  receipts_blank_reason: string | null;
  tag_edge: TagEdge | null;
  tag_edge_blank_reason: string | null;
  factor_screen: FactorScreen | null;
  factor_screen_blank_reason: string | null;
  /** 서버 반영 전 응답이면 null(사유도 null). */
  hidden_gem: HiddenGem | null;
  hidden_gem_blank_reason: string | null;
}

function countPairs(value: unknown, path: string): [string, number][] {
  return Object.entries(obj(value, path)).map(([k, v]) => [k, intOrNull(v, `${path}.${k}`) ?? 0]);
}

function parseGemReading(value: unknown, path: string): GemReading {
  const o = obj(value, path);
  return { verdict: str(has(o, 'verdict', path), `${path}.verdict`), notes: strList(has(o, 'notes', path), `${path}.notes`) };
}

function parseHiddenGem(g: Obj, p: string, defects: RowDefect[]): HiddenGem {
  const snap = obj(has(g, 'snapshot', p), `${p}.snapshot`);
  const counts = obj(has(g, 'counts', p), `${p}.counts`);
  const conds = obj(has(counts, 'conditions', `${p}.counts`), `${p}.counts.conditions`);
  const conditionCounts = {} as Record<GemCondition, [string, number][]>;
  for (const c of GEM_CONDITIONS) conditionCounts[c] = countPairs(has(conds, c, `${p}.counts.conditions`), `${p}.counts.conditions.${c}`);
  return {
    snapshot: {
      id: str(has(snap, 'id', `${p}.snapshot`), `${p}.snapshot.id`),
      as_of_date: dateOrNull(has(snap, 'as_of_date', `${p}.snapshot`), `${p}.snapshot.as_of_date`),
      produced_at: timeOrNull(has(snap, 'produced_at', `${p}.snapshot`), `${p}.snapshot.produced_at`),
      instruments: intOrNull(has(snap, 'instruments', `${p}.snapshot`), `${p}.snapshot.instruments`),
    },
    decision_date: dateOrNull(has(g, 'decision_date', p), `${p}.decision_date`),
    sources: list(has(g, 'sources', p), `${p}.sources`, (x, xp) => {
      const xo = obj(x, xp);
      return {
        source_id: str(has(xo, 'source_id', xp), `${xp}.source_id`),
        status: strOrNull(has(xo, 'status', xp), `${xp}.status`),
        detail: strOrNull(has(xo, 'detail', xp), `${xp}.detail`),
      };
    }),
    unsupported: Object.entries(obj(has(g, 'unsupported', p), `${p}.unsupported`)).map(([k, v]) => [k, str(v, `${p}.unsupported.${k}`)]),
    counts: {
      instruments: intOrNull(has(counts, 'instruments', `${p}.counts`), `${p}.counts.instruments`),
      grades: countPairs(has(counts, 'grades', `${p}.counts`), `${p}.counts.grades`),
      undecided: intOrNull(has(counts, 'undecided', `${p}.counts`), `${p}.counts.undecided`),
      met_any: intOrNull(has(counts, 'met_any', `${p}.counts`), `${p}.counts.met_any`),
      conditions: conditionCounts,
    },
    rows: lenientList(
      has(g, 'rows', p),
      `${p}.rows`,
      (x, xp) => {
        const xo = obj(x, xp);
        const co = obj(has(xo, 'conditions', xp), `${xp}.conditions`);
        const conditions = {} as Record<GemCondition, GemReading>;
        for (const c of GEM_CONDITIONS) conditions[c] = parseGemReading(has(co, c, `${xp}.conditions`), `${xp}.conditions.${c}`);
        return {
          code: str(has(xo, 'code', xp), `${xp}.code`),
          name: strOrNull(has(xo, 'name', xp), `${xp}.name`),
          grade: strOrNull(has(xo, 'grade', xp), `${xp}.grade`),
          met: intOrNull(has(xo, 'met', xp), `${xp}.met`),
          unknown: intOrNull(has(xo, 'unknown', xp), `${xp}.unknown`),
          conditions,
        };
      },
      defects,
      looseId('code'),
    ),
    rows_total: intOrNull(has(g, 'rows_total', p), `${p}.rows_total`),
    open_rulings: list(has(g, 'open_rulings', p), `${p}.open_rulings`, (x, xp) => {
      const xo = obj(x, xp);
      return { part: str(has(xo, 'part', xp), `${xp}.part`), ruling: str(has(xo, 'ruling', xp), `${xp}.ruling`) };
    }),
    refused_files: list(has(g, 'refused_files', p), `${p}.refused_files`, (x, xp) => {
      const xo = obj(x, xp);
      return { file: str(has(xo, 'file', xp), `${xp}.file`), reason: str(has(xo, 'reason', xp), `${xp}.reason`) };
    }),
  };
}

export interface ScreenerData {
  markets: Record<DiscoverMarket, ScreenerMarket>;
  row_defects: RowDefect[];
}

export type ScreenerEnvelope = Envelope<typeof DISCOVER_SCHEMA.screener, ScreenerData>;

function parseScreenerMarket(o: Obj, path: string, defects: RowDefect[]): ScreenerMarket {
  return {
    receipts: nullableObj(has(o, 'receipts', path), `${path}.receipts`, (r, p) => ({
      status: strOrNull(has(r, 'status', p), `${p}.status`),
      scanned_count: intOrNull(has(r, 'scanned_count', p), `${p}.scanned_count`),
      death_tag_count: intOrNull(has(r, 'death_tag_count', p), `${p}.death_tag_count`),
      unknown_tags: strList(has(r, 'unknown_tags', p), `${p}.unknown_tags`),
      scan_file: strOrNull(has(r, 'scan_file', p), `${p}.scan_file`),
      trading_date: strOrNull(has(r, 'trading_date', p), `${p}.trading_date`),
      created_at: timeOrNull(has(r, 'created_at', p), `${p}.created_at`),
      rows: lenientList(
        has(r, 'rows', p),
        `${p}.rows`,
        (x, xp) => {
          const xo = obj(x, xp);
          const gates = has(xo, 'death_gates', xp);
          return {
            screener: strOrNull(has(xo, 'screener', xp), `${xp}.screener`),
            hit_count: intOrNull(has(xo, 'hit_count', xp), `${xp}.hit_count`),
            died_count: intOrNull(has(xo, 'died_count', xp), `${xp}.died_count`),
            top_death_gate: strOrNull(has(xo, 'top_death_gate', xp), `${xp}.top_death_gate`),
            top_death_count: intOrNull(has(xo, 'top_death_count', xp), `${xp}.top_death_count`),
            death_gates:
              gates === null
                ? null
                : list(gates, `${xp}.death_gates`, (g, gp) => {
                    const go = obj(g, gp);
                    return { gate: strOrNull(has(go, 'gate', gp), `${gp}.gate`), count: intOrNull(has(go, 'count', gp), `${gp}.count`) };
                  }),
          };
        },
        defects,
        looseId('screener'),
      ),
      blank_reason: blankReasonRequired(r, p),
    })),
    receipts_blank_reason: strOrNull(has(o, 'receipts_blank_reason', path), `${path}.receipts_blank_reason`),
    tag_edge: nullableObj(has(o, 'tag_edge', path), `${path}.tag_edge`, (t, p) => ({
      label: strOrNull(has(t, 'label', p), `${p}.label`),
      fdr_method: strOrNull(has(t, 'fdr_method', p), `${p}.fdr_method`),
      fdr_level: numOrNull(has(t, 'fdr_level', p), `${p}.fdr_level`),
      n_tags: intOrNull(has(t, 'n_tags', p), `${p}.n_tags`),
      n_tags_in_fdr_family: intOrNull(has(t, 'n_tags_in_fdr_family', p), `${p}.n_tags_in_fdr_family`),
      n_significant: intOrNull(has(t, 'n_significant', p), `${p}.n_significant`),
      significant: list(has(t, 'significant', p), `${p}.significant`, (x, xp) => {
        const xo = obj(x, xp);
        return {
          tag: strOrNull(has(xo, 'tag', xp), `${xp}.tag`),
          family: strOrNull(has(xo, 'family', xp), `${xp}.family`),
          n_days: intOrNull(has(xo, 'n_days', xp), `${xp}.n_days`),
          treat_n: intOrNull(has(xo, 'treat_n', xp), `${xp}.treat_n`),
          pooled_treat_rate: numOrNull(has(xo, 'pooled_treat_rate', xp), `${xp}.pooled_treat_rate`),
          pooled_control_rate: numOrNull(has(xo, 'pooled_control_rate', xp), `${xp}.pooled_control_rate`),
          edge: numOrNull(has(xo, 'edge', xp), `${xp}.edge`),
          q_value: numOrNull(has(xo, 'q_value', xp), `${xp}.q_value`),
        };
      }),
      file: str(has(t, 'file', p), `${p}.file`),
      report_date: dateOrNull(has(t, 'report_date', p), `${p}.report_date`),
      blank_reason: blankReasonRequired(t, p),
    })),
    tag_edge_blank_reason: strOrNull(has(o, 'tag_edge_blank_reason', path), `${path}.tag_edge_blank_reason`),
    factor_screen: nullableObj(has(o, 'factor_screen', path), `${path}.factor_screen`, (f, p) => ({
      market: strOrNull(has(f, 'market', p), `${p}.market`),
      trading_date: strOrNull(has(f, 'trading_date', p), `${p}.trading_date`),
      generated_at: timeOrNull(has(f, 'generated_at', p), `${p}.generated_at`),
      universe_count: intOrNull(has(f, 'universe_count', p), `${p}.universe_count`),
      ranked_count: intOrNull(has(f, 'ranked_count', p), `${p}.ranked_count`),
      top_n: intOrNull(has(f, 'top_n', p), `${p}.top_n`),
      weights: jsonObjectOrNull(has(f, 'weights', p), `${p}.weights`),
      design_weight_covered: numOrNull(has(f, 'design_weight_covered', p), `${p}.design_weight_covered`),
      missing_design_axes: strListOrNull(has(f, 'missing_design_axes', p), `${p}.missing_design_axes`),
      realized_axis_exposure: jsonObjectOrNull(has(f, 'realized_axis_exposure', p), `${p}.realized_axis_exposure`),
      exclusion_top: list(has(f, 'exclusion_top', p), `${p}.exclusion_top`, (x, xp) => {
        const xo = obj(x, xp);
        return { reason: str(has(xo, 'reason', xp), `${xp}.reason`), count: intOrNull(has(xo, 'count', xp), `${xp}.count`) };
      }),
      exclusion_reason_count: intOrNull(has(f, 'exclusion_reason_count', p), `${p}.exclusion_reason_count`) ?? 0,
      rows: lenientList(has(f, 'rows', p), `${p}.rows`, parseCoreRow, defects, looseId('symbol')),
      file: str(has(f, 'file', p), `${p}.file`),
      blank_reason: blankReasonRequired(f, p),
    })),
    factor_screen_blank_reason: strOrNull(has(o, 'factor_screen_blank_reason', path), `${path}.factor_screen_blank_reason`),
    hidden_gem: nullableObj(opt(o, 'hidden_gem'), `${path}.hidden_gem`, (g, p) => parseHiddenGem(g, p, defects)),
    hidden_gem_blank_reason: strOrNull(opt(o, 'hidden_gem_blank_reason'), `${path}.hidden_gem_blank_reason`),
  };
}

export function parseScreener(raw: unknown): ScreenerEnvelope {
  return parseEnvelope(raw, DISCOVER_SCHEMA.screener, (value, path) => {
    const o = obj(value, path);
    const m = obj(has(o, 'markets', path), `${path}.markets`);
    const defects: RowDefect[] = [];
    return {
      markets: {
        KR: parseScreenerMarket(obj(has(m, 'KR', `${path}.markets`), `${path}.markets.KR`), `${path}.markets.KR`, defects),
        US: parseScreenerMarket(obj(has(m, 'US', `${path}.markets`), `${path}.markets.US`), `${path}.markets.US`, defects),
      },
      row_defects: defects,
    };
  });
}
