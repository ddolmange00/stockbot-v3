/**
 * 셋업(STR-31 §6 데스크 계약 — `plan/impl/STR-31-setups.md`) 타입과 런타임 가드.
 * - 차트 겹침 `overlays.setups`(일봉만, `surface_http/analysis/chart/setups.rs`) · 미니 차트 `mini.overlays.setups`(같은 item).
 * - 셋업 검색 화면 `ui.setup_screen.v1`(`GET /api/v1/setups?market=&setup=&timing=&archetype=&bucket=`, 표시 전용).
 * 값은 서버 그대로다 — 상태(READY/TRIGGERED/INVALIDATED/EXPIRED)·버킷·진입/무효/하드 손절·순위는 서버가 정하고, 화면은
 * 다시 계산하지 않는다. 선·상자·피벗은 봉 이름표(일봉 "YYYY-MM-DD")와 값(가격 통계, 수)이다(패턴 겹침과 같은 약속).
 * 계약이 정하지 않은(U) 모양 — facets 칸 모양, `timing` 의 짧은/긴 표기 — 은 너그럽게 읽는다.
 * 러너 관문(`runner_gate`)·러너 시나리오 가격(`runner.entry/invalidation/hard_stop`)·`RUNNER_GATE_EXCLUDED` 는
 * 02 계약 `setup-screen.2026-10-12.1` · `chart-setups.2026-10-12.1`(2026-10-12) — 그 전 서버는 키가 없어 null 로 읽는다.
 */
import {
  boolOrNull,
  fail,
  has,
  list,
  numOrNull,
  obj,
  oneOf,
  oneOfOrNull,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  type Envelope,
  type Obj,
} from './guard';
import { parseQuote, type Quote } from './lists';

export const SETUP_STATES = ['READY', 'TRIGGERED', 'INVALIDATED', 'EXPIRED'] as const;
export type SetupState = (typeof SETUP_STATES)[number];
/**
 * 셋업이 끝난 까닭 · 상태를 판정하지 못한 까닭(서버 `state_cause`, chart-setups.2026-11-03.1) — 손절선 닿음 · 무효선 아래 마감(체결 전 · 후),
 * 체결 없이 만료, 판정 뒤 가격 기준 단절 · 20일 넘는 공백(그 뒤 봉은 선과 견줄 수 없음 — `state` = null). 모르는 코드도 읽는다(용어집에 없으면 원문).
 */
export const SETUP_CAUSES = ['HARD_STOP_TOUCHED', 'X_CLOSE_BROKEN', 'NOT_HELD', 'PRICE_BREAK_UNADJUSTED', 'SESSION_GAP_OVER_20D'] as const;
export const SETUP_BUCKETS = ['READY', 'WATCH'] as const;
/**
 * 러너 적격 표지 — 러너 관문만(서버 우선순위 순 — 화면은 첫째를 크게): 러너 관문 제외 > 러너 유니버스 밖 > 판정 창 단절 > 적격.
 * 적격(ELIGIBLE) = 러너 관문이 실제로 통과시킴(`runner_gate.status = ADMITTED`, 02 계약 2026-10-12). 후보 모양이 아닌 쌍(준비 ∧ 근접이
 * 아님 — 러너는 후보 모양만 발굴, STR-31 §1)은 같은 종목의 다른 쌍이 통과해도 NOT_CANDIDATE_SHAPED(02 6c642ff3). 관문에 오르지 않았거나
 * 판정을 못 한 관문은 표지가 없고 `eligibility_blank_reason` 이 사유 — 화면이 적격으로 채우지 않는다.
 * 레이크 하한은 러너 관문이 아니라 블록의 `lake_listing`(LISTED · BELOW_LIQUIDITY_FLOOR — 셋업 검색 표에 없는 이유).
 */
export const SETUP_ELIGIBILITY = [
  'RUNNER_GATE_EXCLUDED',
  'OUTSIDE_RUNNER_UNIVERSE',
  // 02 C1-1(92307786e, chart-setups.2026-10-13.2): 판정 창 단절 한 코드가 원인별 세 코드로 — 마지막 단절 뒤 봉이 60 미만.
  'PRICE_BREAK_UNADJUSTED',
  'SESSION_GAP_OVER_20D',
  'BARS_SHORT_FOR_SETUP',
  'NOT_CANDIDATE_SHAPED',
  'ELIGIBLE',
] as const;
/** 마지막 봉을 판정하지 못한 원인 종류(`last_unjudged` = `<종류>:<봉>/<필요>`, 02 C1-1). */
export const SETUP_UNJUDGED_KINDS = ['PRICE_BREAK_UNADJUSTED', 'SESSION_GAP_OVER_20D', 'BARS_SHORT_FOR_SETUP'] as const;
/** 러너 관문 결과(`runner_gate.status`) — 제외 · 통과 · 이 세션에 관문에 오르지 않음. */
export const RUNNER_GATE_STATUSES = ['EXCLUDED', 'ADMITTED', 'NOT_JUDGED'] as const;
export type RunnerGateStatus = (typeof RUNNER_GATE_STATUSES)[number];
/**
 * 판정 없음의 까닭(`runner_gate.not_judged`) — 러너가 그 세션을 아직 판정 전 · 판정했지만 이 종목 신호가 관문에 오지 않음 ·
 * 셋업 사실(STRUCTURE.SETUPS) 품질이 HEALTHY 밑이라 러너가 발굴에서 건너뜀(이때 `code` = 사실 품질, `detail` = 러너 원문).
 */
export const RUNNER_GATE_NOT_JUDGED = ['RUNNER_BEHIND_SESSION', 'NO_SIGNAL', 'SETUPS_NOT_HEALTHY'] as const;
/** 러너 가격이 없는 까닭(`runner.levels_blank_reason`, 닫힌 코드). */
export const RUNNER_LEVELS_BLANK = ['SCENARIO_NOT_BUILT'] as const;
export const LAKE_LISTING = ['LISTED', 'BELOW_LIQUIDITY_FLOOR'] as const;
export type SetupBucket = (typeof SETUP_BUCKETS)[number];
export const SETUP_ARCHETYPES = ['BREAKOUT', 'RETEST', 'PULLBACK', 'SUPPORT', 'REVERSAL', 'EVENT'] as const;
export const LINE_ROLES = ['UPPER', 'LOWER', 'ENTRY', 'INVALIDATION', 'HARD_STOP', 'MA', 'FIB'] as const;
export type SetupLineRole = (typeof LINE_ROLES)[number];
export const BOX_ROLES = ['BASE', 'BOX', 'FLAG', 'ZONE', 'RANGE', 'GAP'] as const;
export type SetupBoxRole = (typeof BOX_ROLES)[number];
/**
 * 피벗 이름표 코드(scan-setups `.3` `PivotLabel::ALL` 그대로) — 용어집 `setupPivot` 이 모두 옮기는지 시험이 본다.
 * 읽을 때는 거르지 않는다(새 이름표가 와도 차트가 멈추지 않고 코드 그대로 보인다).
 */
export const SETUP_PIVOT_LABELS = [
  'HIGH_52W', 'PIVOT', 'BASE_LOW', 'BASE_HIGH', 'HANDLE_LOW', 'CUP_LOW', 'NECKLINE', 'SUPPORT', 'PRIOR_LOW', 'POLE_LOW', 'FLAG_HIGH', 'FLAG_LOW',
  'CHANNEL_HIGH', 'CHANNEL_LOW', 'SWING_HIGH', 'SWING_LOW', 'BREAKOUT', 'SIGNAL', 'SURGE_DAY', 'SPRING_LOW', 'BREAKDOWN', 'RECLAIM_REF', 'GAP_DAY', 'RECENT_LOW',
  // scan-setups `.8` (T1.2, 2026-10-18): E5 의 성격 변화 지점 · F4 의 악재가 알려진 날.
  'CHOCH', 'EVENT_DAY',
] as const;

/** 선 끝 한 점 — 봉 이름표와 그 자리 값. */
export interface SetupPoint {
  at: string | null;
  level: number | null;
}

export interface SetupLine {
  role: SetupLineRole;
  from: SetupPoint;
  to: SetupPoint;
  /** 끝 봉 너머로 이어 그리는가(서버). */
  extend: boolean;
}

export interface SetupBox {
  role: SetupBoxRole;
  from_at: string | null;
  to_at: string | null;
  lo: number | null;
  hi: number | null;
}

export interface SetupPivot {
  at: string | null;
  price: number | null;
  label: string | null;
}

/**
 * 러너 관문 결과(서버 — 러너 관측 `UNIVERSE_EXCLUDED` 행 또는 후보 기록). `code` = 러너 원 코드(BELOW_MARKET_CAP …,
 * 용어집 `runnerObsCode`), `detail` = 러너 원문. 화면은 판정하지 않고 그대로 옮긴다.
 */
export interface SetupRunnerGate {
  status: RunnerGateStatus;
  /** 이 행(차트는 `judged_at`)의 세션 — 제외·통과는 러너가 바로 이 세션을 판정했을 때만 온다. */
  session: string | null;
  /** 그 시장에서 러너 기록이 이름 붙인 가장 새 세션. */
  runner_session: string | null;
  /** NOT_JUDGED 의 까닭(닫힌 코드) — 다른 상태면 null. */
  not_judged: string | null;
  code: string | null;
  detail: string | null;
  strategy: string | null;
  observed_at: string | null;
  source: string | null;
}

/**
 * 러너가 이 셋업으로 연 후보(서버가 러너 시나리오와 맞춰 본 것) — 없으면 null. 가격 = 러너 시나리오의 틱 반올림 10진 문자열
 * (검색식 값과 다를 수 있다 — 행의 entry/invalidation/hard_stop 은 검색식 값). 시나리오 전이면 셋 다 null + `levels_blank_reason`.
 */
export interface SetupRunner {
  candidate_id: string;
  strategy: string | null;
  candidate_state: string | null;
  entry_state: string | null;
  entry: string | null;
  invalidation: string | null;
  hard_stop: string | null;
  expiry_at: string | null;
  /** 러너 가격이 없는 까닭(닫힌 코드 `RUNNER_LEVELS_BLANK`) — 가격이 있으면 null. */
  levels_blank_reason: string | null;
  /**
   * 화면이 붙임(서버 칸 아님, OVERHAUL-1103 O-24c) — 이 후보의 보유 로트가 있으면 러너가 종가로 판정하는 X′(보유 줄 `x` =
   * `entry_structure_lo`, 첫 체결이 옮긴 선). `invalidation` 은 후보 시나리오의 X 라 보유 로트에서는 이 값이 러너 X. 없으면 없음.
   */
  held_x?: string | null;
  /** 차트의 E/X 가 러너 시나리오의 것과 같은가(서버 판정, 차트 겹침만). */
  chart_matches_runner: boolean | null;
}

export interface SetupItem {
  setup: string;
  timing: string;
  fact_id: string | null;
  archetype: string | null;
  playbook: string | null;
  package: string | null;
  scope: string | null;
  /**
   * 서버 상태. null = 판정 뒤 가격 기준 단절 · 20일 넘는 공백이 있어 그 뒤 봉을 선과 견주지 못함(`state_blank_reason`, `state_cause` = 단절 코드,
   * `state_at` = 끊긴 뒤 첫 봉) — 화면은 '대기'로 채우지 않는다.
   */
  state: SetupState | null;
  state_blank_reason: string | null;
  state_at: string | null;
  /** 끝난 까닭(무효 · 만료) 또는 판정 못 한 까닭(서버 `state_cause`) — 살아 있는 셋업 · 옛 서버는 null. */
  state_cause: string | null;
  /** 진입선이 채워진 봉(서버 `filled_at` — 체결, 또는 체결 뒤 무효) — 체결 없음 · 옛 서버는 null. */
  filled_at: string | null;
  bucket: SetupBucket | null;
  fired: boolean | null;
  shaped: boolean | null;
  formed_at: string | null;
  bars_since_formed: number | null;
  start_clipped: boolean;
  /** 그린 판정의 봉(서버 — 가장 최근에 성립한 봉). */
  judged_at: string | null;
  /** 러너 적격 표지(우선순위 순) — 옛 서버면 null. */
  eligibility: string[] | null;
  eligibility_blank_reason: string | null;
  /** 러너 관문 결과 — 옛 서버·판정 불가면 null(사유 = `runner_gate_blank_reason`). */
  runner_gate: SetupRunnerGate | null;
  runner_gate_blank_reason: string | null;
  entry: number | null;
  invalidation: number | null;
  hard_stop: number | null;
  atr: number | null;
  entry_dist_atr: number | null;
  lines: SetupLine[];
  boxes: SetupBox[];
  pivots: SetupPivot[];
  runner: SetupRunner | null;
}

/** 러너 기록(런타임 DB)을 읽었는가 — READY 가 아니면 러너 연결·관문 결과는 '모름'(사유 = blank_reason). */
export interface RunnerSource {
  status: string;
  blank_reason: string | null;
}

/** `runner_source` — 옛 서버(키 없음)면 null. */
export function parseRunnerSource(value: unknown, path: string): RunnerSource | null {
  if (value === null || value === undefined) return null;
  const r = obj(value, path);
  return { status: str(has(r, 'status', path), `${path}.status`), blank_reason: strOrNull(opt(r, 'blank_reason'), `${path}.blank_reason`) };
}

/** `overlays.setups` — 일봉 겹침 블록. 옛 서버(키 없음)면 null, 계산 못 했으면 `items = null` + 사유. */
export interface SetupOverlay {
  rule_version: string | null;
  overlay_rule: string | null;
  lookback: number | null;
  items: SetupItem[] | null;
  blank_reason: string | null;
  /** 마지막 봉을 판정하지 못한 원인(`<종류>:<봉>/<필요>`) — 판정했으면 null, 옛 서버도 null. */
  last_unjudged: string | null;
  /** 레이크 셋업 스캔이 이 종목을 싣는가(마지막 세션의 하한 — 러너 관문 아님). 옛 서버·판정 불가면 null. */
  lake_listing: string | null;
  lake_listing_blank_reason: string | null;
  /** 러너 기록을 읽었는가(블록 단위) — 옛 서버면 null. */
  runner_source: RunnerSource | null;
  /** 판정한 마지막 봉의 거래일(서버 `judged_through`) — 옛 서버·판정 못 함이면 null. */
  judged_through: string | null;
  /** 정규장 거래량이 아직 없어 판정에서 뺀 맨 뒤 봉(서버 `excluded_tail`, 코드 `REGULAR_VOLUME_UNKNOWN`) — 뺀 봉이 없거나 옛 서버면 null. */
  excluded_tail: SetupExcludedTail | null;
  /** FIX-1025 E12: 셋업을 판정한 시각(서버 `prepared.computed_at` — 그 장에서 처음 열 때 판정해 둔 것 또는 방금 판정) — 옛 서버는 null. */
  prepared_at: string | null;
}

/** 판정에서 뺀 맨 뒤 봉 — 코드 · 봉 수 · 서버 문장. */
export interface SetupExcludedTail {
  code: string;
  bars: number | null;
  text: string | null;
}

function point(value: unknown, path: string): SetupPoint {
  const x = obj(value, path);
  return { at: strOrNull(opt(x, 'at'), `${path}.at`), level: numOrNull(opt(x, 'level'), `${path}.level`) };
}

export function parseRunnerGate(value: unknown, path: string): SetupRunnerGate | null {
  if (value === null || value === undefined) return null;
  const g = obj(value, path);
  const s = (k: string) => strOrNull(opt(g, k), `${path}.${k}`);
  return {
    status: oneOf(has(g, 'status', path), `${path}.status`, RUNNER_GATE_STATUSES),
    session: s('session'),
    runner_session: s('runner_session'),
    not_judged: s('not_judged'),
    code: s('code'),
    detail: s('detail'),
    strategy: s('strategy'),
    observed_at: s('observed_at'),
    source: s('source'),
  };
}

function runner(value: unknown, path: string): SetupRunner | null {
  if (value === null || value === undefined) return null;
  const r = obj(value, path);
  return {
    candidate_id: str(has(r, 'candidate_id', path), `${path}.candidate_id`),
    strategy: strOrNull(opt(r, 'strategy'), `${path}.strategy`),
    candidate_state: strOrNull(opt(r, 'candidate_state'), `${path}.candidate_state`),
    entry_state: strOrNull(opt(r, 'entry_state'), `${path}.entry_state`),
    entry: strOrNull(opt(r, 'entry'), `${path}.entry`),
    invalidation: strOrNull(opt(r, 'invalidation'), `${path}.invalidation`),
    hard_stop: strOrNull(opt(r, 'hard_stop'), `${path}.hard_stop`),
    expiry_at: strOrNull(opt(r, 'expiry_at'), `${path}.expiry_at`),
    levels_blank_reason: strOrNull(opt(r, 'levels_blank_reason'), `${path}.levels_blank_reason`),
    chart_matches_runner: boolOrNull(opt(r, 'chart_matches_runner'), `${path}.chart_matches_runner`),
  };
}

/** 코드 목록(문자열) — 없으면 null(옛 서버). 모르는 코드도 읽는다(화면은 용어집에 없으면 원문). */
const codes = (value: unknown, path: string): string[] | null =>
  value === null || value === undefined ? null : list(value, path, (v, p) => str(v, p));

const many = <T>(o: Obj, key: string, path: string, each: (v: unknown, p: string) => T): T[] => {
  const v = opt(o, key);
  return v === null || v === undefined ? [] : list(v, `${path}.${key}`, each);
};

export function parseSetupItem(value: unknown, path: string): SetupItem {
  const x = obj(value, path);
  const n = (k: string) => numOrNull(opt(x, k), `${path}.${k}`);
  const s = (k: string) => strOrNull(opt(x, k), `${path}.${k}`);
  return {
    setup: str(has(x, 'setup', path), `${path}.setup`),
    timing: str(has(x, 'timing', path), `${path}.timing`),
    fact_id: s('fact_id'),
    archetype: s('archetype'),
    playbook: s('playbook'),
    package: s('package'),
    scope: s('scope'),
    state: oneOfOrNull(has(x, 'state', path), `${path}.state`, SETUP_STATES),
    state_blank_reason: s('state_blank_reason'),
    state_at: s('state_at'),
    state_cause: s('state_cause'),
    filled_at: s('filled_at'),
    bucket: oneOfOrNull(opt(x, 'bucket'), `${path}.bucket`, SETUP_BUCKETS),
    fired: boolOrNull(opt(x, 'fired'), `${path}.fired`),
    shaped: boolOrNull(opt(x, 'shaped'), `${path}.shaped`),
    formed_at: s('formed_at'),
    bars_since_formed: n('bars_since_formed'),
    start_clipped: boolOrNull(opt(x, 'start_clipped'), `${path}.start_clipped`) ?? false,
    judged_at: s('judged_at'),
    eligibility: codes(opt(x, 'eligibility'), `${path}.eligibility`),
    eligibility_blank_reason: s('eligibility_blank_reason'),
    runner_gate: parseRunnerGate(opt(x, 'runner_gate'), `${path}.runner_gate`),
    runner_gate_blank_reason: s('runner_gate_blank_reason'),
    entry: n('entry'),
    invalidation: n('invalidation'),
    hard_stop: n('hard_stop'),
    atr: n('atr'),
    entry_dist_atr: n('entry_dist_atr'),
    lines: many(x, 'lines', path, (v, p) => {
      const l = obj(v, p);
      return {
        role: oneOf(has(l, 'role', p), `${p}.role`, LINE_ROLES),
        from: point(has(l, 'from', p), `${p}.from`),
        to: point(has(l, 'to', p), `${p}.to`),
        extend: boolOrNull(opt(l, 'extend'), `${p}.extend`) ?? false,
      };
    }),
    boxes: many(x, 'boxes', path, (v, p) => {
      const b = obj(v, p);
      return {
        role: oneOf(has(b, 'role', p), `${p}.role`, BOX_ROLES),
        from_at: strOrNull(opt(b, 'from_at'), `${p}.from_at`),
        to_at: strOrNull(opt(b, 'to_at'), `${p}.to_at`),
        lo: numOrNull(opt(b, 'lo'), `${p}.lo`),
        hi: numOrNull(opt(b, 'hi'), `${p}.hi`),
      };
    }),
    pivots: many(x, 'pivots', path, (v, p) => {
      const q = obj(v, p);
      return { at: strOrNull(opt(q, 'at'), `${p}.at`), price: numOrNull(opt(q, 'price'), `${p}.price`), label: strOrNull(opt(q, 'label'), `${p}.label`) };
    }),
    runner: runner(opt(x, 'runner'), `${path}.runner`),
  };
}

/** `overlays.setups`(또는 미니의 같은 블록) — 옛 서버(키 없음)면 null. */
export function parseSetupOverlay(value: unknown, path: string): SetupOverlay | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const items = opt(o, 'items');
  return {
    rule_version: strOrNull(opt(o, 'rule_version'), `${path}.rule_version`),
    overlay_rule: strOrNull(opt(o, 'overlay_rule'), `${path}.overlay_rule`),
    lake_listing: strOrNull(opt(o, 'lake_listing'), `${path}.lake_listing`),
    lake_listing_blank_reason: strOrNull(opt(o, 'lake_listing_blank_reason'), `${path}.lake_listing_blank_reason`),
    runner_source: parseRunnerSource(opt(o, 'runner_source'), `${path}.runner_source`),
    lookback: numOrNull(opt(o, 'lookback'), `${path}.lookback`),
    items: items === null || items === undefined ? null : list(items, `${path}.items`, parseSetupItem),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`),
    last_unjudged: strOrNull(opt(o, 'last_unjudged'), `${path}.last_unjudged`),
    judged_through: strOrNull(opt(o, 'judged_through'), `${path}.judged_through`),
    excluded_tail: excludedTail(opt(o, 'excluded_tail'), `${path}.excluded_tail`),
    prepared_at: preparedAt(opt(o, 'prepared'), `${path}.prepared`),
  };
}

/** 장전 계산의 판정을 그린 시각 — `prepared` 가 없거나(옛 서버) 못 그렸으면(`code`) null. */
function preparedAt(value: unknown, path: string): string | null {
  if (value === null || value === undefined) return null;
  const p = obj(value, path);
  if (strOrNull(opt(p, 'code'), `${path}.code`) !== null) return null;
  return strOrNull(opt(p, 'computed_at'), `${path}.computed_at`);
}

/** 판정에서 뺀 맨 뒤 봉(서버 `excluded_tail`) — 없거나 옛 서버면 null. */
function excludedTail(value: unknown, path: string): SetupExcludedTail | null {
  if (value === null || value === undefined) return null;
  const t = obj(value, path);
  return {
    code: str(has(t, 'code', path), `${path}.code`),
    bars: numOrNull(opt(t, 'bars'), `${path}.bars`),
    text: strOrNull(opt(t, 'text'), `${path}.text`),
  };
}

// ─────────────────────────────── ui.setup_screen.v1 ───────────────────────────────

export const SETUP_SCREEN_SCHEMA = 'ui.setup_screen.v1';

/** 셋업 검색 한 줄 — 가격 = lake 10진 문자열(scale 4, 검색식 값). 러너 시나리오 값은 `runner` 블록(틱 반올림). */
export interface SetupScreenRow {
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  setup: string;
  timing: string;
  fact_id: string | null;
  archetype: string | null;
  playbook: string | null;
  package: string | null;
  bucket: SetupBucket | null;
  proximity_ok: boolean | null;
  proximity_score: number | null;
  entry: string | null;
  invalidation: string | null;
  hard_stop: string | null;
  atr: string | null;
  entry_dist_atr: number | null;
  /** 배포에 고정된 우선순위 표의 순위 — 표에 없으면 null(사유 = gaps). */
  capital_rank: number | null;
  /** 러너가 이 셋업으로 연 후보 — 차트 겹침과 같은 블록(`chart_matches_runner` 는 차트만, 여기선 null). */
  runner: SetupRunner | null;
  /** 러너 적격 표지 — 레이크가 실은 행이라 남는 관문은 러너 유니버스·러너 관문(서버). 옛 서버면 null. */
  eligibility: string[] | null;
  eligibility_blank_reason: string | null;
  runner_gate: SetupRunnerGate | null;
  runner_gate_blank_reason: string | null;
  /** 지금 시세(FIX-1021 B4 — 목록 행과 같은 `quote` 칸: 지도 스윕 KIS 시세, 없으면 러너 기준가). 싣지 않는 이전 서버 · 시세 없음이면 null(칸은 비운다). */
  quote: Quote | null;
}

/** 거름 칸 하나의 선택지 — 값과 행 수(서버). */
export interface SetupFacet {
  value: string;
  count: number | null;
}

export interface SetupScreenData {
  market: 'KR' | 'US';
  /** 판정한 세션(서버 — 스캔이 본 마지막 거래일). */
  as_of: string | null;
  /** `runner_source` = 러너 기록을 읽었는가(READY 가 아니면 러너 칸·러너 facets 는 '모름'). */
  source: { set: string | null; run_ts: string | null; runner_source: RunnerSource | null };
  rule_version: string | null;
  /** 화면 규칙 판본(`setup-screen.2026-10-12.1` …) — 옛 서버면 null. */
  screen_rule: string | null;
  /** 거름 칸 건수(서버 — 거름과 무관한 그 시장 실행 전체). `runner` = `HELD`(러너 후보 있음) · `NONE`. 화면은 세지 않는다. */
  /** `runner` = null — 러너 기록을 못 읽어 보유 여부를 모름(0건이 아님, 02 6c642ff3). */
  facets: { setup: SetupFacet[]; timing: SetupFacet[]; archetype: SetupFacet[]; bucket: SetupFacet[]; runner: SetupFacet[] | null };
  rows: SetupScreenRow[];
  /** 서버가 행을 잘랐으면 자르기 전 행 수(`rows_total_count` + `rows_truncated`) — 다 실었거나 옛 서버면 null. */
  rows_total_count: number | null;
  /**
   * 쪽(2026-10-26 — 1MB 봉투가 행을 자르던 것을 쪽으로): 이 답이 실은 행의 첫 자리 · 수 · 전체 행 수 · 다음 쪽 자리 · 같은 계산을
   * 이어 받을 때 대는 `snapshot`. 워커가 다음 쪽을 다 받아 행을 이어 붙인 뒤 화면에 준다. 옛 서버면 null.
   */
  page: SetupScreenPage | null;
  gaps: { field: string; reason: string }[];
}

export interface SetupScreenPage {
  offset: number;
  count: number;
  total: number;
  next_offset: number | null;
  snapshot: string;
}

export type SetupScreenEnvelope = Envelope<typeof SETUP_SCREEN_SCHEMA, SetupScreenData>;

/** facets 칸 — `[{value, count}]` 또는 `{값: 수}` 또는 값 목록(계약 U, 너그럽게). */
function facet(value: unknown, path: string): SetupFacet[] {
  if (value === null || value === undefined) return [];
  if (Array.isArray(value)) {
    return list(value, path, (v, p) => {
      if (typeof v === 'string') return { value: v, count: null };
      const f = obj(v, p);
      const key = opt(f, 'value') ?? opt(f, 'code');
      return { value: str(key, `${p}.value`), count: numOrNull(opt(f, 'count'), `${p}.count`) };
    });
  }
  const o = obj(value, path);
  return Object.keys(o).map((k) => ({ value: k, count: numOrNull(o[k], `${path}.${k}`) }));
}

export function parseSetupScreen(raw: unknown): SetupScreenEnvelope {
  return parseEnvelope(raw, SETUP_SCREEN_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const src = opt(o, 'source');
    const so = src === null || src === undefined ? null : obj(src, `${path}.source`);
    const fv = opt(o, 'facets');
    const fo = fv === null || fv === undefined ? null : obj(fv, `${path}.facets`);
    const fp = `${path}.facets`;
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
      as_of: strOrNull(opt(o, 'as_of'), `${path}.as_of`),
      source: {
        set: so ? strOrNull(opt(so, 'set'), `${path}.source.set`) : null,
        run_ts: so ? strOrNull(opt(so, 'run_ts'), `${path}.source.run_ts`) : null,
        runner_source: so ? parseRunnerSource(opt(so, 'runner_source'), `${path}.source.runner_source`) : null,
      },
      rule_version: strOrNull(opt(o, 'rule_version'), `${path}.rule_version`),
      screen_rule: strOrNull(opt(o, 'screen_rule'), `${path}.screen_rule`),
      facets: {
        setup: fo ? facet(opt(fo, 'setup'), `${fp}.setup`) : [],
        timing: fo ? facet(opt(fo, 'timing'), `${fp}.timing`) : [],
        archetype: fo ? facet(opt(fo, 'archetype'), `${fp}.archetype`) : [],
        bucket: fo ? facet(opt(fo, 'bucket'), `${fp}.bucket`) : [],
        // 키가 있고 null = 러너 기록을 못 읽음(모름) · 키 없음(옛 서버) = 빈 칸.
        runner: fo && Object.prototype.hasOwnProperty.call(fo, 'runner') && fo.runner === null ? null : fo ? facet(opt(fo, 'runner'), `${fp}.runner`) : [],
      },
      rows: list(has(o, 'rows', path), `${path}.rows`, (v, p) => {
        const r = obj(v, p);
        const s = (k: string) => strOrNull(opt(r, k), `${p}.${k}`);
        return {
          instrument_id: str(has(r, 'instrument_id', p), `${p}.instrument_id`),
          symbol: s('symbol'),
          name: s('name'),
          setup: str(has(r, 'setup', p), `${p}.setup`),
          timing: str(has(r, 'timing', p), `${p}.timing`),
          fact_id: s('fact_id'),
          archetype: s('archetype'),
          playbook: s('playbook'),
          package: s('package'),
          bucket: oneOfOrNull(opt(r, 'bucket'), `${p}.bucket`, SETUP_BUCKETS),
          proximity_ok: boolOrNull(opt(r, 'proximity_ok'), `${p}.proximity_ok`),
          proximity_score: numOrNull(opt(r, 'proximity_score'), `${p}.proximity_score`),
          entry: s('entry'),
          invalidation: s('invalidation'),
          hard_stop: s('hard_stop'),
          atr: s('atr'),
          entry_dist_atr: numOrNull(opt(r, 'entry_dist_atr'), `${p}.entry_dist_atr`),
          capital_rank: numOrNull(opt(r, 'capital_rank'), `${p}.capital_rank`),
          eligibility: codes(opt(r, 'eligibility'), `${p}.eligibility`),
          eligibility_blank_reason: s('eligibility_blank_reason'),
          runner_gate: parseRunnerGate(opt(r, 'runner_gate'), `${p}.runner_gate`),
          runner_gate_blank_reason: s('runner_gate_blank_reason'),
          runner: runner(opt(r, 'runner'), `${p}.runner`),
          quote: parseQuote(opt(r, 'quote'), `${p}.quote`),
        };
      }),
      rows_total_count: opt(o, 'rows_truncated') === true ? numOrNull(opt(o, 'rows_total_count'), `${path}.rows_total_count`) : null,
      page: (() => {
        const pv = opt(o, 'page');
        if (pv === null || pv === undefined) return null;
        const po = obj(pv, `${path}.page`);
        const n = (k: string) => {
          const v = numOrNull(has(po, k, `${path}.page`), `${path}.page.${k}`);
          if (v === null || !Number.isInteger(v) || v < 0) fail(`${path}.page.${k}`, '0 이상의 정수', v);
          return v as number;
        };
        const next = numOrNull(opt(po, 'next_offset'), `${path}.page.next_offset`);
        return { offset: n('offset'), count: n('count'), total: n('total'), next_offset: next, snapshot: str(has(po, 'snapshot', `${path}.page`), `${path}.page.snapshot`) };
      })(),
      gaps: (() => {
        const g = opt(o, 'gaps');
        return g === null || g === undefined
          ? []
          : list(g, `${path}.gaps`, (v, p) => {
              const go = obj(v, p);
              return { field: str(has(go, 'field', p), `${p}.field`), reason: str(has(go, 'reason', p), `${p}.reason`) };
            });
      })(),
    };
  });
}

/** `setupKey` 의 역 — 서버 쌍 코드 `A2_BOX_BREAKOUT_T2` → 셋업 코드와 짧은 타이밍. 그 모양이 아니면 null. */
export function pairOfKey(key: string): { setup: string; timing: string } | null {
  const m = /^(.+)_(T[1-6])$/.exec(key);
  return m ? { setup: m[1], timing: m[2] } : null;
}

/** 셋업 코드의 짧은 타이밍(`T2`) — 긴 표기(`T2_LINE_CROSS`)도 받는다. */
export function timingShort(timing: string): string {
  const m = /^T[1-6]/.exec(timing);
  return m ? m[0] : timing;
}

/** 차트·검색 공통 셋업 키(`A2_BOX_BREAKOUT_T2`) — 용어집 `tag` 사전의 `SETUP_<키>` 이름과 맞춘다. */
export function setupKey(setup: string, timing: string): string {
  return `${setup}_${timingShort(timing)}`;
}

