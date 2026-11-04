/**
 * plan/UI.md §19 종목분석 조회 모델 v1 — 타입과 런타임 가드(요청 때 읽는 모델).
 *
 * - `ui.instrument_overview.v1`(저장 분석 정본, 탭별 `section`) · `ui.instrument_chart.v1`(lake 완료 일봉) ·
 *   `ui.runtime_instrument.v1`(러너 사실) · `ui.symbol_quick.v1`(P-01 한 번 요청) · `ui.company_research_history.v1`(보존 원 판본).
 * - 생산자 구획 값(`Block.value`)은 형식이 생산자마다 달라 JSON 그대로 받는다 — 화면은 구조 렌더러와 이 파일이 이름 붙인 필드로만
 *   그린다. 값을 모르면 서버가 `null` + 사유(`blank_reason`)를 보낸다. 가드는 null 을 0·빈 목록으로 바꾸지 않는다.
 * - 러너 행(후보·미진입·포지션)은 §16 가드(runtime.ts)를 그대로 쓴다. 공시·뉴스 행은 §15 사건 가드(briefing.ts)를 그대로 쓴다.
 */
import { NAME_STATUSES, type NameStatus } from './atlas';
import { NO_REASON } from '../blank';
import { parseFinancialComparison } from './financialComparison';
import { parseCompanyMacroReview, type CompanyMacroReview } from './companyMacroReview';
import { parseObservedTags, type ObservedTags } from './observedTags';
import { parseSelectionQuality, type SelectionQuality } from './selectionQuality';
import { parseResearchHistory, RESEARCH_HISTORY_SCHEMA, type ResearchHistoryEnvelope } from './researchHistory';
import { parseFlowIntraday, type FlowIntradayEnvelope } from './flowIntraday';
import { parseEventRow, parseInvestorFlowRow, type EventRow, type InvestorFlowRow } from './briefing';
import { parseMark, parseWeek52, type MarkBlock, type Week52 } from './valuation';
import { parseEdgeStats, type EdgeStats } from './edge';
import { parseMarketStructure, type MarketStructure } from './structure';
import { parseJudgeRow, type JudgeRow } from './judge';
import { parseChartPatterns, type ChartPatterns } from './patterns';
import { parseSetupOverlay, type SetupOverlay } from './setups';
import { parseZoneList, type ZoneList } from './zones';
import { parseFundView, parseOverlap, parseStockHolders, type FundViewEnvelope, type OverlapEnvelope, type StockHoldersEnvelope } from './nport';
import {
  blankReasonRequired,
  boolOrNull,
  date,
  dateOrNull,
  fail,
  has,
  jsonObjectOrNull,
  lenientList,
  list,
  looseId,
  nullableObj,
  num,
  numOrNull,
  obj,
  oneOf,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  time,
  timeOrNull,
  type Envelope,
  type JsonObject,
  type Obj,
  type RowDefect,
} from './guard';
import {
  MARKETS,
  decimal,
  decimalOrNull,
  parseCandidateRow,
  parsePositionRow,
  type CandidateRow,
  type Gap,
  type PositionRow,
  type RuntimeMarket,
} from './runtime';

export const INSTRUMENT_SCHEMA = {
  overview: 'ui.instrument_overview.v1',
  chart: 'ui.instrument_chart.v1',
  bot: 'ui.runtime_instrument.v1',
  quick: 'ui.symbol_quick.v1',
  researchHistory: RESEARCH_HISTORY_SCHEMA,
} as const;

export const SECTIONS = ['overview', 'financials', 'news', 'flow', 'consensus', 'relations', 'evidence'] as const;
export type InstrumentSection = (typeof SECTIONS)[number];

/** 요청 때 읽는 모델의 주소(쿼리 순서 고정 — 캐시 키로도 쓴다). */
export type InstrumentRequest =
  | { kind: 'overview'; market: RuntimeMarket; symbol: string; section: InstrumentSection }
  | { kind: 'chart'; market: RuntimeMarket; symbol: string; tf?: ChartTf; ext?: boolean; before?: number; avwapAnchor?: number }
  | { kind: 'bot'; market: RuntimeMarket; symbol: string }
  | { kind: 'quick'; market: RuntimeMarket; symbol: string }
  | { kind: 'researchHistory'; market: RuntimeMarket; symbol: string; revision?: string; asOfNs?: string; offset?: number }
  // 펀드 · ETF 보유(N-PORT, plan/UI.md §26 — 8f 경로): 이 종목을 든 펀드 · 이 ETF 의 구성 · 두 ETF 의 겹침(other = 두 번째 ETF).
  | { kind: 'fundHolders'; market: RuntimeMarket; symbol: string; limit?: number }
  | { kind: 'fund'; market: RuntimeMarket; symbol: string; top?: number }
  | { kind: 'fundOverlap'; market: RuntimeMarket; symbol: string; other: string; top?: number }
  // DESK-1018 C6 장중 수급(요청 때 읽음 — 화면이 보이는 동안 15초마다 다시 묻는다, flowIntraday.ts).
  | { kind: 'flowIntraday'; market: RuntimeMarket; symbol: string };

/** 차트 시간틀 — 일봉 · 주봉 · 월봉(서버가 완료 일봉을 묶음) · 5분봉 · 1분봉(분봉은 lake 적재 뒤에만 봉이 있다). 버튼 순서도 이 순서. */
export const CHART_TFS = ['D1', 'W1', 'MN1', 'M5', 'M1'] as const;
export type ChartTf = (typeof CHART_TFS)[number];

/** 분봉 시간틀인가(장외 세션·실시간 분봉·세션 규칙이 있는 쪽). */
export function isIntradayTf(tf: string): boolean {
  return tf === 'M5' || tf === 'M1';
}

export function instrumentPath(req: InstrumentRequest): string {
  const q = new URLSearchParams({ market: req.market, symbol: req.symbol });
  switch (req.kind) {
    case 'researchHistory':
      if (req.revision !== undefined) q.set('revision', req.revision);
      if (req.asOfNs !== undefined) q.set('as_of_ns', req.asOfNs);
      if (req.offset !== undefined) q.set('offset', String(req.offset));
      return `/api/v1/instrument/research/history?${q}`;
    case 'overview':
      q.set('section', req.section);
      return `/api/v1/instrument?${q}`;
    case 'chart':
      if (req.tf && req.tf !== 'D1') q.set('tf', req.tf);
      // 분봉 = 수집기 캐시의 장외 세션(프리·애프터·주간거래)까지(서버 `ext=1`). 일·주·월봉은 늘 정규장.
      if (req.tf && isIntradayTf(req.tf) && req.ext) q.set('ext', '1');
      // 지난 쪽 한 쪽(서버 `before` = 받은 가장 오래된 봉의 row_ts — 그보다 앞선 봉들). 분봉·일·주·월봉 모두.
      if (req.before !== undefined) q.set('before', String(req.before));
      // 앵커드 VWAP 의 고른 봉(서버 `avwap_anchor` = 그 봉의 시작 row_ts, 유닉스 초) — 정민님이 차트에서 봉을 누른 것.
      if (req.avwapAnchor !== undefined) q.set('avwap_anchor', String(req.avwapAnchor));
      return `/api/v1/instrument/chart?${q}`;
    case 'bot':
      return `/api/v1/runtime/instrument?${q}`;
    case 'quick':
      return `/api/v1/instrument/quick?${q}`;
    case 'flowIntraday':
      return `/api/v1/instrument/flow-intraday?${q}`;
    case 'fundHolders':
      if (req.limit !== undefined) q.set('limit', String(req.limit));
      return `/api/v1/instrument/fund-holders?${q}`;
    case 'fund':
      if (req.top !== undefined) q.set('top', String(req.top));
      return `/api/v1/instrument/fund?${q}`;
    case 'fundOverlap': {
      const pair = new URLSearchParams({ market: req.market, a: req.symbol, b: req.other });
      if (req.top !== undefined) pair.set('top', String(req.top));
      return `/api/v1/instrument/fund-overlap?${pair}`;
    }
  }
}

/** 주소의 시장 값이 러너 어휘(KR·US)인가 — 아니면 화면이 요청하지 않고 사유를 적는다. */
export function isMarket(value: string | null): value is RuntimeMarket {
  return value !== null && (MARKETS as readonly string[]).includes(value);
}

// ─────────────────────────────── 공통 부품 ───────────────────────────────

/** 생산자 구획 하나 — 값(원문) · 근거 구획 · 생산자 건강 · as-of · 값이 있을 때의 생산자 메모 · 비었을 때의 사유. */
export interface Block {
  value: unknown;
  evidence_section: string;
  health: string | null;
  as_of: string | null;
  note: string | null;
  blank_reason: string | null;
  /** 판단 권한(서버, 예: `CONTEXT_ONLY` = 러너가 읽지 않는 참고 구획) — 표면이 밝힌 구획만, 옛 서버·밝히지 않은 구획은 null. */
  authority: string | null;
}

function parseBlock(value: unknown, path: string): Block {
  const o = obj(value, path);
  return {
    value: has(o, 'value', path),
    evidence_section: str(has(o, 'evidence_section', path), `${path}.evidence_section`),
    health: strOrNull(has(o, 'health', path), `${path}.health`),
    as_of: timeOrNull(has(o, 'as_of', path), `${path}.as_of`),
    note: strOrNull(has(o, 'note', path), `${path}.note`),
    blank_reason: blankReasonRequired(o, path),
    authority: strOrNull(opt(o, 'authority'), `${path}.authority`),
  };
}

/** 사건 목록 구획(공시·뉴스) — 항목은 §15 사건 행. */
export interface EventBlock extends Omit<Block, 'value'> {
  total: number;
  items: EventRow[];
}

function parseEventBlock(value: unknown, path: string, sink: RowDefect[]): EventBlock {
  const o = obj(value, path);
  return {
    evidence_section: str(has(o, 'evidence_section', path), `${path}.evidence_section`),
    health: strOrNull(has(o, 'health', path), `${path}.health`),
    as_of: timeOrNull(has(o, 'as_of', path), `${path}.as_of`),
    note: strOrNull(has(o, 'note', path), `${path}.note`),
    blank_reason: blankReasonRequired(o, path),
    authority: strOrNull(opt(o, 'authority'), `${path}.authority`),
    total: num(has(o, 'total', path), `${path}.total`),
    items: lenientList(has(o, 'items', path), `${path}.items`, (v, p) => parseEventRow(v, p, sink), sink, looseId('id')),
  };
}

function parseGaps(value: unknown, path: string): Gap[] {
  return list(value, path, (g, p) => {
    const o = obj(g, p);
    return { field: str(has(o, 'field', p), `${p}.field`), reason: str(has(o, 'reason', p), `${p}.reason`) };
  });
}

function json(value: unknown, path: string): JsonObject | null {
  if (value === null) return null;
  const o = obj(value, path);
  return o as JsonObject;
}

// ─────────────────────────────── ui.instrument_overview.v1 ───────────────────────────────

export interface AnalysisMeta {
  analysis_id: string | null;
  revision: string | null;
  evidence_set_id: string | null;
  pit_cutoff: string | null;
  schema_version: string | null;
}

/** 지평 하나(§23 저장된 `horizon_decision_scores.scores.<지평>` — 생산자 값 그대로, 화면은 점수를 만들지 않는다). */
export interface HorizonScore {
  status: string | null;
  score: number | null;
  grade: string | null;
  coverage: number | null;
  minimum_coverage: number | null;
  hard_gates: string[];
  missing_evidence: string[];
}

/** 지평 점수 묶음 — 세 지평은 합산하지 않는다(`aggregation_rule`), 권한 = 연구 전용(`authority`). */
export interface HorizonScores {
  authority: string | null;
  aggregation_rule: string | null;
  pit_cutoff: string | null;
  generated_at: string | null;
  /** 1단 가격을 얹은 분석이면 서버가 심층 분석 자체의 점수를 읽고 `DEEP_ANALYSIS` 로 적는다(null = 이 분석의 점수). */
  analysis_basis: string | null;
  filing_risk_status?: string | null;
  daily_basis?: JsonObject | null;
  analysis_reprocessing?: JsonObject | null;
  price_receipt?: { as_of: string | null } | null;
  scores: { horizon: string; score: HorizonScore }[];
}

/** 슬리브 신호 하나 — 관측 신호 · 반대 근거 · 빠진 능력(생산자 코드). 관찰 전용. */
export interface Sleeve {
  sleeve: string | null;
  status: string | null;
  score: number | null;
  observed_signals: string[];
  counter_evidence: string[];
  missing_capabilities: string[];
  authority: string | null;
}

/** 종목 투자자 수급 최신 정산 행(§23, 국장 생산자 investor_flow) + 출처·단위. */
export interface InvestorLatest extends InvestorFlowRow {
  source: string | null;
  decomposed: boolean | null;
  through_session: string | null;
  value_unit: string | null;
  qty_unit: string | null;
  as_of?: string | null;
  source_revision?: string | null;
  analysis_basis?: string | null;
}

/** 장중 추정 가집계(확정치 아님 — `basis` 가 그 문장). */
export interface InvestorEstimate {
  session_date: string | null;
  observed_at: string | null;
  basis: string | null;
  rows: { slot: string | null; foreign_qty: number | null; institution_qty: number | null; sum_qty: number | null }[];
}

/** 종목 일별 수급 시계열(수급·가격 탭). */
export interface InvestorDaily {
  source: string | null;
  decomposed: boolean | null;
  through_session: string | null;
  value_unit: string | null;
  qty_unit: string | null;
  as_of?: string | null;
  source_revision?: string | null;
  analysis_basis?: string | null;
  rows: InvestorFlowRow[];
  rows_total_count: number | null;
  /** 서버가 정본 investor_flows 에서 낸 사실 통계(연속 · 합 · 위치) — 옛 서버면 null. */
  stats: FlowStats | null;
  /** 통계가 없는 까닭(분석 정본 행과 정본 통계의 마지막 세션이 다름 등) — 옛 서버면 null. */
  stats_blank_reason: string | null;
}

export interface FlowGroupStats {
  streak_days: number;
  streak_side: 'BUY' | 'SELL' | null;
  /** 연속이 끝난 까닭 — SIGN(방향 바뀜) · NO_TRADE(거래 없음) · UNKNOWN(모름) · WINDOW(창 끝까지 이어짐). */
  streak_end: string;
  sum_5: number | null;
  sum_20: number | null;
  /** 창 안 거래한 세션 순매수 중 최신 값 이하 비율(%). */
  pctile: number | null;
  pctile_n: number;
  pctile_blank_reason: string | null;
}

export interface FlowStats {
  rule: string | null;
  window_sessions: number;
  through_session: string | null;
  value_unit: string | null;
  groups: Record<string, FlowGroupStats>;
}

function parseFlowStats(value: unknown, path: string): FlowStats | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const g = obj(has(o, 'groups', path), `${path}.groups`);
  const groups: Record<string, FlowGroupStats> = {};
  for (const [key, raw] of Object.entries(g)) {
    const p = `${path}.groups.${key}`;
    const x = obj(raw, p);
    const side = strOrNull(has(x, 'streak_side', p), `${p}.streak_side`);
    groups[key] = {
      streak_days: num(has(x, 'streak_days', p), `${p}.streak_days`),
      streak_side: side === 'BUY' || side === 'SELL' ? side : null,
      streak_end: str(has(x, 'streak_end', p), `${p}.streak_end`),
      sum_5: numOrNull(has(x, 'sum_5', p), `${p}.sum_5`),
      sum_20: numOrNull(has(x, 'sum_20', p), `${p}.sum_20`),
      pctile: numOrNull(has(x, 'pctile', p), `${p}.pctile`),
      pctile_n: num(has(x, 'pctile_n', p), `${p}.pctile_n`),
      pctile_blank_reason: strOrNull(opt(x, 'pctile_blank_reason'), `${p}.pctile_blank_reason`),
    };
  }
  return {
    rule: strOrNull(opt(o, 'rule'), `${path}.rule`),
    window_sessions: num(has(o, 'window_sessions', path), `${path}.window_sessions`),
    through_session: strOrNull(opt(o, 'through_session'), `${path}.through_session`),
    value_unit: strOrNull(opt(o, 'value_unit'), `${path}.value_unit`),
    groups,
  };
}

const strList = (value: unknown, path: string): string[] => (value === null ? [] : list(value, path, (v, p) => str(v, p)));

function parseHorizon(value: unknown, path: string): HorizonScores | null {
  if (value === null) return null;
  const o = obj(value, path);
  const s = obj(has(o, 'scores', path), `${path}.scores`);
  return {
    authority: strOrNull(has(o, 'authority', path), `${path}.authority`),
    aggregation_rule: strOrNull(has(o, 'aggregation_rule', path), `${path}.aggregation_rule`),
    pit_cutoff: timeOrNull(has(o, 'pit_cutoff', path), `${path}.pit_cutoff`),
    generated_at: timeOrNull(has(o, 'generated_at', path), `${path}.generated_at`),
    analysis_basis: strOrNull(opt(o, 'analysis_basis'), `${path}.analysis_basis`),
    ...(Object.hasOwn(o, 'filing_risk_status') ? { filing_risk_status: strOrNull(opt(o, 'filing_risk_status'), `${path}.filing_risk_status`) } : {}),
    ...(Object.hasOwn(o, 'daily_basis') ? { daily_basis: jsonObjectOrNull(opt(o, 'daily_basis'), `${path}.daily_basis`) } : {}),
    ...(Object.hasOwn(o, 'analysis_reprocessing') ? { analysis_reprocessing: jsonObjectOrNull(opt(o, 'analysis_reprocessing'), `${path}.analysis_reprocessing`) } : {}),
    ...(Object.hasOwn(o, 'price_receipt') ? { price_receipt: nullableObj(opt(o, 'price_receipt'), `${path}.price_receipt`, (r, p) => ({ as_of: timeOrNull(opt(r, 'as_of'), `${p}.as_of`) })) } : {}),
    scores: ['INTRADAY', 'SWING', 'LONG_TERM']
      .filter((h) => Object.hasOwn(s, h))
      .map((horizon) => {
        const p = `${path}.scores.${horizon}`;
        const h = obj(s[horizon], p);
        return {
          horizon,
          score: {
            status: strOrNull(opt(h, 'status'), `${p}.status`),
            score: numOrNull(opt(h, 'score'), `${p}.score`),
            grade: strOrNull(opt(h, 'grade'), `${p}.grade`),
            coverage: numOrNull(opt(h, 'coverage'), `${p}.coverage`),
            minimum_coverage: numOrNull(opt(h, 'minimum_coverage'), `${p}.minimum_coverage`),
            hard_gates: strList(opt(h, 'hard_gates'), `${p}.hard_gates`),
            missing_evidence: strList(opt(h, 'missing_evidence'), `${p}.missing_evidence`),
          },
        };
      }),
  };
}

function parseSleeves(value: unknown, path: string): Sleeve[] | null {
  if (value === null) return null;
  return list(value, path, (v, p) => {
    const o = obj(v, p);
    return {
      sleeve: strOrNull(has(o, 'sleeve', p), `${p}.sleeve`),
      status: strOrNull(has(o, 'status', p), `${p}.status`),
      score: numOrNull(has(o, 'score', p), `${p}.score`),
      observed_signals: strList(has(o, 'observed_signals', p), `${p}.observed_signals`),
      counter_evidence: strList(has(o, 'counter_evidence', p), `${p}.counter_evidence`),
      missing_capabilities: strList(has(o, 'missing_capabilities', p), `${p}.missing_capabilities`),
      authority: strOrNull(has(o, 'authority', p), `${p}.authority`),
    };
  });
}

function parseInvestorHead(o: Obj, path: string) {
  return {
    source: strOrNull(has(o, 'source', path), `${path}.source`),
    decomposed: boolOrNull(has(o, 'decomposed', path), `${path}.decomposed`),
    through_session: dateOrNull(has(o, 'through_session', path), `${path}.through_session`),
    value_unit: strOrNull(has(o, 'value_unit', path), `${path}.value_unit`),
    qty_unit: strOrNull(has(o, 'qty_unit', path), `${path}.qty_unit`),
    ...(Object.hasOwn(o, 'as_of') ? { as_of: timeOrNull(opt(o, 'as_of'), `${path}.as_of`) } : {}),
    ...(Object.hasOwn(o, 'source_revision') ? { source_revision: strOrNull(opt(o, 'source_revision'), `${path}.source_revision`) } : {}),
    ...(Object.hasOwn(o, 'analysis_basis') ? { analysis_basis: strOrNull(opt(o, 'analysis_basis'), `${path}.analysis_basis`) } : {}),
  };
}

function parseInvestorLatest(value: unknown, path: string): InvestorLatest | null {
  if (value === null) return null;
  const o = obj(value, path);
  return { ...parseInvestorFlowRow(o, path), ...parseInvestorHead(o, path) };
}

function parseInvestorDaily(value: unknown, path: string): InvestorDaily | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    ...parseInvestorHead(o, path),
    rows: list(has(o, 'rows', path), `${path}.rows`, parseInvestorFlowRow),
    rows_total_count: numOrNull(has(o, 'rows_total_count', path), `${path}.rows_total_count`),
    stats: parseFlowStats(opt(o, 'stats'), `${path}.stats`),
    stats_blank_reason: strOrNull(opt(o, 'stats_blank_reason'), `${path}.stats_blank_reason`),
  };
}

function parseInvestorEstimate(value: unknown, path: string): InvestorEstimate | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    session_date: dateOrNull(has(o, 'session_date', path), `${path}.session_date`),
    observed_at: timeOrNull(has(o, 'observed_at', path), `${path}.observed_at`),
    basis: strOrNull(has(o, 'basis', path), `${path}.basis`),
    rows: list(has(o, 'rows', path), `${path}.rows`, (v, p) => {
      const r = obj(v, p);
      return {
        slot: strOrNull(has(r, 'slot', p), `${p}.slot`),
        foreign_qty: numOrNull(has(r, 'foreign_qty', p), `${p}.foreign_qty`),
        institution_qty: numOrNull(has(r, 'institution_qty', p), `${p}.institution_qty`),
        sum_qty: numOrNull(has(r, 'sum_qty', p), `${p}.sum_qty`),
      };
    }),
  };
}

/** 지표 판정의 비교 하나(섹터 동료 · 자기 연간 이력) — 생산자 `metric_evaluations.v1` 그대로(화면은 판정을 만들지 않는다). */
export interface MetricComparison {
  status: string | null;
  group_basis: string | null;
  group: string | null;
  sample: number | null;
  min_sample: number | null;
  /** 0–100 중간순위 백분위(값의 크기 위치 — 좋고 나쁨은 `verdict`). */
  percentile: number | null;
  /** 값이 큰 순 순위(1 = 최대). */
  rank_high: number | null;
  median: number | null;
  /** HIGH · MIDDLE · LOW(값의 크기). */
  position: string | null;
  /** FAVORABLE · NEUTRAL · UNFAVORABLE(지표 방향 규칙) · 방향 없는 지표는 null. */
  verdict: string | null;
  peer_as_of_min: string | null;
  peer_as_of_max: string | null;
  periods: (string | null)[];
  values: (number | null)[];
  blank_reason: string | null;
}

export interface MetricEvaluation {
  metric: string;
  /** x · pct · score · KRW · USD. */
  unit: string | null;
  direction: string | null;
  value: number | null;
  period: string | null;
  as_of: string | null;
  status: string | null;
  blank_reason: string | null;
  sector: MetricComparison | null;
  self_history: MetricComparison | null;
}

/** 생산자 `analysis_scores` 의 `metric_evaluations.v1`(규칙 판본 `rule_version`). */
export interface MetricEvaluations {
  /** 판단 권한(서버 `CONTEXT_ONLY` — 러너가 읽지 않는 연구 판정) — 옛 서버면 null. */
  authority: string | null;
  rule_version: string | null;
  as_of: string | null;
  universe_count: number | null;
  rules: JsonObject | null;
  metrics: MetricEvaluation[];
}

function parseComparison(value: unknown, path: string): MetricComparison | null {
  if (value === null) return null;
  const o = obj(value, path);
  const s = (k: string) => strOrNull(opt(o, k), `${path}.${k}`);
  const n = (k: string) => numOrNull(opt(o, k), `${path}.${k}`);
  return {
    status: s('status'),
    group_basis: s('group_basis'),
    group: s('group'),
    sample: n('sample'),
    min_sample: n('min_sample'),
    percentile: n('percentile'),
    rank_high: n('rank_high'),
    median: n('median'),
    position: s('position'),
    verdict: s('verdict'),
    peer_as_of_min: timeOrNull(opt(o, 'peer_as_of_min'), `${path}.peer_as_of_min`),
    peer_as_of_max: timeOrNull(opt(o, 'peer_as_of_max'), `${path}.peer_as_of_max`),
    periods: opt(o, 'periods') === null ? [] : list(opt(o, 'periods'), `${path}.periods`, (v, p) => strOrNull(v, p)),
    values: opt(o, 'values') === null ? [] : list(opt(o, 'values'), `${path}.values`, (v, p) => numOrNull(v, p)),
    blank_reason: s('blank_reason'),
  };
}

export function parseMetricEvaluations(value: unknown, path: string): MetricEvaluations | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    authority: strOrNull(opt(o, 'authority'), `${path}.authority`),
    rule_version: strOrNull(opt(o, 'rule_version'), `${path}.rule_version`),
    as_of: timeOrNull(opt(o, 'as_of'), `${path}.as_of`),
    universe_count: numOrNull(opt(o, 'universe_count'), `${path}.universe_count`),
    rules: json(opt(o, 'rules'), `${path}.rules`),
    metrics: list(has(o, 'metrics', path), `${path}.metrics`, (v, p) => {
      const m = obj(v, p);
      return {
        metric: str(has(m, 'metric', p), `${p}.metric`),
        unit: strOrNull(opt(m, 'unit'), `${p}.unit`),
        direction: strOrNull(opt(m, 'direction'), `${p}.direction`),
        value: numOrNull(opt(m, 'value'), `${p}.value`),
        period: strOrNull(opt(m, 'period'), `${p}.period`),
        as_of: timeOrNull(opt(m, 'as_of'), `${p}.as_of`),
        status: strOrNull(opt(m, 'status'), `${p}.status`),
        blank_reason: strOrNull(opt(m, 'blank_reason'), `${p}.blank_reason`),
        sector: parseComparison(opt(m, 'sector'), `${p}.sector`),
        self_history: parseComparison(opt(m, 'self_history'), `${p}.self_history`),
      };
    }),
  };
}

export interface OverviewBody {
  /** 생산자 지표 판정(섹터·자기 이력 대비) — 저장 파일이 없거나 다른 분석 판본이면 null(사유 = gaps.metric_evaluations). */
  metric_evaluations: MetricEvaluations | null;
  /** 컨센서스·실적 일정(요약의 일정 줄) — 이 필드가 없는 옛 서버면 null. */
  consensus: Block | null;
  upcoming_earnings: Block | null;
  /** §23 저장된 지평 점수(없거나 다른 분석 판본이면 null — 사유는 gaps). */
  horizon_scores: HorizonScores | null;
  /** §23 저장된 슬리브 신호·반대 근거. */
  sleeves: Sleeve[] | null;
  /** §23 국장 종목 투자자 수급 최신 정산 행(미장 = null, 사유는 gaps.investor_today). */
  investor_latest: InvestorLatest | null;
  investor_estimate: InvestorEstimate | null;
  snapshot: Block;
  valuation: Block;
  derived: Block;
  technicals: Block;
  week52: { high: number | null; low: number | null; price: number | null; as_of: string | null; blank_reason: string | null };
  piotroski: { f_score: number | null; coverage: number | null; current_period: string | null; prior_period: string | null; blank_reason: string | null };
  business_summary: { text: string | null; source_url: string | null; blank_reason: string | null };
  latest_disclosures: EventRow[];
  disclosure_total: number;
  /** 차트 공시 핀 — `kernel` = 러너 공시 규칙이 제목을 읽은 결과(G12, 목록 행과 같은 값; 칸이 없는 옛 응답 = null). */
  disclosure_marks: { id: string; date: string | null; title: string | null; risk_level: string | null; kernel: { category: string; effects: string[] } | null }[];
  gaps: Gap[];
  /** 계약 c 관측 태그 · tag edge 측정(가중 0) — 서버가 블록을 내지 않는 판본이면 null. */
  observed_tags: ObservedTags | null;
}

export interface FinancialsBody {
  comparison: Block;
  periods: Block;
  valuation: Block;
  piotroski: Block;
  business_facts: Block;
  /** §3-2a 선정 품질 축(가중 0 관측) — 서버가 블록을 내지 않는 판본이면 null. */
  selection_quality: SelectionQuality | null;
}

export interface NewsBody {
  disclosures: EventBlock;
  news: EventBlock;
  /** 뉴스 판정(정민님 10-18 ② — 건수가 아니라 내용: 제목 코드 규칙으로 호재 · 악재 · 중립을 센 것, 서버 `news_activity`). 옛 서버면 null. */
  news_activity: NewsActivity | null;
  news_activity_blank_reason: string | null;
  /** 공시의 호재 · 악재 · 중립 수(정민님 10-19 변경 4 — 서버 `disclosures.tone_counts`: 러너 공시 커널 판정, 뉴스 판정의 최근 창과 같은 날들). 옛 서버면 null. */
  disclosure_tones: DisclosureTones | null;
}

/** 서버 `disclosures.tone_counts` — 창(뉴스 최근 창과 같은 날) 안 공시의 판정별 수. 창이 없으면 수가 null 이고 그 까닭. */
export interface DisclosureTones {
  window_start: string | null;
  window_end: string | null;
  days: number | null;
  good: number | null;
  bad: number | null;
  neutral: number | null;
  /** 날짜 없는 공시(창에 넣지 못함) · 판정 없는 공시(제목 · 서식 없음) 수. */
  undated: number | null;
  unread: number | null;
  blank_reason: string | null;
}

function parseDisclosureTones(value: unknown, path: string): DisclosureTones | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const n = (k: string) => numOrNull(opt(o, k), `${path}.${k}`);
  return {
    window_start: strOrNull(opt(o, 'window_start'), `${path}.window_start`),
    window_end: strOrNull(opt(o, 'window_end'), `${path}.window_end`),
    days: n('days'),
    good: n('good'),
    bad: n('bad'),
    neutral: n('neutral'),
    undated: n('undated'),
    unread: n('unread'),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`),
  };
}

/** 하루의 뉴스 수와 그 판정별 수(서버 값). 판정을 못 낸 날은 판정 수가 null. */
export interface NewsDay {
  date: string;
  items: number | null;
  good: number | null;
  bad: number | null;
  neutral: number | null;
}

/** 서버 `news_activity` — 최근 창(recent_days)과 기준 창(base_days)의 수, 최근 창의 판정(`tone`), 일별 수. */
export interface NewsActivity {
  tone: 'GOOD' | 'BAD' | 'NEUTRAL' | null;
  tone_rule: string | null;
  as_of: string | null;
  window_start: string | null;
  window_end: string | null;
  recent_days: number | null;
  base_days: number | null;
  recent: { items: number | null; good: number | null; bad: number | null; neutral: number | null };
  base: { items: number | null; good: number | null; bad: number | null; neutral: number | null };
  daily: NewsDay[];
  /** 수를 못 낸 까닭(서버 첫 원인). */
  blank_reason: string | null;
}

function parseNewsActivity(value: unknown, path: string): NewsActivity | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const n = (k: string) => numOrNull(opt(o, k), `${path}.${k}`);
  const tone = opt(o, 'tone');
  return {
    tone: tone === null ? null : oneOf(tone, `${path}.tone`, ['GOOD', 'BAD', 'NEUTRAL'] as const),
    tone_rule: strOrNull(opt(o, 'tone_rule'), `${path}.tone_rule`),
    as_of: strOrNull(opt(o, 'as_of'), `${path}.as_of`),
    window_start: strOrNull(opt(o, 'window_start'), `${path}.window_start`),
    window_end: strOrNull(opt(o, 'window_end'), `${path}.window_end`),
    recent_days: n('recent_days'),
    base_days: n('base_days'),
    recent: { items: n('recent_items'), good: n('recent_good'), bad: n('recent_bad'), neutral: n('recent_neutral') },
    base: { items: n('base_items'), good: n('base_good'), bad: n('base_bad'), neutral: n('base_neutral') },
    daily: opt(o, 'daily_counts') === null ? [] : list(opt(o, 'daily_counts'), `${path}.daily_counts`, (d, dp) => {
      const x = obj(d, dp);
      return {
        date: str(has(x, 'date', dp), `${dp}.date`),
        items: numOrNull(opt(x, 'items'), `${dp}.items`),
        good: numOrNull(opt(x, 'good'), `${dp}.good`),
        bad: numOrNull(opt(x, 'bad'), `${dp}.bad`),
        neutral: numOrNull(opt(x, 'neutral'), `${dp}.neutral`),
      };
    }),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`),
  };
}

export const FLOW_KEYS = ['supply_snapshot', 'investor_flow', 'short_interest', 'short_flow', 'credit_balance', 'institutional_ownership', 'governance'] as const;
export const CONSENSUS_KEYS = ['consensus', 'upcoming_earnings', 'us_research'] as const;
export type FlowBody = Record<(typeof FLOW_KEYS)[number], Block> & {
  /** §23 국장 생산자 investor_flow 일별 시계열(미장·없음 = null, 사유 = investor_blank_reason). */
  investor_daily: InvestorDaily | null;
  investor_estimate: InvestorEstimate | null;
  investor_blank_reason: string | null;
};
export type ConsensusBody = Record<(typeof CONSENSUS_KEYS)[number], Block> & { macro_review: CompanyMacroReview | null };

export interface RelationsBody {
  sector: {
    sector: string | null;
    industry: string | null;
    industry_code: string | null;
    sector_rank: number | null;
    sector_peer_count: number | null;
    rank_asof: string | null;
    rank_blank_reason: string | null;
  };
  major_holders: { value: unknown; evidence_section: string; blank_reason: string | null };
  graph_blank_reason: string;
  peers_blank_reason: string;
}

export interface EvidenceBody {
  pit_cutoff: string | null;
  sections: JsonObject[];
  missing_capabilities: string[];
  detail_blank_reasons: { derived_metrics: unknown; governance: unknown };
}

export type SectionBody =
  | { section: 'overview'; body: OverviewBody }
  | { section: 'financials'; body: FinancialsBody }
  | { section: 'news'; body: NewsBody }
  | { section: 'flow'; body: FlowBody }
  | { section: 'consensus'; body: ConsensusBody }
  | { section: 'relations'; body: RelationsBody }
  | { section: 'evidence'; body: EvidenceBody };

export interface OverviewData {
  market: RuntimeMarket;
  symbol: string;
  section: InstrumentSection;
  name: string | null;
  name_blank_reason: string | null;
  analysis: AnalysisMeta | null;
  /** 정본 identity 의 표시용 사실(이름·섹터·업종·거래소 코드·시총·주소 …) — 원문 그대로. */
  identity: JsonObject | null;
  /**
   * 심볼 마스터가 그 순간 적은 종목 종류(STOCK · ETF · ETN · ETP · REIT …, plan/UI.md §26.0) — 머리(overview 절)에만 싣는다.
   * 적지 않음 · 둘 이상 · 해석 못 함 · 마스터를 못 읽음 = null(사유 = instrument_class_blank_reason) — 주식으로 추정하지 않는다.
   */
  instrument_class: string | null;
  instrument_class_blank_reason: string | null;
  /** 분석 정본이 없거나 읽을 수 없으면 null(사유 = blank_reason). */
  content: SectionBody | null;
  blank_reason: string | null;
  /**
   * 컨센서스 탭만(OVERHAUL-1103 O-17) — 시장 실적 일정 파일(`earnings_events.v1`, 러너 진입 관문이 읽는 그 파일)의 이 종목 행. 분석 정본과
   * 따로 싣는다. 파일 없음 · 못 읽음 · 종목 없음 = null + 사유. `undefined` = 이 칸이 없는 옛 서버 · 다른 탭.
   */
  earnings_events?: EarningsEvents | null;
  earnings_events_blank_reason?: string | null;
  defects: RowDefect[];
}

/** 실적 일정 한 건(서버 값 그대로 — `days` = 서버가 센 시장 현지 날짜부터 달력 일수). */
export interface EarningsEvent {
  date: string;
  days: number;
  hour: 'BMO' | 'AMC' | 'DURING' | 'UNKNOWN';
  hour_text: string;
  source: string;
  estimated: boolean;
  fiscal: string | null;
  eps_estimate: number | null;
  eps_estimate_blank_reason: string | null;
  revenue_estimate: number | null;
  revenue_estimate_blank_reason: string | null;
  detail: string | null;
}

/** `data.earnings_events` — 다음 실적 · 추정치를 읽은 날들 · 지난 분기 서프라이즈(서버 값). */
export interface EarningsEvents {
  today: string;
  read_day: string;
  read_at: string | null;
  stale: boolean;
  stale_after_days: number;
  source_problem: string | null;
  next: EarningsEvent | null;
  next_blank_reason: string | null;
  upcoming: EarningsEvent[];
  revisions: { read_day: string; eps_estimate: number | null; revenue_estimate: number | null }[];
  reported: { period: string; actual: number | null; estimate: number | null; surprise_pct: number | null }[];
  reported_at: string | null;
  reported_at_blank_reason: string | null;
  /** O-17b: 지난 실적 반응 위험 · 규칙 기대치(서버 값 — 관문 아님, AI 묶음과 같은 값). 옛 서버 = null. */
  expectation: EarningsExpectation | null;
}

/** `earnings_events.expectation` — 서버가 만든 말 그대로(화면은 다시 계산하지 않음). */
export interface EarningsExpectation {
  /** 지난 반응 한 줄(−1 ATR 이하 횟수 · 측정 확률 · 반응 ATR), 없으면 null. */
  reaction_words: string | null;
  /** 반응이 없는 까닭(서버). */
  reaction_blank: string | null;
  /** `규칙 기대치 약함` · `약하지 않음` · `판단 재료 없음`. */
  rule_verdict: string;
  rule_reasons: string[];
  /** 같은 업종 이번 시즌 발표 결과 한 줄(서버 말 — 관문 아님), 없으면 null. */
  sector_words: string | null;
  /** 같은 업종 시즌이 없는 까닭(서버 사유 코드와 말). */
  sector_blank: string | null;
}

/** 서버 빈 칸 사유(글자 또는 `{code, text}`)의 글자. */
function reasonText(value: unknown): string | null {
  if (typeof value === 'string') return value;
  if (value !== null && typeof value === 'object' && typeof (value as Record<string, unknown>).text === 'string') return (value as Record<string, string>).text;
  return null;
}

function parseExpectation(value: unknown, path: string): EarningsExpectation | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const risk = opt(o, 'reaction_risk');
  const rule = obj(has(o, 'rule_expectation', path), `${path}.rule_expectation`);
  return {
    reaction_words: risk === null ? null : strOrNull(opt(obj(risk, `${path}.reaction_risk`), 'words'), `${path}.reaction_risk.words`),
    reaction_blank: reasonText(opt(o, 'reaction_risk_blank_reason')),
    rule_verdict: str(has(rule, 'verdict', `${path}.rule_expectation`), `${path}.rule_expectation.verdict`),
    rule_reasons: list(has(rule, 'reasons', `${path}.rule_expectation`), `${path}.rule_expectation.reasons`, (r, p) => str(r, p)),
    sector_words: strOrNull(opt(o, 'sector_season'), `${path}.sector_season`),
    sector_blank: reasonText(opt(o, 'sector_season_blank_reason')),
  };
}

const EARNINGS_HOURS = ['BMO', 'AMC', 'DURING', 'UNKNOWN'] as const;

function parseEarningsEvent(value: unknown, path: string): EarningsEvent {
  const o = obj(value, path);
  return {
    date: str(has(o, 'date', path), `${path}.date`),
    days: num(has(o, 'days', path), `${path}.days`),
    hour: oneOf(has(o, 'hour', path), `${path}.hour`, EARNINGS_HOURS),
    hour_text: str(has(o, 'hour_text', path), `${path}.hour_text`),
    source: str(has(o, 'source', path), `${path}.source`),
    estimated: has(o, 'estimated', path) === true,
    fiscal: strOrNull(opt(o, 'fiscal'), `${path}.fiscal`),
    eps_estimate: numOrNull(opt(o, 'eps_estimate'), `${path}.eps_estimate`),
    eps_estimate_blank_reason: strOrNull(opt(o, 'eps_estimate_blank_reason'), `${path}.eps_estimate_blank_reason`),
    revenue_estimate: numOrNull(opt(o, 'revenue_estimate'), `${path}.revenue_estimate`),
    revenue_estimate_blank_reason: strOrNull(opt(o, 'revenue_estimate_blank_reason'), `${path}.revenue_estimate_blank_reason`),
    detail: strOrNull(opt(o, 'detail'), `${path}.detail`),
  };
}

export function parseEarningsEvents(value: unknown, path: string): EarningsEvents | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    today: str(has(o, 'today', path), `${path}.today`),
    read_day: str(has(o, 'read_day', path), `${path}.read_day`),
    read_at: timeOrNull(opt(o, 'read_at'), `${path}.read_at`),
    stale: opt(o, 'stale') === true,
    stale_after_days: num(has(o, 'stale_after_days', path), `${path}.stale_after_days`),
    source_problem: strOrNull(opt(o, 'source_problem'), `${path}.source_problem`),
    next: opt(o, 'next') === null ? null : parseEarningsEvent(opt(o, 'next'), `${path}.next`),
    next_blank_reason: strOrNull(opt(o, 'next_blank_reason'), `${path}.next_blank_reason`),
    upcoming: opt(o, 'upcoming') === null ? [] : list(opt(o, 'upcoming'), `${path}.upcoming`, parseEarningsEvent),
    revisions:
      opt(o, 'revisions') === null
        ? []
        : list(opt(o, 'revisions'), `${path}.revisions`, (r, p) => {
            const x = obj(r, p);
            return {
              read_day: str(has(x, 'read_day', p), `${p}.read_day`),
              eps_estimate: numOrNull(opt(x, 'eps_estimate'), `${p}.eps_estimate`),
              revenue_estimate: numOrNull(opt(x, 'revenue_estimate'), `${p}.revenue_estimate`),
            };
          }),
    reported:
      opt(o, 'reported') === null
        ? []
        : list(opt(o, 'reported'), `${path}.reported`, (r, p) => {
            const x = obj(r, p);
            return {
              period: str(has(x, 'period', p), `${p}.period`),
              actual: numOrNull(opt(x, 'actual'), `${p}.actual`),
              estimate: numOrNull(opt(x, 'estimate'), `${p}.estimate`),
              surprise_pct: numOrNull(opt(x, 'surprise_pct'), `${p}.surprise_pct`),
            };
          }),
    reported_at: timeOrNull(opt(o, 'reported_at'), `${path}.reported_at`),
    reported_at_blank_reason: strOrNull(opt(o, 'reported_at_blank_reason'), `${path}.reported_at_blank_reason`),
    expectation: parseExpectation(opt(o, 'expectation'), `${path}.expectation`),
  };
}

export type OverviewEnvelope = Envelope<typeof INSTRUMENT_SCHEMA.overview, OverviewData>;

function parseSectionBody(section: InstrumentSection, value: unknown, path: string, sink: RowDefect[]): SectionBody {
  const o = obj(value, path);
  const block = (key: string) => parseBlock(has(o, key, path), `${path}.${key}`);
  switch (section) {
    case 'overview': {
      const w = obj(has(o, 'week52', path), `${path}.week52`);
      const p = obj(has(o, 'piotroski', path), `${path}.piotroski`);
      const b = obj(has(o, 'business_summary', path), `${path}.business_summary`);
      return {
        section,
        body: {
          metric_evaluations: parseMetricEvaluations(opt(o, 'metric_evaluations'), `${path}.metric_evaluations`),
          consensus: opt(o, 'consensus') === null ? null : block('consensus'),
          upcoming_earnings: opt(o, 'upcoming_earnings') === null ? null : block('upcoming_earnings'),
          horizon_scores: parseHorizon(opt(o, 'horizon_scores'), `${path}.horizon_scores`),
          sleeves: parseSleeves(opt(o, 'sleeves'), `${path}.sleeves`),
          investor_latest: parseInvestorLatest(opt(o, 'investor_latest'), `${path}.investor_latest`),
          investor_estimate: parseInvestorEstimate(opt(o, 'investor_estimate'), `${path}.investor_estimate`),
          snapshot: block('snapshot'),
          valuation: block('valuation'),
          derived: block('derived'),
          technicals: block('technicals'),
          week52: {
            high: numOrNull(has(w, 'high', path), `${path}.week52.high`),
            low: numOrNull(has(w, 'low', path), `${path}.week52.low`),
            price: numOrNull(has(w, 'price', path), `${path}.week52.price`),
            as_of: timeOrNull(has(w, 'as_of', path), `${path}.week52.as_of`),
            blank_reason: blankReasonRequired(w, `${path}.week52`),
          },
          piotroski: {
            f_score: numOrNull(has(p, 'f_score', path), `${path}.piotroski.f_score`),
            coverage: numOrNull(has(p, 'coverage', path), `${path}.piotroski.coverage`),
            current_period: strOrNull(has(p, 'current_period', path), `${path}.piotroski.current_period`),
            prior_period: strOrNull(has(p, 'prior_period', path), `${path}.piotroski.prior_period`),
            blank_reason: blankReasonRequired(p, `${path}.piotroski`),
          },
          business_summary: {
            text: strOrNull(has(b, 'text', path), `${path}.business_summary.text`),
            source_url: strOrNull(has(b, 'source_url', path), `${path}.business_summary.source_url`),
            blank_reason: blankReasonRequired(b, `${path}.business_summary`),
          },
          latest_disclosures: lenientList(has(o, 'latest_disclosures', path), `${path}.latest_disclosures`, (v, ip) => parseEventRow(v, ip, sink), sink, looseId('id')),
          disclosure_total: num(has(o, 'disclosure_total', path), `${path}.disclosure_total`),
          disclosure_marks: list(has(o, 'disclosure_marks', path), `${path}.disclosure_marks`, (v, mp) => {
            const m = obj(v, mp);
            return {
              id: str(has(m, 'id', mp), `${mp}.id`),
              date: dateOrNull(has(m, 'date', mp), `${mp}.date`),
              title: strOrNull(has(m, 'title', mp), `${mp}.title`),
              risk_level: strOrNull(has(m, 'risk_level', mp), `${mp}.risk_level`),
              kernel: nullableObj(opt(m, 'kernel'), `${mp}.kernel`, (k, kp) => ({
                category: str(has(k, 'category', kp), `${kp}.category`),
                effects: list(has(k, 'effects', kp), `${kp}.effects`, (v, vp) => str(v, vp)),
              })),
            };
          }),
          gaps: parseGaps(has(o, 'gaps', path), `${path}.gaps`),
          observed_tags: parseObservedTags(opt(o, 'observed_tags'), `${path}.observed_tags`),
        },
      };
    }
    case 'financials': {
      const comparison: Block = 'comparison' in o ? block('comparison') : {
        value: null, evidence_section: 'fundamentals', health: null, as_of: null, note: null,
        blank_reason: '현재 서버 판본이 최근 분기·TTM 계산 근거를 제공하지 않습니다', authority: null,
      };
      parseFinancialComparison(comparison.value, `${path}.comparison.value`);
      return {
        section,
        body: {
          comparison,
          periods: block('periods'),
          valuation: block('valuation'),
          piotroski: block('piotroski'),
          business_facts: block('business_facts'),
          selection_quality: parseSelectionQuality(opt(o, 'selection_quality'), `${path}.selection_quality`),
        },
      };
    }
    case 'news':
      return {
        section,
        body: {
          disclosures: parseEventBlock(has(o, 'disclosures', path), `${path}.disclosures`, sink),
          disclosure_tones: parseDisclosureTones(opt(obj(has(o, 'disclosures', path), `${path}.disclosures`), 'tone_counts'), `${path}.disclosures.tone_counts`),
          news: parseEventBlock(has(o, 'news', path), `${path}.news`, sink),
          ...(() => {
            // 서버 블록 `{value, blank_reason, …}` — 값은 `news_activity` 문서 그대로.
            const b = opt(o, 'news_activity');
            if (b === null) return { news_activity: null, news_activity_blank_reason: null };
            const block = obj(b, `${path}.news_activity`);
            return {
              news_activity: parseNewsActivity(opt(block, 'value'), `${path}.news_activity.value`),
              news_activity_blank_reason: strOrNull(opt(block, 'blank_reason'), `${path}.news_activity.blank_reason`),
            };
          })(),
        },
      };
    case 'flow':
      return {
        section,
        body: {
          ...(Object.fromEntries(FLOW_KEYS.map((k) => [k, block(k)])) as Record<(typeof FLOW_KEYS)[number], Block>),
          investor_daily: parseInvestorDaily(opt(o, 'investor_daily'), `${path}.investor_daily`),
          investor_estimate: parseInvestorEstimate(opt(o, 'investor_estimate'), `${path}.investor_estimate`),
          investor_blank_reason: strOrNull(opt(o, 'investor_blank_reason'), `${path}.investor_blank_reason`),
        },
      };
    case 'consensus':
      return { section, body: { ...Object.fromEntries(CONSENSUS_KEYS.map((k) => [k, block(k)])), macro_review: parseCompanyMacroReview(opt(o, 'macro_review'), `${path}.macro_review`) } as ConsensusBody };
    case 'relations': {
      const s = obj(has(o, 'sector', path), `${path}.sector`);
      const h = obj(has(o, 'major_holders', path), `${path}.major_holders`);
      const sp = `${path}.sector`;
      return {
        section,
        body: {
          sector: {
            sector: strOrNull(has(s, 'sector', sp), `${sp}.sector`),
            industry: strOrNull(has(s, 'industry', sp), `${sp}.industry`),
            industry_code: strOrNull(has(s, 'industry_code', sp), `${sp}.industry_code`),
            sector_rank: numOrNull(has(s, 'sector_rank', sp), `${sp}.sector_rank`),
            sector_peer_count: numOrNull(has(s, 'sector_peer_count', sp), `${sp}.sector_peer_count`),
            rank_asof: strOrNull(has(s, 'rank_asof', sp), `${sp}.rank_asof`),
            rank_blank_reason: strOrNull(has(s, 'rank_blank_reason', sp), `${sp}.rank_blank_reason`),
          },
          major_holders: {
            value: has(h, 'value', path),
            evidence_section: str(has(h, 'evidence_section', path), `${path}.major_holders.evidence_section`),
            blank_reason: blankReasonRequired(h, `${path}.major_holders`),
          },
          graph_blank_reason: str(has(o, 'graph_blank_reason', path), `${path}.graph_blank_reason`),
          peers_blank_reason: str(has(o, 'peers_blank_reason', path), `${path}.peers_blank_reason`),
        },
      };
    }
    case 'evidence': {
      const d = obj(has(o, 'detail_blank_reasons', path), `${path}.detail_blank_reasons`);
      return {
        section,
        body: {
          pit_cutoff: timeOrNull(has(o, 'pit_cutoff', path), `${path}.pit_cutoff`),
          sections: list(has(o, 'sections', path), `${path}.sections`, (v, sp) => json(v, sp) ?? fail(sp, '객체', v)),
          missing_capabilities: list(has(o, 'missing_capabilities', path), `${path}.missing_capabilities`, (v, mp) => str(v, mp)),
          detail_blank_reasons: { derived_metrics: opt(d, 'derived_metrics') ?? null, governance: opt(d, 'governance') ?? null },
        },
      };
    }
  }
}

export function parseOverview(raw: unknown): OverviewEnvelope {
  return parseEnvelope(raw, INSTRUMENT_SCHEMA.overview, (value, path) => {
    const o = obj(value, path);
    const defects: RowDefect[] = [];
    const section = oneOf(has(o, 'section', path), `${path}.section`, SECTIONS);
    const body = has(o, 'body', path);
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      symbol: str(has(o, 'symbol', path), `${path}.symbol`),
      section,
      name: strOrNull(has(o, 'name', path), `${path}.name`),
      name_blank_reason: strOrNull(has(o, 'name_blank_reason', path), `${path}.name_blank_reason`),
      analysis: nullableObj(has(o, 'analysis', path), `${path}.analysis`, (a, p) => ({
        analysis_id: strOrNull(has(a, 'analysis_id', p), `${p}.analysis_id`),
        revision: strOrNull(has(a, 'revision', p), `${p}.revision`),
        evidence_set_id: strOrNull(has(a, 'evidence_set_id', p), `${p}.evidence_set_id`),
        pit_cutoff: timeOrNull(has(a, 'pit_cutoff', p), `${p}.pit_cutoff`),
        schema_version: strOrNull(has(a, 'schema_version', p), `${p}.schema_version`),
      })),
      identity: json(has(o, 'identity', path), `${path}.identity`),
      instrument_class: strOrNull(opt(o, 'instrument_class') ?? null, `${path}.instrument_class`),
      instrument_class_blank_reason: strOrNull(opt(o, 'instrument_class_blank_reason') ?? null, `${path}.instrument_class_blank_reason`),
      content: body === null ? null : parseSectionBody(section, body, `${path}.body`, defects),
      blank_reason: blankReasonRequired(o, path),
      ...(Object.prototype.hasOwnProperty.call(o, 'earnings_events')
        ? {
            earnings_events: parseEarningsEvents(opt(o, 'earnings_events'), `${path}.earnings_events`),
            earnings_events_blank_reason: strOrNull(opt(o, 'earnings_events_blank_reason'), `${path}.earnings_events_blank_reason`),
          }
        : {}),
      defects,
    };
  });
}

// ─────────────────────────────── ui.instrument_chart.v1 ───────────────────────────────

/** 서버 `columns` 순서(바뀌면 계약 불일치로 멈춘다 — 화면이 열을 추측하지 않게). */
export const COMPLETENESS = ['COMPLETE', 'PARTIAL', 'NOT_READY'] as const;
export type Completeness = (typeof COMPLETENESS)[number];

export const CHART_COLUMNS = ['trade_date', 'open', 'high', 'low', 'close', 'volume', 'turnover', 'quality'] as const;
/** 분봉 행 — 시장 현지 거래일 · 봉 시작 분(HH:MM). */
export const INTRADAY_COLUMNS = ['trade_date', 'local_time', 'open', 'high', 'low', 'close', 'volume', 'turnover', 'quality'] as const;

export interface Bar {
  date: string;
  /** 서버 10진 문자열(원값) — 그리기에만 수로 옮긴다. */
  open: string;
  high: string;
  low: string;
  close: string;
  /** null = 공급자가 주지 않음(형성 중 봉) — 0 으로 바꾸지 않는다(AGENTS §3). 서버 봉은 늘 수. */
  volume: number | null;
  turnover: string | null;
  quality: string;
  /** 분봉만 — 시장 현지 봉 시작 분 "HH:MM"(일봉은 없음). */
  time?: string;
}

/** 서버가 밝힌 거래량 기준(코드 + 화면 글자) — 화면은 이 글자를 그대로 쓴다(예: "거래소 체결만(장외 제외)"). */
export interface VolumeBasis {
  code: string;
  text: string;
}

function parseVolumeBases(value: unknown, path: string): VolumeBasis[] | null {
  if (value === null) return null;
  return list(value, path, (v, p) => {
    const o = obj(v, p);
    return { code: str(has(o, 'code', p), `${p}.code`), text: str(has(o, 'text', p), `${p}.text`) };
  });
}

/** 서버가 차트 봉에서 그린 겹침 값(`chart-overlays` 규칙 — 배열은 봉과 같은 길이·순서). 신호·판정이 아니다. */
export interface ChartOverlays {
  rule_version: string | null;
  rules: JsonObject | null;
  input_basis: JsonObject | null;
  ma: { window: number; values: (number | null)[]; last: number | null; close_vs_pct: number | null }[];
  /** 지수 이동평균(창 8·14·21·55) — `ma` 와 같은 모양. 옛 서버면 빈 목록. */
  ema: { window: number; values: (number | null)[]; last: number | null; close_vs_pct: number | null }[];
  bollinger: { window: number; num_std: number; lower: (number | null)[]; mid: (number | null)[]; upper: (number | null)[] } | null;
  /** 와일더 RSI(14) — 봉과 같은 길이, 표시 전용. 옛 서버면 null. */
  rsi: { period: number; values: (number | null)[]; last: number | null } | null;
  /** MACD(12·26·9) — 선·시그널·히스토그램, 봉과 같은 길이, 표시 전용. 옛 서버면 null. */
  macd: { fast: number; slow: number; signal: number; macd: (number | null)[]; signal_line: (number | null)[]; histogram: (number | null)[] } | null;
  change_pct: (number | null)[];
  volume_profile: {
    bars_used: number | null;
    from: string | null;
    to: string | null;
    poc_index: number | null;
    bins: { lo: number; hi: number; volume: number; share: number }[] | null;
    blank_reason: string | null;
    /** 매물대 창 봉들의 거래량 기준(서버) — 일봉·옛 서버면 null. */
    volume_bases: VolumeBasis[] | null;
    /**
     * 가치 영역(일봉, DESK-1018 §3.6) — 분석 정본 `vp_poc · vp_vah · vp_val` 과 같은 서버 함수(`context::value_area`, 70 %)의 값.
     * 그리는 24칸 분포와 칸이 다르다(규칙 = `rules.volume_profile`). 분봉 · 옛 서버 · 값 없음 = null + `value_area_blank_reason`.
     */
    value_area: { poc: number; vah: number; val: number; share_pct: number } | null;
    value_area_blank_reason: string | null;
  } | null;
  /** 세션 VWAP(분봉 답만, 서버 `session_vwap` — 러너의 장중 근거 함수). 일 · 주 · 월봉은 `session` = null + 사유. 옛 서버면 null. */
  vwap: SessionVwap | null;
  /** 앵커드 VWAP(서버 `VwapSums` — 러너의 앵커드 VWAP 함수) — 앵커 종류마다 한 항목(없는 앵커는 사유). 옛 서버면 빈 목록. */
  avwap: AvwapItem[];
  /** CVD 창(정민님 10-18 — 서버 `overlays.cvd`, 봉마다 실측 · 근사 · 값 없는 까닭). 옛 서버면 null. */
  cvd: CvdOverlay | null;
  swings: {
    pivots: { date: string | null; kind: 'HIGH' | 'LOW'; price: string }[] | null;
    support: string | null;
    resistance: string | null;
    support_blank_reason: string | null;
    resistance_blank_reason: string | null;
    blank_reason: string | null;
  } | null;
  range_52w: {
    sessions: number | null;
    high: string | null;
    high_date: string | null;
    low: string | null;
    low_date: string | null;
    close: string | null;
    position_pct: number | null;
    blank_reason: string | null;
  } | null;
  /**
   * 기간 변화율(일봉 완료 종가, 2026-10-14 G5) — 1주(5) · 1달(21) · 3달(63) · 6달(126) · 1년(252세션) 전 종가 대비 · 연초 이후(지난해 마지막
   * 완료 종가 대비). 값 없는 칸은 `<칸>_blank_reason`. 옛 서버·분봉이면 null.
   */
  period_returns: PeriodReturns | null;
  /** 지지·저항 존 목록(STR-24) — 옛 서버면 null. */
  zones: ZoneList | null;
  /** 시장구조 증거(DAT-25, 관측 전용) — 옛 서버면 null. */
  structure: MarketStructure | null;
  /** 차트 패턴(일봉 스캔 검출기의 두 선, 관측 전용) — 옛 서버면 null. */
  patterns: ChartPatterns | null;
  /** 셋업(STR-31 §6 — 러너가 매매하는 셋업의 기하·상태, 일봉만) — 옛 서버면 null. */
  setups: SetupOverlay | null;
  /** 조건부 빈도(MEA-16, 관측 전용, 일봉) — 옛 서버면 null. */
  edge_stats: EdgeStats | null;
  blank_reason: string | null;
}

/** 세션 VWAP 과 ±1σ · ±2σ 띠 — 배열은 봉과 같은 길이(정규장 밖 · 진행 중 · 단절 앞 봉은 null, 서버 규칙 `rules.vwap`). */
export interface SessionVwap {
  rule_version: string | null;
  /** 대표가 원천(서버 `HLC3` = (고 + 저 + 종) / 3). */
  source: string;
  /** 계산에 쓴 봉 단위(`M1` · `M5`). */
  resolution: string;
  session: { values: (number | null)[]; upper_1: (number | null)[]; lower_1: (number | null)[]; upper_2: (number | null)[]; lower_2: (number | null)[] } | null;
  session_blank_reason: string | null;
  /** 이 쪽에 닿은 세션마다 읽은 것(거래일 · 첫 봉 시작 · 봉 수 · 상태). */
  sessions: { trade_date: string; first_bar_ts: number; bars: number; status: string; error: string | null }[];
}

/** 앵커 종류 — 서버가 보내는 다섯뿐(그 밖은 계약 위반). */
export const AVWAP_KINDS = ['GAP_DAY', 'SWING_LOW', 'HIGH_52W', 'PICKED', 'EARNINGS'] as const;
export type AvwapKind = (typeof AVWAP_KINDS)[number];

/** 앵커드 VWAP 한 줄 — 앵커 봉부터의 서버 값(봉과 같은 길이, 앵커 앞은 null). 앵커가 없으면 series = null + 사유. */
export interface AvwapItem {
  anchor_kind: AvwapKind;
  anchor_at: string | null;
  anchor_at_blank_reason: string | null;
  /** 앵커 봉의 시작(유닉스 초 — 서버 row_ts 와 같은 단위). */
  anchor_ts: number | null;
  /** 러너 앵커 이름(`gap_day` · `swing_low_d1`) — 차트가 고른 앵커는 null. */
  runner_label: string | null;
  /** 세션 합 기준(`D1_PROXY` = 러너의 일봉 대용 경로 · `SESSION_BARS` = 분봉). */
  basis: string;
  /** 대표가 원천(`HL2_SPREAD` = (고 + 저) / 2 × 거래량). */
  source: string;
  series: (number | null)[] | null;
  series_blank_reason: string | null;
  last: number | null;
  /** 앵커부터 더한 봉 수. */
  bars: number | null;
}

/** CVD 봉 기준(서버 `overlays.cvd.basis[]`) — 실측(국장 체결 구분) · 실측(미장 누적 증가분) · 근사(하위 봉 극성) · 섞임(주 · 월봉). */
export const CVD_BASES = ['MEASURED', 'MEASURED_CUMULATIVE', 'APPROX', 'MIXED'] as const;
export type CvdBasis = (typeof CVD_BASES)[number];
/** 누적이 0에서 시작하는 기간(서버 `period`) — 분봉 = 세션, 일봉 = 달, 주 · 월봉 = 해. */
export const CVD_PERIODS = ['SESSION', 'MONTH', 'YEAR'] as const;

/** CVD 봉 하나 — 서버 값 그대로(봉 구간의 매수 · 매도 · 방향 없는 거래량, 델타, 누적 캔들). 값이 없으면 수는 null 이고 `why` 가 까닭. */
export interface CvdBar {
  basis: CvdBasis | null;
  /** 계산 단위(`S1` = 초 단위 체결 · `M1` · `M5` · `M5_FROM_M1` · `MIXED`). */
  resolution: string | null;
  buy: number | null;
  sell: number | null;
  other: number | null;
  delta: number | null;
  /** 누적 캔들 [시가, 고가, 저가, 종가] — 시가 = 봉 앞 누적. */
  candle: [number, number, number, number] | null;
  /** 누적이 이 봉에서 0으로 시작(기간 첫 봉 · 값 없는 봉 뒤). */
  fresh: boolean;
  /** 소켓 체결 기록이 봉 거래량을 덮은 비율(ppm) — 체결 기록을 읽은 봉만. */
  coverage_ppm: number | null;
  /** 원천 품질(서버 `quality[]`, 값 있는 봉만) — `HEALTHY` 밖이면 화면이 그 품질을 적는다. 옛 서버 = null. */
  quality: string | null;
  /** 값이 없는 까닭, 또는 근사 봉이 실측이 아닌 까닭(서버 문장) — 실측 봉 · 따로 적을 것 없는 근사 봉은 null. */
  why: string | null;
  /** `why` 의 서버 코드(차트 그리기 구분용 — 화면에 쓰지 않음). */
  cause: string | null;
}

export interface CvdOverlay {
  rule_version: string | null;
  kernel_rule: string | null;
  period: (typeof CVD_PERIODS)[number];
  /** 봉과 같은 길이 — null = 이 쪽에 CVD 값이 오지 않은 봉(지난 쪽을 옛 서버에서 받음). */
  bars: (CvdBar | null)[];
  counts: { measured: number; approx: number; blank: number } | null;
  /** 창 전체가 계산되지 못한 까닭(서버 문장). */
  blank_reason: string | null;
}

function parseCvd(value: unknown, path: string, bars: number): CvdOverlay | null {
  if (value === null) return null;
  const v = obj(value, path);
  const head = {
    rule_version: strOrNull(opt(v, 'rule_version'), `${path}.rule_version`),
    kernel_rule: strOrNull(opt(v, 'kernel_rule'), `${path}.kernel_rule`),
    period: oneOf(has(v, 'period', path), `${path}.period`, CVD_PERIODS),
  };
  if (opt(v, 'basis') === null) {
    return { ...head, bars: Array.from({ length: bars }, () => null), counts: null, blank_reason: strOrNull(opt(v, 'values_blank_reason'), `${path}.values_blank_reason`) ?? NO_REASON };
  }
  const sized = <T>(key: string, parse: (x: unknown, p: string) => T): T[] => {
    const out = list(has(v, key, path), `${path}.${key}`, parse);
    if (out.length !== bars) fail(`${path}.${key}`, `봉 수(${bars})와 같은 길이`, out.length);
    return out;
  };
  const basis = sized('basis', (x, p) => (x === null ? null : oneOf(x, p, CVD_BASES)));
  const resolution = sized('resolution', (x, p) => strOrNull(x, p));
  const buy = sized('buy', (x, p) => numOrNull(x, p));
  const sell = sized('sell', (x, p) => numOrNull(x, p));
  const other = sized('other', (x, p) => numOrNull(x, p));
  const delta = sized('delta', (x, p) => numOrNull(x, p));
  const candles = sized('cvd', (x, p): [number, number, number, number] | null => {
    if (x === null) return null;
    const c = list(x, p, (y, q) => num(y, q));
    if (c.length !== 4) fail(p, '[시가, 고가, 저가, 종가]', c.length);
    return [c[0], c[1], c[2], c[3]];
  });
  const fresh = sized('fresh', (x, p) => boolOrNull(x, p) === true);
  const coverage = sized('coverage_ppm', (x, p) => numOrNull(x, p));
  const quality = opt(v, 'quality') === null ? Array.from({ length: bars }, () => null) : sized('quality', (x, p) => strOrNull(x, p));
  const why: (string | null)[] = Array.from({ length: bars }, () => null);
  const cause: (string | null)[] = Array.from({ length: bars }, () => null);
  list(has(v, 'spans', path), `${path}.spans`, (x, p) => {
    const sp = obj(x, p);
    const from = num(has(sp, 'from', p), `${p}.from`);
    const to = num(has(sp, 'to', p), `${p}.to`);
    if (!(Number.isInteger(from) && Number.isInteger(to) && from >= 0 && from <= to && to < bars)) fail(p, `0 ≤ from ≤ to < ${bars}`, `${from}–${to}`);
    const text = strOrNull(opt(sp, 'blank_reason'), `${p}.blank_reason`) ?? strOrNull(opt(sp, 'measured_blank_reason'), `${p}.measured_blank_reason`);
    const code = strOrNull(opt(sp, 'cause'), `${p}.cause`);
    for (let i = from; i <= to; i++) {
      why[i] = text;
      cause[i] = code;
    }
  });
  const counts = nullableObj(opt(v, 'counts'), `${path}.counts`, (c, p) => ({
    measured: num(has(c, 'measured', p), `${p}.measured`),
    approx: num(has(c, 'approx', p), `${p}.approx`),
    blank: num(has(c, 'blank', p), `${p}.blank`),
  }));
  return {
    ...head,
    bars: basis.map((b, i) => ({
      basis: b,
      resolution: resolution[i],
      buy: buy[i],
      sell: sell[i],
      other: other[i],
      delta: delta[i],
      candle: candles[i],
      fresh: fresh[i],
      coverage_ppm: coverage[i],
      quality: quality[i],
      why: why[i],
      cause: cause[i],
    })),
    counts,
    blank_reason: null,
  };
}

function parseSessionVwap(value: unknown, path: string, bars: number): SessionVwap | null {
  if (value === null) return null;
  const v = obj(value, path);
  const session = opt(v, 'session');
  return {
    rule_version: strOrNull(opt(v, 'rule_version'), `${path}.rule_version`),
    source: str(has(v, 'source', path), `${path}.source`),
    resolution: str(has(v, 'resolution', path), `${path}.resolution`),
    session:
      session === null
        ? null
        : (() => {
            const s = obj(session, `${path}.session`);
            const p = `${path}.session`;
            return {
              values: numList(has(s, 'values', p), `${p}.values`, bars),
              upper_1: numList(has(s, 'upper_1', p), `${p}.upper_1`, bars),
              lower_1: numList(has(s, 'lower_1', p), `${p}.lower_1`, bars),
              upper_2: numList(has(s, 'upper_2', p), `${p}.upper_2`, bars),
              lower_2: numList(has(s, 'lower_2', p), `${p}.lower_2`, bars),
            };
          })(),
    session_blank_reason: strOrNull(opt(v, 'session_blank_reason'), `${path}.session_blank_reason`),
    sessions:
      opt(v, 'sessions') === null
        ? []
        : list(opt(v, 'sessions'), `${path}.sessions`, (x, p) => {
            const s = obj(x, p);
            return {
              trade_date: str(has(s, 'trade_date', p), `${p}.trade_date`),
              first_bar_ts: num(has(s, 'first_bar_ts', p), `${p}.first_bar_ts`),
              bars: num(has(s, 'bars', p), `${p}.bars`),
              status: str(has(s, 'status', p), `${p}.status`),
              error: strOrNull(opt(s, 'error'), `${p}.error`),
            };
          }),
  };
}

function parseAvwap(value: unknown, path: string, bars: number): AvwapItem[] {
  if (value === null) return [];
  return list(value, path, (x, p) => {
    const a = obj(x, p);
    const series = opt(a, 'series');
    return {
      anchor_kind: oneOf(has(a, 'anchor_kind', p), `${p}.anchor_kind`, AVWAP_KINDS),
      anchor_at: strOrNull(opt(a, 'anchor_at'), `${p}.anchor_at`),
      anchor_at_blank_reason: strOrNull(opt(a, 'anchor_at_blank_reason'), `${p}.anchor_at_blank_reason`),
      anchor_ts: numOrNull(opt(a, 'anchor_ts'), `${p}.anchor_ts`),
      runner_label: strOrNull(opt(a, 'runner_label'), `${p}.runner_label`),
      basis: str(has(a, 'basis', p), `${p}.basis`),
      source: str(has(a, 'source', p), `${p}.source`),
      series: series === null ? null : numList(series, `${p}.series`, bars),
      series_blank_reason: strOrNull(opt(a, 'series_blank_reason'), `${p}.series_blank_reason`),
      last: numOrNull(opt(a, 'last'), `${p}.last`),
      bars: numOrNull(opt(a, 'bars'), `${p}.bars`),
    };
  });
}

const numList = (value: unknown, path: string, length: number): (number | null)[] => {
  const out = list(value, path, (v, p) => numOrNull(v, p));
  if (out.length !== length) fail(path, `봉 수(${length})와 같은 길이`, out.length);
  return out;
};

function parseOverlays(value: unknown, path: string, bars: number): ChartOverlays | null {
  if (value === null) return null;
  const o = obj(value, path);
  const sub = <T>(key: string, parse: (x: Obj, p: string) => T): T | null => nullableObj(opt(o, key), `${path}.${key}`, parse);
  /** 이동평균 목록(`ma` 단순 · `ema` 지수) — 창마다 값(봉과 같은 길이)·마지막 값·종가 대비 %. 키가 없으면(옛 서버) 빈 목록. */
  const averages = (key: 'ma' | 'ema') =>
    opt(o, key) === null
      ? []
      : list(opt(o, key), `${path}.${key}`, (v, p) => {
          const m = obj(v, p);
          return {
            window: num(has(m, 'window', p), `${p}.window`),
            values: numList(has(m, 'values', p), `${p}.values`, bars),
            last: numOrNull(opt(m, 'last'), `${p}.last`),
            close_vs_pct: numOrNull(opt(m, 'close_vs_pct'), `${p}.close_vs_pct`),
          };
        });
  return {
    rule_version: strOrNull(opt(o, 'rule_version'), `${path}.rule_version`),
    rules: json(opt(o, 'rules'), `${path}.rules`),
    input_basis: json(opt(o, 'input_basis'), `${path}.input_basis`),
    ma: averages('ma'),
    ema: averages('ema'),
    rsi: sub('rsi', (r, p) => ({
      period: num(has(r, 'period', p), `${p}.period`),
      values: numList(has(r, 'values', p), `${p}.values`, bars),
      last: numOrNull(opt(r, 'last'), `${p}.last`),
    })),
    macd: sub('macd', (m, p) => ({
      fast: num(has(m, 'fast', p), `${p}.fast`),
      slow: num(has(m, 'slow', p), `${p}.slow`),
      signal: num(has(m, 'signal', p), `${p}.signal`),
      macd: numList(has(m, 'macd', p), `${p}.macd`, bars),
      signal_line: numList(has(m, 'signal_line', p), `${p}.signal_line`, bars),
      histogram: numList(has(m, 'histogram', p), `${p}.histogram`, bars),
    })),
    bollinger: sub('bollinger', (b, p) => ({
      window: num(has(b, 'window', p), `${p}.window`),
      num_std: num(has(b, 'num_std', p), `${p}.num_std`),
      lower: numList(has(b, 'lower', p), `${p}.lower`, bars),
      mid: numList(has(b, 'mid', p), `${p}.mid`, bars),
      upper: numList(has(b, 'upper', p), `${p}.upper`, bars),
    })),
    change_pct: opt(o, 'change_pct') === null ? [] : numList(opt(o, 'change_pct'), `${path}.change_pct`, bars),
    volume_profile: sub('volume_profile', (v, p) => ({
      bars_used: numOrNull(opt(v, 'bars_used'), `${p}.bars_used`),
      from: strOrNull(opt(v, 'from'), `${p}.from`),
      to: strOrNull(opt(v, 'to'), `${p}.to`),
      poc_index: numOrNull(opt(v, 'poc_index'), `${p}.poc_index`),
      bins:
        opt(v, 'bins') === null
          ? null
          : list(opt(v, 'bins'), `${p}.bins`, (b, bp) => {
              const x = obj(b, bp);
              return {
                lo: num(has(x, 'lo', bp), `${bp}.lo`),
                hi: num(has(x, 'hi', bp), `${bp}.hi`),
                volume: num(has(x, 'volume', bp), `${bp}.volume`),
                share: num(has(x, 'share', bp), `${bp}.share`),
              };
            }),
      blank_reason: strOrNull(opt(v, 'blank_reason'), `${p}.blank_reason`),
      volume_bases: parseVolumeBases(opt(v, 'volume_bases'), `${p}.volume_bases`),
      value_area: nullableObj(opt(v, 'value_area'), `${p}.value_area`, (a, ap) => ({
        poc: num(has(a, 'poc', ap), `${ap}.poc`),
        vah: num(has(a, 'vah', ap), `${ap}.vah`),
        val: num(has(a, 'val', ap), `${ap}.val`),
        share_pct: num(has(a, 'share_pct', ap), `${ap}.share_pct`),
      })),
      value_area_blank_reason: strOrNull(opt(v, 'value_area_blank_reason'), `${p}.value_area_blank_reason`),
    })),
    vwap: parseSessionVwap(opt(o, 'vwap'), `${path}.vwap`, bars),
    avwap: parseAvwap(opt(o, 'avwap'), `${path}.avwap`, bars),
    cvd: parseCvd(opt(o, 'cvd'), `${path}.cvd`, bars),
    swings: sub('swings', (w, p) => ({
      pivots:
        opt(w, 'pivots') === null
          ? null
          : list(opt(w, 'pivots'), `${p}.pivots`, (v, pp) => {
              const x = obj(v, pp);
              return {
                date: strOrNull(opt(x, 'date'), `${pp}.date`),
                kind: oneOf(has(x, 'kind', pp), `${pp}.kind`, ['HIGH', 'LOW'] as const),
                price: decimal(has(x, 'price', pp), `${pp}.price`),
              };
            }),
      support: decimalOrNull(opt(w, 'support'), `${p}.support`),
      resistance: decimalOrNull(opt(w, 'resistance'), `${p}.resistance`),
      support_blank_reason: strOrNull(opt(w, 'support_blank_reason'), `${p}.support_blank_reason`),
      resistance_blank_reason: strOrNull(opt(w, 'resistance_blank_reason'), `${p}.resistance_blank_reason`),
      blank_reason: strOrNull(opt(w, 'blank_reason'), `${p}.blank_reason`),
    })),
    range_52w: sub('range_52w', (r, p) => ({
      sessions: numOrNull(opt(r, 'sessions'), `${p}.sessions`),
      high: decimalOrNull(opt(r, 'high'), `${p}.high`),
      high_date: strOrNull(opt(r, 'high_date'), `${p}.high_date`),
      low: decimalOrNull(opt(r, 'low'), `${p}.low`),
      low_date: strOrNull(opt(r, 'low_date'), `${p}.low_date`),
      close: decimalOrNull(opt(r, 'close'), `${p}.close`),
      position_pct: numOrNull(opt(r, 'position_pct'), `${p}.position_pct`),
      blank_reason: strOrNull(opt(r, 'blank_reason'), `${p}.blank_reason`),
    })),
    period_returns: sub('period_returns', (r, p) => {
      const n = (k: string) => numOrNull(opt(r, k), `${p}.${k}`);
      const why = (k: string) => strOrNull(opt(r, `${k}_blank_reason`), `${p}.${k}_blank_reason`);
      return {
        w1: n('w1'),
        m1: n('m1'),
        m3: n('m3'),
        m6: n('m6'),
        y1: n('y1'),
        ytd: n('ytd'),
        ytd_base_date: strOrNull(opt(r, 'ytd_base_date'), `${p}.ytd_base_date`),
        as_of: strOrNull(opt(r, 'as_of'), `${p}.as_of`),
        reasons: Object.fromEntries((['w1', 'm1', 'm3', 'm6', 'y1', 'ytd'] as const).map((k) => [k, why(k)])) as Record<PeriodKey, string | null>,
        blank_reason: strOrNull(opt(r, 'blank_reason'), `${p}.blank_reason`),
      };
    }),
    zones: parseZoneList(opt(o, 'zones'), `${path}.zones`),
    structure: parseMarketStructure(opt(o, 'structure'), `${path}.structure`),
    patterns: parseChartPatterns(opt(o, 'patterns'), `${path}.patterns`),
    setups: parseSetupOverlay(opt(o, 'setups'), `${path}.setups`),
    edge_stats: parseEdgeStats(opt(o, 'edge_stats'), `${path}.edge_stats`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`),
  };
}

/** 기간 변화율 칸(서버 `overlays.period_returns`). */
export type PeriodKey = 'w1' | 'm1' | 'm3' | 'm6' | 'y1' | 'ytd';

export interface PeriodReturns {
  w1: number | null;
  m1: number | null;
  m3: number | null;
  m6: number | null;
  y1: number | null;
  ytd: number | null;
  ytd_base_date: string | null;
  as_of: string | null;
  /** 값 없는 칸의 사유(서버 `<칸>_blank_reason`). */
  reasons: Record<PeriodKey, string | null>;
  blank_reason: string | null;
}

export interface Timeframe {
  tf: string;
  available: boolean;
  blank_reason: string | null;
}

/**
 * 일봉·주봉·월봉 행의 가격 기준(서버 DAT-13 뷰) — BACK_ADJUSTED = 서버가 원장 계수로 마지막 봉 기준에 맞춘 수정주가,
 * RAW_NO_ACTION = 닿는 기업행위 원장 행 없음(저장 봉 그대로), UNREADABLE = 기준을 읽지 못해 저장 봉 그대로(이유 있음).
 * 화면은 표시만 한다 — 계수를 계산하지 않는다(AGENTS §3).
 */
export const PRICE_BASIS_CODES = ['BACK_ADJUSTED', 'RAW_NO_ACTION', 'UNREADABLE'] as const;
export type PriceBasisCode = (typeof PRICE_BASIS_CODES)[number];

export interface PriceBasis {
  code: PriceBasisCode;
  /** 서버 글자 그대로. */
  text: string | null;
  policy: string | null;
  rule: string | null;
  as_of: string | null;
  lookahead_risk: boolean | null;
  migrated_volume_unverified: boolean | null;
  /** 겹침 값이 시작하는 거래일(마지막 단절 뒤) — 단절이 없으면 null. */
  overlay_from: string | null;
  blank_reason: string | null;
}

/** 서버가 수정에 쓴 기업행위 하나(종류·효력일·가격 계수 "분자/분모"). */
export interface AppliedAction {
  kind: string;
  ex_date: string | null;
  price_factor: string | null;
  status: string | null;
}

/** 서버 뷰가 잇지 못한 자리 — 그 뒤 첫 거래일과 사유(코드 + 서버 글자). */
export interface ChartCut {
  trade_date: string;
  /** 분봉 — 단절 뒤 첫 봉의 시작(유닉스 초). 일봉·옛 서버면 null(거래일로 자리를 찾는다). */
  row_ts: number | null;
  reason: string;
  text: string | null;
  action_kind: string | null;
  ex_date: string | null;
}

/** 팩트체크 판정(서버 `break_verdicts.v1`) — 그 판정이 기대는 근거. 화면은 옮겨 보여 주기만 한다. */
export interface BreakVerdictInfo {
  verdict: string;
  verdict_id: string;
  evidence_url: string | null;
  evidence_kind: string | null;
  evidence_summary: string | null;
  confidence: string | null;
  checker: string | null;
  checked_at: string | null;
  id_resolved_at: string | null;
}

/**
 * 큰 하루 변동 표지(서버 `break_marks`, 대표님 2026-10-10) — `PENDING_VERIFICATION`(원장이 설명하지 못하는 US 변동, 팩트체크 전 —
 * 자르지 않고 이어 그림) · `VERIFIED_REAL_MOVE` · `VERIFIED_DATA_ERROR`(단절에도 있음) · `ACTION_NOT_IN_LEDGER`. 판정은 서버 것.
 */
export interface BreakMark {
  trade_date: string;
  /** 분봉 — 그 세션 첫 봉의 시작(유닉스 초). 일봉이면 null. */
  row_ts: number | null;
  status: string;
  text: string | null;
  close_ratio: number | null;
  verdict: BreakVerdictInfo | null;
}

function parseBreakMarks(value: unknown, path: string): BreakMark[] | null {
  if (value === null) return null;
  return list(value, path, (v, p) => {
    const o = obj(v, p);
    return {
      trade_date: date(has(o, 'trade_date', p), `${p}.trade_date`),
      row_ts: numOrNull(opt(o, 'row_ts'), `${p}.row_ts`),
      status: str(has(o, 'status', p), `${p}.status`),
      text: strOrNull(opt(o, 'text'), `${p}.text`),
      close_ratio: numOrNull(opt(o, 'close_ratio'), `${p}.close_ratio`),
      verdict: nullableObj(opt(o, 'verdict'), `${p}.verdict`, (x, q) => ({
        verdict: str(has(x, 'verdict', q), `${q}.verdict`),
        verdict_id: str(has(x, 'verdict_id', q), `${q}.verdict_id`),
        evidence_url: strOrNull(opt(x, 'evidence_url'), `${q}.evidence_url`),
        evidence_kind: strOrNull(opt(x, 'evidence_kind'), `${q}.evidence_kind`),
        evidence_summary: strOrNull(opt(x, 'evidence_summary'), `${q}.evidence_summary`),
        confidence: strOrNull(opt(x, 'confidence'), `${q}.confidence`),
        checker: strOrNull(opt(x, 'checker'), `${q}.checker`),
        checked_at: strOrNull(opt(x, 'checked_at'), `${q}.checked_at`),
        id_resolved_at: strOrNull(opt(x, 'id_resolved_at'), `${q}.id_resolved_at`),
      })),
    };
  });
}

function parsePriceBasis(value: unknown, path: string): PriceBasis | null {
  return nullableObj(value, path, (o, p) => ({
    code: oneOf(has(o, 'code', p), `${p}.code`, PRICE_BASIS_CODES),
    text: strOrNull(opt(o, 'text'), `${p}.text`),
    policy: strOrNull(opt(o, 'policy'), `${p}.policy`),
    rule: strOrNull(opt(o, 'rule'), `${p}.rule`),
    as_of: timeOrNull(opt(o, 'as_of'), `${p}.as_of`),
    lookahead_risk: boolOrNull(opt(o, 'lookahead_risk'), `${p}.lookahead_risk`),
    migrated_volume_unverified: boolOrNull(opt(o, 'migrated_volume_unverified'), `${p}.migrated_volume_unverified`),
    overlay_from: dateOrNull(opt(o, 'overlay_from'), `${p}.overlay_from`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${p}.blank_reason`),
  }));
}

function parseAppliedActions(value: unknown, path: string): AppliedAction[] {
  if (value === null) return [];
  return list(value, path, (v, p) => {
    const o = obj(v, p);
    return {
      kind: str(has(o, 'kind', p), `${p}.kind`),
      ex_date: dateOrNull(opt(o, 'ex_date'), `${p}.ex_date`),
      price_factor: strOrNull(opt(o, 'price_factor'), `${p}.price_factor`),
      status: strOrNull(opt(o, 'status'), `${p}.status`),
    };
  });
}

function parseCuts(value: unknown, path: string): ChartCut[] | null {
  if (value === null) return null;
  return list(value, path, (v, p) => {
    const o = obj(v, p);
    return {
      trade_date: date(has(o, 'trade_date', p), `${p}.trade_date`),
      row_ts: numOrNull(opt(o, 'row_ts'), `${p}.row_ts`),
      reason: str(has(o, 'reason', p), `${p}.reason`),
      text: strOrNull(opt(o, 'text'), `${p}.text`),
      action_kind: strOrNull(opt(o, 'action_kind'), `${p}.action_kind`),
      ex_date: dateOrNull(opt(o, 'ex_date'), `${p}.ex_date`),
    };
  });
}

export interface ChartData {
  market: RuntimeMarket;
  symbol: string;
  tf: string;
  basis: string;
  bars: Bar[] | null;
  bars_blank_reason: string | null;
  /** 일봉 색인 상태(§19) — COMPLETE · PARTIAL(검증·해독 전인 달이 있어 그 달의 봉이 빠짐) · NOT_READY(창 안의 봉이 아직 없음, bars = null). */
  completeness: Completeness;
  pending_months: string[];
  completeness_blank_reason: string | null;
  bar_count: number;
  total_count: number | null;
  last_trade_date: string | null;
  as_of_blank_reason: string | null;
  received_at: string | null;
  months_read: string[];
  unread: string[];
  schema_versions: string[];
  id_schemes: string[];
  timeframes: Timeframe[];
  /** 분봉 응답의 시장 시간대(IANA) — 일봉은 null. */
  timezone: string | null;
  /** 분봉 행마다 세션(DAY·PRE·REGULAR·AFTER) — 옛 서버·일봉은 null. */
  sessions: (string | null)[] | null;
  /**
   * 행마다 봉 시작(유닉스 초) — 분봉은 시간 축(미장 주간거래 봉은 거래일이 다음 날이라 날짜·시각 열만으로는 순서가 안 선다),
   * 일·주·월봉은 쪽 넘기기 자리(기간 봉은 첫 세션의 시작)일 뿐 축은 거래일. 옛 서버의 일봉이면 null.
   */
  row_ts: number[] | null;
  /** 행마다 원천(LAKE · LAKE_REST · LIVE) — 일봉은 완료 봉 LAKE, 진행 중 일봉은 그 분봉들의 원천. */
  row_sources: string[] | null;
  /** 분봉 행마다 거래량 기준 코드(`volume_bases` 의 code) — 일봉·옛 서버면 null. */
  row_volume_basis: string[] | null;
  /** 이 응답의 분봉 거래량 기준들(서버 글자) — 일봉·옛 서버면 null. */
  volume_bases: VolumeBasis[] | null;
  /** 마지막 봉이 아직 형성 중인가(분봉 · 진행 중 일봉 · 기간이 끝나지 않았거나 진행 중 일봉을 담은 주봉·월봉). */
  forming_last: boolean;
  /** 일·주·월봉의 진행 중 일봉(서버가 그날 정규장 분봉을 묶은 봉)을 붙였는지와 그 사유 — 분봉·옛 서버면 null. */
  forming_daily: FormingDaily | null;
  /** 주봉·월봉의 묶기 규칙(서버 문장) — 일봉·분봉은 null. */
  rollup_rule: string | null;
  /** 주봉·월봉 행마다 묶인 세션 수 — 일봉·분봉은 null. */
  bar_sessions: number[] | null;
  /** 주봉·월봉 행마다 그 기간의 마지막 거래일 — 일봉·분봉은 null. */
  bar_last_trade_date: string[] | null;
  /** 서버가 적은 세션 규칙 한 줄(출처 메모). */
  session_rule: string | null;
  /** 차트 경로의 겹침 값 — P-01 미니 차트·옛 서버면 null. */
  overlays: ChartOverlays | null;
  /** 행의 가격 기준(일봉 뷰 — 분봉은 세션마다 그 일봉의 배수) — 옛 서버면 null(저장 봉 그대로, 기준 미표기). */
  price_basis: PriceBasis | null;
  /** 서버 뷰가 쓴 계수 판본(BACK_ADJUSTED 일 때만). */
  factor_revision: string | null;
  /** 수정에 쓴 기업행위 — 옛 서버·없으면 빈 목록. */
  applied_actions: AppliedAction[];
  /** 뷰가 잇지 못한 자리(서버) — null = 서버가 밝히지 않음(옛 서버·기준 미확인). */
  cuts: ChartCut[] | null;
  cuts_blank_reason: string | null;
  /** 큰 하루 변동 표지(서버) — null = 서버가 밝히지 않음(옛 서버·기준 미확인). */
  break_marks: BreakMark[] | null;
  /** 쪽 넘기기 — 이 응답을 끝낸 커서(요청한 `before`, 첫 쪽이면 null). */
  before: number | null;
  /** 이 응답의 첫 봉보다 오래된 봉이 더 있는가(분봉·일·주·월봉) — 옛 서버면 null(넘기기 없음). */
  has_older: boolean | null;
  /** 지난 쪽을 받을 커서(`before` 로 보낸다) — 더 없으면 null. */
  older_cursor: number | null;
}

export type ChartEnvelope = Envelope<typeof INSTRUMENT_SCHEMA.chart, ChartData>;

/** 서버 `forming_daily`(chart.rs "The forming daily bar") — 화면은 옮기기만 한다. */
export interface FormingDaily {
  state: 'APPENDED' | 'NOT_APPENDED';
  /** 붙이지 않은 사유 코드(EX_DATE_AFTER_DAILY_VIEW · UNREADABLE · INDEX_WARMING · MINUTES_UNREADABLE · NO_MINUTES · OLDER_PAGE …) — 붙였으면 null. */
  reason: string | null;
  /** 서버 문장(붙인 봉의 내용 또는 붙이지 않은 사유). */
  text: string;
  trade_date: string | null;
  minutes: number | null;
  first_minute: string | null;
  last_minute: string | null;
}

/** 진행 중 일봉 사유 중 화면이 줄로 밝히는 것(가격 기준 단절·읽기 실패) — 분봉 없음·지난 쪽은 조용히(정민님 주의 문구 최소화). */
export const FORMING_DAILY_STATED = ['EX_DATE_AFTER_DAILY_VIEW', 'UNREADABLE', 'MINUTES_UNREADABLE', 'AGGREGATE_FAILED'] as const;

function parseFormingDaily(value: unknown, path: string): FormingDaily | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    state: oneOf(has(o, 'state', path), `${path}.state`, ['APPENDED', 'NOT_APPENDED'] as const),
    reason: strOrNull(has(o, 'reason', path), `${path}.reason`),
    text: str(has(o, 'text', path), `${path}.text`),
    trade_date: dateOrNull(has(o, 'trade_date', path), `${path}.trade_date`),
    minutes: numOrNull(has(o, 'minutes', path), `${path}.minutes`),
    first_minute: strOrNull(has(o, 'first_minute', path), `${path}.first_minute`),
    last_minute: strOrNull(has(o, 'last_minute', path), `${path}.last_minute`),
  };
}

function parseBars(columns: unknown, rows: unknown, path: string): Bar[] | null {
  const cols = list(columns, `${path}.columns`, (v, p) => str(v, p));
  const intraday = cols.join() === INTRADAY_COLUMNS.join();
  if (!intraday && cols.join() !== CHART_COLUMNS.join()) fail(`${path}.columns`, `${CHART_COLUMNS.join(',')} 또는 ${INTRADAY_COLUMNS.join(',')}`, columns);
  if (rows === null) return null;
  const width = intraday ? INTRADAY_COLUMNS.length : CHART_COLUMNS.length;
  const k = intraday ? 1 : 0;
  return list(rows, `${path}.rows`, (v, p) => {
    if (!Array.isArray(v) || v.length !== width) fail(p, `${width}칸 행`, v);
    const bar: Bar = {
      date: date(v[0], `${p}[0]`),
      open: decimal(v[1 + k], `${p}[${1 + k}]`),
      high: decimal(v[2 + k], `${p}[${2 + k}]`),
      low: decimal(v[3 + k], `${p}[${3 + k}]`),
      close: decimal(v[4 + k], `${p}[${4 + k}]`),
      volume: num(v[5 + k], `${p}[${5 + k}]`),
      turnover: decimalOrNull(v[6 + k], `${p}[${6 + k}]`),
      quality: str(v[7 + k], `${p}[${7 + k}]`),
    };
    if (intraday) {
      const t = str(v[1], `${p}[1]`);
      if (!/^\d{2}:\d{2}$/.test(t)) fail(`${p}[1]`, 'HH:MM', t);
      bar.time = t;
    }
    return bar;
  });
}

function parseTimeframes(value: unknown, path: string): Timeframe[] {
  return list(value, path, (v, p) => {
    const o = obj(v, p);
    return {
      tf: str(has(o, 'tf', p), `${p}.tf`),
      available: has(o, 'available', p) === true,
      blank_reason: blankReasonRequired(o, p),
    };
  });
}

export function parseChart(raw: unknown): ChartEnvelope {
  const env = parseEnvelope(raw, INSTRUMENT_SCHEMA.chart, (value, path) => parseChartData(obj(value, path), path));
  return env;
}

function parseChartData(o: Obj, path: string): ChartData {
  const data = parseChartBase(o, path);
  data.overlays = parseOverlays(opt(o, 'overlays'), `${path}.overlays`, data.bars?.length ?? 0);
  return data;
}

function parseChartBase(o: Obj, path: string): ChartData {
  const strs = (key: string) => list(has(o, key, path), `${path}.${key}`, (v, p) => str(v, p));
  return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      symbol: str(has(o, 'symbol', path), `${path}.symbol`),
      tf: str(has(o, 'tf', path), `${path}.tf`),
      basis: str(has(o, 'basis', path), `${path}.basis`),
      bars: parseBars(has(o, 'columns', path), has(o, 'rows', path), path),
      bars_blank_reason: strOrNull(has(o, 'rows_blank_reason', path), `${path}.rows_blank_reason`),
      completeness: oneOf(has(o, 'completeness', path), `${path}.completeness`, COMPLETENESS),
      pending_months: strs('pending_months'),
      completeness_blank_reason: strOrNull(has(o, 'completeness_blank_reason', path), `${path}.completeness_blank_reason`),
      bar_count: num(has(o, 'bar_count', path), `${path}.bar_count`),
      total_count: numOrNull(has(o, 'total_count', path), `${path}.total_count`),
      last_trade_date: dateOrNull(has(o, 'last_trade_date', path), `${path}.last_trade_date`),
      as_of_blank_reason: strOrNull(has(o, 'as_of_blank_reason', path), `${path}.as_of_blank_reason`),
      received_at: timeOrNull(has(o, 'received_at', path), `${path}.received_at`),
      months_read: strs('months_read'),
      unread: strs('unread'),
      schema_versions: strs('schema_versions'),
      id_schemes: strs('id_schemes'),
      timeframes: parseTimeframes(has(o, 'timeframes', path), `${path}.timeframes`),
      timezone: strOrNull(opt(o, 'timezone'), `${path}.timezone`),
      sessions: opt(o, 'sessions') === null ? null : list(opt(o, 'sessions'), `${path}.sessions`, (v, p) => strOrNull(v, p)),
      row_ts: opt(o, 'row_ts') === null ? null : list(opt(o, 'row_ts'), `${path}.row_ts`, (v, p) => num(v, p)),
      row_sources: opt(o, 'row_sources') === null ? null : list(opt(o, 'row_sources'), `${path}.row_sources`, (v, p) => str(v, p)),
      row_volume_basis: opt(o, 'row_volume_basis') === null ? null : list(opt(o, 'row_volume_basis'), `${path}.row_volume_basis`, (v, p) => str(v, p)),
      volume_bases: parseVolumeBases(opt(o, 'volume_bases'), `${path}.volume_bases`),
      forming_last: opt(o, 'forming_last') === true,
      forming_daily: parseFormingDaily(opt(o, 'forming_daily'), `${path}.forming_daily`),
      rollup_rule: strOrNull(opt(o, 'rollup_rule'), `${path}.rollup_rule`),
      bar_sessions: opt(o, 'bar_sessions') === null ? null : list(opt(o, 'bar_sessions'), `${path}.bar_sessions`, (v, p) => num(v, p)),
      bar_last_trade_date: opt(o, 'bar_last_trade_date') === null ? null : list(opt(o, 'bar_last_trade_date'), `${path}.bar_last_trade_date`, (v, p) => date(v, p)),
      session_rule: strOrNull(opt(o, 'session_rule'), `${path}.session_rule`),
      overlays: null,
      price_basis: parsePriceBasis(opt(o, 'price_basis'), `${path}.price_basis`),
      factor_revision: strOrNull(opt(o, 'factor_revision'), `${path}.factor_revision`),
      applied_actions: parseAppliedActions(opt(o, 'applied_actions'), `${path}.applied_actions`),
      cuts: parseCuts(opt(o, 'cuts'), `${path}.cuts`),
      cuts_blank_reason: strOrNull(opt(o, 'cuts_blank_reason'), `${path}.cuts_blank_reason`),
      break_marks: parseBreakMarks(opt(o, 'break_marks'), `${path}.break_marks`),
      before: numOrNull(opt(o, 'before'), `${path}.before`),
      has_older: boolOrNull(opt(o, 'has_older'), `${path}.has_older`),
      older_cursor: numOrNull(opt(o, 'older_cursor'), `${path}.older_cursor`),
    };
}

// ─────────────────────────────── ui.runtime_instrument.v1 ───────────────────────────────

export const INSTRUMENT_SOURCE_STATUSES = ['READY', 'NOT_READY', 'NOT_CONFIGURED'] as const;

export interface InstrumentSource {
  kind: 'RUNTIME';
  status: (typeof INSTRUMENT_SOURCE_STATUSES)[number];
  blank_reason: string | null;
}

export interface ScenarioCard {
  slot: string;
  candidate: CandidateRow;
}

export interface InstrumentTimelineRow {
  at: string;
  /** 후보 상태 전이만(2026-10-18 — 미진입 결정은 `no_trades` 한 곳, DESK-1018 §3.4). */
  kind: 'CANDIDATE';
  candidate_id: string;
  strategy_id: string | null;
  state: string | null;
  terminal_reason: string | null;
  reasons: string[] | null;
}

/**
 * 러너 지지 존(runtime.sqlite 세대 17) — 러너가 판정에 쓰는 STRUCTURE.ZONES 최신 값 그대로: 기준가(그 시각 종가),
 * 그 아래 가장 가까운 지지 존, 사실의 시각. 없으면 NOT_READY 와 이유. 옛 모델이면 null.
 */
export interface StructureZone {
  status: 'READY' | 'NOT_READY';
  blank_reason: string | null;
  text: string;
  instrument_id: string | null;
  anchor: string | null;
  has_zone: boolean;
  lo: string | null;
  hi: string | null;
  role: string | null;
  /** 기준 봉의 세션 날짜 — 차트 상자의 시작. */
  as_of_date: string | null;
  occurred_at: string | null;
  available_at: string | null;
  published_at: string | null;
  quality: string | null;
  revision: number | null;
}

function parseStructureZone(value: unknown, path: string): StructureZone | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    status: oneOf(has(o, 'status', path), `${path}.status`, ['READY', 'NOT_READY'] as const),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    text: str(has(o, 'text', path), `${path}.text`),
    instrument_id: strOrNull(has(o, 'instrument_id', path), `${path}.instrument_id`),
    anchor: strOrNull(has(o, 'anchor', path), `${path}.anchor`),
    has_zone: has(o, 'has_zone', path) === true,
    lo: strOrNull(has(o, 'lo', path), `${path}.lo`),
    hi: strOrNull(has(o, 'hi', path), `${path}.hi`),
    role: strOrNull(has(o, 'role', path), `${path}.role`),
    as_of_date: strOrNull(has(o, 'as_of_date', path), `${path}.as_of_date`),
    occurred_at: timeOrNull(has(o, 'occurred_at', path), `${path}.occurred_at`),
    available_at: timeOrNull(has(o, 'available_at', path), `${path}.available_at`),
    published_at: timeOrNull(has(o, 'published_at', path), `${path}.published_at`),
    quality: strOrNull(has(o, 'quality', path), `${path}.quality`),
    revision: numOrNull(has(o, 'revision', path), `${path}.revision`),
  };
}

export interface BotData {
  market: RuntimeMarket;
  symbol: string;
  name: string | null;
  name_blank_reason: string | null;
  runtime_source: InstrumentSource;
  instrument_ids: string[];
  /** 러너 유니버스 안(true) · 밖(false) · 모름(null — 배포 미지정·설정 없음). */
  tracked: boolean | null;
  tracked_blank_reason: string | null;
  /** 러너 기준가(세대 10) — 옛 모델이면 null. */
  current: MarkBlock | null;
  /** 러너 봉 저장소 완료 일봉의 52주 범위와 기준가 위치 — 옛 모델이면 null. */
  week52: Week52 | null;
  /** 러너 지지 존(세대 17) — 옛 모델이면 null. */
  structure_zone: StructureZone | null;
  scenario_cards: ScenarioCard[];
  scenario_cards_total_count: number;
  scenario_blank_reason: string | null;
  open: CandidateRow[];
  closed: CandidateRow[];
  closed_total_count: number;
  positions: PositionRow[];
  closed_positions: number;
  /** 봇 판단 표(G13, judge_view) — 옛 서버면 null(사유 = judge_blank_reason). */
  judge: JudgeRow[] | null;
  judge_blank_reason: string | null;
  timeline: InstrumentTimelineRow[];
  gaps: Gap[];
  row_defects: { table: string; key: string; reason: string }[];
  defects: RowDefect[];
}

export type BotEnvelope = Envelope<typeof INSTRUMENT_SCHEMA.bot, BotData>;

function parseInstrumentSource(value: unknown, path: string): InstrumentSource {
  const o = obj(value, path);
  if (has(o, 'kind', path) !== 'RUNTIME') fail(`${path}.kind`, '"RUNTIME"', o.kind);
  return {
    kind: 'RUNTIME',
    status: oneOf(has(o, 'status', path), `${path}.status`, INSTRUMENT_SOURCE_STATUSES),
    blank_reason: blankReasonRequired(o, path),
  };
}

function parseCard(value: unknown, path: string): ScenarioCard {
  const o = obj(value, path);
  return { slot: str(has(o, 'slot', path), `${path}.slot`), candidate: parseCandidateRow(has(o, 'candidate', path), `${path}.candidate`) };
}

function parseTimelineRow(value: unknown, path: string): InstrumentTimelineRow {
  const o = obj(value, path);
  const reasons = has(o, 'reasons', path);
  return {
    at: time(has(o, 'at', path), `${path}.at`),
    kind: oneOf(has(o, 'kind', path), `${path}.kind`, ['CANDIDATE'] as const),
    candidate_id: str(has(o, 'candidate_id', path), `${path}.candidate_id`),
    strategy_id: strOrNull(has(o, 'strategy_id', path), `${path}.strategy_id`),
    state: strOrNull(has(o, 'state', path), `${path}.state`),
    terminal_reason: strOrNull(has(o, 'terminal_reason', path), `${path}.terminal_reason`),
    reasons: reasons === null ? null : list(reasons, `${path}.reasons`, (v, p) => str(v, p)),
  };
}

function parseBotData(o: Obj, path: string, defects: RowDefect[]): BotData {
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
    symbol: str(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    name_blank_reason: strOrNull(has(o, 'name_blank_reason', path), `${path}.name_blank_reason`),
    runtime_source: parseInstrumentSource(has(o, 'runtime_source', path), `${path}.runtime_source`),
    instrument_ids: list(has(o, 'instrument_ids', path), `${path}.instrument_ids`, (v, p) => str(v, p)),
    tracked: boolOrNull(has(o, 'tracked', path), `${path}.tracked`),
    tracked_blank_reason: strOrNull(has(o, 'tracked_blank_reason', path), `${path}.tracked_blank_reason`),
    current: parseMark(opt(o, 'current'), `${path}.current`),
    week52: parseWeek52(opt(o, 'week52'), `${path}.week52`),
    structure_zone: parseStructureZone(opt(o, 'structure_zone'), `${path}.structure_zone`),
    scenario_cards: lenientList(has(o, 'scenario_cards', path), `${path}.scenario_cards`, parseCard, defects, looseId('slot')),
    scenario_cards_total_count: num(has(o, 'scenario_cards_total_count', path), `${path}.scenario_cards_total_count`),
    scenario_blank_reason: strOrNull(has(o, 'scenario_blank_reason', path), `${path}.scenario_blank_reason`),
    open: lenientList(has(o, 'open', path), `${path}.open`, parseCandidateRow, defects, looseId('candidate_id')),
    closed: lenientList(has(o, 'closed', path), `${path}.closed`, parseCandidateRow, defects, looseId('candidate_id')),
    closed_total_count: num(has(o, 'closed_total_count', path), `${path}.closed_total_count`),
    positions: lenientList(has(o, 'positions', path), `${path}.positions`, parsePositionRow, defects, looseId('position_id')),
    closed_positions: num(has(o, 'closed_positions', path), `${path}.closed_positions`),
    judge: (() => {
      const v = opt(o, 'judge');
      return v === undefined || v === null ? null : lenientList(v, `${path}.judge`, parseJudgeRow, defects, looseId('entity_id'));
    })(),
    judge_blank_reason:
      opt(o, 'judge') === undefined
        ? '서버가 판단 층 표를 싣지 않음(이전 판 서버)'
        : strOrNull(opt(o, 'judge_blank_reason') ?? null, `${path}.judge_blank_reason`),
    timeline: lenientList(has(o, 'timeline', path), `${path}.timeline`, parseTimelineRow, defects, looseId('candidate_id')),
    gaps: parseGaps(has(o, 'gaps', path), `${path}.gaps`),
    row_defects: list(has(o, 'row_defects', path), `${path}.row_defects`, (v, p) => {
      const d = obj(v, p);
      return { table: str(has(d, 'table', p), `${p}.table`), key: str(has(d, 'key', p), `${p}.key`), reason: str(has(d, 'reason', p), `${p}.reason`) };
    }),
    defects,
  };
}

export function parseBot(raw: unknown): BotEnvelope {
  return parseEnvelope(raw, INSTRUMENT_SCHEMA.bot, (value, path) => parseBotData(obj(value, path), path, []));
}

// ─────────────────────────────── ui.symbol_quick.v1 ───────────────────────────────

export interface QuickData {
  market: RuntimeMarket;
  symbol: string;
  name: string | null;
  name_blank_reason: string | null;
  header: { sector: string | null; industry: string | null; corp_class: string | null; snapshot: Block; valuation: Block } | null;
  analysis_blank_reason: string | null;
  mini: {
    bars: Bar[] | null;
    bars_blank_reason: string | null;
    last_trade_date: string | null;
    completeness: Completeness;
    completeness_blank_reason: string | null;
    /** 마지막 봉이 진행 중 일봉(그날 일봉 커밋 전 — 서버 `forming_daily`)인가 — 옛 서버면 false. */
    forming_last: boolean;
    /** 미니 차트의 셋업(STR-31 §6 `mini.overlays.setups` — 같은 item, 마지막 봉 기준 준비) — 옛 서버면 null. */
    setups: SetupOverlay | null;
  };
  bot: {
    runtime_source: InstrumentSource;
    tracked: boolean | null;
    tracked_blank_reason: string | null;
    current: MarkBlock | null;
    open_count: number | null;
    card: ScenarioCard | null;
    scenario_cards_total_count: number;
    scenario_blank_reason: string | null;
    positions: PositionRow[];
  };
  lead_disclosure: EventRow | null;
  recent_events: { id: string; type: string; title: string | null; at: string | null; date: string | null }[];
  /** 관계 상위 3(§21 소속 묶음마다 시총 큰 순 3 · 연계 자산) — 지도 명부에 없으면 null + 사유. */
  relations: QuickRelations | null;
  relations_blank_reason: string | null;
  defects: RowDefect[];
}

export interface QuickRelatedGroup {
  kind: string;
  code: string;
  name: string | null;
  name_status: NameStatus;
  connects: boolean;
  basis: string | null;
  peer_count: number;
  top: { code: string; name: string; mcap: number | null }[];
  blank_reason: string | null;
}

export interface QuickRelations {
  mcap_unit: string;
  groups: QuickRelatedGroup[];
  links: { relation_type: string | null; label: string | null; other: { market: RuntimeMarket | null; code: string; name: string | null } }[];
  links_total_count: number;
  links_blank_reason: string | null;
}

function parseQuickRelations(o: Obj, path: string): QuickRelations {
  return {
    mcap_unit: str(has(o, 'mcap_unit', path), `${path}.mcap_unit`),
    groups: list(has(o, 'groups', path), `${path}.groups`, (v, gp) => {
      const g = obj(v, gp);
      return {
        kind: str(has(g, 'kind', gp), `${gp}.kind`),
        code: str(has(g, 'code', gp), `${gp}.code`),
        name: strOrNull(has(g, 'name', gp), `${gp}.name`),
        name_status: oneOf(has(g, 'name_status', gp), `${gp}.name_status`, NAME_STATUSES),
        connects: has(g, 'connects', gp) === true,
        basis: strOrNull(has(g, 'basis', gp), `${gp}.basis`),
        peer_count: num(has(g, 'peer_count', gp), `${gp}.peer_count`),
        top: list(has(g, 'top', gp), `${gp}.top`, (m, mp) => {
          const x = obj(m, mp);
          return { code: str(has(x, 'code', mp), `${mp}.code`), name: str(has(x, 'name', mp), `${mp}.name`), mcap: numOrNull(has(x, 'mcap', mp), `${mp}.mcap`) };
        }),
        blank_reason: strOrNull(has(g, 'blank_reason', gp), `${gp}.blank_reason`),
      };
    }),
    links: list(has(o, 'links', path), `${path}.links`, (v, lp) => {
      const l = obj(v, lp);
      const other = obj(has(l, 'other', lp), `${lp}.other`);
      const op = `${lp}.other`;
      const m = has(other, 'market', op);
      return {
        relation_type: strOrNull(has(l, 'relation_type', lp), `${lp}.relation_type`),
        label: strOrNull(has(l, 'label', lp), `${lp}.label`),
        other: {
          market: m === null ? null : oneOf(m, `${op}.market`, MARKETS),
          code: str(has(other, 'code', op), `${op}.code`),
          name: strOrNull(opt(other, 'name'), `${op}.name`),
        },
      };
    }),
    links_total_count: num(has(o, 'links_total_count', path), `${path}.links_total_count`),
    links_blank_reason: strOrNull(has(o, 'links_blank_reason', path), `${path}.links_blank_reason`),
  };
}

export type QuickEnvelope = Envelope<typeof INSTRUMENT_SCHEMA.quick, QuickData>;

export function parseQuick(raw: unknown): QuickEnvelope {
  return parseEnvelope(raw, INSTRUMENT_SCHEMA.quick, (value, path) => {
    const o = obj(value, path);
    const defects: RowDefect[] = [];
    const m = obj(has(o, 'mini_chart', path), `${path}.mini_chart`);
    const b = obj(has(o, 'bot', path), `${path}.bot`);
    const bp = `${path}.bot`;
    const lead = has(o, 'lead_disclosure', path);
    const card = has(b, 'card', bp);
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      symbol: str(has(o, 'symbol', path), `${path}.symbol`),
      name: strOrNull(has(o, 'name', path), `${path}.name`),
      name_blank_reason: strOrNull(has(o, 'name_blank_reason', path), `${path}.name_blank_reason`),
      header: nullableObj(has(o, 'header', path), `${path}.header`, (h, hp) => ({
        sector: strOrNull(has(h, 'sector', hp), `${hp}.sector`),
        industry: strOrNull(has(h, 'industry', hp), `${hp}.industry`),
        corp_class: strOrNull(has(h, 'corp_class', hp), `${hp}.corp_class`),
        snapshot: parseBlock(has(h, 'snapshot', hp), `${hp}.snapshot`),
        valuation: parseBlock(has(h, 'valuation', hp), `${hp}.valuation`),
      })),
      analysis_blank_reason: strOrNull(has(o, 'analysis_blank_reason', path), `${path}.analysis_blank_reason`),
      mini: {
        bars: parseBars(has(m, 'columns', path), has(m, 'rows', path), `${path}.mini_chart`),
        bars_blank_reason: strOrNull(has(m, 'rows_blank_reason', path), `${path}.mini_chart.rows_blank_reason`),
        last_trade_date: dateOrNull(has(m, 'last_trade_date', path), `${path}.mini_chart.last_trade_date`),
        completeness: oneOf(has(m, 'completeness', path), `${path}.mini_chart.completeness`, COMPLETENESS),
        completeness_blank_reason: strOrNull(has(m, 'completeness_blank_reason', path), `${path}.mini_chart.completeness_blank_reason`),
        forming_last: opt(m, 'forming_last') === true,
        setups: (() => {
          const mo = opt(m, 'overlays');
          return mo === null || mo === undefined ? null : parseSetupOverlay(opt(obj(mo, `${path}.mini_chart.overlays`), 'setups'), `${path}.mini_chart.overlays.setups`);
        })(),
      },
      bot: {
        runtime_source: parseInstrumentSource(has(b, 'runtime_source', bp), `${bp}.runtime_source`),
        tracked: boolOrNull(has(b, 'tracked', bp), `${bp}.tracked`),
        tracked_blank_reason: strOrNull(has(b, 'tracked_blank_reason', bp), `${bp}.tracked_blank_reason`),
        current: parseMark(opt(b, 'current'), `${bp}.current`),
        open_count: numOrNull(has(b, 'open_count', bp), `${bp}.open_count`),
        card: card === null ? null : parseCard(card, `${bp}.card`),
        scenario_cards_total_count: num(has(b, 'scenario_cards_total_count', bp), `${bp}.scenario_cards_total_count`),
        scenario_blank_reason: strOrNull(has(b, 'scenario_blank_reason', bp), `${bp}.scenario_blank_reason`),
        positions: lenientList(has(b, 'positions', bp), `${bp}.positions`, parsePositionRow, defects, looseId('position_id')),
      },
      lead_disclosure: lead === null ? null : parseEventRow(lead, `${path}.lead_disclosure`, defects),
      recent_events: list(has(o, 'recent_events', path), `${path}.recent_events`, (v, p) => {
        const e = obj(v, p);
        return {
          id: str(has(e, 'id', p), `${p}.id`),
          type: str(has(e, 'type', p), `${p}.type`),
          title: strOrNull(has(e, 'title', p), `${p}.title`),
          at: timeOrNull(has(e, 'at', p), `${p}.at`),
          date: dateOrNull(has(e, 'date', p), `${p}.date`),
        };
      }),
      relations: nullableObj(has(o, 'relations', path), `${path}.relations`, parseQuickRelations),
      relations_blank_reason: strOrNull(has(o, 'relations_blank_reason', path), `${path}.relations_blank_reason`),
      defects,
    };
  });
}

export type InstrumentEnvelope =
  | OverviewEnvelope
  | ChartEnvelope
  | BotEnvelope
  | QuickEnvelope
  | ResearchHistoryEnvelope
  | StockHoldersEnvelope
  | FundViewEnvelope
  | OverlapEnvelope
  | FlowIntradayEnvelope;

export function parseInstrument(kind: InstrumentRequest['kind'], raw: unknown): InstrumentEnvelope {
  switch (kind) {
    case 'researchHistory':
      return parseResearchHistory(raw);
    case 'overview':
      return parseOverview(raw);
    case 'chart':
      return parseChart(raw);
    case 'bot':
      return parseBot(raw);
    case 'quick':
      return parseQuick(raw);
    case 'fundHolders':
      return parseStockHolders(raw);
    case 'fund':
      return parseFundView(raw);
    case 'fundOverlap':
      return parseOverlap(raw);
    case 'flowIntraday':
      return parseFlowIntraday(raw);
  }
}
