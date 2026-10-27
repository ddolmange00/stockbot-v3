/**
 * 실거래 장부(STAGE-BOUNDARIES §9-6 ②③⑤) — `ui.runtime_live_book.v1`(`/api/v1/runtime/live-book?account=`).
 *
 * 선언된 실거래(토스) 계좌 하나의 보유 · 주문 · 체결 · 손익을, 그것을 말하는 생산자마다 그대로:
 * - 러너 장부(runtime.sqlite) — 열린 로트와 로트마다의 장부(자동 · 사람, 첫 체결이 정한 것)와 사람이 손댄 자동 로트, 실현 · 평가 손익.
 * - 실거래 집행 장부(live-execd/execution.sqlite) — 주문 · 체결과 장부 수수료, 집행 자신의 미해결 대조, 예비 손절.
 * - 토스(브로커 뷰 저장소) — 토스의 보유, 우리 주문 각각에 대해 토스가 말한 상태 · 체결 · 수수료 · 세금, 토스에만 있는 주문.
 * 두 쪽이 다르면 서버가 둘 다 싣고 맞춤(agreement)을 적는다 — 화면은 한쪽을 고르지 않고, 손익을 계산하지 않는다.
 */
import { boolOrNull, fail, has, list, obj, oneOf, opt, parseEnvelope, str, strOrNull, timeOrNull, type Envelope, type Obj } from '../../data/guard';
import { parseAccount, parseFillRow, type FillRow, type RuntimeAccount } from '../../data/runtime';
import { parseAccountValuation, parseLotValuation, type AccountValuation, type LotValuation } from '../../data/valuation';
import { parseBackupOutcome, type BackupOutcome } from './live';
import { parseDivergence, type DivergenceRow } from './paper';

export const LIVE_BOOK_SCHEMA = 'ui.runtime_live_book.v1';

/** 보유 한 종목의 맞춤 — 러너 장부의 열린 로트 수량 대 토스 보유 수량(서버 판정). */
export const HOLDING_AGREEMENTS = ['MATCH', 'QTY_DIFFERS', 'BOOK_ONLY', 'BROKER_ONLY', 'NOT_COMPARED'] as const;
/** 주문 하나의 맞춤 — 집행 장부의 주문 대 토스의 같은 번호 주문(서버 판정). */
export const ORDER_AGREEMENTS = ['MATCH', 'OPEN_DIFFERS', 'FILLED_DIFFERS', 'BROKER_MISSING', 'NO_BROKER_ID', 'NOT_COMPARED'] as const;
/** 토스 스냅숏 — 300초 안 · 그보다 오래됨 · 읽지 못함. */
export const BROKER_STATES = ['LIVE', 'STALE', 'UNREAD'] as const;
/** 브로커 뷰와 실거래 집행이 같은 토스 계좌를 읽나(계좌 지문, 서버 판정) — 다르면 보유 · 주문을 맞춰 보지 않는다. */
export const ACCOUNT_CHECKS = ['MATCH', 'ACCOUNT_MISMATCH', 'NOT_COMPARED'] as const;

/** 서버가 칸마다 붙인 빈 사유(`<칸>_blank_reason`, 문장). */
type Reasons = Readonly<Record<string, string>>;

export interface BookLot {
  position_id: string;
  qty: string;
  avg_price: string;
  /** 관리 주체 패키지(HUMAN_MANUAL = 사람 주문). */
  strategy: string;
  package_version: string;
  scenario_id: string;
  opened_at: string | null;
  updated_at: string | null;
  /** 로트의 장부 — 첫 체결이 정한 것(AUTO_LIVE · MANUAL_LIVE · SHADOW · MANUAL_TOSS). 원장을 다시 세우지 못했으면 null. */
  economic_book: string | null;
  /** 자동 로트에 사람이 손댔나(AUTONOMOUS · HUMAN_INTERVENED · NOT_APPLICABLE). */
  intervention: string | null;
  /** 로트를 연 쪽(HUMAN · AUTO, de a9dfc7d9d) — 개입과 다른 축. 옛 서버는 null. */
  origin: string | null;
  /** 로트 원장의 실현 손익(수수료 · 세금을 뺀 값)과 누적 수수료. */
  realized_pnl: string | null;
  accrued_fee: string | null;
  valuation: LotValuation | null;
  reasons: Reasons;
}

/** 토스가 말한 보유 한 줄(브로커 뷰 스냅숏 — 토스 계좌 전체의 그 종목). */
export interface TossHolding {
  quantity: string | null;
  avg_price: string | null;
  last_price: string | null;
  market_value: string | null;
  pnl_after_cost: string | null;
  pnl_rate_after_cost: string | null;
  price_as_of: string | null;
  reasons: Reasons;
}

/** 집행 장부의 예비 손절 행(토스 조건부 시장가 매도). */
export interface BackupStopRow {
  state: string;
  conditional_id: string | null;
  qty: string;
  trigger: string;
  expire_date: string;
  sent_at: string | null;
  updated_at: string | null;
  reasons: Reasons;
}

export interface LiveHolding {
  symbol: string | null;
  instrument_id: string | null;
  name: string | null;
  /** 러너 장부의 열린 로트 수량 합(서버) — 로트가 없으면 null. */
  book_qty: string | null;
  lots: BookLot[];
  broker: TossHolding | null;
  agreement: (typeof HOLDING_AGREEMENTS)[number];
  agreement_reason: string | null;
  /** 실거래 집행의 미해결 대조 행(이 종목). */
  reconcile: DivergenceRow[];
  backup_stop: BackupStopRow | null;
  /** 이 종목의 예비 손절 결과(새것부터). 상태 파일을 읽지 못했으면 null. */
  backup_outcomes: BackupOutcome[] | null;
  reasons: Reasons;
}

/** 토스가 말한 우리 주문 하나. */
export interface TossOrderSide {
  status: string | null;
  quantity: string | null;
  filled_quantity: string | null;
  average_filled_price: string | null;
  commission: string | null;
  tax: string | null;
  at: string | null;
}

export interface LiveOrder {
  order_id: string;
  broker_order_id: string | null;
  intent_id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  side: string;
  order_kind: string;
  qty: string;
  filled_qty: string;
  limit_price: string | null;
  state: string;
  /** 토스에서 아직 일할 수 있는 상태(서버). */
  working: boolean;
  submitted_at: string | null;
  updated_at: string | null;
  /** 장부 수수료 합(계좌 수수료표) — 체결 전이면 null. */
  booked_fee: string | null;
  broker: TossOrderSide | null;
  agreement: (typeof ORDER_AGREEMENTS)[number];
  agreement_reason: string | null;
  /** 장부 수수료 ≠ 토스 수수료 + 세금(양쪽 체결 수량이 같을 때만 서버가 판정). */
  fee_differs: boolean | null;
  /** 러너 요청의 계획 목적(`$.plan.purpose`) — 못 읽었으면 null(사유 `reasons.purpose`). */
  purpose: string | null;
  /** 증권사 기록을 장부에 들인 편입 주문인지(러너 요청 `$.adopted`) — 못 읽었으면 null. */
  adopted: boolean | null;
  reasons: Reasons;
}

/** 집행 장부에 번호가 없는 토스 주문(토스 앱 직접 주문, 또는 응답을 잃은 우리 주문). */
export interface TossOnlyOrder extends TossOrderSide {
  order_id: string;
  symbol: string | null;
  name: string | null;
  side: string | null;
}

export interface LiveBookData {
  account_id: string;
  market: 'KR' | 'US';
  currency: string;
  venue: string;
  fee_schedule: string;
  /** 두 쪽의 토스 계좌가 같은지 — 다르면 맨 위 경고, 행마다의 맞춤은 비교 안 함. */
  account_check: { state: (typeof ACCOUNT_CHECKS)[number]; blank_reason: string | null };
  broker: {
    observed_at: string | null;
    status: (typeof BROKER_STATES)[number];
    account_ref: string | null;
    orders_read_at: string | null;
    blank_reason: string | null;
  };
  holdings: LiveHolding[];
  orders: LiveOrder[] | null;
  orders_ended_truncated: boolean;
  fills: FillRow[] | null;
  fills_truncated: boolean;
  reconcile: DivergenceRow[] | null;
  broker_only_orders: TossOnlyOrder[] | null;
  pnl: { basis: string; account: RuntimeAccount | null; valuation: AccountValuation | null; reasons: Reasons };
  defects: { table: string; key: string; reason: string }[];
  gaps: { field: string; reason: string }[];
  reasons: Reasons;
}

const CELL = '_blank_reason';

function reasonsOf(o: Obj): Reasons {
  const out: Record<string, string> = {};
  for (const [key, value] of Object.entries(o)) {
    if (key.endsWith(CELL) && typeof value === 'string' && value !== '') out[key.slice(0, -CELL.length)] = value;
  }
  return out;
}

function bool(value: unknown, path: string): boolean {
  const b = boolOrNull(value, path);
  if (b === null) fail(path, '불리언', value);
  return b;
}

function parseLot(value: unknown, path: string): BookLot {
  const o = obj(value, path);
  const s = (k: string) => strOrNull(has(o, k, path), `${path}.${k}`);
  return {
    position_id: str(has(o, 'position_id', path), `${path}.position_id`),
    qty: str(has(o, 'qty', path), `${path}.qty`),
    avg_price: str(has(o, 'avg_price', path), `${path}.avg_price`),
    strategy: str(has(o, 'strategy', path), `${path}.strategy`),
    package_version: str(has(o, 'package_version', path), `${path}.package_version`),
    scenario_id: str(has(o, 'scenario_id', path), `${path}.scenario_id`),
    opened_at: timeOrNull(has(o, 'opened_at', path), `${path}.opened_at`),
    updated_at: timeOrNull(has(o, 'updated_at', path), `${path}.updated_at`),
    economic_book: s('economic_book'),
    intervention: s('intervention'),
    origin: strOrNull(opt(o, 'origin') ?? null, `${path}.origin`),
    realized_pnl: s('realized_pnl'),
    accrued_fee: s('accrued_fee'),
    valuation: parseLotValuation(opt(o, 'valuation'), `${path}.valuation`),
    reasons: reasonsOf(o),
  };
}

function parseTossHolding(value: unknown, path: string): TossHolding | null {
  if (value === null) return null;
  const o = obj(value, path);
  const s = (k: string) => strOrNull(opt(o, k) ?? null, `${path}.${k}`);
  return {
    quantity: s('quantity'),
    avg_price: s('avg_price'),
    last_price: s('last_price'),
    market_value: s('market_value'),
    pnl_after_cost: s('pnl_after_cost'),
    pnl_rate_after_cost: s('pnl_rate_after_cost'),
    price_as_of: timeOrNull(opt(o, 'price_as_of') ?? null, `${path}.price_as_of`),
    reasons: reasonsOf(o),
  };
}

function parseStop(value: unknown, path: string): BackupStopRow | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    state: str(has(o, 'state', path), `${path}.state`),
    conditional_id: strOrNull(has(o, 'conditional_id', path), `${path}.conditional_id`),
    qty: str(has(o, 'qty', path), `${path}.qty`),
    trigger: str(has(o, 'trigger', path), `${path}.trigger`),
    expire_date: str(has(o, 'expire_date', path), `${path}.expire_date`),
    sent_at: timeOrNull(has(o, 'sent_at', path), `${path}.sent_at`),
    updated_at: timeOrNull(has(o, 'updated_at', path), `${path}.updated_at`),
    reasons: reasonsOf(o),
  };
}

function parseHolding(value: unknown, path: string): LiveHolding {
  const o = obj(value, path);
  const outcomes = has(o, 'backup_outcomes', path);
  return {
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    instrument_id: strOrNull(has(o, 'instrument_id', path), `${path}.instrument_id`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    book_qty: strOrNull(has(o, 'book_qty', path), `${path}.book_qty`),
    lots: list(has(o, 'lots', path), `${path}.lots`, parseLot),
    broker: parseTossHolding(has(o, 'broker', path), `${path}.broker`),
    agreement: oneOf(has(o, 'agreement', path), `${path}.agreement`, HOLDING_AGREEMENTS),
    agreement_reason: strOrNull(has(o, 'agreement_reason', path), `${path}.agreement_reason`),
    reconcile: list(has(o, 'reconcile', path), `${path}.reconcile`, parseDivergence),
    backup_stop: parseStop(has(o, 'backup_stop', path), `${path}.backup_stop`),
    backup_outcomes: outcomes === null ? null : list(outcomes, `${path}.backup_outcomes`, parseBackupOutcome),
    reasons: reasonsOf(o),
  };
}

function parseTossSide(o: Obj, path: string): TossOrderSide {
  const s = (k: string) => strOrNull(opt(o, k) ?? null, `${path}.${k}`);
  return {
    status: s('status'),
    quantity: s('quantity'),
    filled_quantity: s('filled_quantity'),
    average_filled_price: s('average_filled_price'),
    commission: s('commission'),
    tax: s('tax'),
    at: timeOrNull(opt(o, 'at') ?? null, `${path}.at`),
  };
}

function parseOrder(value: unknown, path: string): LiveOrder {
  const o = obj(value, path);
  const s = (k: string) => strOrNull(has(o, k, path), `${path}.${k}`);
  const broker = has(o, 'broker', path);
  return {
    order_id: str(has(o, 'order_id', path), `${path}.order_id`),
    broker_order_id: s('broker_order_id'),
    intent_id: str(has(o, 'intent_id', path), `${path}.intent_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: s('symbol'),
    name: s('name'),
    side: str(has(o, 'side', path), `${path}.side`),
    order_kind: str(has(o, 'order_kind', path), `${path}.order_kind`),
    qty: str(has(o, 'qty', path), `${path}.qty`),
    filled_qty: str(has(o, 'filled_qty', path), `${path}.filled_qty`),
    limit_price: s('limit_price'),
    state: str(has(o, 'state', path), `${path}.state`),
    working: bool(has(o, 'working', path), `${path}.working`),
    submitted_at: timeOrNull(has(o, 'submitted_at', path), `${path}.submitted_at`),
    updated_at: timeOrNull(has(o, 'updated_at', path), `${path}.updated_at`),
    booked_fee: s('booked_fee'),
    broker: broker === null ? null : parseTossSide(obj(broker, `${path}.broker`), `${path}.broker`),
    agreement: oneOf(has(o, 'agreement', path), `${path}.agreement`, ORDER_AGREEMENTS),
    agreement_reason: s('agreement_reason'),
    fee_differs: boolOrNull(has(o, 'fee_differs', path), `${path}.fee_differs`),
    purpose: strOrNull(opt(o, 'purpose') ?? null, `${path}.purpose`),
    adopted: boolOrNull(opt(o, 'adopted') ?? null, `${path}.adopted`),
    reasons: reasonsOf(o),
  };
}

function parseTossOnly(value: unknown, path: string): TossOnlyOrder {
  const o = obj(value, path);
  return {
    ...parseTossSide(o, path),
    order_id: str(has(o, 'order_id', path), `${path}.order_id`),
    symbol: strOrNull(opt(o, 'symbol') ?? null, `${path}.symbol`),
    name: strOrNull(opt(o, 'name') ?? null, `${path}.name`),
    side: strOrNull(opt(o, 'side') ?? null, `${path}.side`),
  };
}

function nullableList<T>(value: unknown, path: string, parse: (item: unknown, path: string) => T): T[] | null {
  return value === null ? null : list(value, path, parse);
}

function parseLiveBookData(value: unknown, path: string): LiveBookData {
  const o = obj(value, path);
  const b = obj(has(o, 'broker', path), `${path}.broker`);
  const bp = `${path}.broker`;
  const p = obj(has(o, 'pnl', path), `${path}.pnl`);
  const pp = `${path}.pnl`;
  // 계좌 확인 칸이 없는 옛 서버 = 확인 전.
  const ac = opt(o, 'account_check');
  const acp = `${path}.account_check`;
  const account_check =
    ac === undefined || ac === null
      ? { state: 'NOT_COMPARED' as const, blank_reason: null }
      : (() => {
          const a = obj(ac, acp);
          return {
            state: oneOf(has(a, 'state', acp), `${acp}.state`, ACCOUNT_CHECKS),
            blank_reason: strOrNull(has(a, 'blank_reason', acp), `${acp}.blank_reason`),
          };
        })();
  return {
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    currency: str(has(o, 'currency', path), `${path}.currency`),
    venue: str(has(o, 'venue', path), `${path}.venue`),
    fee_schedule: str(has(o, 'fee_schedule', path), `${path}.fee_schedule`),
    account_check,
    broker: {
      observed_at: timeOrNull(has(b, 'observed_at', bp), `${bp}.observed_at`),
      status: oneOf(has(b, 'status', bp), `${bp}.status`, BROKER_STATES),
      account_ref: strOrNull(has(b, 'account_ref', bp), `${bp}.account_ref`),
      orders_read_at: timeOrNull(has(b, 'orders_read_at', bp), `${bp}.orders_read_at`),
      blank_reason: strOrNull(has(b, 'blank_reason', bp), `${bp}.blank_reason`),
    },
    holdings: list(has(o, 'holdings', path), `${path}.holdings`, parseHolding),
    orders: nullableList(has(o, 'orders', path), `${path}.orders`, parseOrder),
    orders_ended_truncated: bool(has(o, 'orders_ended_truncated', path), `${path}.orders_ended_truncated`),
    fills: nullableList(has(o, 'fills', path), `${path}.fills`, parseFillRow),
    fills_truncated: bool(has(o, 'fills_truncated', path), `${path}.fills_truncated`),
    reconcile: nullableList(has(o, 'reconcile', path), `${path}.reconcile`, parseDivergence),
    broker_only_orders: nullableList(has(o, 'broker_only_orders', path), `${path}.broker_only_orders`, parseTossOnly),
    pnl: {
      basis: str(has(p, 'basis', pp), `${pp}.basis`),
      account: parseAccount(has(p, 'account', pp), `${pp}.account`),
      valuation: parseAccountValuation(has(p, 'valuation', pp), `${pp}.valuation`),
      reasons: reasonsOf(p),
    },
    defects: list(has(o, 'defects', path), `${path}.defects`, (d, dp) => {
      const r = obj(d, dp);
      return { table: str(has(r, 'table', dp), `${dp}.table`), key: str(has(r, 'key', dp), `${dp}.key`), reason: str(has(r, 'reason', dp), `${dp}.reason`) };
    }),
    gaps: list(has(o, 'gaps', path), `${path}.gaps`, (g, gp) => {
      const r = obj(g, gp);
      return { field: str(has(r, 'field', gp), `${gp}.field`), reason: str(has(r, 'reason', gp), `${gp}.reason`) };
    }),
    reasons: reasonsOf(o),
  };
}

export type LiveBookEnvelope = Envelope<typeof LIVE_BOOK_SCHEMA, LiveBookData>;

export function parseLiveBookModel(raw: unknown): LiveBookEnvelope {
  return parseEnvelope(raw, LIVE_BOOK_SCHEMA, parseLiveBookData);
}

/** `ui.runtime_live_book.v1` 주소 — 실거래 계좌 하나. */
export function liveBookPath(account: string): string {
  return `/api/v1/runtime/live-book?${new URLSearchParams({ account }).toString()}`;
}

/** 두 쪽이 다르다고 서버가 적은 보유(수량 다름 · 러너 장부에만) — 토스에만 있는 종목은 따로 센다(토스 앱 직접 보유일 수 있음). */
export const HOLDING_DIFFERS: ReadonlySet<string> = new Set(['QTY_DIFFERS', 'BOOK_ONLY']);
/** 두 쪽이 다르다고 서버가 적은 주문. */
export const ORDER_DIFFERS: ReadonlySet<string> = new Set(['OPEN_DIFFERS', 'FILLED_DIFFERS', 'BROKER_MISSING']);

/** 맨 위 요약 한 줄의 셈 — 서버 행을 세기만 한다(판정은 서버의 agreement). */
export function bookCounts(d: LiveBookData): {
  held: number;
  differs: number;
  brokerOnly: number;
  notCompared: number;
  working: number;
  orderDiffers: number;
  feeDiffers: number;
  reconcile: number;
} {
  const held = d.holdings.filter((h) => h.lots.length > 0).length;
  return {
    held,
    differs: d.holdings.filter((h) => HOLDING_DIFFERS.has(h.agreement)).length,
    brokerOnly: d.holdings.filter((h) => h.agreement === 'BROKER_ONLY').length,
    notCompared: d.holdings.filter((h) => h.agreement === 'NOT_COMPARED').length,
    working: (d.orders ?? []).filter((o) => o.working).length,
    orderDiffers: (d.orders ?? []).filter((o) => ORDER_DIFFERS.has(o.agreement)).length,
    feeDiffers: (d.orders ?? []).filter((o) => o.fee_differs === true).length,
    reconcile: d.reconcile?.length ?? 0,
  };
}
