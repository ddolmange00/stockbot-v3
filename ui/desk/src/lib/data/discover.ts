/**
 * plan/UI.md §17 시장 후보 조회 모델 v1 — 타입과 런타임 가드.
 *
 * - `ui.discover.v1`(시장 하나) = 러너의 열린 후보(`runner`, §16 어댑터 — 행마다 러너 일일 후보 기록 카드의 `candidate_grade`) · 토글 수 ·
 *   장기 편입 후보(core) · 공백. 구 Python 표시 스캔(국장 2026-10-03 동결본 · 미장 STR-25 S4)은 원천이 아니다(③, 리드 6e
 *   2026-10-14) — 스캔 머리·깔때기·스캔 행·면·러너 조인은 계약에 없다(`source.kind = "RUNTIME"`).
 * - `ui.screener.v1`(태그 edge · 꿀종목 표 하나 — 시장마다 최신 `scrin_honey` 판정 회차의 회사 등급 S 종목에 러너 사실(후보 카드 ·
 *   보유 · C·D 이름)을 서버가 겹친 것(honey.2026-10-26.1, 정민님 10-26 "꿀종목 = 회사순위와 같은 개념, 하나로"). 옛 4그룹
 *   (꿀종목 · 실적·재무 · 촉매 · 팩터 상위) · 회사순위 칸 · 4조건 판정은 퇴역했다. 검색식 통과·탈락 지점은 러너 기록
 *   `ui.runtime_candidate.v1` 에). 퇴역한 관심종목 모델
 *   `ui.watchlist.v1` 은 서버와 함께 지웠다(FIX-1021 B6 — 관심 목록은 C10 원장 `ui.interest_list.v1`).
 * - §14–§16 규칙 그대로: 모르는 값은 `null` + 사유(가드는 null 을 0·빈 목록으로 바꾸지 않는다), 시각은 RFC3339 UTC, 날짜는
 *   "YYYY-MM-DD", 행 결함은 그 행만 뺀다(`lenientList`).
 */
import {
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
  oneOfOrNull,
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
import { parseRunnerCandidateRow, parseRunnerLanes, parseRuntimeSource, type RunnerCandidateRow, type RunnerLane, type RuntimeSource } from './runtime';

export const DISCOVER_SCHEMA = {
  discover: 'ui.discover.v1',
  screener: 'ui.screener.v1',
  screenerRows: 'ui.screener_rows.v1',
  runnerRows: 'ui.runner_rows.v1',
} as const;

export const DISCOVER_MARKETS = ['KR', 'US'] as const;
export type DiscoverMarket = (typeof DISCOVER_MARKETS)[number];

// ─────────────────────────────── 공통 부품 ───────────────────────────────

function strList(value: unknown, path: string): string[] {
  return list(value, path, (v, p) => str(v, p));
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

/**
 * `ui.runner_rows.v1` 한 쪽 — 러너의 그 시장 열린 후보 전부(주제 `ui.discover.v1` 은 최근 200건만 — 2026-10-26 미장 4,658건 중
 * 200건). 순서는 러너 그대로(발견 늦은 순). 러너를 못 읽으면 행 없음 + `blank_reason`. 워커가 쪽을 다 받아 행을 이어 붙인다.
 */
export interface RunnerRowsData {
  market: DiscoverMarket;
  rows: RunnerCandidateRow[];
  blank_reason: string | null;
  page: { offset: number; count: number; total: number; next_offset: number | null; snapshot: string };
  row_defects: RowDefect[];
}
export type RunnerRowsEnvelope = Envelope<typeof DISCOVER_SCHEMA.runnerRows, RunnerRowsData>;

export function parseRunnerRows(raw: unknown): RunnerRowsEnvelope {
  return parseEnvelope(raw, DISCOVER_SCHEMA.runnerRows, (value, path) => {
    const o = obj(value, path);
    const defects: RowDefect[] = [];
    const po = obj(has(o, 'page', path), `${path}.page`);
    const n = (k: string) => intOrNull(has(po, k, `${path}.page`), `${path}.page.${k}`) ?? 0;
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, DISCOVER_MARKETS),
      rows: lenientList(has(o, 'rows', path), `${path}.rows`, parseRunnerCandidateRow, defects, looseId('candidate_id')),
      blank_reason: blankReasonRequired(o, path),
      page: {
        offset: n('offset'),
        count: n('count'),
        total: n('total'),
        next_offset: intOrNull(opt(po, 'next_offset'), `${path}.page.next_offset`),
        snapshot: str(has(po, 'snapshot', `${path}.page`), `${path}.page.snapshot`),
      },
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

/**
 * 꿀종목 상태(서버 `status` — 러너 사실을 겹친 것, 서버 순서 = 이 순서): 후보 = 러너 최근 세션 `candidate_day` 의 A·B 카드 ·
 * 보유 = 그 종목의 열린 포지션 · 셋업 있음·등급 미달 = 그 세션 `candidate_day_names` 의 C·D · 셋업 대기 = 어느 것도 아님.
 */
export const HONEY_STATUSES = ['CANDIDATE', 'HELD', 'SETUP_BELOW', 'WAITING'] as const;
export type HoneyStatus = (typeof HONEY_STATUSES)[number];

/** 꼬리표(행 `tags` 키 — S2 측정 셋업 표지: 싸다 `CHEAP_Q` · 눌림 대기 `UP_COOL` · 고점 근접 `NEAR`). */
export const HONEY_TAGS = ['cheap', 'pullback', 'near_high'] as const;
export type HoneyTag = (typeof HONEY_TAGS)[number];

/** 꼬리표 수(`counts.tags`)의 키 — 행 키의 대문자. */
export const HONEY_TAG_COUNT_KEY: Record<HoneyTag, string> = { cheap: 'CHEAP', pullback: 'PULLBACK', near_high: 'NEAR_HIGH' };

/** 회사 항목 하나(`honey_card` 의 항목): f = 0..1(모르면 null + 원인 코드 `STORY_CAUSES` · `honey::ITEM_CAUSES`). */
export interface HoneyItem {
  id: string;
  f: number | null;
  /** 서버 판정 말(포화 · 강함 · 양호 · 보통 · 약함 — 종목 등급 사다리, 11-02). 이전 서버는 키 없음 = null. */
  word: string | null;
  cause: string | null;
}

/** 꿀종목 한 행 — 서버(`scrin_honey` 판정 행 + 러너 사실)를 옮긴 것. 화면은 점수 · 등급 · 상태를 만들지 않는다. */
export interface DiscoverRow {
  code: string;
  name: string | null;
  sector: string | null;
  /** 회사 점수 0..1(`score_ppm` ÷ 10⁶ — 서버가 둘 다 싣는다). */
  score: number | null;
  score_ppm: number | null;
  /** 종목 등급 사다리(S ≥ 0.75 · A ≥ 0.55 · B ≥ 0.35 · C) — 꿀종목 = S. */
  grade: string | null;
  /** 아는 항목 가중 ÷ 전체 가중. */
  coverage: number | null;
  items: HoneyItem[];
  /** 꼬리표 — true 만 표지, false · null 은 표지 없음. */
  tags: Record<HoneyTag, boolean | null>;
  /** (종가 ÷ SMA200 − 1) × 100. */
  ext200_pct: number | null;
  /** (종가 ÷ 252봉 최고 종가 − 1) × 100. */
  off_high_pct: number | null;
  /** null = 러너 사실을 읽지 못함(사유 `reasons.status`) — 셋업 대기로 바꾸지 않는다. */
  status: HoneyStatus | null;
  /** 후보 · 셋업 있음·등급 미달일 때 러너 카드의 등급 · 전략(`id@버전`) · 셋업. */
  card_grade: string | null;
  strategy: string | null;
  setup: string | null;
  /** 지금 이어진 편입의 첫 세션(YYYY-MM-DD)과 그날부터 판정 세션까지 센 날 수. */
  since: string | null;
  days: number | null;
  /** 칸 사유(서버 문장) — 키 = 칸 이름. */
  reasons: Record<string, string>;
}

/** `markets.<M>.discover` — 꿀종목(회사 등급 S) 표: 그 시장 최신 `scrin_honey` 판정 회차 + 러너 사실(CONTRACT honey §3). */
export interface DiscoverTable {
  /** 판정 규칙(`honey.2026-10-26.1`). */
  rule: string | null;
  /** 판정한 세션(YYYY-MM-DD). */
  session: string | null;
  /** 판정 행의 available_at. */
  produced_at: string | null;
  counts: {
    names: number | null;
    scored: number | null;
    listed: number | null;
    /** 등급별 수(서버 순서 — S · A · B · C). */
    grades: [string, number | null][];
    status: Record<HoneyStatus, number | null>;
    tags: Record<HoneyTag, number | null>;
  };
  /** 서버가 선언한 공백(값이 없는 칸과 사유). 없으면 빈 목록. */
  gaps: Gap[];
  /** 블록 칸의 `<칸>_blank_reason` 문장들. */
  reasons: Record<string, string>;
  rows: DiscoverRow[];
  rows_truncated: boolean;
  rows_total_count: number | null;
  /**
   * 행은 주제 밖에서 쪽으로(2026-10-26 — 1MB 주제 봉투가 국장 1,256행 중 200행만 싣던 것): 행 수와 이 빌드의 `snapshot`.
   * 화면은 `GET /api/v1/screener/rows`(`ui.screener_rows.v1`)로 행을 받는다. 옛 서버(행이 주제 안)면 null.
   */
  rows_paged: { total: number; snapshot: string } | null;
}

export interface ScreenerMarket {
  tag_edge: TagEdge | null;
  tag_edge_blank_reason: string | null;
  discover: DiscoverTable | null;
  discover_blank_reason: string | null;
}

/** 코드별 수(서버 키 순서 그대로) — 모르는 수(null)는 0 으로 바꾸지 않는다. */
function countPairs(value: unknown, path: string): [string, number | null][] {
  return Object.entries(obj(value, path)).map(([k, v]) => [k, intOrNull(v, `${path}.${k}`)]);
}

/** 객체의 `<칸>_blank_reason` 문장들(응답 입구에서 이미 문장) — 키 = 칸 이름. */
function rowReasons(o: Obj, path: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(o)) {
    if (k.endsWith('_blank_reason') && v !== null) out[k.slice(0, -'_blank_reason'.length)] = str(v, `${path}.${k}`);
  }
  return out;
}

/** 0..1 비율(점수 · f · 범위) — 밖이면 계약 위반(화면이 잘라 맞추지 않는다). */
function unitOrNull(value: unknown, path: string): number | null {
  const n = numOrNull(value, path);
  if (n !== null && (n < 0 || n > 1)) fail(path, '0..1 비율 또는 null', value);
  return n;
}

function parseHoneyItem(value: unknown, path: string): HoneyItem {
  const o = obj(value, path);
  return {
    id: str(has(o, 'id', path), `${path}.id`),
    f: unitOrNull(has(o, 'f', path), `${path}.f`),
    word: strOrNull(opt(o, 'word'), `${path}.word`),
    cause: strOrNull(has(o, 'cause', path), `${path}.cause`),
  };
}

function parseDiscoverRow(value: unknown, path: string): DiscoverRow {
  const o = obj(value, path);
  const t = obj(has(o, 'tags', path), `${path}.tags`);
  const tags = {} as Record<HoneyTag, boolean | null>;
  for (const k of HONEY_TAGS) tags[k] = boolOrNull(has(t, k, `${path}.tags`), `${path}.tags.${k}`);
  return {
    code: str(has(o, 'code', path), `${path}.code`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    sector: strOrNull(has(o, 'sector', path), `${path}.sector`),
    score: unitOrNull(has(o, 'score', path), `${path}.score`),
    score_ppm: intOrNull(has(o, 'score_ppm', path), `${path}.score_ppm`),
    grade: oneOfOrNull(has(o, 'grade', path), `${path}.grade`, ['S', 'A', 'B', 'C'] as const),
    coverage: unitOrNull(has(o, 'coverage', path), `${path}.coverage`),
    items: list(has(o, 'items', path), `${path}.items`, parseHoneyItem),
    tags,
    ext200_pct: numOrNull(has(o, 'ext200_pct', path), `${path}.ext200_pct`),
    off_high_pct: numOrNull(has(o, 'off_high_pct', path), `${path}.off_high_pct`),
    status: oneOfOrNull(has(o, 'status', path), `${path}.status`, HONEY_STATUSES),
    card_grade: strOrNull(has(o, 'card_grade', path), `${path}.card_grade`),
    strategy: strOrNull(has(o, 'strategy', path), `${path}.strategy`),
    setup: strOrNull(has(o, 'setup', path), `${path}.setup`),
    since: dateOrNull(has(o, 'since', path), `${path}.since`),
    days: intOrNull(has(o, 'days', path), `${path}.days`),
    reasons: rowReasons(o, path),
  };
}

function parseDiscoverTable(d: Obj, p: string, defects: RowDefect[]): DiscoverTable {
  const counts = obj(has(d, 'counts', p), `${p}.counts`);
  const cp = `${p}.counts`;
  const st = obj(has(counts, 'status', cp), `${cp}.status`);
  const tg = obj(has(counts, 'tags', cp), `${cp}.tags`);
  const status = {} as Record<HoneyStatus, number | null>;
  for (const k of HONEY_STATUSES) status[k] = intOrNull(has(st, k, `${cp}.status`), `${cp}.status.${k}`);
  const tags = {} as Record<HoneyTag, number | null>;
  for (const k of HONEY_TAGS) tags[k] = intOrNull(has(tg, HONEY_TAG_COUNT_KEY[k], `${cp}.tags`), `${cp}.tags.${HONEY_TAG_COUNT_KEY[k]}`);
  const gaps = opt(d, 'gaps');
  const rows = has(d, 'rows', p);
  return {
    rule: strOrNull(has(d, 'rule', p), `${p}.rule`),
    session: dateOrNull(has(d, 'session', p), `${p}.session`),
    produced_at: timeOrNull(has(d, 'produced_at', p), `${p}.produced_at`),
    counts: {
      names: intOrNull(has(counts, 'names', cp), `${cp}.names`),
      scored: intOrNull(has(counts, 'scored', cp), `${cp}.scored`),
      listed: intOrNull(has(counts, 'listed', cp), `${cp}.listed`),
      grades: countPairs(has(counts, 'grades', cp), `${cp}.grades`),
      status,
      tags,
    },
    gaps: gaps === null ? [] : parseGaps(gaps, `${p}.gaps`),
    reasons: rowReasons(d, p),
    rows: lenientList(rows, `${p}.rows`, parseDiscoverRow, defects, looseId('code')),
    // 1 MB 봉투가 행을 잘랐으면 서버가 남긴 표지(envelope fit) — 화면은 잘림을 숨기지 않는다.
    rows_truncated: opt(d, 'rows_truncated') === true,
    rows_total_count: intOrNull(opt(d, 'rows_total_count'), `${p}.rows_total_count`),
    rows_paged: (() => {
      const v = opt(d, 'rows_paged');
      if (v === null || v === undefined) return null;
      const o = obj(v, `${p}.rows_paged`);
      const total = intOrNull(has(o, 'total', `${p}.rows_paged`), `${p}.rows_paged.total`);
      return { total: total ?? 0, snapshot: str(has(o, 'snapshot', `${p}.rows_paged`), `${p}.rows_paged.snapshot`) };
    })(),
  };
}

/** `ui.screener_rows.v1` 한 쪽 — 꿀종목 행(서버 순서)과 쪽 정보. 워커가 쪽을 다 받아 행을 이어 붙인다. */
export interface ScreenerRowsData {
  market: DiscoverMarket;
  rows: DiscoverRow[];
  page: { offset: number; count: number; total: number; next_offset: number | null; snapshot: string };
  row_defects: RowDefect[];
}
export type ScreenerRowsEnvelope = Envelope<typeof DISCOVER_SCHEMA.screenerRows, ScreenerRowsData>;

export function parseScreenerRows(raw: unknown): ScreenerRowsEnvelope {
  return parseEnvelope(raw, DISCOVER_SCHEMA.screenerRows, (value, path) => {
    const o = obj(value, path);
    const defects: RowDefect[] = [];
    const po = obj(has(o, 'page', path), `${path}.page`);
    const n = (k: string) => intOrNull(has(po, k, `${path}.page`), `${path}.page.${k}`) ?? 0;
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, DISCOVER_MARKETS),
      rows: lenientList(has(o, 'rows', path), `${path}.rows`, parseDiscoverRow, defects, looseId('code')),
      page: {
        offset: n('offset'),
        count: n('count'),
        total: n('total'),
        next_offset: intOrNull(opt(po, 'next_offset'), `${path}.page.next_offset`),
        snapshot: str(has(po, 'snapshot', `${path}.page`), `${path}.page.snapshot`),
      },
      row_defects: defects,
    };
  });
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
