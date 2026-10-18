/**
 * plan/UI.md §18.1 `ui.runtime_review_attribution.v1` — 복기 귀인(시장 × 전략 × 검출기 × 청산 사유) 타입과 런타임 가드.
 *
 * 값·판정은 전부 서버(`review_attribution.v1` · `review_verdict.v1`)가 만든다. 화면은 옮기고 그리기만 한다:
 * 판정 문장(`verdicts[].text`)·표본 게이트(`n/required`)·비율 bp·R bp 는 서버 값 그대로, 모르는 값은 null + 사유.
 * 금액은 10진 문자열(반올림 없음), bp 는 정수(음수 가능).
 */
import { fail, has, lenientList, list, looseId, nullableObj, num, obj, oneOf, opt, str, strOrNull, timeOrNull, dateOrNull, type Obj, type RowDefect } from './guard';
import { signedIntOrNull } from './valuation';

export const REVIEW_SCOPES = ['KR', 'US', 'ALL'] as const;
export type ReviewScope = (typeof REVIEW_SCOPES)[number];
export const REVIEW_PERIODS = ['TODAY', 'WEEK', 'MONTH', 'ALL'] as const;
export type ReviewPeriod = (typeof REVIEW_PERIODS)[number];

const PATH_KINDS = ['DETECTOR', 'DISCOVERY_AXIS', 'SETUP', 'UNKNOWN'] as const;
const VERDICT_STATUSES = ['FIRED', 'NOT_FIRED', 'INSUFFICIENT_SAMPLE'] as const;
const SEVERITIES = ['WARN', 'INFO'] as const;
const STAGES = ['SCENARIO', 'TRIGGER', 'FILL'] as const;
const PATH_STATUSES = ['COMPLETE', 'PARTIAL', 'MISSING'] as const;
const UNITS = ['R', 'PCT'] as const;
const BAR_STATUSES = ['OK', 'PARTIAL', 'UNREADABLE', 'NOT_NEEDED'] as const;
const MARKETS = ['KR', 'US'] as const;

export interface EntryPath {
  kind: (typeof PATH_KINDS)[number];
  code: string;
  basis: string;
  blank_reason: string | null;
}

export interface Verdict {
  code: string;
  rule: string;
  severity: (typeof SEVERITIES)[number];
  status: (typeof VERDICT_STATUSES)[number];
  sample: string;
  n: number;
  required: number;
  metric: string;
  value_bp: number | null;
  threshold_bp: number;
  /** 서버가 쓴 판정 문장 — 화면은 그대로 옮긴다. */
  text: string;
}

export interface Funnel {
  candidates: number;
  scenario_ready: number;
  triggered: number;
  filled: number;
  conversion: { scenario_bp: number | null; trigger_bp: number | null; fill_bp: number | null };
  drops: { stage: (typeof STAGES)[number]; reason: string; count: number }[];
}

export interface Tally {
  n: number;
  r_sum_bp: number | null;
  median_bp: number | null;
}

export interface NoTradeBlock {
  records: number;
  by_reason: { reason: string; count: number }[];
  labeled: number;
  pending: number;
  not_filled: number;
  flat: number;
  missed: Tally;
  avoided: Tally;
  basis: string;
}

export interface MoneyRow {
  currency: string;
  trades: number;
  net: string;
  fees: string;
  gross_before_fees: string;
  gross_profit: string;
  gross_loss: string;
  profit_factor_bp: number | null;
  profit_factor_blank_reason: string | null;
  max_drawdown: string;
  slippage: string | null;
  basis: string;
}

export interface RBlock {
  n: number;
  mean_bp: number | null;
  median_bp: number | null;
  avg_win_bp: number | null;
  avg_loss_bp: number | null;
  profit_factor_bp: number | null;
  profit_factor_blank_reason: string | null;
  max_drawdown_bp: number | null;
}

export interface Performance {
  closed: number;
  eligible: number;
  excluded: { HUMAN: number; UNKNOWN: number };
  wins: number;
  losses: number;
  breakeven: number;
  win_rate_bp: number | null;
  r: RBlock | null;
  r_blank_reason: string | null;
  money: MoneyRow[];
  holding: { n: number; median_sessions: number | null; max_sessions: number | null };
  evidence_label: string;
}

export interface Spread {
  n: number;
  median_bp: number | null;
  p25_bp: number | null;
  p75_bp: number | null;
}

export interface Management {
  unit: string;
  exits: { class: string; family: string; exits: number; lots_closed: number; net_r: { n: number; mean_bp: number | null; median_bp: number | null } }[];
  mfe: Spread;
  mae: Spread;
  capture: Spread & { room_1r: { n: number; median_bp: number | null } };
  after_stop: { complete: number; pending: number; reclaimed: number; rate_bp: number | null };
  after_take: { complete: number; pending: number; median_further_bp: number | null; mean_further_bp: number | null };
  after_time: { complete: number; pending: number; median_close_bp: number | null; up: number; down: number };
  horizon_sessions: number;
  path_basis: string;
  /** 쓰지 않은 익절 규칙을 청산된 거래의 일봉에 다시 대 본 값(서버 `review_alternative_exits.v1`); 없는 서버면 []. */
  alternative_exits: AltExitRollup[];
}

export interface AltExitRollup {
  rule: string;
  lots: number;
  fired: number;
  better: number;
  worse: number;
  median_vs_actual_bp: number | null;
  mean_vs_actual_bp: number | null;
}

export interface AttrGroup {
  key: string;
  market: 'KR' | 'US' | null;
  strategy_id: string;
  path: EntryPath;
  funnel: Funnel;
  no_trade: NoTradeBlock;
  performance: Performance;
  management: Management;
  verdicts: Verdict[];
  fired: number;
  sample: { eligible: number; required: number };
}

export interface PostExit {
  unit: (typeof UNITS)[number];
  sessions: number;
  horizon: number;
  complete: boolean;
  path_bp: number[];
  max_high_bp: number | null;
  min_low_bp: number | null;
  close_bp: number | null;
  reclaimed_entry: boolean;
  reclaim_session: number | null;
}

export interface ExitLeg {
  class: string;
  family: string;
  cause: string | null;
  qty: string;
  price: string | null;
  at: string | null;
  post: PostExit | null;
  post_blank_reason: string | null;
}

export interface AttrTrade {
  position_id: string;
  market: 'KR' | 'US';
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  strategy_id: string;
  path: EntryPath;
  candidate_id: string | null;
  sleeve: string | null;
  currency: string;
  opened_at: string | null;
  closed_at: string | null;
  entry_date: string | null;
  exit_date: string | null;
  holding_sessions: number | null;
  qty: string | null;
  avg_entry: string | null;
  avg_exit: string | null;
  initial_stop: string | null;
  last_stop: string | null;
  realized_pnl: string;
  fees: string;
  net_r_bp: number | null;
  gross_r_bp: number | null;
  exit_class: string;
  eligible: boolean;
  path_metrics: {
    status: (typeof PATH_STATUSES)[number];
    unit: (typeof UNITS)[number];
    mfe_bp: number | null;
    mae_bp: number | null;
    capture_bp: number | null;
    blank_reason: string | null;
  };
  exits: ExitLeg[];
  blank_reason: string | null;
}

export interface AttributionData {
  market: ReviewScope;
  period: { code: ReviewPeriod; dates: { market: 'KR' | 'US'; from: string | null; to: string | null }[]; basis: string };
  rules: { attribution: string; verdict: string; post_exit_sessions: number; path_basis: string; r_basis: string };
  accounts: { market: 'KR' | 'US'; account_id: string | null; currency: string | null; blank_reason: string | null }[];
  totals: AttrGroup[];
  groups: AttrGroup[];
  combined: AttrGroup[] | null;
  trades: AttrTrade[];
  trades_total_count: number;
  trades_truncated: boolean;
  bars: { market: 'KR' | 'US'; status: (typeof BAR_STATUSES)[number]; instruments: number; with_bars: number; missing: string[]; blank_reason: string | null }[];
  gaps: { field: string; reason: string }[];
  row_defects: { table: string; key: string; reason: string }[];
  blank_reason: string | null;
  defects: RowDefect[];
}

const bp = (o: Obj, k: string, p: string) => signedIntOrNull(has(o, k, p), `${p}.${k}`);
const n = (o: Obj, k: string, p: string) => num(has(o, k, p), `${p}.${k}`);
const s = (o: Obj, k: string, p: string) => str(has(o, k, p), `${p}.${k}`);
const sn = (o: Obj, k: string, p: string) => strOrNull(has(o, k, p), `${p}.${k}`);
const sub = (o: Obj, k: string, p: string) => obj(has(o, k, p), `${p}.${k}`);

/** 진입 경로(서버 `path`) — 셋업 성과판(`setupPerformance.ts`)과 같은 모양. */
export function parsePath(value: unknown, p: string): EntryPath {
  const o = obj(value, p);
  return { kind: oneOf(has(o, 'kind', p), `${p}.kind`, PATH_KINDS), code: s(o, 'code', p), basis: s(o, 'basis', p), blank_reason: sn(o, 'blank_reason', p) };
}

/** 판정 한 줄(서버 `verdicts[]`) — 셋업 성과판과 같은 모양. */
export function parseVerdict(value: unknown, p: string): Verdict {
  const o = obj(value, p);
  return {
    code: s(o, 'code', p),
    rule: s(o, 'rule', p),
    severity: oneOf(has(o, 'severity', p), `${p}.severity`, SEVERITIES),
    status: oneOf(has(o, 'status', p), `${p}.status`, VERDICT_STATUSES),
    sample: s(o, 'sample', p),
    n: n(o, 'n', p),
    required: n(o, 'required', p),
    metric: s(o, 'metric', p),
    value_bp: bp(o, 'value_bp', p),
    threshold_bp: n(o, 'threshold_bp', p),
    text: s(o, 'text', p),
  };
}

function parseTally(o: Obj, p: string): Tally {
  return { n: n(o, 'n', p), r_sum_bp: bp(o, 'r_sum_bp', p), median_bp: bp(o, 'median_bp', p) };
}

function parseSpread(o: Obj, p: string): Spread {
  return { n: n(o, 'n', p), median_bp: bp(o, 'median_bp', p), p25_bp: bp(o, 'p25_bp', p), p75_bp: bp(o, 'p75_bp', p) };
}

/** 원장 성과(서버 `performance` — 리뷰 귀속 커널의 한 묶음) — 셋업 성과판과 같은 모양. */
export function parsePerformance(value: unknown, pp: string): Performance {
  const pf = obj(value, pp);
  const ex = sub(pf, 'excluded', pp);
  const hold = sub(pf, 'holding', pp);
  return {
    closed: n(pf, 'closed', pp),
    eligible: n(pf, 'eligible', pp),
    excluded: { HUMAN: n(ex, 'HUMAN', pp), UNKNOWN: n(ex, 'UNKNOWN', pp) },
    wins: n(pf, 'wins', pp),
    losses: n(pf, 'losses', pp),
    breakeven: n(pf, 'breakeven', pp),
    win_rate_bp: bp(pf, 'win_rate_bp', pp),
    r: nullableObj(has(pf, 'r', pp), `${pp}.r`, (r, rp) => ({
      n: n(r, 'n', rp),
      mean_bp: bp(r, 'mean_bp', rp),
      median_bp: bp(r, 'median_bp', rp),
      avg_win_bp: bp(r, 'avg_win_bp', rp),
      avg_loss_bp: bp(r, 'avg_loss_bp', rp),
      profit_factor_bp: bp(r, 'profit_factor_bp', rp),
      profit_factor_blank_reason: sn(r, 'profit_factor_blank_reason', rp),
      max_drawdown_bp: bp(r, 'max_drawdown_bp', rp),
    })),
    r_blank_reason: sn(pf, 'r_blank_reason', pp),
    money: list(has(pf, 'money', pp), `${pp}.money`, (x, xp) => {
      const mo = obj(x, xp);
      return {
        currency: s(mo, 'currency', xp),
        trades: n(mo, 'trades', xp),
        net: s(mo, 'net', xp),
        fees: s(mo, 'fees', xp),
        gross_before_fees: s(mo, 'gross_before_fees', xp),
        gross_profit: s(mo, 'gross_profit', xp),
        gross_loss: s(mo, 'gross_loss', xp),
        profit_factor_bp: bp(mo, 'profit_factor_bp', xp),
        profit_factor_blank_reason: sn(mo, 'profit_factor_blank_reason', xp),
        max_drawdown: s(mo, 'max_drawdown', xp),
        slippage: sn(mo, 'slippage', xp),
        basis: s(mo, 'basis', xp),
      };
    }),
    holding: { n: n(hold, 'n', pp), median_sessions: bp(hold, 'median_sessions', pp), max_sessions: bp(hold, 'max_sessions', pp) },
    evidence_label: s(pf, 'evidence_label', pp),
  };
}

/** 일봉 원천 한 줄(서버 `bars[]`) — 셋업 성과판과 같은 모양. */
export function parseBarSource(b: unknown, bp_: string): AttributionData['bars'][number] {
  const x = obj(b, bp_);
  return {
    market: oneOf(has(x, 'market', bp_), `${bp_}.market`, MARKETS),
    status: oneOf(has(x, 'status', bp_), `${bp_}.status`, BAR_STATUSES),
    instruments: n(x, 'instruments', bp_),
    with_bars: n(x, 'with_bars', bp_),
    missing: list(has(x, 'missing', bp_), `${bp_}.missing`, (m, mp) => str(m, mp)),
    blank_reason: sn(x, 'blank_reason', bp_),
  };
}

function parseGroup(value: unknown, p: string): AttrGroup {
  const o = obj(value, p);
  const market = has(o, 'market', p);
  const f = sub(o, 'funnel', p);
  const fp = `${p}.funnel`;
  const conv = sub(f, 'conversion', fp);
  const nt = sub(o, 'no_trade', p);
  const ntp = `${p}.no_trade`;
  const m = sub(o, 'management', p);
  const mp = `${p}.management`;
  const cap = sub(m, 'capture', mp);
  const room = sub(cap, 'room_1r', `${mp}.capture`);
  const as_ = sub(m, 'after_stop', mp);
  const at = sub(m, 'after_take', mp);
  const ati = sub(m, 'after_time', mp);
  const sample = sub(o, 'sample', p);
  return {
    key: s(o, 'key', p),
    market: market === null ? null : oneOf(market, `${p}.market`, MARKETS),
    strategy_id: s(o, 'strategy_id', p),
    path: parsePath(has(o, 'path', p), `${p}.path`),
    funnel: {
      candidates: n(f, 'candidates', fp),
      scenario_ready: n(f, 'scenario_ready', fp),
      triggered: n(f, 'triggered', fp),
      filled: n(f, 'filled', fp),
      conversion: { scenario_bp: bp(conv, 'scenario_bp', fp), trigger_bp: bp(conv, 'trigger_bp', fp), fill_bp: bp(conv, 'fill_bp', fp) },
      drops: list(has(f, 'drops', fp), `${fp}.drops`, (d, dp) => {
        const x = obj(d, dp);
        return { stage: oneOf(has(x, 'stage', dp), `${dp}.stage`, STAGES), reason: s(x, 'reason', dp), count: n(x, 'count', dp) };
      }),
    },
    no_trade: {
      records: n(nt, 'records', ntp),
      by_reason: list(has(nt, 'by_reason', ntp), `${ntp}.by_reason`, (r, rp) => {
        const x = obj(r, rp);
        return { reason: s(x, 'reason', rp), count: n(x, 'count', rp) };
      }),
      labeled: n(nt, 'labeled', ntp),
      pending: n(nt, 'pending', ntp),
      not_filled: n(nt, 'not_filled', ntp),
      flat: n(nt, 'flat', ntp),
      missed: parseTally(sub(nt, 'missed', ntp), `${ntp}.missed`),
      avoided: parseTally(sub(nt, 'avoided', ntp), `${ntp}.avoided`),
      basis: s(nt, 'basis', ntp),
    },
    performance: parsePerformance(has(o, 'performance', p), `${p}.performance`),
    management: {
      unit: s(m, 'unit', mp),
      exits: list(has(m, 'exits', mp), `${mp}.exits`, (x, xp) => {
        const e = obj(x, xp);
        const r = sub(e, 'net_r', xp);
        return {
          class: s(e, 'class', xp),
          family: s(e, 'family', xp),
          exits: n(e, 'exits', xp),
          lots_closed: n(e, 'lots_closed', xp),
          net_r: { n: n(r, 'n', xp), mean_bp: bp(r, 'mean_bp', xp), median_bp: bp(r, 'median_bp', xp) },
        };
      }),
      mfe: parseSpread(sub(m, 'mfe', mp), `${mp}.mfe`),
      mae: parseSpread(sub(m, 'mae', mp), `${mp}.mae`),
      capture: { ...parseSpread(cap, `${mp}.capture`), room_1r: { n: n(room, 'n', mp), median_bp: bp(room, 'median_bp', mp) } },
      after_stop: { complete: n(as_, 'complete', mp), pending: n(as_, 'pending', mp), reclaimed: n(as_, 'reclaimed', mp), rate_bp: bp(as_, 'rate_bp', mp) },
      after_take: { complete: n(at, 'complete', mp), pending: n(at, 'pending', mp), median_further_bp: bp(at, 'median_further_bp', mp), mean_further_bp: bp(at, 'mean_further_bp', mp) },
      after_time: { complete: n(ati, 'complete', mp), pending: n(ati, 'pending', mp), median_close_bp: bp(ati, 'median_close_bp', mp), up: n(ati, 'up', mp), down: n(ati, 'down', mp) },
      horizon_sessions: n(m, 'horizon_sessions', mp),
      path_basis: s(m, 'path_basis', mp),
      alternative_exits: (() => {
        const raw = opt(m, 'alternative_exits');
        if (raw === null) return [];
        return list(raw, `${mp}.alternative_exits`, (x, xp) => {
          const e = obj(x, xp);
          return {
            rule: s(e, 'rule', xp),
            lots: n(e, 'lots', xp),
            fired: n(e, 'fired', xp),
            better: n(e, 'better', xp),
            worse: n(e, 'worse', xp),
            median_vs_actual_bp: bp(e, 'median_vs_actual_bp', xp),
            mean_vs_actual_bp: bp(e, 'mean_vs_actual_bp', xp),
          };
        });
      })(),
    },
    verdicts: list(has(o, 'verdicts', p), `${p}.verdicts`, parseVerdict),
    fired: n(o, 'fired', p),
    sample: { eligible: n(sample, 'eligible', p), required: n(sample, 'required', p) },
  };
}

function parsePost(value: unknown, p: string): PostExit | null {
  return nullableObj(value, p, (o) => ({
    unit: oneOf(has(o, 'unit', p), `${p}.unit`, UNITS),
    sessions: n(o, 'sessions', p),
    horizon: n(o, 'horizon', p),
    complete: has(o, 'complete', p) === true,
    path_bp: list(has(o, 'path_bp', p), `${p}.path_bp`, (v, vp) => {
      const x = signedIntOrNull(v, vp);
      if (x === null) fail(vp, '정수', v);
      return x;
    }),
    max_high_bp: bp(o, 'max_high_bp', p),
    min_low_bp: bp(o, 'min_low_bp', p),
    close_bp: bp(o, 'close_bp', p),
    reclaimed_entry: has(o, 'reclaimed_entry', p) === true,
    reclaim_session: bp(o, 'reclaim_session', p),
  }));
}

function parseTrade(value: unknown, p: string): AttrTrade {
  const o = obj(value, p);
  const pm = sub(o, 'path_metrics', p);
  const pmp = `${p}.path_metrics`;
  return {
    position_id: s(o, 'position_id', p),
    market: oneOf(has(o, 'market', p), `${p}.market`, MARKETS),
    instrument_id: s(o, 'instrument_id', p),
    symbol: sn(o, 'symbol', p),
    name: sn(o, 'name', p),
    strategy_id: s(o, 'strategy_id', p),
    path: parsePath(has(o, 'path', p), `${p}.path`),
    candidate_id: sn(o, 'candidate_id', p),
    sleeve: sn(o, 'sleeve', p),
    currency: s(o, 'currency', p),
    opened_at: timeOrNull(has(o, 'opened_at', p), `${p}.opened_at`),
    closed_at: timeOrNull(has(o, 'closed_at', p), `${p}.closed_at`),
    entry_date: dateOrNull(has(o, 'entry_date', p), `${p}.entry_date`),
    exit_date: dateOrNull(has(o, 'exit_date', p), `${p}.exit_date`),
    holding_sessions: bp(o, 'holding_sessions', p),
    qty: sn(o, 'qty', p),
    avg_entry: sn(o, 'avg_entry', p),
    avg_exit: sn(o, 'avg_exit', p),
    initial_stop: sn(o, 'initial_stop', p),
    last_stop: sn(o, 'last_stop', p),
    realized_pnl: s(o, 'realized_pnl', p),
    fees: s(o, 'fees', p),
    net_r_bp: bp(o, 'net_r_bp', p),
    gross_r_bp: bp(o, 'gross_r_bp', p),
    exit_class: s(o, 'exit_class', p),
    eligible: has(o, 'eligible', p) === true,
    path_metrics: {
      status: oneOf(has(pm, 'status', pmp), `${pmp}.status`, PATH_STATUSES),
      unit: oneOf(has(pm, 'unit', pmp), `${pmp}.unit`, UNITS),
      mfe_bp: bp(pm, 'mfe_bp', pmp),
      mae_bp: bp(pm, 'mae_bp', pmp),
      capture_bp: bp(pm, 'capture_bp', pmp),
      blank_reason: sn(pm, 'blank_reason', pmp),
    },
    exits: list(has(o, 'exits', p), `${p}.exits`, (x, xp) => {
      const e = obj(x, xp);
      return {
        class: s(e, 'class', xp),
        family: s(e, 'family', xp),
        cause: sn(e, 'cause', xp),
        qty: s(e, 'qty', xp),
        price: sn(e, 'price', xp),
        at: timeOrNull(has(e, 'at', xp), `${xp}.at`),
        post: parsePost(has(e, 'post', xp), `${xp}.post`),
        post_blank_reason: sn(e, 'post_blank_reason', xp),
      };
    }),
    blank_reason: sn(o, 'blank_reason', p),
  };
}

export function parseAttributionData(value: unknown, path: string): AttributionData {
  const o = obj(value, path);
  const defects: RowDefect[] = [];
  const period = sub(o, 'period', path);
  const pp = `${path}.period`;
  const rules = sub(o, 'rules', path);
  const rp = `${path}.rules`;
  const combined = has(o, 'combined', path);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, REVIEW_SCOPES),
    period: {
      code: oneOf(has(period, 'code', pp), `${pp}.code`, REVIEW_PERIODS),
      dates: list(has(period, 'dates', pp), `${pp}.dates`, (d, dp) => {
        const x = obj(d, dp);
        return { market: oneOf(has(x, 'market', dp), `${dp}.market`, MARKETS), from: dateOrNull(has(x, 'from', dp), `${dp}.from`), to: dateOrNull(has(x, 'to', dp), `${dp}.to`) };
      }),
      basis: s(period, 'basis', pp),
    },
    rules: {
      attribution: s(rules, 'attribution', rp),
      verdict: s(rules, 'verdict', rp),
      post_exit_sessions: n(rules, 'post_exit_sessions', rp),
      path_basis: s(rules, 'path_basis', rp),
      r_basis: s(rules, 'r_basis', rp),
    },
    accounts: list(has(o, 'accounts', path), `${path}.accounts`, (a, ap) => {
      const x = obj(a, ap);
      return { market: oneOf(has(x, 'market', ap), `${ap}.market`, MARKETS), account_id: sn(x, 'account_id', ap), currency: sn(x, 'currency', ap), blank_reason: sn(x, 'blank_reason', ap) };
    }),
    totals: list(has(o, 'totals', path), `${path}.totals`, parseGroup),
    groups: list(has(o, 'groups', path), `${path}.groups`, parseGroup),
    combined: combined === null ? null : list(combined, `${path}.combined`, parseGroup),
    trades: lenientList(has(o, 'trades', path), `${path}.trades`, parseTrade, defects, looseId('position_id')),
    trades_total_count: n(o, 'trades_total_count', path),
    trades_truncated: has(o, 'trades_truncated', path) === true,
    bars: list(has(o, 'bars', path), `${path}.bars`, parseBarSource),
    gaps: list(has(o, 'gaps', path), `${path}.gaps`, (g, gp) => {
      const x = obj(g, gp);
      return { field: s(x, 'field', gp), reason: s(x, 'reason', gp) };
    }),
    row_defects: list(has(o, 'row_defects', path), `${path}.row_defects`, (d, dp) => {
      const x = obj(d, dp);
      return { table: s(x, 'table', dp), key: s(x, 'key', dp), reason: s(x, 'reason', dp) };
    }),
    blank_reason: sn(o, 'blank_reason', path),
    defects,
  };
}

/** 한 묶음(전략×경로)의 거래 — 서버 거래 행을 같은 시장·전략·경로로 골라 보일 뿐(값은 그대로). 통합 묶음은 시장을 가리지 않는다. */
export function tradesOf(trades: readonly AttrTrade[], g: AttrGroup): AttrTrade[] {
  if (g.strategy_id === '') return g.market === null ? [...trades] : trades.filter((t) => t.market === g.market);
  return trades.filter((t) => (g.market === null || t.market === g.market) && t.strategy_id === g.strategy_id && t.path.code === g.path.code);
}

/** 청산 효율 분포 칸(표시용 묶음 — 값은 서버 bp 그대로 세기만 한다). */
export const CAPTURE_BINS: readonly { id: string; label: string; lo: number; hi: number }[] = [
  { id: 'neg', label: '0% 미만', lo: -Infinity, hi: 0 },
  { id: 'q1', label: '0–25%', lo: 0, hi: 2_500 },
  { id: 'q2', label: '25–50%', lo: 2_500, hi: 5_000 },
  { id: 'q3', label: '50–75%', lo: 5_000, hi: 7_500 },
  { id: 'q4', label: '75–100%', lo: 7_500, hi: 10_000 },
  { id: 'over', label: '100% 이상', lo: 10_000, hi: Infinity },
];

export function captureBins(trades: readonly AttrTrade[]): { id: string; label: string; count: number }[] {
  const values = trades.map((t) => t.path_metrics.capture_bp).filter((v): v is number => v !== null);
  return CAPTURE_BINS.map((b) => ({ id: b.id, label: b.label, count: values.filter((v) => v >= b.lo && v < b.hi).length }));
}
