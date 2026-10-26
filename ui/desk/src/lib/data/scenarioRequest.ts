/**
 * plan/UI.md §17.1 시장 후보 · §19 종목분석의 요청형 조회 모델 두 가지(타입·런타임 가드)와 요청 주소.
 *
 * - `ui.scenario_request.v1` (`GET /api/v1/scenario?market=&instrument=`) — 러너 S04 규칙을 lake 완료 일봉으로 요청 때 계산한
 *   시나리오(분석용 — 봇 후보·주문·예약·러너 상태 변경 없음, `read_only`). 성립하지 않으면 `verdict` 가 어느 단계가 왜 거부했는지,
 *   `detectors` 가 마지막 일봉의 조건별 판정을 싣는다. 종목분석 화면도 같은 모델을 쓴다.
 * - `ui.setup_screen.v1` (`GET /api/v1/setups?market=&…`) — STR-31 §6 셋업 검색(가드는 `setups.ts`, 여기는 요청 종류와 주소만).
 *
 * 구 스캔 파일 한 행의 근거 모델(`ui.candidate_detail.v1`)은 ③(2026-10-14)에서 서버와 함께 없앴다 — 러너 후보의 상세는
 * `ui.runtime_candidate.v1`(§16, `runtime.ts`)이다.
 *
 * 값은 서버 그대로(가격은 러너 모델처럼 10진 문자열). 모르는 값은 null(0·빈 목록으로 바꾸지 않는다).
 */
import { parseSetupScreen, type SetupScreenEnvelope } from './setups';
import { parseRunnerRows, parseScreenerRows, type RunnerRowsEnvelope, type ScreenerRowsEnvelope } from './discover';
import { parseCalendarReading, type CalendarReadingEnvelope } from './briefing';
import {
  boolOrNull,
  fail,
  has,
  intOrNull,
  list,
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
} from './guard';
import type { DiscoverMarket } from './discover';
import { parseZoneList, type ZoneList } from './zones';

export const DETAIL_SCHEMA = {
  scenario: 'ui.scenario_request.v1',
} as const;

export type DetailRequest =
  | { kind: 'scenario'; market: DiscoverMarket; symbol: string }
  /** STR-31 §6 셋업 검색(`ui.setup_screen.v1`) — 거름 넷은 서버가 건다(null = 안 걸음). */
  | { kind: 'setups'; market: DiscoverMarket; setup: string | null; timing: string | null; archetype: string | null; bucket: string | null }
  /** FIX-1021 B8 달력 한 행의 발표 해석(`ui.calendar_reading.v1`) — 게시 목록이 행에서 뺀 값. */
  | { kind: 'calendarReading'; id: string }
  /** 종목 발굴 행(`ui.screener_rows.v1`) — 주제가 뺀 행을 그 빌드(`snapshot`)로 쪽마다 받는다(2026-10-26). */
  | { kind: 'screenerRows'; market: DiscoverMarket; snapshot: string }
  /** 러너 열린 후보 전부(`ui.runner_rows.v1`) — 주제 `ui.discover.v1` 은 최근 200건만이라 쪽마다 받는다(2026-10-26). */
  | { kind: 'runnerRows'; market: DiscoverMarket };

/** 요청 주소(쿼리 순서 고정 — 캐시 키로도 쓴다). */
export function detailPath(req: DetailRequest): string {
  if (req.kind === 'calendarReading') return `/api/v1/calendar/reading?${new URLSearchParams({ id: req.id })}`;
  if (req.kind === 'screenerRows') return `/api/v1/screener/rows?${new URLSearchParams({ market: req.market, snapshot: req.snapshot })}`;
  if (req.kind === 'runnerRows') return `/api/v1/discover/runner-rows?${new URLSearchParams({ market: req.market })}`;
  if (req.kind === 'setups') {
    const q = new URLSearchParams({ market: req.market });
    for (const key of ['setup', 'timing', 'archetype', 'bucket'] as const) {
      const v = req[key];
      if (v) q.set(key, v);
    }
    return `/api/v1/setups?${q}`;
  }
  return `/api/v1/scenario?${new URLSearchParams({ market: req.market, instrument: req.symbol })}`;
}

// ─────────────────────────────── 공통 ───────────────────────────────

function strList(value: unknown, path: string): string[] {
  return list(value, path, (v, p) => str(v, p));
}

/** 부호 있는 정수(bp 거리 — 트리거가 종가 아래면 음수) 또는 null. */
function signedIntOrNull(value: unknown, path: string): number | null {
  const n = numOrNull(value, path);
  if (n !== null && !Number.isInteger(n)) fail(path, '정수 또는 null', value);
  return n;
}

function strMap(value: unknown, path: string): Record<string, string | null> | null {
  if (value === null) return null;
  const o = obj(value, path);
  const out: Record<string, string | null> = {};
  for (const [k, v] of Object.entries(o)) out[k] = strOrNull(v, `${path}.${k}`);
  return out;
}

// ─────────────────────────────── ui.scenario_request.v1 ───────────────────────────────

export const SCENARIO_STATUSES = ['SCENARIO', 'NO_SCENARIO', 'NOT_READY'] as const;
export type ScenarioStatus = (typeof SCENARIO_STATUSES)[number];

export interface DetectorFacts {
  detector: string;
  evaluated: boolean;
  fired: boolean;
  reasons: string[];
  facts: Readonly<Record<string, string | number | boolean | null>> | null;
  blank_reason: string | null;
}

export interface Zone {
  lo: string;
  hi: string;
  center: string;
  strength: number | null;
  sources: string[];
  side: string;
}

export interface ScenarioRequest {
  market: DiscoverMarket;
  instrument: string;
  name: string | null;
  name_blank_reason: string | null;
  read_only: { analysis_only: boolean; bot_candidate: boolean; orders: boolean; reservations: boolean; runner_state_changed: boolean; note: string };
  runner: { tracked: boolean | null; tracked_blank_reason: string | null };
  status: ScenarioStatus;
  verdict: { code: string | null; reason: string | null };
  package: {
    strategy_id: string;
    version: string;
    runtime_state: string | null;
    active_revision: number | null;
    discovery_rule: string | null;
    scenario_factory: string | null;
  } | null;
  basis: {
    d1_count: number | null;
    w1_count: number | null;
    last_trade_date: string | null;
    last_close: string | null;
    last_price_basis: string | null;
    runner_last_price_basis: string | null;
    evaluated_at: string | null;
  } | null;
  detection: {
    detector: string;
    breakout_level: string;
    base_low: string | null;
    detected_at: string | null;
    detected_date: string | null;
    age_trading_days: number | null;
    live_window_trading_days: number | null;
  } | null;
  detectors: DetectorFacts[];
  scenario: {
    /** `RUNNER_SCENARIO`(러너가 만든 시나리오, G-01 eeb14c02) · 그 밖 = 요청 때 S04 규칙으로 계산한 분석용. */
    kind: string;
    /** 러너 시나리오만 — 그 후보의 패키지·셋업 범위(`D1_SETUP_<셋업>_<T>`). 옛 서버·분석용이면 null. */
    strategy_id: string | null;
    strategy_version: string | null;
    structural_scope: string | null;
    wait_label: string | null;
    entry: string;
    entry_distance_bp: number | null;
    stop: string | null;
    floor: string | null;
    floor_source: string | null;
    support_zone_sources: string[];
    atr_floor_widened: boolean | null;
    target: string | null;
    target_rule: string | null;
    take_profit: { tp1: string | null; tp2: string | null; basis: string | null };
    risk_per_share: string | null;
    stop_width_bp: number | null;
    atr_14: string | null;
    expiry_at: string | null;
    expiry_basis: string | null;
    expired: boolean | null;
    state: string | null;
  } | null;
  gates: { gate: string; passed: boolean | null; measured_bp: number | null; limit_bp: number | null; rule: string }[];
  levels: {
    key: Record<string, string | null> | null;
    atr_14: string | null;
    zones_above: Zone[];
    zones_below: Zone[];
    zones_at: Zone[];
    /** 지지·저항 존 목록(STR-24, 차트와 같은 모양) — 옛 서버면 null. */
    zones: ZoneList | null;
    blank_reason: string | null;
  } | null;
  entry_rules: {
    can_arm: string;
    can_trigger: string;
    invalidate: string | null;
    trigger_tf: string;
    primary_tf: string;
    eligible_families: string[];
    invalidation: { kind: string; spec: string }[];
  } | null;
  exits: Readonly<Record<string, string | number | null>> | null;
  sizing: Readonly<Record<string, string | number | null>> | null;
  gaps: { field: string; reason: string }[];
}

export type ScenarioRequestEnvelope = Envelope<typeof DETAIL_SCHEMA.scenario, ScenarioRequest>;

function flatRecord(value: unknown, path: string): Readonly<Record<string, string | number | boolean | null>> | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const out: Record<string, string | number | boolean | null> = {};
  for (const [k, v] of Object.entries(o)) {
    if (v === null || typeof v === 'string' || typeof v === 'number' || typeof v === 'boolean') out[k] = v;
  }
  return out;
}

function parseZone(value: unknown, path: string): Zone {
  const o = obj(value, path);
  return {
    lo: str(has(o, 'lo', path), `${path}.lo`),
    hi: str(has(o, 'hi', path), `${path}.hi`),
    center: str(has(o, 'center', path), `${path}.center`),
    strength: numOrNull(has(o, 'strength', path), `${path}.strength`),
    sources: strList(has(o, 'sources', path), `${path}.sources`),
    side: str(has(o, 'side', path), `${path}.side`),
  };
}

export function parseScenarioRequest(value: unknown, path: string): ScenarioRequest {
  const o = obj(value, path);
  const ro = obj(has(o, 'read_only', path), `${path}.read_only`);
  const runner = obj(has(o, 'runner', path), `${path}.runner`);
  const verdict = obj(has(o, 'verdict', path), `${path}.verdict`);
  const flat = (k: string) => flatRecord(opt(o, k) ?? null, `${path}.${k}`);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    instrument: str(has(o, 'instrument', path), `${path}.instrument`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    name_blank_reason: strOrNull(has(o, 'name_blank_reason', path), `${path}.name_blank_reason`),
    read_only: {
      analysis_only: has(ro, 'analysis_only', `${path}.read_only`) === true,
      bot_candidate: has(ro, 'bot_candidate', `${path}.read_only`) === true,
      orders: has(ro, 'orders', `${path}.read_only`) === true,
      reservations: has(ro, 'reservations', `${path}.read_only`) === true,
      runner_state_changed: has(ro, 'runner_state_changed', `${path}.read_only`) === true,
      note: str(has(ro, 'note', `${path}.read_only`), `${path}.read_only.note`),
    },
    runner: {
      tracked: boolOrNull(has(runner, 'tracked', `${path}.runner`), `${path}.runner.tracked`),
      tracked_blank_reason: strOrNull(has(runner, 'tracked_blank_reason', `${path}.runner`), `${path}.runner.tracked_blank_reason`),
    },
    status: oneOf(has(o, 'status', path), `${path}.status`, SCENARIO_STATUSES),
    verdict: {
      code: strOrNull(has(verdict, 'code', `${path}.verdict`), `${path}.verdict.code`),
      reason: strOrNull(has(verdict, 'reason', `${path}.verdict`), `${path}.verdict.reason`),
    },
    package: nullableObj(opt(o, 'package') ?? null, `${path}.package`, (p, pp) => ({
      strategy_id: str(has(p, 'strategy_id', pp), `${pp}.strategy_id`),
      version: str(has(p, 'version', pp), `${pp}.version`),
      runtime_state: strOrNull(has(p, 'runtime_state', pp), `${pp}.runtime_state`),
      active_revision: intOrNull(has(p, 'active_revision', pp), `${pp}.active_revision`),
      discovery_rule: strOrNull(has(p, 'discovery_rule', pp), `${pp}.discovery_rule`),
      scenario_factory: strOrNull(has(p, 'scenario_factory', pp), `${pp}.scenario_factory`),
    })),
    basis: nullableObj(opt(o, 'basis') ?? null, `${path}.basis`, (b, bp) => ({
      d1_count: intOrNull(has(b, 'd1_count', bp), `${bp}.d1_count`),
      w1_count: intOrNull(has(b, 'w1_count', bp), `${bp}.w1_count`),
      last_trade_date: strOrNull(has(b, 'last_trade_date', bp), `${bp}.last_trade_date`),
      last_close: strOrNull(has(b, 'last_close', bp), `${bp}.last_close`),
      last_price_basis: strOrNull(has(b, 'last_price_basis', bp), `${bp}.last_price_basis`),
      runner_last_price_basis: strOrNull(has(b, 'runner_last_price_basis', bp), `${bp}.runner_last_price_basis`),
      evaluated_at: timeOrNull(has(b, 'evaluated_at', bp), `${bp}.evaluated_at`),
    })),
    detection: nullableObj(opt(o, 'detection') ?? null, `${path}.detection`, (d, dp) => ({
      detector: str(has(d, 'detector', dp), `${dp}.detector`),
      breakout_level: str(has(d, 'breakout_level', dp), `${dp}.breakout_level`),
      base_low: strOrNull(has(d, 'base_low', dp), `${dp}.base_low`),
      detected_at: timeOrNull(has(d, 'detected_at', dp), `${dp}.detected_at`),
      detected_date: strOrNull(has(d, 'detected_date', dp), `${dp}.detected_date`),
      age_trading_days: intOrNull(has(d, 'age_trading_days', dp), `${dp}.age_trading_days`),
      live_window_trading_days: intOrNull(has(d, 'live_window_trading_days', dp), `${dp}.live_window_trading_days`),
    })),
    detectors: list(opt(o, 'detectors') ?? [], `${path}.detectors`, (x, xp) => {
      const xo = obj(x, xp);
      return {
        detector: str(has(xo, 'detector', xp), `${xp}.detector`),
        evaluated: has(xo, 'evaluated', xp) === true,
        fired: has(xo, 'fired', xp) === true,
        reasons: strList(has(xo, 'reasons', xp), `${xp}.reasons`),
        facts: flatRecord(has(xo, 'facts', xp), `${xp}.facts`),
        blank_reason: strOrNull(has(xo, 'blank_reason', xp), `${xp}.blank_reason`),
      };
    }),
    scenario: nullableObj(opt(o, 'scenario') ?? null, `${path}.scenario`, (s, sp) => {
      const tp = obj(has(s, 'take_profit', sp), `${sp}.take_profit`);
      return {
        kind: str(has(s, 'kind', sp), `${sp}.kind`),
        strategy_id: strOrNull(opt(s, 'strategy_id'), `${sp}.strategy_id`),
        strategy_version: strOrNull(opt(s, 'strategy_version'), `${sp}.strategy_version`),
        structural_scope: strOrNull(opt(s, 'structural_scope'), `${sp}.structural_scope`),
        wait_label: strOrNull(has(s, 'wait_label', sp), `${sp}.wait_label`),
        entry: str(has(s, 'entry', sp), `${sp}.entry`),
        entry_distance_bp: signedIntOrNull(has(s, 'entry_distance_bp', sp), `${sp}.entry_distance_bp`),
        stop: strOrNull(has(s, 'stop', sp), `${sp}.stop`),
        floor: strOrNull(has(s, 'floor', sp), `${sp}.floor`),
        floor_source: strOrNull(has(s, 'floor_source', sp), `${sp}.floor_source`),
        support_zone_sources: strList(has(s, 'support_zone_sources', sp), `${sp}.support_zone_sources`),
        atr_floor_widened: boolOrNull(has(s, 'atr_floor_widened', sp), `${sp}.atr_floor_widened`),
        target: strOrNull(has(s, 'target', sp), `${sp}.target`),
        target_rule: strOrNull(has(s, 'target_rule', sp), `${sp}.target_rule`),
        take_profit: {
          tp1: strOrNull(has(tp, 'tp1', `${sp}.take_profit`), `${sp}.take_profit.tp1`),
          tp2: strOrNull(has(tp, 'tp2', `${sp}.take_profit`), `${sp}.take_profit.tp2`),
          basis: strOrNull(has(tp, 'basis', `${sp}.take_profit`), `${sp}.take_profit.basis`),
        },
        risk_per_share: strOrNull(has(s, 'risk_per_share', sp), `${sp}.risk_per_share`),
        stop_width_bp: signedIntOrNull(has(s, 'stop_width_bp', sp), `${sp}.stop_width_bp`),
        atr_14: strOrNull(has(s, 'atr_14', sp), `${sp}.atr_14`),
        expiry_at: timeOrNull(has(s, 'expiry_at', sp), `${sp}.expiry_at`),
        expiry_basis: strOrNull(has(s, 'expiry_basis', sp), `${sp}.expiry_basis`),
        expired: boolOrNull(has(s, 'expired', sp), `${sp}.expired`),
        state: strOrNull(has(s, 'state', sp), `${sp}.state`),
      };
    }),
    gates: list(opt(o, 'gates') ?? [], `${path}.gates`, (g, gp) => {
      const go = obj(g, gp);
      return {
        gate: str(has(go, 'gate', gp), `${gp}.gate`),
        passed: boolOrNull(has(go, 'passed', gp), `${gp}.passed`),
        measured_bp: signedIntOrNull(has(go, 'measured_bp', gp), `${gp}.measured_bp`),
        limit_bp: intOrNull(has(go, 'limit_bp', gp), `${gp}.limit_bp`),
        rule: str(has(go, 'rule', gp), `${gp}.rule`),
      };
    }),
    levels: nullableObj(opt(o, 'levels') ?? null, `${path}.levels`, (l, lp) => ({
      key: strMap(has(l, 'key', lp), `${lp}.key`),
      atr_14: strOrNull(opt(l, 'atr_14') ?? null, `${lp}.atr_14`),
      zones_above: list(has(l, 'zones_above', lp), `${lp}.zones_above`, parseZone),
      zones_below: list(has(l, 'zones_below', lp), `${lp}.zones_below`, parseZone),
      zones_at: list(has(l, 'zones_at', lp), `${lp}.zones_at`, parseZone),
      zones: parseZoneList(opt(l, 'zones'), `${lp}.zones`),
      blank_reason: strOrNull(has(l, 'blank_reason', lp), `${lp}.blank_reason`),
    })),
    entry_rules: nullableObj(opt(o, 'entry_rules') ?? null, `${path}.entry_rules`, (e, ep) => ({
      can_arm: str(has(e, 'can_arm', ep), `${ep}.can_arm`),
      can_trigger: str(has(e, 'can_trigger', ep), `${ep}.can_trigger`),
      invalidate: strOrNull(has(e, 'invalidate', ep), `${ep}.invalidate`),
      trigger_tf: str(has(e, 'trigger_tf', ep), `${ep}.trigger_tf`),
      primary_tf: str(has(e, 'primary_tf', ep), `${ep}.primary_tf`),
      eligible_families: strList(has(e, 'eligible_families', ep), `${ep}.eligible_families`),
      invalidation: list(has(e, 'invalidation', ep), `${ep}.invalidation`, (x, xp) => {
        const xo = obj(x, xp);
        return { kind: str(has(xo, 'kind', xp), `${xp}.kind`), spec: str(has(xo, 'spec', xp), `${xp}.spec`) };
      }),
    })),
    exits: flat('exits') as ScenarioRequest['exits'],
    sizing: flat('sizing') as ScenarioRequest['sizing'],
    gaps: list(opt(o, 'gaps') ?? [], `${path}.gaps`, (g, gp) => {
      const go = obj(g, gp);
      return { field: str(has(go, 'field', gp), `${gp}.field`), reason: str(has(go, 'reason', gp), `${gp}.reason`) };
    }),
  };
}

export function parseScenarioRequestEnvelope(raw: unknown): ScenarioRequestEnvelope {
  return parseEnvelope(raw, DETAIL_SCHEMA.scenario, parseScenarioRequest);
}

export type DetailEnvelope = ScenarioRequestEnvelope | SetupScreenEnvelope | CalendarReadingEnvelope | ScreenerRowsEnvelope | RunnerRowsEnvelope;

export function parseDetail(kind: DetailRequest['kind'], raw: unknown): DetailEnvelope {
  if (kind === 'calendarReading') return parseCalendarReading(raw);
  if (kind === 'screenerRows') return parseScreenerRows(raw);
  if (kind === 'runnerRows') return parseRunnerRows(raw);
  return kind === 'setups' ? parseSetupScreen(raw) : parseScenarioRequestEnvelope(raw);
}
