/**
 * plan/UI.md §20 단계 6 조회 모델 — 계좌(`ui.account.v1`, Toss 실계좌 읽기 전용) · 시스템 데이터(`ui.data_health.v1`) ·
 * 로그 꼬리(`ui.log_tail.v1`)의 타입과 런타임 가드.
 *
 * 규칙(§14·§15·§16 가드와 같다)
 * - 적힌 필드만 통과시키고 모르는 필드는 버린다. 모르는 값은 `null` + 같은 객체(또는 형제 `*_blank_reason`)의 사유 — 0·빈 목록으로
 *   바꾸지 않는다(스냅샷이 없으면 보유는 `null` 이다).
 * - 금액·수량·비율은 10진 문자열. 토스가 준 값은 토스 문자열 그대로(지수 표기 `1E+2` 도 통과 — 화면은 원문으로), 서버가 더한 값은
 *   서버의 10진 문자열. 숫자로 바꾸지 않는다.
 * - 수집기 스냅샷·완결성 요약·적재 결과처럼 생산자 원문을 그대로 넘기는 칸은 JSON 그대로(구조 렌더러로만 그린다).
 * - 보유·체결 행은 행마다 검사한다(`lenientList` — 행 하나가 모델 전체를 깨지 않게).
 */
import {
  arr,
  blankReasonRequired,
  boolOrNull,
  dateOrNull,
  fail,
  has,
  intOrNull,
  jsonObjectOrNull,
  lenientList,
  list,
  looseId,
  nullableObj,
  num,
  numOrNull,
  obj,
  oneOf,
  oneOfOrNull,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  timeOrNull,
  type Envelope,
  type JsonObject,
  type Obj,
  type RowDefect,
} from './guard';
import { decimalOrNull } from './runtime';

export const STAGE6_SCHEMA = {
  account: 'ui.account.v1',
  dataHealth: 'ui.data_health.v1',
  logTail: 'ui.log_tail.v1',
} as const;

export const ACCOUNT_MARKETS = ['KR', 'US'] as const;
export type AccountMarket = (typeof ACCOUNT_MARKETS)[number];

/** 계약 공백(서버가 선언 — 화면이 만들지 않는다). */
export interface Stage6Gap {
  field: string;
  reason: string;
}

function gaps(value: unknown, path: string): Stage6Gap[] {
  return list(value, path, (g, p) => {
    const o = obj(g, p);
    return { field: str(has(o, 'field', p), `${p}.field`), reason: str(has(o, 'reason', p), `${p}.reason`) };
  });
}

/** 토스 10진 문자열(지수 표기 포함 — 원문 그대로). */
const TOSS_DECIMAL = /^[+-]?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?$/;

function tossDecimal(value: unknown, path: string): string {
  const s = str(value, path);
  if (!TOSS_DECIMAL.test(s)) fail(path, '10진 문자열', value);
  return s;
}

function tossDecimalOrNull(value: unknown, path: string): string | null {
  if (value === null) return null;
  return tossDecimal(value, path);
}

// ─────────────────────────────── ui.account.v1 ───────────────────────────────

export const BROKER_STATUSES = ['LIVE', 'STALE', 'NOT_WIRED', 'BROKEN'] as const;
export type BrokerStatus = (typeof BROKER_STATUSES)[number];

export interface BrokerHead {
  name: string;
  /** 늘 `READ_ONLY` — 이 표면에는 주문 능력이 없다. */
  authority: string;
  status: BrokerStatus;
  observed_at: string | null;
  snapshot_id: string | null;
  /** 가명 계좌 id 의 끝 네 자리만(`toss_acct_…abcd`). */
  account_ref: string | null;
  stale_after_sec: number;
  position_count: number | null;
  blank_reason: string | null;
}

export interface Holding {
  position_id: string;
  symbol: string;
  name: string;
  market: string;
  currency: string;
  quantity: string;
  avg_price: string;
  last_price: string;
  price_as_of: string | null;
  purchase_amount: string;
  market_value: string;
  market_value_after_cost: string;
  pnl: string;
  pnl_after_cost: string;
  /** 분수(0.0486 = 4.86%) — 토스 값. */
  pnl_rate: string;
  pnl_rate_after_cost: string;
  daily_pnl: string;
  daily_rate: string;
  commission: string;
  tax: string | null;
  /** 시장 계좌 NAV(그 통화 예수금 + 보유 평가) 대비 분수 — 서버 계산. 없는 시장 블록 밖 행(`other_holdings`)에는 키가 없다. */
  weight: string | null;
  weight_blank_reason: string | null;
}

function parseHolding(v: unknown, p: string): Holding {
  const o = obj(v, p);
  const s = (k: string) => str(has(o, k, p), `${p}.${k}`);
  const d = (k: string) => tossDecimal(has(o, k, p), `${p}.${k}`);
  return {
    position_id: s('position_id'),
    symbol: s('symbol'),
    name: s('name'),
    market: s('market'),
    currency: s('currency'),
    quantity: d('quantity'),
    avg_price: d('avg_price'),
    last_price: d('last_price'),
    price_as_of: timeOrNull(has(o, 'price_as_of', p), `${p}.price_as_of`),
    purchase_amount: d('purchase_amount'),
    market_value: d('market_value'),
    market_value_after_cost: d('market_value_after_cost'),
    pnl: d('pnl'),
    pnl_after_cost: d('pnl_after_cost'),
    pnl_rate: d('pnl_rate'),
    pnl_rate_after_cost: d('pnl_rate_after_cost'),
    daily_pnl: d('daily_pnl'),
    daily_rate: d('daily_rate'),
    commission: d('commission'),
    tax: tossDecimalOrNull(has(o, 'tax', p), `${p}.tax`),
    weight: decimalOrNull(opt(o, 'weight'), `${p}.weight`),
    weight_blank_reason: strOrNull(opt(o, 'weight_blank_reason'), `${p}.weight_blank_reason`),
  };
}

export const PERIODS = ['today', 'week', 'month', 'year'] as const;
export type PeriodKey = (typeof PERIODS)[number];

export interface RealizedPeriod {
  amount: string | null;
  start: string;
  through: string;
  fill_count: number;
  realized_count: number;
  unmatched_sells: number;
  blank_reason: string | null;
}

export interface Realized {
  currency: string;
  /** `MARKET_LOCAL` — 기간은 그 시장 현지 날짜로 자른다. */
  tz_basis: string;
  today: string | null;
  periods: Record<PeriodKey, RealizedPeriod> | null;
  unstamped: number | null;
  blank_reason: string | null;
}

function parseRealized(v: unknown, p: string): Realized {
  const o = obj(v, p);
  const periods = nullableObj(has(o, 'periods', p), `${p}.periods`, (po, pp) => {
    const out = {} as Record<PeriodKey, RealizedPeriod>;
    for (const key of PERIODS) {
      const q = obj(has(po, key, pp), `${pp}.${key}`);
      const qp = `${pp}.${key}`;
      out[key] = {
        amount: decimalOrNull(has(q, 'amount', qp), `${qp}.amount`),
        start: str(has(q, 'start', qp), `${qp}.start`),
        through: str(has(q, 'through', qp), `${qp}.through`),
        fill_count: num(has(q, 'fill_count', qp), `${qp}.fill_count`),
        realized_count: num(has(q, 'realized_count', qp), `${qp}.realized_count`),
        unmatched_sells: num(has(q, 'unmatched_sells', qp), `${qp}.unmatched_sells`),
        blank_reason: blankReasonRequired(q, qp),
      };
    }
    return out;
  });
  return {
    currency: str(has(o, 'currency', p), `${p}.currency`),
    tz_basis: str(has(o, 'tz_basis', p), `${p}.tz_basis`),
    today: dateOrNull(has(o, 'today', p), `${p}.today`),
    periods,
    unstamped: intOrNull(has(o, 'unstamped', p), `${p}.unstamped`),
    blank_reason: blankReasonRequired(o, p),
  };
}

export interface MarketTotals {
  holding_count: number;
  excluded_count: number;
  excluded_reason: string | null;
  purchase: string | null;
  market_value: string | null;
  market_value_after_cost: string | null;
  pnl: string | null;
  pnl_after_cost: string | null;
  pnl_rate: string | null;
  daily_pnl: string | null;
  commission: string | null;
  /** 그 시장 계좌 NAV = 그 통화 예수금 + 보유 평가(STRATEGY §1). */
  nav: string | null;
  nav_blank_reason: string | null;
}

export interface MarketBlock {
  market: AccountMarket;
  currency: string;
  holdings: Holding[] | null;
  holdings_blank_reason: string | null;
  cash: { amount: string | null; currency: string; blank_reason: string | null };
  totals: MarketTotals | null;
  totals_blank_reason: string | null;
  realized: Realized;
}

function parseMarket(v: unknown, p: string, defects: RowDefect[]): MarketBlock {
  const o = obj(v, p);
  const holdingsRaw = has(o, 'holdings', p);
  const cash = obj(has(o, 'cash', p), `${p}.cash`);
  const totals = nullableObj(has(o, 'totals', p), `${p}.totals`, (t, tp) => {
    const dec = (k: string) => decimalOrNull(has(t, k, tp), `${tp}.${k}`);
    return {
      holding_count: num(has(t, 'holding_count', tp), `${tp}.holding_count`),
      excluded_count: num(has(t, 'excluded_count', tp), `${tp}.excluded_count`),
      excluded_reason: strOrNull(has(t, 'excluded_reason', tp), `${tp}.excluded_reason`),
      purchase: dec('purchase'),
      market_value: dec('market_value'),
      market_value_after_cost: dec('market_value_after_cost'),
      pnl: dec('pnl'),
      pnl_after_cost: dec('pnl_after_cost'),
      pnl_rate: dec('pnl_rate'),
      daily_pnl: dec('daily_pnl'),
      commission: dec('commission'),
      nav: dec('nav'),
      nav_blank_reason: strOrNull(has(t, 'nav_blank_reason', tp), `${tp}.nav_blank_reason`),
    };
  });
  return {
    market: oneOf(has(o, 'market', p), `${p}.market`, ACCOUNT_MARKETS),
    currency: str(has(o, 'currency', p), `${p}.currency`),
    holdings: holdingsRaw === null ? null : lenientList(holdingsRaw, `${p}.holdings`, parseHolding, defects, looseId('symbol')),
    holdings_blank_reason: strOrNull(has(o, 'holdings_blank_reason', p), `${p}.holdings_blank_reason`),
    cash: {
      amount: tossDecimalOrNull(has(cash, 'amount', `${p}.cash`), `${p}.cash.amount`),
      currency: str(has(cash, 'currency', `${p}.cash`), `${p}.cash.currency`),
      blank_reason: blankReasonRequired(cash, `${p}.cash`),
    },
    totals,
    totals_blank_reason: strOrNull(has(o, 'totals_blank_reason', p), `${p}.totals_blank_reason`),
    realized: parseRealized(has(o, 'realized', p), `${p}.realized`),
  };
}

export interface Fill {
  order_id: string;
  market: AccountMarket | null;
  symbol: string;
  name: string | null;
  name_blank_reason: string | null;
  side: string | null;
  order_type: string | null;
  status: string | null;
  quantity: string | null;
  price: string | null;
  amount: string | null;
  commission: string | null;
  tax: string | null;
  currency: string | null;
  filled_at: string | null;
  local_date: string | null;
  settlement_date: string | null;
  realized_pnl: string | null;
  realized_status: string;
}

function parseFill(v: unknown, p: string): Fill {
  const o = obj(v, p);
  const s = (k: string) => strOrNull(has(o, k, p), `${p}.${k}`);
  const d = (k: string) => tossDecimalOrNull(has(o, k, p), `${p}.${k}`);
  return {
    order_id: str(has(o, 'order_id', p), `${p}.order_id`),
    market: oneOfOrNull(has(o, 'market', p), `${p}.market`, ACCOUNT_MARKETS),
    symbol: str(has(o, 'symbol', p), `${p}.symbol`),
    name: s('name'),
    name_blank_reason: s('name_blank_reason'),
    side: s('side'),
    order_type: s('order_type'),
    status: s('status'),
    quantity: d('quantity'),
    price: d('price'),
    amount: d('amount'),
    commission: d('commission'),
    tax: d('tax'),
    currency: s('currency'),
    filled_at: timeOrNull(has(o, 'filled_at', p), `${p}.filled_at`),
    local_date: dateOrNull(has(o, 'local_date', p), `${p}.local_date`),
    settlement_date: s('settlement_date'),
    realized_pnl: decimalOrNull(has(o, 'realized_pnl', p), `${p}.realized_pnl`),
    realized_status: str(has(o, 'realized_status', p), `${p}.realized_status`),
  };
}

export interface BrokerTotals {
  purchase_krw: string | null;
  market_krw: string | null;
  pnl_krw: string | null;
  pnl_rate: string | null;
  daily_pnl_krw: string | null;
  daily_pnl_rate: string | null;
  source: string;
  blank_reason: string | null;
}

export interface CapitalLatest {
  kst_date: string | null;
  observed_at: string | null;
  /** 그 표본의 판본(`capital_snapshot.v1` = 미장 보유 미포함 · v2) — 옛 서버면 null(판본 모름, v1 로 보지 않는다). */
  schema_version: string | null;
  /** `recompute-capital` 이 다시 계산한 표본이면 원래 판본(보통 `capital_snapshot.v1`), 아니면 null. */
  restated_from: string | null;
  status: string | null;
  nav_krw: string | null;
  components: JsonObject | null;
  fx: { pair: string | null; rate: string | null; as_of: string | null; status: string | null };
  blank_reason: string | null;
}

export interface Combined {
  /** `DISPLAY_ONLY` — 원화 환산 합계는 표시용(STRATEGY §1). */
  basis: string;
  broker_totals: BrokerTotals;
  capital: CapitalLatest | null;
  capital_blank_reason: string | null;
}

export interface CurvePoint {
  date: string;
  nav_krw: string | null;
  /** 그 날 표본의 판본 — `CapitalLatest.schema_version` 과 같은 뜻. */
  schema_version: string | null;
  restated_from: string | null;
  status: string | null;
  fx_status: string | null;
  /** 직전 값 있는 날 대비(서버 Dec 계산) — 첫 날·값 없는 날은 null. 옛 서버면 null. */
  change: string | null;
  blank_reason: string | null;
}

/** 곡선 요약의 한 점(날짜 · 값 원문). */
export interface CurveStat {
  date: string;
  value: string;
}

/** 곡선 요약 — 값 있는 날만으로 서버가 계산(시작 · 현재 · 최고 · 최저 · 기간 변화 · 변화율). */
export interface CurveStats {
  count: number;
  start: CurveStat;
  last: CurveStat;
  high: CurveStat;
  low: CurveStat;
  change: string | null;
  /** 분수 비율(0.0868 = +8.68%). */
  change_pct: string | null;
  change_pct_blank_reason: string | null;
}

/** 시장별 곡선의 한 날 — 그 시장 통화의 계좌 NAV(환산 없음). 값 없는 날은 null + 사유(0 아님). */
export interface MarketCurvePoint {
  date: string;
  value: string | null;
  /** MARKET_SAMPLE · CASH_ONLY · NOT_RECORDED · LIVE_SNAPSHOT — 그 날 값의 출처. */
  basis: string;
  change: string | null;
  blank_reason: string | null;
}

export interface MarketCurve {
  market: AccountMarket;
  currency: string;
  points: MarketCurvePoint[];
  stats: CurveStats | null;
  blank_reason: string | null;
}

export interface Flow {
  flow_id: string | null;
  kind: string | null;
  amount_krw: string | null;
  from_date: string | null;
  to_date: string | null;
  attribution_basis: string | null;
}

export interface Curve {
  basis: string;
  points: CurvePoint[];
  /** 원화 환산 곡선 요약(값 있는 날만) — 옛 서버면 null. */
  stats: CurveStats | null;
  /** 시장별 곡선(그 시장 통화) — 옛 서버(필드 없음)면 null. */
  markets: Record<AccountMarket, MarketCurve> | null;
  flows: Flow[];
  flow_adjusted: null;
  flow_adjusted_blank_reason: string | null;
  blank_reason: string | null;
}

export interface EntryReview {
  position_id: string | null;
  symbol: string | null;
  name: string | null;
  market: string | null;
  first_seen_at: string | null;
  entry_qty: string | null;
  entry_avg: string | null;
  scale_in_count: number | null;
  entry_style: string | null;
  buy_score: number | null;
  buy_score_grade: string | null;
  buy_score_status: string | null;
  buy_score_horizon: string | null;
  buy_score_frozen_at: string | null;
  stock_score: number | null;
  stock_score_grade: string | null;
  stock_score_status: string | null;
}

function parseReview(v: unknown, p: string): EntryReview {
  const o = obj(v, p);
  const s = (k: string) => strOrNull(opt(o, k), `${p}.${k}`);
  return {
    position_id: s('position_id'),
    symbol: s('symbol'),
    name: s('name'),
    market: s('market'),
    first_seen_at: timeOrNull(opt(o, 'first_seen_at'), `${p}.first_seen_at`),
    entry_qty: tossDecimalOrNull(opt(o, 'entry_qty'), `${p}.entry_qty`),
    entry_avg: tossDecimalOrNull(opt(o, 'entry_avg'), `${p}.entry_avg`),
    scale_in_count: numOrNull(opt(o, 'scale_in_count'), `${p}.scale_in_count`),
    entry_style: s('entry_style'),
    buy_score: numOrNull(opt(o, 'buy_score'), `${p}.buy_score`),
    buy_score_grade: s('buy_score_grade'),
    buy_score_status: s('buy_score_status'),
    buy_score_horizon: s('buy_score_horizon'),
    buy_score_frozen_at: timeOrNull(opt(o, 'buy_score_frozen_at'), `${p}.buy_score_frozen_at`),
    stock_score: numOrNull(opt(o, 'stock_score'), `${p}.stock_score`),
    stock_score_grade: s('stock_score_grade'),
    stock_score_status: s('stock_score_status'),
  };
}

export interface ServerDefect6 {
  table: string;
  key: string;
  reason: string;
}

export interface AccountData {
  broker: BrokerHead;
  markets: Record<AccountMarket, MarketBlock>;
  other_holdings: Holding[];
  fills: Fill[];
  fills_total_count: number;
  fills_truncated: boolean;
  fills_blank_reason: string | null;
  combined: Combined;
  curve: Curve;
  plan: { entry_reviews: EntryReview[]; blank_reason: string | null };
  gaps: Stage6Gap[];
  row_defects: ServerDefect6[];
  /** 가드가 뺀 행(형식 결함). */
  defects: RowDefect[];
}

export type AccountEnvelope = Envelope<typeof STAGE6_SCHEMA.account, AccountData>;

function curveStats(value: unknown, path: string): CurveStats | null {
  return nullableObj(value ?? null, path, (o, p) => {
    const at = (k: string): CurveStat => {
      const x = obj(has(o, k, p), `${p}.${k}`);
      return { date: str(has(x, 'date', `${p}.${k}`), `${p}.${k}.date`), value: tossDecimal(has(x, 'value', `${p}.${k}`), `${p}.${k}.value`) };
    };
    return {
      count: num(has(o, 'count', p), `${p}.count`),
      start: at('start'),
      last: at('last'),
      high: at('high'),
      low: at('low'),
      change: tossDecimalOrNull(has(o, 'change', p), `${p}.change`),
      change_pct: tossDecimalOrNull(has(o, 'change_pct', p), `${p}.change_pct`),
      change_pct_blank_reason: strOrNull(opt(o, 'change_pct_blank_reason') ?? null, `${p}.change_pct_blank_reason`),
    };
  });
}

function marketCurves(value: unknown, path: string): Record<AccountMarket, MarketCurve> | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, path);
  const one = (market: AccountMarket): MarketCurve => {
    const mp = `${path}.${market}`;
    const m = obj(has(o, market, path), mp);
    return {
      market,
      currency: str(has(m, 'currency', mp), `${mp}.currency`),
      points: list(has(m, 'points', mp), `${mp}.points`, (v, p) => {
        const c = obj(v, p);
        return {
          date: str(has(c, 'date', p), `${p}.date`),
          value: tossDecimalOrNull(has(c, 'value', p), `${p}.value`),
          basis: str(has(c, 'basis', p), `${p}.basis`),
          change: tossDecimalOrNull(has(c, 'change', p), `${p}.change`),
          blank_reason: blankReasonRequired(c, p),
        };
      }),
      stats: curveStats(has(m, 'stats', mp), `${mp}.stats`),
      blank_reason: blankReasonRequired(m, mp),
    };
  };
  return { KR: one('KR'), US: one('US') };
}

function parseAccountData(value: unknown, path: string): AccountData {
  const o = obj(value, path);
  const defects: RowDefect[] = [];
  const b = obj(has(o, 'broker', path), `${path}.broker`);
  const bp = `${path}.broker`;
  const markets = obj(has(o, 'markets', path), `${path}.markets`);
  const combined = obj(has(o, 'combined', path), `${path}.combined`);
  const cp = `${path}.combined`;
  const totals = obj(has(combined, 'broker_totals', cp), `${cp}.broker_totals`);
  const tp = `${cp}.broker_totals`;
  const curve = obj(has(o, 'curve', path), `${path}.curve`);
  const vp = `${path}.curve`;
  const plan = obj(has(o, 'plan', path), `${path}.plan`);
  const flowAdjusted = has(curve, 'flow_adjusted', vp);
  if (flowAdjusted !== null) fail(`${vp}.flow_adjusted`, 'null(생산자 없음)', flowAdjusted);
  return {
    broker: {
      name: str(has(b, 'name', bp), `${bp}.name`),
      authority: str(has(b, 'authority', bp), `${bp}.authority`),
      status: oneOf(has(b, 'status', bp), `${bp}.status`, BROKER_STATUSES),
      observed_at: timeOrNull(has(b, 'observed_at', bp), `${bp}.observed_at`),
      snapshot_id: strOrNull(has(b, 'snapshot_id', bp), `${bp}.snapshot_id`),
      account_ref: strOrNull(has(b, 'account_ref', bp), `${bp}.account_ref`),
      stale_after_sec: num(has(b, 'stale_after_sec', bp), `${bp}.stale_after_sec`),
      position_count: intOrNull(has(b, 'position_count', bp), `${bp}.position_count`),
      blank_reason: blankReasonRequired(b, bp),
    },
    markets: {
      KR: parseMarket(has(markets, 'KR', `${path}.markets`), `${path}.markets.KR`, defects),
      US: parseMarket(has(markets, 'US', `${path}.markets`), `${path}.markets.US`, defects),
    },
    other_holdings: lenientList(has(o, 'other_holdings', path), `${path}.other_holdings`, parseHolding, defects, looseId('symbol')),
    fills: lenientList(has(o, 'fills', path), `${path}.fills`, parseFill, defects, looseId('order_id')),
    fills_total_count: num(has(o, 'fills_total_count', path), `${path}.fills_total_count`),
    fills_truncated: has(o, 'fills_truncated', path) === true,
    fills_blank_reason: strOrNull(has(o, 'fills_blank_reason', path), `${path}.fills_blank_reason`),
    combined: {
      basis: str(has(combined, 'basis', cp), `${cp}.basis`),
      broker_totals: {
        purchase_krw: tossDecimalOrNull(opt(totals, 'purchase_krw'), `${tp}.purchase_krw`),
        market_krw: tossDecimalOrNull(opt(totals, 'market_krw'), `${tp}.market_krw`),
        pnl_krw: tossDecimalOrNull(opt(totals, 'pnl_krw'), `${tp}.pnl_krw`),
        pnl_rate: tossDecimalOrNull(opt(totals, 'pnl_rate'), `${tp}.pnl_rate`),
        daily_pnl_krw: tossDecimalOrNull(opt(totals, 'daily_pnl_krw'), `${tp}.daily_pnl_krw`),
        daily_pnl_rate: tossDecimalOrNull(opt(totals, 'daily_pnl_rate'), `${tp}.daily_pnl_rate`),
        source: str(has(totals, 'source', tp), `${tp}.source`),
        blank_reason: blankReasonRequired(totals, tp),
      },
      capital: nullableObj(has(combined, 'capital', cp), `${cp}.capital`, (c, pp) => {
        const fx = obj(has(c, 'fx', pp), `${pp}.fx`);
        return {
          kst_date: dateOrNull(has(c, 'kst_date', pp), `${pp}.kst_date`),
          observed_at: timeOrNull(has(c, 'observed_at', pp), `${pp}.observed_at`),
          schema_version: strOrNull(opt(c, 'schema_version'), `${pp}.schema_version`),
          restated_from: strOrNull(opt(c, 'restated_from'), `${pp}.restated_from`),
          status: strOrNull(has(c, 'status', pp), `${pp}.status`),
          nav_krw: tossDecimalOrNull(has(c, 'nav_krw', pp), `${pp}.nav_krw`),
          components: jsonObjectOrNull(has(c, 'components', pp), `${pp}.components`),
          fx: {
            pair: strOrNull(opt(fx, 'pair'), `${pp}.fx.pair`),
            rate: tossDecimalOrNull(opt(fx, 'rate'), `${pp}.fx.rate`),
            as_of: timeOrNull(opt(fx, 'as_of'), `${pp}.fx.as_of`),
            status: strOrNull(opt(fx, 'status'), `${pp}.fx.status`),
          },
          blank_reason: blankReasonRequired(c, pp),
        };
      }),
      capital_blank_reason: strOrNull(has(combined, 'capital_blank_reason', cp), `${cp}.capital_blank_reason`),
    },
    curve: {
      basis: str(has(curve, 'basis', vp), `${vp}.basis`),
      points: list(has(curve, 'points', vp), `${vp}.points`, (v, p) => {
        const c = obj(v, p);
        return {
          date: str(has(c, 'date', p), `${p}.date`),
          nav_krw: tossDecimalOrNull(has(c, 'nav_krw', p), `${p}.nav_krw`),
          schema_version: strOrNull(opt(c, 'schema_version'), `${p}.schema_version`),
          restated_from: strOrNull(opt(c, 'restated_from'), `${p}.restated_from`),
          status: strOrNull(has(c, 'status', p), `${p}.status`),
          fx_status: strOrNull(has(c, 'fx_status', p), `${p}.fx_status`),
          change: tossDecimalOrNull(opt(c, 'change'), `${p}.change`),
          blank_reason: blankReasonRequired(c, p),
        };
      }),
      stats: curveStats(opt(curve, 'stats'), `${vp}.stats`),
      markets: marketCurves(opt(curve, 'markets'), `${vp}.markets`),
      flows: list(has(curve, 'flows', vp), `${vp}.flows`, (v, p) => {
        const f = obj(v, p);
        const s = (k: string) => strOrNull(opt(f, k), `${p}.${k}`);
        return {
          flow_id: s('flow_id'),
          kind: s('kind'),
          amount_krw: tossDecimalOrNull(opt(f, 'amount_krw'), `${p}.amount_krw`),
          from_date: s('from_date'),
          to_date: s('to_date'),
          attribution_basis: s('attribution_basis'),
        };
      }),
      flow_adjusted: null,
      flow_adjusted_blank_reason: strOrNull(has(curve, 'flow_adjusted_blank_reason', vp), `${vp}.flow_adjusted_blank_reason`),
      blank_reason: blankReasonRequired(curve, vp),
    },
    plan: {
      entry_reviews: lenientList(has(plan, 'entry_reviews', `${path}.plan`), `${path}.plan.entry_reviews`, parseReview, defects, looseId('position_id')),
      blank_reason: blankReasonRequired(plan, `${path}.plan`),
    },
    gaps: gaps(has(o, 'gaps', path), `${path}.gaps`),
    row_defects: list(has(o, 'row_defects', path), `${path}.row_defects`, (v, p) => {
      const d = obj(v, p);
      return { table: str(has(d, 'table', p), `${p}.table`), key: str(has(d, 'key', p), `${p}.key`), reason: str(has(d, 'reason', p), `${p}.reason`) };
    }),
    defects,
  };
}

export function parseAccount(raw: unknown): AccountEnvelope {
  return parseEnvelope(raw, STAGE6_SCHEMA.account, parseAccountData);
}

// ─────────────────────────────── ui.data_health.v1 ───────────────────────────────

export interface LakeMarket {
  partition: string | null;
  status: 'OK' | 'MISSING' | 'UNREADABLE';
  generation: number | null;
  schema_version: string | null;
  committed_at: string | null;
  rows: number | null;
  quarantined: string[];
  latest_date: string | null;
  latest_rows: number | null;
  latest_instruments: number | null;
  dates: { date: string; rows: number; instruments: number }[];
  coverage: { date: string; sources: { source_id: string; scope: string }[]; no_trade: number; missing: number }[];
  coverage_blank_reason: string | null;
  malformed_lineage: number | null;
  blank_reason: string | null;
}

function parseLakeMarket(v: unknown, p: string): LakeMarket {
  const o = obj(v, p);
  const status = oneOf(has(o, 'status', p), `${p}.status`, ['OK', 'MISSING', 'UNREADABLE'] as const);
  const ok = status === 'OK';
  const n = (k: string) => (ok ? intOrNull(has(o, k, p), `${p}.${k}`) : null);
  return {
    partition: strOrNull(has(o, 'partition', p), `${p}.partition`),
    status,
    generation: n('generation'),
    schema_version: ok ? strOrNull(has(o, 'schema_version', p), `${p}.schema_version`) : null,
    committed_at: ok ? timeOrNull(has(o, 'committed_at', p), `${p}.committed_at`) : null,
    rows: n('rows'),
    quarantined: ok ? list(has(o, 'quarantined', p), `${p}.quarantined`, (q, qp) => str(q, qp)) : [],
    latest_date: ok ? dateOrNull(has(o, 'latest_date', p), `${p}.latest_date`) : null,
    latest_rows: n('latest_rows'),
    latest_instruments: n('latest_instruments'),
    dates: ok
      ? list(has(o, 'dates', p), `${p}.dates`, (d, dp) => {
          const x = obj(d, dp);
          return {
            date: str(has(x, 'date', dp), `${dp}.date`),
            rows: num(has(x, 'rows', dp), `${dp}.rows`),
            instruments: num(has(x, 'instruments', dp), `${dp}.instruments`),
          };
        })
      : [],
    coverage: ok
      ? list(has(o, 'coverage', p), `${p}.coverage`, (d, dp) => {
          const x = obj(d, dp);
          return {
            date: str(has(x, 'date', dp), `${dp}.date`),
            sources: list(has(x, 'sources', dp), `${dp}.sources`, (s, sp) => {
              const y = obj(s, sp);
              return { source_id: str(has(y, 'source_id', sp), `${sp}.source_id`), scope: str(has(y, 'scope', sp), `${sp}.scope`) };
            }),
            no_trade: num(has(x, 'no_trade', dp), `${dp}.no_trade`),
            missing: num(has(x, 'missing', dp), `${dp}.missing`),
          };
        })
      : [],
    coverage_blank_reason: ok ? strOrNull(has(o, 'coverage_blank_reason', p), `${p}.coverage_blank_reason`) : null,
    malformed_lineage: n('malformed_lineage'),
    blank_reason: blankReasonRequired(o, p),
  };
}

export interface IngestFile {
  file: string;
  date: string | null;
  bytes: number | null;
  modified_at: string | null;
  status: string;
}

export interface IngestMarket {
  latest_file: string | null;
  file_date: string | null;
  modified_at: string | null;
  started_at: string | null;
  finished_at: string | null;
  exit: number | null;
  /** `done … results=` 원문(JSON 그대로). */
  results: unknown;
  unfinished: boolean | null;
  last_line: string | null;
  last_line_at: string | null;
  lines: number | null;
  files: IngestFile[];
  blank_reason: string | null;
}

function parseIngest(v: unknown, p: string): IngestMarket {
  const o = obj(v, p);
  const exit = has(o, 'exit', p);
  return {
    latest_file: strOrNull(has(o, 'latest_file', p), `${p}.latest_file`),
    file_date: dateOrNull(has(o, 'file_date', p), `${p}.file_date`),
    modified_at: timeOrNull(has(o, 'modified_at', p), `${p}.modified_at`),
    started_at: timeOrNull(has(o, 'started_at', p), `${p}.started_at`),
    finished_at: timeOrNull(has(o, 'finished_at', p), `${p}.finished_at`),
    exit: exit === null ? null : (Number.isInteger(exit) ? (exit as number) : fail(`${p}.exit`, '정수 또는 null', exit)),
    results: has(o, 'results', p),
    unfinished: boolOrNull(has(o, 'unfinished', p), `${p}.unfinished`),
    last_line: strOrNull(has(o, 'last_line', p), `${p}.last_line`),
    last_line_at: timeOrNull(has(o, 'last_line_at', p), `${p}.last_line_at`),
    lines: intOrNull(has(o, 'lines', p), `${p}.lines`),
    files: list(has(o, 'files', p), `${p}.files`, (f, fp) => {
      const x = obj(f, fp);
      return {
        file: str(has(x, 'file', fp), `${fp}.file`),
        date: dateOrNull(has(x, 'date', fp), `${fp}.date`),
        bytes: intOrNull(has(x, 'bytes', fp), `${fp}.bytes`),
        modified_at: timeOrNull(has(x, 'modified_at', fp), `${fp}.modified_at`),
        status: str(has(x, 'status', fp), `${fp}.status`),
      };
    }),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
  };
}

export interface CollectorRow {
  state_dir: string;
  status: string;
  /** 감독기 몫(`running`·`pid`·`restarts`·`last_snapshot_at`·`health_stale`) — 원문. */
  supervisor: JsonObject | null;
  lifecycle_state: string | null;
  collector_state: string | null;
  markets: unknown;
  session: unknown;
  next_session: unknown;
  calendar_unknown: unknown;
  demand: unknown;
  hot: unknown;
  wire: unknown;
  rows_committed: number | null;
  quote_rows_committed: number | null;
  fault: string | null;
  blank_reason: string | null;
}

function parseCollector(v: unknown, p: string): CollectorRow {
  const o = obj(v, p);
  return {
    state_dir: str(has(o, 'state_dir', p), `${p}.state_dir`),
    status: str(has(o, 'status', p), `${p}.status`),
    supervisor: jsonObjectOrNull(opt(o, 'supervisor'), `${p}.supervisor`),
    lifecycle_state: strOrNull(opt(o, 'lifecycle_state'), `${p}.lifecycle_state`),
    collector_state: strOrNull(opt(o, 'collector_state'), `${p}.collector_state`),
    markets: opt(o, 'markets'),
    session: opt(o, 'session'),
    next_session: opt(o, 'next_session'),
    calendar_unknown: opt(o, 'calendar_unknown'),
    demand: opt(o, 'demand'),
    hot: opt(o, 'hot'),
    wire: opt(o, 'wire'),
    rows_committed: intOrNull(opt(o, 'rows_committed'), `${p}.rows_committed`),
    quote_rows_committed: intOrNull(opt(o, 'quote_rows_committed'), `${p}.quote_rows_committed`),
    fault: strOrNull(opt(o, 'fault'), `${p}.fault`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${p}.blank_reason`),
  };
}

export interface Authority {
  root: string;
  rust_marker: { present: boolean | null; valid: boolean | null; state_directory: string | null; blank_reason: string | null };
  sqlite_artifacts: { name: string; present: boolean | null }[];
  fence: 'RUST' | 'PYTHON_LEGACY' | null;
  fence_basis: string;
  fence_blank_reason: string | null;
  legacy_manifest: {
    present: boolean | null;
    schema: string | null;
    mode: string | null;
    pid: number | null;
    boot_id: string | null;
    desired_state: string | null;
    generation: number | null;
    updated_at: string | null;
    blank_reason: string | null;
  };
  supervisors: {
    state_dir: string;
    status: string;
    legacy_daemon_detected: boolean | null;
    legacy_autostart_detected: boolean | null;
    legacy_scan_incomplete: boolean | null;
    attestation: string | null;
    daemons: number | null;
    candidates: number | null;
    autostart: number | null;
    errors: number | null;
    blank_reason: string | null;
  }[];
  supervisors_blank_reason: string | null;
}

function parseAuthority(v: unknown, p: string): Authority {
  const o = obj(v, p);
  const m = obj(has(o, 'rust_marker', p), `${p}.rust_marker`);
  const mp = `${p}.rust_marker`;
  const l = obj(has(o, 'legacy_manifest', p), `${p}.legacy_manifest`);
  const lp = `${p}.legacy_manifest`;
  return {
    root: str(has(o, 'root', p), `${p}.root`),
    rust_marker: {
      present: boolOrNull(has(m, 'present', mp), `${mp}.present`),
      valid: boolOrNull(has(m, 'valid', mp), `${mp}.valid`),
      state_directory: strOrNull(has(m, 'state_directory', mp), `${mp}.state_directory`),
      blank_reason: blankReasonRequired(m, mp),
    },
    sqlite_artifacts: list(has(o, 'sqlite_artifacts', p), `${p}.sqlite_artifacts`, (a, ap) => {
      const x = obj(a, ap);
      return { name: str(has(x, 'name', ap), `${ap}.name`), present: boolOrNull(has(x, 'present', ap), `${ap}.present`) };
    }),
    fence: oneOfOrNull(has(o, 'fence', p), `${p}.fence`, ['RUST', 'PYTHON_LEGACY'] as const),
    fence_basis: str(has(o, 'fence_basis', p), `${p}.fence_basis`),
    fence_blank_reason: strOrNull(has(o, 'fence_blank_reason', p), `${p}.fence_blank_reason`),
    legacy_manifest: {
      present: boolOrNull(has(l, 'present', lp), `${lp}.present`),
      schema: strOrNull(opt(l, 'schema'), `${lp}.schema`),
      mode: strOrNull(opt(l, 'mode'), `${lp}.mode`),
      pid: numOrNull(opt(l, 'pid'), `${lp}.pid`),
      boot_id: strOrNull(opt(l, 'boot_id'), `${lp}.boot_id`),
      desired_state: strOrNull(opt(l, 'desired_state'), `${lp}.desired_state`),
      generation: numOrNull(opt(l, 'generation'), `${lp}.generation`),
      updated_at: timeOrNull(opt(l, 'updated_at'), `${lp}.updated_at`),
      blank_reason: blankReasonRequired(l, lp),
    },
    supervisors: list(has(o, 'supervisors', p), `${p}.supervisors`, (s, sp) => {
      const x = obj(s, sp);
      const n = (k: string) => intOrNull(opt(x, k), `${sp}.${k}`);
      return {
        state_dir: str(has(x, 'state_dir', sp), `${sp}.state_dir`),
        status: str(has(x, 'status', sp), `${sp}.status`),
        legacy_daemon_detected: boolOrNull(opt(x, 'legacy_daemon_detected'), `${sp}.legacy_daemon_detected`),
        legacy_autostart_detected: boolOrNull(opt(x, 'legacy_autostart_detected'), `${sp}.legacy_autostart_detected`),
        legacy_scan_incomplete: boolOrNull(opt(x, 'legacy_scan_incomplete'), `${sp}.legacy_scan_incomplete`),
        attestation: strOrNull(opt(x, 'attestation'), `${sp}.attestation`),
        daemons: n('daemons'),
        candidates: n('candidates'),
        autostart: n('autostart'),
        errors: n('errors'),
        blank_reason: blankReasonRequired(x, sp),
      };
    }),
    supervisors_blank_reason: strOrNull(has(o, 'supervisors_blank_reason', p), `${p}.supervisors_blank_reason`),
  };
}

export interface SectionRow {
  name: string;
  health: string | null;
  as_of: string | null;
  as_of_blank_reason: string | null;
  error_code: string | null;
  blank_reason: string | null;
}

export interface CompletenessAxis {
  id: string | null;
  stage: string | null;
  source: string | null;
  status: string | null;
  reason: string | null;
  fill_rate: number | null;
  attempted: number | null;
  filled: number | null;
  freshness_status: string | null;
  last_seen_at: string | null;
}

export interface CompletenessReport {
  generated_at: string | null;
  window: { sessions_requested: number | null; sessions_observed: string[]; calendar_latest_session: string | null; baseline_session: string | null };
  summary: JsonObject | null;
  axes_without_producer: string[];
  axes: CompletenessAxis[];
  errors: number;
}

export interface CompletenessMarket {
  /** 이 시장 리포트 폴더(국장 data/learning/… · 미장 data/us/learning/…) — 옛 서버면 null. */
  dir: string | null;
  file: string | null;
  report_date: string | null;
  report: CompletenessReport | null;
  status: null;
  status_blank_reason: string | null;
  blank_reason: string | null;
}

function parseCompletenessMarket(v: unknown, p: string): CompletenessMarket {
  const o = obj(v, p);
  const report = nullableObj(has(o, 'report', p), `${p}.report`, (r, rp) => {
    const w = obj(has(r, 'window', rp), `${rp}.window`);
    const wp = `${rp}.window`;
    const observed = has(w, 'sessions_observed', wp);
    const without = has(r, 'axes_without_producer', rp);
    return {
      generated_at: timeOrNull(has(r, 'generated_at', rp), `${rp}.generated_at`),
      window: {
        sessions_requested: numOrNull(has(w, 'sessions_requested', wp), `${wp}.sessions_requested`),
        sessions_observed: observed === null ? [] : list(observed, `${wp}.sessions_observed`, (s, sp) => str(s, sp)),
        calendar_latest_session: strOrNull(has(w, 'calendar_latest_session', wp), `${wp}.calendar_latest_session`),
        baseline_session: strOrNull(has(w, 'baseline_session', wp), `${wp}.baseline_session`),
      },
      summary: jsonObjectOrNull(has(r, 'summary', rp), `${rp}.summary`),
      axes_without_producer: without === null ? [] : list(without, `${rp}.axes_without_producer`, (s, sp) => str(s, sp)),
      axes: list(has(r, 'axes', rp), `${rp}.axes`, (a, ap) => {
        const x = obj(a, ap);
        const s = (k: string) => strOrNull(has(x, k, ap), `${ap}.${k}`);
        const n = (k: string) => numOrNull(has(x, k, ap), `${ap}.${k}`);
        return {
          id: s('id'),
          stage: s('stage'),
          source: s('source'),
          status: s('status'),
          reason: s('reason'),
          fill_rate: n('fill_rate'),
          attempted: n('attempted'),
          filled: n('filled'),
          freshness_status: s('freshness_status'),
          last_seen_at: s('last_seen_at'),
        };
      }),
      errors: num(has(r, 'errors', rp), `${rp}.errors`),
    };
  });
  return {
    dir: strOrNull(opt(o, 'dir'), `${p}.dir`),
    file: strOrNull(has(o, 'file', p), `${p}.file`),
    report_date: dateOrNull(has(o, 'report_date', p), `${p}.report_date`),
    report,
    status: null,
    status_blank_reason: strOrNull(opt(o, 'status_blank_reason'), `${p}.status_blank_reason`),
    blank_reason: blankReasonRequired(o, p),
  };
}

/** 패키지 준비도(DAT-14, `summary.package_readiness`) — 러너 스캔 판정을 개장 전에 돌린 결과의 종목 수. */
export interface PackageReadinessCounts {
  total: number | null;
  entry_eligible: number | null;
  blocked: number | null;
  awaiting_live_tape: number | null;
  /** 개장 전에 판정 가능한 필수 입력이 모두 준비(진입 가능 + 세션 테이프만 대기). */
  lake_ready: number | null;
  unknown: number | null;
  not_ready_required: string[];
  degraded_optional: string[];
}

export interface PackageReadiness {
  /** ok · not_measured(탐침 미실행 — 0 이 아님) · 그 밖은 원문. */
  status: string | null;
  reason: string | null;
  session: string | null;
  probe_at: string | null;
  packages: [string, PackageReadinessCounts][];
}

/**
 * 완결성 리포트 `summary` 안의 패키지 준비도 — 서버는 summary 를 통째로 옮기므로 화면에서 형식이 다른 값은 null 로 둔다
 * (리포트 칸 전체를 깨지 않는다). 없으면 null(옛 리포트).
 */
export function packageReadinessOf(summary: JsonObject | null): PackageReadiness | null {
  const pr = summary?.package_readiness;
  if (!pr || typeof pr !== 'object' || Array.isArray(pr)) return null;
  const o = pr as Record<string, unknown>;
  const s = (v: unknown) => (typeof v === 'string' ? v : null);
  const n = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : null);
  const names = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : []);
  const pk = o.packages && typeof o.packages === 'object' && !Array.isArray(o.packages) ? (o.packages as Record<string, unknown>) : {};
  return {
    status: s(o.status),
    reason: s(o.reason),
    session: s(o.session),
    probe_at: s(o.probe_at),
    packages: Object.entries(pk).map(([ref, v]) => {
      const c = (v && typeof v === 'object' ? v : {}) as Record<string, unknown>;
      return [
        ref,
        {
          total: n(c.total),
          entry_eligible: n(c.entry_eligible),
          blocked: n(c.blocked),
          awaiting_live_tape: n(c.awaiting_live_tape),
          lake_ready: n(c.lake_ready),
          unknown: n(c.unknown),
          not_ready_required: names(c.not_ready_required),
          degraded_optional: names(c.degraded_optional),
        },
      ];
    }),
  };
}

export interface DataHealthData {
  lake: { root: string; markets: Record<AccountMarket, LakeMarket>; freshness: null; freshness_blank_reason: string | null };
  ingest: { dir: string; markets: Record<AccountMarket, IngestMarket> };
  collector: { rows: CollectorRow[]; blank_reason: string | null };
  authority: Authority;
  sections: { export_generated_at: string | null; rows: SectionRow[] | null; counts: Readonly<Record<string, number>> | null; blank_reason: string | null };
  completeness: { dir: string; markets: Record<AccountMarket, CompletenessMarket> };
  /** 미장 종목 마스터 일일 갱신(DAT-30, `symbols_us_daily_report.v2`) — 이 필드가 없는 옛 서버면 null. */
  symbol_master_daily: SymbolMasterDaily | null;
  /** 러너의 잡주 거르개 판정 건강(관측 JUNK_HEALTH, G2 M11) — 시장마다 최근 7일의 가장 새 회차. 이 칸이 없는 옛 서버면 null. */
  junk_filter: JunkFilterHealth | null;
  /** 배치 작업 마지막 실행(FIX-1025 E14, `<state>/health/jobs/<task>.json` `job_run.v1`) — 이 칸이 없는 옛 서버면 null. */
  jobs: JobsBlock | null;
  gaps: Stage6Gap[];
}

export const JOB_STATES = ['RUNNING', 'SUCCEEDED', 'FAILED'] as const;
export type JobState = (typeof JOB_STATES)[number];

/** 작업 래퍼가 쓴 한 작업의 마지막 실행 — 서버가 모양을 검사한 그대로. 깨진 기록은 status UNREADABLE + 한국어 사유. */
export interface JobRunRow {
  state_dir: string;
  file: string;
  status: 'OK' | 'UNREADABLE';
  task: string | null;
  /** 화면 이름(생산자가 쓴 한국어). */
  label: string | null;
  state: JobState | null;
  started_at: string | null;
  finished_at: string | null;
  finished_at_blank_reason: string | null;
  exit_code: number | null;
  blank_reason: string | null;
}

export interface JobsBlock {
  dirs: { state_dir: string; status: string; blank_reason: string | null }[];
  rows: JobRunRow[];
  blank_reason: string | null;
}

function parseJobs(value: unknown, p: string): JobsBlock | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, p);
  return {
    dirs: list(has(o, 'dirs', p), `${p}.dirs`, (v, dp) => {
      const d = obj(v, dp);
      return {
        state_dir: str(has(d, 'state_dir', dp), `${dp}.state_dir`),
        status: str(has(d, 'status', dp), `${dp}.status`),
        blank_reason: strOrNull(has(d, 'blank_reason', dp), `${dp}.blank_reason`),
      };
    }),
    rows: list(has(o, 'rows', p), `${p}.rows`, (v, rp) => {
      const r = obj(v, rp);
      return {
        state_dir: str(has(r, 'state_dir', rp), `${rp}.state_dir`),
        file: str(has(r, 'file', rp), `${rp}.file`),
        status: oneOf(has(r, 'status', rp), `${rp}.status`, ['OK', 'UNREADABLE'] as const),
        task: strOrNull(has(r, 'task', rp), `${rp}.task`),
        label: strOrNull(has(r, 'label', rp), `${rp}.label`),
        state: oneOfOrNull(has(r, 'state', rp), `${rp}.state`, JOB_STATES),
        started_at: timeOrNull(has(r, 'started_at', rp), `${rp}.started_at`),
        finished_at: timeOrNull(has(r, 'finished_at', rp), `${rp}.finished_at`),
        finished_at_blank_reason: strOrNull(opt(r, 'finished_at_blank_reason'), `${rp}.finished_at_blank_reason`),
        exit_code: numOrNull(has(r, 'exit_code', rp), `${rp}.exit_code`),
        blank_reason: strOrNull(has(r, 'blank_reason', rp), `${rp}.blank_reason`),
      };
    }),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
  };
}

/** 한 시장의 잡주 거르개 판정 건강 — 서버 값 · 문장 그대로(경고 = 판정의 절반 넘게 규칙을 판정하지 못함). */
export interface JunkFilterMarket {
  state: string;
  warning: boolean;
  session: string | null;
  observed_at: string | null;
  judged: number | null;
  junk: number | null;
  pass: number | null;
  pass_partial: number | null;
  unjudged: number | null;
  unjudged_ppm: number | null;
  causes: { code: string; words: string; count: number }[];
  sentence: string;
}

export interface JunkFilterHealth {
  markets: Record<AccountMarket, JunkFilterMarket | null>;
  /** 시장마다 기록이 없을 때의 사유. */
  blank_reasons: Record<AccountMarket, string | null>;
  source: { name: string; status: string; blank_reason: string | null };
}

function parseJunkFilter(value: unknown, path: string): JunkFilterHealth | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const m = obj(has(o, 'markets', path), `${path}.markets`);
  const mp = `${path}.markets`;
  const one = (market: AccountMarket): JunkFilterMarket | null => {
    const v = opt(m, market);
    if (v === null) return null;
    const x = obj(v, `${mp}.${market}`);
    const p = `${mp}.${market}`;
    const warning = has(x, 'warning', p);
    if (typeof warning !== 'boolean') fail(`${p}.warning`, 'boolean', warning);
    return {
      state: str(has(x, 'state', p), `${p}.state`),
      warning,
      session: strOrNull(opt(x, 'session'), `${p}.session`),
      observed_at: timeOrNull(opt(x, 'observed_at'), `${p}.observed_at`),
      judged: numOrNull(opt(x, 'judged'), `${p}.judged`),
      junk: numOrNull(opt(x, 'junk'), `${p}.junk`),
      pass: numOrNull(opt(x, 'pass'), `${p}.pass`),
      pass_partial: numOrNull(opt(x, 'pass_partial'), `${p}.pass_partial`),
      unjudged: numOrNull(opt(x, 'unjudged'), `${p}.unjudged`),
      unjudged_ppm: numOrNull(opt(x, 'unjudged_ppm'), `${p}.unjudged_ppm`),
      causes: list(has(x, 'causes', p), `${p}.causes`, (c, cp) => {
        const co = obj(c, cp);
        return { code: str(has(co, 'code', cp), `${cp}.code`), words: str(has(co, 'words', cp), `${cp}.words`), count: num(has(co, 'count', cp), `${cp}.count`) };
      }),
      sentence: str(has(x, 'sentence', p), `${p}.sentence`),
    };
  };
  const src = obj(has(o, 'source', path), `${path}.source`);
  const sp = `${path}.source`;
  return {
    markets: { KR: one('KR'), US: one('US') },
    blank_reasons: { KR: strOrNull(opt(m, 'KR_blank_reason'), `${mp}.KR_blank_reason`), US: strOrNull(opt(m, 'US_blank_reason'), `${mp}.US_blank_reason`) },
    source: { name: str(has(src, 'name', sp), `${sp}.name`), status: str(has(src, 'status', sp), `${sp}.status`), blank_reason: strOrNull(opt(src, 'blank_reason'), `${sp}.blank_reason`) },
  };
}

/** `SKIPPED_UNJUDGEABLE` (보고서 v3, 2026-10-18) = 그날 거래소 목록 사본이 다음 날 보관으로 바뀌어 판정할 수 없어 사유와 함께 건너뛴 날. */
export const SYMBOL_MASTER_RESULTS = ['DRY_RUN', 'APPLIED', 'NO_CHANGE', 'GATE_HOLD', 'SKIPPED_UNJUDGEABLE'] as const;
export type SymbolMasterResult = (typeof SYMBOL_MASTER_RESULTS)[number];

export interface SymbolMasterItem {
  kind: string;
  ticker: string;
  instrument: string | null;
  venue: string | null;
  new_ticker: string | null;
  new_venue: string | null;
  /** 효력일(미 동부 날짜). */
  effective: string | null;
  basis: string;
  evidence: string | null;
  closes_window: boolean | null;
}

export interface SymbolMasterReport {
  date: string;
  result: SymbolMasterResult;
  generation_before: number | null;
  generation: number | null;
  counts: Readonly<Record<string, number>>;
  items: SymbolMasterItem[];
  gates: { id: number; name: string; ok: boolean; detail: string | null }[];
  pending_absence: string[];
  still_listed: number | null;
  still_listed_delta: number | null;
  disagreements: number;
  unresolved: number;
  /** 건너뛴 날의 원인 코드와 세부(v3 — 그 밖 = null). */
  cause: string | null;
  cause_detail: string | null;
  /** 마지막 판정 날 뒤로 건너뛴 날들(v3 — 다음 판정 보고서가 이름을 댄다). */
  skipped_days: { date: string; cause: string; detail: string | null }[];
}

export interface SymbolMasterDaily {
  dir: string;
  blank_reason: string | null;
  latest: { file: string | null; blank_reason: string | null; report: SymbolMasterReport | null } | null;
  recent: { date: string; result: SymbolMasterResult; events: number | null; generation: number | null }[];
}

function parseSymbolMasterReport(value: unknown, p: string): SymbolMasterReport | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, p);
  const counts = obj(has(o, 'counts', p), `${p}.counts`);
  const strList = (v: unknown, lp: string) => (v === null || v === undefined ? [] : list(v, lp, (x, xp) => str(x, xp)));
  return {
    date: str(has(o, 'date', p), `${p}.date`),
    result: oneOf(has(o, 'result', p), `${p}.result`, SYMBOL_MASTER_RESULTS),
    generation_before: numOrNull(opt(o, 'generation_before'), `${p}.generation_before`),
    generation: numOrNull(opt(o, 'generation'), `${p}.generation`),
    counts: Object.fromEntries(Object.entries(counts).map(([k, v]) => [k, num(v, `${p}.counts.${k}`)])),
    items: list(has(o, 'items', p), `${p}.items`, (v, ip) => {
      const x = obj(v, ip);
      return {
        kind: str(has(x, 'kind', ip), `${ip}.kind`),
        ticker: str(has(x, 'ticker', ip), `${ip}.ticker`),
        instrument: strOrNull(opt(x, 'instrument'), `${ip}.instrument`),
        venue: strOrNull(opt(x, 'venue'), `${ip}.venue`),
        new_ticker: strOrNull(opt(x, 'new_ticker'), `${ip}.new_ticker`),
        new_venue: strOrNull(opt(x, 'new_venue'), `${ip}.new_venue`),
        effective: strOrNull(opt(x, 'effective'), `${ip}.effective`),
        basis: str(has(x, 'basis', ip), `${ip}.basis`),
        evidence: strOrNull(opt(x, 'evidence'), `${ip}.evidence`),
        closes_window: boolOrNull(opt(x, 'closes_window'), `${ip}.closes_window`),
      };
    }),
    gates: list(has(o, 'gates', p), `${p}.gates`, (v, gp) => {
      const g = obj(v, gp);
      const ok = has(g, 'ok', gp);
      if (typeof ok !== 'boolean') fail(`${gp}.ok`, 'boolean', ok);
      return {
        id: num(has(g, 'id', gp), `${gp}.id`),
        name: str(has(g, 'name', gp), `${gp}.name`),
        ok,
        detail: strOrNull(opt(g, 'detail'), `${gp}.detail`),
      };
    }),
    pending_absence: strList(opt(o, 'pending_absence'), `${p}.pending_absence`),
    still_listed: numOrNull(opt(o, 'still_listed'), `${p}.still_listed`),
    still_listed_delta: numOrNull(opt(o, 'still_listed_delta'), `${p}.still_listed_delta`),
    disagreements: Array.isArray(opt(o, 'disagreements')) ? (opt(o, 'disagreements') as unknown[]).length : 0,
    unresolved: Array.isArray(opt(o, 'unresolved')) ? (opt(o, 'unresolved') as unknown[]).length : 0,
    cause: strOrNull(opt(o, 'cause') ?? null, `${p}.cause`),
    cause_detail: strOrNull(opt(o, 'cause_detail') ?? null, `${p}.cause_detail`),
    skipped_days: list(opt(o, 'skipped_days') ?? [], `${p}.skipped_days`, (v, sp) => {
      const s = obj(v, sp);
      return { date: str(has(s, 'date', sp), `${sp}.date`), cause: str(has(s, 'cause', sp), `${sp}.cause`), detail: strOrNull(opt(s, 'detail') ?? null, `${sp}.detail`) };
    }),
  };
}

function parseSymbolMasterDaily(value: unknown, p: string): SymbolMasterDaily | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, p);
  const latest = opt(o, 'latest');
  const lp = `${p}.latest`;
  return {
    dir: str(has(o, 'dir', p), `${p}.dir`),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
    latest:
      latest === null
        ? null
        : (() => {
            const l = obj(latest, lp);
            return {
              file: strOrNull(opt(l, 'file'), `${lp}.file`),
              blank_reason: strOrNull(opt(l, 'blank_reason'), `${lp}.blank_reason`),
              report: parseSymbolMasterReport(opt(l, 'report'), `${lp}.report`),
            };
          })(),
    recent: list(opt(o, 'recent') ?? [], `${p}.recent`, (v, rp) => {
      const r = obj(v, rp);
      return {
        date: str(has(r, 'date', rp), `${rp}.date`),
        result: oneOf(has(r, 'result', rp), `${rp}.result`, SYMBOL_MASTER_RESULTS),
        events: numOrNull(opt(r, 'events'), `${rp}.events`),
        generation: numOrNull(opt(r, 'generation'), `${rp}.generation`),
      };
    }),
  };
}

export type DataHealthEnvelope = Envelope<typeof STAGE6_SCHEMA.dataHealth, DataHealthData>;

function perMarket<T>(parent: Obj, key: string, path: string, parse: (v: unknown, p: string) => T): Record<AccountMarket, T> {
  const o = obj(has(parent, key, path), `${path}.${key}`);
  return {
    KR: parse(has(o, 'KR', `${path}.${key}`), `${path}.${key}.KR`),
    US: parse(has(o, 'US', `${path}.${key}`), `${path}.${key}.US`),
  };
}

function parseDataHealthData(value: unknown, path: string): DataHealthData {
  const o = obj(value, path);
  const lake = obj(has(o, 'lake', path), `${path}.lake`);
  const lp = `${path}.lake`;
  const freshness = has(lake, 'freshness', lp);
  if (freshness !== null) fail(`${lp}.freshness`, 'null(러너가 판정)', freshness);
  const ingest = obj(has(o, 'ingest', path), `${path}.ingest`);
  const collector = obj(has(o, 'collector', path), `${path}.collector`);
  const sections = obj(has(o, 'sections', path), `${path}.sections`);
  const sp = `${path}.sections`;
  const rows = has(sections, 'rows', sp);
  const counts = has(sections, 'counts', sp);
  const completeness = obj(has(o, 'completeness', path), `${path}.completeness`);
  return {
    lake: {
      root: str(has(lake, 'root', lp), `${lp}.root`),
      markets: perMarket(lake, 'markets', lp, parseLakeMarket),
      freshness: null,
      freshness_blank_reason: strOrNull(has(lake, 'freshness_blank_reason', lp), `${lp}.freshness_blank_reason`),
    },
    ingest: { dir: str(has(ingest, 'dir', `${path}.ingest`), `${path}.ingest.dir`), markets: perMarket(ingest, 'markets', `${path}.ingest`, parseIngest) },
    collector: {
      rows: list(has(collector, 'rows', `${path}.collector`), `${path}.collector.rows`, parseCollector),
      blank_reason: blankReasonRequired(collector, `${path}.collector`),
    },
    authority: parseAuthority(has(o, 'authority', path), `${path}.authority`),
    sections: {
      export_generated_at: timeOrNull(has(sections, 'export_generated_at', sp), `${sp}.export_generated_at`),
      rows:
        rows === null
          ? null
          : list(rows, `${sp}.rows`, (r, rp) => {
              const x = obj(r, rp);
              return {
                name: str(has(x, 'name', rp), `${rp}.name`),
                health: strOrNull(has(x, 'health', rp), `${rp}.health`),
                as_of: timeOrNull(has(x, 'as_of', rp), `${rp}.as_of`),
                as_of_blank_reason: strOrNull(has(x, 'as_of_blank_reason', rp), `${rp}.as_of_blank_reason`),
                error_code: strOrNull(has(x, 'error_code', rp), `${rp}.error_code`),
                blank_reason: strOrNull(has(x, 'blank_reason', rp), `${rp}.blank_reason`),
              };
            }),
      counts:
        counts === null
          ? null
          : Object.fromEntries(Object.entries(obj(counts, `${sp}.counts`)).map(([k, v]) => [k, num(v, `${sp}.counts.${k}`)])),
      blank_reason: blankReasonRequired(sections, sp),
    },
    completeness: {
      dir: str(has(completeness, 'dir', `${path}.completeness`), `${path}.completeness.dir`),
      markets: perMarket(completeness, 'markets', `${path}.completeness`, parseCompletenessMarket),
    },
    symbol_master_daily: parseSymbolMasterDaily(opt(o, 'symbol_master_daily'), `${path}.symbol_master_daily`),
    junk_filter: parseJunkFilter(opt(o, 'junk_filter'), `${path}.junk_filter`),
    jobs: parseJobs(opt(o, 'jobs'), `${path}.jobs`),
    gaps: gaps(has(o, 'gaps', path), `${path}.gaps`),
  };
}

export function parseDataHealth(raw: unknown): DataHealthEnvelope {
  return parseEnvelope(raw, STAGE6_SCHEMA.dataHealth, parseDataHealthData);
}

// ─────────────────────────────── ui.log_tail.v1 ───────────────────────────────

export interface LogTail {
  id: string;
  label: string;
  path: string;
  status: string;
  bytes: number | null;
  modified_at: string | null;
  from_offset: number | null;
  lines: string[] | null;
  blank_reason: string | null;
}

export interface LogTailData {
  logs: LogTail[];
  line_cap: number;
  masking: string;
  gaps: Stage6Gap[];
}

export type LogTailEnvelope = Envelope<typeof STAGE6_SCHEMA.logTail, LogTailData>;

function parseLogTailData(value: unknown, path: string): LogTailData {
  const o = obj(value, path);
  return {
    logs: list(has(o, 'logs', path), `${path}.logs`, (l, lp) => {
      const x = obj(l, lp);
      const lines = has(x, 'lines', lp);
      return {
        id: str(has(x, 'id', lp), `${lp}.id`),
        label: str(has(x, 'label', lp), `${lp}.label`),
        path: str(has(x, 'path', lp), `${lp}.path`),
        status: str(has(x, 'status', lp), `${lp}.status`),
        bytes: intOrNull(has(x, 'bytes', lp), `${lp}.bytes`),
        modified_at: timeOrNull(has(x, 'modified_at', lp), `${lp}.modified_at`),
        from_offset: intOrNull(has(x, 'from_offset', lp), `${lp}.from_offset`),
        lines: lines === null ? null : arr(lines, `${lp}.lines`).map((s, i) => str(s, `${lp}.lines[${i}]`)),
        blank_reason: blankReasonRequired(x, lp),
      };
    }),
    line_cap: num(has(o, 'line_cap', path), `${path}.line_cap`),
    masking: str(has(o, 'masking', path), `${path}.masking`),
    gaps: gaps(has(o, 'gaps', path), `${path}.gaps`),
  };
}

export function parseLogTail(raw: unknown): LogTailEnvelope {
  return parseEnvelope(raw, STAGE6_SCHEMA.logTail, parseLogTailData);
}
