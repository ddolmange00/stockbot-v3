/**
 * plan/UI.md §17 시장 후보 조회 모델 v1 — 타입과 런타임 가드.
 *
 * - `ui.discover.v1`(시장 하나) = 러너의 열린 후보(`runner`, §16 어댑터 — 행마다 러너가 다시 적은 `candidate_grade`) · 토글 수 ·
 *   장기 편입 후보(core) · 공백. 구 Python 표시 스캔(국장 2026-10-03 동결본 · 미장 STR-25 S4)은 원천이 아니다(③, 리드 6e
 *   2026-10-14) — 스캔 머리·깔때기·스캔 행·면·러너 조인은 계약에 없다(`source.kind = "RUNTIME"`).
 * - `ui.watchlist.v1`(퇴역 관심종목의 뉴스·공시 머리 + 러너 사실) · `ui.screener.v1`(태그 edge · 팩터 스크린 · 꿀종목 — 검색식
 *   영수증은 퇴역 스캔의 산출물이라 없다. 검색식 통과·탈락 지점은 러너 기록 `ui.runtime_candidate.v1` 에).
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
  /** 회사 순위(옛 검색식·태그) 팩터 스크린 행만. */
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
