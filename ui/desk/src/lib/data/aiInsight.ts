/**
 * `ui.ai_insight.v1` — 종목 › 종목분석 › AI 인사이트(DESK-1101 §5-8, plan/impl/DESK-1101-RUN.md P2-3). 생산자 = `stock-surface`
 * `GET|POST /api/v1/instrument/insight`(`surface_http/company_report.rs`) — 큐와 저장본을 읽기만 하고, 쓰기는 별도 작성기
 * (`stock-surface report-worker`, `report::insight`)가 한다.
 *
 * 규칙
 * - 판단 · 관점 · 문장 · 레벨 가격 · 손익비 · 시나리오 검사 · 아직 맞는지(`basis.current`)는 서버 값 그대로. 화면은 그리기만 하고
 *   판단 · 점수 · 가격을 만들지 않는다(AGENTS §3).
 * - 문장의 근거는 이름 · 값 · 출처 · 시점만(서버가 근거 id 를 싣지 않는다) — 화면은 "근거 n" 으로 펼친다.
 * - 저절로 요청하지 않는다(돈이 드는 외부 호출): POST 는 사람이 누를 때만, `again` = [다시 분석](같은 기준의 저장본이 있어도 새로 부름).
 * - 어휘 밖 코드(판단 · 관점 · 확신 · 동의)는 원문 그대로 두고 `unknown_codes` 에 모은다.
 */
import { fail, has, intOrNull, list, num, numOrNull, obj, opt, parseEnvelope, str, strOrNull, time, type Envelope, type Obj } from './guard';
import { requestJson, type Result } from './http';
import { parseSentence, type AiSentence } from './aiSelection';
import { parseAiCallState, type AiCallState, type Open, type ReportRequest, type UnknownCode } from './companyReport';

export const AI_INSIGHT_SCHEMA = 'ui.ai_insight.v1' as const;
export const INSIGHT_ROUTE = '/api/v1/instrument/insight';
/** 지금 판단 — 지금 사도 되는 자리 · 기다림 · 피함. */
export const INSIGHT_VERDICTS = ['BUY_NOW', 'WAIT', 'AVOID'] as const;
/** 관점의 판단(`SPLIT_BUY` = 나눠 사기). */
export const INSIGHT_STANCES = ['BUY_NOW', 'WAIT', 'SPLIT_BUY', 'AVOID'] as const;
/** 관점 — 서버가 이 순서로 싣는다(단타 · 스윙 · 중장기). */
export const INSIGHT_HORIZONS = ['INTRADAY', 'SWING', 'POSITION'] as const;
export const INSIGHT_CONFIDENCES = ['HIGH', 'MEDIUM', 'LOW'] as const;
export const INSIGHT_AGREEMENTS = ['AGREE', 'PARTIAL', 'DISAGREE'] as const;
/** 시나리오 제안의 칸(진입 · 무효 · 손절 · 목표 1 · 목표 2). */
export const PROPOSAL_SLOTS = ['entry', 'invalidation', 'stop', 'target1', 'target2'] as const;

/** 레벨 메뉴 하나를 가격과 말로(서버가 정한 값). */
export interface InsightLevel {
  /** 메뉴 종류 코드(`SUPPORT_BAND` …) — 화면은 `words` 를 쓴다. */
  kind: string;
  words: string;
  /** 가격(시장 자릿수 그대로의 글). */
  price: string;
  /** 구간이면 [아래, 위]. */
  band: [string, string] | null;
}

export interface InsightView {
  horizon: Open<(typeof INSIGHT_HORIZONS)[number]>;
  stance: Open<(typeof INSIGHT_STANCES)[number]>;
  sentences: AiSentence[];
  entry: InsightLevel | null;
  stop: InsightLevel | null;
  target: InsightLevel | null;
  /** (목표 − 진입) ÷ (진입 − 손절) — 서버가 고른 가격으로 계산, 셋이 차례대로 있을 때만. */
  reward_risk: number | null;
}

export interface InsightScenarioLevel {
  slot: Open<(typeof PROPOSAL_SLOTS)[number]>;
  level: InsightLevel;
  reason: AiSentence | null;
}

export interface InsightScenario {
  horizon: Open<(typeof INSIGHT_HORIZONS)[number]>;
  levels: InsightScenarioLevel[];
  reward_risk: number | null;
  /** 진입에서 손절까지(진입 대비 %). */
  risk_pct: number | null;
  /** 봇 시나리오 공장 규칙 검사(봇이 그 종목 시나리오를 들고 있을 때만). */
  check: { valid: boolean; changed: string[]; failures: { code: string | null; text: string }[] } | null;
  check_blank_reason: string | null;
}

export interface InsightBasis {
  /** 분석 때 봇 후보였나. */
  candidate: boolean;
  session: string | null;
  setup: string | null;
  setup_name: string | null;
  stock_grade: string | null;
  card_grade: string | null;
  /** 지금도 맞나(봇 후보 행 기준) — null = 확인하지 못함(`current_reason`). */
  current: boolean | null;
  current_reason: string | null;
}

export interface AiInsight {
  request_id: string;
  /** 분석 시각. */
  created_at: string;
  cost_usd: number;
  verdict_now: Open<(typeof INSIGHT_VERDICTS)[number]>;
  confidence: Open<(typeof INSIGHT_CONFIDENCES)[number]>;
  headline: AiSentence[];
  views: InsightView[];
  scenario: InsightScenario | null;
  scenario_blank_reason: string | null;
  bear_case: AiSentence[];
  event_risk: AiSentence[];
  watch_conditions: AiSentence[];
  bot_view: AiSentence[];
  agreement: Open<(typeof INSIGHT_AGREEMENTS)[number]>;
  agreement_note: AiSentence | null;
  /** 시나리오 경로의 일봉 종가(분석 때, 오래된 것부터). */
  path: { closes: [string, number][] };
  basis: InsightBasis;
  facts_count: number | null;
  missing_inputs: number;
}

export interface InsightRequest extends ReportRequest {
  /** [다시 분석]으로 낸 요청(같은 기준의 저장본이 있어도 새로 부름). */
  again: boolean;
  /** 작성기가 묶은 사실 수(자료 묶기 뒤). */
  facts_count: number | null;
}

export interface AiInsightData extends Omit<AiCallState, 'request'> {
  request: InsightRequest | null;
  insight: AiInsight | null;
  insight_blank_reason: string | null;
}

export type AiInsightModel = Envelope<typeof AI_INSIGHT_SCHEMA, AiInsightData>;

function open<T extends string>(unknown: UnknownCode[], value: unknown, path: string, vocab: readonly T[], name: string): Open<T> {
  const s = str(value, path);
  if (!(vocab as readonly string[]).includes(s)) unknown.push({ path, vocabulary: name, code: s });
  return s;
}

function sentences(value: unknown, path: string): AiSentence[] {
  return list(value, path, parseSentence);
}

function sentenceOrNull(value: unknown, path: string): AiSentence | null {
  return value === null || value === undefined ? null : parseSentence(value, path);
}

function bool(value: unknown, path: string): boolean {
  if (typeof value !== 'boolean') fail(path, '불리언', value);
  return value;
}

function boolOrNull(value: unknown, path: string): boolean | null {
  return value === null ? null : bool(value, path);
}

function level(value: unknown, path: string): InsightLevel | null {
  if (value === null) return null;
  const o = obj(value, path);
  const band = opt(o, 'band');
  let edges: [string, string] | null = null;
  if (band !== null) {
    const b = list(band, `${path}.band`, (x, p) => str(x, p));
    if (b.length !== 2) fail(`${path}.band`, '[아래, 위]', band);
    edges = [b[0], b[1]];
  }
  return {
    kind: str(has(o, 'kind', path), `${path}.kind`),
    words: str(has(o, 'words', path), `${path}.words`),
    price: str(has(o, 'price', path), `${path}.price`),
    band: edges,
  };
}

function view(unknown: UnknownCode[], value: unknown, path: string): InsightView {
  const o = obj(value, path);
  return {
    horizon: open(unknown, has(o, 'horizon', path), `${path}.horizon`, INSIGHT_HORIZONS, 'insightHorizon'),
    stance: open(unknown, has(o, 'stance', path), `${path}.stance`, INSIGHT_STANCES, 'insightStance'),
    sentences: sentences(has(o, 'sentences', path), `${path}.sentences`),
    entry: level(has(o, 'entry', path), `${path}.entry`),
    stop: level(has(o, 'stop', path), `${path}.stop`),
    target: level(has(o, 'target', path), `${path}.target`),
    reward_risk: numOrNull(has(o, 'reward_risk', path), `${path}.reward_risk`),
  };
}

function scenario(unknown: UnknownCode[], value: unknown, path: string): InsightScenario | null {
  if (value === null) return null;
  const o = obj(value, path);
  const check = has(o, 'check', path);
  return {
    horizon: open(unknown, has(o, 'horizon', path), `${path}.horizon`, INSIGHT_HORIZONS, 'insightHorizon'),
    levels: list(has(o, 'levels', path), `${path}.levels`, (item, p) => {
      const lo = obj(item, p);
      const lv = level(has(lo, 'level', p), `${p}.level`);
      if (lv === null) fail(`${p}.level`, '레벨', null);
      return {
        slot: open(unknown, has(lo, 'slot', p), `${p}.slot`, PROPOSAL_SLOTS, 'proposalSlot'),
        level: lv,
        reason: sentenceOrNull(opt(lo, 'reason'), `${p}.reason`),
      };
    }),
    reward_risk: numOrNull(has(o, 'reward_risk', path), `${path}.reward_risk`),
    risk_pct: numOrNull(has(o, 'risk_pct', path), `${path}.risk_pct`),
    check:
      check === null
        ? null
        : (() => {
            const c = obj(check, `${path}.check`);
            return {
              valid: bool(has(c, 'valid', `${path}.check`), `${path}.check.valid`),
              changed: opt(c, 'changed') === null ? [] : list(opt(c, 'changed'), `${path}.check.changed`, (x, p) => str(x, p)),
              failures: list(has(c, 'failures', `${path}.check`), `${path}.check.failures`, (f, p) => {
                const fo = obj(f, p);
                return { code: strOrNull(has(fo, 'code', p), `${p}.code`), text: str(has(fo, 'text', p), `${p}.text`) };
              }),
            };
          })(),
    check_blank_reason: strOrNull(opt(o, 'check_blank_reason'), `${path}.check_blank_reason`),
  };
}

function basis(value: unknown, path: string): InsightBasis {
  const o = obj(value, path);
  const current = boolOrNull(has(o, 'current', path), `${path}.current`);
  const reason = strOrNull(has(o, 'current_reason', path), `${path}.current_reason`);
  if (current !== true && reason === null) fail(`${path}.current_reason`, '지금 맞지 않거나 확인하지 못하면 사유', reason);
  return {
    candidate: bool(has(o, 'candidate', path), `${path}.candidate`),
    session: strOrNull(opt(o, 'session'), `${path}.session`),
    setup: strOrNull(opt(o, 'setup'), `${path}.setup`),
    setup_name: strOrNull(opt(o, 'setup_name'), `${path}.setup_name`),
    stock_grade: strOrNull(opt(o, 'stock_grade'), `${path}.stock_grade`),
    card_grade: strOrNull(opt(o, 'card_grade'), `${path}.card_grade`),
    current,
    current_reason: reason,
  };
}

function closes(value: unknown, path: string): [string, number][] {
  if (value === null) return [];
  return list(value, path, (row, p) => {
    if (!Array.isArray(row) || row.length !== 2) fail(p, '[날짜, 종가]', row);
    return [str(row[0], `${p}[0]`), num(row[1], `${p}[1]`)];
  });
}

function insight(unknown: UnknownCode[], value: unknown, path: string): AiInsight | null {
  if (value === null) return null;
  const o = obj(value, path);
  const views = list(has(o, 'views', path), `${path}.views`, (v, p) => view(unknown, v, p));
  const sc = scenario(unknown, has(o, 'scenario', path), `${path}.scenario`);
  const scBlank = strOrNull(has(o, 'scenario_blank_reason', path), `${path}.scenario_blank_reason`);
  if (sc === null && scBlank === null) fail(`${path}.scenario_blank_reason`, '시나리오가 없으면 사유', scBlank);
  const po = obj(has(o, 'path', path), `${path}.path`);
  return {
    request_id: str(has(o, 'request_id', path), `${path}.request_id`),
    created_at: time(has(o, 'created_at', path), `${path}.created_at`),
    cost_usd: num(has(o, 'cost_usd', path), `${path}.cost_usd`),
    verdict_now: open(unknown, has(o, 'verdict_now', path), `${path}.verdict_now`, INSIGHT_VERDICTS, 'insightVerdict'),
    confidence: open(unknown, has(o, 'confidence', path), `${path}.confidence`, INSIGHT_CONFIDENCES, 'insightConfidence'),
    headline: sentences(has(o, 'headline', path), `${path}.headline`),
    views,
    scenario: sc,
    scenario_blank_reason: scBlank,
    bear_case: sentences(has(o, 'bear_case', path), `${path}.bear_case`),
    event_risk: sentences(has(o, 'event_risk', path), `${path}.event_risk`),
    watch_conditions: sentences(has(o, 'watch_conditions', path), `${path}.watch_conditions`),
    bot_view: sentences(has(o, 'bot_view', path), `${path}.bot_view`),
    agreement: open(unknown, has(o, 'agreement', path), `${path}.agreement`, INSIGHT_AGREEMENTS, 'insightAgreement'),
    agreement_note: sentenceOrNull(has(o, 'agreement_note', path), `${path}.agreement_note`),
    path: { closes: closes(opt(po, 'closes'), `${path}.path.closes`) },
    basis: basis(has(o, 'basis', path), `${path}.basis`),
    facts_count: intOrNull(opt(o, 'facts_count'), `${path}.facts_count`),
    missing_inputs: intOrNull(opt(o, 'missing_inputs'), `${path}.missing_inputs`) ?? 0,
  };
}

export function parseAiInsightData(value: unknown, path: string): AiInsightData {
  const o: Obj = obj(value, path);
  const common = parseAiCallState(o, path);
  const unknown = [...common.unknown_codes];
  let request: InsightRequest | null = null;
  if (common.request !== null) {
    const ro = obj(has(o, 'request', path), `${path}.request`);
    request = {
      ...common.request,
      again: opt(ro, 'again') === null ? false : bool(opt(ro, 'again'), `${path}.request.again`),
      facts_count: intOrNull(opt(ro, 'facts_count'), `${path}.request.facts_count`),
    };
  }
  const ins = insight(unknown, has(o, 'insight', path), `${path}.insight`);
  const blank = strOrNull(has(o, 'insight_blank_reason', path), `${path}.insight_blank_reason`);
  if (ins === null && blank === null) fail(`${path}.insight_blank_reason`, '인사이트가 없으면 사유', blank);
  return { ...common, request, insight: ins, insight_blank_reason: blank, unknown_codes: unknown };
}

export function parseAiInsight(raw: unknown): AiInsightModel {
  return parseEnvelope(raw, AI_INSIGHT_SCHEMA, parseAiInsightData);
}

export function insightPath(market: 'KR' | 'US', symbol: string): string {
  return `${INSIGHT_ROUTE}?market=${market}&symbol=${encodeURIComponent(symbol)}`;
}

export function fetchAiInsight(market: 'KR' | 'US', symbol: string): Promise<Result<AiInsightModel>> {
  return requestJson(insightPath(market, symbol), { method: 'GET' }, parseAiInsight);
}

/** AI 인사이트를 요청한다 — `token` = GET 이 준 `csrf_token`, `again` = [다시 분석]. 재시도 없음(POST). */
export function requestAiInsight(market: 'KR' | 'US', symbol: string, token: string, again: boolean): Promise<Result<AiInsightModel>> {
  return requestJson(
    INSIGHT_ROUTE,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Desk-Token': token },
      body: JSON.stringify({ market, symbol, again }),
    },
    parseAiInsight,
  );
}

/** 보일 실패 — 마지막 요청이 실패·만료이고, 지금 보이는 인사이트보다 나중에 요청한 것일 때. */
export function failedInsight(d: AiInsightData | null): InsightRequest | null {
  const r = d?.request ?? null;
  if (r === null || (r.state !== 'FAILED' && r.state !== 'EXPIRED')) return null;
  const ins = d?.insight ?? null;
  if (ins !== null && Date.parse(r.requested_at) <= Date.parse(ins.created_at)) return null;
  return r;
}
