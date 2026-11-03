/**
 * `ui.ai_measure.v1` · `ui.ai_spend.v1` — AI 관문 성과(DESK-1101 §4-9 · §5-6, RUN P1-9)와 AI 선정 사용액(§4-12, P1-8). 생산자 =
 * `stock-surface` `GET /api/v1/ai/measure?market=` · `GET /api/v1/ai/spend`(`surface_http/runtime/ai_measure.rs` · `ai_spend.rs`, 요청 때
 * 읽음 — 분석 lake `ai_selection_outcome.v1`(측정 작업 `stock-analysis ai-measure`) · 사용량 장부 · 선정 설정 · 선정 저장소, 모두 읽기 전용).
 *
 * 규칙
 * - 묶음별 수 · 평균 · 손절률 · 표본 상태(`SMALL` = 30건 또는 5세션 미만)는 서버 값 그대로 — 화면은 글자로 옮길 뿐 평균 · 비율 · 등급을
 *   새로 만들지 않는다(AGENTS §3).
 * - 초과수익은 비용 전(`returns_basis`), 왕복 비용은 `cost_mean` 으로 옆에 — 순수익으로 쓰지 않는다.
 * - 값이 없으면 null + 같은 객체의 `<칸>_blank_reason`(입구에서 문장으로 바뀐 사유) — `why` 에 칸 이름별로 모은다.
 */
import { fail, has, intOrNull, list, num, numOrNull, obj, oneOf, opt, parseEnvelope, str, strOrNull, timeOrNull, type Envelope, type Obj } from './guard';

export const AI_MEASURE_SCHEMA = 'ui.ai_measure.v1';
export const AI_SPEND_SCHEMA = 'ui.ai_spend.v1';

/** 측정 상태 — 판정을 잼 · 잴 판정 없음 · 측정 작업 기록 없음 · 기록을 읽지 못함. */
export const AI_MEASURE_STATUSES = ['READY', 'NO_VERDICTS', 'NOT_RUN', 'UNREADABLE'] as const;
export type AiMeasureStatus = (typeof AI_MEASURE_STATUSES)[number];
/** 표본 상태(서버 판정 — 30건 또는 5세션 미만 = SMALL). */
export const AI_SAMPLES = ['OK', 'SMALL', 'NONE'] as const;
export type AiSample = (typeof AI_SAMPLES)[number];
/** 묶음 — 서버 순서(최종 후보 → 관심 → 제외). */
export const AI_OUTCOME_GROUPS = ['FINAL', 'WATCH', 'REJECT'] as const;
export type AiOutcomeGroup = (typeof AI_OUTCOME_GROUPS)[number];

/** 칸 이름 → 그 칸이 비어 있는 사유(서버 `<칸>_blank_reason`). */
export type Why = Readonly<Record<string, string>>;

function whyOf(o: Obj, path: string): Why {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(o)) {
    if (!k.endsWith('_blank_reason') || v === null || v === undefined) continue;
    out[k.slice(0, -'_blank_reason'.length)] = str(v, `${path}.${k}`);
  }
  return out;
}

function counts(value: unknown, path: string): Readonly<Record<string, number>> {
  const o = obj(value, path);
  const out: Record<string, number> = {};
  for (const [k, v] of Object.entries(o)) out[k] = num(v, `${path}.${k}`);
  return out;
}

/** 시나리오를 창에 놓아 본 결과(진입 · 손절 · 목표 · R) — 서버가 센 값. */
export interface AiScenarioStats {
  n: number;
  filled: number;
  fill_rate: number | null;
  stops: number;
  ambiguous: number;
  targets: number;
  open: number;
  stop_rate: number | null;
  target_rate: number | null;
  exit_r_mean: number | null;
  mfe_r_mean: number | null;
  mae_r_mean: number | null;
  why: Why;
}

function parseScenario(value: unknown, path: string): AiScenarioStats {
  const o = obj(value, path);
  const n = (k: string) => num(has(o, k, path), `${path}.${k}`);
  const f = (k: string) => numOrNull(has(o, k, path), `${path}.${k}`);
  return {
    n: n('n'),
    filled: n('filled'),
    fill_rate: f('fill_rate'),
    stops: n('stops'),
    ambiguous: n('ambiguous'),
    targets: n('targets'),
    open: n('open'),
    stop_rate: f('stop_rate'),
    target_rate: f('target_rate'),
    exit_r_mean: f('exit_r_mean'),
    mfe_r_mean: f('mfe_r_mean'),
    mae_r_mean: f('mae_r_mean'),
    why: whyOf(o, path),
  };
}

/** 한 묶음 · 한 기간. */
export interface AiGroupCell {
  group: AiOutcomeGroup;
  n: number;
  sessions: number;
  symbols: number;
  sample: AiSample;
  /** 재지 못한 관측 — 상태별 수(대기 PENDING 포함). */
  not_measured: Readonly<Record<string, number>>;
  excess_n: number;
  excess_mean: number | null;
  excess_median: number | null;
  ret_mean: number | null;
  bench_mean: number | null;
  cost_mean: number | null;
  mfe_pct_mean: number | null;
  mae_pct_mean: number | null;
  scenario: AiScenarioStats;
  scenario_not_measured: Readonly<Record<string, number>>;
  why: Why;
}

function parseCell(value: unknown, path: string): AiGroupCell {
  const o = obj(value, path);
  const n = (k: string) => num(has(o, k, path), `${path}.${k}`);
  const f = (k: string) => numOrNull(has(o, k, path), `${path}.${k}`);
  return {
    group: oneOf(has(o, 'group', path), `${path}.group`, AI_OUTCOME_GROUPS),
    n: n('n'),
    sessions: n('sessions'),
    symbols: n('symbols'),
    sample: oneOf(has(o, 'sample', path), `${path}.sample`, AI_SAMPLES),
    not_measured: counts(has(o, 'not_measured', path), `${path}.not_measured`),
    excess_n: n('excess_n'),
    excess_mean: f('excess_mean'),
    excess_median: f('excess_median'),
    ret_mean: f('ret_mean'),
    bench_mean: f('bench_mean'),
    cost_mean: f('cost_mean'),
    mfe_pct_mean: f('mfe_pct_mean'),
    mae_pct_mean: f('mae_pct_mean'),
    scenario: parseScenario(has(o, 'scenario', path), `${path}.scenario`),
    scenario_not_measured: counts(has(o, 'scenario_not_measured', path), `${path}.scenario_not_measured`),
    why: whyOf(o, path),
  };
}

/** AI 가 바꾼(검증 통과) 시나리오 vs 원래 시나리오 — 같은 관측. */
export interface AiCounterfactual {
  n: number;
  sessions: number;
  sample: AiSample;
  before: AiScenarioStats;
  after: AiScenarioStats;
  groups: Readonly<Record<string, number>>;
}

/** 한 기간(세션 수, 그 세션 포함). */
export interface AiHorizon {
  horizon: number;
  groups: AiGroupCell[];
  /** 최종 후보 평균 초과수익 − 관심 · 제외 합친 평균, %p. */
  final_minus_rest: number | null;
  final_minus_rest_blank_reason: string | null;
  counterfactual: AiCounterfactual;
}

function parseHorizon(value: unknown, path: string): AiHorizon {
  const o = obj(value, path);
  const groups = list(has(o, 'groups', path), `${path}.groups`, parseCell);
  const order = groups.map((g) => g.group).join(',');
  if (order !== AI_OUTCOME_GROUPS.join(',')) fail(`${path}.groups`, AI_OUTCOME_GROUPS.join(' · '), order);
  const cf = obj(has(o, 'counterfactual', path), `${path}.counterfactual`);
  const cp = `${path}.counterfactual`;
  return {
    horizon: num(has(o, 'horizon', path), `${path}.horizon`),
    groups,
    final_minus_rest: numOrNull(has(o, 'final_minus_rest', path), `${path}.final_minus_rest`),
    final_minus_rest_blank_reason: strOrNull(opt(o, 'final_minus_rest_blank_reason') ?? null, `${path}.final_minus_rest_blank_reason`),
    counterfactual: {
      n: num(has(cf, 'n', cp), `${cp}.n`),
      sessions: num(has(cf, 'sessions', cp), `${cp}.sessions`),
      sample: oneOf(has(cf, 'sample', cp), `${cp}.sample`, AI_SAMPLES),
      before: parseScenario(has(cf, 'before', cp), `${cp}.before`),
      after: parseScenario(has(cf, 'after', cp), `${cp}.after`),
      groups: counts(has(cf, 'groups', cp), `${cp}.groups`),
    },
  };
}

/** 측정이 읽은 것 · 뺀 것. */
export interface AiMeasureHead {
  benchmark: string;
  cost_basis: string;
  /** 일봉이 닿은 마지막 확정 세션. */
  last_session: string | null;
  sessions: number;
  first_session: string | null;
  latest_session: string | null;
  files_unreadable: string[];
  /** 선정 저장소 — OK · MISSING · UNREADABLE. */
  store: string;
  store_detail: string | null;
  verdicts: number;
  /** 세션 시가 뒤에야 정해진 판정(재지 않음). */
  decided_after_open: number;
  /** 검수 없이 규칙대로 간 후보 — 원인별. */
  not_reviewed: Readonly<Record<string, number>>;
  reviews_unread: number;
  /**
   * AI 최종에서 배치가 관심으로 낮춘 판정 — 원인별(`AI_ADJUST_INVALID` = AI 조정이 검사를 못 넘음, D8). 관심으로 잰다. 옛 서버(칸 없음)는 빈 수.
   */
  demoted: Readonly<Record<string, number>>;
  why: Why;
}

function parseHead(value: unknown, path: string): AiMeasureHead {
  const o = obj(value, path);
  const n = (k: string) => num(has(o, k, path), `${path}.${k}`);
  const s = (k: string) => strOrNull(has(o, k, path), `${path}.${k}`);
  return {
    benchmark: str(has(o, 'benchmark', path), `${path}.benchmark`),
    cost_basis: str(has(o, 'cost_basis', path), `${path}.cost_basis`),
    last_session: s('last_session'),
    sessions: n('sessions'),
    first_session: s('first_session'),
    latest_session: s('latest_session'),
    files_unreadable: list(has(o, 'files_unreadable', path), `${path}.files_unreadable`, str),
    store: str(has(o, 'store', path), `${path}.store`),
    store_detail: s('store_detail'),
    verdicts: n('verdicts'),
    decided_after_open: n('decided_after_open'),
    not_reviewed: counts(has(o, 'not_reviewed', path), `${path}.not_reviewed`),
    reviews_unread: n('reviews_unread'),
    demoted: opt(o, 'demoted') === null ? {} : counts(opt(o, 'demoted'), `${path}.demoted`),
    why: whyOf(o, path),
  };
}

export interface AiMeasureData {
  market: 'KR' | 'US';
  status: AiMeasureStatus;
  blank_reason: string | null;
  rule: string;
  /** `GROSS_BEFORE_COSTS` — 시가 → 종가, 비용 전. */
  returns_basis: string;
  small_sample_n: number;
  small_sample_sessions: number;
  horizons_measured: number[];
  computed_at: string | null;
  computed_at_blank_reason: string | null;
  head: AiMeasureHead | null;
  head_blank_reason: string | null;
  horizons: AiHorizon[] | null;
  horizons_blank_reason: string | null;
}
export type AiMeasureEnvelope = Envelope<typeof AI_MEASURE_SCHEMA, AiMeasureData>;

export function parseAiMeasureData(value: unknown, path: string): AiMeasureData {
  const o = obj(value, path);
  const reason = (k: string) => strOrNull(opt(o, `${k}_blank_reason`) ?? null, `${path}.${k}_blank_reason`);
  const head = has(o, 'head', path);
  const horizons = has(o, 'horizons', path);
  const status = oneOf(has(o, 'status', path), `${path}.status`, AI_MEASURE_STATUSES);
  const measured = list(has(o, 'horizons_measured', path), `${path}.horizons_measured`, num);
  const parsed = horizons === null ? null : list(horizons, `${path}.horizons`, parseHorizon);
  if (parsed && parsed.map((h) => h.horizon).join(',') !== measured.join(',')) {
    fail(`${path}.horizons`, `기간 ${measured.join(' · ')}`, parsed.map((h) => h.horizon).join(','));
  }
  if (status === 'READY' && (parsed === null || head === null)) fail(`${path}.horizons`, 'READY 면 기간 · 머리', null);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    status,
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    rule: str(has(o, 'rule', path), `${path}.rule`),
    returns_basis: str(has(o, 'returns_basis', path), `${path}.returns_basis`),
    small_sample_n: num(has(o, 'small_sample_n', path), `${path}.small_sample_n`),
    small_sample_sessions: num(has(o, 'small_sample_sessions', path), `${path}.small_sample_sessions`),
    horizons_measured: measured,
    computed_at: timeOrNull(has(o, 'computed_at', path), `${path}.computed_at`),
    computed_at_blank_reason: reason('computed_at'),
    head: head === null ? null : parseHead(head, `${path}.head`),
    head_blank_reason: reason('head'),
    horizons: parsed,
    horizons_blank_reason: reason('horizons'),
  };
}

export function parseAiMeasure(raw: unknown): AiMeasureEnvelope {
  return parseEnvelope(raw, AI_MEASURE_SCHEMA, parseAiMeasureData);
}

// ── ui.ai_spend.v1 ──

/** 한도 상태 — 아래 · 닿음(닿으면 남은 후보는 검수 없이 규칙대로). */
export const AI_CAP_STATUSES = ['OK', 'REACHED'] as const;
export type AiCapStatus = (typeof AI_CAP_STATUSES)[number];
export const AI_RUN_STATES = ['RUNNING', 'COMPLETE', 'PARTIAL', 'FAILED'] as const;
export type AiRunState = (typeof AI_RUN_STATES)[number];

export interface AiSpendRun {
  status: AiRunState;
  session: string;
  started_at: string | null;
  finished_at: string | null;
  eligible: number | null;
  reviewed: number | null;
  reused: number | null;
  missing: number | null;
  /** 도는 중인 실행만 — 시작 3시간이 지나도 끝 기록이 없음. */
  stalled: boolean | null;
  why: Why;
}

function parseRun(value: unknown, path: string): AiSpendRun {
  const o = obj(value, path);
  const i = (k: string) => intOrNull(has(o, k, path), `${path}.${k}`);
  const stalled = opt(o, 'stalled');
  // `stalled` comes on a running run only (`opt` = null when the key is absent).
  if (stalled !== null && typeof stalled !== 'boolean') fail(`${path}.stalled`, '불리언', stalled);
  return {
    status: oneOf(has(o, 'status', path), `${path}.status`, AI_RUN_STATES),
    session: str(has(o, 'session', path), `${path}.session`),
    started_at: timeOrNull(has(o, 'started_at', path), `${path}.started_at`),
    finished_at: timeOrNull(has(o, 'finished_at', path), `${path}.finished_at`),
    eligible: i('eligible'),
    reviewed: i('reviewed'),
    reused: i('reused'),
    missing: i('missing'),
    stalled: typeof stalled === 'boolean' ? stalled : null,
    why: whyOf(o, path),
  };
}

export interface AiSpendMarket {
  market: 'KR' | 'US';
  last: AiSpendRun | null;
  last_blank_reason: string | null;
  running: AiSpendRun | null;
  running_blank_reason: string | null;
}

export interface AiSpendData {
  day_kst: string;
  month_kst: string;
  selection_today_usd: number | null;
  selection_today_calls: number | null;
  daily_cap_usd: number | null;
  day_status: AiCapStatus | null;
  month_usd: number | null;
  month_calls: number | null;
  monthly_cap_usd: number | null;
  month_status: AiCapStatus | null;
  /** 월 한도가 세는 범위 — ALL_CALLS(선정 · 리포트 · 진입 조언 전부). */
  month_scope: string;
  runs: AiSpendMarket[] | null;
  why: Why;
}
export type AiSpendEnvelope = Envelope<typeof AI_SPEND_SCHEMA, AiSpendData>;

export function parseAiSpendData(value: unknown, path: string): AiSpendData {
  const o = obj(value, path);
  const f = (k: string) => numOrNull(has(o, k, path), `${path}.${k}`);
  const i = (k: string) => intOrNull(has(o, k, path), `${path}.${k}`);
  const cap = (k: string) => {
    const v = has(o, k, path);
    return v === null ? null : oneOf(v, `${path}.${k}`, AI_CAP_STATUSES);
  };
  const runs = has(o, 'runs', path);
  return {
    day_kst: str(has(o, 'day_kst', path), `${path}.day_kst`),
    month_kst: str(has(o, 'month_kst', path), `${path}.month_kst`),
    selection_today_usd: f('selection_today_usd'),
    selection_today_calls: i('selection_today_calls'),
    daily_cap_usd: f('daily_cap_usd'),
    day_status: cap('day_status'),
    month_usd: f('month_usd'),
    month_calls: i('month_calls'),
    monthly_cap_usd: f('monthly_cap_usd'),
    month_status: cap('month_status'),
    month_scope: str(has(o, 'month_scope', path), `${path}.month_scope`),
    runs:
      runs === null
        ? null
        : list(runs, `${path}.runs`, (v, p) => {
            const r = obj(v, p);
            const last = has(r, 'last', p);
            const running = has(r, 'running', p);
            return {
              market: oneOf(has(r, 'market', p), `${p}.market`, ['KR', 'US'] as const),
              last: last === null ? null : parseRun(last, `${p}.last`),
              last_blank_reason: strOrNull(opt(r, 'last_blank_reason') ?? null, `${p}.last_blank_reason`),
              running: running === null ? null : parseRun(running, `${p}.running`),
              running_blank_reason: strOrNull(opt(r, 'running_blank_reason') ?? null, `${p}.running_blank_reason`),
            };
          }),
    why: whyOf(o, path),
  };
}

export function parseAiSpend(raw: unknown): AiSpendEnvelope {
  return parseEnvelope(raw, AI_SPEND_SCHEMA, parseAiSpendData);
}
