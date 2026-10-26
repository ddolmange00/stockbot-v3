/**
 * 종목 조건부 계획 — `ui.symbol_plan.v1`(`GET /api/v1/instrument/plan?market=&symbol=`, Rust `surface_http/symbol_plan.rs`).
 *
 * - 러너의 S04 규칙이 지금 무엇을·어디서 기다리는지, 그 자리의 근거(존·구조·조건부 빈도), 손절(현행 산식 값 그대로), 진입 사다리
 *   (활성 판본 · 사다리 판본 활성 시), 손익·무효화·만료·반대 근거. 문장은 서버의 코드 틀(LLM 없음), 숫자는 서버 값만.
 * - 계획 모델은 시나리오가 고정된 판본의 것(서버 `package.plan_model`): §4-1 무효화 모델 판본(S04 1.3.0~)은 무효화선 X·하드 손절 H·
 *   쿠션·종가 확인·평단 기준 청산 갈래(`invalidation_model`)과 계획 평단 사다리(`ladder.x_plan`)를 싣는다.
 * - 화면은 문장을 그대로 보이고 코드는 사전(glossary)으로만 옮긴다 — 판정·점수·가격을 만들지 않는다. 없는 값은 서버 사유.
 * - Worker 캐시를 거치지 않는다(요청 때 계산 — 종합 전망과 같은 무거운 조회).
 */
import { has, list, numOrNull, obj, oneOf, opt, parseEnvelope, str, strOrNull, type Envelope, type Obj } from './guard';
import { requestJson, type Result } from './http';
import { HEAVY_REQUEST_TIMEOUT_MS } from './protocol';
import { decimalOrNull } from './runtime';
import { parseZone, type SrZone } from './zones';

export const SYMBOL_PLAN_SCHEMA = 'ui.symbol_plan.v1' as const;
export const PLAN_STATUSES = ['PLAN', 'NO_PLAN', 'NOT_READY'] as const;
export type PlanStatus = (typeof PLAN_STATUSES)[number];
export const PLAN_LEGS = ['STARTER', 'MAIN', 'LEG2', 'LEG3'] as const;
export type PlanLeg = (typeof PLAN_LEGS)[number];

export interface PlanLine {
  id: string;
  text: string;
}

/** 계획 존(서버 존 목록과 같은 모양) + 그 존에 붙은 시장구조 근거 이름. */
export interface PlanZone extends SrZone {
  structure_sources: string[];
}

export interface PlanEstimate {
  n: number | null;
  n_eff: number | null;
  rate: number | null;
  ci_lo: number | null;
  ci_hi: number | null;
  status: string | null;
}

export interface PlanEdgeItem {
  id: string;
  label: string;
  meaning: string | null;
  kind: string | null;
  side: string | null;
  condition: string | null;
  self: PlanEstimate | null;
  market: PlanEstimate | null;
  self_blank_reason: string | null;
  market_blank_reason: string | null;
  text: string;
}

export interface PlanCondition {
  code: string;
  expression: string | null;
  text: string | null;
  blank_reason: string | null;
}

export interface PlanRow {
  leg: PlanLeg;
  price: string | null;
  price_to: string | null;
  share: string;
  source: string | null;
  condition: string;
  /** §4-1 계획: 이 칸이 계획 위험(Σ 수량×(가격 − H))에서 차지하는 몫 — 서버 글자. */
  risk_share: string | null;
}

export interface PlanStarter {
  eligible_now: boolean | null;
  reason: string | null;
  band_bp: number | null;
  band_lo: string | null;
  band_basis: string | null;
}

export interface PlanLadder {
  active: boolean;
  version: string | null;
  tranche_policy: string | null;
  rows: PlanRow[];
  starter: PlanStarter | null;
  refusal: { code: string; text: string } | null;
  /** 1트랜치 판본의 '활성 시' 열 — `policy_name` = 그 사다리 정책의 사람 말(열 제목), `tranche_policy` = 정책 id(툴팁·사전용, 글자로 쓰지 않음). */
  if_active: { version: string | null; policy_name: string | null; tranche_policy: string | null; rows: PlanRow[]; starter: PlanStarter | null; refusal: { code: string; text: string } | null; text: string | null } | null;
  /** 계획 모델(`X_MODEL` · `STARTER_LADDER` · `ONE_TRANCHE`) — 시나리오가 고정된 판본의 것. */
  model: string | null;
  /** §4-1 계획의 계획 평단·1주당 위험(기준 계좌로 잰 값) — 무효화 모델 판본만. */
  x_plan: PlanXPlan | null;
  /** §4-1: 스타터 없이 트리거로 들어갈 때의 본진입(1R 전부, 2·3차 없음). */
  single_entry: { price: string | null; price_to: string | null; share: string; text: string } | null;
  share_rule: string | null;
  text: string | null;
  blank_reason: string | null;
}

export interface PlanXPlan {
  basis: string | null;
  planned_average: string | null;
  risk_per_share: string | null;
  x_line: string | null;
  hard_stop: string | null;
  tranches: number | null;
  rr: number | null;
  rr_mult: number | null;
  notional_capped: boolean | null;
  text: string | null;
}

/** §4-1 무효화 모델(서버 `invalidation_model`) — X·H·쿠션·종가 확인·청산 갈래·폭 규칙(러너가 약화를 기록하지 않아 약화 칸 없음). 값·문장은 서버 것. */
export interface PlanInvalidationModel {
  x: string | null;
  x_source: string | null;
  hard_stop: string | null;
  cushion: string | null;
  cushion_atr: number | null;
  rule_spec: string | null;
  hard_stop_spec: string | null;
  confirm: { tf: string | null; bars: number | null; buffer_bps: number | null; below: string | null; status: string | null; blank_reason: string | null; text: string | null };
  exits: { code: string; when: string }[];
  width: { basis: string | null; bp: number | null; cap_bp: number | null; too_wide: boolean | null };
  text: string | null;
  blank_reason: string | null;
}

export interface PlanChartLine {
  key: string;
  role: string;
  price: string;
  label: string;
}

export interface PlanChartZone {
  key: string;
  role: string;
  label: string;
  zone_id: string | null;
  lo: string;
  hi: string;
  from: string | null;
}

export interface SymbolPlanData {
  market: 'KR' | 'US';
  symbol: string;
  name: string | null;
  rule: string | null;
  status: PlanStatus;
  status_reason: { code: string | null; reason: string | null } | null;
  /** 이 답을 언제 누가 계산했나(FIX-1025 E12) — 그 장에서 처음 열 때 계산해 둔 답(`ON_REQUEST` · 수동 예열 `PREMARKET_BATCH`, 계산 시각) 또는 러너 후보라 지금 계산(`RUNNER_LIVE`). 옛 서버는 null. */
  prepared: { basis: string; computed_at: string | null } | null;
  basis: {
    last_trade_date: string | null;
    last_close: string | null;
    coordinates: string | null;
    fresh: boolean | null;
    evaluated_at: string | null;
    /** 정합 6 — 수량이 누구 계좌의 것인지(늘 참조 계좌) + 러너 후보 여부 한 줄(서버 문장). 옛 서버면 null. */
    account: { code: string | null; runner_candidates: number | null; text: string | null; blank_reason: string | null } | null;
  } | null;
  package: { strategy_id: string | null; version: string | null; tranche_policy: string | null; plans_starter: boolean | null; ladder_version: string | null; plan_model: string | null; pinned_version: string | null; active_version: string | null } | null;
  summary: PlanLine[];
  now: {
    scenario_state: string | null;
    runner: {
      status: string | null;
      tracked: boolean | null;
      candidate_id: string | null;
      state: string | null;
      entry_state: string | null;
      family: string | null;
      family_eligible: boolean | null;
      family_blank_reason: string | null;
      candidate_blank_reason: string | null;
      /** 러너 열린 후보마다 전략 · 상태(서버 `now.runner.candidates` — 요약 문장에는 패키지 id 를 싣지 않아 화면이 이름을 단다). 옛 서버 · 러너 원천 없음 = null. */
      candidates: { strategy_id: string | null; state: string | null }[] | null;
    };
    grade: { grade: string | null; starter_grade: string | null; playbook_score: number | null; axes_hit: string[]; axes_missing: { axis: string; why: string | null }[]; source_tags: string[]; blank_reason: string | null };
  } | null;
  wait: { trigger: string | null; arm_price: string | null; chase_limit: string | null; distance_bp: number | null; zone: PlanZone | null; zone_blank_reason: string | null; conditions: PlanCondition[]; nearest_resistance: PlanZone | null; text: string | null } | null;
  evidence: { items: PlanEdgeItem[]; rule: string | null; last_swing_break: { type: string; direction: string; level: string; at: string | null } | null; text: string | null } | null;
  stop: { price: string | null; source: string | null; floor: string | null; width_bp_from_trigger: number | null; width_bp_from_limit: number | null; max_width_bp: number | null; formula: string | null; zone: PlanZone | null; text: string | null; blank_reason: string | null } | null;
  invalidation_model: PlanInvalidationModel | null;
  ladder: PlanLadder | null;
  reward: { target: string | null; take_profit: { rung: string; r: number | null; fraction: number | null; price: string | null }[]; rr_basis: string | null; rr_mult: number | null; text: string | null; blank_reason: string | null } | null;
  invalidation: { kind: string; spec: string; price: string | null; evaluated_by_runner: boolean; stage: string | null; text: string }[];
  expiry: { at: string | null; local: string | null; expired: boolean | null; text: string | null; blank_reason: string | null } | null;
  /** 러너 자신의 거부 규칙·사실만(러너가 이 이유로 진입하지 않음). */
  against: { code: string; text: string }[];
  /** 관측(판정 아님) — 데스크의 존·통계·구조, 일봉 신선도. 옛 서버면 빈 목록(그때는 against 에 섞여 온다). */
  observations: { code: string; text: string }[];
  chart: { lines: PlanChartLine[]; zones: PlanChartZone[] };
  gaps: { field: string; reason: string }[];
  /** 종목 패턴 시나리오(서버 `desk_pattern`, 정민님 2026-10-13) — 러너 후보 아님·표시 전용. 옛 서버면 null. */
  desk_pattern: DeskPattern | null;
}

/** 원인 — 코드·그 수(빠진 분·보유 봉 수…)·문장(서버 그대로). */
export interface DeskPatternCause {
  code: string;
  number: number | null;
  text: string;
}

/** 종목 패턴 시나리오의 한 셋업 쌍 — 값은 서버(러너와 같은 공장 `setup_scenario_v2_at`) 그대로. */
export interface DeskPatternScenario {
  setup: string;
  timing: string;
  fired: boolean | null;
  bucket: string | null;
  playbook: string | null;
  package: string | null;
  /** `SCENARIO` | `NO_SCENARIO`. */
  status: string;
  variant: string | null;
  entry: string | null;
  invalidation: string | null;
  hard_stop: string | null;
  target: string | null;
  x_source: string | null;
  stale_breakout: boolean | null;
  entry_unreachable: boolean | null;
  /** FIX-1025 H1: 주봉 손절 규칙(V2 사다리 패키지)의 주봉 ATR14 — 규칙 밖이거나 옛 서버면 null. */
  weekly_atr: number | null;
  /** 규칙 안인데 주봉 ATR 을 못 낸 이유(어떤 입력이 왜 없는지) — 커널은 거부하지 않고 기록만. */
  weekly_atr_blank_reason: string | null;
  cause: DeskPatternCause | null;
}

export interface DeskPattern {
  source: string;
  /** `SCENARIOS` | `NONE` | `RUNNER_FIRST`. */
  status: string;
  as_of: string | null;
  last_price: string | null;
  /** `LIVE` | `M1_CLOSE` | `D1_CLOSE` — 시나리오를 그린 기준가(셋업 판정은 완료 일봉 `as_of`). */
  last_price_basis: string | null;
  last_price_at_ns: number | null;
  /** 더 새로운 기준을 쓰지 못한 이유(서버 원인 코드 그대로). */
  last_price_skipped: DeskPatternCause[];
  scenarios: DeskPatternScenario[];
  causes: DeskPatternCause[];
  levels_cause: string | null;
  /** 레벨 입력 — `RUNNER_CONFLUENCE`(러너가 게시한 띠, `levels_bands` 개) 또는 `ABSENT`(원인 = `levels_cause`). 옛 서버 = null. */
  levels_input: string | null;
  levels_bands: number | null;
  status_reason: string | null;
  /** 맞는 쌍이 없을 때 가장 가까운 셋업(02 SB-69) — 옛 서버·쌍이 있으면 null. */
  nearest_setup: DeskNearestSetup | null;
  /** 구조가 서지 않은 셋업마다 검출기의 첫 실패 조건(고정 코드, 용어집 `setupAbsentCause`)과 읽은 수치(원문). */
  absent_setups: { setup: string; cause: string; detail: string }[];
}

/** 가장 가까운 셋업 — `NEAREST_MISS`(구조는 섰으나 판정 가드에 걸린 쌍 중 진입선에 가장 가까운 것) 또는 `NO_STRUCTURE`. */
export interface DeskNearestSetup {
  code: string;
  text: string;
  setup: string | null;
  timing: string | null;
  /** 걸린 가드 — `CLOSE_BELOW_X` · `LOW_AT_H` · `BEYOND_CHASE_CAP`. */
  missed: string | null;
  /** 종가 − 진입선(ATR 배수, 서버 반올림 소수 둘째). */
  distance_atr: number | null;
  entry: number | null;
  invalidation: number | null;
  hard_stop: number | null;
  close: number | null;
  /** 가드에 걸린 쌍의 수. */
  misses: number | null;
}

export type SymbolPlanEnvelope = Envelope<typeof SYMBOL_PLAN_SCHEMA, SymbolPlanData>;

const s = (o: Obj, k: string, p: string) => strOrNull(opt(o, k) ?? null, `${p}.${k}`);
const n = (o: Obj, k: string, p: string) => numOrNull(opt(o, k) ?? null, `${p}.${k}`);
const b = (o: Obj, k: string): boolean | null => {
  const v = opt(o, k);
  return typeof v === 'boolean' ? v : null;
};
const d = (o: Obj, k: string, p: string) => decimalOrNull(opt(o, k) ?? null, `${p}.${k}`);
const maybe = (value: unknown): Obj | null => (value !== null && typeof value === 'object' && !Array.isArray(value) ? (value as Obj) : null);
const strs = (value: unknown, path: string): string[] => (value === null || value === undefined ? [] : list(value, path, (v, p) => str(v, p)));

function deskCause(value: unknown, path: string): DeskPatternCause | null {
  const x = maybe(value);
  if (!x) return null;
  return { code: str(has(x, 'code', path), `${path}.code`), number: n(x, 'number', path), text: str(has(x, 'text', path), `${path}.text`) };
}

function deskPattern(value: unknown, path: string): DeskPattern | null {
  const x = maybe(value);
  if (!x) return null;
  const levels = maybe(opt(x, 'levels'));
  return {
    source: str(has(x, 'source', path), `${path}.source`),
    status: str(has(x, 'status', path), `${path}.status`),
    as_of: s(x, 'as_of', path),
    last_price: d(x, 'last_price', path),
    last_price_basis: s(x, 'last_price_basis', path),
    last_price_at_ns: n(x, 'last_price_at_ns', path),
    last_price_skipped: list(opt(x, 'last_price_skipped') ?? [], `${path}.last_price_skipped`, (v, p) => deskCause(v, p) as DeskPatternCause),
    scenarios: list(opt(x, 'scenarios') ?? [], `${path}.scenarios`, (v, p) => {
      const r = obj(v, p);
      return {
        setup: str(has(r, 'setup', p), `${p}.setup`),
        timing: str(has(r, 'timing', p), `${p}.timing`),
        fired: b(r, 'fired'),
        bucket: s(r, 'bucket', p),
        playbook: s(r, 'playbook', p),
        package: s(r, 'package', p),
        status: str(has(r, 'status', p), `${p}.status`),
        variant: s(r, 'variant', p),
        entry: d(r, 'entry', p),
        invalidation: d(r, 'invalidation', p),
        hard_stop: d(r, 'hard_stop', p),
        target: d(r, 'target', p),
        x_source: s(r, 'x_source', p),
        stale_breakout: b(r, 'stale_breakout'),
        entry_unreachable: b(r, 'entry_unreachable'),
        weekly_atr: n(r, 'weekly_atr', p),
        weekly_atr_blank_reason: s(r, 'weekly_atr_blank_reason', p),
        cause: deskCause(opt(r, 'cause'), `${p}.cause`),
      };
    }),
    causes: list(opt(x, 'causes') ?? [], `${path}.causes`, (v, p) => deskCause(v, p) as DeskPatternCause),
    levels_cause: levels ? s(levels, 'cause', `${path}.levels`) : null,
    levels_input: levels ? s(levels, 'input', `${path}.levels`) : null,
    levels_bands: levels ? n(levels, 'bands', `${path}.levels`) : null,
    status_reason: s(x, 'status_reason', path),
    nearest_setup: nearestSetup(opt(x, 'nearest_setup'), `${path}.nearest_setup`),
    absent_setups: list(opt(x, 'absent_setups') ?? [], `${path}.absent_setups`, (v, p) => {
      const r = obj(v, p);
      return { setup: str(has(r, 'setup', p), `${p}.setup`), cause: str(has(r, 'cause', p), `${p}.cause`), detail: str(has(r, 'detail', p), `${p}.detail`) };
    }),
  };
}

function nearestSetup(value: unknown, path: string): DeskNearestSetup | null {
  const x = maybe(value);
  if (!x) return null;
  return {
    code: str(has(x, 'code', path), `${path}.code`),
    text: str(has(x, 'text', path), `${path}.text`),
    setup: s(x, 'setup', path),
    timing: s(x, 'timing', path),
    missed: s(x, 'missed', path),
    distance_atr: n(x, 'distance_atr', path),
    entry: n(x, 'entry', path),
    invalidation: n(x, 'invalidation', path),
    hard_stop: n(x, 'hard_stop', path),
    close: n(x, 'close', path),
    misses: n(x, 'misses', path),
  };
}

function zone(value: unknown, path: string): PlanZone | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return { ...parseZone(o, path), structure_sources: strs(opt(o, 'structure_sources'), `${path}.structure_sources`) };
}

function estimate(value: unknown, path: string): PlanEstimate | null {
  const o = maybe(value);
  if (!o) return null;
  return { n: n(o, 'n', path), n_eff: n(o, 'n_eff', path), rate: n(o, 'rate', path), ci_lo: n(o, 'ci_lo', path), ci_hi: n(o, 'ci_hi', path), status: s(o, 'status', path) };
}

function rows(value: unknown, path: string): PlanRow[] {
  return list(value ?? [], path, (v, p) => {
    const o = obj(v, p);
    return {
      leg: oneOf(has(o, 'leg', p), `${p}.leg`, PLAN_LEGS),
      price: d(o, 'price', p),
      price_to: d(o, 'price_to', p),
      share: str(has(o, 'share', p), `${p}.share`),
      source: s(o, 'source', p),
      condition: str(has(o, 'condition', p), `${p}.condition`),
      risk_share: s(o, 'risk_share', p),
    };
  });
}

function xPlan(value: unknown, path: string): PlanXPlan | null {
  const o = maybe(value);
  if (!o) return null;
  return {
    basis: s(o, 'basis', path),
    planned_average: d(o, 'planned_average', path),
    risk_per_share: d(o, 'risk_per_share', path),
    x_line: d(o, 'x_line', path),
    hard_stop: d(o, 'hard_stop', path),
    tranches: n(o, 'tranches', path),
    rr: n(o, 'rr', path),
    rr_mult: n(o, 'rr_mult', path),
    notional_capped: b(o, 'notional_capped'),
    text: s(o, 'text', path),
  };
}

function invalidationModel(value: unknown, path: string): PlanInvalidationModel | null {
  const o = maybe(value);
  if (!o) return null;
  const c: Obj = maybe(opt(o, 'confirm')) ?? {};
  const w: Obj = maybe(opt(o, 'width')) ?? {};
  const cp = `${path}.confirm`;
  const wp = `${path}.width`;
  return {
    x: d(o, 'x', path),
    x_source: s(o, 'x_source', path),
    hard_stop: d(o, 'hard_stop', path),
    cushion: d(o, 'cushion', path),
    cushion_atr: n(o, 'cushion_atr', path),
    rule_spec: s(o, 'rule_spec', path),
    hard_stop_spec: s(o, 'hard_stop_spec', path),
    confirm: { tf: s(c, 'tf', cp), bars: n(c, 'bars', cp), buffer_bps: n(c, 'buffer_bps', cp), below: d(c, 'below', cp), status: s(c, 'status', cp), blank_reason: s(c, 'blank_reason', cp), text: s(c, 'text', cp) },
    exits: list(opt(o, 'exits') ?? [], `${path}.exits`, (v, p) => {
      const x = obj(v, p);
      return { code: str(has(x, 'code', p), `${p}.code`), when: str(has(x, 'when', p), `${p}.when`) };
    }),
    width: { basis: s(w, 'basis', wp), bp: n(w, 'bp', wp), cap_bp: n(w, 'cap_bp', wp), too_wide: b(w, 'too_wide') },
    text: s(o, 'text', path),
    blank_reason: s(o, 'blank_reason', path),
  };
}

function starter(value: unknown, path: string): PlanStarter | null {
  const o = maybe(value);
  if (!o) return null;
  return { eligible_now: b(o, 'eligible_now'), reason: s(o, 'reason', path), band_bp: n(o, 'band_bp', path), band_lo: d(o, 'band_lo', path), band_basis: s(o, 'band_basis', path) };
}

function refusal(value: unknown, path: string): { code: string; text: string } | null {
  const o = maybe(value);
  if (!o) return null;
  return { code: str(has(o, 'code', path), `${path}.code`), text: str(has(o, 'text', path), `${path}.text`) };
}

function ladder(value: unknown, path: string): PlanLadder | null {
  const o = maybe(value);
  if (!o) return null;
  const ia = maybe(opt(o, 'if_active'));
  const ip = `${path}.if_active`;
  const se = maybe(opt(o, 'single_entry'));
  const sp = `${path}.single_entry`;
  return {
    active: b(o, 'active') === true,
    version: s(o, 'version', path),
    tranche_policy: s(o, 'tranche_policy', path),
    rows: rows(opt(o, 'rows'), `${path}.rows`),
    starter: starter(opt(o, 'starter'), `${path}.starter`),
    refusal: refusal(opt(o, 'refusal'), `${path}.refusal`),
    if_active: ia
      ? {
          version: s(ia, 'version', ip),
          policy_name: s(ia, 'policy_name', ip),
          tranche_policy: s(ia, 'tranche_policy', ip),
          rows: rows(opt(ia, 'rows'), `${ip}.rows`),
          starter: starter(opt(ia, 'starter'), `${ip}.starter`),
          refusal: refusal(opt(ia, 'refusal'), `${ip}.refusal`),
          text: s(ia, 'text', ip),
        }
      : null,
    model: s(o, 'model', path),
    x_plan: xPlan(opt(o, 'x_plan'), `${path}.x_plan`),
    single_entry: se
      ? { price: d(se, 'price', sp), price_to: d(se, 'price_to', sp), share: str(has(se, 'share', sp), `${sp}.share`), text: str(has(se, 'text', sp), `${sp}.text`) }
      : null,
    share_rule: s(o, 'share_rule', path),
    text: s(o, 'text', path),
    blank_reason: s(o, 'blank_reason', path),
  };
}

export function parseSymbolPlanData(value: unknown, path: string): SymbolPlanData {
  const o = obj(value, path);
  const reason = maybe(opt(o, 'status_reason'));
  const basis = maybe(opt(o, 'basis'));
  const pkg = maybe(opt(o, 'package'));
  const now = maybe(opt(o, 'now'));
  const wait = maybe(opt(o, 'wait'));
  const ev = maybe(opt(o, 'evidence'));
  const stop = maybe(opt(o, 'stop'));
  const reward = maybe(opt(o, 'reward'));
  const expiry = maybe(opt(o, 'expiry'));
  const chart = obj(has(o, 'chart', path), `${path}.chart`);
  const np = `${path}.now`;
  const runner = now ? obj(has(now, 'runner', np), `${np}.runner`) : null;
  const grade = now ? obj(has(now, 'grade', np), `${np}.grade`) : null;
  const edge = ev ? maybe(opt(ev, 'edge')) : null;
  const structure = ev ? maybe(opt(ev, 'structure')) : null;
  const lastBreak = structure ? maybe(opt(structure, 'last_swing_break')) : null;
  const scen = now ? maybe(opt(now, 'scenario')) : null;
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    symbol: str(has(o, 'symbol', path), `${path}.symbol`),
    name: s(o, 'name', path),
    rule: s(o, 'rule', path),
    status: oneOf(has(o, 'status', path), `${path}.status`, PLAN_STATUSES),
    status_reason: reason ? { code: s(reason, 'code', path), reason: s(reason, 'reason', path) } : null,
    prepared: (() => {
      const pr = maybe(opt(o, 'prepared'));
      return pr ? { basis: str(has(pr, 'basis', `${path}.prepared`), `${path}.prepared.basis`), computed_at: s(pr, 'computed_at', `${path}.prepared`) } : null;
    })(),
    basis: basis
      ? {
          last_trade_date: s(basis, 'last_trade_date', path),
          last_close: d(basis, 'last_close', path),
          coordinates: s(basis, 'coordinates', path),
          fresh: b(basis, 'fresh'),
          evaluated_at: s(basis, 'evaluated_at', path),
          account: (() => {
            const a = maybe(opt(basis, 'account'));
            const ap = `${path}.basis.account`;
            return a ? { code: s(a, 'code', ap), runner_candidates: n(a, 'runner_candidates', ap), text: s(a, 'text', ap), blank_reason: s(a, 'blank_reason', ap) } : null;
          })(),
        }
      : null,
    package: pkg
      ? {
          strategy_id: s(pkg, 'strategy_id', path),
          version: s(pkg, 'version', path),
          tranche_policy: s(pkg, 'tranche_policy', path),
          plans_starter: b(pkg, 'plans_starter'),
          ladder_version: s(pkg, 'ladder_version', path),
          plan_model: s(pkg, 'plan_model', path),
          pinned_version: s(pkg, 'pinned_version', path),
          active_version: s(pkg, 'active_version', path),
        }
      : null,
    summary: list(has(o, 'summary', path), `${path}.summary`, (v, p) => {
      const x = obj(v, p);
      return { id: str(has(x, 'id', p), `${p}.id`), text: str(has(x, 'text', p), `${p}.text`) };
    }),
    now:
      now && runner && grade
        ? {
            scenario_state: scen ? s(scen, 'state', np) : null,
            runner: {
              status: s(runner, 'status', np),
              tracked: b(runner, 'tracked'),
              candidate_id: s(runner, 'candidate_id', np),
              state: s(runner, 'state', np),
              entry_state: s(runner, 'entry_state', np),
              family: s(runner, 'family', np),
              family_eligible: b(runner, 'family_eligible'),
              family_blank_reason: s(runner, 'family_blank_reason', np),
              candidate_blank_reason: s(runner, 'candidate_blank_reason', np),
              candidates: (() => {
                const v = opt(runner, 'candidates');
                const p = `${np}.runner.candidates`;
                return v === undefined || v === null
                  ? null
                  : list(v, p, (x, xp) => {
                      const c = obj(x, xp);
                      return { strategy_id: s(c, 'strategy_id', xp), state: s(c, 'state', xp) };
                    });
              })(),
            },
            grade: {
              grade: s(grade, 'grade', np),
              starter_grade: s(grade, 'starter_grade', np),
              playbook_score: n(grade, 'playbook_score', np),
              axes_hit: strs(opt(grade, 'axes_hit'), `${np}.grade.axes_hit`),
              axes_missing: list(opt(grade, 'axes_missing') ?? [], `${np}.grade.axes_missing`, (v, p) => {
                const x = obj(v, p);
                return { axis: str(has(x, 'axis', p), `${p}.axis`), why: s(x, 'why', p) };
              }),
              source_tags: strs(opt(grade, 'source_tags'), `${np}.grade.source_tags`),
              blank_reason: s(grade, 'blank_reason', np),
            },
          }
        : null,
    wait: wait
      ? {
          trigger: d(wait, 'trigger', path),
          arm_price: d(wait, 'arm_price', path),
          chase_limit: d(wait, 'chase_limit', path),
          distance_bp: n(wait, 'distance_bp', path),
          zone: zone(opt(wait, 'zone'), `${path}.wait.zone`),
          zone_blank_reason: s(wait, 'zone_blank_reason', path),
          conditions: list(opt(wait, 'conditions') ?? [], `${path}.wait.conditions`, (v, p) => {
            const x = obj(v, p);
            return { code: str(has(x, 'code', p), `${p}.code`), expression: s(x, 'expression', p), text: s(x, 'text', p), blank_reason: s(x, 'blank_reason', p) };
          }),
          nearest_resistance: zone(opt(wait, 'nearest_resistance'), `${path}.wait.nearest_resistance`),
          text: s(wait, 'text', path),
        }
      : null,
    evidence: ev
      ? {
          items: edge
            ? list(opt(edge, 'items') ?? [], `${path}.evidence.edge.items`, (v, p) => {
                const x = obj(v, p);
                return {
                  id: str(has(x, 'id', p), `${p}.id`),
                  label: s(x, 'label', p) ?? '',
                  meaning: s(x, 'meaning', p),
                  kind: s(x, 'kind', p),
                  side: s(x, 'side', p),
                  condition: s(x, 'condition', p),
                  self: estimate(opt(x, 'self'), `${p}.self`),
                  market: estimate(opt(x, 'market'), `${p}.market`),
                  self_blank_reason: s(x, 'self_blank_reason', p),
                  market_blank_reason: s(x, 'market_blank_reason', p),
                  text: str(has(x, 'text', p), `${p}.text`),
                };
              })
            : [],
          rule: edge ? s(edge, 'rule', path) : null,
          last_swing_break: lastBreak
            ? { type: str(has(lastBreak, 'type', path), `${path}.type`), direction: str(has(lastBreak, 'direction', path), `${path}.direction`), level: str(has(lastBreak, 'level', path), `${path}.level`), at: s(lastBreak, 'at', path) }
            : null,
          text: s(ev, 'text', path),
        }
      : null,
    stop: stop
      ? {
          price: d(stop, 'price', path),
          source: s(stop, 'source', path),
          floor: d(stop, 'floor', path),
          width_bp_from_trigger: n(stop, 'width_bp_from_trigger', path),
          width_bp_from_limit: n(stop, 'width_bp_from_limit', path),
          max_width_bp: n(stop, 'max_width_bp', path),
          formula: s(stop, 'formula', path),
          zone: zone(opt(stop, 'zone'), `${path}.stop.zone`),
          text: s(stop, 'text', path),
          blank_reason: s(stop, 'blank_reason', path),
        }
      : null,
    invalidation_model: invalidationModel(opt(o, 'invalidation_model'), `${path}.invalidation_model`),
    ladder: ladder(opt(o, 'ladder'), `${path}.ladder`),
    reward: reward
      ? {
          target: d(reward, 'target', path),
          take_profit: list(opt(reward, 'take_profit') ?? [], `${path}.reward.take_profit`, (v, p) => {
            const x = obj(v, p);
            return { rung: str(has(x, 'rung', p), `${p}.rung`), r: n(x, 'r', p), fraction: n(x, 'fraction', p), price: d(x, 'price', p) };
          }),
          rr_basis: s(reward, 'rr_basis', path),
          rr_mult: n(reward, 'rr_mult', path),
          text: s(reward, 'text', path),
          blank_reason: s(reward, 'blank_reason', path),
        }
      : null,
    invalidation: list(opt(o, 'invalidation') ?? [], `${path}.invalidation`, (v, p) => {
      const x = obj(v, p);
      return {
        kind: str(has(x, 'kind', p), `${p}.kind`),
        spec: str(has(x, 'spec', p), `${p}.spec`),
        price: d(x, 'price', p),
        evaluated_by_runner: b(x, 'evaluated_by_runner') === true,
        stage: s(x, 'stage', p),
        text: str(has(x, 'text', p), `${p}.text`),
      };
    }),
    expiry: expiry ? { at: s(expiry, 'at', path), local: s(expiry, 'local', path), expired: b(expiry, 'expired'), text: s(expiry, 'text', path), blank_reason: s(expiry, 'blank_reason', path) } : null,
    against: list(opt(o, 'against') ?? [], `${path}.against`, (v, p) => {
      const x = obj(v, p);
      return { code: str(has(x, 'code', p), `${p}.code`), text: str(has(x, 'text', p), `${p}.text`) };
    }),
    observations: list(opt(o, 'observations') ?? [], `${path}.observations`, (v, p) => {
      const x = obj(v, p);
      return { code: str(has(x, 'code', p), `${p}.code`), text: str(has(x, 'text', p), `${p}.text`) };
    }),
    chart: {
      lines: list(opt(chart, 'lines') ?? [], `${path}.chart.lines`, (v, p) => {
        const x = obj(v, p);
        return { key: str(has(x, 'key', p), `${p}.key`), role: str(has(x, 'role', p), `${p}.role`), price: str(has(x, 'price', p), `${p}.price`), label: str(has(x, 'label', p), `${p}.label`) };
      }),
      zones: list(opt(chart, 'zones') ?? [], `${path}.chart.zones`, (v, p) => {
        const x = obj(v, p);
        return {
          key: str(has(x, 'key', p), `${p}.key`),
          role: str(has(x, 'role', p), `${p}.role`),
          label: str(has(x, 'label', p), `${p}.label`),
          zone_id: s(x, 'zone_id', p),
          lo: str(has(x, 'lo', p), `${p}.lo`),
          hi: str(has(x, 'hi', p), `${p}.hi`),
          from: s(x, 'from', p),
        };
      }),
    },
    gaps: list(opt(o, 'gaps') ?? [], `${path}.gaps`, (v, p) => {
      const x = obj(v, p);
      return { field: str(has(x, 'field', p), `${p}.field`), reason: str(has(x, 'reason', p), `${p}.reason`) };
    }),
    desk_pattern: deskPattern(opt(o, 'desk_pattern'), `${path}.desk_pattern`),
  };
}

export function parseSymbolPlan(raw: unknown): SymbolPlanEnvelope {
  return parseEnvelope(raw, SYMBOL_PLAN_SCHEMA, parseSymbolPlanData);
}

export type { RequestError } from './http';

export function symbolPlanPath(m: 'KR' | 'US', symbol: string): string {
  return `/api/v1/instrument/plan?market=${m}&symbol=${encodeURIComponent(symbol)}`;
}

/** 계획 한 번(lake 일봉은 종합 전망과 같은 캐시 — 같은 세대면 수십 ms). */
export function fetchSymbolPlan(m: 'KR' | 'US', symbol: string): Promise<Result<SymbolPlanEnvelope>> {
  return requestJson(symbolPlanPath(m, symbol), { method: 'GET' }, parseSymbolPlan, { timeoutMs: HEAVY_REQUEST_TIMEOUT_MS });
}
