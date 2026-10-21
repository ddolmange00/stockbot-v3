/**
 * plan/UI.md §17 시장 후보 조회 모델 v1 — 타입과 런타임 가드.
 *
 * - `ui.discover.v1`(시장 하나) = 러너의 열린 후보(`runner`, §16 어댑터 — 행마다 러너가 다시 적은 `candidate_grade`) · 토글 수 ·
 *   장기 편입 후보(core) · 공백. 구 Python 표시 스캔(국장 2026-10-03 동결본 · 미장 STR-25 S4)은 원천이 아니다(③, 리드 6e
 *   2026-10-14) — 스캔 머리·깔때기·스캔 행·면·러너 조인은 계약에 없다(`source.kind = "RUNTIME"`).
 * - `ui.watchlist.v1`(퇴역 관심종목의 뉴스·공시 머리 + 러너 사실) · `ui.screener.v1`(태그 edge · 종목 발굴 표 하나 — 꿀종목
 *   커널 판정과 팩터 스크린을 서버가 합친 것(FIX-1021 B5). 검색식 영수증은 퇴역 스캔의 산출물이라 없다. 검색식 통과·탈락 지점은
 *   러너 기록 `ui.runtime_candidate.v1` 에).
 * - §14–§16 규칙 그대로: 모르는 값은 `null` + 사유(가드는 null 을 0·빈 목록으로 바꾸지 않는다), 시각은 RFC3339 UTC, 날짜는
 *   "YYYY-MM-DD", 행 결함은 그 행만 뺀다(`lenientList`).
 * - 관심종목 행의 `runner` 는 `null`(러너 원천을 못 읽음 — 모름)과 `[]`(러너가 이 종목을 후보로 들고 있지 않음)가 다르다.
 */
import {
  blankReasonRequired,
  boolOrNull,
  dateOrNull,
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
import { parseRunnerCandidateRow, parseRunnerLanes, parseRuntimeSource, type RunnerCandidateRow, type RunnerLane, type RuntimeSource } from './runtime';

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

/** 러너가 같은 종목에 대해 가진 사실(§17 관심종목 행 `runner[]`). */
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
}

function parseCoreRow(value: unknown, path: string): CoreRow {
  const o = obj(value, path);
  return {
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

/**
 * 러너 발굴 블록 — 러너의 그 시장 열린 후보(발견 늦은 순 = 러너 결정 시각, 순위가 아니다 · 200 상한). 행 = §16 Z4 행 +
 * `current`·`distance` + `candidate_grade`. 러너 원천을 못 읽으면 `lanes`·`rows` 가 null + `blank_reason`.
 */
export interface RunnerBlock {
  runtime_source: RuntimeSource;
  lanes: RunnerLane[] | null;
  rows: RunnerCandidateRow[] | null;
  blank_reason: string | null;
}

export interface DiscoverData {
  market: DiscoverMarket;
  /** 토글 수 — 러너의 그 시장 열린 후보 수(러너 원천을 못 읽으면 null). */
  counts: Record<DiscoverMarket, { runner: number | null }>;
  runner: RunnerBlock;
  core: CoreBlock;
  gaps: Gap[];
  row_defects: RowDefect[];
  cuts: ListCut[];
}

export type DiscoverEnvelope = Envelope<typeof DISCOVER_SCHEMA.discover, DiscoverData>;

function parseDiscoverData(value: unknown, path: string): DiscoverData {
  const o = obj(value, path);
  const defects: RowDefect[] = [];
  const cuts: ListCut[] = [];
  const counts = obj(has(o, 'counts', path), `${path}.counts`);
  const countOf = (m: DiscoverMarket) => {
    const c = obj(has(counts, m, `${path}.counts`), `${path}.counts.${m}`);
    return { runner: intOrNull(has(c, 'runner', `${path}.counts.${m}`), `${path}.counts.${m}.runner`) };
  };
  const runner = obj(has(o, 'runner', path), `${path}.runner`);
  const rp = `${path}.runner`;
  const runnerRows = has(runner, 'rows', rp);
  if (runnerRows !== null) listCut(runner, 'rows', rp, Array.isArray(runnerRows) ? runnerRows.length : 0, cuts);
  const core = obj(has(o, 'core', path), `${path}.core`);
  const cp = `${path}.core`;
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, DISCOVER_MARKETS),
    counts: { KR: countOf('KR'), US: countOf('US') },
    runner: {
      runtime_source: parseRuntimeSource(has(runner, 'runtime_source', rp), `${rp}.runtime_source`),
      lanes: parseRunnerLanes(has(runner, 'lanes', rp), `${rp}.lanes`),
      rows: runnerRows === null ? null : lenientList(runnerRows, `${rp}.rows`, parseRunnerCandidateRow, defects, looseId('candidate_id')),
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

/** 조건 하나의 부분(백엔드 커널 `accumulate::Part` — 화면은 옮기기만): 값 · 원천 · 기준일. */
export interface GemPart {
  id: string;
  part: string;
  verdict: string;
  value: string;
  inputs: string[];
  source: string;
  /** 원천이 덮는 마지막 날 — 없으면 서버가 키를 빼서 보낸다(null 아님). */
  as_of: string | null;
}

/** 한 조건: 충족이면 충족시킨 부분들(근거), 아니면 미충족·판정 불가 부분들. */
export interface GemCell {
  verdict: string;
  parts: GemPart[];
}

export const GEM_CONDITIONS = ['quality', 'neglect', 'catalyst', 'chart'] as const;
export type GemCondition = (typeof GEM_CONDITIONS)[number];

/** 종목 발굴 그룹(서버 코드 그대로 — `discover::GROUPS`). */
export const DISCOVER_GROUPS = ['HIDDEN_GEM', 'QUALITY', 'CATALYST', 'FACTOR_TOP'] as const;

/** 팩터 스크린 칸: 순위 · 점수 · 생산자 원값(팩터 상위 행만 축 값·백분위 전부). */
export interface FactorCell {
  position: number | null;
  composite_score: number | null;
  trading_date: string | null;
  flags: string[];
  close: number | null;
  close_date: string | null;
  fiscal_period_end: string | null;
  /** 국장 억원 · 미장 USD — 시장에 없는 칸은 undefined. */
  market_cap_100m?: number | null;
  market_cap_usd?: number | null;
  median_turnover_krw?: number | null;
  median_dollar_volume_usd?: number | null;
  family_scores: JsonObject | null;
  axis_values: JsonObject | null;
  axis_percentiles: JsonObject | null;
}

export interface DiscoverRow {
  code: string;
  name: string | null;
  sector: string | null;
  groups: string[];
  catalyst_kinds: string[];
  /** 커널 등급(A·B·C) — 판정 안 된 조건이 바꿀 수 있으면 null. */
  grade: string | null;
  met: number | null;
  unknown: number | null;
  conditions: Record<GemCondition, GemCell> | null;
  factor: FactorCell | null;
  /** 칸 사유(서버 문장) — 키 = 칸 이름. */
  reasons: Record<string, string>;
}

/** `markets.<M>.discover` — 꿀종목 판정과 팩터 스크린을 서버가 합친 종목 발굴 표. */
export interface DiscoverTable {
  hidden_gem: { id: string; as_of_date: string | null; produced_at: string | null; instruments: number | null; decision_date: string | null } | null;
  hidden_gem_blank_reason: string | null;
  core_screen: {
    trading_date: string | null;
    generated_at: string | null;
    universe_count: number | null;
    ranked_count: number | null;
    weights: JsonObject | null;
    design_weight_covered: number | null;
    missing_design_axes: string[] | null;
    exclusion_top: { reason: string; count: number | null }[];
    file: string;
  } | null;
  core_screen_blank_reason: string | null;
  chart_batch: { status: string; judged_on: string | null; instruments: number | null; reason: string | null; failures: string[] };
  factor_top: number | null;
  sources: { source_id: string; status: string | null; detail: string | null }[];
  unsupported: [string, string][];
  refused_files: { file: string; reason: string }[];
  counts: { listed: number | null; rows: number | null; groups: [string, number][]; grades: [string, number][]; decided_none: number | null };
  undecided: { count: number | null; top_input: string | null; top_input_words: string | null; top_input_count: number | null; line: string };
  rows: DiscoverRow[];
  rows_truncated: boolean;
  rows_total_count: number | null;
}

export interface ScreenerMarket {
  tag_edge: TagEdge | null;
  tag_edge_blank_reason: string | null;
  discover: DiscoverTable | null;
  discover_blank_reason: string | null;
}

function countPairs(value: unknown, path: string): [string, number][] {
  return Object.entries(obj(value, path)).map(([k, v]) => [k, intOrNull(v, `${path}.${k}`) ?? 0]);
}

function parseGemPart(value: unknown, path: string): GemPart {
  const o = obj(value, path);
  return {
    id: str(has(o, 'id', path), `${path}.id`),
    part: str(has(o, 'part', path), `${path}.part`),
    verdict: str(has(o, 'verdict', path), `${path}.verdict`),
    value: str(has(o, 'value', path), `${path}.value`),
    inputs: strList(has(o, 'inputs', path), `${path}.inputs`),
    source: str(has(o, 'source', path), `${path}.source`),
    as_of: dateOrNull(opt(o, 'as_of'), `${path}.as_of`),
  };
}

function parseGemCell(value: unknown, path: string): GemCell {
  const o = obj(value, path);
  return { verdict: str(has(o, 'verdict', path), `${path}.verdict`), parts: list(has(o, 'parts', path), `${path}.parts`, parseGemPart) };
}

function parseFactorCell(f: Obj, p: string): FactorCell {
  const cell: FactorCell = {
    position: intOrNull(has(f, 'position', p), `${p}.position`),
    composite_score: numOrNull(has(f, 'composite_score', p), `${p}.composite_score`),
    trading_date: dateOrNull(has(f, 'trading_date', p), `${p}.trading_date`),
    flags: strList(has(f, 'flags', p), `${p}.flags`),
    close: numOrNull(has(f, 'close', p), `${p}.close`),
    close_date: strOrNull(has(f, 'close_date', p), `${p}.close_date`),
    fiscal_period_end: strOrNull(has(f, 'fiscal_period_end', p), `${p}.fiscal_period_end`),
    family_scores: jsonObjectOrNull(opt(f, 'family_scores'), `${p}.family_scores`),
    axis_values: jsonObjectOrNull(opt(f, 'axis_values'), `${p}.axis_values`),
    axis_percentiles: jsonObjectOrNull(opt(f, 'axis_percentiles'), `${p}.axis_percentiles`),
  };
  for (const k of ['market_cap_100m', 'market_cap_usd', 'median_turnover_krw', 'median_dollar_volume_usd'] as const) {
    if (Object.hasOwn(f, k)) cell[k] = numOrNull(f[k], `${p}.${k}`);
  }
  return cell;
}

/** 행의 `<칸>_blank_reason` 문장들(응답 입구에서 이미 문장). */
function rowReasons(o: Obj, path: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(o)) {
    if (k.endsWith('_blank_reason') && v !== null) out[k.slice(0, -'_blank_reason'.length)] = str(v, `${path}.${k}`);
  }
  return out;
}

function parseDiscoverRow(value: unknown, path: string): DiscoverRow {
  const o = obj(value, path);
  const co = has(o, 'conditions', path);
  let conditions: Record<GemCondition, GemCell> | null = null;
  if (co !== null) {
    const c = obj(co, `${path}.conditions`);
    conditions = {} as Record<GemCondition, GemCell>;
    for (const k of GEM_CONDITIONS) conditions[k] = parseGemCell(has(c, k, `${path}.conditions`), `${path}.conditions.${k}`);
  }
  return {
    code: str(has(o, 'code', path), `${path}.code`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    sector: strOrNull(has(o, 'sector', path), `${path}.sector`),
    groups: strList(has(o, 'groups', path), `${path}.groups`),
    catalyst_kinds: strList(has(o, 'catalyst_kinds', path), `${path}.catalyst_kinds`),
    grade: strOrNull(has(o, 'grade', path), `${path}.grade`),
    met: intOrNull(has(o, 'met', path), `${path}.met`),
    unknown: intOrNull(has(o, 'unknown', path), `${path}.unknown`),
    conditions,
    factor: nullableObj(has(o, 'factor', path), `${path}.factor`, parseFactorCell),
    reasons: rowReasons(o, path),
  };
}

function parseDiscoverTable(d: Obj, p: string, defects: RowDefect[]): DiscoverTable {
  const counts = obj(has(d, 'counts', p), `${p}.counts`);
  const und = obj(has(d, 'undecided', p), `${p}.undecided`);
  const chart = obj(has(d, 'chart_batch', p), `${p}.chart_batch`);
  const rows = has(d, 'rows', p);
  return {
    hidden_gem: nullableObj(has(d, 'hidden_gem', p), `${p}.hidden_gem`, (g, gp) => ({
      id: str(has(g, 'id', gp), `${gp}.id`),
      as_of_date: dateOrNull(has(g, 'as_of_date', gp), `${gp}.as_of_date`),
      produced_at: timeOrNull(has(g, 'produced_at', gp), `${gp}.produced_at`),
      instruments: intOrNull(has(g, 'instruments', gp), `${gp}.instruments`),
      decision_date: dateOrNull(has(g, 'decision_date', gp), `${gp}.decision_date`),
    })),
    hidden_gem_blank_reason: strOrNull(opt(d, 'hidden_gem_blank_reason'), `${p}.hidden_gem_blank_reason`),
    core_screen: nullableObj(has(d, 'core_screen', p), `${p}.core_screen`, (c, cp) => ({
      trading_date: dateOrNull(has(c, 'trading_date', cp), `${cp}.trading_date`),
      generated_at: timeOrNull(has(c, 'generated_at', cp), `${cp}.generated_at`),
      universe_count: intOrNull(has(c, 'universe_count', cp), `${cp}.universe_count`),
      ranked_count: intOrNull(has(c, 'ranked_count', cp), `${cp}.ranked_count`),
      weights: jsonObjectOrNull(has(c, 'weights', cp), `${cp}.weights`),
      design_weight_covered: numOrNull(has(c, 'design_weight_covered', cp), `${cp}.design_weight_covered`),
      missing_design_axes: strListOrNull(has(c, 'missing_design_axes', cp), `${cp}.missing_design_axes`),
      exclusion_top:
        has(c, 'exclusion_top', cp) === null
          ? []
          : list(c.exclusion_top, `${cp}.exclusion_top`, (x, xp) => {
              const xo = obj(x, xp);
              return { reason: str(has(xo, 'reason', xp), `${xp}.reason`), count: intOrNull(has(xo, 'count', xp), `${xp}.count`) };
            }),
      file: str(has(c, 'file', cp), `${cp}.file`),
    })),
    core_screen_blank_reason: strOrNull(opt(d, 'core_screen_blank_reason'), `${p}.core_screen_blank_reason`),
    chart_batch: {
      status: str(has(chart, 'status', `${p}.chart_batch`), `${p}.chart_batch.status`),
      judged_on: dateOrNull(has(chart, 'judged_on', `${p}.chart_batch`), `${p}.chart_batch.judged_on`),
      instruments: intOrNull(has(chart, 'instruments', `${p}.chart_batch`), `${p}.chart_batch.instruments`),
      reason: strOrNull(opt(chart, 'reason') ?? opt(chart, 'judged_on_blank_reason'), `${p}.chart_batch.reason`),
      failures: opt(chart, 'failures') === null ? [] : strList(chart.failures, `${p}.chart_batch.failures`),
    },
    factor_top: intOrNull(has(d, 'factor_top', p), `${p}.factor_top`),
    sources: list(has(d, 'sources', p), `${p}.sources`, (x, xp) => {
      const xo = obj(x, xp);
      return {
        source_id: str(has(xo, 'source_id', xp), `${xp}.source_id`),
        status: strOrNull(has(xo, 'status', xp), `${xp}.status`),
        detail: strOrNull(has(xo, 'detail', xp), `${xp}.detail`),
      };
    }),
    unsupported: Object.entries(obj(has(d, 'unsupported', p), `${p}.unsupported`)).map(([k, v]) => [k, str(v, `${p}.unsupported.${k}`)]),
    refused_files: list(has(d, 'refused_files', p), `${p}.refused_files`, (x, xp) => {
      const xo = obj(x, xp);
      return { file: str(has(xo, 'file', xp), `${xp}.file`), reason: str(has(xo, 'reason', xp), `${xp}.reason`) };
    }),
    counts: {
      listed: intOrNull(has(counts, 'listed', `${p}.counts`), `${p}.counts.listed`),
      rows: intOrNull(has(counts, 'rows', `${p}.counts`), `${p}.counts.rows`),
      groups: countPairs(has(counts, 'groups', `${p}.counts`), `${p}.counts.groups`),
      grades: countPairs(has(counts, 'grades', `${p}.counts`), `${p}.counts.grades`),
      decided_none: intOrNull(has(counts, 'decided_none', `${p}.counts`), `${p}.counts.decided_none`),
    },
    undecided: {
      count: intOrNull(has(und, 'count', `${p}.undecided`), `${p}.undecided.count`),
      top_input: strOrNull(has(und, 'top_input', `${p}.undecided`), `${p}.undecided.top_input`),
      top_input_words: strOrNull(has(und, 'top_input_words', `${p}.undecided`), `${p}.undecided.top_input_words`),
      top_input_count: intOrNull(has(und, 'top_input_count', `${p}.undecided`), `${p}.undecided.top_input_count`),
      line: str(has(und, 'line', `${p}.undecided`), `${p}.undecided.line`),
    },
    rows: lenientList(rows, `${p}.rows`, parseDiscoverRow, defects, looseId('code')),
    // 1 MB 봉투가 행을 잘랐으면 서버가 남긴 표지(envelope fit) — 화면은 잘림을 숨기지 않는다.
    rows_truncated: opt(d, 'rows_truncated') === true,
    rows_total_count: intOrNull(opt(d, 'rows_total_count'), `${p}.rows_total_count`),
  };
}

export interface ScreenerData {
  markets: Record<DiscoverMarket, ScreenerMarket>;
  row_defects: RowDefect[];
}

export type ScreenerEnvelope = Envelope<typeof DISCOVER_SCHEMA.screener, ScreenerData>;

function parseScreenerMarket(o: Obj, path: string, defects: RowDefect[]): ScreenerMarket {
  return {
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
    discover: nullableObj(has(o, 'discover', path), `${path}.discover`, (d, p) => parseDiscoverTable(d, p, defects)),
    discover_blank_reason: strOrNull(has(o, 'discover_blank_reason', path), `${path}.discover_blank_reason`),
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
