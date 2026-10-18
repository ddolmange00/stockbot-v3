/**
 * 주문 창의 칸(STAGE-BOUNDARIES §9-6 · DESK-1018 §3.1) — 창(OrderTicket)과 차트(ChartPanel → CandleChart 의 선) · 호가판(OrderBookPanel)이
 * 같이 쓴다. 차트에서 선을 끌면 칸이 바뀌고, 칸을 고치면 선이 따라 움직인다(D8 가). 호가판의 가격을 누르면 그 가격이 지정가로 온다
 * (키움 4989). 상자의 자리와 펼침 · 접힘은 이 브라우저에 기억한다(D6 B — 화면 보조, 매매 상태가 아님).
 */
import type { QtyBasis } from './orderPreview';
import { linesOf, priceString, type Draft, type HumanPlaybook, type Market, type Side, type Tif } from './orderTicket';

const POS_KEY = 'desk.orderTicket.pos';
const OPEN_KEY = 'desk.orderTicket.open';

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

function readOpen(): boolean {
  try {
    return localStorage.getItem(OPEN_KEY) === '1';
  } catch {
    return false;
  }
}

class OrderDraftStore {
  /** 주문 상자가 펼쳐져 주문 창인가(접힘 = 오른쪽 아래 작은 상자) — 이 브라우저에 기억한다. */
  open = $state(readOpen());
  market = $state<Market>('KR');
  symbol = $state('');
  account = $state<string | null>(null);
  side = $state<Side>('BUY');
  /** 수량 기준 — 숫자를 직접 치면 그 칸(주 · 금액)이 기준이 되고 % 는 풀린다(키움 4989). */
  basis = $state<QtyBasis>('SHARES');
  qty = $state('');
  amount = $state('');
  /** 가용 %(bp) — 슬라이더 · 눈금 단추. */
  pctBp = $state<number | null>(null);
  /** R 배수(매수만, RISK_R) — 미리보기에만 묻고, 주문은 서버가 정한 주 수로. */
  rText = $state('');
  limit = $state('');
  /**
   * 지정가를 아직 사람이 고치지 않았다 — 실시간 최우선 호가(매수 = 매도 1호가, 매도 = 매수 1호가)가 오면 그 값으로 한 번 채운다.
   * 칸을 치거나 · 선을 끌거나 · 틱을 옮기거나 · 호가판 · 추격 상한을 고르면 꺼진다(호가가 움직여도 적은 가격을 바꾸지 않는다).
   */
  limitAuto = $state(true);
  /** 사람이 지정가를 골랐다(칸 · 틱 · 선 · 호가판 · 추격 상한) — 매수 · 매도를 바꿔도 그 가격을 둔다. */
  limitTouched = $state(false);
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
      basis: this.basis,
      qty: this.qty,
      amount: this.amount,
      pctBp: this.pctBp,
      rText: this.rText,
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
   * 주문 상자를 이 종목에 붙인다(종목분석이 보는 종목 — 펼침 · 접힘은 그대로). 다른 종목이면 칸을 비우고, 손절선은 러너 시나리오의
   * 손절 자리(서버 레벨)로, 지정가는 마지막 가격으로 미리 채운다(실시간 최우선 호가가 오면 창이 그 값으로 바꾼다 — `limitAuto`).
   * 같은 종목이면 쓰던 칸을 그대로 둔다. 새로 붙였으면 true.
   */
  bind(market: Market, symbol: string, prefill: { stop?: string | null; price?: string | null }): boolean {
    if (this.market !== market || this.symbol !== symbol) {
      this.market = market;
      this.symbol = symbol;
      this.side = 'BUY';
      this.basis = 'SHARES';
      this.qty = '';
      this.amount = '';
      this.pctBp = null;
      this.rText = '';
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
      this.limitAuto = true;
      this.limitTouched = false;
      return true;
    }
    return false;
  }

  /**
   * 상자를 펼쳐 이 종목의 창으로(정민님 10-19 변경 5 — 주문 여는 곳은 이 상자 하나). 붙어 있던 종목이면 쓰던 칸을 두고, 비어 있는
   * 손절 · 지정가만 지금 값으로 채운다(상자가 붙은 뒤에 러너 시나리오 · 시세가 온 경우).
   */
  openFor(market: Market, symbol: string, prefill: { stop?: string | null; price?: string | null }): void {
    if (!this.bind(market, symbol, prefill)) {
      if (this.stop === '' && prefill.stop) this.stop = prefill.stop;
      if (this.limit === '' && prefill.price) this.limit = prefill.price;
    }
    this.setOpen(true);
  }

  /** 펼침(true) · 접힘(false) — 이 브라우저에 기억한다(자리와 같은 화면 보조). */
  setOpen(open: boolean): void {
    this.open = open;
    try {
      localStorage.setItem(OPEN_KEY, open ? '1' : '0');
    } catch {
      // 저장소가 막힌 창 — 펼침만 기억하지 못한다.
    }
  }

  /** 사람이 고른 지정가(칸 · 틱 · 호가판 · 추격 상한) — 그 뒤로는 호가가 와도 바꾸지 않는다. */
  setLimit(text: string): void {
    this.limit = text;
    this.limitAuto = false;
    this.limitTouched = true;
  }

  /** 실시간 최우선 호가로 지정가를 채움(사람이 고른 것이 아님 — 매수 · 매도를 바꾸면 다시 채운다). */
  fillLimit(text: string): void {
    this.limit = text;
    this.limitAuto = false;
  }

  /** 호가판의 가격을 누름 — 이 종목의 창이 열려 있을 때만 지정가로(다른 종목 · 닫힌 창은 무시). */
  pickPrice(market: string, symbol: string, price: string): void {
    if (!(this.open && this.market === market && this.symbol === symbol)) return;
    this.setLimit(price);
  }

  /** 매수 · 매도를 바꾼다 — 지정가를 사람이 고치지 않았으면 그 쪽의 최우선 호가로 다시 채운다. 수량 기준은 그 쪽 가용이 달라 비운다. */
  setSide(side: Side): void {
    if (this.side === side) return;
    this.side = side;
    if (!this.limitTouched) this.limitAuto = true;
    if (this.basis !== 'SHARES') {
      this.basis = 'SHARES';
      this.pctBp = null;
      this.amount = '';
      this.rText = '';
    }
  }

  /** R 배수 칸을 직접 침(매수만) — 기준 = R(% 모드가 풀린다). 주 수는 서버 미리보기가 정한다. */
  typeR(text: string): void {
    this.basis = 'RISK_R';
    this.rText = text;
    this.pctBp = null;
  }

  /** 주 칸을 직접 침 — 기준 = 주(% 모드가 풀린다). */
  typeQty(text: string): void {
    this.basis = 'SHARES';
    this.qty = text;
    this.pctBp = null;
  }

  /** 금액 칸을 직접 침 — 기준 = 금액(% 모드가 풀린다). */
  typeAmount(text: string): void {
    this.basis = 'AMOUNT';
    this.amount = text;
    this.pctBp = null;
  }

  /** 가용 % — 0 은 수량 없음(주 기준으로 비움). */
  setPct(bp: number): void {
    const v = Math.max(0, Math.min(10000, Math.round(bp)));
    if (v === 0) {
      this.basis = 'SHARES';
      this.pctBp = null;
      this.qty = '';
      return;
    }
    this.basis = 'CASH_PCT';
    this.pctBp = v;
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
    if (key === 'limit') this.setLimit(text);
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
