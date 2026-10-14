/**
 * 주문 창의 칸(STAGE-BOUNDARIES §9-6) — 창(OrderTicket)과 차트(ChartPanel → CandleChart 의 선)가 같이 쓴다. 차트에서 선을 끌면 칸이
 * 바뀌고, 칸을 고치면 선이 따라 움직인다(D8 가). 창의 자리는 이 브라우저에 기억한다(D6 B — 화면 보조, 매매 상태가 아님).
 */
import { linesOf, priceString, type Draft, type HumanPlaybook, type Market, type OrderType, type Side, type Tif } from './orderTicket';

const POS_KEY = 'desk.orderTicket.pos';

function readPos(): { x: number; y: number } | null {
  try {
    const raw = localStorage.getItem(POS_KEY);
    if (!raw) return null;
    const v = JSON.parse(raw) as { x?: unknown; y?: unknown };
    return typeof v.x === 'number' && typeof v.y === 'number' ? { x: v.x, y: v.y } : null;
  } catch {
    return null;
  }
}

class OrderDraftStore {
  open = $state(false);
  folded = $state(false);
  market = $state<Market>('KR');
  symbol = $state('');
  account = $state<string | null>(null);
  side = $state<Side>('BUY');
  type = $state<OrderType>('LIMIT');
  qty = $state('');
  limit = $state('');
  stop = $state('');
  tp = $state('');
  tif = $state<Tif>('DAY');
  sellAll = $state(false);
  /** 매수 lot 의 관리 방식(§9-3) — 기본 없음, 정민님이 고른다. */
  playbook = $state<HumanPlaybook>('none');
  /** 매수: 고른 보유 로트에 추가 매수(ADD) — 아니면 새 로트 진입. */
  add = $state(false);
  /** 고른 보유 로트(보유 로트 id) — 매도와 추가 매수의 대상. */
  sellLot = $state<string | null>(null);
  /** 고른 계좌의 이 종목 보유 로트와 러너가 지키는 손절(주문 창이 장부를 읽을 때 채움) — 차트에 그 선을 그린다. */
  held = $state.raw<readonly { position_id: string; stop: string; qty: string }[]>([]);
  /** 손절 올림 제안(차트에서 보유 손절선을 끈 자리) — 보내 러너가 확인하기 전까지 원래 선은 움직이지 않는다. */
  raise = $state<{ position_id: string; price: string } | null>(null);
  /** 고른 계좌의 이 종목 보유 로트의 익절선(de ad3a37ca5 — 러너가 지켜보는 선) — 차트에 그 선을 그린다(주문 창이 장부를 읽을 때 채움). */
  heldTp = $state.raw<readonly { position_id: string; price: string; qty: string }[]>([]);
  /** 익절선 제안(차트에서 익절선을 끈 자리 · 주문 창에서 정하기) — 보내 러너가 적용하기 전까지 원래 선은 그대로. */
  tpMove = $state<{ position_id: string; price: string } | null>(null);
  /** 창의 자리(화면 왼쪽 위 기준 px) — 없으면 기본 자리. */
  pos = $state<{ x: number; y: number } | null>(readPos());

  draft(): Draft {
    return {
      market: this.market,
      side: this.side,
      type: this.type,
      qty: this.qty,
      limit: this.limit,
      stop: this.stop,
      tp: this.tp,
      tif: this.tif,
      sellAll: this.sellAll,
      playbook: this.playbook,
      add: this.add,
    };
  }

  /** 차트에 그릴 선 — 이 종목의 창이 열려 있을 때만. */
  linesFor(market: string, symbol: string) {
    if (!(this.open && this.market === market && this.symbol === symbol)) return [];
    const out = linesOf(this.draft());
    for (const h of this.held) {
      const price = Number(h.stop);
      if (Number.isFinite(price) && price > 0) out.push({ key: `held:${h.position_id}`, price, title: `보유 손절 ${h.stop} · ${h.qty}주`, tone: 'held' });
    }
    const r = this.raise;
    const at = r ? Number(r.price) : NaN;
    if (r && Number.isFinite(at) && at > 0) out.push({ key: `raise:${r.position_id}`, price: at, title: `올릴 손절 ${r.price}`, tone: 'raise' });
    for (const t of this.heldTp) {
      const price = Number(t.price);
      if (Number.isFinite(price) && price > 0) out.push({ key: `tp-held:${t.position_id}`, price, title: `익절선 ${t.price} · ${t.qty}주`, tone: 'tp-held' });
    }
    const m = this.tpMove;
    const to = m ? Number(m.price) : NaN;
    if (m && Number.isFinite(to) && to > 0) out.push({ key: `tp-move:${m.position_id}`, price: to, title: `새 익절선 ${m.price}`, tone: 'tp-move' });
    return out;
  }

  /**
   * 종목의 창을 연다. 다른 종목이면 칸을 비우고, 손절선은 러너 시나리오의 손절 자리(서버 레벨)로, 지정가는 마지막 가격으로 미리 채운다.
   * 같은 종목이면 쓰던 칸을 그대로 두고 펼치기만.
   */
  openFor(market: Market, symbol: string, prefill: { stop?: string | null; price?: string | null }): void {
    if (this.market !== market || this.symbol !== symbol) {
      this.market = market;
      this.symbol = symbol;
      this.side = 'BUY';
      this.type = 'LIMIT';
      this.qty = '';
      this.tp = '';
      this.tif = 'DAY';
      this.sellAll = false;
      this.playbook = 'none';
      this.add = false;
      this.sellLot = null;
      this.held = [];
      this.raise = null;
      this.heldTp = [];
      this.tpMove = null;
      this.stop = prefill.stop ?? '';
      this.limit = prefill.price ?? '';
    }
    this.open = true;
    this.folded = false;
  }

  close(): void {
    this.open = false;
  }

  /** 차트에서 끈 선(D8 가) — 칸에 시장 자릿수로 적는다. */
  drag(key: string, price: number): void {
    const text = priceString(this.market, price);
    // 보유 손절선(또는 그 올림 제안)을 끌면 그 로트의 손절 올림 제안 — 보내기 전 확인은 주문 창이 한다.
    const lot = key.startsWith('held:') ? key.slice(5) : key.startsWith('raise:') ? key.slice(6) : null;
    if (lot !== null) {
      this.raise = { position_id: lot, price: text };
      return;
    }
    // 로트의 익절선(또는 그 제안)을 끌면 그 로트의 익절선 제안 — 주문 창의 익절선 칸이 받는다(TP_LINE).
    const tp = key.startsWith('tp-held:') ? key.slice(8) : key.startsWith('tp-move:') ? key.slice(8) : null;
    if (tp !== null) {
      this.tpMove = { position_id: tp, price: text };
      return;
    }
    if (key === 'limit') this.limit = text;
    else if (key === 'stop') this.stop = text;
    else if (key === 'tp') this.tp = text;
  }

  place(x: number, y: number): void {
    this.pos = { x, y };
    try {
      localStorage.setItem(POS_KEY, JSON.stringify(this.pos));
    } catch {
      // 저장소가 막힌 창(사생활 보호 등) — 자리만 기억하지 못한다.
    }
  }
}

export const orderDraft = new OrderDraftStore();
