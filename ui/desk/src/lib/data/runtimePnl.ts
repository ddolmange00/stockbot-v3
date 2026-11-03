/**
 * `ui.runtime_pnl.v1` — 계좌 손익(정민님 2026-10-27 "일별 pnl 월별 pnl … 누적으로 보면서 성장을 한눈에 볼 수 있는 차트 … 일 주 월
 * 단위로 나눠서 볼 수 있는 차트는 하나로", 시안 V2 = 자동매매 수익 탭). 생산자 = `stock-surface` `GET /api/v1/runtime/pnl?market=&account=`
 * (요청 때 읽음 — `surface_http/runtime/pnl.rs`).
 *
 * 규칙
 * - 금액은 서버 십진 문자열 그대로(화면은 더하거나 나누지 않는다). 기간 변동 · 달력 칸 · 곡선 점 · 월 합계 모두 서버 값.
 * - 한 응답에 기준 하나(`basis`): 모의 = 증권사 마감 잔고 기록(BROKER_ACCOUNT_DAY), 실계좌 = 토스 표본(TOSS_PNL_SAMPLE). 섞지 않는다.
 * - 마감은 날마다 기준을 단다(`close_basis`): 모의 계좌의 기록 없는 지난 세션은 증권사 체결 내역과 그날 종가로 복원한 마감
 *   (RESTORED_FROM_BROKER_FILLS, 정민님 10-27 "과거기록 남은거 있지 않냐") — 화면은 그 날을 조용히 "복원"으로 가른다.
 * - 수수료는 증권사 값(`fees`)과 모의 수수료표 계산(`fees_restored`)이 따로 온다 — 모의 계좌는 증권사가 수수료를 적지 않아(국장 0) 둘을
 *   나란히 보인다(`feeLines`).
 * - 값이 없으면 null + `<칸>_blank_reason`(응답 입구에서 문장으로) — 기록 없는 날은 빈 점 · 빈 칸으로 그리고 사유를 단다(0 이 아니다).
 * - 곡선의 일 · 주 · 월은 서버가 묶은 목록을 바꿔 그릴 뿐(화면이 묶지 않는다).
 */
import { fail, has, intOrNull, list, obj, oneOf, opt, parseEnvelope, str, strOrNull, type Envelope, type Obj } from './guard';
import { reasonSentence } from './reason';

export const RUNTIME_PNL_SCHEMA = 'ui.runtime_pnl.v1';
export const PNL_PERIODS = ['today', 'week', 'month', 'year', 'since_opening'] as const;
export type PnlPeriodId = (typeof PNL_PERIODS)[number];
export const PNL_SCALES = ['day', 'week', 'month'] as const;
export type PnlScale = (typeof PNL_SCALES)[number];
/** 체결 내역과 그날 종가로 복원한 마감(서버 `close_basis`). */
export const RESTORED_CLOSE = 'RESTORED_FROM_BROKER_FILLS';

const why = (o: Obj, key: string, path: string): string | null => strOrNull(opt(o, `${key}_blank_reason`) ?? null, `${path}.${key}_blank_reason`);
const s = (o: Obj, key: string, path: string): string | null => strOrNull(opt(o, key) ?? null, `${path}.${key}`);
const n = (o: Obj, key: string, path: string): number | null => intOrNull(opt(o, key) ?? null, `${path}.${key}`);
/** 값이 있는데 잠정인 까닭(서버 `provisional_reason` · `to_provisional_reason` — 사유 객체 `{code, text, …}` 또는 문장) → 문장, 없으면 null. */
function cause(o: Obj, key: string, path: string): string | null {
  const v = opt(o, key);
  if (v === null || v === undefined) return null;
  if (typeof v === 'string') return v;
  return reasonSentence(obj(v, `${path}.${key}`), `${path}.${key}`);
}
function bool(value: unknown, path: string): boolean {
  if (typeof value !== 'boolean') fail(path, '불리언', value);
  return value;
}

export interface PnlBaseline {
  amount: string;
  /** 개설 기준 세션(그 세션 마감 = 개설 금액). */
  session: string | null;
  opened_on: string | null;
  source: string;
}

/** 복원에 쓴 종가 한 줄 — 그 세션 마감 보유 수량 × 그 세션 일봉 종가. */
export interface PnlRestoredPrice {
  symbol: string;
  qty: string | null;
  /** 그 세션 일봉 종가 — 없으면 null + 사유(그 종목이 복원을 막은 까닭). */
  close: string | null;
  close_blank_reason: string | null;
  bar_day: string | null;
}

/** 그 세션까지의 체결로 다시 계산한 마감(서버 `restored`) — 현금 + 보유 평가. */
export interface PnlRestored {
  total: string | null;
  total_blank_reason: string | null;
  cash: string | null;
  holdings_value: string | null;
  holdings_value_blank_reason: string | null;
  /** 그 세션 체결 수 · 개설 이후 그 세션까지 체결 수. */
  fill_count: number | null;
  fills_through: number | null;
  prices: PnlRestoredPrice[];
}

/** 정정 전 마감 기록(서버 `original`) — 기록된 행 그대로(행은 고쳐 쓰지 않는다). */
export interface PnlOriginalClose {
  close_total: string;
  cash: string | null;
  orderable: string | null;
  read_at: string | null;
  source: string | null;
}

/** 마감 정정(서버 `restatement`, 런타임 세대 31 `account_day_restatement`) — 승인 · 까닭 한 줄씩. */
export interface PnlRestatement {
  no: number | null;
  cash: string | null;
  approval: string;
  cause: string;
  applied_at: string | null;
}

/** 거래일 하루 — 마감 총평가 · 앞 마감 대비 변동 · 실현 · 수수료 · 평가 변동(파생). */
export interface PnlDay {
  session: string;
  provisional: boolean;
  /** 잠정값의 까닭 — 마감했지만 마감 기록 전인 미장 세션(서버 DESK_PNL_US_SETTLE_PENDING: 증권사 야간 정산 전). 없으면 null. */
  provisional_reason: string | null;
  close_total: string | null;
  close_total_blank_reason: string | null;
  /** 마감 기준(BROKER_ACCOUNT_DAY · RESTORED_FROM_BROKER_FILLS · BROKER_BALANCE_NOW · TOSS_PNL_SAMPLE) — 옛 응답은 null. */
  close_basis: string | null;
  close_basis_text: string | null;
  /** 정정한 마감(서버 `close_restated`) — `close_total` 은 정정 값, 기록된 값은 `original`. 옛 응답은 false. */
  close_restated: boolean;
  original: PnlOriginalClose | null;
  restatement: PnlRestatement | null;
  change: string | null;
  change_blank_reason: string | null;
  change_pct: string | null;
  realized: string | null;
  /** 실현이 빈 사유(날짜를 가르지 못한 매도 · 원장 재생 거부 · 토스 미게시). */
  realized_blank_reason: string | null;
  realized_sells: number | null;
  fees: string | null;
  fees_blank_reason: string | null;
  fees_basis: string | null;
  /** 모의 수수료표로 그날 체결마다 계산한 수수료(증권사 값 옆에 비교용). */
  fees_restored: string | null;
  fees_restored_blank_reason: string | null;
  unrealized_change: string | null;
  restored: PnlRestored | null;
}

/** 기간(오늘 · 이번 주 · 이번 달 · 올해 · 개설 이후) 변동. */
export interface PnlPeriod {
  start: string | null;
  from_session: string | null;
  from_total: string | null;
  to_session: string | null;
  to_total: string | null;
  to_provisional: boolean;
  /** 끝 값이 잠정인 까닭(서버 `to_provisional_reason`) — 없으면 null. */
  to_provisional_reason: string | null;
  from_basis: string | null;
  to_basis: string | null;
  change: string | null;
  change_blank_reason: string | null;
  change_pct: string | null;
  realized: string | null;
  unrealized_change: string | null;
}

/** 곡선 한 점(일 = 세션, 주 · 월 = 그 묶음의 마지막 마감). */
export interface PnlPoint {
  session: string | null;
  from: string | null;
  value: string | null;
  value_blank_reason: string | null;
  provisional: boolean;
  /** 그 점 값(묶음의 마지막 마감)의 기준. */
  close_basis: string | null;
  sessions: number | null;
  sessions_with_record: number | null;
  sessions_restored: number | null;
}

export interface PnlMonth {
  month: string;
  from_total: string | null;
  to_total: string | null;
  to_provisional: boolean;
  to_provisional_reason: string | null;
  change: string | null;
  change_blank_reason: string | null;
  pct: string | null;
  realized: string | null;
  /** 그 달 날들의 수수료 합(증권사 기록 날은 증권사 값, 복원한 날은 수수료표 값). */
  fees: string | null;
  fees_blank_reason: string | null;
  fees_basis: string | null;
  /** 그 달 날들의 모의 수수료표 계산 합 — 한 날이라도 못 내면 null + 그 날을 적은 사유. */
  fees_restored: string | null;
  fees_restored_blank_reason: string | null;
  unrealized_change: string | null;
  sessions: number | null;
  sessions_with_record: number | null;
  sessions_restored: number | null;
}


export interface PnlData {
  market: 'KR' | 'US';
  account: string;
  currency: string;
  basis: string;
  basis_text: string | null;
  /** 이 응답에 나오는 마감 기준들. */
  close_bases: string[];
  /** 실계좌(토스)는 개설 기록이 없어 null + 사유 — 기간 시작은 첫 표본. */
  baseline: PnlBaseline | null;
  baseline_blank_reason: string | null;
  curve: { start: { kind: string; session: string | null; value: string | null }; day: PnlPoint[]; week: PnlPoint[]; month: PnlPoint[] };
  days: PnlDay[];
  periods: Record<PnlPeriodId, PnlPeriod>;
  months: PnlMonth[];
  /** 입출금을 손익과 가를 수 없는 원천(토스) — 기간 변동에 입출금이 섞인다. */
  flows_unknown: boolean;
  last_closed_session: string | null;
  rules: Record<string, string>;
  /** 판매수익(서버 `realized.sales_days` · `sales_months`) — 없으면(토스 · 옛 서버 · 실현 미판정) null + 사유. */
  sales: PnlSales | null;
  sales_blank_reason: string | null;
  /** 모의 계좌 id(주문 · 체결 기록을 같은 계좌로 읽는다) — 토스 · 계좌 없음은 null. */
  account_id: string | null;
  /** 매매 일지 통계(서버 `trade_stats`) — 없으면 null + 사유. */
  stats: PnlStats | null;
  stats_blank_reason: string | null;
}

/** 판매수익 한 줄 — 한 종목이 그날(또는 그달) 판 것의 합: 실현손익(수수료 · 세금 뺀 값), 판 주식의 원가, 수익률, 매도 주문 수. */
export interface PnlSaleRow {
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  realized: string | null;
  basis: string | null;
  pct: string | null;
  orders: number | null;
  days: number | null;
}

/** 판매수익 하루(서버 `sales_days`) — 그날 합계와 종목 줄. */
export interface PnlSaleDay {
  session: string;
  realized: string | null;
  pct: string | null;
  orders: number | null;
  instruments: PnlSaleRow[];
}

/** 판매수익 한 달(서버 `sales_months`) — 그달 합계와 종목별 합계 줄. */
export interface PnlSaleMonth {
  month: string;
  realized: string | null;
  pct: string | null;
  orders: number | null;
  days: number | null;
  instruments: PnlSaleRow[];
}

export interface PnlSales {
  days: PnlSaleDay[];
  months: PnlSaleMonth[];
}

/**
 * 매도 묶음 하나의 집계(서버 `trade_stats` — 기간 · 전략 · 셋업이 같은 모양, `pnl.rs` 모듈 문서 "Trade statistics"). 매도 1건 = 한
 * 로트가 한 매도 주문으로 한 세션에 판 것, 승 = 수수료 · 세금 뺀 실현 > 0. 값은 서버 문자열 그대로, 빈 칸은 `why` 의 문장.
 */
export const TALLY_KEYS = ['sales', 'wins', 'losses', 'even', 'realized', 'win_rate', 'avg', 'avg_win', 'avg_loss', 'payoff', 'pct'] as const;
export type TallyKey = (typeof TALLY_KEYS)[number];
export interface PnlTally {
  sales: number | null;
  wins: number | null;
  losses: number | null;
  even: number | null;
  realized: string | null;
  win_rate: string | null;
  avg: string | null;
  avg_win: string | null;
  avg_loss: string | null;
  payoff: string | null;
  pct: string | null;
  /** 칸마다 빈 사유(서버 `<칸>_blank_reason`) — 값이 있는 칸은 없다. */
  why: Partial<Record<TallyKey, string>>;
}

/** 기간 마감 곡선의 최대 낙폭(서버 `drawdown`) — 앞선 최고점 대비 가장 깊은 하락. */
export interface PnlDrawdown {
  amount: string | null;
  pct: string | null;
  peak: string | null;
  peak_session: string | null;
  /** 최고점이 기간 변동의 시작 값(개설 금액 · 앞 마감)인지. */
  peak_is_start: boolean;
  trough: string | null;
  trough_session: string | null;
  start: string | null;
  start_session: string | null;
  sessions: number | null;
  /** 값이 없어 건너뛴 세션 수(메우지 않음)와 첫 사유. */
  sessions_unvalued: number | null;
  unvalued_reason: string | null;
  /** 오늘 잠정 값이 든 곡선. */
  provisional: boolean;
  why: Partial<Record<'amount' | 'pct' | 'trough', string>>;
}

/** 전략별 · 셋업별 한 줄 — 셋업을 가르지 못한 매도는 사유 코드(`reason_code`)마다 한 줄, 그 문장은 `setup_blank_reason`. */
export interface PnlGroup extends PnlTally {
  strategy: string | null;
  versions: string[];
  setup: string | null;
  setup_blank_reason: string | null;
  reason_code: string | null;
}

export interface PnlStatsPeriod extends PnlTally {
  start: string | null;
  drawdown: PnlDrawdown | null;
  drawdown_blank_reason: string | null;
  by_strategy: PnlGroup[] | null;
  by_setup: PnlGroup[] | null;
  /** 묶음 표가 빈 사유(매도를 셀 수 없는 응답). */
  groups_blank_reason: string | null;
}

/** 매도 1건(서버 `trade_stats.trades[]`, 최근 것 먼저). */
export interface PnlTrade {
  session: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  lot_id: string;
  strategy: string;
  setup: string | null;
  setup_blank_reason: string | null;
  realized: string;
  pct: string | null;
  /** 서버 매도 결과(체결 행 `outcome` 과 같은 규칙, 11-03) — WIN 익절 · EVEN 본절(그 시장 ±본절 폭 안) · LOSS 손절. */
  result: 'WIN' | 'LOSS' | 'EVEN';
}

export interface PnlStats {
  /** 매도 1건의 단위(LOT_SELL_ORDER_SESSION) · 실현의 비용 기준(LEDGER_FEES_AND_TAXES). */
  unit: string;
  net_of: string;
  periods: Record<PnlPeriodId, PnlStatsPeriod>;
  trades: PnlTrade[] | null;
  trades_blank_reason: string | null;
}

export type PnlEnvelope = Envelope<typeof RUNTIME_PNL_SCHEMA, PnlData>;

function tallyOf(o: Obj, path: string): PnlTally {
  const out: PnlTally = { sales: null, wins: null, losses: null, even: null, realized: null, win_rate: null, avg: null, avg_win: null, avg_loss: null, payoff: null, pct: null, why: {} };
  for (const key of TALLY_KEYS) {
    if (key === 'sales' || key === 'wins' || key === 'losses' || key === 'even') out[key] = n(o, key, path);
    else out[key] = s(o, key, path);
    const reason = why(o, key, path);
    if (reason !== null) out.why[key] = reason;
  }
  return out;
}

function drawdownOf(value: unknown, path: string): PnlDrawdown | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const reasons: PnlDrawdown['why'] = {};
  for (const key of ['amount', 'pct', 'trough'] as const) {
    const reason = why(o, key, path);
    if (reason !== null) reasons[key] = reason;
  }
  return {
    amount: s(o, 'amount', path),
    pct: s(o, 'pct', path),
    peak: s(o, 'peak', path),
    peak_session: s(o, 'peak_session', path),
    peak_is_start: opt(o, 'peak_is_start') === true,
    trough: s(o, 'trough', path),
    trough_session: s(o, 'trough_session', path),
    start: s(o, 'start', path),
    start_session: s(o, 'start_session', path),
    sessions: n(o, 'sessions', path),
    sessions_unvalued: n(o, 'sessions_unvalued', path),
    unvalued_reason: cause(o, 'unvalued_reason', path),
    provisional: opt(o, 'provisional') === true,
    why: reasons,
  };
}

function groupOf(value: unknown, path: string): PnlGroup {
  const o = obj(value, path);
  return {
    ...tallyOf(o, path),
    strategy: s(o, 'strategy', path),
    versions: list(opt(o, 'versions') ?? [], `${path}.versions`, str),
    setup: s(o, 'setup', path),
    setup_blank_reason: why(o, 'setup', path),
    reason_code: s(o, 'reason_code', path),
  };
}

function groupsOf(value: unknown, path: string): PnlGroup[] | null {
  return value === null || value === undefined ? null : list(value, path, groupOf);
}

function statsPeriod(value: unknown, path: string): PnlStatsPeriod {
  const o = obj(value, path);
  return {
    ...tallyOf(o, path),
    start: s(o, 'start', path),
    drawdown: drawdownOf(opt(o, 'drawdown'), `${path}.drawdown`),
    drawdown_blank_reason: why(o, 'drawdown', path),
    by_strategy: groupsOf(opt(o, 'by_strategy'), `${path}.by_strategy`),
    by_setup: groupsOf(opt(o, 'by_setup'), `${path}.by_setup`),
    groups_blank_reason: why(o, 'by_strategy', path),
  };
}

function trade(value: unknown, path: string): PnlTrade {
  const o = obj(value, path);
  return {
    session: str(has(o, 'session', path), `${path}.session`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: s(o, 'symbol', path),
    name: s(o, 'name', path),
    lot_id: str(has(o, 'lot_id', path), `${path}.lot_id`),
    strategy: str(has(o, 'strategy', path), `${path}.strategy`),
    setup: s(o, 'setup', path),
    setup_blank_reason: why(o, 'setup', path),
    realized: str(has(o, 'realized', path), `${path}.realized`),
    pct: s(o, 'pct', path),
    result: oneOf(has(o, 'result', path), `${path}.result`, ['WIN', 'LOSS', 'EVEN'] as const),
  };
}

/** `trade_stats` — 없으면(옛 서버 · 계좌 답이 빈 응답) null 과 사유. */
function statsOf(o: Obj, path: string): { stats: PnlStats | null; why: string | null } {
  const value = opt(o, 'trade_stats');
  if (value === null || value === undefined) return { stats: null, why: why(o, 'trade_stats', path) ?? '서버가 매매 통계를 싣지 않음' };
  const t = obj(value, `${path}.trade_stats`);
  const tp = `${path}.trade_stats`;
  const periods = obj(has(t, 'periods', tp), `${tp}.periods`);
  const trades = opt(t, 'trades');
  return {
    stats: {
      unit: str(has(t, 'unit', tp), `${tp}.unit`),
      net_of: str(has(t, 'net_of', tp), `${tp}.net_of`),
      periods: Object.fromEntries(PNL_PERIODS.map((id) => [id, statsPeriod(has(periods, id, `${tp}.periods`), `${tp}.periods.${id}`)])) as Record<PnlPeriodId, PnlStatsPeriod>,
      trades: trades === null || trades === undefined ? null : list(trades, `${tp}.trades`, trade),
      trades_blank_reason: why(t, 'trades', tp),
    },
    why: null,
  };
}

function saleRow(value: unknown, path: string): PnlSaleRow {
  const o = obj(value, path);
  return {
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: s(o, 'symbol', path),
    name: s(o, 'name', path),
    realized: s(o, 'realized', path),
    basis: s(o, 'basis', path),
    pct: s(o, 'pct', path),
    orders: n(o, 'orders', path),
    days: n(o, 'days', path),
  };
}

function saleDay(value: unknown, path: string): PnlSaleDay {
  const o = obj(value, path);
  return {
    session: str(has(o, 'session', path), `${path}.session`),
    realized: s(o, 'realized', path),
    pct: s(o, 'pct', path),
    orders: n(o, 'orders', path),
    instruments: list(has(o, 'instruments', path), `${path}.instruments`, saleRow),
  };
}

function saleMonth(value: unknown, path: string): PnlSaleMonth {
  const o = obj(value, path);
  return {
    month: str(has(o, 'month', path), `${path}.month`),
    realized: s(o, 'realized', path),
    pct: s(o, 'pct', path),
    orders: n(o, 'orders', path),
    days: n(o, 'days', path),
    instruments: list(has(o, 'instruments', path), `${path}.instruments`, saleRow),
  };
}

/** `realized` 묶음의 판매수익 — 두 목록이 다 있으면 그것, 아니면 null 과 사유(묶음 사유 · 없으면 옛 서버). */
function salesOf(value: unknown, path: string): { sales: PnlSales | null; why: string | null } {
  if (value === null || value === undefined) return { sales: null, why: '서버가 판매수익을 싣지 않음' };
  const o = obj(value, path);
  const days = opt(o, 'sales_days');
  const months = opt(o, 'sales_months');
  if (Array.isArray(days) && Array.isArray(months)) {
    return { sales: { days: list(days, `${path}.sales_days`, saleDay), months: list(months, `${path}.sales_months`, saleMonth) }, why: null };
  }
  return { sales: null, why: why(o, 'sales', path) ?? '서버가 판매수익을 싣지 않음' };
}

function restoredPrice(value: unknown, path: string): PnlRestoredPrice {
  const o = obj(value, path);
  // 종가를 찾은 종목은 symbol · instrument_id 둘 다, 종가가 없는 종목은 instrument_id 만(서버 bd332b9f5 — 보유 종목 전부를 싣는다).
  const symbol = s(o, 'symbol', path) ?? str(has(o, 'instrument_id', path), `${path}.instrument_id`);
  return { symbol, qty: s(o, 'qty', path), close: s(o, 'close', path), close_blank_reason: why(o, 'close', path), bar_day: s(o, 'bar_day', path) };
}

function restoredOf(value: unknown, path: string): PnlRestored | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    total: s(o, 'total', path),
    total_blank_reason: why(o, 'total', path),
    cash: s(o, 'cash', path),
    holdings_value: s(o, 'holdings_value', path),
    holdings_value_blank_reason: why(o, 'holdings_value', path),
    fill_count: n(o, 'fill_count', path),
    fills_through: n(o, 'fills_through', path),
    prices: list(opt(o, 'prices') ?? [], `${path}.prices`, restoredPrice),
  };
}

function originalOf(value: unknown, path: string): PnlOriginalClose | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    close_total: str(has(o, 'close_total', path), `${path}.close_total`),
    cash: s(o, 'cash', path),
    orderable: s(o, 'orderable', path),
    read_at: s(o, 'read_at', path),
    source: s(o, 'source', path),
  };
}

function restatementOf(value: unknown, path: string): PnlRestatement | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    no: n(o, 'no', path),
    cash: s(o, 'cash', path),
    approval: str(has(o, 'approval', path), `${path}.approval`),
    cause: str(has(o, 'cause', path), `${path}.cause`),
    applied_at: s(o, 'applied_at', path),
  };
}

function day(value: unknown, path: string): PnlDay {
  const o = obj(value, path);
  return {
    session: str(has(o, 'session', path), `${path}.session`),
    provisional: bool(has(o, 'provisional', path), `${path}.provisional`),
    provisional_reason: cause(o, 'provisional_reason', path),
    close_total: s(o, 'close_total', path),
    close_total_blank_reason: why(o, 'close_total', path) ?? strOrNull(opt(o, 'blank_reason') ?? null, `${path}.blank_reason`),
    close_basis: s(o, 'close_basis', path),
    close_basis_text: s(o, 'close_basis_text', path),
    close_restated: opt(o, 'close_restated') === true,
    original: originalOf(opt(o, 'original'), `${path}.original`),
    restatement: restatementOf(opt(o, 'restatement'), `${path}.restatement`),
    change: s(o, 'change', path),
    change_blank_reason: why(o, 'change', path),
    change_pct: s(o, 'change_pct', path),
    realized: s(o, 'realized', path),
    realized_blank_reason: why(o, 'realized', path),
    realized_sells: n(o, 'realized_sells', path),
    fees: s(o, 'fees', path),
    fees_blank_reason: why(o, 'fees', path),
    fees_basis: s(o, 'fees_basis', path),
    fees_restored: s(o, 'fees_restored', path),
    fees_restored_blank_reason: why(o, 'fees_restored', path),
    unrealized_change: s(o, 'unrealized_change', path),
    restored: restoredOf(opt(o, 'restored'), `${path}.restored`),
  };
}

function period(value: unknown, path: string): PnlPeriod {
  const o = obj(value, path);
  return {
    start: s(o, 'start', path),
    from_session: s(o, 'from_session', path),
    from_total: s(o, 'from_total', path),
    to_session: s(o, 'to_session', path),
    to_total: s(o, 'to_total', path),
    to_provisional: opt(o, 'to_provisional') === true,
    to_provisional_reason: cause(o, 'to_provisional_reason', path),
    from_basis: s(o, 'from_basis', path),
    to_basis: s(o, 'to_basis', path),
    change: s(o, 'change', path),
    change_blank_reason: why(o, 'change', path),
    change_pct: s(o, 'change_pct', path),
    realized: s(o, 'realized', path),
    unrealized_change: s(o, 'unrealized_change', path),
  };
}

function point(value: unknown, path: string): PnlPoint {
  const o = obj(value, path);
  return {
    session: s(o, 'session', path),
    from: s(o, 'from', path),
    value: s(o, 'value', path),
    value_blank_reason: why(o, 'value', path),
    provisional: opt(o, 'provisional') === true,
    close_basis: s(o, 'close_basis', path),
    sessions: n(o, 'sessions', path),
    sessions_with_record: n(o, 'sessions_with_record', path),
    sessions_restored: n(o, 'sessions_restored', path),
  };
}

function month(value: unknown, path: string): PnlMonth {
  const o = obj(value, path);
  return {
    month: str(has(o, 'month', path), `${path}.month`),
    from_total: s(o, 'from_total', path),
    to_total: s(o, 'to_total', path),
    to_provisional: opt(o, 'to_provisional') === true,
    to_provisional_reason: cause(o, 'to_provisional_reason', path),
    change: s(o, 'change', path),
    change_blank_reason: why(o, 'change', path),
    pct: s(o, 'pct', path),
    realized: s(o, 'realized', path),
    fees: s(o, 'fees', path),
    fees_blank_reason: why(o, 'fees', path),
    fees_basis: s(o, 'fees_basis', path),
    fees_restored: s(o, 'fees_restored', path),
    fees_restored_blank_reason: why(o, 'fees_restored', path),
    unrealized_change: s(o, 'unrealized_change', path),
    sessions: n(o, 'sessions', path),
    sessions_with_record: n(o, 'sessions_with_record', path),
    sessions_restored: n(o, 'sessions_restored', path),
  };
}

export function parseRuntimePnl(raw: unknown): PnlEnvelope {
  return parseEnvelope(raw, RUNTIME_PNL_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const curve = obj(has(o, 'curve', path), `${path}.curve`);
    const cp = `${path}.curve`;
    const start = obj(has(curve, 'start', cp), `${cp}.start`);
    const periods = obj(has(o, 'periods', path), `${path}.periods`);
    const base = opt(o, 'baseline');
    const rules = obj(opt(o, 'rules') ?? {}, `${path}.rules`);
    const sales = salesOf(opt(o, 'realized'), `${path}.realized`);
    const stats = statsOf(o, path);
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
      account: str(has(o, 'account', path), `${path}.account`),
      currency: str(has(o, 'currency', path), `${path}.currency`),
      basis: str(has(o, 'basis', path), `${path}.basis`),
      basis_text: s(o, 'basis_text', path),
      close_bases: list(opt(o, 'close_bases') ?? [], `${path}.close_bases`, str),
      baseline:
        base === null || base === undefined
          ? null
          : (() => {
              const b = obj(base, `${path}.baseline`);
              const bp = `${path}.baseline`;
              return { amount: str(has(b, 'amount', bp), `${bp}.amount`), session: s(b, 'session', bp), opened_on: s(b, 'opened_on', bp), source: str(has(b, 'source', bp), `${bp}.source`) };
            })(),
      baseline_blank_reason: why(o, 'baseline', path),
      curve: {
        start: { kind: str(has(start, 'kind', `${cp}.start`), `${cp}.start.kind`), session: s(start, 'session', `${cp}.start`), value: s(start, 'value', `${cp}.start`) },
        day: list(has(curve, 'day', cp), `${cp}.day`, point),
        week: list(has(curve, 'week', cp), `${cp}.week`, point),
        month: list(has(curve, 'month', cp), `${cp}.month`, point),
      },
      days: list(has(o, 'days', path), `${path}.days`, day),
      periods: Object.fromEntries(PNL_PERIODS.map((id) => [id, period(has(periods, id, `${path}.periods`), `${path}.periods.${id}`)])) as Record<PnlPeriodId, PnlPeriod>,
      months: list(has(o, 'months', path), `${path}.months`, month),
      flows_unknown: bool(has(o, 'flows_unknown', path), `${path}.flows_unknown`),
      last_closed_session: s(o, 'last_closed_session', path),
      rules: Object.fromEntries(Object.entries(rules).map(([k, v]) => [k, str(v, `${path}.rules.${k}`)])),
      sales: sales.sales,
      sales_blank_reason: sales.why,
      account_id: s(o, 'account_id', path),
      stats: stats.stats,
      stats_blank_reason: stats.why,
    };
  });
}

/** 십진 문자열 → 수(그리기 · 비교용 — 글자는 서버 문자열을 쓴다). 값 없으면 null. */
export function decimal(v: string | null): number | null {
  if (v === null) return null;
  const x = Number(v);
  return Number.isFinite(x) ? x : null;
}

/** 곡선 한 점 — 그리기용 수(`value`)와 서버 글자(`text` — 머리 줄 · 계산은 이 글자로). */
export interface CurvePoint {
  label: string;
  value: number | null;
  text: string | null;
  provisional: boolean;
  reason: string | null;
  restored: boolean;
  sessionsRestored: number;
  /** 곡선 시작점(개설 금액 — 서버 `curve.start`). */
  start: boolean;
}

/**
 * 곡선 그리기 좌표 — 서버 점 순서 그대로, 시작점(개설 금액)을 맨 앞에. 빈 점(null)은 선을 끊는다. 개설 기준 세션의 점은 시작점이 그 값이라
 * 겹쳐 세우지 않는다(그 세션 마감 = 개설 금액 — 서버 `curve.start`).
 */
export function curvePoints(d: PnlData, scale: PnlScale): CurvePoint[] {
  const start = decimal(d.curve.start.value);
  const at = d.curve.start.session;
  const rows = d.curve[scale]
    .filter((p) => start === null || at === null || (p.session ?? '') > at)
    .map((p) => ({
      label: p.session ?? p.from ?? '',
      value: decimal(p.value),
      text: decimal(p.value) === null ? null : p.value,
      provisional: p.provisional,
      reason: p.value_blank_reason,
      restored: p.close_basis === RESTORED_CLOSE,
      sessionsRestored: p.sessions_restored ?? 0,
      start: false,
    }));
  return start === null
    ? rows
    : [{ label: at ?? '시작', value: start, text: d.curve.start.value, provisional: false, reason: null, restored: false, sessionsRestored: 0, start: true }, ...rows];
}


