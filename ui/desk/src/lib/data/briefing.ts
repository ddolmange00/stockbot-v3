/**
 * plan/UI.md §15 브리핑 조회 모델 v1 — 타입과 런타임 가드(§14 규칙 상속: 봉투 · null + blank_reason · RFC3339 UTC · 날짜 "YYYY-MM-DD").
 * 모양은 §15 필드 목록 + 생산자(`rust/stock-host/src/surface_http/briefing.rs`)가 실제로 싣는 형태를 따른다.
 *
 * - 구획(절) 상태는 생산자 판정 그대로 `state{status, health, error_code, as_of, as_of_date, as_of_basis, blank_reason}` —
 *   화면은 칸마다 보인다. 구획이 export 에 없으면 서버가 같은 모양에 null + 사유를 싣는다.
 * - 구획에서 그대로 옮긴 값은 구획이 없으면 null 이다(목록도) — 가드는 null 을 빈 목록으로 바꾸지 않는다.
 * - [통합·국장·미장]은 한 응답에 두 시장(모든 행에 `market`) — 거르기는 화면이 한다(요청은 다시 보내지 않는다).
 * - 순서·선별은 서버 규칙 그대로(화면은 순서를 바꾸지 않는다).
 * - §15 가 이름만 적고 하위 필드를 정하지 않은 값은 형식 미정 — 평평한 행(외부·야간 행, 섹터 수급 43행, 실적 부가값 등)은
 *   `Row`(문자열·숫자·불리언·null 값만), 중첩될 수 있는 값(캘린더 해석·반응, 후보 등급, 사건 해석의 칸, 리포트 사실 값)은
 *   JSON 그대로 두고, 화면은 원문 키·값(JSON)으로만 그린다.
 */
import { SCHEMA } from './contracts';
import { parseMacroEconomicReading } from './macroEconomicReading';
import { parseSessionBriefs, type SessionBriefs } from './sessionBriefs';
import { parseCandidateRow, parseRuntimeSource, type CandidateRow as RunnerCandidateRow, type RuntimeSource } from './runtime';
import {
  ContractError,
  arr,
  blankReasonOptional,
  blankReasonRequired,
  boolOrNull,
  date,
  dateOrNull,
  fail,
  has,
  idString,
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
  scalar,
  str,
  strOrNull,
  timeOrNull,
  type Envelope,
  type JsonObject,
  type Obj,
  type ListCut,
  type RowDefect,
  type Scalar,
} from './guard';

export type { ListCut, RowDefect } from './guard';

// ─────────────────────────────── 공통 ───────────────────────────────

/** 생산자 `_section_health` 어휘. `RETIRED_PRODUCER` = 생산자가 퇴역한 동결 구획(서버 desk_projection::RETIRED_PRODUCER) — 늦은 값이 아니라 현재 관측이 없는 값. */
export const SECTION_HEALTH = ['LIVE', 'PARTIAL', 'PENDING', 'EMPTY', 'UNSUPPORTED', 'STALE', 'BROKEN', 'RETIRED_PRODUCER'] as const;
export type SectionHealth = (typeof SECTION_HEALTH)[number];

/**
 * `SECTION` = 구획 자체 시각 · `EXPORT_CUTOFF` = 구획 시각이 없어 export 컷오프로 채운 값(관측 시각이 아니다) ·
 * `LAKE_AVAILABLE_AT` = lake feature 를 우리가 받은 시각(ui.market_context.v1).
 */
export const AS_OF_BASES = ['SECTION', 'EXPORT_CUTOFF', 'LAKE_AVAILABLE_AT'] as const;
export type AsOfBasis = (typeof AS_OF_BASES)[number];

export interface SectionState {
  /** 생산자 구획 `status` 원문(구획마다 어휘가 다르다 — OBSERVED · VALID · UNAVAILABLE_NO_APPROVED_MODEL …). */
  status: string | null;
  health: SectionHealth | null;
  error_code: string | null;
  as_of: string | null;
  /** 구획 as_of 가 날짜뿐이면 여기(그때 as_of 는 null). */
  as_of_date: string | null;
  as_of_basis: AsOfBasis | null;
  blank_reason: string | null;
}

export function parseState(value: unknown, path: string): SectionState {
  const o = obj(value, path);
  return {
    status: strOrNull(has(o, 'status', path), `${path}.status`),
    health: oneOfOrNull(has(o, 'health', path), `${path}.health`, SECTION_HEALTH),
    error_code: strOrNull(has(o, 'error_code', path), `${path}.error_code`),
    as_of: timeOrNull(has(o, 'as_of', path), `${path}.as_of`),
    as_of_date: dateOrNull(opt(o, 'as_of_date'), `${path}.as_of_date`),
    as_of_basis: oneOfOrNull(has(o, 'as_of_basis', path), `${path}.as_of_basis`, AS_OF_BASES),
    blank_reason: blankReasonRequired(o, path),
  };
}

function stateOrNull(value: unknown, path: string): SectionState | null {
  return value === null ? null : parseState(value, path);
}

/** 형식 미정 행 — 원문 키와 원시 값만 남긴다(중첩 객체·목록은 버린다). */
export type Row = Readonly<Record<string, Scalar>>;

export function parseRow(value: unknown, path: string): Row {
  const o = obj(value, path);
  const out: Record<string, Scalar> = {};
  for (const [k, v] of Object.entries(o)) {
    if (v === null || typeof v === 'string' || typeof v === 'boolean' || (typeof v === 'number' && Number.isFinite(v))) out[k] = v;
  }
  return out;
}

/** 형식 미정 행 목록 — 구획이 없으면 null(빈 목록으로 바꾸지 않는다). 객체가 아닌 행은 행 결함(`sink`). */
function rowsOrNull(value: unknown, path: string, sink: RowDefect[]): Row[] | null {
  return value === null ? null : lenientList(value, path, parseRow, sink);
}

function rows(value: unknown, path: string, sink: RowDefect[]): Row[] {
  return lenientList(value, path, parseRow, sink);
}

/** `{이름: 수}` 집계(`by_quality` 등) — 이름 순서는 응답 그대로. */
function counts(value: unknown, path: string): [string, number][] | null {
  if (value === null) return null;
  const o = obj(value, path);
  return Object.entries(o).map(([k, v]) => {
    const n = intOrNull(v, `${path}.${k}`);
    if (n === null) fail(`${path}.${k}`, '0 이상 정수', v);
    return [k, n];
  });
}

function datesOrNull(value: unknown, path: string): string[] | null {
  return value === null ? null : list(value, path, date);
}

export const MARKETS = ['KR', 'US'] as const;
export type Market = (typeof MARKETS)[number];

// ─────────────────────────────── ui.briefing.v1 ───────────────────────────────

export interface BriefingHeader {
  state: SectionState | null;
  session_date: string | null;
  basis: string | null;
  status: 'OBSERVED' | 'UNAVAILABLE' | null;
  anchor_dates: { market_context: string | null; market_flows: string | null; sector_flow: string | null; sector_rs: string | null } | null;
  /** 생산자가 기준일보다 이전이라 판정한 원천(구획이 없으면 null). */
  stale_sources: { section: string; source_date: string | null; session_date: string | null }[] | null;
  export_as_of: string | null;
  blank_reason: string | null;
}

export interface GapForecast {
  state: SectionState;
  forecast_pct: number | null;
  interval_low: number | null;
  interval_high: number | null;
  prob_gap_up: number | null;
  model_version: string | null;
  training_end_session: string | null;
  n_train: number | null;
  walk_forward_mae: number | null;
  direction_hit_rate: number | null;
  authority: string | null;
  /** 쓴 입력의 이름(값의 하위 필드는 형식 미정 — 이름만 그린다). 구획이 없으면 null. */
  inputs_used: string[] | null;
  /** 뺀 입력 — 이름과 사유 원문. 구획이 없으면 null. */
  excluded_inputs: [string, unknown][] | null;
}

export const SUMMARY_STATUSES = ['LIVE', 'STALE', 'MISSING'] as const;

export interface SessionSummary {
  state: SectionState | null;
  /** 서버 판정(D1): STALE = 해석 `kst_date` < 브리핑 `session_date`. 판정할 날짜가 없으면 null + 사유. */
  status: (typeof SUMMARY_STATUSES)[number] | null;
  market_thesis: string | null;
  us_impact_on_kr: string | null;
  flow_summary: string | null;
  caveats: string | null;
  ai: { model: string | null; generated_at: string | null; kst_date: string | null } | null;
  blank_reason: string | null;
}

export const REPORT_KINDS = ['PREMARKET', 'INTRADAY', 'POSTMARKET'] as const;
export type ReportKind = (typeof REPORT_KINDS)[number];

export interface ReportKindStatus {
  status: string | null;
  item_count: number | null;
  last_successful_at: string | null;
  last_successful_session_date: string | null;
}

export interface ReportsStatus {
  state: SectionState | null;
  status: string | null;
  session_date: string | null;
  /** 응답에 없는 종류는 null(구획이 없으면 모두 null). */
  kinds: Record<ReportKind, ReportKindStatus | null>;
  available_dates: string[] | null;
  non_trading_dates: string[] | null;
  error_count: number | null;
  blank_reason: string | null;
}

export interface External {
  /** 판단 권한(서버 `CONTEXT_ONLY` — 연구 전용, 러너가 읽지 않음) — 옛 서버면 null. */
  authority: string | null;
  night_products: { state: SectionState; source: string | null; tokenized: Row[] | null; gdr: Row[] | null };
  tokenized_markets: { state: SectionState; source: string | null; counts: [string, number][] | null; kr_underlying: Row[]; backed_spot: Row[] };
  position_consensus: {
    state: SectionState;
    source: string | null;
    source_type: string | null;
    disclaimer: string | null;
    registered_count: number | null;
    unmapped_count: number | null;
    rows: Row[] | null;
  };
  context_signals: {
    state: SectionState;
    policy_version: string | null;
    authority: string | null;
    durable_status: string | null;
    row_count: number | null;
    by_quality: [string, number][] | null;
    by_judgment: [string, number][] | null;
    /** `aggregate_score` 가 중립 50 에서 먼 순 6(서버 선별) — 행에 서버가 채운 `name`·`blank_reason`. */
    top: Row[];
  };
  products_ai: { external_products_summary: string | null; model: string | null; generated_at: string | null; blank_reason: string | null };
}

export interface BriefingData {
  header: BriefingHeader;
  gap_forecast: GapForecast;
  session_summary: SessionSummary;
  /** 시장 탭 × 단계 세션 브리핑(§15 계약 메모 2026-09-27) — I 세션 요약 칸이 탭마다 이 값을 그린다. */
  session_briefs: SessionBriefs;
  reports: ReportsStatus;
  external: External;
  blank_reason: string | null;
  /** 화면 가드가 뺀 형식 결함 행(생산자 필드 아님 — 목록 경로 · 사유 원문). */
  row_defects: RowDefect[];
}

export type BriefingEnvelope = Envelope<typeof SCHEMA.briefing, BriefingData>;

function parseReportKinds(value: unknown, path: string): Record<ReportKind, ReportKindStatus | null> {
  const out = { PREMARKET: null, INTRADAY: null, POSTMARKET: null } as Record<ReportKind, ReportKindStatus | null>;
  if (value === null) return out;
  const o = obj(value, path);
  for (const kind of REPORT_KINDS) {
    const p = `${path}.${kind}`;
    out[kind] = nullableObj(opt(o, kind), p, (k, kp) => ({
      status: strOrNull(has(k, 'status', kp), `${kp}.status`),
      item_count: intOrNull(has(k, 'item_count', kp), `${kp}.item_count`),
      last_successful_at: timeOrNull(has(k, 'last_successful_at', kp), `${kp}.last_successful_at`),
      last_successful_session_date: dateOrNull(has(k, 'last_successful_session_date', kp), `${kp}.last_successful_session_date`),
    }));
  }
  return out;
}

function parseBriefingData(value: unknown, path: string): BriefingData {
  const o = obj(value, path);
  const h = obj(has(o, 'header', path), `${path}.header`);
  const hp = `${path}.header`;
  const g = obj(has(o, 'gap_forecast', path), `${path}.gap_forecast`);
  const gp = `${path}.gap_forecast`;
  const s = obj(has(o, 'session_summary', path), `${path}.session_summary`);
  const sp = `${path}.session_summary`;
  const r = obj(has(o, 'reports', path), `${path}.reports`);
  const rp = `${path}.reports`;
  const x = obj(has(o, 'external', path), `${path}.external`);
  const xp = `${path}.external`;
  const section = <T>(key: string, parse: (so: Obj, p: string) => T): T => parse(obj(has(x, key, xp), `${xp}.${key}`), `${xp}.${key}`);
  const inputs = has(g, 'inputs_used', gp);
  const excluded = has(g, 'excluded_inputs', gp);
  const defects: RowDefect[] = [];
  return {
    header: {
      state: stateOrNull(opt(h, 'state'), `${hp}.state`),
      session_date: dateOrNull(has(h, 'session_date', hp), `${hp}.session_date`),
      basis: strOrNull(has(h, 'basis', hp), `${hp}.basis`),
      status: oneOfOrNull(has(h, 'status', hp), `${hp}.status`, ['OBSERVED', 'UNAVAILABLE'] as const),
      anchor_dates: nullableObj(has(h, 'anchor_dates', hp), `${hp}.anchor_dates`, (a, ap) => ({
        market_context: dateOrNull(opt(a, 'market_context'), `${ap}.market_context`),
        market_flows: dateOrNull(opt(a, 'market_flows'), `${ap}.market_flows`),
        sector_flow: dateOrNull(opt(a, 'sector_flow'), `${ap}.sector_flow`),
        sector_rs: dateOrNull(opt(a, 'sector_rs'), `${ap}.sector_rs`),
      })),
      stale_sources: (() => {
        const v = has(h, 'stale_sources', hp);
        return v === null
          ? null
          : lenientList(
              v,
              `${hp}.stale_sources`,
              (e, p) => {
                const so = obj(e, p);
                return {
                  section: str(has(so, 'section', p), `${p}.section`),
                  source_date: dateOrNull(has(so, 'source_date', p), `${p}.source_date`),
                  session_date: dateOrNull(has(so, 'session_date', p), `${p}.session_date`),
                };
              },
              defects,
              looseId('section'),
            );
      })(),
      export_as_of: timeOrNull(has(h, 'export_as_of', hp), `${hp}.export_as_of`),
      blank_reason: blankReasonRequired(h, hp),
    },
    gap_forecast: {
      state: parseState(has(g, 'state', gp), `${gp}.state`),
      forecast_pct: numOrNull(has(g, 'forecast_pct', gp), `${gp}.forecast_pct`),
      interval_low: numOrNull(has(g, 'interval_low', gp), `${gp}.interval_low`),
      interval_high: numOrNull(has(g, 'interval_high', gp), `${gp}.interval_high`),
      prob_gap_up: numOrNull(has(g, 'prob_gap_up', gp), `${gp}.prob_gap_up`),
      model_version: strOrNull(has(g, 'model_version', gp), `${gp}.model_version`),
      training_end_session: strOrNull(has(g, 'training_end_session', gp), `${gp}.training_end_session`),
      n_train: intOrNull(has(g, 'n_train', gp), `${gp}.n_train`),
      walk_forward_mae: numOrNull(has(g, 'walk_forward_mae', gp), `${gp}.walk_forward_mae`),
      direction_hit_rate: numOrNull(has(g, 'direction_hit_rate', gp), `${gp}.direction_hit_rate`),
      authority: strOrNull(has(g, 'authority', gp), `${gp}.authority`),
      inputs_used: inputs === null ? null : Object.keys(obj(inputs, `${gp}.inputs_used`)),
      excluded_inputs: excluded === null ? null : Object.entries(obj(excluded, `${gp}.excluded_inputs`)),
    },
    session_summary: {
      state: stateOrNull(opt(s, 'state'), `${sp}.state`),
      status: oneOfOrNull(has(s, 'status', sp), `${sp}.status`, SUMMARY_STATUSES),
      market_thesis: strOrNull(has(s, 'market_thesis', sp), `${sp}.market_thesis`),
      us_impact_on_kr: strOrNull(has(s, 'us_impact_on_kr', sp), `${sp}.us_impact_on_kr`),
      flow_summary: strOrNull(has(s, 'flow_summary', sp), `${sp}.flow_summary`),
      caveats: strOrNull(has(s, 'caveats', sp), `${sp}.caveats`),
      ai: nullableObj(has(s, 'ai', sp), `${sp}.ai`, (a, ap) => ({
        model: strOrNull(has(a, 'model', ap), `${ap}.model`),
        generated_at: timeOrNull(has(a, 'generated_at', ap), `${ap}.generated_at`),
        kst_date: dateOrNull(has(a, 'kst_date', ap), `${ap}.kst_date`),
      })),
      blank_reason: blankReasonRequired(s, sp),
    },
    session_briefs: parseSessionBriefs(has(o, 'session_briefs', path), `${path}.session_briefs`),
    reports: {
      state: stateOrNull(opt(r, 'state'), `${rp}.state`),
      status: strOrNull(has(r, 'status', rp), `${rp}.status`),
      session_date: dateOrNull(has(r, 'session_date', rp), `${rp}.session_date`),
      kinds: parseReportKinds(has(r, 'kinds', rp), `${rp}.kinds`),
      available_dates: datesOrNull(has(r, 'available_dates', rp), `${rp}.available_dates`),
      non_trading_dates: datesOrNull(has(r, 'non_trading_dates', rp), `${rp}.non_trading_dates`),
      error_count: intOrNull(has(r, 'error_count', rp), `${rp}.error_count`),
      blank_reason: blankReasonRequired(r, rp),
    },
    external: {
      authority: strOrNull(opt(x, 'authority'), `${xp}.authority`),
      night_products: section('night_products', (so, p) => ({
        state: parseState(has(so, 'state', p), `${p}.state`),
        source: strOrNull(has(so, 'source', p), `${p}.source`),
        tokenized: rowsOrNull(has(so, 'tokenized', p), `${p}.tokenized`, defects),
        gdr: rowsOrNull(has(so, 'gdr', p), `${p}.gdr`, defects),
      })),
      tokenized_markets: section('tokenized_markets', (so, p) => ({
        state: parseState(has(so, 'state', p), `${p}.state`),
        source: strOrNull(has(so, 'source', p), `${p}.source`),
        counts: counts(has(so, 'counts', p), `${p}.counts`),
        kr_underlying: rows(has(so, 'kr_underlying', p), `${p}.kr_underlying`, defects),
        backed_spot: rows(has(so, 'backed_spot', p), `${p}.backed_spot`, defects),
      })),
      position_consensus: section('position_consensus', (so, p) => ({
        state: parseState(has(so, 'state', p), `${p}.state`),
        source: strOrNull(has(so, 'source', p), `${p}.source`),
        source_type: strOrNull(has(so, 'source_type', p), `${p}.source_type`),
        disclaimer: strOrNull(has(so, 'disclaimer', p), `${p}.disclaimer`),
        registered_count: intOrNull(has(so, 'registered_count', p), `${p}.registered_count`),
        unmapped_count: intOrNull(has(so, 'unmapped_count', p), `${p}.unmapped_count`),
        rows: rowsOrNull(has(so, 'rows', p), `${p}.rows`, defects),
      })),
      context_signals: section('context_signals', (so, p) => ({
        state: parseState(has(so, 'state', p), `${p}.state`),
        policy_version: strOrNull(has(so, 'policy_version', p), `${p}.policy_version`),
        authority: strOrNull(has(so, 'authority', p), `${p}.authority`),
        durable_status: strOrNull(has(so, 'durable_status', p), `${p}.durable_status`),
        row_count: intOrNull(has(so, 'row_count', p), `${p}.row_count`),
        by_quality: counts(has(so, 'by_quality', p), `${p}.by_quality`),
        by_judgment: counts(has(so, 'by_judgment', p), `${p}.by_judgment`),
        top: rows(has(so, 'top', p), `${p}.top`, defects),
      })),
      products_ai: section('products_ai', (so, p) => ({
        external_products_summary: strOrNull(has(so, 'external_products_summary', p), `${p}.external_products_summary`),
        model: strOrNull(has(so, 'model', p), `${p}.model`),
        generated_at: timeOrNull(has(so, 'generated_at', p), `${p}.generated_at`),
        blank_reason: blankReasonOptional(so, p),
      })),
    },
    blank_reason: blankReasonOptional(o, path),
    row_defects: defects,
  };
}

export function parseBriefing(raw: unknown): BriefingEnvelope {
  return parseEnvelope(raw, SCHEMA.briefing, parseBriefingData);
}

// ─────────────────────────────── ui.sector_flow.v1 ───────────────────────────────

export interface KrRsSector {
  sector: string;
  rank: number | null;
  rs_pct: number | null;
  cap_weighted_return_pct: number | null;
  market_return_pct: number | null;
  member_count: number | null;
  is_leading: boolean | null;
  is_lagging: boolean | null;
}

/** 투자자 유형별 순매수 한 날(plan/UI.md §23 — 생산자 `investor_flow` 원값, 수량·금액 단위는 블록의 단위 칸). */
export interface InvestorFlowRow {
  date: string | null;
  foreign_net_qty: number | null;
  foreign_net_value: number | null;
  institution_net_qty: number | null;
  institution_net_value: number | null;
  individual_net_qty: number | null;
  individual_net_value: number | null;
  pension_net_qty: number | null;
  pension_net_value: number | null;
}

const INVESTOR_KEYS = [
  'foreign_net_qty',
  'foreign_net_value',
  'institution_net_qty',
  'institution_net_value',
  'individual_net_qty',
  'individual_net_value',
  'pension_net_qty',
  'pension_net_value',
] as const;

export function parseInvestorFlowRow(value: unknown, path: string): InvestorFlowRow {
  const o = obj(value, path);
  const row = { date: dateOrNull(has(o, 'date', path), `${path}.date`) } as InvestorFlowRow;
  for (const key of INVESTOR_KEYS) row[key] = numOrNull(opt(o, key) ?? null, `${path}.${key}`);
  return row;
}

/** 국장 시장 합계 투자자 수급(§23 `investor_market`) — `status` 가 OK 가 아니면 나머지는 null + 사유. */
export interface InvestorMarket {
  status: string;
  blank_reason: string | null;
  through_session: string | null;
  generated_at: string | null;
  source: string | null;
  qty_unit: string | null;
  qty_unit_verified: boolean;
  value_unit: string | null;
  value_unit_verified: boolean;
  unit_note: string | null;
  boards: { board: string | null; through_session: string | null; rows: InvestorFlowRow[]; rows_total_count: number | null; blank_reason: string | null }[];
}

function parseInvestorMarket(value: unknown, path: string): InvestorMarket | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, path);
  const status = str(has(o, 'status', path), `${path}.status`);
  const ok = status === 'OK';
  return {
    status,
    blank_reason: strOrNull(opt(o, 'blank_reason') ?? null, `${path}.blank_reason`),
    through_session: ok ? dateOrNull(has(o, 'through_session', path), `${path}.through_session`) : null,
    generated_at: ok ? timeOrNull(has(o, 'generated_at', path), `${path}.generated_at`) : null,
    source: ok ? strOrNull(has(o, 'source', path), `${path}.source`) : null,
    qty_unit: ok ? strOrNull(has(o, 'qty_unit', path), `${path}.qty_unit`) : null,
    qty_unit_verified: ok ? boolOrNull(has(o, 'qty_unit_verified', path), `${path}.qty_unit_verified`) === true : false,
    value_unit: ok ? strOrNull(has(o, 'value_unit', path), `${path}.value_unit`) : null,
    value_unit_verified: ok ? boolOrNull(has(o, 'value_unit_verified', path), `${path}.value_unit_verified`) === true : false,
    unit_note: ok ? strOrNull(has(o, 'unit_note', path), `${path}.unit_note`) : null,
    boards: ok
      ? list(has(o, 'boards', path), `${path}.boards`, (v, p) => {
          const b = obj(v, p);
          return {
            board: strOrNull(has(b, 'board', p), `${p}.board`),
            through_session: dateOrNull(has(b, 'through_session', p), `${p}.through_session`),
            rows: list(has(b, 'rows', p), `${p}.rows`, parseInvestorFlowRow),
            rows_total_count: intOrNull(has(b, 'rows_total_count', p), `${p}.rows_total_count`),
            blank_reason: strOrNull(has(b, 'blank_reason', p), `${p}.blank_reason`),
          };
        })
      : [],
  };
}

/** 미장 FINRA 장외 공매도 거래량(§23 `us_short_volume`) — 수급이 아닌 별도 축. `basis` 가 그 한계 문장(생산자 원문). */
export interface UsShortVolume {
  status: string;
  blank_reason: string | null;
  trade_date: string | null;
  generated_at: string | null;
  source: string | null;
  basis: string | null;
  totals: { symbols: number | null; short_volume: number | null; total_volume: number | null; short_ratio: number | null; universe_symbols: number | null; missing_symbols: number | null } | null;
  sectors: { sector: string | null; symbols: number | null; short_volume: number | null; total_volume: number | null; short_ratio: number | null }[] | null;
  sectors_blank_reason: string | null;
}

function parseUsShortVolume(value: unknown, path: string): UsShortVolume | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, path);
  const status = str(has(o, 'status', path), `${path}.status`);
  const blank = strOrNull(opt(o, 'blank_reason') ?? null, `${path}.blank_reason`);
  if (status !== 'OK') {
    return { status, blank_reason: blank, trade_date: null, generated_at: null, source: null, basis: null, totals: null, sectors: null, sectors_blank_reason: null };
  }
  const t = obj(has(o, 'totals', path), `${path}.totals`);
  const tp = `${path}.totals`;
  const n = (src: Obj, key: string, p: string) => numOrNull(has(src, key, p), `${p}.${key}`);
  return {
    status,
    blank_reason: blank,
    trade_date: dateOrNull(has(o, 'trade_date', path), `${path}.trade_date`),
    generated_at: timeOrNull(has(o, 'generated_at', path), `${path}.generated_at`),
    source: strOrNull(has(o, 'source', path), `${path}.source`),
    basis: strOrNull(has(o, 'basis', path), `${path}.basis`),
    totals: {
      symbols: n(t, 'symbols', tp),
      short_volume: n(t, 'short_volume', tp),
      total_volume: n(t, 'total_volume', tp),
      short_ratio: n(t, 'short_ratio', tp),
      universe_symbols: n(t, 'universe_symbols', tp),
      missing_symbols: n(t, 'missing_symbols', tp),
    },
    sectors:
      has(o, 'sectors', path) === null
        ? null
        : list(has(o, 'sectors', path), `${path}.sectors`, (v, p) => {
            const s = obj(v, p);
            return { sector: strOrNull(has(s, 'sector', p), `${p}.sector`), symbols: n(s, 'symbols', p), short_volume: n(s, 'short_volume', p), total_volume: n(s, 'total_volume', p), short_ratio: n(s, 'short_ratio', p) };
          }),
    sectors_blank_reason: strOrNull(has(o, 'sectors_blank_reason', path), `${path}.sectors_blank_reason`),
  };
}

export interface FlowBoard {
  board: string;
  /** 보드 행 상태 원문. */
  state: string | null;
  flow_asof_session: string | null;
  source: string | null;
  foreign_net_z20: number | null;
  inst_net_z20: number | null;
  /** 외국인 5·20일 누적 순매수 — 필드 이름과 달리 단위는 `unit` 이 정한다(§15 검수 반영). */
  foreign_cum5_krw: number | null;
  foreign_cum20_krw: number | null;
  /** 누적 값의 단위(SHARES = 주 · KRW = 원 · null = 서버도 모름 — 사유는 `blank_reason`) — 화면은 이 값으로만 표기한다(view.ts flowCum). */
  unit: string | null;
  /** 단위 근거 원문(예: 생산자 문서). */
  unit_basis: string | null;
  /** 단위 규모(1주 / 1천주 등)를 원 명세와 대조했는지 — true 가 아니면 화면은 접미사 없이 숫자 + "단위 미확인"(§15 flows). */
  unit_verified: boolean | null;
  /** 검증하지 못한 사유 원문. */
  unit_verified_reason: string | null;
  /** 보드 행 사유 원문(단위 미상 사유 등). */
  blank_reason: string | null;
}

export interface SectorFlowData {
  kr_rs: {
    state: SectionState;
    /** 생산자 기준일 원문(형식 그대로 — 예: "20260922"). */
    ref_date: string | null;
    asof: string | null;
    freshness: string | null;
    sectors: KrRsSector[] | null;
    blank_reason: string | null;
  };
  /** 나이가 다른 두 축(실시간 · 일간)을 합치지 않는다. 행 = 형식 미정(symbol · label · change_pct 등 원문). */
  us_sectors: {
    state: SectionState | null;
    live: { fetched_at: string | null; source: string | null; blank_reason: string | null; rows: Row[] | null };
    daily: { kst_date: string | null; fetched_at: string | null; rows: Row[] | null; blank_reason: string | null };
  };
  flows: {
    state: SectionState;
    /** 보드 최신 수급 기준 거래일. */
    as_of_session: string | null;
    computed_at: string | null;
    source: string | null;
    source_contract: string | null;
    freshness: string | null;
    boards: FlowBoard[] | null;
    blank_reason: string | null;
  };
  /** 미장 투자자 수급 — 원천이 없어 null(화면 "미지원" 칩) + 사유. */
  us_flows: Row | null;
  us_flows_blank_reason: string | null;
  /** 국장 시장 합계 투자자 수급(§23, 생산자 investor_flow) — 서버가 싣지 않으면 null. */
  investor_market: InvestorMarket | null;
  /** 미장 FINRA 장외 공매도 거래량 — 수급이 아닌 별도 축(§23). */
  us_short_volume: UsShortVolume | null;
  sector_flows: {
    state: SectionState;
    data_date: string | null;
    asof: string | null;
    /** 금액 단위 원문(KIS_TR_PBMN = 백만원) — 화면이 환산하지 않는다. */
    source_unit: string | null;
    universe_count: number | null;
    covered_count: number | null;
    freshness: string | null;
    /**
     * 행 = 생산자 sector_flow.v1 행 원문(형식 미정 — `textField` 등으로 관대하게 읽는다). `board`(KOSPI·KOSDAQ — KIS 업종코드가
     * 보드마다 따로라 같은 이름이 두 행일 수 있어 생산자가 싣는 보드) · `board_blank_reason` 은 없을 수 있다(이전 스냅샷 = 보드 미표기).
     */
    sectors: Row[] | null;
    blank_reason: string | null;
  };
  /**
   * 섹터 가격 × 수급 분석(§15) — 행 = 섹터별 `signal` 코드 · `direction` 라벨 · 수치만(형식 미정 — 원문 키·값).
   * 규칙이 조립한 문장(`headline` · `highlights` · 행의 `interpretation`)은 서버가 싣지 않는다. 생산자가 날짜 불일치로 결합을
   * 거부하면 그 사유는 `state.blank_reason` 원문.
   */
  analysis: {
    state: SectionState;
    data_date: string | null;
    price_date: string | null;
    flow_date: string | null;
    authority: string | null;
    rows: unknown[] | null;
  };
  blank_reason: string | null;
  /** 화면 가드가 뺀 형식 결함 행(생산자 필드 아님). */
  row_defects: RowDefect[];
  /** 응답 1MB 상한으로 잘린 목록. */
  list_cuts: ListCut[];
}

export type SectorFlowEnvelope = Envelope<typeof SCHEMA.sectorFlow, SectorFlowData>;

function parseSectorFlowData(value: unknown, path: string): SectorFlowData {
  const o = obj(value, path);
  const sec = (key: string): [Obj, string] => [obj(has(o, key, path), `${path}.${key}`), `${path}.${key}`];
  const [rs, rsp] = sec('kr_rs');
  const [us, usp] = sec('us_sectors');
  const [fl, flp] = sec('flows');
  const [sf, sfp] = sec('sector_flows');
  const [an, anp] = sec('analysis');
  const live = obj(has(us, 'live', usp), `${usp}.live`);
  const daily = obj(has(us, 'daily', usp), `${usp}.daily`);
  const sectors = has(rs, 'sectors', rsp);
  const boards = has(fl, 'boards', flp);
  const listOrNull = (v: unknown, p: string) => (v === null ? null : arr(v, p));
  const defects: RowDefect[] = [];
  const cuts: ListCut[] = [];
  const sfSectors = rowsOrNull(has(sf, 'sectors', sfp), `${sfp}.sectors`, defects);
  if (sfSectors) listCut(sf, 'sectors', sfp, sfSectors.length, cuts);
  return {
    kr_rs: {
      state: parseState(has(rs, 'state', rsp), `${rsp}.state`),
      ref_date: strOrNull(has(rs, 'ref_date', rsp), `${rsp}.ref_date`),
      asof: timeOrNull(has(rs, 'asof', rsp), `${rsp}.asof`),
      freshness: strOrNull(has(rs, 'freshness', rsp), `${rsp}.freshness`),
      sectors:
        sectors === null
          ? null
          : lenientList(
              sectors,
              `${rsp}.sectors`,
              (v, p) => {
                const so = obj(v, p);
                return {
                  sector: str(has(so, 'sector', p), `${p}.sector`),
                  rank: intOrNull(has(so, 'rank', p), `${p}.rank`),
                  rs_pct: numOrNull(has(so, 'rs_pct', p), `${p}.rs_pct`),
                  cap_weighted_return_pct: numOrNull(has(so, 'cap_weighted_return_pct', p), `${p}.cap_weighted_return_pct`),
                  market_return_pct: numOrNull(has(so, 'market_return_pct', p), `${p}.market_return_pct`),
                  member_count: intOrNull(has(so, 'member_count', p), `${p}.member_count`),
                  is_leading: boolOrNull(has(so, 'is_leading', p), `${p}.is_leading`),
                  is_lagging: boolOrNull(has(so, 'is_lagging', p), `${p}.is_lagging`),
                };
              },
              defects,
              looseId('sector'),
            ),
      blank_reason: blankReasonOptional(rs, rsp),
    },
    us_sectors: {
      state: stateOrNull(opt(us, 'state'), `${usp}.state`),
      live: {
        fetched_at: timeOrNull(has(live, 'fetched_at', `${usp}.live`), `${usp}.live.fetched_at`),
        source: strOrNull(has(live, 'source', `${usp}.live`), `${usp}.live.source`),
        blank_reason: blankReasonRequired(live, `${usp}.live`),
        rows: rowsOrNull(has(live, 'rows', `${usp}.live`), `${usp}.live.rows`, defects),
      },
      daily: {
        kst_date: dateOrNull(has(daily, 'kst_date', `${usp}.daily`), `${usp}.daily.kst_date`),
        fetched_at: timeOrNull(has(daily, 'fetched_at', `${usp}.daily`), `${usp}.daily.fetched_at`),
        rows: rowsOrNull(has(daily, 'rows', `${usp}.daily`), `${usp}.daily.rows`, defects),
        blank_reason: blankReasonOptional(daily, `${usp}.daily`),
      },
    },
    flows: {
      state: parseState(has(fl, 'state', flp), `${flp}.state`),
      as_of_session: dateOrNull(has(fl, 'as_of_session', flp), `${flp}.as_of_session`),
      computed_at: timeOrNull(has(fl, 'computed_at', flp), `${flp}.computed_at`),
      source: strOrNull(has(fl, 'source', flp), `${flp}.source`),
      source_contract: strOrNull(has(fl, 'source_contract', flp), `${flp}.source_contract`),
      freshness: strOrNull(has(fl, 'freshness', flp), `${flp}.freshness`),
      boards:
        boards === null
          ? null
          : lenientList(
              boards,
              `${flp}.boards`,
              (v, p) => {
                const b = obj(v, p);
                return {
                  board: str(has(b, 'board', p), `${p}.board`),
                  state: strOrNull(has(b, 'state', p), `${p}.state`),
                  flow_asof_session: dateOrNull(has(b, 'flow_asof_session', p), `${p}.flow_asof_session`),
                  source: strOrNull(has(b, 'source', p), `${p}.source`),
                  foreign_net_z20: numOrNull(has(b, 'foreign_net_z20', p), `${p}.foreign_net_z20`),
                  inst_net_z20: numOrNull(has(b, 'inst_net_z20', p), `${p}.inst_net_z20`),
                  foreign_cum5_krw: numOrNull(has(b, 'foreign_cum5_krw', p), `${p}.foreign_cum5_krw`),
                  foreign_cum20_krw: numOrNull(has(b, 'foreign_cum20_krw', p), `${p}.foreign_cum20_krw`),
                  unit: strOrNull(has(b, 'unit', p), `${p}.unit`),
                  unit_basis: strOrNull(has(b, 'unit_basis', p), `${p}.unit_basis`),
                  unit_verified: boolOrNull(has(b, 'unit_verified', p), `${p}.unit_verified`),
                  unit_verified_reason: strOrNull(has(b, 'unit_verified_reason', p), `${p}.unit_verified_reason`),
                  blank_reason: blankReasonOptional(b, p),
                };
              },
              defects,
              looseId('board'),
            ),
      blank_reason: blankReasonOptional(fl, flp),
    },
    us_flows: nullableObj(has(o, 'us_flows', path), `${path}.us_flows`, (u, p) => parseRow(u, p)),
    us_flows_blank_reason: strOrNull(opt(o, 'us_flows_blank_reason'), `${path}.us_flows_blank_reason`),
    investor_market: parseInvestorMarket(opt(o, 'investor_market'), `${path}.investor_market`),
    us_short_volume: parseUsShortVolume(opt(o, 'us_short_volume'), `${path}.us_short_volume`),
    sector_flows: {
      state: parseState(has(sf, 'state', sfp), `${sfp}.state`),
      data_date: dateOrNull(has(sf, 'data_date', sfp), `${sfp}.data_date`),
      asof: timeOrNull(has(sf, 'asof', sfp), `${sfp}.asof`),
      source_unit: strOrNull(has(sf, 'source_unit', sfp), `${sfp}.source_unit`),
      universe_count: intOrNull(has(sf, 'universe_count', sfp), `${sfp}.universe_count`),
      covered_count: intOrNull(has(sf, 'covered_count', sfp), `${sfp}.covered_count`),
      freshness: strOrNull(has(sf, 'freshness', sfp), `${sfp}.freshness`),
      sectors: sfSectors,
      blank_reason: blankReasonOptional(sf, sfp),
    },
    analysis: {
      state: parseState(has(an, 'state', anp), `${anp}.state`),
      data_date: dateOrNull(has(an, 'data_date', anp), `${anp}.data_date`),
      price_date: dateOrNull(has(an, 'price_date', anp), `${anp}.price_date`),
      flow_date: dateOrNull(has(an, 'flow_date', anp), `${anp}.flow_date`),
      authority: strOrNull(has(an, 'authority', anp), `${anp}.authority`),
      rows: listOrNull(has(an, 'rows', anp), `${anp}.rows`),
    },
    blank_reason: blankReasonOptional(o, path),
    row_defects: defects,
    list_cuts: cuts,
  };
}

export function parseSectorFlow(raw: unknown): SectorFlowEnvelope {
  return parseEnvelope(raw, SCHEMA.sectorFlow, parseSectorFlowData);
}

// ─────────────────────────────── ui.calendar.v1 ───────────────────────────────

export const CALENDAR_KINDS = ['MACRO', 'EARNINGS'] as const;

export interface CalendarRow {
  id: string;
  market: string;
  kind: (typeof CALENDAR_KINDS)[number];
  code: string | null;
  title: string | null;
  label: string | null;
  at: string | null;
  /** KST 날짜(발표 시각이 있으면 그 KST 날짜) — 없으면 null. */
  date: string | null;
  /** 중요도 — 일정 해석 생산자의 선언 규칙 값(§24 · 없으면 null, 화면은 계약 공백 칸). */
  importance: string | null;
  /** 중요도를 낸 선언 규칙(규칙 판본 · 규칙 · 근거 필드) — 없으면 null. */
  importance_rule?: JsonObject | null;
  /** 예상치의 출처 또는 없는 사유(§24 — `status` · `survey_source` · `model_source` · `reason`). */
  expectation_source?: JsonObject | null;
  /**
   * 발표 뒤 읽기(§24) — `status`(OBSERVED · BEFORE_RELEASE · OUT_OF_WINDOW · NO_SOURCE) · `codes{what_changed, confirmation,
   * reaction_quality, policy_version}` · `numbers{actual, consensus, surprise, previous_initial, previous_revised, unit}` ·
   * `reactions[{axis, label, basis, windows[{minutes, change_pct}], gap}]` · `facts[]` · AI 해석(`summary` · `key_points` · `explanation`,
   * 라벨 "AI 해석 — 매매 판단 아님"). 구조 값 그대로 — 문자열로 합치지 않는다.
   */
  release_reading?: JsonObject | null;
  expected: {
    survey_consensus: unknown;
    consensus_source: unknown;
    consensus_captured_at: string | null;
    model_nowcast: unknown;
    model_nowcast_source: unknown;
    model_nowcast_as_of: string | null;
  } | null;
  /** 발표값·이전값은 형식 미정(숫자·문자열 원문). */
  actual: unknown;
  unit: unknown;
  released_at: string | null;
  previous: { value: unknown; initial: unknown; revised: unknown } | null;
  /**
   * 결정론 해석(what_changed · surprise · revision · confirmation · policy_version · reaction_quality) — 코드·수치만(값 형식 미정,
   * JSON 그대로). 규칙 문장 `summary`·고정 문장 `counter_case` 는 서버가 싣지 않는다(§15).
   */
  interpretation: JsonObject | null;
  /** 발표 뒤 반응 — 창(분 목록)·timeline·basis·gaps 는 형식 미정(JSON 그대로), 관측 시각만 RFC3339. */
  reaction: { windows_min: unknown; captured_at: string | null; basis: unknown; timeline: unknown; gaps: unknown } | null;
  earnings: JsonObject | null;
  source: { quality: unknown; status: unknown; url: string | null; attribution: unknown } | null;
  blank_reason: string | null;
}

export interface CalendarData {
  rows: CalendarRow[];
  /** 원천별 절(형식 미정 — JSON 그대로). */
  sources: JsonObject | null;
  /** 원천 절 중 구획 상태(`state`)를 실은 것 — 이름 · 상태(응답 순서). 칸 머리 "원천 LIVE n/m". */
  source_states: [string, SectionState][];
  /** 서버 KST 날짜(자정에 한 번 재게시) — 오늘 일정과 달력의 오늘·보이는 달은 이것으로 정한다(브라우저 날짜 아님). */
  today_kst: string | null;
  blank_reason: string | null;
  /** 화면 가드가 뺀 형식 결함 행(생산자 필드 아님). */
  row_defects: RowDefect[];
  /** 응답 1MB 상한으로 잘린 목록(서버 `<키>_truncated` · `<키>_total_count`). */
  list_cuts: ListCut[];
}

export type CalendarEnvelope = Envelope<typeof SCHEMA.calendar, CalendarData>;

function httpsOrNull(value: unknown, path: string): string | null {
  const url = strOrNull(value, path);
  // §15: https 만. 다른 형식이 오면 링크로 만들지 않는다(계약 위반으로 알린다).
  if (url !== null && !url.startsWith('https://')) fail(path, 'https 주소', url);
  return url;
}

function parseCalendarRow(value: unknown, path: string): CalendarRow {
  const o = obj(value, path);
  const releaseReading = jsonObjectOrNull(opt(o, 'release_reading'), `${path}.release_reading`);
  if (releaseReading) parseMacroEconomicReading(releaseReading.economic_reading, `${path}.release_reading.economic_reading`);
  return {
    id: idString(has(o, 'id', path), `${path}.id`),
    market: str(has(o, 'market', path), `${path}.market`),
    kind: oneOf(has(o, 'kind', path), `${path}.kind`, CALENDAR_KINDS),
    code: strOrNull(opt(o, 'code'), `${path}.code`),
    title: strOrNull(opt(o, 'title'), `${path}.title`),
    label: strOrNull(opt(o, 'label'), `${path}.label`),
    at: timeOrNull(has(o, 'at', path), `${path}.at`),
    date: dateOrNull(has(o, 'date', path), `${path}.date`),
    importance: strOrNull(has(o, 'importance', path), `${path}.importance`),
    importance_rule: jsonObjectOrNull(opt(o, 'importance_rule'), `${path}.importance_rule`),
    expectation_source: jsonObjectOrNull(opt(o, 'expectation_source'), `${path}.expectation_source`),
    release_reading: releaseReading,
    expected: nullableObj(opt(o, 'expected'), `${path}.expected`, (e, p) => ({
      survey_consensus: opt(e, 'survey_consensus'),
      consensus_source: opt(e, 'consensus_source'),
      consensus_captured_at: timeOrNull(opt(e, 'consensus_captured_at'), `${p}.consensus_captured_at`),
      model_nowcast: opt(e, 'model_nowcast'),
      model_nowcast_source: opt(e, 'model_nowcast_source'),
      model_nowcast_as_of: timeOrNull(opt(e, 'model_nowcast_as_of'), `${p}.model_nowcast_as_of`),
    })),
    actual: opt(o, 'actual'),
    unit: opt(o, 'unit'),
    released_at: timeOrNull(opt(o, 'released_at'), `${path}.released_at`),
    previous: nullableObj(opt(o, 'previous'), `${path}.previous`, (e) => ({
      value: opt(e, 'value'),
      initial: opt(e, 'initial'),
      revised: opt(e, 'revised'),
    })),
    interpretation: jsonObjectOrNull(opt(o, 'interpretation'), `${path}.interpretation`),
    reaction: nullableObj(opt(o, 'reaction'), `${path}.reaction`, (e, p) => ({
      windows_min: opt(e, 'windows_min'),
      captured_at: timeOrNull(opt(e, 'captured_at'), `${p}.captured_at`),
      basis: opt(e, 'basis'),
      timeline: opt(e, 'timeline'),
      gaps: opt(e, 'gaps'),
    })),
    earnings: jsonObjectOrNull(opt(o, 'earnings'), `${path}.earnings`),
    source: nullableObj(opt(o, 'source'), `${path}.source`, (e, p) => ({
      quality: opt(e, 'quality'),
      status: opt(e, 'status'),
      url: httpsOrNull(opt(e, 'url'), `${p}.url`),
      attribution: opt(e, 'attribution'),
    })),
    blank_reason: blankReasonOptional(o, path),
  };
}

/**
 * 원천 절 목록에서 구획 상태를 실은 절만(`{…, state{…}}`) 이름과 함께 — 상태 모양은 §15 state 그대로 검사한다.
 * 선택 필드라 모양이 틀린 상태는 모델을 거부하지 않고 행 결함(`sink`)으로 남긴다.
 */
function nestedStates(sources: JsonObject | null, path: string, sink: RowDefect[]): [string, SectionState][] {
  if (sources === null) return [];
  const out: [string, SectionState][] = [];
  for (const [name, value] of Object.entries(sources)) {
    if (value === null || typeof value !== 'object' || Array.isArray(value)) continue;
    const state = (value as Record<string, unknown>).state;
    if (state === undefined || state === null) continue;
    const p = `${path}.${name}.state`;
    try {
      out.push([name, parseState(state, p)]);
    } catch (e) {
      if (!(e instanceof ContractError)) throw e;
      sink.push({ list: path, index: out.length, id: name, reason: e.message });
    }
  }
  return out;
}

export function parseCalendar(raw: unknown): CalendarEnvelope {
  return parseEnvelope(raw, SCHEMA.calendar, (d, p) => {
    const o = obj(d, p);
    const sources = jsonObjectOrNull(opt(o, 'sources'), `${p}.sources`);
    const defects: RowDefect[] = [];
    const cuts: ListCut[] = [];
    const rowList = lenientList(has(o, 'rows', p), `${p}.rows`, parseCalendarRow, defects, looseId('id'));
    listCut(o, 'rows', p, rowList.length, cuts);
    return {
      rows: rowList,
      sources,
      source_states: nestedStates(sources, `${p}.sources`, defects),
      today_kst: dateOrNull(has(o, 'today_kst', p), `${p}.today_kst`),
      blank_reason: blankReasonOptional(o, p),
      row_defects: defects,
      list_cuts: cuts,
    };
  });
}

// ─────────────────────────────── ui.automation.v1 (요약) ───────────────────────────────

/** 레인 하나의 생산자 선언(§15 검수 반영) — `UNSUPPORTED` 면 개수는 null(빈 목록은 0 이 아니라 빠진 능력). */
export interface LaneStatus {
  status: string | null;
  missing_capability: string | null;
}

export interface AutomationMarket {
  trading_date: string | null;
  holding_count: number | null;
  /** 국장 = 레인 WATCHING + READY 항목 수(§15 정의, 둘 중 하나라도 모르면 null) · 미장 = 장부 pending. */
  waiting_count: number | null;
  /** 레인별 개수 — 모르는 레인(미지원·항목 목록 없음)은 null(0 이 아니다). 레인 순서는 응답 그대로. */
  lane_counts: [string, number | null][] | null;
  /** 레인별 생산자 선언(status · missing_capability) — 필드가 없는 생산자(서버 반영 전)면 null. */
  lane_status: [string, LaneStatus][] | null;
  /** 오늘 KST 파티션의 FILL·PARTIAL_FILL 행 수. 파티션이 없으면 0 + 사유, 못 읽으면 null + 사유. */
  today_fill_count: number | null;
  fill_partition_date: string | null;
  as_of: string | null;
  /**
   * as_of 의 근거(§15 검수 반영) — 국장 `EXPORT_CUTOFF`(export 컷오프) · 미장 `FILE_MTIME`(장부 파일 수정 시각 — 장부에 기록
   * 시각 필드가 없음). 어휘가 닫혀 있지 않아 원문으로 둔다. as_of 가 없거나 필드가 없는 생산자면 null.
   */
  as_of_basis: string | null;
  blank_reason: string | null;
}

/** `{레인: 개수|null}` — 개수를 모르는 레인은 null 그대로. */
function nullableCounts(value: unknown, path: string): [string, number | null][] | null {
  if (value === null) return null;
  return Object.entries(obj(value, path)).map(([k, v]) => [k, intOrNull(v, `${path}.${k}`)]);
}

/** `{레인: {status, missing_capability}}` — 생산자 선언 원문(문자열이 아니면 원문 JSON 문자). */
function laneStatuses(value: unknown, path: string): [string, LaneStatus][] | null {
  if (value === null) return null;
  return Object.entries(obj(value, path)).map(([lane, v]) => {
    const s = obj(v, `${path}.${lane}`);
    return [lane, { status: textOrNull(opt(s, 'status')), missing_capability: textOrNull(opt(s, 'missing_capability')) }];
  });
}

export interface AutomationData {
  markets: Record<Market, AutomationMarket | null>;
  blank_reason: string | null;
}

export type AutomationEnvelope = Envelope<typeof SCHEMA.automation, AutomationData>;

export function parseAutomation(raw: unknown): AutomationEnvelope {
  return parseEnvelope(raw, SCHEMA.automation, (d, p) => {
    const o = obj(d, p);
    const m = obj(has(o, 'markets', p), `${p}.markets`);
    const markets = { KR: null, US: null } as Record<Market, AutomationMarket | null>;
    for (const market of MARKETS) {
      markets[market] = nullableObj(opt(m, market), `${p}.markets.${market}`, (a, ap) => ({
        trading_date: dateOrNull(has(a, 'trading_date', ap), `${ap}.trading_date`),
        holding_count: intOrNull(has(a, 'holding_count', ap), `${ap}.holding_count`),
        waiting_count: intOrNull(has(a, 'waiting_count', ap), `${ap}.waiting_count`),
        lane_counts: nullableCounts(has(a, 'lane_counts', ap), `${ap}.lane_counts`),
        lane_status: laneStatuses(opt(a, 'lane_status'), `${ap}.lane_status`),
        today_fill_count: intOrNull(has(a, 'today_fill_count', ap), `${ap}.today_fill_count`),
        fill_partition_date: dateOrNull(opt(a, 'fill_partition_date'), `${ap}.fill_partition_date`),
        as_of: timeOrNull(has(a, 'as_of', ap), `${ap}.as_of`),
        as_of_basis: strOrNull(opt(a, 'as_of_basis'), `${ap}.as_of_basis`),
        blank_reason: blankReasonRequired(a, ap),
      }));
    }
    return { markets, blank_reason: blankReasonOptional(o, p) };
  });
}

// ─────────────────────────────── ui.candidate_row.v1 ───────────────────────────────

export interface CandidateScan {
  latest_file: string | null;
  /** 생산자 거래일 원문. */
  trading_date: string | null;
  observed_trading_date: string | null;
  scan_mode: string | null;
  created_at: string | null;
  expires_at: string | null;
  expired: boolean | null;
  freshness: string | null;
  /** 서버 판정(D1): 후보 `trading_date` < 브리핑 `session_date`. 판정할 수 없으면 null(미장은 늘 null). */
  before_session: boolean | null;
  count: number | null;
  health: SectionHealth | null;
  blank_reason: string | null;
}

export interface CandidateFunnel {
  universe_count: number | null;
  filtered_count: number | null;
  scout_count: number | null;
  candidate_count: number | null;
  scenario_attempts: number | null;
  converted: number | null;
  skipped_total: number | null;
  skipped_by_reason: [string, number][] | null;
  intake_rate: number | null;
  blank_reason: string | null;
}

export interface CandidateRow {
  display_rank: number | null;
  rank: number | null;
  symbol: string | null;
  name: string | null;
  /** 등급 하위 필드는 형식 미정 — JSON 그대로. */
  candidate_grade: JsonObject | null;
  entry_strategy: string | null;
  scan_strategy: string | null;
  context_score: number | null;
  style: string | null;
  board: string | null;
  sector_rs_flag: Scalar;
  scenario_match_status: string | null;
  current_price: number | null;
  current_price_asof: string | null;
  current_price_stale: boolean | null;
  blank_reason: string | null;
}

/**
 * 시장 하나의 러너 후보(서버 discover::apply_runner_candidates — 러너 runtime.sqlite 열린 후보, 등급은 러너가 정한 §3-3 값 원문).
 * 순서 = 서버 `order`(DISCOVERED_DESC = 최근 발굴 먼저) 그대로 — 화면이 순위를 매기지 않는다. top5 이면 앞 5행 + `rows_total_count`.
 */
export interface CandidateRunner {
  runtime_source: RuntimeSource;
  lanes: { state: string; entry_state: string | null; count: number }[] | null;
  rows: (RunnerCandidateRow & { candidate_grade: JsonObject | null })[] | null;
  rows_total_count: number | null;
  order: string | null;
  blank_reason: string | null;
}

export interface CandidateMarket {
  /** 구획이 없으면 null(사유 = 시장의 blank_reason). 구 Python 스캔 퇴역 뒤로는 두 시장 모두 null. */
  scan: CandidateScan | null;
  funnel: CandidateFunnel | null;
  rows: CandidateRow[];
  blank_reason: string | null;
  /** 화면 가드가 뺀 형식 결함 행(생산자 필드 아님). */
  row_defects: RowDefect[];
  /** 응답 1MB 상한으로 잘린 목록(view=full 에서). */
  list_cuts: ListCut[];
  /** 러너 후보 — 키가 없는 옛 생산자(골든)는 null. */
  runner: CandidateRunner | null;
}

export interface CandidateData {
  markets: Record<Market, CandidateMarket | null>;
  blank_reason: string | null;
}

export type CandidateEnvelope = Envelope<typeof SCHEMA.candidates, CandidateData>;

function parseCandidateMarket(a: Obj, ap: string): CandidateMarket {
  const defects: RowDefect[] = [];
  const cuts: ListCut[] = [];
  const cut = <T extends unknown[]>(rows: T): T => {
    listCut(a, 'rows', ap, rows.length, cuts);
    return rows;
  };
  return {
    scan: nullableObj(has(a, 'scan', ap), `${ap}.scan`, (s, sp) => ({
      latest_file: strOrNull(has(s, 'latest_file', sp), `${sp}.latest_file`),
      trading_date: strOrNull(has(s, 'trading_date', sp), `${sp}.trading_date`),
      observed_trading_date: strOrNull(has(s, 'observed_trading_date', sp), `${sp}.observed_trading_date`),
      scan_mode: strOrNull(has(s, 'scan_mode', sp), `${sp}.scan_mode`),
      created_at: timeOrNull(has(s, 'created_at', sp), `${sp}.created_at`),
      expires_at: timeOrNull(has(s, 'expires_at', sp), `${sp}.expires_at`),
      expired: boolOrNull(has(s, 'expired', sp), `${sp}.expired`),
      freshness: strOrNull(has(s, 'freshness', sp), `${sp}.freshness`),
      before_session: boolOrNull(has(s, 'before_session', sp), `${sp}.before_session`),
      count: intOrNull(has(s, 'count', sp), `${sp}.count`),
      health: oneOfOrNull(has(s, 'health', sp), `${sp}.health`, SECTION_HEALTH),
      blank_reason: blankReasonOptional(s, sp),
    })),
    funnel: nullableObj(has(a, 'funnel', ap), `${ap}.funnel`, (f, fp) => ({
      universe_count: intOrNull(has(f, 'universe_count', fp), `${fp}.universe_count`),
      filtered_count: intOrNull(has(f, 'filtered_count', fp), `${fp}.filtered_count`),
      scout_count: intOrNull(has(f, 'scout_count', fp), `${fp}.scout_count`),
      candidate_count: intOrNull(has(f, 'candidate_count', fp), `${fp}.candidate_count`),
      scenario_attempts: intOrNull(has(f, 'scenario_attempts', fp), `${fp}.scenario_attempts`),
      converted: intOrNull(has(f, 'converted', fp), `${fp}.converted`),
      skipped_total: intOrNull(has(f, 'skipped_total', fp), `${fp}.skipped_total`),
      skipped_by_reason: counts(has(f, 'skipped_by_reason', fp), `${fp}.skipped_by_reason`),
      intake_rate: numOrNull(has(f, 'intake_rate', fp), `${fp}.intake_rate`),
      blank_reason: blankReasonOptional(f, fp),
    })),
    rows: cut(lenientList(has(a, 'rows', ap), `${ap}.rows`, (v, p) => {
      const r = obj(v, p);
      return {
        display_rank: intOrNull(has(r, 'display_rank', p), `${p}.display_rank`),
        rank: intOrNull(has(r, 'rank', p), `${p}.rank`),
        symbol: strOrNull(has(r, 'symbol', p), `${p}.symbol`),
        name: strOrNull(has(r, 'name', p), `${p}.name`),
        candidate_grade: jsonObjectOrNull(has(r, 'candidate_grade', p), `${p}.candidate_grade`),
        entry_strategy: strOrNull(has(r, 'entry_strategy', p), `${p}.entry_strategy`),
        scan_strategy: strOrNull(has(r, 'scan_strategy', p), `${p}.scan_strategy`),
        context_score: numOrNull(has(r, 'context_score', p), `${p}.context_score`),
        style: strOrNull(has(r, 'style', p), `${p}.style`),
        board: strOrNull(has(r, 'board', p), `${p}.board`),
        sector_rs_flag: scalar(has(r, 'sector_rs_flag', p), `${p}.sector_rs_flag`),
        scenario_match_status: strOrNull(has(r, 'scenario_match_status', p), `${p}.scenario_match_status`),
        current_price: numOrNull(has(r, 'current_price', p), `${p}.current_price`),
        current_price_asof: timeOrNull(has(r, 'current_price_asof', p), `${p}.current_price_asof`),
        current_price_stale: boolOrNull(has(r, 'current_price_stale', p), `${p}.current_price_stale`),
        blank_reason: blankReasonOptional(r, p),
      };
    }, defects, looseId('symbol'))),
    blank_reason: blankReasonRequired(a, ap),
    row_defects: defects,
    list_cuts: cuts,
    runner: nullableObj(opt(a, 'runner'), `${ap}.runner`, (r, rp) => {
      const lanes = has(r, 'lanes', rp);
      const rows = has(r, 'rows', rp);
      return {
        runtime_source: parseRuntimeSource(has(r, 'runtime_source', rp), `${rp}.runtime_source`),
        lanes:
          lanes === null
            ? null
            : list(lanes, `${rp}.lanes`, (l, lp) => {
                const lo = obj(l, lp);
                return {
                  state: str(has(lo, 'state', lp), `${lp}.state`),
                  entry_state: strOrNull(has(lo, 'entry_state', lp), `${lp}.entry_state`),
                  count: intOrNull(has(lo, 'count', lp), `${lp}.count`) ?? 0,
                };
              }),
        rows:
          rows === null
            ? null
            : lenientList(
                rows,
                `${rp}.rows`,
                (v, p) => ({
                  ...parseCandidateRow(v, p),
                  candidate_grade: jsonObjectOrNull(opt(obj(v, p), 'candidate_grade'), `${p}.candidate_grade`),
                }),
                defects,
                looseId('candidate_id'),
              ),
        rows_total_count: intOrNull(opt(r, 'rows_total_count'), `${rp}.rows_total_count`),
        order: strOrNull(opt(r, 'order'), `${rp}.order`),
        blank_reason: blankReasonOptional(r, rp),
      };
    }),
  };
}

export function parseCandidates(raw: unknown): CandidateEnvelope {
  return parseEnvelope(raw, SCHEMA.candidates, (d, p) => {
    const o = obj(d, p);
    const m = obj(has(o, 'markets', p), `${p}.markets`);
    const markets = { KR: null, US: null } as Record<Market, CandidateMarket | null>;
    for (const market of MARKETS) markets[market] = nullableObj(opt(m, market), `${p}.markets.${market}`, parseCandidateMarket);
    return { markets, blank_reason: blankReasonOptional(o, p) };
  });
}

// ─────────────────────────────── 세션 리포트 ───────────────────────────────

export interface ReportIndexEntry {
  sequence: number;
  briefing_id: string | null;
  data_cutoff: string | null;
  bytes: number | null;
}

export interface ReportIndexDate {
  session_date: string;
  /** 휴장일 표식(export 가 덮는 최근 30일 밖이면 null). */
  non_trading: boolean | null;
  kinds: Record<ReportKind, ReportIndexEntry[]>;
}

export interface SessionReportIndexData {
  /** 서버 순서(날짜 오름차순). */
  dates: ReportIndexDate[];
  /** 앞머리를 읽지 못한 리포트 파일 `{file, error}`(원문). */
  errors: Row[];
  blank_reason: string | null;
  /** 화면 가드가 뺀 형식 결함 행(생산자 필드 아님). */
  row_defects: RowDefect[];
  /** 응답 1MB 상한으로 잘린 목록. */
  list_cuts: ListCut[];
}

export type SessionReportIndexEnvelope = Envelope<typeof SCHEMA.sessionReportIndex, SessionReportIndexData>;

export function parseSessionReportIndex(raw: unknown): SessionReportIndexEnvelope {
  return parseEnvelope(raw, SCHEMA.sessionReportIndex, (d, p) => {
    const o = obj(d, p);
    const defects: RowDefect[] = [];
    const cuts: ListCut[] = [];
    const out = {
      dates: lenientList(
        has(o, 'dates', p),
        `${p}.dates`,
        (v, dp) => {
          const e = obj(v, dp);
          const k = obj(has(e, 'kinds', dp), `${dp}.kinds`);
          const kinds = { PREMARKET: [], INTRADAY: [], POSTMARKET: [] } as Record<ReportKind, ReportIndexEntry[]>;
          for (const kind of REPORT_KINDS) {
            kinds[kind] = lenientList(
              opt(k, kind) ?? [],
              `${dp}.kinds.${kind}`,
              (it, ip) => {
                const io = obj(it, ip);
                const seq = intOrNull(has(io, 'sequence', ip), `${ip}.sequence`);
                if (seq === null) fail(`${ip}.sequence`, '0 이상 정수', seq);
                return {
                  sequence: seq,
                  briefing_id: strOrNull(has(io, 'briefing_id', ip), `${ip}.briefing_id`),
                  data_cutoff: timeOrNull(has(io, 'data_cutoff', ip), `${ip}.data_cutoff`),
                  bytes: intOrNull(has(io, 'bytes', ip), `${ip}.bytes`),
                };
              },
              defects,
              looseId('briefing_id'),
            );
          }
          return {
            session_date: date(has(e, 'session_date', dp), `${dp}.session_date`),
            non_trading: boolOrNull(has(e, 'non_trading', dp), `${dp}.non_trading`),
            kinds,
          };
        },
        defects,
        looseId('session_date'),
      ),
      errors: rows(has(o, 'errors', p), `${p}.errors`, defects),
      blank_reason: blankReasonOptional(o, p),
      row_defects: defects,
      list_cuts: cuts,
    };
    listCut(o, 'dates', p, out.dates.length, cuts);
    listCut(o, 'errors', p, out.errors.length, cuts);
    return out;
  });
}

/**
 * 사실 값 — 리포트 원장이 적은 JSON 그대로(형식 미정: 원시 값 · 목록 · 객체, 중첩 가능). 화면은 원문 JSON 으로만 그린다.
 * 목록은 50행 상한 + `total_count`·`truncated`(서버), 나머지는 facts 페이지.
 */
export type FactValue = Scalar | readonly unknown[] | Readonly<Record<string, unknown>>;

export interface ReportFact {
  label: string;
  source_snapshot_id: string | null;
  value: FactValue;
  total_count: number | null;
  truncated: boolean | null;
}

export interface ReportSection {
  name: string;
  health: string | null;
  missing_capabilities: string[];
  facts: ReportFact[];
}

/**
 * 이 리포트 옆에 AI 해설을 붙일 수 있는지 — 서버 판정(§15 검수 반영: 해석 `kst_date` == 리포트 `session_date`, 두 생산자
 * 날짜의 비교라 D1). 화면은 날짜를 비교하지 않는다.
 */
export interface ReportAi {
  available: boolean | null;
  kst_date: string | null;
  blank_reason: string | null;
}

export interface SessionReportData {
  briefing_id: string | null;
  kind: ReportKind;
  session_date: string;
  sequence: number | null;
  data_cutoff: string | null;
  previous_brief_id: string | null;
  supersedes_brief_id: string | null;
  sections: ReportSection[];
  /** 서버 AI 해설 판정 — 필드가 없는 생산자(서버 반영 전)면 null(화면은 "판정 없음"). */
  ai: ReportAi | null;
  blank_reason: string | null;
  /** 화면 가드가 뺀 형식 결함 행(생산자 필드 아님). */
  row_defects: RowDefect[];
}

/** 본문을 거부한 리포트(파일 결함 등)는 `data: null` — 사유는 봉투 `source.files[].blank_reason`. */
export type SessionReportEnvelope = Envelope<typeof SCHEMA.sessionReport, SessionReportData | null>;

/** 사실 값은 JSON 이면 그대로 둔다(원시 값은 유한 숫자·문자열·불리언·null 만). */
export function parseFactValue(value: unknown, path: string): FactValue {
  if (Array.isArray(value)) return value;
  if (value !== null && typeof value === 'object') return value as Readonly<Record<string, unknown>>;
  return scalar(value, path);
}

function parseReportFact(value: unknown, path: string): ReportFact {
  const f = obj(value, path);
  return {
    label: str(has(f, 'label', path), `${path}.label`),
    source_snapshot_id: strOrNull(opt(f, 'source_snapshot_id'), `${path}.source_snapshot_id`),
    value: parseFactValue(has(f, 'value', path), `${path}.value`),
    total_count: intOrNull(opt(f, 'total_count'), `${path}.total_count`),
    truncated: boolOrNull(opt(f, 'truncated'), `${path}.truncated`),
  };
}

export function parseSessionReport(raw: unknown): SessionReportEnvelope {
  return parseEnvelope(raw, SCHEMA.sessionReport, (d, p) => {
    if (d === null) return null;
    const o = obj(d, p);
    const defects: RowDefect[] = [];
    return {
      briefing_id: strOrNull(has(o, 'briefing_id', p), `${p}.briefing_id`),
      kind: oneOf(has(o, 'kind', p), `${p}.kind`, REPORT_KINDS),
      session_date: date(has(o, 'session_date', p), `${p}.session_date`),
      sequence: intOrNull(has(o, 'sequence', p), `${p}.sequence`),
      data_cutoff: timeOrNull(has(o, 'data_cutoff', p), `${p}.data_cutoff`),
      previous_brief_id: strOrNull(has(o, 'previous_brief_id', p), `${p}.previous_brief_id`),
      supersedes_brief_id: strOrNull(has(o, 'supersedes_brief_id', p), `${p}.supersedes_brief_id`),
      sections: list(has(o, 'sections', p), `${p}.sections`, (v, sp) => {
        const s = obj(v, sp);
        return {
          name: str(has(s, 'name', sp), `${sp}.name`),
          health: strOrNull(has(s, 'health', sp), `${sp}.health`),
          missing_capabilities: list(has(s, 'missing_capabilities', sp) ?? [], `${sp}.missing_capabilities`, str),
          facts: lenientList(has(s, 'facts', sp), `${sp}.facts`, parseReportFact, defects, looseId('label')),
        };
      }),
      ai: nullableObj(opt(o, 'ai'), `${p}.ai`, (a, ap) => ({
        available: boolOrNull(has(a, 'available', ap), `${ap}.available`),
        kst_date: dateOrNull(has(a, 'kst_date', ap), `${ap}.kst_date`),
        blank_reason: blankReasonOptional(a, ap),
      })),
      blank_reason: blankReasonOptional(o, p),
      row_defects: defects,
    };
  });
}

/**
 * facts 페이지(50행 넘는 목록의 나머지, `ui.session_report_facts.v1`) — `values` = 요청 구간 [offset, offset+limit),
 * `total_count` = 목록 길이.
 */
export interface ReportFactsData {
  section: string;
  label: string;
  offset: number | null;
  limit: number | null;
  total_count: number | null;
  values: readonly unknown[];
}

/** 본문을 거부한 리포트(파일 결함 — UNREADABLE)면 `data: null`, 사유는 봉투 `source.files[].blank_reason`(§15 검수 반영). */
export type ReportFactsEnvelope = Envelope<typeof SCHEMA.sessionReportFacts, ReportFactsData | null>;

export function parseReportFacts(raw: unknown): ReportFactsEnvelope {
  return parseEnvelope(raw, SCHEMA.sessionReportFacts, (d, p) => {
    if (d === null) return null;
    const o = obj(d, p);
    return {
      section: str(has(o, 'section', p), `${p}.section`),
      label: str(has(o, 'label', p), `${p}.label`),
      offset: intOrNull(has(o, 'offset', p), `${p}.offset`),
      limit: intOrNull(has(o, 'limit', p), `${p}.limit`),
      total_count: intOrNull(has(o, 'total_count', p), `${p}.total_count`),
      values: arr(has(o, 'values', p), `${p}.values`),
    };
  });
}

// ─────────────────────────────── ui.event_radar.v1 ───────────────────────────────

export const EVENT_TYPES = ['DISCLOSURE', 'NEWS', 'FIGURE', 'OWNERSHIP'] as const;
export type EventType = (typeof EVENT_TYPES)[number];

/** 인물 원문 요지 한 항목(original_digest.key_points[] — §15 검수 반영). 모르는 추가 키는 받되 쓰지 않는다. */
export interface KeyPoint {
  topic: string;
  point: string;
}

/**
 * 4단 해석(원문 기반만, D4) — 무엇(`what`) · 핵심 변화(`key_changes`) · 의미(`meaning`) · 방향·리스크(`direction_risk`).
 * 핵심 변화의 모양은 원천마다 다르다 — 인물은 key_points `{point, topic}` 목록이라 가드가 항목마다 검사해 `key_points` 에 두고
 * (틀린 항목만 행 결함), 공시 findings[] · 지분 사실 객체는 형식 미정이라 `key_changes` 에 JSON 그대로 둔다.
 * 빈 칸의 사유는 해석 전체의 `blank_reason` 에 모여 온다.
 */
export interface EventInterpretation {
  what: string | null;
  /** 공시·지분의 핵심 변화 원문(인물은 null — `key_points`). */
  key_changes: unknown;
  /** 인물의 핵심 변화(key_points). 인물이 아니거나 서버 값이 null 이면 null. */
  key_points: KeyPoint[] | null;
  meaning: JsonObject | null;
  direction_risk: JsonObject | null;
  /**
   * 원문 추출 사실(§24 — 공시·기사 원문에서 기계적으로 뽑은 금액·날짜·비율·주식 수·상대방, 근거 위치 `locator`·글자 범위 `span`·
   * 인용 `quote` 동봉). 해석 생산자가 없으면 null.
   */
  facts?: JsonObject[] | null;
  /** 목록 모델(이벤트)이 앞 몇 건만 실었을 때의 전체 건수 — 전부 실었으면 null. */
  facts_total?: number | null;
  /** 원문 수집 상태 블록(§24 — `status` · `reason` · `url` · 수집 시각 …). 없으면 null. */
  document?: JsonObject | null;
  status: string | null;
  document_status: string | null;
  /** 원본을 보존한 생산자 재판정·설명 판본 상태. */
  assessment_revision?: string | null;
  summary_status?: string | null;
  blank_reason: string | null;
}

/**
 * 사건 반응 축 한 행(인물 reaction_reading.axis_rows[] — §15 검수 반영): 발표 뒤 +5분(`p5`) · +30분(`p30`) 값 ·
 * 관측 공백 사유(`gap`). 값의 뜻·단위는 서버 보고(§15 기록) 전이라 화면은 숫자만 둔다. 모르는 추가 키는 받되 쓰지 않는다.
 */
export interface ReactionAxis {
  axis: string;
  label_ko: string | null;
  /** 축 산출 근거 원문. */
  basis: string | null;
  p5: number | null;
  p30: number | null;
  gap: string | null;
}

/** 사건 반응(인물 reaction_reading) — 확인 코드 · 반응 축 · 관측 불가 사유 + 그 밖의 원문 칸(`rest` — 형식 미정, JSON 그대로). */
export interface EventReaction {
  confirmation: string | null;
  axis_rows: ReactionAxis[];
  blank_reason: string | null;
  /** as_of · intraday_status · kr_next_session 등 위 셋 밖의 원문 칸. */
  rest: JsonObject;
}

export interface EventSymbol {
  code: string;
  name: string | null;
  market: string | null;
}

export interface EventRow {
  id: string;
  type: EventType;
  market: string | null;
  /** 생산자가 선언한 시장들(§24 — 인물 = 발신처 등록부). 한 시장이면 `market` 과 같다. 없으면 빈 목록. */
  markets?: string[];
  /** 중요도를 낸 선언 규칙(§24). 없으면 null. */
  importance_rule?: JsonObject | null;
  /** `seen_at` 의 근거(뉴스 = 해석 생산자가 처음 본 시각 `SEMANTIC_PRODUCER_FIRST_SEEN`). */
  seen_at_basis?: string | null;
  /** 사건 시각(공시 접수 등). 처음 본 시각은 `seen_at` 으로 따로. */
  at: string | null;
  seen_at: string | null;
  /** `at` 의 KST 날짜(§15 검수 반영). 생산자 제출일은 `filed_date` 로 따로. */
  date: string | null;
  /** 생산자 제출일(공시·지분) — 필드가 없는 생산자(서버 반영 전)면 null. */
  filed_date: string | null;
  title: string | null;
  source: { name: string | null; url: string | null } | null;
  /** 공시 CRITICAL/HIGH/MEDIUM/INFO · 인물 HIGH/MEDIUM · 뉴스 = §24 선언 규칙 값(해석 생산자가 결합했을 때, 아니면 null) · 지분 null. */
  importance: string | null;
  /** 분류 칩 — 해석 아님. */
  classification: { category_label: string | null; form_label: string | null; risk_level: string | null } | null;
  symbols: EventSymbol[];
  /** 뉴스는 본문을 받은 기사만 해석이 있다(§24 — 못 받았으면 null, 사유는 행 blank_reason). */
  interpretation: EventInterpretation | null;
  /** 제목 기반 AI 메모 — 4단 밖에 "AI 메모 · 제목 기반"으로 따로(D3). 미장 뉴스는 생산자 메모의 `kr_impact`(국장 영향)도. */
  ai_note: { text: string | null; kr_impact: string | null; model: string | null; generated_at: string | null; basis: string | null } | null;
  /** 발행처 요약·원문 발췌. */
  provider_text: string | null;
  /** 반응 판독(인물 reaction_reading) — 다른 유형은 null. */
  reaction: EventReaction | null;
  blank_reason: string | null;
  /** ② 늦은 기사 표지(종목분석 뉴스 탭 — 서버 `news_late`, 규칙 news-late) — 뉴스만, 옛 서버·다른 표면은 없음(undefined). */
  late?: NewsLate | null;
  late_blank_reason?: string | null;
}

/** ② 늦은 기사 표지 한 세션 — 전일 종가 대비 최대 |움직임|(%)과 일봉 ATR14(%), 반응했는가. */
export interface NewsLateSession {
  date: string;
  /** 0 = 게시 세션, 1·2 = 그 앞 세션. */
  lag: number;
  max_move_pct: number | null;
  max_move_pct_blank_reason: string | null;
  atr_pct: number | null;
  atr_pct_blank_reason: string | null;
  reacted: boolean;
}

/** ② 늦은 기사 표지 — 판정이 아니라 사실(서버 규칙): 가장 이른 반응 세션 뒤 게시 = LATE_ARTICLE, 앞 = AHEAD_OF_REACTION. */
export interface NewsLate {
  rule: string;
  mark: 'LATE_ARTICLE' | 'AHEAD_OF_REACTION' | 'NO_REACTION';
  lag_sessions: number | null;
  session: string | null;
  reaction_at: string | null;
  /** 게시 − 반응(분) — 음수면 기사가 앞섬. */
  gap_min: number | null;
  max_move_pct: number | null;
  atr_pct: number | null;
  sessions: NewsLateSession[];
}

export function parseNewsLate(value: unknown, path: string): NewsLate | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    rule: strOrNull(opt(o, 'rule'), `${path}.rule`) ?? '',
    mark: oneOf(has(o, 'mark', path), `${path}.mark`, ['LATE_ARTICLE', 'AHEAD_OF_REACTION', 'NO_REACTION'] as const),
    lag_sessions: numOrNull(opt(o, 'lag_sessions'), `${path}.lag_sessions`),
    session: strOrNull(opt(o, 'session'), `${path}.session`),
    reaction_at: timeOrNull(opt(o, 'reaction_at'), `${path}.reaction_at`),
    gap_min: numOrNull(opt(o, 'gap_min'), `${path}.gap_min`),
    max_move_pct: numOrNull(opt(o, 'max_move_pct'), `${path}.max_move_pct`),
    atr_pct: numOrNull(opt(o, 'atr_pct'), `${path}.atr_pct`),
    sessions: list(opt(o, 'sessions') ?? [], `${path}.sessions`, (v, p) => {
      const s = obj(v, p);
      return {
        date: str(has(s, 'date', p), `${p}.date`),
        lag: numOrNull(has(s, 'lag', p), `${p}.lag`) ?? 0,
        max_move_pct: numOrNull(opt(s, 'max_move_pct'), `${p}.max_move_pct`),
        max_move_pct_blank_reason: strOrNull(opt(s, 'max_move_pct_blank_reason'), `${p}.max_move_pct_blank_reason`),
        atr_pct: numOrNull(opt(s, 'atr_pct'), `${p}.atr_pct`),
        atr_pct_blank_reason: strOrNull(opt(s, 'atr_pct_blank_reason'), `${p}.atr_pct_blank_reason`),
        reacted: opt(s, 'reacted') === true,
      };
    }),
  };
}

/** 한 시장의 지분 공시 요약(`ownership_events.v1` — 생산자 `ingest_ownership`). `today` = 그 시장 현지 날짜. */
export interface OwnershipMarketBlock {
  today: string | null;
  today_count: number | null;
  latest_filed_date: string | null;
  latest_day_count: number | null;
  window_from: string | null;
  window_through: string | null;
  /** 원천이 그날 접수를 닫은 마지막 날(그 뒤 날짜는 아직 더 올 수 있다). */
  complete_through: string | null;
  produced_at: string | null;
  /** 생산자가 선언한 중요도 규칙 원문. */
  importance_rule: string | null;
  blank_reason: string | null;
}

export interface EventRadarData {
  items: EventRow[];
  /** 핵심 5(D2) — 서버 순서 그대로의 사건 id. */
  top5: string[];
  ownership: {
    today_count: number | null;
    latest_filed_date: string | null;
    latest_day_count: number | null;
    /** 시장별 요약 — 서버 반영 전 응답이면 null. */
    by_market: Partial<Record<Market, OwnershipMarketBlock>> | null;
    blank_reason: string | null;
  } | null;
  ai_notes: {
    kr_news_notes: Row[] | null;
    news_notes: Row[] | null;
    ownership_summary: string | null;
    model: string | null;
    generated_at: string | null;
    blank_reason: string | null;
  } | null;
  /** 원천 구획 상태(공시·뉴스·인물·지분·미장 — 이름 · §15 state, 응답 순서). 절이 없으면 빈 목록. */
  sources: [string, SectionState][];
  today_kst: string | null;
  blank_reason: string | null;
  /** 화면 가드가 뺀 형식 결함 행(생산자 필드 아님). top5 가 결함 행을 가리키면 그 사건도 여기 사유로 남는다. */
  row_defects: RowDefect[];
  /** 응답 1MB 상한으로 잘린 목록. */
  list_cuts: ListCut[];
}

export type EventRadarEnvelope = Envelope<typeof SCHEMA.eventRadar, EventRadarData>;

/** 원시 값을 문자열로(서버가 원천 값을 그대로 옮긴 칸 — 문자열이 아니면 원문 JSON 문자로). */
function textOrNull(value: unknown): string | null {
  if (value === null || value === undefined) return null;
  return typeof value === 'string' ? value : JSON.stringify(value);
}

function parseKeyPoint(value: unknown, path: string): KeyPoint {
  const k = obj(value, path);
  return { topic: str(has(k, 'topic', path), `${path}.topic`), point: str(has(k, 'point', path), `${path}.point`) };
}

function parseReactionAxis(value: unknown, path: string): ReactionAxis {
  const a = obj(value, path);
  return {
    axis: str(has(a, 'axis', path), `${path}.axis`),
    label_ko: strOrNull(has(a, 'label_ko', path), `${path}.label_ko`),
    basis: strOrNull(has(a, 'basis', path), `${path}.basis`),
    p5: numOrNull(has(a, 'p5', path), `${path}.p5`),
    p30: numOrNull(has(a, 'p30', path), `${path}.p30`),
    gap: strOrNull(has(a, 'gap', path), `${path}.gap`),
  };
}

const REACTION_TYPED = ['confirmation', 'axis_rows', 'blank_reason'];

/** 반응 축은 행마다 검사한다 — 틀린 축 행만 사건 목록의 행 결함으로 남고 사건은 남는다. */
function parseReaction(r: Obj, path: string, sink: RowDefect[]): EventReaction {
  return {
    confirmation: strOrNull(has(r, 'confirmation', path), `${path}.confirmation`),
    axis_rows: lenientList(has(r, 'axis_rows', path), `${path}.axis_rows`, parseReactionAxis, sink, looseId('axis')),
    blank_reason: blankReasonOptional(r, path),
    rest: Object.fromEntries(Object.entries(r).filter(([k]) => !REACTION_TYPED.includes(k))),
  };
}

export function parseEventRow(value: unknown, path: string, sink: RowDefect[]): EventRow {
  const o = obj(value, path);
  const type = oneOf(has(o, 'type', path), `${path}.type`, EVENT_TYPES);
  return {
    id: idString(has(o, 'id', path), `${path}.id`),
    type,
    market: strOrNull(has(o, 'market', path), `${path}.market`),
    markets: (() => {
      const m = opt(o, 'markets');
      return Array.isArray(m) ? m.filter((x): x is string => typeof x === 'string') : [];
    })(),
    importance_rule: jsonObjectOrNull(opt(o, 'importance_rule'), `${path}.importance_rule`),
    seen_at_basis: textOrNull(opt(o, 'seen_at_basis')),
    at: timeOrNull(has(o, 'at', path), `${path}.at`),
    seen_at: timeOrNull(opt(o, 'seen_at'), `${path}.seen_at`),
    date: dateOrNull(has(o, 'date', path), `${path}.date`),
    filed_date: dateOrNull(opt(o, 'filed_date'), `${path}.filed_date`),
    title: textOrNull(has(o, 'title', path)),
    source: nullableObj(has(o, 'source', path), `${path}.source`, (s, p) => ({
      name: textOrNull(opt(s, 'name')),
      url: httpsOrNull(opt(s, 'url'), `${p}.url`),
    })),
    importance: strOrNull(has(o, 'importance', path), `${path}.importance`),
    ...(Object.hasOwn(o, 'late')
      ? { late: parseNewsLate(opt(o, 'late'), `${path}.late`), late_blank_reason: strOrNull(opt(o, 'late_blank_reason'), `${path}.late_blank_reason`) }
      : {}),
    classification: nullableObj(opt(o, 'classification'), `${path}.classification`, (c) => ({
      category_label: textOrNull(opt(c, 'category_label')),
      form_label: textOrNull(opt(c, 'form_label')),
      risk_level: textOrNull(opt(c, 'risk_level')),
    })),
    symbols: lenientList(
      opt(o, 'symbols') ?? [],
      `${path}.symbols`,
      (v, p) => {
        const s = obj(v, p);
        return {
          code: idString(has(s, 'code', p), `${p}.code`),
          name: strOrNull(opt(s, 'name'), `${p}.name`),
          market: strOrNull(opt(s, 'market'), `${p}.market`),
        };
      },
      sink,
      looseId('code'),
    ),
    interpretation: nullableObj(has(o, 'interpretation', path), `${path}.interpretation`, (i, p) => ({
      what: textOrNull(opt(i, 'what')),
      key_changes: type === 'FIGURE' ? null : opt(i, 'key_changes'),
      key_points:
        type === 'FIGURE' && opt(i, 'key_changes') !== null
          ? lenientList(opt(i, 'key_changes'), `${p}.key_changes`, parseKeyPoint, sink, looseId('topic'))
          : null,
      meaning: jsonObjectOrNull(opt(i, 'meaning'), `${p}.meaning`),
      direction_risk: jsonObjectOrNull(opt(i, 'direction_risk'), `${p}.direction_risk`),
      facts: (() => {
        const f = opt(i, 'facts');
        if (f === undefined || f === null) return null;
        return arr(f, `${p}.facts`).filter((x): x is JsonObject => x !== null && typeof x === 'object' && !Array.isArray(x));
      })(),
      facts_total: intOrNull(opt(i, 'facts_total'), `${p}.facts_total`),
      document: jsonObjectOrNull(opt(i, 'document'), `${p}.document`),
      status: textOrNull(opt(i, 'status')),
      document_status: textOrNull(opt(i, 'document_status')),
      assessment_revision: textOrNull(opt(i, 'assessment_revision')),
      summary_status: textOrNull(opt(i, 'summary_status')),
      blank_reason: blankReasonOptional(i, p),
    })),
    ai_note: nullableObj(opt(o, 'ai_note'), `${path}.ai_note`, (a, p) => ({
      text: textOrNull(opt(a, 'text')),
      kr_impact: textOrNull(opt(a, 'kr_impact')),
      model: textOrNull(opt(a, 'model')),
      generated_at: timeOrNull(opt(a, 'generated_at'), `${p}.generated_at`),
      basis: textOrNull(opt(a, 'basis')),
    })),
    provider_text: textOrNull(opt(o, 'provider_text')),
    reaction: nullableObj(opt(o, 'reaction'), `${path}.reaction`, (r, p) => parseReaction(r, p, sink)),
    blank_reason: blankReasonOptional(o, path),
  };
}

export function parseEventRadar(raw: unknown): EventRadarEnvelope {
  return parseEnvelope(raw, SCHEMA.eventRadar, (d, p) => {
    const o = obj(d, p);
    const defects: RowDefect[] = [];
    const rawItems = arr(has(o, 'items', p), `${p}.items`);
    const items = lenientList(rawItems, `${p}.items`, (v, ip) => parseEventRow(v, ip, defects), defects, looseId('id'));
    const cuts: ListCut[] = [];
    listCut(o, 'items', p, items.length, cuts);
    // top5 는 응답의 items 를 가리켜야 한다(모델 수준 일관성) — 형식 결함으로 뺀 행을 가리키는 것은 허용(그 행은 결함 사유로 남는다).
    const rawIds = new Set(rawItems.map(looseId('id')).filter((id): id is string => id !== null));
    const top5 = list(has(o, 'top5', p), `${p}.top5`, (v, tp) => {
      const id = idString(v, tp);
      if (!rawIds.has(id)) fail(tp, 'items 에 있는 사건 id', id);
      return id;
    });
    return {
      items,
      top5,
      ownership: nullableObj(opt(o, 'ownership'), `${p}.ownership`, (w, wp) => ({
        today_count: intOrNull(has(w, 'today_count', wp), `${wp}.today_count`),
        latest_filed_date: dateOrNull(has(w, 'latest_filed_date', wp), `${wp}.latest_filed_date`),
        latest_day_count: intOrNull(has(w, 'latest_day_count', wp), `${wp}.latest_day_count`),
        by_market: nullableObj(opt(w, 'by_market'), `${wp}.by_market`, (b, bp) => {
          const out: Partial<Record<Market, OwnershipMarketBlock>> = {};
          for (const m of MARKETS) {
            const v = opt(b, m);
            if (v === null) continue;
            const mp = `${bp}.${m}`;
            const x = obj(v, mp);
            out[m] = {
              today: dateOrNull(has(x, 'today', mp), `${mp}.today`),
              today_count: intOrNull(has(x, 'today_count', mp), `${mp}.today_count`),
              latest_filed_date: dateOrNull(has(x, 'latest_filed_date', mp), `${mp}.latest_filed_date`),
              latest_day_count: intOrNull(has(x, 'latest_day_count', mp), `${mp}.latest_day_count`),
              window_from: dateOrNull(has(x, 'window_from', mp), `${mp}.window_from`),
              window_through: dateOrNull(has(x, 'window_through', mp), `${mp}.window_through`),
              complete_through: dateOrNull(has(x, 'complete_through', mp), `${mp}.complete_through`),
              produced_at: timeOrNull(has(x, 'produced_at', mp), `${mp}.produced_at`),
              importance_rule: strOrNull(has(x, 'importance_rule', mp), `${mp}.importance_rule`),
              blank_reason: blankReasonOptional(x, mp),
            };
          }
          return out;
        }),
        blank_reason: blankReasonOptional(w, wp),
      })),
      ai_notes: nullableObj(opt(o, 'ai_notes'), `${p}.ai_notes`, (a, ap) => ({
        kr_news_notes: rowsOrNull(opt(a, 'kr_news_notes'), `${ap}.kr_news_notes`, defects),
        news_notes: rowsOrNull(opt(a, 'news_notes'), `${ap}.news_notes`, defects),
        ownership_summary: strOrNull(opt(a, 'ownership_summary'), `${ap}.ownership_summary`),
        model: strOrNull(opt(a, 'model'), `${ap}.model`),
        generated_at: timeOrNull(opt(a, 'generated_at'), `${ap}.generated_at`),
        blank_reason: blankReasonOptional(a, ap),
      })),
      // 선택 필드 — 원천 하나의 상태 모양이 틀려도 모델을 거부하지 않고 행 결함으로 남긴다.
      sources: (() => {
        const s = opt(o, 'sources');
        if (s === null) return [];
        const out: [string, SectionState][] = [];
        for (const [name, v] of Object.entries(obj(s, `${p}.sources`))) {
          try {
            out.push([name, parseState(v, `${p}.sources.${name}`)]);
          } catch (e) {
            if (!(e instanceof ContractError)) throw e;
            defects.push({ list: `${p}.sources`, index: out.length, id: name, reason: e.message });
          }
        }
        return out;
      })(),
      today_kst: dateOrNull(opt(o, 'today_kst'), `${p}.today_kst`),
      blank_reason: blankReasonOptional(o, p),
      row_defects: defects,
      list_cuts: cuts,
    };
  });
}
