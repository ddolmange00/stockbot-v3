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
 *   `Row`(문자열·숫자·불리언·null 값만), 중첩될 수 있는 값(캘린더 해석·반응, 사건 해석의 칸)은
 *   JSON 그대로 두고, 화면은 원문 키·값(JSON)으로만 그린다. 러너 후보 행의 등급·화면 문서는 `candidateGrade.ts` 의 타입이다.
 */
import { SCHEMA } from './contracts';
import { parseMacroEconomicReading } from './macroEconomicReading';
import { parseSessionBriefs, type SessionBriefs } from './sessionBriefs';
import { parseRunnerCandidateRow, parseRunnerLanes, parseRuntimeSource, type RunnerCandidateRow, type RunnerLane, type RuntimeSource } from './runtime';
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
  num,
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
  type Obj,
  type ListCut,
  type RowDefect,
  type Scalar,
} from './guard';

export type { ListCut, RowDefect } from './guard';

// ─────────────────────────────── 공통 ───────────────────────────────

/** 생산자 `_section_health` 어휘(퇴역 생산자의 동결 구획은 2026-10-21 서버와 함께 지웠다 — FIX-1021 B6). */
export const SECTION_HEALTH = ['LIVE', 'PARTIAL', 'PENDING', 'EMPTY', 'UNSUPPORTED', 'STALE', 'BROKEN'] as const;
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
  anchor_dates: { market_context: string | null; market_flows: string | null; sector_flow: string | null } | null;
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
  /** 예보 대상 국장 세션(서버 값 — walk-forward 작업 `open_gap_forecast.py`). */
  target_session: string | null;
  /** 구간의 수준(0.8 = 80% 구간) — 서버 값 그대로. */
  interval_level: number | null;
  /** 검증 한 줄(세션 수 · MAE 대 무예측 0 · 방향 적중 · 구간 적중) — 서버가 쓴 문장 그대로, 화면은 계산하지 않는다. */
  validation_summary: string | null;
  /** 모델 블록 요약(명세 · 추정 · 학습 세션 수 · walk-forward 창) — 서버 값 그대로. 블록이 없으면 null. */
  model: GapModel | null;
  /** 쓴 입력의 행(값 · 계수 · 원천 · as-of · 미장 세션) — 서버 순서 그대로. 구획이 없으면 null. */
  inputs: GapInput[] | null;
}

export interface GapModel {
  round: number | null;
  spec: string | null;
  estimator: string | null;
  band: string | null;
  n_train: number | null;
  window_first: string | null;
  window_last: string | null;
  window_n: number | null;
}

export interface GapInput {
  name: string;
  feature_value: number | null;
  weight: number | null;
  source: string | null;
  /** 그 입력 일봉이 lake 에 기록된 시각(원문 문자열). */
  as_of: string | null;
  /** 입력이 걸친 미장 세션 날짜들(원문). */
  sessions: string[];
}

function parseGapModel(value: unknown, path: string): GapModel | null {
  return nullableObj(value, path, (m, mp) => {
    const w = nullableObj(opt(m, 'walk_forward_window'), `${mp}.walk_forward_window`, (wo, wp) => ({
      first: dateOrNull(opt(wo, 'first'), `${wp}.first`),
      last: dateOrNull(opt(wo, 'last'), `${wp}.last`),
      n: intOrNull(opt(wo, 'n'), `${wp}.n`),
    }));
    return {
      round: intOrNull(opt(m, 'round'), `${mp}.round`),
      spec: strOrNull(opt(m, 'spec'), `${mp}.spec`),
      estimator: strOrNull(opt(m, 'estimator'), `${mp}.estimator`),
      band: strOrNull(opt(m, 'band'), `${mp}.band`),
      n_train: intOrNull(opt(m, 'n_train'), `${mp}.n_train`),
      window_first: w?.first ?? null,
      window_last: w?.last ?? null,
      window_n: w?.n ?? null,
    };
  });
}

function parseGapInputs(value: unknown, path: string): GapInput[] | null {
  if (value === null) return null;
  return Object.entries(obj(value, path)).map(([name, row]) => {
    const rp = `${path}.${name}`;
    const r = obj(row, rp);
    const sessions = opt(r, 'sessions');
    return {
      name,
      feature_value: numOrNull(opt(r, 'feature_value') ?? opt(r, 'return_pct'), `${rp}.feature_value`),
      weight: numOrNull(opt(r, 'weight'), `${rp}.weight`),
      source: strOrNull(opt(r, 'source'), `${rp}.source`),
      as_of: strOrNull(opt(r, 'as_of'), `${rp}.as_of`),
      sessions: sessions === null ? [] : arr(sessions, `${rp}.sessions`).map((d, i) => str(d, `${rp}.sessions[${i}]`)),
    };
  });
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
  /**
   * 토큰화 주식(삼성 GDR 은 2026-10-18 에 빠졌다 — 원천이 Yahoo 뿐, 약관이 자동 수집 금지).
   * 토큰화 시장(tokenized_markets) 구획도 같은 날 빠졌다 — 원천이 Bybit 뿐, 약관 §6.3(k)가 자동 수집 금지.
   */
  night_products: { state: SectionState; source: string | null; tokenized: Row[] | null };
  position_consensus: {
    state: SectionState;
    source: string | null;
    source_type: string | null;
    disclaimer: string | null;
    registered_count: number | null;
    unmapped_count: number | null;
    rows: Row[] | null;
  };
}

export interface BriefingData {
  header: BriefingHeader;
  gap_forecast: GapForecast;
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
      target_session: dateOrNull(has(g, 'target_session', gp), `${gp}.target_session`),
      interval_level: numOrNull(has(g, 'interval_level', gp), `${gp}.interval_level`),
      validation_summary: strOrNull(has(g, 'validation_summary', gp), `${gp}.validation_summary`),
      model: parseGapModel(has(g, 'model', gp), `${gp}.model`),
      inputs: parseGapInputs(inputs, `${gp}.inputs_used`),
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
    },
    blank_reason: blankReasonOptional(o, path),
    row_defects: defects,
  };
}

export function parseBriefing(raw: unknown): BriefingEnvelope {
  return parseEnvelope(raw, SCHEMA.briefing, parseBriefingData);
}

// ─────────────────────────────── ui.sector_flow.v1 ───────────────────────────────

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
  /** 수급 해석(서버 `reading` — refdata.rs FLOW_READING_RULE, 보드마다 한 줄 · 숫자 포함). 이전 서버 · 문서 없음 · 단위 미확정이면 null + 사유. */
  reading: FlowReading | null;
  reading_blank_reason: string | null;
}

/** 시장 수급 해석 한 보드(서버 문장 그대로 — 화면은 문장을 짓지 않는다). 문장이 없으면 text null + 사유. */
export interface FlowReadingBoard {
  board: string;
  session: string | null;
  text: string | null;
  text_blank_reason: string | null;
}

export interface FlowReading {
  rule: string;
  /** 규칙 말(툴팁). */
  rule_text: string;
  authority: string;
  boards: FlowReadingBoard[];
}

function parseFlowReading(value: unknown, path: string): FlowReading | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, path);
  return {
    rule: str(has(o, 'rule', path), `${path}.rule`),
    rule_text: str(has(o, 'rule_text', path), `${path}.rule_text`),
    authority: str(has(o, 'authority', path), `${path}.authority`),
    boards: list(has(o, 'boards', path), `${path}.boards`, (v, p) => {
      const b = obj(v, p);
      return {
        board: str(has(b, 'board', p), `${p}.board`),
        session: dateOrNull(has(b, 'session', p), `${p}.session`),
        text: strOrNull(has(b, 'text', p), `${p}.text`),
        text_blank_reason: strOrNull(opt(b, 'text_blank_reason') ?? null, `${p}.text_blank_reason`),
      };
    }),
  };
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
    reading: parseFlowReading(opt(o, 'reading'), `${path}.reading`),
    reading_blank_reason: strOrNull(opt(o, 'reading_blank_reason') ?? null, `${path}.reading_blank_reason`),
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
  /** 원천이 멈췄으면 그 사유(서버 문장 — FINRA 수집 작업 정지 2026-10-18, 약관). 옛 서버 = null. */
  source_stopped: string | null;
}

function parseUsShortVolume(value: unknown, path: string): UsShortVolume | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, path);
  const status = str(has(o, 'status', path), `${path}.status`);
  const blank = strOrNull(opt(o, 'blank_reason') ?? null, `${path}.blank_reason`);
  const stopped = strOrNull(opt(o, 'source_stopped') ?? null, `${path}.source_stopped`);
  if (status !== 'OK') {
    return { status, blank_reason: blank, trade_date: null, generated_at: null, source: null, basis: null, totals: null, sectors: null, sectors_blank_reason: null, source_stopped: stopped };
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
    source_stopped: stopped,
  };
}

export interface FlowBoard {
  board: string;
  /** 보드 행 상태 원문. */
  state: string | null;
  flow_asof_session: string | null;
  source: string | null;
  /** 외국인·기관 순매수 **수량** 20거래일 z(단위 없음) — 무엇인지는 `z_basis`(서버 문장). */
  foreign_net_z20: number | null;
  inst_net_z20: number | null;
  z_basis: string | null;
  /** 외국인 5·20거래일 누적 순매수 수량 — 단위 = `qty_unit`(THOUSAND_SHARES = 천주). 표에는 없고 툴팁만. */
  foreign_cum5_kshares: number | null;
  foreign_cum20_kshares: number | null;
  qty_unit: string | null;
  qty_unit_verified: boolean | null;
  /** 금액 합의 마지막 정산 세션(국장 시장 합계 investor_flow) — z 의 `flow_asof_session` 과 다를 수 있다. */
  amount_session: string | null;
  /** 외국인·기관 5·20거래일 순매수 금액 합 — 단위 = `unit`(KRW = 원) · 화면은 이 값으로만 표기한다(view.ts flowCum). */
  foreign_cum5_krw: number | null;
  foreign_cum20_krw: number | null;
  institution_cum5_krw: number | null;
  institution_cum20_krw: number | null;
  unit: string | null;
  /** 단위 근거 원문(KIS 명세 · 전 종목 합 대조). */
  unit_basis: string | null;
  /** 금액 단위를 대조했는지 — true 가 아니면 화면은 "억" 없이 숫자 + "단위 미확인"(§15 flows). */
  unit_verified: boolean | null;
  /** 칸별 공백 사유(서버 `<칸>_blank_reason` 원문) — 값이 null 인 칸의 툴팁. */
  cell_reasons: Record<string, string>;
  /** 보드 행 사유 원문(수량 단위 미상 등). */
  blank_reason: string | null;
}

/** 보드 행에서 서버가 칸마다 단 공백 사유(`<칸>_blank_reason`, 행 사유 `blank_reason` 제외). */
function cellReasons(b: Readonly<Record<string, unknown>>): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(b)) {
    if (k !== 'blank_reason' && k.endsWith('_blank_reason') && typeof v === 'string') out[k.slice(0, -'_blank_reason'.length)] = v;
  }
  return out;
}

export interface SectorFlowData {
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
  const [us, usp] = sec('us_sectors');
  const [fl, flp] = sec('flows');
  const [sf, sfp] = sec('sector_flows');
  const live = obj(has(us, 'live', usp), `${usp}.live`);
  const daily = obj(has(us, 'daily', usp), `${usp}.daily`);
  const boards = has(fl, 'boards', flp);
  const defects: RowDefect[] = [];
  const cuts: ListCut[] = [];
  const sfSectors = rowsOrNull(has(sf, 'sectors', sfp), `${sfp}.sectors`, defects);
  if (sfSectors) listCut(sf, 'sectors', sfp, sfSectors.length, cuts);
  return {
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
                  z_basis: strOrNull(has(b, 'z_basis', p), `${p}.z_basis`),
                  foreign_cum5_kshares: numOrNull(has(b, 'foreign_cum5_kshares', p), `${p}.foreign_cum5_kshares`),
                  foreign_cum20_kshares: numOrNull(has(b, 'foreign_cum20_kshares', p), `${p}.foreign_cum20_kshares`),
                  qty_unit: strOrNull(has(b, 'qty_unit', p), `${p}.qty_unit`),
                  qty_unit_verified: boolOrNull(has(b, 'qty_unit_verified', p), `${p}.qty_unit_verified`),
                  amount_session: dateOrNull(has(b, 'amount_session', p), `${p}.amount_session`),
                  foreign_cum5_krw: numOrNull(has(b, 'foreign_cum5_krw', p), `${p}.foreign_cum5_krw`),
                  foreign_cum20_krw: numOrNull(has(b, 'foreign_cum20_krw', p), `${p}.foreign_cum20_krw`),
                  institution_cum5_krw: numOrNull(has(b, 'institution_cum5_krw', p), `${p}.institution_cum5_krw`),
                  institution_cum20_krw: numOrNull(has(b, 'institution_cum20_krw', p), `${p}.institution_cum20_krw`),
                  unit: strOrNull(has(b, 'unit', p), `${p}.unit`),
                  unit_basis: strOrNull(has(b, 'unit_basis', p), `${p}.unit_basis`),
                  unit_verified: boolOrNull(has(b, 'unit_verified', p), `${p}.unit_verified`),
                  cell_reasons: cellReasons(b),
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
   * 게시 목록(`GET /api/v1/calendar`)은 이 칸을 행에서 빼고 `has_release_reading` 만 싣는다(FIX-1021 B8) — 값은
   * `GET /api/v1/calendar/reading?id=`(`ui.calendar_reading.v1`, [`parseCalendarReading`]). 생산자 골든(압축 전)은 행에 그대로 있다.
   */
  release_reading?: JsonObject | null;
  /** 게시 목록이 발표 해석을 따로 둔 행인가(압축 전 행은 null — 해석이 있으면 `release_reading` 에 그대로). */
  has_release_reading: boolean | null;
  expected: {
    survey_consensus: unknown;
    /** 설문 예상이 없는 까닭(서버 사유 문장) — 있으면 null. */
    survey_consensus_blank_reason?: string | null;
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
  /** 상한에 맞추려 오래된 쪽부터 뺀 지난 일정 수(서버 `rows_past_trimmed` — 다가올 일정은 자르지 않는다), 없으면 null. */
  rows_past_trimmed: number | null;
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
    has_release_reading: boolOrNull(opt(o, 'has_release_reading') ?? null, `${path}.has_release_reading`),
    expected: nullableObj(opt(o, 'expected'), `${path}.expected`, (e, p) => ({
      survey_consensus: opt(e, 'survey_consensus'),
      survey_consensus_blank_reason: strOrNull(opt(e, 'survey_consensus_blank_reason') ?? null, `${p}.survey_consensus_blank_reason`),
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

const DICT_ID = /^[0-9a-f]{12}$/;
const REASON_CELL = /_blank_reason$/;
const isPlain = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v);

/**
 * 게시 달력의 사전 두 개를 행으로 되돌린다(FIX-1021 B8 `calendar_lists::compact`) — 사유 칸의 사전 id(12자리 hex 문자열,
 * `data.blank_reasons`) → 사유 객체, 행 `source_id`(`data.source_dictionary`) → `source` 블록. 그 뒤는 압축 전 모양과 같아
 * 응답 입구(`normalizeReasons`)와 행 가드를 그대로 쓴다. 사전이 없는 응답(생산자 골든 · 압축 전)은 손대지 않는다.
 * 사전에 없는 id 는 계약 위반 — 화면이 짐작하지 않는다.
 */
export function expandCalendar(raw: unknown): unknown {
  if (!isPlain(raw) || !isPlain(raw.data)) return raw;
  const d = raw.data;
  if (!Object.hasOwn(d, 'blank_reasons') && !Object.hasOwn(d, 'source_dictionary')) return raw;
  const reasons = Object.hasOwn(d, 'blank_reasons') ? d.blank_reasons : {};
  const sources = Object.hasOwn(d, 'source_dictionary') ? d.source_dictionary : {};
  if (!isPlain(reasons)) fail('$.data.blank_reasons', '사유 사전 객체', reasons);
  if (!isPlain(sources)) fail('$.data.source_dictionary', '출처 사전 객체', sources);
  const walk = (v: unknown, path: string): unknown => {
    if (Array.isArray(v)) return v.map((x, i) => walk(x, `${path}[${i}]`));
    if (!isPlain(v)) return v;
    const out: Record<string, unknown> = {};
    for (const [k, x] of Object.entries(v)) {
      if (REASON_CELL.test(k) && typeof x === 'string' && DICT_ID.test(x)) {
        if (!Object.hasOwn(reasons, x)) fail(`${path}.${k}`, '사유 사전(blank_reasons)에 있는 id', x);
        out[k] = reasons[x];
      } else {
        out[k] = walk(x, `${path}.${k}`);
      }
    }
    return out;
  };
  const rows = Array.isArray(d.rows)
    ? d.rows.map((row, i) => {
        if (!isPlain(row) || !Object.hasOwn(row, 'source_id')) return walk(row, `$.data.rows[${i}]`);
        const { source_id: id, ...rest } = row;
        if (typeof id !== 'string' || !Object.hasOwn(sources, id)) fail(`$.data.rows[${i}].source_id`, '출처 사전(source_dictionary)에 있는 id', id);
        return walk({ ...rest, source: sources[id] }, `$.data.rows[${i}]`);
      })
    : d.rows;
  const { blank_reasons: _r, source_dictionary: _s, ...data } = d;
  return { ...raw, data: { ...data, rows } };
}

export function parseCalendar(raw: unknown): CalendarEnvelope {
  return parseEnvelope(expandCalendar(raw), SCHEMA.calendar, (d, p) => {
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
      rows_past_trimmed: intOrNull(opt(o, 'rows_past_trimmed') ?? null, `${p}.rows_past_trimmed`),
    };
  });
}

/** `ui.calendar_reading.v1` — 달력 한 행의 발표 해석(`GET /api/v1/calendar/reading?id=`, FIX-1021 B8). */
export const CALENDAR_READING_SCHEMA = 'ui.calendar_reading.v1' as const;

/** 지표의 지난 발표 하나(서버 `history.rows[]` — 생산자 행 그대로 묶음, 실제치가 있는 발표만). */
export interface CalendarRelease {
  /** 달력 행 id(이번 행과 같으면 그 막대를 강조). */
  id: string;
  date: string | null;
  at: string | null;
  released_at: string | null;
  actual: number;
  /** 그 발표가 적은 이전값(원천 칸 — 없으면 null). */
  previous: number | null;
}

/** 지표 하나의 지난 발표(서버 `history` — 같은 (시장, 코드)의 달력 행, 날짜순). */
export interface CalendarHistory {
  market: string;
  code: string;
  unit: string | null;
  unit_blank_reason: string | null;
  rows: CalendarRelease[];
  rows_blank_reason: string | null;
}

export const VERSUS_BASES = ['SOURCE_PREVIOUS', 'PRIOR_RELEASE'] as const;

/** 이번 발표와 이전값(서버 `versus` — 이전 대비는 서버 계산, 화면은 빼지 않는다). */
export interface CalendarVersus {
  actual: number | null;
  actual_blank_reason: string | null;
  previous: number | null;
  previous_blank_reason: string | null;
  /** SOURCE_PREVIOUS = 이번 발표 자료의 이전값, PRIOR_RELEASE = 직전 발표의 실제치. */
  previous_basis: (typeof VERSUS_BASES)[number] | null;
  prior_release: { id: string; date: string | null; actual: number } | null;
  prior_release_blank_reason: string | null;
  change: number | null;
  change_blank_reason: string | null;
}

export interface CalendarReadingData {
  id: string;
  /** 행의 `release_reading` 과 같은 구조(형식 미정 — JSON 그대로, 경제 읽기만 가드). 없으면 null + 사유. */
  release_reading: JsonObject | null;
  release_reading_blank_reason: string | null;
  /** 지표 행만(실적 행 · 싣지 않는 이전 서버 = null). */
  versus: CalendarVersus | null;
  history: CalendarHistory | null;
}

export type CalendarReadingEnvelope = Envelope<typeof CALENDAR_READING_SCHEMA, CalendarReadingData>;

const cut = (o: Obj, key: string, p: string): string | null => strOrNull(opt(o, `${key}_blank_reason`) ?? null, `${p}.${key}_blank_reason`);

function calendarVersus(value: unknown, p: string): CalendarVersus | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, p);
  const prior = opt(o, 'prior_release') ?? null;
  return {
    actual: numOrNull(has(o, 'actual', p), `${p}.actual`),
    actual_blank_reason: cut(o, 'actual', p),
    previous: numOrNull(has(o, 'previous', p), `${p}.previous`),
    previous_blank_reason: cut(o, 'previous', p),
    previous_basis: oneOfOrNull(has(o, 'previous_basis', p), `${p}.previous_basis`, VERSUS_BASES),
    prior_release: nullableObj(prior, `${p}.prior_release`, (r, q) => ({
      id: idString(has(r, 'id', q), `${q}.id`),
      date: dateOrNull(opt(r, 'date') ?? null, `${q}.date`),
      actual: num(has(r, 'actual', q), `${q}.actual`),
    })),
    prior_release_blank_reason: cut(o, 'prior_release', p),
    change: numOrNull(has(o, 'change', p), `${p}.change`),
    change_blank_reason: cut(o, 'change', p),
  };
}

function calendarHistory(value: unknown, p: string): CalendarHistory | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, p);
  return {
    market: str(has(o, 'market', p), `${p}.market`),
    code: str(has(o, 'code', p), `${p}.code`),
    unit: strOrNull(opt(o, 'unit') ?? null, `${p}.unit`),
    unit_blank_reason: cut(o, 'unit', p),
    rows: list(has(o, 'rows', p), `${p}.rows`, (v, q) => {
      const r = obj(v, q);
      return {
        id: idString(has(r, 'id', q), `${q}.id`),
        date: dateOrNull(opt(r, 'date') ?? null, `${q}.date`),
        at: timeOrNull(opt(r, 'at') ?? null, `${q}.at`),
        released_at: timeOrNull(opt(r, 'released_at') ?? null, `${q}.released_at`),
        actual: num(has(r, 'actual', q), `${q}.actual`),
        previous: numOrNull(opt(r, 'previous') ?? null, `${q}.previous`),
      };
    }),
    rows_blank_reason: cut(o, 'rows', p),
  };
}

export function parseCalendarReading(raw: unknown): CalendarReadingEnvelope {
  return parseEnvelope(raw, CALENDAR_READING_SCHEMA, (d, p) => {
    const o = obj(d, p);
    const reading = jsonObjectOrNull(has(o, 'release_reading', p), `${p}.release_reading`);
    if (reading) parseMacroEconomicReading(reading.economic_reading, `${p}.release_reading.economic_reading`);
    return {
      id: idString(has(o, 'id', p), `${p}.id`),
      release_reading: reading,
      release_reading_blank_reason: strOrNull(opt(o, 'release_reading_blank_reason') ?? null, `${p}.release_reading_blank_reason`),
      versus: calendarVersus(opt(o, 'versus'), `${p}.versus`),
      history: calendarHistory(opt(o, 'history'), `${p}.history`),
    };
  });
}

// ─────────────────────────────── ui.automation.v1 (요약) ───────────────────────────────

export interface AutomationMarket {
  trading_date: string | null;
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

/**
 * 시장 하나의 러너 후보(서버 discover::apply_runner_candidates — 러너 runtime.sqlite 열린 후보, 행마다 러너가 다시 적은
 * `candidate_grade` 문서 그대로). 순서 = 서버 `order`(DISCOVERED_DESC = 최근 발굴 먼저) 그대로 — 화면이 순위를 매기지 않는다.
 * top5 이면 앞 5행 + `rows_total_count`(view=top5 로 자른 것 — 응답 상한 자르기가 아니다).
 */
export interface CandidateRunner {
  runtime_source: RuntimeSource;
  lanes: RunnerLane[] | null;
  rows: RunnerCandidateRow[] | null;
  rows_total_count: number | null;
  order: string | null;
  blank_reason: string | null;
}

/**
 * ③(2026-10-14) `markets{KR|US:{runner}}` — 시장 칸은 러너 블록뿐이다(구 Python 표시 스캔의 스캔 머리·깔때기·스캔 행·사유 없음).
 * 서버 빌더 골든처럼 머티리얼라이저가 러너 블록을 붙이기 전이면 `runner` 키가 없다 → null.
 */
export interface CandidateMarket {
  runner: CandidateRunner | null;
  /** 화면 가드가 뺀 형식 결함 행(생산자 필드 아님). */
  row_defects: RowDefect[];
}

export interface CandidateData {
  markets: Record<Market, CandidateMarket | null>;
  blank_reason: string | null;
}

export type CandidateEnvelope = Envelope<typeof SCHEMA.candidates, CandidateData>;

function parseCandidateMarket(a: Obj, ap: string): CandidateMarket {
  const defects: RowDefect[] = [];
  return {
    runner: nullableObj(opt(a, 'runner'), `${ap}.runner`, (r, rp) => {
      const rows = has(r, 'rows', rp);
      return {
        runtime_source: parseRuntimeSource(has(r, 'runtime_source', rp), `${rp}.runtime_source`),
        lanes: parseRunnerLanes(has(r, 'lanes', rp), `${rp}.lanes`),
        rows: rows === null ? null : lenientList(rows, `${rp}.rows`, parseRunnerCandidateRow, defects, looseId('candidate_id')),
        rows_total_count: intOrNull(opt(r, 'rows_total_count'), `${rp}.rows_total_count`),
        order: strOrNull(opt(r, 'order'), `${rp}.order`),
        blank_reason: blankReasonOptional(r, rp),
      };
    }),
    row_defects: defects,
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
  /** 저장 반응의 원천이 멈춘 곳이면 그 사유(서버 문장 — Yahoo 약관 퇴출 2026-10-18). 없으면 null. */
  source_note: string | null;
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
  /**
   * 러너 공시 규칙이 제목을 읽은 결과(G12 — 종목분석 공시 행만, 서버 `stock_strategy::disclosure`): 분류 · 심각도 · 규칙 효과
   * (BLOCKS_ENTRY · EXITS · FREEZES · CATALYST · WARNS · NONE · EXCLUDED). 제목이 무엇인지일 뿐 보유 로트에 실제로 한 일이 아니다.
   */
  kernel?: {
    category: string;
    severity: number;
    reversed: boolean;
    effects: string[];
    /** O-30c: 폴이 본문에서 읽은 주당 현금 대가(현금 합병 1.01 · 현금 상폐 3.01) — 없으면 null. */
    cash_per_share?: string | null;
    /** O-30c: 회사 주식의 현금 합병 계약(1.01)인지. */
    cash_merger?: boolean;
  } | null;
  symbols: EventSymbol[];
  /** 뉴스는 본문을 받은 기사만 해석이 있다(§24 — 못 받았으면 null, 사유는 행 blank_reason). */
  interpretation: EventInterpretation | null;
  /** 발행처 요약·원문 발췌. */
  provider_text: string | null;
  /** 반응 판독(인물 reaction_reading) — 다른 유형은 null. */
  reaction: EventReaction | null;
  blank_reason: string | null;
  /** ② 늦은 기사 표지(종목분석 뉴스 탭 — 서버 `news_late`, 규칙 news-late) — 뉴스만, 옛 서버·다른 표면은 없음(undefined). */
  late?: NewsLate | null;
  late_blank_reason?: string | null;
  /** 제목 판정(종목분석 뉴스 탭 — 서버 `news_tone`, 코드 규칙 사전): 호재 · 악재 · 중립과 그 판정을 낸 사전 말. 판정 없는 행 · 다른 표면은 없음(undefined). */
  tone?: 'GOOD' | 'BAD' | 'NEUTRAL';
  tone_terms?: string[];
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
    source_note: strOrNull(opt(a, 'source_note') ?? null, `${path}.source_note`),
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
    ...(typeof o.tone === 'string'
      ? {
          tone: oneOf(o.tone, `${path}.tone`, ['GOOD', 'BAD', 'NEUTRAL'] as const),
          tone_terms: Array.isArray(o.tone_terms) ? o.tone_terms.filter((t): t is string => typeof t === 'string') : [],
        }
      : {}),
    classification: nullableObj(opt(o, 'classification'), `${path}.classification`, (c) => ({
      category_label: textOrNull(opt(c, 'category_label')),
      form_label: textOrNull(opt(c, 'form_label')),
      risk_level: textOrNull(opt(c, 'risk_level')),
    })),
    ...(Object.hasOwn(o, 'kernel')
      ? {
          kernel: nullableObj(opt(o, 'kernel'), `${path}.kernel`, (k, p) => ({
            category: str(has(k, 'category', p), `${p}.category`),
            severity: num(has(k, 'severity', p), `${p}.severity`),
            reversed: has(k, 'reversed', p) === true,
            effects: list(has(k, 'effects', p), `${p}.effects`, (v, vp) => str(v, vp)),
            cash_per_share: strOrNull(opt(k, 'cash_per_share'), `${p}.cash_per_share`),
            cash_merger: opt(k, 'cash_merger') === true,
          })),
        }
      : {}),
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
