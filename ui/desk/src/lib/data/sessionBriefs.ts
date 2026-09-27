/**
 * `ui.briefing.v1` `session_briefs` — 시장 탭(통합·국장·미장) × 단계(장전·장중·장마감)마다 다른 세션 브리핑(plan/UI.md §15
 * 계약 메모 2026-09-27, 생산자 `rust/stock-host/src/surface_http/session_briefs.rs`).
 *
 * - 세 시장은 한 응답에 온다 — 탭이 자기 시장 칸만 고른다(요청은 다시 보내지 않는다).
 * - 기본 단계(`default_phase`) · 지연(`stale` = 다음 단계 시작 지남) · 인용 사실(값·단위·기준 시각·출처)은 서버 판정 그대로다.
 *   화면은 날짜·단계를 비교하지 않는다.
 * - 해설이 없으면(`LLM_UNAVAILABLE` · `NO_FACTS`) 문단은 비고 `status_reason` 과 입력 공백(`gaps`)만 온다 — 화면은 채우지 않는다.
 */
import {
  blankReasonRequired,
  dateOrNull,
  fail,
  has,
  intOrNull,
  list,
  nullableObj,
  obj,
  oneOf,
  oneOfOrNull,
  opt,
  str,
  strOrNull,
  time,
  timeOrNull,
  type Obj,
} from './guard';

export const BRIEF_MARKET_CODES = ['ALL', 'KR', 'US'] as const;
export type BriefMarketCode = (typeof BRIEF_MARKET_CODES)[number];
export const BRIEF_PHASES = ['PRE', 'INTRADAY', 'CLOSE'] as const;
export type BriefPhase = (typeof BRIEF_PHASES)[number];
export const BRIEF_STATUSES = ['PRODUCED', 'LLM_UNAVAILABLE', 'NO_FACTS'] as const;
export type BriefStatus = (typeof BRIEF_STATUSES)[number];
export const PHASE_ENTRY_STATUSES = ['OK', 'MISSING', 'UNREADABLE'] as const;

export interface BriefFact {
  fact_id: string;
  input: string | null;
  label: string | null;
  /** 생산자 값 원문(숫자·문자열·목록·객체) — 화면은 원문으로만 그린다. */
  value: unknown;
  unit: string | null;
  /** LIVE · SESSION_CLOSE · PREV_CLOSE · OBSERVED · SCHEDULED · RELEASED(생산자 어휘). */
  basis: string | null;
  as_of: string | null;
  as_of_date: string | null;
  source: string | null;
}

export interface BriefParagraph {
  /** 문단이 읽는 입력(머리·다음 확인은 null). */
  input: string | null;
  label: string | null;
  text: string;
  facts: BriefFact[];
}

export interface BriefInputRow {
  input: string;
  label: string | null;
  role: string | null;
  status: string | null;
  reason: string | null;
  fact_count: number | null;
  as_of: string | null;
  as_of_date: string | null;
}

/** 세션 요약 제목 옆 한 줄(세션 · 기준 거래소·시간대 · 입력 기준 시각 · 이전·없는 원천 수) — 서버가 브리핑의 입력에서 센 값. */
export interface BriefHeader {
  session_date: string | null;
  calendar: string | null;
  timezone: string | null;
  generated_at: string | null;
  inputs_as_of: string | null;
  stale_input_count: number;
  stale_inputs: string[];
  absent_input_count: number;
  absent_inputs: string[];
}

export interface SessionBrief {
  brief_id: string;
  sequence: number | null;
  market: BriefMarketCode;
  phase: BriefPhase;
  session_date: string | null;
  status: BriefStatus;
  status_reason: string | null;
  generated_at: string;
  valid_until: string;
  stale: boolean;
  stale_reason: string | null;
  headline: BriefParagraph | null;
  sections: BriefParagraph[];
  next_watch: BriefParagraph | null;
  caveats: string | null;
  header: BriefHeader;
  gaps: BriefInputRow[];
  inputs: BriefInputRow[];
  ai: { model: string | null; prompt_revision: string | null; generated_at: string | null } | null;
}

export interface PhaseEntry {
  status: (typeof PHASE_ENTRY_STATUSES)[number];
  brief: SessionBrief | null;
  blank_reason: string | null;
}

export interface MarketBriefs {
  market: BriefMarketCode;
  session_date: string | null;
  default_phase: BriefPhase | null;
  phases: Record<BriefPhase, PhaseEntry>;
  blank_reason: string | null;
}

export interface SessionBriefs {
  markets: Record<BriefMarketCode, MarketBriefs>;
}

function parseFact(value: unknown, path: string): BriefFact {
  const o = obj(value, path);
  return {
    fact_id: str(has(o, 'fact_id', path), `${path}.fact_id`),
    input: strOrNull(has(o, 'input', path), `${path}.input`),
    label: strOrNull(has(o, 'label', path), `${path}.label`),
    value: has(o, 'value', path),
    unit: strOrNull(has(o, 'unit', path), `${path}.unit`),
    basis: strOrNull(has(o, 'basis', path), `${path}.basis`),
    as_of: timeOrNull(has(o, 'as_of', path), `${path}.as_of`),
    as_of_date: dateOrNull(has(o, 'as_of_date', path), `${path}.as_of_date`),
    source: strOrNull(has(o, 'source', path), `${path}.source`),
  };
}

function parseParagraph(o: Obj, path: string): BriefParagraph {
  return {
    input: strOrNull(opt(o, 'input'), `${path}.input`),
    label: strOrNull(opt(o, 'label'), `${path}.label`),
    text: str(has(o, 'text', path), `${path}.text`),
    facts: list(has(o, 'facts', path), `${path}.facts`, parseFact),
  };
}

function parseInputRow(value: unknown, path: string): BriefInputRow {
  const o = obj(value, path);
  return {
    input: str(has(o, 'input', path), `${path}.input`),
    label: strOrNull(opt(o, 'label'), `${path}.label`),
    role: strOrNull(opt(o, 'role'), `${path}.role`),
    status: strOrNull(opt(o, 'status'), `${path}.status`),
    reason: strOrNull(opt(o, 'reason'), `${path}.reason`),
    fact_count: intOrNull(opt(o, 'fact_count'), `${path}.fact_count`),
    as_of: timeOrNull(has(o, 'as_of', path), `${path}.as_of`),
    as_of_date: dateOrNull(has(o, 'as_of_date', path), `${path}.as_of_date`),
  };
}

function count(value: unknown, path: string): number {
  const n = intOrNull(value, path);
  if (n === null) fail(path, '0 이상 정수', value);
  return n;
}

function parseHeader(o: Obj, path: string): BriefHeader {
  return {
    session_date: dateOrNull(has(o, 'session_date', path), `${path}.session_date`),
    calendar: strOrNull(has(o, 'calendar', path), `${path}.calendar`),
    timezone: strOrNull(has(o, 'timezone', path), `${path}.timezone`),
    generated_at: timeOrNull(has(o, 'generated_at', path), `${path}.generated_at`),
    inputs_as_of: timeOrNull(has(o, 'inputs_as_of', path), `${path}.inputs_as_of`),
    stale_input_count: count(has(o, 'stale_input_count', path), `${path}.stale_input_count`),
    stale_inputs: list(has(o, 'stale_inputs', path), `${path}.stale_inputs`, str),
    absent_input_count: count(has(o, 'absent_input_count', path), `${path}.absent_input_count`),
    absent_inputs: list(has(o, 'absent_inputs', path), `${path}.absent_inputs`, str),
  };
}

function parseBrief(o: Obj, path: string): SessionBrief {
  const stale = has(o, 'stale', path);
  if (typeof stale !== 'boolean') fail(`${path}.stale`, '불리언', stale);
  const sequence = has(o, 'sequence', path);
  return {
    brief_id: str(has(o, 'brief_id', path), `${path}.brief_id`),
    sequence: intOrNull(sequence, `${path}.sequence`),
    market: oneOf(has(o, 'market', path), `${path}.market`, BRIEF_MARKET_CODES),
    phase: oneOf(has(o, 'phase', path), `${path}.phase`, BRIEF_PHASES),
    session_date: dateOrNull(has(o, 'session_date', path), `${path}.session_date`),
    status: oneOf(has(o, 'status', path), `${path}.status`, BRIEF_STATUSES),
    status_reason: strOrNull(has(o, 'status_reason', path), `${path}.status_reason`),
    generated_at: time(has(o, 'generated_at', path), `${path}.generated_at`),
    valid_until: time(has(o, 'valid_until', path), `${path}.valid_until`),
    stale,
    stale_reason: strOrNull(has(o, 'stale_reason', path), `${path}.stale_reason`),
    headline: nullableObj(has(o, 'headline', path), `${path}.headline`, parseParagraph),
    sections: list(has(o, 'sections', path), `${path}.sections`, (v, p) => parseParagraph(obj(v, p), p)),
    next_watch: nullableObj(has(o, 'next_watch', path), `${path}.next_watch`, parseParagraph),
    caveats: strOrNull(has(o, 'caveats', path), `${path}.caveats`),
    header: parseHeader(obj(has(o, 'header', path), `${path}.header`), `${path}.header`),
    gaps: list(has(o, 'gaps', path), `${path}.gaps`, parseInputRow),
    inputs: list(has(o, 'inputs', path), `${path}.inputs`, parseInputRow),
    ai: nullableObj(has(o, 'ai', path), `${path}.ai`, (a, ap) => ({
      model: strOrNull(has(a, 'model', ap), `${ap}.model`),
      prompt_revision: strOrNull(has(a, 'prompt_revision', ap), `${ap}.prompt_revision`),
      generated_at: timeOrNull(has(a, 'generated_at', ap), `${ap}.generated_at`),
    })),
  };
}

function parseMarket(value: unknown, path: string, code: BriefMarketCode): MarketBriefs {
  const o = obj(value, path);
  const p = obj(has(o, 'phases', path), `${path}.phases`);
  const phases = {} as Record<BriefPhase, PhaseEntry>;
  for (const phase of BRIEF_PHASES) {
    const ep = `${path}.phases.${phase}`;
    const e = obj(has(p, phase, `${path}.phases`), ep);
    phases[phase] = {
      status: oneOf(has(e, 'status', ep), `${ep}.status`, PHASE_ENTRY_STATUSES),
      brief: nullableObj(has(e, 'brief', ep), `${ep}.brief`, parseBrief),
      blank_reason: blankReasonRequired(e, ep),
    };
  }
  const market = oneOf(has(o, 'market', path), `${path}.market`, BRIEF_MARKET_CODES);
  if (market !== code) fail(`${path}.market`, code, market);
  return {
    market,
    session_date: dateOrNull(has(o, 'session_date', path), `${path}.session_date`),
    default_phase: oneOfOrNull(has(o, 'default_phase', path), `${path}.default_phase`, BRIEF_PHASES),
    phases,
    blank_reason: blankReasonRequired(o, path),
  };
}

export function parseSessionBriefs(value: unknown, path: string): SessionBriefs {
  const o = obj(value, path);
  const m = obj(has(o, 'markets', path), `${path}.markets`);
  const markets = {} as Record<BriefMarketCode, MarketBriefs>;
  for (const code of BRIEF_MARKET_CODES) markets[code] = parseMarket(has(m, code, `${path}.markets`), `${path}.markets.${code}`, code);
  return { markets };
}

/** 선택한 단계(없으면 서버 기본 단계)의 칸. 화면은 순서·지연을 판정하지 않고 서버 값을 고른다. */
export function phaseOf(block: MarketBriefs, chosen: BriefPhase | null): { phase: BriefPhase | null; entry: PhaseEntry | null } {
  const phase = chosen ?? block.default_phase;
  return { phase, entry: phase ? block.phases[phase] : null };
}

/** 사실 값 원문 → 한 줄 글(숫자 = 자릿수 구분, 목록·객체 = 원문 JSON). 단위는 서버 값 그대로 붙인다. */
export function factText(fact: BriefFact): string {
  const v = fact.value;
  const body =
    typeof v === 'number'
      ? v.toLocaleString('ko-KR', { maximumFractionDigits: 4 })
      : typeof v === 'string'
        ? v
        : v === null
          ? '값 없음'
          : JSON.stringify(v);
  return fact.unit ? `${body} ${fact.unit}` : body;
}

