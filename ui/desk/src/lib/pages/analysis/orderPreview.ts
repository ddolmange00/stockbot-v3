/**
 * 주문 미리보기(STAGE-BOUNDARIES §9-6 O2) — `ui.order_preview.v1`(`/api/v1/instrument/order-preview`). 호가 단위 · 가격 제한폭 ·
 * 한 번 체결의 수수료 · 증권사 주문가능 현금은 서버가 러너 · 사전 검사와 같은 계산으로 낸 값이다(화면은 그대로 적는다).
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
    buying_power_rule: str(has(o, 'buying_power_rule', path), `${path}.buying_power_rule`),
    gaps: list(has(o, 'gaps', path), `${path}.gaps`, (g, p) => {
      const go = obj(g, p);
      return { field: str(has(go, 'field', p), `${p}.field`), reason: str(has(go, 'reason', p), `${p}.reason`) };
    }),
  };
}

export type OrderPreviewEnvelope = Envelope<typeof ORDER_PREVIEW_SCHEMA, OrderPreview>;

export function parseOrderPreview(raw: unknown): OrderPreviewEnvelope {
  return parseEnvelope(raw, ORDER_PREVIEW_SCHEMA, parseData);
}

/** 미리보기 주소 — 가격 · 수량은 있을 때만(서버가 없는 칸에 그 사유를 적는다). */
export function orderPreviewPath(q: { market: string; symbol: string; account: string; side: 'BUY' | 'SELL'; price: string | null; qty: string | null }): string {
  const p = new URLSearchParams({ market: q.market, symbol: q.symbol, account: q.account, side: q.side });
  if (q.price) p.set('price', q.price);
  if (q.qty) p.set('qty', q.qty);
  return `/api/v1/instrument/order-preview?${p}`;
}
