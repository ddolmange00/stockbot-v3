/**
 * 러너의 표시용 평가(runtime.sqlite 세대 10 — plan/UI.md §16·§18·§19): 기준가 · 시나리오 거리 · 로트 평가 손익 · 52주 범위 ·
 * 계좌 평가 NAV · heartbeat · 실행 모드 · 표시용 환산(USD/KRW) · 닫힌 로트 집계.
 *
 * 값은 전부 러너(또는 집행 커널 함수)가 만든 것이고 화면은 가드만 거쳐 그린다 — 여기서 계산하는 수는 없다. 블록이 없으면
 * (옛 조회 모델) `null`, 값이 없으면 `null` + 사유(`blank_reason`) — 0 이나 빈 칸으로 바꾸지 않는다.
 */
import {
  boolOrNull,
  fail,
  has,
  intOrNull,
  nullableObj,
  num,
  numOrNull,
  obj,
  oneOf,
  oneOfOrNull,
  opt,
  str,
  strOrNull,
  timeOrNull,
  type Obj,
} from './guard';

const DECIMAL = /^-?\d+(?:\.\d+)?$/;

/** 부호 있는 정수 bp(거리·손익률·R 은 음수일 수 있다) 또는 null. */
export function signedIntOrNull(value: unknown, path: string): number | null {
  if (value === null) return null;
  if (typeof value !== 'number' || !Number.isInteger(value)) fail(path, '정수 또는 null', value);
  return value;
}

function decimalOrNull(value: unknown, path: string): string | null {
  if (value === null) return null;
  const s = str(value, path);
  if (!DECIMAL.test(s)) fail(path, '10진 문자열', value);
  return s;
}

export const MARK_SOURCES = ['BOOK_MID', 'TRADE', 'D1_CLOSE'] as const;
export type MarkSource = (typeof MARK_SOURCES)[number];
export const DISPLAY_STATUSES = ['LIVE', 'STALE', 'MISSING'] as const;
export type DisplayStatus = (typeof DISPLAY_STATUSES)[number];

/** 러너 기준가 — 원천(호가 중간값 · 최근 체결 · 직전 완료 일봉 종가) · as-of · 낡음. */
export interface MarkBlock {
  price: string | null;
  source: MarkSource | null;
  as_of: string | null;
  age_sec: number | null;
  quality: string | null;
  stale: boolean | null;
  status: DisplayStatus;
  published_at: string | null;
  blank_reason: string | null;
}

export function parseMark(value: unknown, path: string): MarkBlock | null {
  return nullableObj(value, path, (o, p) => ({
    price: decimalOrNull(opt(o, 'price'), `${p}.price`),
    source: oneOfOrNull(opt(o, 'source'), `${p}.source`, MARK_SOURCES),
    as_of: timeOrNull(opt(o, 'as_of'), `${p}.as_of`),
    age_sec: numOrNull(opt(o, 'age_sec'), `${p}.age_sec`),
    quality: strOrNull(opt(o, 'quality'), `${p}.quality`),
    stale: boolOrNull(opt(o, 'stale'), `${p}.stale`),
    status: oneOf(has(o, 'status', p), `${p}.status`, DISPLAY_STATUSES),
    published_at: timeOrNull(opt(o, 'published_at'), `${p}.published_at`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${p}.blank_reason`),
  }));
}

/** 시나리오 한 수준(진입·손절·목표)까지 러너 기준가로 잰 거리 — 수준 − 기준가, 기준가 대비 bp. */
export interface LevelDistance {
  price: string;
  distance: string | null;
  distance_bp: number | null;
}

export interface DistanceBlock {
  entry: LevelDistance | null;
  stop: LevelDistance | null;
  target: LevelDistance | null;
  basis: string | null;
  blank_reason: string | null;
}

function parseLevel(value: unknown, path: string): LevelDistance | null {
  return nullableObj(value, path, (o, p) => ({
    price: str(has(o, 'price', p), `${p}.price`),
    distance: decimalOrNull(opt(o, 'distance'), `${p}.distance`),
    distance_bp: signedIntOrNull(opt(o, 'distance_bp'), `${p}.distance_bp`),
  }));
}

export function parseDistance(value: unknown, path: string): DistanceBlock | null {
  return nullableObj(value, path, (o, p) => ({
    entry: parseLevel(opt(o, 'entry'), `${p}.entry`),
    stop: parseLevel(opt(o, 'stop'), `${p}.stop`),
    target: parseLevel(opt(o, 'target'), `${p}.target`),
    basis: strOrNull(opt(o, 'basis'), `${p}.basis`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${p}.blank_reason`),
  }));
}

/** 열린 로트 평가 — 기준가 × 수량, 원가 대비 손익, 진입 수수료와 가정 청산 수수료를 뺀 손익, 그 R 배수. */
export interface LotValuation {
  market_value: string | null;
  unrealized_gross: string | null;
  close_fee: string | null;
  unrealized_net: string | null;
  unrealized_net_bp_of_cost: number | null;
  r_multiple_bp: number | null;
  close_fee_basis: string | null;
  mark: MarkBlock | null;
  r_blank_reason: string | null;
  blank_reason: string | null;
}

export function parseLotValuation(value: unknown, path: string): LotValuation | null {
  return nullableObj(value, path, (o, p) => ({
    market_value: decimalOrNull(opt(o, 'market_value'), `${p}.market_value`),
    unrealized_gross: decimalOrNull(opt(o, 'unrealized_gross'), `${p}.unrealized_gross`),
    close_fee: decimalOrNull(opt(o, 'close_fee'), `${p}.close_fee`),
    unrealized_net: decimalOrNull(opt(o, 'unrealized_net'), `${p}.unrealized_net`),
    unrealized_net_bp_of_cost: signedIntOrNull(opt(o, 'unrealized_net_bp_of_cost'), `${p}.unrealized_net_bp_of_cost`),
    r_multiple_bp: signedIntOrNull(opt(o, 'r_multiple_bp'), `${p}.r_multiple_bp`),
    close_fee_basis: strOrNull(opt(o, 'close_fee_basis'), `${p}.close_fee_basis`),
    mark: parseMark(opt(o, 'mark'), `${p}.mark`),
    r_blank_reason: strOrNull(opt(o, 'r_blank_reason'), `${p}.r_blank_reason`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${p}.blank_reason`),
  }));
}

/** 계좌 평가 NAV — 현금 + 예약 + Σ 평가액(열린 로트 전부 기준가가 있을 때만). */
export interface AccountValuation {
  nav_mark: string | null;
  nav_after_close_fees: string | null;
  market_value: string | null;
  unrealized_gross: string | null;
  unrealized_net: string | null;
  close_fees: string | null;
  unrealized_net_bp_of_book: number | null;
  book_at_cost: string | null;
  lots: number | null;
  lots_marked: number | null;
  lots_stale_mark: number | null;
  lots_without_mark: number | null;
  published_at: string | null;
  status: DisplayStatus;
  blank_reason: string | null;
}

export function parseAccountValuation(value: unknown, path: string): AccountValuation | null {
  return nullableObj(value, path, (o, p) => {
    const d = (k: string) => decimalOrNull(opt(o, k), `${p}.${k}`);
    const n = (k: string) => intOrNull(opt(o, k), `${p}.${k}`);
    return {
      nav_mark: d('nav_mark'),
      nav_after_close_fees: d('nav_after_close_fees'),
      market_value: d('market_value'),
      unrealized_gross: d('unrealized_gross'),
      unrealized_net: d('unrealized_net'),
      close_fees: d('close_fees'),
      unrealized_net_bp_of_book: signedIntOrNull(opt(o, 'unrealized_net_bp_of_book'), `${p}.unrealized_net_bp_of_book`),
      book_at_cost: d('book_at_cost'),
      lots: n('lots'),
      lots_marked: n('lots_marked'),
      lots_stale_mark: n('lots_stale_mark'),
      lots_without_mark: n('lots_without_mark'),
      published_at: timeOrNull(opt(o, 'published_at'), `${p}.published_at`),
      status: oneOf(has(o, 'status', p), `${p}.status`, DISPLAY_STATUSES),
      blank_reason: strOrNull(opt(o, 'blank_reason'), `${p}.blank_reason`),
    };
  });
}

/** 52주 범위 — 러너 봉 저장소의 완료 일봉만(장중 고저를 섞지 않는다). */
export interface Week52 {
  basis: string | null;
  sessions: number | null;
  complete: boolean | null;
  from_date: string | null;
  to_date: string | null;
  high: string | null;
  high_date: string | null;
  low: string | null;
  low_date: string | null;
  last_close: string | null;
  position_bp: number | null;
  position_blank_reason: string | null;
  blank_reason: string | null;
}

export function parseWeek52(value: unknown, path: string): Week52 | null {
  return nullableObj(value, path, (o, p) => ({
    basis: strOrNull(opt(o, 'basis'), `${p}.basis`),
    sessions: intOrNull(opt(o, 'sessions'), `${p}.sessions`),
    complete: boolOrNull(opt(o, 'complete'), `${p}.complete`),
    from_date: strOrNull(opt(o, 'from_date'), `${p}.from_date`),
    to_date: strOrNull(opt(o, 'to_date'), `${p}.to_date`),
    high: decimalOrNull(opt(o, 'high'), `${p}.high`),
    high_date: strOrNull(opt(o, 'high_date'), `${p}.high_date`),
    low: decimalOrNull(opt(o, 'low'), `${p}.low`),
    low_date: strOrNull(opt(o, 'low_date'), `${p}.low_date`),
    last_close: decimalOrNull(opt(o, 'last_close'), `${p}.last_close`),
    position_bp: signedIntOrNull(opt(o, 'position_bp'), `${p}.position_bp`),
    position_blank_reason: strOrNull(opt(o, 'position_blank_reason'), `${p}.position_blank_reason`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${p}.blank_reason`),
  }));
}

/** 표시용 환율(USD/KRW) — 시장 띠와 같은 값. 사이징에 쓰지 않는다(`use: DISPLAY_ONLY`). */
export interface FxBlock {
  pair: string;
  rate: string | null;
  as_of: string | null;
  status: string;
  source: string | null;
  use: string;
  blank_reason: string | null;
}

export function parseFx(value: unknown, path: string): FxBlock | null {
  return nullableObj(value, path, (o, p) => ({
    pair: str(has(o, 'pair', p), `${p}.pair`),
    rate: decimalOrNull(opt(o, 'rate'), `${p}.rate`),
    as_of: timeOrNull(opt(o, 'as_of'), `${p}.as_of`),
    status: str(has(o, 'status', p), `${p}.status`),
    source: strOrNull(opt(o, 'source'), `${p}.source`),
    use: str(has(o, 'use', p), `${p}.use`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${p}.blank_reason`),
  }));
}

/** 국장 NAV + 미장 NAV × 환율(원화) — 표시용 합산. 두 시장 자본은 독립이다. */
export interface CombinedBlock {
  currency: string;
  kr_nav: string | null;
  us_nav: string | null;
  us_nav_krw: string | null;
  total: string | null;
  fx: FxBlock | null;
  status: DisplayStatus;
  use: string;
  note: string | null;
  blank_reason: string | null;
}

export function parseCombined(value: unknown, path: string): CombinedBlock | null {
  return nullableObj(value, path, (o, p) => ({
    currency: str(has(o, 'currency', p), `${p}.currency`),
    kr_nav: decimalOrNull(opt(o, 'kr_nav'), `${p}.kr_nav`),
    us_nav: decimalOrNull(opt(o, 'us_nav'), `${p}.us_nav`),
    us_nav_krw: decimalOrNull(opt(o, 'us_nav_krw'), `${p}.us_nav_krw`),
    total: decimalOrNull(opt(o, 'total'), `${p}.total`),
    fx: parseFx(opt(o, 'fx'), `${p}.fx`),
    status: oneOf(has(o, 'status', p), `${p}.status`, DISPLAY_STATUSES),
    use: str(has(o, 'use', p), `${p}.use`),
    note: strOrNull(opt(o, 'note'), `${p}.note`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${p}.blank_reason`),
  }));
}

/** 러너 heartbeat 한 줄(배포 폴더마다). */
export interface HeartbeatRow {
  state_dir: string;
  writer: string | null;
  pid: number | null;
  sequence: number | null;
  execution_mode: string | null;
  phase: string | null;
  sent_at: string | null;
  age_sec: number | null;
  status: string;
  blank_reason: string | null;
}

export function parseHeartbeat(value: unknown, path: string): HeartbeatRow {
  const o = obj(value, path);
  return {
    state_dir: str(has(o, 'state_dir', path), `${path}.state_dir`),
    writer: strOrNull(opt(o, 'writer'), `${path}.writer`),
    pid: intOrNull(opt(o, 'pid'), `${path}.pid`),
    sequence: intOrNull(opt(o, 'sequence'), `${path}.sequence`),
    execution_mode: strOrNull(opt(o, 'execution_mode'), `${path}.execution_mode`),
    phase: strOrNull(opt(o, 'phase'), `${path}.phase`),
    sent_at: timeOrNull(opt(o, 'sent_at'), `${path}.sent_at`),
    age_sec: numOrNull(opt(o, 'age_sec'), `${path}.age_sec`),
    status: str(has(o, 'status', path), `${path}.status`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`),
  };
}

export interface ExecutionModeBlock {
  mode: string | null;
  as_of: string | null;
  source: string;
  blank_reason: string | null;
}

export function parseExecutionMode(value: unknown, path: string): ExecutionModeBlock | null {
  return nullableObj(value, path, (o, p) => ({
    mode: strOrNull(opt(o, 'mode'), `${p}.mode`),
    as_of: timeOrNull(opt(o, 'as_of'), `${p}.as_of`),
    source: str(has(o, 'source', p), `${p}.source`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${p}.blank_reason`),
  }));
}

/** 봉인 세션 곡선(원가 기준 장부)의 최대 낙폭 — 집행 커널 `performance::max_drawdown`. */
export interface DrawdownBlock {
  basis: string;
  points: number;
  max_drawdown: string | null;
  max_drawdown_bp: number | null;
  peak_run_id: string | null;
  peak_sealed_at: string | null;
  trough_run_id: string | null;
  trough_sealed_at: string | null;
  rule: string;
  blank_reason: string | null;
}

export function parseDrawdown(value: unknown, path: string): DrawdownBlock | null {
  return nullableObj(value, path, (o, p) => ({
    basis: str(has(o, 'basis', p), `${p}.basis`),
    points: num(has(o, 'points', p), `${p}.points`),
    max_drawdown: decimalOrNull(opt(o, 'max_drawdown'), `${p}.max_drawdown`),
    max_drawdown_bp: intOrNull(opt(o, 'max_drawdown_bp'), `${p}.max_drawdown_bp`),
    peak_run_id: strOrNull(opt(o, 'peak_run_id'), `${p}.peak_run_id`),
    peak_sealed_at: timeOrNull(opt(o, 'peak_sealed_at'), `${p}.peak_sealed_at`),
    trough_run_id: strOrNull(opt(o, 'trough_run_id'), `${p}.trough_run_id`),
    trough_sealed_at: timeOrNull(opt(o, 'trough_sealed_at'), `${p}.trough_sealed_at`),
    rule: str(has(o, 'rule', p), `${p}.rule`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${p}.blank_reason`),
  }));
}

/** 닫힌 로트 집계 한 코호트(SWING · ACCUMULATE · UNKNOWN · ALL) — 집행 커널 `performance::aggregate`. */
export interface Cohort {
  cohort: string;
  closed: number;
  wins: number | null;
  losses: number | null;
  breakeven: number | null;
  win_rate_bp: number | null;
  gross_profit: string | null;
  gross_loss: string | null;
  net: string | null;
  profit_factor_bp: number | null;
  profit_factor_blank_reason: string | null;
  r: { n: number; excluded: number; mean_bp: number; median_bp: number; min_bp: number; max_bp: number } | null;
  r_blank_reason: string | null;
  evidence_label: string | null;
  blank_reason: string | null;
}

function parseCohort(value: unknown, path: string): Cohort {
  const o = obj(value, path);
  const n = (k: string) => intOrNull(opt(o, k), `${path}.${k}`);
  const d = (k: string) => decimalOrNull(opt(o, k), `${path}.${k}`);
  return {
    cohort: str(has(o, 'cohort', path), `${path}.cohort`),
    closed: num(has(o, 'closed', path), `${path}.closed`),
    wins: n('wins'),
    losses: n('losses'),
    breakeven: n('breakeven'),
    win_rate_bp: n('win_rate_bp'),
    gross_profit: d('gross_profit'),
    gross_loss: d('gross_loss'),
    net: d('net'),
    profit_factor_bp: n('profit_factor_bp'),
    profit_factor_blank_reason: strOrNull(opt(o, 'profit_factor_blank_reason'), `${path}.profit_factor_blank_reason`),
    r: nullableObj(opt(o, 'r'), `${path}.r`, (r: Obj, rp: string) => ({
      n: num(has(r, 'n', rp), `${rp}.n`),
      excluded: num(has(r, 'excluded', rp), `${rp}.excluded`),
      mean_bp: num(has(r, 'mean_bp', rp), `${rp}.mean_bp`),
      median_bp: num(has(r, 'median_bp', rp), `${rp}.median_bp`),
      min_bp: num(has(r, 'min_bp', rp), `${rp}.min_bp`),
      max_bp: num(has(r, 'max_bp', rp), `${rp}.max_bp`),
    })),
    r_blank_reason: strOrNull(opt(o, 'r_blank_reason'), `${path}.r_blank_reason`),
    evidence_label: strOrNull(opt(o, 'evidence_label'), `${path}.evidence_label`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`),
  };
}

export interface PerformanceBlock {
  rule: string;
  currency: string;
  basis: string;
  cohorts: Cohort[];
  all: Cohort;
}

export function parsePerformance(value: unknown, path: string): PerformanceBlock | null {
  return nullableObj(value, path, (o, p) => ({
    rule: str(has(o, 'rule', p), `${p}.rule`),
    currency: str(has(o, 'currency', p), `${p}.currency`),
    basis: str(has(o, 'basis', p), `${p}.basis`),
    cohorts: (has(o, 'cohorts', p) as unknown[]).map((c, i) => parseCohort(c, `${p}.cohorts[${i}]`)),
    all: parseCohort(has(o, 'all', p), `${p}.all`),
  }));
}

/** bp → 부호 있는 퍼센트 글자(표시 전용 — 반올림 없이 소수 둘째 자리까지 그대로 옮긴다). */
export function bpText(bp: number | null): string | null {
  if (bp === null) return null;
  const sign = bp < 0 ? '-' : bp > 0 ? '+' : '';
  const abs = Math.abs(bp);
  const whole = Math.trunc(abs / 100);
  const frac = String(abs % 100).padStart(2, '0');
  return `${sign}${whole}.${frac}%`;
}

/** 비율 bp(10 000 = 1.00) → `1.99` 글자(둘째 자리 아래는 잘라 보임 — 표시 전용, 값은 서버 bp 그대로). */
export function ratioText(bp: number | null): string | null {
  if (bp === null) return null;
  const sign = bp < 0 ? '-' : '';
  const abs = Math.abs(bp);
  return `${sign}${Math.trunc(abs / 10_000)}.${String(Math.trunc((abs % 10_000) / 100)).padStart(2, '0')}`;
}

/** R bp → `+1.25R` 글자(10 000 bp = 1R · 둘째 자리 아래는 잘라 보임 — 표시 전용, 값은 서버 bp 그대로). */
export function rText(bp: number | null): string | null {
  if (bp === null) return null;
  const sign = bp < 0 ? '-' : bp > 0 ? '+' : '';
  const abs = Math.abs(bp);
  const whole = Math.trunc(abs / 10_000);
  const frac = String(Math.trunc((abs % 10_000) / 100)).padStart(2, '0');
  return `${sign}${whole}.${frac}R`;
}
