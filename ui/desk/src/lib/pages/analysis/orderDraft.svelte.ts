/**
 * 주문 창의 칸(STAGE-BOUNDARIES §9-6 · DESK-1018 §3.1) — 창(OrderTicket)과 차트(ChartPanel → CandleChart 의 선) · 호가판(OrderBookPanel)이
 * 같이 쓴다. 차트에서 선을 끌면 칸이 바뀌고, 칸을 고치면 선이 따라 움직인다(D8 가). 호가판의 가격을 누르면 그 가격이 지정가로 온다
 * (키움 4989). 상자의 자리와 펼침 · 접힘은 이 브라우저에 기억한다(D6 B — 화면 보조, 매매 상태가 아님).
 */
import type { QtyBasis } from './orderPreview';
import type { OrderLine } from './CandleChart.svelte';
import { priceOf, qtyOf, raiseOnly, type Line, type StopLine } from './lineOrder';
import { priceString, type Draft, type HumanPlaybook, type Market, type Side, type Tif } from './orderTicket';

const POS_KEY = 'desk.orderTicket.pos';

/** 줄 목록의 모습(가격 · 수량 글) — 다시 깔기 전후를 견준다. */
function rowsKey(lines: readonly Line[]): string {
  return lines.map((l) => `${l.price.replace(/,/g, '').trim()}x${l.qty.trim()}`).join('|');
}
const OPEN_KEY = 'desk.orderTicket.open';

/** 기억한 상자 자리 — 왼쪽 위(px)와 그때의 화면 크기(옛 저장값 = null). 화면 크기가 달라지면 창이 차트 밖으로 다시 민다. */
export interface DockPos {
  x: number;
  y: number;
  vw: number | null;
  vh: number | null;
}

function readPos(): DockPos | null {
  try {
    const raw = localStorage.getItem(POS_KEY);
    if (!raw) return null;
    const v = JSON.parse(raw) as { x?: unknown; y?: unknown; vw?: unknown; vh?: unknown };
    if (typeof v.x !== 'number' || typeof v.y !== 'number') return null;
    return { x: v.x, y: v.y, vw: typeof v.vw === 'number' ? v.vw : null, vh: typeof v.vh === 'number' ? v.vh : null };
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
  pos = $state<DockPos | null>(readPos());
  /** 작업 차트 상자의 오른쪽 끝(화면 x, 가격축 포함) — 차트가 알린다(`CandleChart` `onplotright`). 상자가 기본 자리에서 이 밖에 선다. 차트 없음 = null. */
  chartRight = $state<number | null>(null);
  /** 차트마다 마지막으로 알린 오른쪽 끝 — 새 차트가 먼저 서고 옛 차트가 늦게 지워져도 남은 차트의 값이 지켜진다. */
  #plots = new Map<symbol, number>();

  /** 작업 차트가 오른쪽 끝을 알린다(null = 그 차트가 사라짐). */
  plotRight(owner: symbol, right: number | null): void {
    if (right === null) this.#plots.delete(owner);
    else this.#plots.set(owner, right);
    const next = this.#plots.size ? Math.max(...this.#plots.values()) : null;
    if (next !== this.chartRight) this.chartRight = next;
  }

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

  // ── 줄 기반 주문 창(정민님 10-19 확정) — '내 줄' 목록. 매수 탭 = 차수 · 진입 손절 · 무효 · 익절, 매도 탭 = 지금 팔기 · 익절 · 손절 ·
  // 무효. 매도 탭의 익절 · 손절 · 무효는 서버 줄(`base`)에서 시작하고, 바꾼 것만 보낸다(lineOrder.sellChanges). ──
  /** 열린 탭 — 보유가 있으면 매도, 없으면 매수로 연다(사람이 고르면 그대로). */
  tab = $state<'buy' | 'sell'>('buy');
  tabChosen = false;
  legs = $state<Line[]>([{ price: '', qty: '' }]);
  entryStops = $state<Line[]>([{ price: '', qty: '' }]);
  entryTps = $state<Line[]>([]);
  buyInval = $state<string | null>(null);
  sellNow = $state<Line>({ price: '', qty: '' });
  tps = $state<Line[]>([]);
  stops = $state<StopLine[]>([]);
  sellInval = $state<string | null>(null);
  /** 매도 탭이 시작한 서버 줄과 그 출처 열쇠(로트 · 판) — 열쇠가 바뀌면 줄을 다시 깐다. */
  base = $state.raw<{ key: string; tps: Line[]; stops: Line[]; inval: string | null } | null>(null);
  /**
   * 서버 줄이 바뀌어(로트 판이 움직임) 사람이 고치던 매도 탭 줄을 다시 깐 블록 — 그때 깐 줄의 모습(`rowsKey`). 그 블록을 다시 고치면 모습이
   * 달라져 표시가 사라진다(리드 10-19: '서버 줄 바뀜' 한 줄, 다음 고침에 지움).
   */
  relaid = $state.raw<{ tps: string | null; stops: string | null; inval: string | null }>({ tps: null, stops: null, inval: null });

  /** 탭을 고른다(사람). */
  pickTab(tab: 'buy' | 'sell'): void {
    this.tab = tab;
    this.tabChosen = true;
  }

  /** 서버 줄로 매도 탭을 깐다 — 같은 열쇠면 사람이 고친 줄을 두고, 새 열쇠면 바꾼다. */
  setBase(base: { key: string; tps: Line[]; stops: (Line & { floor?: string | null })[]; inval: string | null }): void {
    if (this.base?.key === base.key) return;
    const old = this.base;
    // 앞 서버 줄에서 사람이 고치던 블록 — 다시 깔면 그 고침이 사라지므로 표시한다(처음 깔 때 · 고치지 않은 블록은 표시 없음).
    const editedTps = old !== null && rowsKey(this.tps) !== rowsKey(old.tps);
    const editedStops = old !== null && rowsKey(this.stops) !== rowsKey(old.stops);
    const editedInval = old !== null && (this.sellInval ?? '') !== (old.inval ?? '');
    this.base = { key: base.key, tps: base.tps, stops: base.stops.map((l) => ({ price: l.price, qty: l.qty })), inval: base.inval };
    this.tps = base.tps.map((l) => ({ ...l }));
    // 바닥 = 서버가 준 줄의 바닥(T2 계약 `floor`), 없으면 지금 가격(올리기만).
    this.stops = base.stops.map((l) => ({ price: l.price, qty: l.qty, floor: l.floor ?? l.price }));
    this.sellInval = base.inval;
    this.relaid = {
      tps: editedTps ? rowsKey(this.tps) : null,
      stops: editedStops ? rowsKey(this.stops) : null,
      inval: editedInval ? (this.sellInval ?? '') : null,
    };
  }

  /** 다시 깐 뒤 아직 고치지 않은 블록인가 — '서버 줄 바뀜' 표시. */
  relaidShown(block: 'tps' | 'stops' | 'inval'): boolean {
    const at = this.relaid[block];
    if (at === null) return false;
    if (block === 'tps') return rowsKey(this.tps) === at;
    if (block === 'stops') return rowsKey(this.stops) === at;
    return (this.sellInval ?? '') === at;
  }

  /** 차트에 그릴 선 — 이 종목의 창이 열려 있을 때만, 열린 탭의 줄(D8 — 선을 끌면 그 줄의 가격, 줄을 고치면 선). */
  linesFor(market: string, symbol: string): OrderLine[] {
    if (!(this.open && this.market === market && this.symbol === symbol)) return [];
    const out: OrderLine[] = [];
    const push = (key: string, text: string, title: string, tone: OrderLine['tone']) => {
      const price = priceOf(text);
      if (price !== null) out.push({ key, price, title: `${title} ${text.trim()}`, tone });
    };
    const n = (lines: readonly unknown[], i: number) => (lines.length > 1 ? String(i + 1) : '');
    if (this.tab === 'buy') {
      this.legs.forEach((l, i) => push(`leg:${i}`, l.price, `${i + 1}차${l.qty ? ` ${l.qty}주` : ''}`, 'limit'));
      this.entryStops.forEach((l, i) => push(`estop:${i}`, l.price, `손절${n(this.entryStops, i)}`, 'stop'));
      this.entryTps.forEach((l, i) => push(`etp:${i}`, l.price, `익절${n(this.entryTps, i)}`, 'tp'));
      if (this.buyInval !== null) push('inval', this.buyInval, '무효(종가)', 'inval');
    } else {
      if ((qtyOf(this.sellNow.qty) ?? 0) > 0) push('sellnow', this.sellNow.price, `지금 팔기 ${this.sellNow.qty}주`, 'limit');
      this.tps.forEach((l, i) => push(`tp:${i}`, l.price, `익절${n(this.tps, i)} ${l.qty}주`, this.base?.tps[i] && priceOf(this.base.tps[i].price) === priceOf(l.price) ? 'tp-held' : 'tp-move'));
      this.stops.forEach((l, i) => push(`stop:${i}`, l.price, `손절${n(this.stops, i)} ${l.qty}주`, l.floor !== null && priceOf(l.floor) === priceOf(l.price) ? 'held' : 'raise'));
      if (this.sellInval !== null) push('inval', this.sellInval, '무효(종가)', 'inval');
    }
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
      // 줄 기반 창 — 1차 = 지금 가격, 진입 손절 = 러너 손절 자리(있으면), 매도 탭 줄은 서버 줄이 오면 깐다.
      this.tab = 'buy';
      this.tabChosen = false;
      this.legs = [{ price: prefill.price ?? '', qty: '' }];
      this.entryStops = [{ price: prefill.stop ?? '', qty: '' }];
      this.entryTps = [];
      this.buyInval = null;
      this.sellNow = { price: '', qty: '' };
      this.tps = [];
      this.stops = [];
      this.sellInval = null;
      this.base = null;
      this.relaid = { tps: null, stops: null, inval: null };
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
    // 줄 기반 창 — 매수 탭은 마지막 차수, 매도 탭은 지금 팔기의 가격으로.
    if (this.tab === 'buy') this.legs = this.legs.map((l, i) => (i === this.legs.length - 1 ? { ...l, price } : l));
    else this.sellNow = { ...this.sellNow, price };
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
    // 줄 기반 창의 줄(정민님 10-19) — 열쇠 `<묶음>:<번호>` 의 그 줄 가격. 보유 손절은 올리기만(바닥 아래면 바닥).
    const [group, at] = key.split(':');
    const i = Number(at);
    const set = (lines: Line[], j: number): Line[] => lines.map((l, k) => (k === j ? { ...l, price: text } : l));
    if (group === 'leg' && Number.isInteger(i)) return void (this.legs = set(this.legs, i));
    if (group === 'estop' && Number.isInteger(i)) return void (this.entryStops = set(this.entryStops, i));
    if (group === 'etp' && Number.isInteger(i)) return void (this.entryTps = set(this.entryTps, i));
    if (group === 'tp' && Number.isInteger(i)) return void (this.tps = set(this.tps, i));
    if (group === 'stop' && Number.isInteger(i)) return void (this.stops = this.stops.map((l, k) => (k === i ? raiseOnly(l, text) : l)));
    if (key === 'inval') {
      if (this.tab === 'buy') this.buyInval = text;
      else this.sellInval = text;
      return;
    }
    if (key === 'sellnow') return void (this.sellNow = { ...this.sellNow, price: text });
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

  place(x: number, y: number, vw: number | null = null, vh: number | null = null): void {
    this.pos = { x, y, vw, vh };
    try {
      localStorage.setItem(POS_KEY, JSON.stringify(this.pos));
    } catch {
      // 저장소가 막힌 창(사생활 보호 등) — 자리만 기억하지 못한다.
    }
  }
}

export const orderDraft = new OrderDraftStore();
