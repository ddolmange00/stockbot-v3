/**
 * 매도 자리(T2.5 · DESK-1018 §4.2 C2) — `ui.sell_slot.v1`(`GET /api/v1/runtime/sell-slots?market=[&symbol=]`, 서버
 * `surface_http/analysis/sell_slot.rs`). 계좌 · 종목마다 걸린 우리 매도 하나(한 번에 하나 — 집행 내구 층의 규칙), 관리가 지켜보는
 * 익절선과 그 거는 구간(러너 `tp_window`), 손절선과 그 손절선 가까움 가격(`near_stop_price`), 각 익절선이 걸렸는지 · 왜 보류인지.
 *
 * 화면은 서버가 보낸 상태만 그린다: 상태는 `NONE · TP_LIMIT · HUMAN_LIMIT · EXITING · SWITCHING` 다섯뿐이고(서버가 보내지 않는 상태 —
 * 예: 설계 그림의 PROTECT_LIMIT — 는 계약 위반으로 거부), "손절선 가까움"은 익절선 사유 `DESK_TP_NEAR_STOP` 와 서버가 적은
 * `stops[].near_stop` · `bid` 그대로다(화면이 호가와 견주지 않는다). 규칙 문장은 서버 `rule` 그대로.
 */
import { boolOrNull, fail, has, list, num, numOrNull, obj, oneOf, opt, parseEnvelope, str, strOrNull, type Envelope, type Obj } from './guard';
import { STOP_LINE_STATES, parseLotLines, type LotLines } from './lotLines';
import { decimal, decimalOrNull } from './runtime';

export const SELL_SLOT_SCHEMA = 'ui.sell_slot.v1';

export const SLOT_STATES = ['NONE', 'TP_LIMIT', 'HUMAN_LIMIT', 'EXITING', 'SWITCHING'] as const;
export type SlotState = (typeof SLOT_STATES)[number];
export const SLOT_ORDER_KINDS = ['TAKE_PROFIT', 'TP2', 'PERSON', 'SYSTEM_EXIT'] as const;
export const SLOT_VENUE_STATES = ['WORKING', 'CANCELLING', 'UNRESOLVED'] as const;
export const SLOT_TP_KINDS = ['HUMAN_TP', 'TP2'] as const;
export const SLOT_BAND_BASES = ['ENTRY_ATR', 'TOUCH_FALLBACK'] as const;
/** WATCHING = 그 전 판, RESTING · WAITING · NEAR_STOP · FILLED = 줄 기반 사람 익절 줄(T2 계약 10-19). */
export const SLOT_TP_STATUSES = ['RESTING', 'WATCHING', 'WAITING', 'NEAR_STOP', 'FILLED'] as const;
export const SLOT_TP_REASONS = ['DESK_TP_RESTS', 'DESK_TP_SLOT_TAKEN', 'DESK_TP_BID_UNKNOWN', 'DESK_TP_NEAR_STOP', 'DESK_TP_UNDER_BAND', 'DESK_TP_IN_BAND', 'PM_HUMAN_TP_WAITING'] as const;
export type SlotTpReason = (typeof SLOT_TP_REASONS)[number];
/** LINE = 사람이 정한 손절 줄(번호 `n`, T2 계약 10-19). */
export const SLOT_STOP_KINDS = ['STRUCTURE', 'TP1_HALF', 'LINE'] as const;

/** 자리를 차지한 우리 매도 — 러너 자신의 미종료 주문 판독(`human_orders`). */
export interface SlotOrder {
  intent_id: string;
  position_id: string;
  /** 익절(사람 익절선) · TP2 · 사람의 지정가 매도 · 시스템 청산(손절 · 보호 · 줄이기). */
  kind: (typeof SLOT_ORDER_KINDS)[number];
  who: 'HUMAN' | 'SYSTEM';
  /** 시스템의 보호 청산(손절)은 시장가일 수 있다(사람 주문은 지정가만). */
  order_type: 'LIMIT' | 'MARKET';
  price: string | null;
  price_blank_reason: string | null;
  qty: string;
  filled: string;
  venue_state: (typeof SLOT_VENUE_STATES)[number];
  /** 그 주문이 맡은 것(`TP_LINE` · `TP2_LINE` · `HUMAN` · `EXIT`). */
  covers: string;
  /**
   * 관리가 그 매도를 낸 원인 코드(`Cause::code` — 강한 저항대 익절이면 `auto_take_profit` 행의 코드). 로트 기록이 원인을 남기지 않았거나
   * 그 전 서버(칸 없음)면 null.
   */
  cause: string | null;
}

/** 시스템 익절의 출처(T2 81367459, FLOW-1018 §1-7 '프로필') — 강한 저항대 판단의 매도 행(표의 진술, 어떤 로트의 판정도 아님). */
export interface AutoTakeProfit {
  source: string;
  rows: { row: string; code: string; sells: 'WHOLE_LOT' | 'HALF' | 'THIRD'; text: string }[];
  order: string;
  tp2: string;
  person_lot: string;
}

/** 익절선이 걸리는 구간 — 거는 아래 끝(`rest_from` = 익절선 − TP_ARM)과 거두는 손절선 가까움(`near_stop`). */
export interface SlotBand {
  basis: (typeof SLOT_BAND_BASES)[number];
  atr: string | null;
  atr_blank_reason: string | null;
  /** [U] 배수(ppm) — 서버 상수. */
  tp_arm_atr_ppm: number;
  near_stop_disarm_atr_ppm: number;
  rest_from: string;
  near_stop: string | null;
  near_stop_blank_reason: string | null;
  stop_line: string | null;
  stop_line_blank_reason: string | null;
}

export interface SlotTakeProfit {
  kind: (typeof SLOT_TP_KINDS)[number];
  position_id: string;
  line: string;
  /** 닿으면 파는 수량. */
  qty_on_touch: string;
  band: SlotBand;
  /** 러너의 걸린 주문을 읽지 못하면 null + 사유(G2-T3 M2 — 걸렸는지 모름을 '지켜봄'으로 바꾸지 않음). */
  status: (typeof SLOT_TP_STATUSES)[number] | null;
  status_blank_reason: string | null;
  /** 걸렸거나 보류인 까닭(사유 레지스트리 `desk`) — 인자는 서버 글자 그대로(10진 · 낱말). 주문을 못 읽으면 null. */
  reason: { code: SlotTpReason; args: Readonly<Record<string, string | null>> } | null;
  /** 사람 익절 줄의 번호(T2 계약 10-19) — 그 전 서버 · 시스템 줄은 null. */
  n: number | null;
}

export interface SlotStop {
  kind: (typeof SLOT_STOP_KINDS)[number];
  position_id: string;
  price: string;
  qty: string;
  /** 손절선 가까움 가격(손절선 + NEAR_STOP_DISARM) — 진입 ATR 이 없으면 null 과 그 사유. */
  near_stop: string | null;
  near_stop_blank_reason: string | null;
  /** 서버가 견준 매수 1호가에서 이 손절선까지 — 호가의 bp(`(호가 − 손절선) × 10,000 ÷ 호가`, 버림 · 음수 = 호가가 선 아래). 호가가 없으면 null 과 그 사유. */
  distance_bp: number | null;
  distance_bp_blank_reason: string | null;
  /** 호가가 손절선 가까움 가격 이하인가(서버 비교). */
  near: boolean | null;
  near_blank_reason: string | null;
  /** 줄 기반(T2 계약 10-19) — 사람 손절 줄의 번호 · 손절/본절 · 바닥(올리기만) · 그 줄에서 나가면 손익. 그 전 서버는 null. */
  n: number | null;
  state: (typeof STOP_LINE_STATES)[number] | null;
  floor: string | null;
  pnl_at_line: string | null;
  pnl_at_line_nav_bp: number | null;
  pnl_at_line_r_bp: number | null;
}

export interface SellSlot {
  account_id: string;
  instrument_id: string;
  symbol: string | null;
  symbol_blank_reason: string | null;
  /** 러너의 걸린 주문을 읽지 못하면 null + 사유(빈 자리로 보이지 않게, G2-T3 M2). */
  state: SlotState | null;
  state_blank_reason: string | null;
  order: SlotOrder | null;
  order_blank_reason: string | null;
  orders_open: number | null;
  orders_open_blank_reason: string | null;
  take_profits: SlotTakeProfit[];
  take_profits_blank_reason: string | null;
  stops: SlotStop[];
  /** 이 자리의 로트마다 줄(T2 계약 10-19 `lots[].lines`) — 그 전 서버는 빈 목록. */
  lots: { position_id: string; lines: LotLines | null; lines_blank_reason: string | null }[];
  /** 서버가 견준 매수 1호가 — 늘 추정(러너는 자기 판단 회차의 호가로 다시 견준다). */
  bid: { price: string; observed_at: string | null; estimate: true } | null;
  bid_blank_reason: string | null;
  /**
   * 사람의 지정가 매도가 이 자리에서 하는 일(ccac2dc9f) — 서버가 자리 상태마다 정한 문장 그대로(화면이 규칙을 만들지 않는다). `code` =
   * 거치는 보류(`EXIT_WORKING` 등), 없으면 null 과 그 사유. 그 전 서버는 칸이 없어 null.
   */
  person_sell: { effect: (typeof PERSON_SELL_EFFECTS)[number]; code: string | null; code_blank_reason: string | null; text: string } | null;
  /** 사람 매도의 효과를 말하지 못한 까닭(걸린 주문을 못 읽음) — 그 전 서버 · 사유 없는 null 은 null. */
  person_sell_blank_reason: string | null;
}

/** 사람 매도의 효과 — 서버가 보내는 다섯뿐(그 밖은 계약 위반). */
export const PERSON_SELL_EFFECTS = ['RESTS', 'CANCELS_FIRST', 'REFUSED_OR_CANCELS_FIRST', 'BINDS_OR_WAITS', 'WAITS'] as const;

export interface SellSlotData {
  market: 'KR' | 'US';
  symbol: string | null;
  runtime_source: { kind: string; status: 'READY' | 'NOT_READY' | 'NOT_CONFIGURED'; blank_reason: string | null };
  /** 서버의 매도 자리 규칙 문장(그대로 보인다 — 화면이 규칙을 만들지 않는다). */
  rule: string;
  /**
   * 전량 매도 문장(4e02a8961) — 청산(EXIT, 판단 순간의 로트 전부 · 수량 없음)과 줄이기 100 %(수량이 먼저 정해짐)의 차이. 그 전 서버는
   * 칸이 없어 null.
   */
  sell_all: string | null;
  /** 시스템 익절의 출처 — 그 전 서버(칸 없음)는 null. */
  auto_take_profit: AutoTakeProfit | null;
  slots: SellSlot[];
  slots_blank_reason: string | null;
  row_defects: { table: string; key: string; reason: string }[];
}

export type SellSlotEnvelope = Envelope<typeof SELL_SLOT_SCHEMA, SellSlotData>;

const why = (o: Obj, key: string, path: string): string | null => strOrNull(opt(o, `${key}_blank_reason`), `${path}.${key}_blank_reason`);

/** 사유 인자 — 서버는 10진 문자열 · 낱말 · null 만 싣는다(그 밖의 값은 계약 위반). */
function args(value: unknown, path: string): Record<string, string | null> {
  const o = obj(value, path);
  const out: Record<string, string | null> = {};
  for (const [k, v] of Object.entries(o)) out[k] = strOrNull(v, `${path}.${k}`);
  return out;
}

function parseOrder(value: unknown, path: string): SlotOrder | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    intent_id: str(has(o, 'intent_id', path), `${path}.intent_id`),
    position_id: str(has(o, 'position_id', path), `${path}.position_id`),
    kind: oneOf(has(o, 'kind', path), `${path}.kind`, SLOT_ORDER_KINDS),
    who: oneOf(has(o, 'who', path), `${path}.who`, ['HUMAN', 'SYSTEM'] as const),
    order_type: oneOf(has(o, 'order_type', path), `${path}.order_type`, ['LIMIT', 'MARKET'] as const),
    price: decimalOrNull(has(o, 'price', path), `${path}.price`),
    price_blank_reason: why(o, 'price', path),
    qty: decimal(has(o, 'qty', path), `${path}.qty`),
    filled: decimal(has(o, 'filled', path), `${path}.filled`),
    venue_state: oneOf(has(o, 'venue_state', path), `${path}.venue_state`, SLOT_VENUE_STATES),
    covers: str(has(o, 'covers', path), `${path}.covers`),
    cause: strOrNull(opt(o, 'cause'), `${path}.cause`),
  };
}

function parseAutoTakeProfit(value: unknown, path: string): AutoTakeProfit | null {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    source: str(has(o, 'source', path), `${path}.source`),
    rows: list(has(o, 'rows', path), `${path}.rows`, (r, p) => {
      const ro = obj(r, p);
      return {
        row: str(has(ro, 'row', p), `${p}.row`),
        code: str(has(ro, 'code', p), `${p}.code`),
        sells: oneOf(has(ro, 'sells', p), `${p}.sells`, ['WHOLE_LOT', 'HALF', 'THIRD'] as const),
        text: str(has(ro, 'text', p), `${p}.text`),
      };
    }),
    order: str(has(o, 'order', path), `${path}.order`),
    tp2: str(has(o, 'tp2', path), `${path}.tp2`),
    person_lot: str(has(o, 'person_lot', path), `${path}.person_lot`),
  };
}

/**
 * 걸린 매도의 원인 한 줄 — 강한 저항대 익절이면 그 행의 몫과 말(서버 `auto_take_profit`), 아니면 사유 레지스트리의 말, 없으면 null.
 * 원 코드는 부르는 쪽이 툴팁에.
 */
export function slotCauseText(cause: string | null, auto: AutoTakeProfit | null, registry: (code: string) => string | null): string | null {
  if (cause === null) return null;
  const row = auto?.rows.find((r) => r.code === cause);
  if (row) return `강한 저항대 익절(${({ WHOLE_LOT: '로트 전부', HALF: '절반', THIRD: '3분의 1' } as const)[row.sells]})`;
  return registry(cause);
}

function parseBand(value: unknown, path: string): SlotBand {
  const o = obj(value, path);
  return {
    basis: oneOf(has(o, 'basis', path), `${path}.basis`, SLOT_BAND_BASES),
    atr: decimalOrNull(has(o, 'atr', path), `${path}.atr`),
    atr_blank_reason: why(o, 'atr', path),
    tp_arm_atr_ppm: num(has(o, 'tp_arm_atr_ppm', path), `${path}.tp_arm_atr_ppm`),
    near_stop_disarm_atr_ppm: num(has(o, 'near_stop_disarm_atr_ppm', path), `${path}.near_stop_disarm_atr_ppm`),
    rest_from: decimal(has(o, 'rest_from', path), `${path}.rest_from`),
    near_stop: decimalOrNull(has(o, 'near_stop', path), `${path}.near_stop`),
    near_stop_blank_reason: why(o, 'near_stop', path),
    stop_line: decimalOrNull(has(o, 'stop_line', path), `${path}.stop_line`),
    stop_line_blank_reason: why(o, 'stop_line', path),
  };
}

function parseSlot(value: unknown, path: string): SellSlot {
  const o = obj(value, path);
  const bid = has(o, 'bid', path);
  return {
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    symbol_blank_reason: why(o, 'symbol', path),
    state: has(o, 'state', path) === null ? null : oneOf(has(o, 'state', path), `${path}.state`, SLOT_STATES),
    state_blank_reason: why(o, 'state', path),
    order: parseOrder(has(o, 'order', path), `${path}.order`),
    order_blank_reason: why(o, 'order', path),
    orders_open: numOrNull(has(o, 'orders_open', path), `${path}.orders_open`),
    orders_open_blank_reason: why(o, 'orders_open', path),
    take_profits: list(has(o, 'take_profits', path), `${path}.take_profits`, (t, p) => {
      const to = obj(t, p);
      const rv = has(to, 'reason', p);
      const r = rv === null ? null : obj(rv, `${p}.reason`);
      const status = has(to, 'status', p);
      return {
        kind: oneOf(has(to, 'kind', p), `${p}.kind`, SLOT_TP_KINDS),
        position_id: str(has(to, 'position_id', p), `${p}.position_id`),
        line: decimal(has(to, 'line', p), `${p}.line`),
        qty_on_touch: decimal(has(to, 'qty_on_touch', p), `${p}.qty_on_touch`),
        band: parseBand(has(to, 'band', p), `${p}.band`),
        status: status === null ? null : oneOf(status, `${p}.status`, SLOT_TP_STATUSES),
        status_blank_reason: why(to, 'status', p),
        reason: r === null ? null : { code: oneOf(has(r, 'code', `${p}.reason`), `${p}.reason.code`, SLOT_TP_REASONS), args: args(has(r, 'args', `${p}.reason`), `${p}.reason.args`) },
        n: numOrNull(opt(to, 'n'), `${p}.n`),
      };
    }),
    take_profits_blank_reason: why(o, 'take_profits', path),
    stops: list(has(o, 'stops', path), `${path}.stops`, (s, p) => {
      const so = obj(s, p);
      return {
        kind: oneOf(has(so, 'kind', p), `${p}.kind`, SLOT_STOP_KINDS),
        position_id: str(has(so, 'position_id', p), `${p}.position_id`),
        price: decimal(has(so, 'price', p), `${p}.price`),
        qty: decimal(has(so, 'qty', p), `${p}.qty`),
        near_stop: decimalOrNull(has(so, 'near_stop', p), `${p}.near_stop`),
        near_stop_blank_reason: why(so, 'near_stop', p),
        // 정민님 10-19 변경 2 — 그 전 서버는 칸이 없어 null(사유도 없음).
        distance_bp: (() => {
          const v = numOrNull(opt(so, 'distance_bp'), `${p}.distance_bp`);
          if (v !== null && !Number.isInteger(v)) fail(`${p}.distance_bp`, '정수 bp 또는 null', v);
          return v;
        })(),
        distance_bp_blank_reason: why(so, 'distance_bp', p),
        near: boolOrNull(opt(so, 'near'), `${p}.near`),
        near_blank_reason: why(so, 'near', p),
        n: numOrNull(opt(so, 'n'), `${p}.n`),
        state: opt(so, 'state') === null ? null : oneOf(opt(so, 'state'), `${p}.state`, STOP_LINE_STATES),
        floor: decimalOrNull(opt(so, 'floor'), `${p}.floor`),
        pnl_at_line: decimalOrNull(opt(so, 'pnl_at_line'), `${p}.pnl_at_line`),
        pnl_at_line_nav_bp: numOrNull(opt(so, 'pnl_at_line_nav_bp'), `${p}.pnl_at_line_nav_bp`),
        pnl_at_line_r_bp: numOrNull(opt(so, 'pnl_at_line_r_bp'), `${p}.pnl_at_line_r_bp`),
      };
    }),
    lots: (() => {
      const v = opt(o, 'lots');
      if (v === null) return [];
      return list(v, `${path}.lots`, (l, p) => {
        const lo = obj(l, p);
        return { position_id: str(has(lo, 'position_id', p), `${p}.position_id`), lines: parseLotLines(opt(lo, 'lines'), `${p}.lines`), lines_blank_reason: why(lo, 'lines', p) };
      });
    })(),
    bid:
      bid === null
        ? null
        : (() => {
            const b = obj(bid, `${path}.bid`);
            const estimate = has(b, 'estimate', `${path}.bid`);
            // 서버의 매수 1호가는 늘 추정 — 확정이라고 말하는 응답은 계약 위반.
            if (estimate !== true) fail(`${path}.bid.estimate`, 'true', estimate);
            return {
              price: decimal(has(b, 'price', `${path}.bid`), `${path}.bid.price`),
              observed_at: strOrNull(has(b, 'observed_at', `${path}.bid`), `${path}.bid.observed_at`),
              estimate: true as const,
            };
          })(),
    bid_blank_reason: why(o, 'bid', path),
    person_sell: parsePersonSell(opt(o, 'person_sell'), `${path}.person_sell`),
    person_sell_blank_reason: why(o, 'person_sell', path),
  };
}

function parsePersonSell(value: unknown, path: string): SellSlot['person_sell'] {
  if (value === null) return null;
  const o = obj(value, path);
  return {
    effect: oneOf(has(o, 'effect', path), `${path}.effect`, PERSON_SELL_EFFECTS),
    code: strOrNull(has(o, 'code', path), `${path}.code`),
    code_blank_reason: why(o, 'code', path),
    text: str(has(o, 'text', path), `${path}.text`),
  };
}

function parseData(value: unknown, path: string): SellSlotData {
  const o = obj(value, path);
  const src = obj(has(o, 'runtime_source', path), `${path}.runtime_source`);
  const sp = `${path}.runtime_source`;
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    runtime_source: {
      kind: str(has(src, 'kind', sp), `${sp}.kind`),
      status: oneOf(has(src, 'status', sp), `${sp}.status`, ['READY', 'NOT_READY', 'NOT_CONFIGURED'] as const),
      blank_reason: strOrNull(has(src, 'blank_reason', sp), `${sp}.blank_reason`),
    },
    rule: str(has(o, 'rule', path), `${path}.rule`),
    sell_all: strOrNull(opt(o, 'sell_all'), `${path}.sell_all`),
    auto_take_profit: parseAutoTakeProfit(opt(o, 'auto_take_profit'), `${path}.auto_take_profit`),
    slots: list(has(o, 'slots', path), `${path}.slots`, parseSlot),
    slots_blank_reason: why(o, 'slots', path),
    row_defects: list(has(o, 'row_defects', path), `${path}.row_defects`, (d, p) => {
      const dd = obj(d, p);
      return { table: str(has(dd, 'table', p), `${p}.table`), key: str(has(dd, 'key', p), `${p}.key`), reason: str(has(dd, 'reason', p), `${p}.reason`) };
    }),
  };
}

export function parseSellSlots(raw: unknown): SellSlotEnvelope {
  return parseEnvelope(raw, SELL_SLOT_SCHEMA, parseData);
}

/** 주문 창 = 그 종목 하나, 기호 없음 = 이 시장의 보유 종목 전부(손절선 가까움 알림용). */
export function sellSlotPath(market: string, symbol?: string | null): string {
  const p = new URLSearchParams({ market });
  if (symbol) p.set('symbol', symbol);
  return `/api/v1/runtime/sell-slots?${p}`;
}

const trim = (v: string): string => (v.includes('.') ? v.replace(/0+$/, '').replace(/\.$/, '') : v);

/**
 * 익절선 사유의 서버 인자를 한 줄로(값은 서버 글자 그대로 — 화면은 호가와 구간을 견주지 않는다). 사유 자체의 말은 사유 레지스트리
 * (`desk` 소유, 용어집 `sellSlotReason`)가 맡고, 이 줄은 그 옆에 붙는 숫자다.
 */
export function tpReasonDetail(reason: NonNullable<SlotTakeProfit['reason']>): string | null {
  const a = reason.args;
  const v = (k: string): string | null => (a[k] === null || a[k] === undefined ? null : trim(a[k] as string));
  const bid = v('bid');
  const parts: string[] = [];
  switch (reason.code) {
    case 'DESK_TP_RESTS':
      if (v('rest_from')) parts.push(`거는 구간 ${v('rest_from')} 이상`);
      break;
    case 'DESK_TP_SLOT_TAKEN':
      if (v('intent_id')) parts.push(`자리를 차지한 주문 ${v('intent_id')}`);
      break;
    case 'DESK_TP_BID_UNKNOWN':
      if (v('detail')) parts.push(v('detail') as string);
      break;
    case 'DESK_TP_NEAR_STOP':
      if (bid) parts.push(`매수 1호가 ${bid}`);
      parts.push(v('near_stop') ? `손절선 가까움 ${v('near_stop')} 이하` : '손절선 가까움 가격 없음');
      break;
    case 'DESK_TP_UNDER_BAND':
    case 'DESK_TP_IN_BAND':
      if (bid) parts.push(`매수 1호가 ${bid}`);
      if (v('rest_from')) parts.push(`거는 구간 ${v('rest_from')} 이상`);
      if (v('line')) parts.push(`익절선 ${v('line')}`);
      break;
  }
  return parts.length ? parts.join(' · ') : null;
}

/** ppm 배수 → 소수 배수 글(`250000` → `0.25`) — 서버 [U] 상수의 단위만 바꾼다. */
export function ppmText(ppm: number): string {
  return trim((ppm / 1_000_000).toFixed(6));
}
