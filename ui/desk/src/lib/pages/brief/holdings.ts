/**
 * 브리핑 · 보유(G 칸, 2026-09-27 대표님 "봇 칸 대신 세션 요약 옆에 보유 종목 · 보유 포지션 손익 금액") — 러너 원천
 * `ui.runtime_auto.v1`(시장별 기본(모의) 계좌의 러너 장부 — plan/UI.md §16)을 옮기기만 한다.
 * - 보유 종목 = `positions[]`(열린 로트). 목록을 못 읽으면(`null`) 0 이 아니라 사유(`positions_blank_reason` · `runtime_source`).
 * - 평가 손익 = 서버 값만(러너 표시 평가, 세대 10 — §16): 계좌 `valuation.unrealized_net`(청산 수수료 뺀 합 — 열린 로트 전부 기준가가
 *   있을 때만 서버가 싣는다) → 없으면 로트마다 `valuation.unrealized_net` 이 모두 있을 때만 그 합. 하나라도 없으면 합계는 공백 +
 *   서버 사유(`valuation.blank_reason`) — 일부 합을 합계로 보이지 않는다. 보유 0 건은 "보유 없음"(0 원이 아님).
 * - 통합 전체 = 국장 원 + 미장 USD × 원/달러(지수 테이프 USDKRW) — **표시용 환산**(대표님 "통합: 국장/미장/전체"). 서버 합산 생산자가
 *   없으므로 화면이 곱하고 더한 표시 값이며 판단·저장에 쓰지 않는다. 한쪽 손익이나 환율이 없으면 전체도 공백.
 * 여기서 하는 계산은 10진 문자열의 덧셈(자릿수 맞춤 — 반올림 없음)과 위 표시용 환산뿐이다.
 */
import { NO_REASON } from '../../blank';
import type { IndexItem } from '../../data/contracts';
import type { PositionRow, RuntimeAutoEnvelope } from '../../data/runtime';

export type HoldMarket = 'KR' | 'US';

export interface Holding {
  position_id: string;
  symbol: string | null;
  name: string | null;
  instrument_id: string;
  qty: string;
  avg_price: string;
  pnl: string | null;
  /** 서버 실보유 여부·사유(검수 G-07) — 옛 서버면 null. */
  held: boolean | null;
  not_held_reason: string | null;
}

/** 값 또는 그 값이 없는 사유(둘 중 하나). */
export type Known<T> = { value: T; reason: null } | { value: null; reason: string };

export interface MarketHoldings {
  market: HoldMarket;
  currency: string | null;
  /** 보유 목록(서버 순서 — 갱신 늦은 순). 읽지 못했으면 사유. */
  rows: Known<Holding[]>;
  /** 평가 손익 합계(10진 문자열, 계좌 통화). 보유 0 건이면 value null + reason "보유 없음". */
  pnl: Known<string>;
  /** 러너 원천 상태 한 줄(READY 가 아니면 사유) — 칸 머리 표지. */
  source: { ready: boolean; reason: string | null };
}

const HOLD_NONE = '보유 없음';


function holding(p: PositionRow): Holding {
  return {
    position_id: p.position_id,
    symbol: p.symbol,
    name: p.name,
    instrument_id: p.instrument_id,
    qty: p.qty,
    avg_price: p.avg_price,
    pnl: p.valuation?.unrealized_net ?? null,
    held: p.held,
    not_held_reason: p.not_held_reason,
  };
}

/** 10진 문자열 덧셈 — 자릿수를 큰 쪽으로 맞춘다(반올림·부동소수 없음). */
export function addDecimals(values: readonly string[]): string {
  let scale = 0;
  for (const v of values) scale = Math.max(scale, (v.split('.')[1] ?? '').length);
  let total = 0n;
  for (const v of values) {
    const negative = v.startsWith('-');
    const [whole, frac = ''] = (negative ? v.slice(1) : v).split('.');
    const n = BigInt(`${whole}${frac.padEnd(scale, '0')}`);
    total += negative ? -n : n;
  }
  const negative = total < 0n;
  const digits = (negative ? -total : total).toString().padStart(scale + 1, '0');
  const whole = scale ? digits.slice(0, -scale) : digits;
  const frac = scale ? `.${digits.slice(-scale)}` : '';
  return `${negative ? '-' : ''}${whole}${frac}`;
}

/** 시장 하나의 보유·평가 손익. `env` 가 없으면(아직 못 받음) null. */
export function marketHoldings(market: HoldMarket, env: RuntimeAutoEnvelope | null): MarketHoldings | null {
  if (!env) return null;
  const d = env.data;
  const sourceReason = d.runtime_source.status === 'READY' ? null : (d.runtime_source.blank_reason ?? `러너 원천 ${d.runtime_source.status}`);
  const source = { ready: d.runtime_source.status === 'READY', reason: sourceReason };
  const currency = d.account?.currency ?? null;
  if (d.positions === null) {
    const reason = d.positions_blank_reason ?? sourceReason ?? `보유 목록 없음 — ${NO_REASON}`;
    return { market, currency, rows: { value: null, reason }, pnl: { value: null, reason }, source };
  }
  const rows = d.positions.map(holding);
  let pnl: Known<string>;
  if (rows.length === 0) pnl = { value: null, reason: HOLD_NONE };
  else if (d.valuation?.unrealized_net != null) pnl = { value: d.valuation.unrealized_net, reason: null };
  else if (rows.every((r) => r.pnl !== null)) pnl = { value: addDecimals(rows.map((r) => r.pnl as string)), reason: null };
  else {
    const lotReason = d.positions.find((p) => p.valuation?.unrealized_net == null)?.valuation?.blank_reason ?? null;
    pnl = { value: null, reason: d.valuation?.blank_reason ?? lotReason ?? '러너가 평가 손익을 게시하지 않음' };
  }
  return { market, currency, rows: { value: rows, reason: null }, pnl, source };
}

export interface CombinedPnl {
  /** 원 단위 표시값(정수 반올림) 또는 사유. */
  krw: Known<number>;
  /** 쓴 환율(USDKRW 값 · 상태 · 시각) — 툴팁. */
  fx: IndexItem | null;
  /** 환율이 서버 판정 STALE — 표시값에 호박 점. */
  fxStale: boolean;
}

/**
 * 통합 전체(표시용 환산) — 국장 원 손익 + 미장 USD 손익 × USDKRW. 보유 0 건 시장은 평가 손익이 정확히 0 이라 0 으로 더한다
 * (목록을 읽은 사실). 손익을 모르는 시장이 있거나 환율 값이 없으면 공백.
 */
export function combinedPnl(kr: MarketHoldings | null, us: MarketHoldings | null, fx: IndexItem | null): CombinedPnl {
  const part = (m: MarketHoldings | null, name: string): Known<number> => {
    if (!m) return { value: null, reason: `${name} 러너 원천을 아직 받지 않음` };
    if (m.pnl.value !== null) return { value: Number(m.pnl.value), reason: null };
    if (m.rows.value !== null && m.rows.value.length === 0) return { value: 0, reason: null };
    return { value: null, reason: `${name} 평가 손익 없음 — ${m.pnl.reason}` };
  };
  const a = part(kr, '국장');
  const b = part(us, '미장');
  const fxStale = fx?.status === 'STALE';
  const empty = (m: MarketHoldings | null) => m !== null && m.rows.value !== null && m.rows.value.length === 0;
  if (empty(kr) && empty(us)) return { krw: { value: null, reason: HOLD_NONE }, fx, fxStale };
  if (a.value === null) return { krw: a, fx, fxStale };
  if (b.value === null) return { krw: b, fx, fxStale };
  if (b.value === 0) return { krw: { value: Math.round(a.value), reason: null }, fx, fxStale };
  if (!fx || fx.value === null) return { krw: { value: null, reason: `원/달러 환율 값 없음${fx?.blank_reason ? ` — ${fx.blank_reason}` : ''}` }, fx, fxStale };
  return { krw: { value: Math.round(a.value + b.value * fx.value), reason: null }, fx, fxStale };
}
