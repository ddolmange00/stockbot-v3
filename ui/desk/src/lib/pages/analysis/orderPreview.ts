/**
 * 주문 미리보기(STAGE-BOUNDARIES §9-6 O2) — `ui.order_preview.v1`(`/api/v1/instrument/order-preview`). 호가 단위 · 가격 제한폭 ·
 * 한 번 체결의 수수료 · 증권사 주문가능 현금은 서버가 러너 · 사전 검사와 같은 계산으로 낸 값이다(화면은 그대로 적는다).
 * 토스 실거래 계좌는 `broker_limits` — 토스가 직접 말한 판매가능 수량 · 상하한가 · 수수료율(브로커 뷰가 마지막에 읽은 값).
 * 시장가 매수는 `market_ceiling` — 최대 체결가가 있는 지정가로 나가는 그 상한의 추정(§9-3 H2 ②, 러너와 같은 함수 · 같은 패키지).
 */
import { boolOrNull, has, list, num, obj, oneOf, opt, parseEnvelope, str, strOrNull, type Envelope } from '../../data/guard';
import { decimal, decimalOrNull } from '../../data/runtime';
import { parseBrokerCash, type BrokerCash } from '../auto/paper';

export const ORDER_PREVIEW_SCHEMA = 'ui.order_preview.v1';

export interface PreviewTick {
  size: string;
  aligned: boolean;
  /** 이 가격을 내림 · 올림한 호가 단위의 가격(서버 호가 단위 표). */
  down: string;
  up: string;
}

export interface PreviewBand {
  lower: string;
  upper: string;
  /** 기준가(직전 개장일 종가 × 오늘 기업행동). */
  reference: string;
  reference_close: string;
  reference_date: string;
  ex_day_actions: number;
}

/** 토스 실거래 계좌의 증권사 한도(브로커 뷰 `toss_order_limits.v1`) — 값마다 없으면 그 사유. */
export interface BrokerLimits {
  /** 어느 계좌의 값인가(브로커 뷰가 읽는 토스 계좌). */
  basis: string;
  /** 브로커 뷰가 읽은 시각. */
  observed_at: string | null;
  /** 15분 넘게 지난 값. */
  stale: boolean;
  sellable_quantity: string | null;
  sellable_quantity_blank_reason: string | null;
  /** 소수 비율(`0.00015` = 0.015 %). */
  commission_rate: string | null;
  commission_rate_blank_reason: string | null;
  price_limit: { upper: string | null; lower: string | null; currency: string | null; read_on: string | null } | null;
  price_limit_blank_reason: string | null;
}

/**
 * 플레이북 진입(눌림 · 돌파)의 존과 무효선 X — 러너가 게시한 합류 띠(HEALTHY 만, 가격을 품은 띠 · 없으면 아래 지지 띠)의 하단을
 * 호가 단위로 내린 값, 러너와 같은 함수(de `playbook_band_of` · `playbook_x`). 러너는 판단 회차에 자기 보기로 다시 정하므로 추정이다.
 */
export interface PlaybookZone {
  playbook: string;
  x: string;
  zone: { lo: string; hi: string; holds_price: boolean };
  observed_at: string | null;
  /** 진입가(지정가 · 시장가 매수의 최대 체결가 추정)와 그 종류 — 아직 없으면 null. */
  entry: { price: string; kind: 'LIMIT' | 'MARKET_CEILING' } | null;
  /** X 가 진입가 아래인가 — 아니면 러너가 거부한다. 진입가가 없으면 null. */
  below_entry: boolean | null;
}

/**
 * 시장가 매수의 최대 체결가 추정 — 매도 1호가 × (1 + 사람 주문 패키지의 추격 상한), 호가 단위로 내림. 러너는 주문을 내는 판단 회차의
 * 매도 1호가로 다시 정하므로 추정이다(확정 값은 영수증).
 */
export interface MarketCeiling {
  ceiling: string;
  /** 러너가 묶는 오늘 상한가(국장, 가격 제한폭을 알 때) — 없으면 null(미장 · 제한폭 미정: 묶지 않음). */
  upper_limit: string | null;
  /** 최대 체결가가 상한가에서 멈췄나(de 682a4d5fa). */
  at_upper: boolean;
  /** 추격 상한(%, 패키지 값). */
  cap_pct: number;
  estimate: boolean;
  basis: { ask: string; observed_at: string | null; source: string };
}

export interface OrderPreview {
  account_id: string;
  lane: 'SHADOW' | 'PAPER' | 'LIVE';
  inputs: { side: 'BUY' | 'SELL'; price: string | null; qty: string | null };
  tick: PreviewTick | null;
  tick_blank_reason: string | null;
  band: PreviewBand | null;
  band_blank_reason: string | null;
  fee: { amount: string; currency: string } | null;
  fee_blank_reason: string | null;
  broker_cash: BrokerCash | null;
  broker_cash_blank_reason: string | null;
  broker_limits: BrokerLimits | null;
  broker_limits_blank_reason: string | null;
  /** 시장가 매수만 — 아니면 null 과 그 사유. 칸이 없는 옛 응답도 null. */
  market_ceiling: MarketCeiling | null;
  market_ceiling_blank_reason: string | null;
  /** 플레이북 매수만 — 아니면 null 과 그 사유(러너의 거부 말 포함). 칸이 없는 옛 응답도 null. */
  playbook_zone: PlaybookZone | null;
  playbook_zone_blank_reason: string | null;
  buying_power_rule: string;
  gaps: { field: string; reason: string }[];
}

function parseData(value: unknown, path: string): OrderPreview {
  const o = obj(value, path);
  const tick = has(o, 'tick', path);
  const band = has(o, 'band', path);
  const fee = has(o, 'fee', path);
  const inputs = obj(has(o, 'inputs', path), `${path}.inputs`);
  return {
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    lane: oneOf(has(o, 'lane', path), `${path}.lane`, ['SHADOW', 'PAPER', 'LIVE'] as const),
    inputs: {
      side: oneOf(has(inputs, 'side', `${path}.inputs`), `${path}.inputs.side`, ['BUY', 'SELL'] as const),
      price: decimalOrNull(has(inputs, 'price', `${path}.inputs`), `${path}.inputs.price`),
      qty: decimalOrNull(has(inputs, 'qty', `${path}.inputs`), `${path}.inputs.qty`),
    },
    tick:
      tick === null
        ? null
        : (() => {
            const t = obj(tick, `${path}.tick`);
            const aligned = boolOrNull(has(t, 'aligned', `${path}.tick`), `${path}.tick.aligned`);
            return {
              size: decimal(has(t, 'size', `${path}.tick`), `${path}.tick.size`),
              aligned: aligned === true,
              down: decimal(has(t, 'down', `${path}.tick`), `${path}.tick.down`),
              up: decimal(has(t, 'up', `${path}.tick`), `${path}.tick.up`),
            };
          })(),
    tick_blank_reason: strOrNull(opt(o, 'tick_blank_reason'), `${path}.tick_blank_reason`),
    band:
      band === null
        ? null
        : (() => {
            const b = obj(band, `${path}.band`);
            const bp = `${path}.band`;
            return {
              lower: decimal(has(b, 'lower', bp), `${bp}.lower`),
              upper: decimal(has(b, 'upper', bp), `${bp}.upper`),
              reference: decimal(has(b, 'reference', bp), `${bp}.reference`),
              reference_close: decimal(has(b, 'reference_close', bp), `${bp}.reference_close`),
              reference_date: str(has(b, 'reference_date', bp), `${bp}.reference_date`),
              ex_day_actions: num(has(b, 'ex_day_actions', bp), `${bp}.ex_day_actions`),
            };
          })(),
    band_blank_reason: strOrNull(opt(o, 'band_blank_reason'), `${path}.band_blank_reason`),
    fee:
      fee === null
        ? null
        : (() => {
            const f = obj(fee, `${path}.fee`);
            return { amount: decimal(has(f, 'amount', `${path}.fee`), `${path}.fee.amount`), currency: str(has(f, 'currency', `${path}.fee`), `${path}.fee.currency`) };
          })(),
    fee_blank_reason: strOrNull(opt(o, 'fee_blank_reason'), `${path}.fee_blank_reason`),
    broker_cash: parseBrokerCash(has(o, 'broker_cash', path), `${path}.broker_cash`),
    broker_cash_blank_reason: strOrNull(opt(o, 'broker_cash_blank_reason'), `${path}.broker_cash_blank_reason`),
    broker_limits: parseBrokerLimits(opt(o, 'broker_limits'), `${path}.broker_limits`),
    broker_limits_blank_reason: strOrNull(opt(o, 'broker_limits_blank_reason'), `${path}.broker_limits_blank_reason`),
    market_ceiling: parseCeiling(opt(o, 'market_ceiling'), `${path}.market_ceiling`),
    market_ceiling_blank_reason: strOrNull(opt(o, 'market_ceiling_blank_reason'), `${path}.market_ceiling_blank_reason`),
    playbook_zone: parsePlaybookZone(opt(o, 'playbook_zone') ?? null, `${path}.playbook_zone`),
    playbook_zone_blank_reason: strOrNull(opt(o, 'playbook_zone_blank_reason') ?? null, `${path}.playbook_zone_blank_reason`),
    buying_power_rule: str(has(o, 'buying_power_rule', path), `${path}.buying_power_rule`),
    gaps: list(has(o, 'gaps', path), `${path}.gaps`, (g, p) => {
      const go = obj(g, p);
      return { field: str(has(go, 'field', p), `${p}.field`), reason: str(has(go, 'reason', p), `${p}.reason`) };
    }),
  };
}

function parsePlaybookZone(value: unknown, path: string): PlaybookZone | null {
  if (value === null) return null;
  const o = obj(value, path);
  const z = obj(has(o, 'zone', path), `${path}.zone`);
  const zp = `${path}.zone`;
  const entry = has(o, 'entry', path);
  const holds = boolOrNull(has(z, 'holds_price', zp), `${zp}.holds_price`);
  return {
    playbook: str(has(o, 'playbook', path), `${path}.playbook`),
    x: decimal(has(o, 'x', path), `${path}.x`),
    zone: { lo: decimal(has(z, 'lo', zp), `${zp}.lo`), hi: decimal(has(z, 'hi', zp), `${zp}.hi`), holds_price: holds === true },
    observed_at: strOrNull(has(o, 'observed_at', path), `${path}.observed_at`),
    entry:
      entry === null
        ? null
        : (() => {
            const e = obj(entry, `${path}.entry`);
            return {
              price: decimal(has(e, 'price', `${path}.entry`), `${path}.entry.price`),
              kind: oneOf(has(e, 'kind', `${path}.entry`), `${path}.entry.kind`, ['LIMIT', 'MARKET_CEILING'] as const),
            };
          })(),
    below_entry: boolOrNull(has(o, 'below_entry', path), `${path}.below_entry`),
  };
}

function parseCeiling(value: unknown, path: string): MarketCeiling | null {
  if (value === null) return null;
  const o = obj(value, path);
  const b = obj(has(o, 'basis', path), `${path}.basis`);
  const bp = `${path}.basis`;
  const estimate = boolOrNull(has(o, 'estimate', path), `${path}.estimate`);
  return {
    ceiling: decimal(has(o, 'ceiling', path), `${path}.ceiling`),
    upper_limit: decimalOrNull(opt(o, 'upper_limit') ?? null, `${path}.upper_limit`),
    at_upper: opt(o, 'at_upper') === true,
    cap_pct: num(has(o, 'cap_pct', path), `${path}.cap_pct`),
    estimate: estimate !== false,
    basis: {
      ask: decimal(has(b, 'ask', bp), `${bp}.ask`),
      observed_at: strOrNull(has(b, 'observed_at', bp), `${bp}.observed_at`),
      source: str(has(b, 'source', bp), `${bp}.source`),
    },
  };
}

function parseBrokerLimits(value: unknown, path: string): BrokerLimits | null {
  if (value === null) return null;
  const o = obj(value, path);
  const limit = opt(o, 'price_limit');
  return {
    basis: str(has(o, 'basis', path), `${path}.basis`),
    observed_at: strOrNull(opt(o, 'observed_at'), `${path}.observed_at`),
    stale: opt(o, 'stale') === true,
    sellable_quantity: decimalOrNull(opt(o, 'sellable_quantity'), `${path}.sellable_quantity`),
    sellable_quantity_blank_reason: strOrNull(opt(o, 'sellable_quantity_blank_reason'), `${path}.sellable_quantity_blank_reason`),
    commission_rate: decimalOrNull(opt(o, 'commission_rate'), `${path}.commission_rate`),
    commission_rate_blank_reason: strOrNull(opt(o, 'commission_rate_blank_reason'), `${path}.commission_rate_blank_reason`),
    price_limit:
      limit === null
        ? null
        : (() => {
            const l = obj(limit, `${path}.price_limit`);
            const lp = `${path}.price_limit`;
            return {
              upper: decimalOrNull(opt(l, 'upper'), `${lp}.upper`),
              lower: decimalOrNull(opt(l, 'lower'), `${lp}.lower`),
              currency: strOrNull(opt(l, 'currency'), `${lp}.currency`),
              read_on: strOrNull(opt(l, 'read_on'), `${lp}.read_on`),
            };
          })(),
    price_limit_blank_reason: strOrNull(opt(o, 'price_limit_blank_reason'), `${path}.price_limit_blank_reason`),
  };
}

/** 소수 비율 → 백분율 글(`0.00015` → `0.015%`) — 서버 값의 표기만 바꾼다. */
export function rateText(rate: string): string {
  const pct = (Number(rate) * 100).toFixed(4).replace(/0+$/, '').replace(/\.$/, '');
  return `${pct}%`;
}

export type OrderPreviewEnvelope = Envelope<typeof ORDER_PREVIEW_SCHEMA, OrderPreview>;

export function parseOrderPreview(raw: unknown): OrderPreviewEnvelope {
  return parseEnvelope(raw, ORDER_PREVIEW_SCHEMA, parseData);
}

/** 미리보기 주소 — 가격 · 수량은 있을 때만(서버가 없는 칸에 그 사유를 적는다). */
export function orderPreviewPath(q: {
  market: string;
  symbol: string;
  account: string;
  side: 'BUY' | 'SELL';
  price: string | null;
  qty: string | null;
  order_type?: 'MARKET' | 'LIMIT';
  /** 플레이북 매수(PB_PULL · PB_BRK)와 그 손절선 — 서버가 존과 무효선 X 를 미리 본다. */
  playbook?: string | null;
  stop_line?: string | null;
}): string {
  const p = new URLSearchParams({ market: q.market, symbol: q.symbol, account: q.account, side: q.side });
  if (q.order_type) p.set('order_type', q.order_type);
  if (q.playbook && q.playbook !== 'none') p.set('playbook', q.playbook);
  if (q.stop_line) p.set('stop_line', q.stop_line);
  if (q.price) p.set('price', q.price);
  if (q.qty) p.set('qty', q.qty);
  return `/api/v1/instrument/order-preview?${p}`;
}
