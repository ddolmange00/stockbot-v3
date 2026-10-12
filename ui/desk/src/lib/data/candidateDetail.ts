/**
 * plan/UI.md §17.1 — 시장 후보 정보 카드의 두 요청형 조회 모델(타입·런타임 가드).
 *
 * - `ui.candidate_detail.v1` (`GET /api/v1/discover/candidate?market=&symbol=`) — 목록이 가리키는 스캔 파일의 그 행 근거 전부:
 *   왜 후보인가(스캔 전략·후보 유형·등급 근거·점수 3축·플레이북 점수 축·발화 신호·검색식 탈락)·플레이북별 레벨·진입 대기 라벨이
 *   기다리는 레벨(`levels.emphasis`, 서버가 정함)·시나리오 정합(스캔 때 플레이북별 진입·손절·확인·무효화). 원천 LEGACY_IMPORT.
 * - `ui.scenario_request.v1` (`GET /api/v1/scenario?market=&instrument=`) — 러너 S04 규칙을 lake 완료 일봉으로 요청 때 계산한
 *   시나리오(분석용 — 봇 후보·주문·예약·러너 상태 변경 없음, `read_only`). 성립하지 않으면 `verdict` 가 어느 단계가 왜 거부했는지,
 *   `detectors` 가 마지막 일봉의 조건별 판정을 싣는다. 종목분석 화면도 같은 모델을 쓴다.
 *
 * 값은 서버 그대로(가격은 러너 모델처럼 10진 문자열, 스캔 수치는 JSON 숫자). 모르는 값은 null(0·빈 목록으로 바꾸지 않는다).
 */
import { parseSetupScreen, type SetupScreenEnvelope } from './setups';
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
  type Obj,
} from './guard';
import type { DiscoverMarket } from './discover';
import { parseZoneList, type ZoneList } from './zones';

export const DETAIL_SCHEMA = {
  candidate: 'ui.candidate_detail.v1',
  scenario: 'ui.scenario_request.v1',
} as const;

export type DetailRequest =
  | { kind: 'candidate'; market: DiscoverMarket; symbol: string }
  | { kind: 'scenario'; market: DiscoverMarket; symbol: string }
  /** STR-31 §6 셋업 검색(`ui.setup_screen.v1`) — 거름 넷은 서버가 건다(null = 안 걸음). */
  | { kind: 'setups'; market: DiscoverMarket; setup: string | null; timing: string | null; archetype: string | null; bucket: string | null };

/** 요청 주소(쿼리 순서 고정 — 캐시 키로도 쓴다). */
export function detailPath(req: DetailRequest): string {
  if (req.kind === 'candidate') return `/api/v1/discover/candidate?${new URLSearchParams({ market: req.market, symbol: req.symbol })}`;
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

/** 숫자만 담은 사전(서버가 숫자 아닌 값을 걸러 보냄) — null 이면 null. */
function numberMap(value: unknown, path: string): Record<string, number> | null {
  if (value === null) return null;
  const o = obj(value, path);
  const out: Record<string, number> = {};
  for (const [k, v] of Object.entries(o)) {
    const n = numOrNull(v, `${path}.${k}`);
    if (n !== null) out[k] = n;
  }
  return out;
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

// ─────────────────────────────── ui.candidate_detail.v1 ───────────────────────────────

export interface ScoreAxis {
  axis: string | null;
  weight: number | null;
  score: number | null;
  state: string | null;
}

export interface MatchDetail {
  playbook: string | null;
  strategy_id: string | null;
  template_id: string | null;
  status: string | null;
  entry: number | null;
  stop: number | null;
  target: number | null;
  rr: number | null;
  basis: string | null;
  stop_floor_source: string | null;
  confirmation: string[];
  invalidation: string[];
  timeout: string | null;
  valid_until: string | null;
  rejection_reason: string | null;
  rejection_evidence: string[];
}

export interface Emphasis {
  entry_strategy: string | null;
  role: 'RESISTANCE' | 'SUPPORT' | null;
  playbook: string | null;
  price: number | null;
  basis: 'PLAYBOOK_LEVELS' | 'KEY_LEVELS' | null;
  distance_from_reference_pct: number | null;
  blank_reason: string | null;
}

export interface CandidateDetail {
  market: DiscoverMarket;
  symbol: string;
  name: string | null;
  name_blank_reason: string | null;
  found: boolean;
  blank_reason: string | null;
  scan: {
    file: string | null;
    scan_mode: string | null;
    trading_date: string | null;
    created_at: string | null;
    expires_at: string | null;
    expired: boolean | null;
    scan_run_id: string | null;
  } | null;
  why: {
    rank: number | null;
    display_rank: number | null;
    origin: string | null;
    candidate_types: string[];
    scan_strategy: string | null;
    scan_strategies: string[];
    allowed_playbooks: string[];
    entry_strategy: string | null;
    style: string | null;
    thesis_type: string | null;
    expected_path: string | null;
    thesis_state: string | null;
    thesis_days_tracked: number | null;
    sector: string | null;
    grade: {
      grade: string | null;
      axes_hit: string[];
      axes_missing: string[];
      basis: string | null;
      rule_version: string | null;
      measurement: { metric: string | null; horizon_days: number | null; observation_unit: string | null; min_observations: number | null; min_abs_t: number | null } | null;
    } | null;
    scores: { context: number | null; swing: number | null; intraday: number | null };
    playbook_score: { playbook: string | null; score: number | null; axes: ScoreAxis[] } | null;
    family_scores: Record<string, number> | null;
    signals: {
      detected: string[];
      screener_misses: { screener: string; gate: string }[];
      not_evaluated: { code: string; reason: string | null }[];
      evaluated_false_count: number;
      stamps: string[];
      engines: { engine: string | null; family: string | null; pctile: number | null; raw: number | null }[];
    };
    approach: { rvol: number | null; nearest_level_dist_atr: number | null; route: string | null };
    supply: { data_date: string | null; foreign_net_buy: number | null; institution_net_buy: number | null; source_unit: string | null } | null;
    capture: { price: number | null; volume: number | null; atr: number | null; market_cap: number | null; market_cap_currency: string | null; as_of: string | null };
    activation_required: string[];
    risk_flags: string[];
    missing_capabilities: string[];
  } | null;
  levels: {
    key: Record<string, number> | null;
    playbook_levels: Record<string, Record<string, number>>;
    do_not_chase_above: number | null;
    emphasis: Emphasis;
  } | null;
  scenario_match: {
    evaluated_playbooks: string[];
    outcomes: MatchDetail[];
    gap_reason: string | null;
    template_id: string | null;
    invalidation: string[];
  } | null;
  gaps: { field: string; reason: string }[];
}

export type CandidateDetailEnvelope = Envelope<typeof DETAIL_SCHEMA.candidate, CandidateDetail>;

function looseTime(value: unknown, path: string): string | null {
  // 스캔 파일의 시각은 생산자 원문(+00:00 표기) — 문자열이면 그대로 둔다(화면이 시각 함수로 읽는다).
  if (value === null || value === undefined) return null;
  return str(value, path);
}

function parseMatch(value: unknown, path: string): MatchDetail {
  const o = obj(value, path);
  return {
    playbook: strOrNull(has(o, 'playbook', path), `${path}.playbook`),
    strategy_id: strOrNull(has(o, 'strategy_id', path), `${path}.strategy_id`),
    template_id: strOrNull(has(o, 'template_id', path), `${path}.template_id`),
    status: strOrNull(has(o, 'status', path), `${path}.status`),
    entry: numOrNull(has(o, 'entry', path), `${path}.entry`),
    stop: numOrNull(has(o, 'stop', path), `${path}.stop`),
    target: numOrNull(has(o, 'target', path), `${path}.target`),
    rr: numOrNull(has(o, 'rr', path), `${path}.rr`),
    basis: strOrNull(has(o, 'basis', path), `${path}.basis`),
    stop_floor_source: strOrNull(has(o, 'stop_floor_source', path), `${path}.stop_floor_source`),
    confirmation: strList(has(o, 'confirmation', path), `${path}.confirmation`),
    invalidation: strList(has(o, 'invalidation', path), `${path}.invalidation`),
    timeout: strOrNull(has(o, 'timeout', path), `${path}.timeout`),
    valid_until: looseTime(has(o, 'valid_until', path), `${path}.valid_until`),
    rejection_reason: strOrNull(has(o, 'rejection_reason', path), `${path}.rejection_reason`),
    rejection_evidence: strList(has(o, 'rejection_evidence', path), `${path}.rejection_evidence`),
  };
}

function parseWhy(w: Obj, p: string): NonNullable<CandidateDetail['why']> {
  const scores = obj(has(w, 'scores', p), `${p}.scores`);
  const signals = obj(has(w, 'signals', p), `${p}.signals`);
  const approach = obj(has(w, 'approach', p), `${p}.approach`);
  const capture = obj(has(w, 'capture', p), `${p}.capture`);
  return {
    rank: intOrNull(has(w, 'rank', p), `${p}.rank`),
    display_rank: intOrNull(has(w, 'display_rank', p), `${p}.display_rank`),
    origin: strOrNull(has(w, 'origin', p), `${p}.origin`),
    candidate_types: strList(has(w, 'candidate_types', p), `${p}.candidate_types`),
    scan_strategy: strOrNull(has(w, 'scan_strategy', p), `${p}.scan_strategy`),
    scan_strategies: strList(has(w, 'scan_strategies', p), `${p}.scan_strategies`),
    allowed_playbooks: strList(has(w, 'allowed_playbooks', p), `${p}.allowed_playbooks`),
    entry_strategy: strOrNull(has(w, 'entry_strategy', p), `${p}.entry_strategy`),
    style: strOrNull(has(w, 'style', p), `${p}.style`),
    thesis_type: strOrNull(has(w, 'thesis_type', p), `${p}.thesis_type`),
    expected_path: strOrNull(has(w, 'expected_path', p), `${p}.expected_path`),
    thesis_state: strOrNull(has(w, 'thesis_state', p), `${p}.thesis_state`),
    thesis_days_tracked: intOrNull(has(w, 'thesis_days_tracked', p), `${p}.thesis_days_tracked`),
    sector: strOrNull(has(w, 'sector', p), `${p}.sector`),
    grade: nullableObj(has(w, 'grade', p), `${p}.grade`, (g, gp) => ({
      grade: strOrNull(has(g, 'grade', gp), `${gp}.grade`),
      axes_hit: strList(has(g, 'axes_hit', gp), `${gp}.axes_hit`),
      axes_missing: strList(has(g, 'axes_missing', gp), `${gp}.axes_missing`),
      basis: strOrNull(has(g, 'basis', gp), `${gp}.basis`),
      rule_version: strOrNull(has(g, 'rule_version', gp), `${gp}.rule_version`),
      measurement: nullableObj(has(g, 'measurement', gp), `${gp}.measurement`, (m, mp) => ({
        metric: strOrNull(has(m, 'metric', mp), `${mp}.metric`),
        horizon_days: intOrNull(has(m, 'horizon_days', mp), `${mp}.horizon_days`),
        observation_unit: strOrNull(has(m, 'observation_unit', mp), `${mp}.observation_unit`),
        min_observations: intOrNull(has(m, 'min_observations', mp), `${mp}.min_observations`),
        min_abs_t: numOrNull(has(m, 'min_abs_t', mp), `${mp}.min_abs_t`),
      })),
    })),
    scores: {
      context: numOrNull(has(scores, 'context', `${p}.scores`), `${p}.scores.context`),
      swing: numOrNull(has(scores, 'swing', `${p}.scores`), `${p}.scores.swing`),
      intraday: numOrNull(has(scores, 'intraday', `${p}.scores`), `${p}.scores.intraday`),
    },
    playbook_score: nullableObj(has(w, 'playbook_score', p), `${p}.playbook_score`, (b, bp) => ({
      playbook: strOrNull(has(b, 'playbook', bp), `${bp}.playbook`),
      score: numOrNull(has(b, 'score', bp), `${bp}.score`),
      axes: list(has(b, 'axes', bp), `${bp}.axes`, (a, ap) => {
        const ao = obj(a, ap);
        return {
          axis: strOrNull(has(ao, 'axis', ap), `${ap}.axis`),
          weight: numOrNull(has(ao, 'weight', ap), `${ap}.weight`),
          score: numOrNull(has(ao, 'score', ap), `${ap}.score`),
          state: strOrNull(has(ao, 'state', ap), `${ap}.state`),
        };
      }),
    })),
    family_scores: numberMap(has(w, 'family_scores', p), `${p}.family_scores`),
    signals: {
      detected: strList(has(signals, 'detected', `${p}.signals`), `${p}.signals.detected`),
      screener_misses: list(has(signals, 'screener_misses', `${p}.signals`), `${p}.signals.screener_misses`, (x, xp) => {
        const xo = obj(x, xp);
        return { screener: str(has(xo, 'screener', xp), `${xp}.screener`), gate: str(has(xo, 'gate', xp), `${xp}.gate`) };
      }),
      not_evaluated: list(has(signals, 'not_evaluated', `${p}.signals`), `${p}.signals.not_evaluated`, (x, xp) => {
        const xo = obj(x, xp);
        return { code: str(has(xo, 'code', xp), `${xp}.code`), reason: strOrNull(has(xo, 'reason', xp), `${xp}.reason`) };
      }),
      evaluated_false_count: intOrNull(has(signals, 'evaluated_false_count', `${p}.signals`), `${p}.signals.evaluated_false_count`) ?? 0,
      stamps: strList(has(signals, 'stamps', `${p}.signals`), `${p}.signals.stamps`),
      engines: list(has(signals, 'engines', `${p}.signals`), `${p}.signals.engines`, (x, xp) => {
        const xo = obj(x, xp);
        return {
          engine: strOrNull(has(xo, 'engine', xp), `${xp}.engine`),
          family: strOrNull(has(xo, 'family', xp), `${xp}.family`),
          pctile: numOrNull(has(xo, 'pctile', xp), `${xp}.pctile`),
          raw: numOrNull(has(xo, 'raw', xp), `${xp}.raw`),
        };
      }),
    },
    approach: {
      rvol: numOrNull(has(approach, 'rvol', `${p}.approach`), `${p}.approach.rvol`),
      nearest_level_dist_atr: numOrNull(has(approach, 'nearest_level_dist_atr', `${p}.approach`), `${p}.approach.nearest_level_dist_atr`),
      route: strOrNull(has(approach, 'route', `${p}.approach`), `${p}.approach.route`),
    },
    supply: nullableObj(has(w, 'supply', p), `${p}.supply`, (s, sp) => ({
      data_date: strOrNull(has(s, 'data_date', sp), `${sp}.data_date`),
      foreign_net_buy: numOrNull(has(s, 'foreign_net_buy', sp), `${sp}.foreign_net_buy`),
      institution_net_buy: numOrNull(has(s, 'institution_net_buy', sp), `${sp}.institution_net_buy`),
      source_unit: strOrNull(has(s, 'source_unit', sp), `${sp}.source_unit`),
    })),
    capture: {
      price: numOrNull(has(capture, 'price', `${p}.capture`), `${p}.capture.price`),
      volume: numOrNull(has(capture, 'volume', `${p}.capture`), `${p}.capture.volume`),
      atr: numOrNull(has(capture, 'atr', `${p}.capture`), `${p}.capture.atr`),
      market_cap: numOrNull(has(capture, 'market_cap', `${p}.capture`), `${p}.capture.market_cap`),
      market_cap_currency: strOrNull(has(capture, 'market_cap_currency', `${p}.capture`), `${p}.capture.market_cap_currency`),
      as_of: looseTime(has(capture, 'as_of', `${p}.capture`), `${p}.capture.as_of`),
    },
    activation_required: strList(has(w, 'activation_required', p), `${p}.activation_required`),
    risk_flags: strList(has(w, 'risk_flags', p), `${p}.risk_flags`),
    missing_capabilities: strList(has(w, 'missing_capabilities', p), `${p}.missing_capabilities`),
  };
}

function parseCandidateDetail(value: unknown, path: string): CandidateDetail {
  const o = obj(value, path);
  const found = has(o, 'found', path) === true;
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    symbol: str(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    name_blank_reason: strOrNull(has(o, 'name_blank_reason', path), `${path}.name_blank_reason`),
    found,
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    scan: nullableObj(has(o, 'scan', path), `${path}.scan`, (s, sp) => ({
      file: strOrNull(has(s, 'file', sp), `${sp}.file`),
      scan_mode: strOrNull(has(s, 'scan_mode', sp), `${sp}.scan_mode`),
      trading_date: strOrNull(has(s, 'trading_date', sp), `${sp}.trading_date`),
      created_at: looseTime(has(s, 'created_at', sp), `${sp}.created_at`),
      expires_at: looseTime(has(s, 'expires_at', sp), `${sp}.expires_at`),
      expired: boolOrNull(has(s, 'expired', sp), `${sp}.expired`),
      scan_run_id: strOrNull(has(s, 'scan_run_id', sp), `${sp}.scan_run_id`),
    })),
    why: found ? parseWhy(obj(has(o, 'why', path), `${path}.why`), `${path}.why`) : null,
    levels: found
      ? nullableObj(has(o, 'levels', path), `${path}.levels`, (l, lp) => {
          const pl = obj(has(l, 'playbook_levels', lp), `${lp}.playbook_levels`);
          const playbook_levels: Record<string, Record<string, number>> = {};
          for (const [k, v] of Object.entries(pl)) playbook_levels[k] = numberMap(v, `${lp}.playbook_levels.${k}`) ?? {};
          const e = obj(has(l, 'emphasis', lp), `${lp}.emphasis`);
          const ep = `${lp}.emphasis`;
          const role = has(e, 'role', ep);
          const basis = has(e, 'basis', ep);
          return {
            key: numberMap(has(l, 'key', lp), `${lp}.key`),
            playbook_levels,
            do_not_chase_above: numOrNull(has(l, 'do_not_chase_above', lp), `${lp}.do_not_chase_above`),
            emphasis: {
              entry_strategy: strOrNull(has(e, 'entry_strategy', ep), `${ep}.entry_strategy`),
              role: role === null ? null : oneOf(role, `${ep}.role`, ['RESISTANCE', 'SUPPORT'] as const),
              playbook: strOrNull(has(e, 'playbook', ep), `${ep}.playbook`),
              price: numOrNull(has(e, 'price', ep), `${ep}.price`),
              basis: basis === null ? null : oneOf(basis, `${ep}.basis`, ['PLAYBOOK_LEVELS', 'KEY_LEVELS'] as const),
              distance_from_reference_pct: numOrNull(opt(e, 'distance_from_reference_pct') ?? null, `${ep}.distance_from_reference_pct`),
              blank_reason: strOrNull(has(e, 'blank_reason', ep), `${ep}.blank_reason`),
            },
          };
        })
      : null,
    scenario_match: found
      ? nullableObj(has(o, 'scenario_match', path), `${path}.scenario_match`, (m, mp) => ({
          evaluated_playbooks: strList(has(m, 'evaluated_playbooks', mp), `${mp}.evaluated_playbooks`),
          outcomes: list(has(m, 'outcomes', mp), `${mp}.outcomes`, parseMatch),
          gap_reason: strOrNull(has(m, 'gap_reason', mp), `${mp}.gap_reason`),
          template_id: strOrNull(has(m, 'template_id', mp), `${mp}.template_id`),
          invalidation: strList(has(m, 'invalidation', mp), `${mp}.invalidation`),
        }))
      : null,
    gaps: found
      ? list(has(o, 'gaps', path), `${path}.gaps`, (g, gp) => {
          const go = obj(g, gp);
          return { field: str(has(go, 'field', gp), `${gp}.field`), reason: str(has(go, 'reason', gp), `${gp}.reason`) };
        })
      : [],
  };
}

export function parseCandidateDetailEnvelope(raw: unknown): CandidateDetailEnvelope {
  return parseEnvelope(raw, DETAIL_SCHEMA.candidate, parseCandidateDetail);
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

export type DetailEnvelope = CandidateDetailEnvelope | ScenarioRequestEnvelope | SetupScreenEnvelope;

export function parseDetail(kind: DetailRequest['kind'], raw: unknown): DetailEnvelope {
  if (kind === 'setups') return parseSetupScreen(raw);
  return kind === 'candidate' ? parseCandidateDetailEnvelope(raw) : parseScenarioRequestEnvelope(raw);
}
