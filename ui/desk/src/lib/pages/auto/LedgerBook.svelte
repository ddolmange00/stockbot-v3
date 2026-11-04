<script lang="ts">
  /**
   * 주문 · 체결 기록 — plan/UI.md §16 `ui.runtime_account.v1` 그대로(주문 계좌의 러너 쪽 기록 · 브로커 원장 아님). 값을 만들지 않는다.
   * 정민님 10-23: "체결한 거 뜨지도 않고 · 예약매수는 포지션 눌렀을 때 뜨게" — 그래서
   * - 걸린 예약 · 대기 매수 · 미체결 주문은 여기서 뺐다(보유 · 주문 표의 줄을 누르면 뜨는 포지션 창이 그 로트의 걸린 주문을 보인다).
   * - 체결 = 집행 장부 체결 행. 체결 행이 없는 체결 주문(증권사 일별 주문 조회로만 체결을 확인한 주문)도 주문 행의 체결 수량으로 보인다.
   * - 집행 주문 = 시각 · 종목 · 매수/매도 · 목적(의도 id 의 목적 칸) · 수량/체결 · 가격 · 상태 표. 의도 id 원문은 툴팁으로만.
   * 정민님 10-27 "매도했으면 얼마 수익인지 아니면 손실인지 금액이랑 손익률 퍼센트": 매도 체결마다 서버의 실현손익 · 손익률(러너 로트
   * 원장, `fillPnl.ts`) — 행(PC 칸 · 폰 작은 줄)과 시트에. 원장이 정정한 체결은 원장의 체결가 · 수수료를 보이고 기록 원본은 시트 · 툴팁에.
   * 정민님 10-28 "매수 0 매도 0 이딴 게 체결기록에 왜 있노": 주문 = 체결한 주문만(서버 `orders`). 거부 · 체결 없는 취소는 행이 아니라
   * 서버의 상태별 수(`unexecuted_orders`) 한 줄로. 체결 수량을 모르는 주문은 0 이 아니라 '—'.
   * 정민님 11-03 "판매했는데 평단보다 위면 익절이지 지금은 본절도 손절로 뜬다 매도 내역에서. tp1근처면 익절 평단 근처면 본절": 매도 체결의
   * 큰 말 = 서버 결과(`outcome` — 익절 빨강 · 본절 무채색 · 손절 파랑, `fillPnl.outcomeOf`), 주문 목적(손절선 이탈 · 1차 익절선 · 트레일)은
   * 어떻게 팔았는지의 작은 말로 그 옆 · 아래에. 결과가 없는 매도(실현손익을 모름)는 손절로 메우지 않고 목적만. 매수는 목적 그대로.
   */
  import type { FillRow, RuntimeAccountData } from '../../data/runtime';
  import { requestRuntime } from '../../data/client.svelte';
  import { kstHm, kstStamp, marketDay } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';
  import { decimalText } from './view';
  import { NO_REASON, reasonText } from '../../blank';
  import { filledOrders, orderLine, ordersWithoutFillRows, unexecutedLine, type OrderLine } from './orderBook';
  import Sheet from '../../shell/Sheet.svelte';
  import FactList, { type Fact } from '../../widgets/FactList.svelte';
  import PhoneHead from '../../widgets/PhoneHead.svelte';
  import PhoneMore from '../../widgets/PhoneMore.svelte';
  import PhoneRow from '../../widgets/PhoneRow.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import { fact } from './phoneFact';
  import { dayHead, groupRuns, leadOf, priceSpan, qtySum, type LedgerGroup, type LedgerItem } from './ledgerPhone';
  import { fillPnl, groupPnl, NO_FILL_ROW_PNL, outcomeOf, pctText, pnlAmount, priceRestated, restatedLine, type OutcomeWord, type PnlCells, type PnlLine } from './fillPnl';

  let { d }: { d: RuntimeAccountData } = $props();

  const stampOf = (iso: string | null) => (iso && !Number.isNaN(Date.parse(iso)) ? kstStamp(iso, now.minute) : '—');
  /** 가격 글자 — 원화는 원 단위까지, 미장은 소수 둘째 자리까지(글자만 — 값은 서버 그대로). */
  function price(v: string | null): string {
    if (v === null) return '—';
    const n = Number(v);
    if (!Number.isFinite(n)) return decimalText(v);
    return d.market === 'KR' ? Math.round(n).toLocaleString('ko-KR') : n.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  }
  const purpose = (o: OrderLine) => (o.purpose ? say('orderPurpose', o.purpose, o.purpose) : '—');
  const num = (v: string | null | undefined): number | null => {
    if (v === null || v === undefined) return null;
    const n = Number(v);
    return Number.isFinite(n) ? n : null;
  };
  const orderTip = (o: OrderLine) => [o.brokerOrderId ? `증권사 주문번호 ${o.brokerOrderId}` : '증권사 주문번호 없음', o.intentId ? `러너 의도 ${o.intentId}` : null].filter(Boolean).join('\n');

  /** 실현손익 통화 = 계좌 행의 통화(시장으로 추정하지 않는다). */
  const currency = $derived(d.account?.currency ?? null);
  /** 오늘 실현 합계 한 줄 — 서버 계좌 손익 묶음 `pnl.realized_today` 그대로(행을 더하지 않는다). */
  const todayTotal = $derived.by((): { text: string; tone: 'up' | 'down' | null; tip: string | null } => {
    const tr = d.pnl?.realized_today ?? null;
    const label = `${tr?.label ?? '오늘 실현'} 합계`;
    if (tr === null || tr.amount === null) {
      const why = tr?.blank_reason ?? d.pnl_blank_reason;
      return { text: `${label} — ${why ? reasonText(why).split(' — ')[0] : NO_REASON}`, tone: null, tip: why ? reasonText(why) : null };
    }
    const n = Number(tr.amount);
    return {
      text: `${label} ${pnlAmount(tr.amount, d.pnl?.currency ?? currency)}${tr.sells !== null ? ` · 매도 ${tr.sells}건` : ''}`,
      tone: n > 0 ? 'up' : n < 0 ? 'down' : null,
      tip: tr.yardstick,
    };
  });
  const orders = $derived((d.orders ?? []).map(orderLine));
  const byId = $derived(new Map(orders.map((o) => [o.key, o])));
  const filled = $derived(d.orders ? filledOrders(d.orders) : []);
  const noFillRow = $derived(d.fills ? ordersWithoutFillRows(filled) : []);
  /** 체결 없이 끝난 주문 한 줄(서버 상태별 수) — 행으로 그리지 않는다. */
  const unexecuted = $derived(unexecutedLine(d.unexecuted_orders, (s) => say('orderState', s)));

  /** 체결 한 표 — 집행 장부 체결 행과 체결 행 없는 체결 주문을 시각 최근 순으로. */
  const fillLines = $derived.by(() => {
    const rows = (d.fills ?? []).map((f) => {
      const o = byId.get(f.order_id);
      const outcome: OutcomeWord | null = outcomeOf(f);
      return { key: f.fill_id, at: f.occurred_at, name: f.name ?? f.symbol ?? f.instrument_id, sym: f.symbol, side: f.side, purpose: o ? purpose(o) : '—', outcome, outcomeWhy: f.side === 'SELL' ? f.outcome_blank_reason : null, qty: decimalText(f.qty), qtyNum: num(f.qty), shares: `${decimalText(f.qty)}주`, price: price(f.price), priceNum: num(f.price), fee: price(f.fee), real: true, tip: o ? orderTip(o) : null, pnl: f as PnlCells | null, pnlLine: fillPnl(f, currency), restated: f.restated, badge: priceRestated(f.price, f.restated) };
    });
    for (const o of noFillRow) {
      // 체결 행 없이 증권사 일별 주문 조회로 체결 수량만 확인한 주문 — 가격 칸은 주문 가격(지정가 · 시장가), 수수료 칸은 비운다(사유는 줄 툴팁).
      rows.push({ key: `o:${o.key}`, at: o.at, name: o.name, sym: o.symbol, side: o.side ?? '', purpose: purpose(o), outcome: null, outcomeWhy: o.side === 'SELL' ? NO_FILL_ROW_PNL.tip : null, qty: `${decimalText(o.filled ?? '0')}${o.qty && o.filled !== o.qty ? ` (주문 ${decimalText(o.qty)})` : ''}`, qtyNum: num(o.filled ?? '0'), shares: `${decimalText(o.filled ?? '0')}주${o.qty && o.filled !== o.qty ? ` (주문 ${decimalText(o.qty)}주)` : ''}`, price: o.limit ? `지정 ${price(o.limit)}` : '시장가', priceNum: null, fee: '', real: false, tip: [orderTip(o), '체결가 · 수수료 기록 없음 — 증권사 주문 조회로 체결 수량만 확인'].join('\n'), pnl: null, pnlLine: o.side === 'SELL' ? NO_FILL_ROW_PNL : null, restated: null, badge: false });
    }
    return rows.sort((a, b) => (b.at ?? '').localeCompare(a.at ?? ''));
  });

  // ── 폰 시트: 한 건 = 시각 · 구분 · 목적 · 수량 · 가격 · 수수료(주문 = 체결 / 주문 · 상태), 묶음 = 건마다 한 줄.
  //    증권사 주문번호 · 의도 id 는 시트에서도 툴팁에만.
  const sideWord = (side: string | null) => (side ? say('side', side) : '구분 없음');
  const filledText = (o: OrderLine) => `${o.filled ? decimalText(o.filled) : '—'} / ${o.qty ? `${decimalText(o.qty)}주` : '—'}`;
  const orderPrice = (o: OrderLine) => (o.limit ? price(o.limit) : o.kind === 'MARKET' ? '시장가' : null);

  // ── 폰 묶음(10-27 폰 시안, 정민님 "저런느낌좋아"): 날짜 머리 + 이어지는 같은 종목 · 매수/매도 · 목적을 한 줄로(ledgerPhone.ts),
  //    오른쪽 = "매수 245주"(매수 빨강 · 매도 파랑), 작은 줄 = 가격(같으면 하나 · 다르면 범위). 첫 화면은 앞 몇 줄 + [더 보기].
  const FILL_FIRST = 8;
  const ORDER_FIRST = 5;
  let fillAll = $state(false);
  let orderAll = $state(false);
  // 날짜 = 그 시장의 현지 날짜(미장 = 뉴욕 — 서버가 하루 실현손익을 묶는 날짜와 같아 한 세션이 둘로 쪼개지지 않는다, 10-29).
  const today = $derived(marketDay(d.market, now.minute));
  const dayOf = (iso: string) => marketDay(d.market, Date.parse(iso));
  /** 날짜별 실현손익(서버 `ui.runtime_pnl.v1` 판매수익 일 합계 그대로) — 그날 판 것이 없으면 키가 없다. */
  let dayRealized = $state.raw<Map<string, string>>(new Map());
  const pnlTrigger = $derived(`${d.market}|${d.pnl?.realized_today?.amount ?? ''}|${d.pnl?.realized_today?.sells ?? ''}`);
  let pnlSeq = 0;
  $effect(() => {
    void pnlTrigger;
    const mine = ++pnlSeq;
    // 이 기록은 모의 계좌의 것(PaperTab) — 판매수익도 모의 계좌의 값.
    void requestRuntime({ kind: 'pnl', market: d.market, account: 'paper' }).then((outcome) => {
      if (mine !== pnlSeq || outcome.kind === 'error' || outcome.env.schema !== 'ui.runtime_pnl.v1') return;
      const days = outcome.env.data.sales?.days ?? [];
      dayRealized = new Map(days.filter((x) => x.realized !== null).map((x) => [x.session, x.realized as string]));
    });
  });
  const fillGroups = $derived(
    groupRuns(
      fillLines.map((r): LedgerItem => ({ key: r.key, at: r.at, name: r.name, symbol: r.sym, side: r.side || null, purpose: r.purpose, outcome: r.outcome, qty: r.qtyNum, price: r.price, priceNum: r.real ? r.priceNum : null, real: r.real, pnl: r.pnl, restated: r.badge, feeRestated: r.restated !== null && !r.badge })),
      dayOf,
    ),
  );
  const orderGroups = $derived(
    groupRuns(
      orders.map((o): LedgerItem => ({ key: o.key, at: o.at, name: o.name, symbol: o.symbol, side: o.side, purpose: purpose(o), qty: num(o.filled), ordered: num(o.qty), price: orderPrice(o) ?? '가격 기록 없음', priceNum: null, real: false, state: o.state })),
      dayOf,
    ),
  );
  const shownFills = $derived(fillAll ? fillGroups : fillGroups.slice(0, FILL_FIRST));
  const shownOrders = $derived(orderAll ? orderGroups : orderGroups.slice(0, ORDER_FIRST));
  /**
   * PC 표도 폰과 같은 앞 묶음(FILL_FIRST)의 체결만 — 표는 체결 한 건이 한 줄이라 그 묶음들에 든 건을 보인다(같은 [더 보기] 상태).
   * 체결 115건이 표를 6,000px 넘게 늘여 아래 구획(AI 관문 결과)을 밀던 결함(11-01 화면 검수). 묶음은 fillLines 순서 그대로라 앞쪽 건이 이어진다.
   */
  const shownFillKeys = $derived(new Set(shownFills.flatMap((g) => g.items.map((it) => it.key))));
  const pcFills = $derived(fillAll ? fillLines : fillLines.filter((r) => shownFillKeys.has(r.key)));
  /** PC 주문 표도 같은 길 — 폰의 앞 주문 묶음(ORDER_FIRST)에 든 주문만, 나머지는 [더 보기]. */
  const shownOrderKeys = $derived(new Set(shownOrders.flatMap((g) => g.items.map((it) => it.key))));
  const pcOrders = $derived(orderAll ? orders : orders.filter((o) => shownOrderKeys.has(o.key)));
  const hm = (iso: string | null) => (iso ? kstHm(iso, now.minute).slice(-5) : '시각 없음');
  const sideTone = (side: string | null): 'up' | 'down' | null => (side === 'BUY' ? 'up' : side === 'SELL' ? 'down' : null);
  const shareCount = (n: number | null, g: LedgerGroup) => (n !== null ? `${n.toLocaleString('ko-KR')}주` : `${g.items.length}건`);
  /** 묶음의 시각 · 목적 · 횟수 한 줄(시각은 가장 이른 – 가장 늦은, 날짜는 머리에). */
  function groupLine(g: LedgerGroup): string {
    const first = g.items.at(-1)?.at ?? null;
    const last = g.items[0]?.at ?? null;
    const span = g.items.length > 1 && hm(first) !== hm(last) ? `${hm(first)}–${hm(last)}` : hm(last);
    return [span, g.purpose !== '—' ? g.purpose : null, g.items.length > 1 ? `${g.items.length}회` : null].filter(Boolean).join(' · ');
  }
  /** 체결 묶음 오른쪽 값 — 매도는 결과가 큰 말("본절 245주"), 결과가 없으면(매수 · 실현손익을 모르는 매도) "매수 · 매도 N주". */
  const fillValue = (g: LedgerGroup) => `${g.outcome ? g.outcome.word : sideWord(g.side)} ${shareCount(qtySum(g), g)}`;
  /** 그 값의 색 — 결과면 결과 색(익절 빨강 · 본절 무채색 · 손절 파랑), 아니면 매수 빨강 · 매도 파랑. */
  const fillTone = (g: LedgerGroup) => (g.outcome ? g.outcome.tone : sideTone(g.side));
  /** 시트의 결과 한 줄(매도만) — 결과가 없으면 서버 사유(손절로 메우지 않는다). */
  const outcomeFact = (side: string | null, o: OutcomeWord | null, why: string | null): Fact[] =>
    side === 'SELL' ? [fact('결과', o?.word ?? null, why ?? '결과 기록 없음', o?.tip ?? null, o?.tone ?? null)] : [];
  /** 매도 묶음의 실현손익 줄 — 매수 · 칸 없는 묶음은 null. 체결 행 없는 체결 주문 묶음은 그 말. */
  function fillGroupPnl(g: LedgerGroup): PnlLine | null {
    if (g.side !== 'SELL') return null;
    if (!g.real) return NO_FILL_ROW_PNL;
    const cells = g.items.map((it) => it.pnl ?? null);
    return cells.every((c): c is PnlCells => c !== null) ? groupPnl(cells, currency) : null;
  }
  /** 매도 묶음은 작은 줄이 손익이라 가격을 회색 줄 끝으로 옮긴다(정정된 체결이 있으면 그 말도). */
  function fillLine(g: LedgerGroup, pl: PnlLine | null): string {
    const fixed = g.items.some((it) => it.restated) ? ' · 정정됨' : '';
    return pl ? `${groupLine(g)} · ${priceSpan(g, priceFmt)}${fixed}` : `${groupLine(g)}${fixed}`;
  }
  /** 시트의 실현손익 · 손익률 두 줄(매도만) — 값이 없으면 서버 사유. */
  function pnlFacts(pl: PnlLine | null, cells: PnlCells | null): Fact[] {
    if (pl === null) return [];
    const amount = cells?.realized != null ? pnlAmount(cells.realized, currency) : null;
    const pct = cells?.realized_pct != null ? pctText(cells.realized_pct, 2) : null;
    const why = cells?.realized_blank_reason ?? pl.tip ?? pl.why;
    return [fact('실현손익', amount, why, null, pl.tone), fact('손익률', pct, cells?.realized_pct_blank_reason ?? why, null, pl.tone)];
  }
  function orderValue(g: LedgerGroup): string {
    const f = qtySum(g);
    const o = qtySum(g, (it) => it.ordered);
    return `${sideWord(g.side)} ${f !== null ? f.toLocaleString('ko-KR') : '—'} / ${o !== null ? `${o.toLocaleString('ko-KR')}주` : '—'}`;
  }
  function orderNote(g: LedgerGroup): string {
    const states = [...new Set(g.items.map((it) => it.state ?? null))];
    if (states.length > 1) return '상태 여러 가지';
    return states[0] ? say('orderState', states[0]) : '상태 기록 없음';
  }
  const priceFmt = (n: number) => price(String(n));
  /** 앞 묶음과 날짜가 바뀌는 자리에만 날짜 머리. */
  const newDay = (list: LedgerGroup[], i: number) => i === 0 || list[i - 1].day !== list[i].day;

  let sel = $state<{ kind: 'fill' | 'order' | 'fillGroup' | 'orderGroup'; key: string } | null>(null);
  let selOpen = $state(false);
  function openRow(kind: 'fill' | 'order' | 'fillGroup' | 'orderGroup', key: string) {
    sel = { kind, key };
    selOpen = true;
  }
  /** 묶음을 누르면 — 한 건이면 그 건의 시트, 여러 건이면 건마다 한 줄(시각 | 수량 · 가격). */
  function openGroup(kind: 'fill' | 'order', g: LedgerGroup) {
    if (g.items.length === 1) openRow(kind, g.items[0].key);
    else openRow(kind === 'fill' ? 'fillGroup' : 'orderGroup', g.key);
  }
  const sheet = $derived.by((): { title: string; value: string; facts: Fact[] } | null => {
    if (sel === null) return null;
    if (sel.kind === 'fillGroup' || sel.kind === 'orderGroup') {
      const isFill = sel.kind === 'fillGroup';
      const key = sel.key;
      const g = (isFill ? fillGroups : orderGroups).find((x) => x.key === key);
      if (!g) return null;
      const gp = isFill ? fillGroupPnl(g) : null;
      return {
        title: g.name,
        value: isFill ? fillValue(g) : orderValue(g),
        facts: [
          fact('구분', sideWord(g.side)),
          ...(isFill ? outcomeFact(g.side, g.outcome, g.real ? (g.items[0]?.pnl?.realized_blank_reason ?? null) : NO_FILL_ROW_PNL.tip) : []),
          fact('목적', g.purpose !== '—' ? g.purpose : null, '목적 기록 없음'),
          ...(gp === null ? [] : [fact('실현손익 합계', gp.text, gp.tip ?? gp.why, null, gp.tone)]),
          ...g.items.map((it) => {
            const ipl = isFill && it.pnl ? fillPnl(it.pnl, currency) : null;
            return fact(
              it.at ? stampOf(it.at) : '시각 없음',
              isFill
                ? `${it.qty !== null ? `${it.qty.toLocaleString('ko-KR')}주` : '수량 없음'} · ${it.price}${ipl ? ` · ${ipl.text ?? ipl.why}` : ''}${it.restated ? ' · 정정됨' : it.feeRestated ? ' · 수수료 정정' : ''}`
                : `${it.qty !== null ? it.qty.toLocaleString('ko-KR') : '—'} / ${it.ordered != null ? `${it.ordered.toLocaleString('ko-KR')}주` : '—'} · ${it.state ? say('orderState', it.state) : '상태 없음'}`,
              null,
              isFill && !it.real ? '체결가 기록 없음 — 주문 가격' : (ipl?.tip ?? null),
            );
          }),
        ],
      };
    }
    if (sel.kind === 'fill') {
      const key = sel.key;
      const r = fillLines.find((x) => x.key === key);
      if (!r) return null;
      return {
        title: r.name,
        value: r.price,
        facts: [
          fact('시각', r.at ? stampOf(r.at) : null, '시각 없음', r.tip),
          fact('구분', sideWord(r.side)),
          ...outcomeFact(r.side, r.outcome, r.outcomeWhy),
          fact('목적', r.purpose !== '—' ? r.purpose : null, '목적 기록 없음'),
          fact('수량', r.shares),
          r.real ? fact('체결가', r.price) : fact('주문 가격', r.price, null, '체결가 기록 없음 — 증권사 주문 조회로 체결 수량만 확인'),
          fact('수수료', r.fee || null, '체결가 · 수수료 기록 없음(증권사 주문 조회로 체결 수량만 확인)'),
          ...pnlFacts(r.pnlLine, r.pnl),
          ...(r.restated ? [restatedFact(r.restated)] : []),
        ],
      };
    }
    const o = byId.get(sel.key);
    if (!o) return null;
    return {
      title: o.name,
      value: filledText(o),
      facts: [
        fact('시각', o.at ? stampOf(o.at) : null, '시각 없음', orderTip(o)),
        fact('구분', sideWord(o.side)),
        fact('목적', o.purpose ? purpose(o) : null, '목적 기록 없음'),
        fact('체결 / 주문', filledText(o)),
        fact('가격', orderPrice(o), '가격 기록 없음'),
        fact('상태', o.state ? say('orderState', o.state) : null, '상태 기록 없음'),
      ],
    };
  });

  /** 정정된 체결의 한 줄 — 기록 원본(집행 장부)과 정정 말, 근거 원문 · 정정 시각은 툴팁. */
  function restatedFact(rs: NonNullable<FillRow['restated']>): Fact {
    const line = restatedLine(rs, price, price, stampOf);
    return fact('정정됨', line.value, null, line.hint);
  }
  /** PC 표 체결가 칸의 정정 툴팁. */
  function restatedTip(rs: NonNullable<FillRow['restated']>): string {
    const line = restatedLine(rs, price, price, stampOf);
    return `${line.value}\n${line.hint}`;
  }

  const allAbsent = $derived(d.fills === null && d.orders === null);
  const absentReason = $derived([...new Set([d.book_blank_reason, d.execution_blank_reason].filter((r): r is string => !!r))].join(' · ') || NO_REASON);
</script>

<div class="book">
  {#if allAbsent}
    <p class="blank" use:tip={absentReason}>체결 · 주문 기록을 읽지 못함</p>
  {:else}
    {#if viewport.narrow}
      <PhoneHead title="체결" aside="{(d.fills?.length ?? 0) + noFillRow.length}건" />
    {:else}
      <h3>체결 <span class="cnt tnum">{(d.fills?.length ?? 0) + noFillRow.length}건</span></h3>
    {/if}
    <!-- 오늘 실현 합계(10-28) — 서버 계좌 손익 묶음의 값(미지정 체결 · 수수료 정정 포함, 아래 행의 화면 합이 아님). -->
    <p class="total tnum" class:up={todayTotal.tone === 'up'} class:down={todayTotal.tone === 'down'} use:tip={todayTotal.tip}>{todayTotal.text}</p>
    {#if d.fills === null}
      <p class="blank" use:tip={reasonText(d.execution_blank_reason)}>체결 기록을 읽지 못함</p>
    {:else if d.fills.length === 0 && noFillRow.length === 0}
      <p class="blank">체결 없음</p>
    {:else if viewport.narrow}
      {#if fillGroups.some((g) => !g.real)}<p class="pnote">체결가 기록이 없는 건은 주문 가격으로 표시</p>{/if}
      <ul class="plist" aria-label="체결">
        {#each shownFills as g, i (g.key)}
          {@const pl = fillGroupPnl(g)}
          {#if newDay(shownFills, i)}
            <!-- 날짜 머리 오른쪽 = 그날 실현손익(정민님 10-29 "날짜별로 옆에 그날 얼마 손익났는지") — 서버 판매수익 일 합계 그대로. -->
            {@const dr = dayRealized.get(g.day) ?? null}
            <li class="dhead">
              <span class="dh-t">{dayHead(g.day, today)}</span>
              {#if dr}<span class="dh-v tnum" class:up={Number(dr) > 0} class:down={Number(dr) < 0}>실현 {pnlAmount(dr, currency)}</span>{/if}
            </li>
          {/if}
          <li>
            <PhoneRow
              title={g.name}
              lead={leadOf(g.name, g.symbol)}
              line={fillLine(g, pl)}
              value={fillValue(g)}
              valueTone={fillTone(g)}
              note={pl ? (pl.text ?? pl.why) : priceSpan(g, priceFmt)}
              noteTone={pl?.tone ?? null}
              label="{g.name} 체결 자세히"
              onopen={() => openGroup('fill', g)}
            />
          </li>
        {/each}
      </ul>
      {#if fillGroups.length > FILL_FIRST}
        <PhoneMore text={fillAll ? '앞 묶음만 보기' : `${fillGroups.length - FILL_FIRST}묶음 더 보기`} onclick={() => (fillAll = !fillAll)} />
      {/if}
    {:else}
      <div class="tbl-wrap">
        <table class="tbl m-stack">
          <thead><tr><th>시각</th><th>종목</th><th>구분</th><th>결과 · 목적</th><th class="num">수량</th><th class="num">체결가</th><th class="num">수수료</th><th class="num">실현손익</th></tr></thead>
          <tbody>
            {#each pcFills as r (r.key)}
              <tr use:tip={r.tip}>
                <td class="tnum">{stampOf(r.at)}</td>
                <td class="m-lead">{r.name}</td>
                <td class="side-{r.side}"><Term domain="side" code={r.side} /></td>
                <!-- 매도 = 결과(익절 · 본절 · 손절, 서버 outcome)가 큰 말 · 목적(어떻게 팔았는지)은 작은 말(11-03). 결과가 없으면 목적만. -->
                <td data-l="결과 · 목적">{#if r.outcome}<span class="oc" class:up={r.outcome.tone === 'up'} class:down={r.outcome.tone === 'down'} use:tip={r.outcome.tip}>{r.outcome.word}</span>{#if r.purpose !== '—'}<span class="mech">{r.purpose}</span>{/if}{:else}{r.purpose}{/if}</td>
                <td class="num tnum" data-l="수량">{r.qty}</td>
                <td class="num tnum" class:dim={!r.real} data-l="체결가">{r.price}{#if r.restated && r.badge}<span class="fix" use:tip={restatedTip(r.restated)}>정정됨</span>{/if}</td>
                {#if r.fee}<td class="num tnum" data-l="수수료" use:tip={r.restated && !r.badge ? restatedTip(r.restated) : null}>{r.fee}</td>{:else}<td class="num"></td>{/if}
                {#if r.pnlLine?.text}
                  <td class="num tnum" class:up={r.pnlLine.tone === 'up'} class:down={r.pnlLine.tone === 'down'} use:tip={r.pnlLine.tip} data-l="실현손익">{r.pnlLine.text}</td>
                {:else if r.pnlLine}
                  <td class="num dim" use:tip={r.pnlLine.tip} data-l="실현손익">{r.pnlLine.why}</td>
                {:else}<td class="num"></td>{/if}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if fillGroups.length > FILL_FIRST}
        <button type="button" class="more" aria-expanded={fillAll} onclick={() => (fillAll = !fillAll)}>
          {fillAll ? '앞 체결만 보기' : `체결 ${(fillLines.length - pcFills.length).toLocaleString('ko-KR')}건 더 보기`}
        </button>
      {/if}
    {/if}

    {#if viewport.narrow}
      <PhoneHead title="주문" aside="{orders.length}건 · 체결 / 주문 수량" />
    {:else}
      <h3>주문 <span class="cnt tnum">{orders.length}건</span></h3>
    {/if}
    {#if unexecuted}<p class="idle tnum" use:tip={unexecuted.lastAt ? `마지막 ${stampOf(unexecuted.lastAt)}` : null}>{unexecuted.text}</p>{/if}
    {#if d.orders === null}
      <p class="blank" use:tip={reasonText(d.execution_blank_reason)}>주문 기록을 읽지 못함</p>
    {:else if orders.length === 0}
      <p class="blank">주문 없음</p>
    {:else if viewport.narrow}
      <ul class="plist" aria-label="주문">
        {#each shownOrders as g, i (g.key)}
          {#if newDay(shownOrders, i)}<li><PhoneHead level="group" title={dayHead(g.day, today)} /></li>{/if}
          <li>
            <PhoneRow
              title={g.name}
              lead={leadOf(g.name, g.symbol)}
              line={groupLine(g)}
              value={orderValue(g)}
              valueTone={sideTone(g.side)}
              note={orderNote(g)}
              label="{g.name} 주문 자세히"
              onopen={() => openGroup('order', g)}
            />
          </li>
        {/each}
      </ul>
      {#if orderGroups.length > ORDER_FIRST}
        <PhoneMore text={orderAll ? '앞 묶음만 보기' : `${orderGroups.length - ORDER_FIRST}묶음 더 보기`} onclick={() => (orderAll = !orderAll)} />
      {/if}
    {:else}
      <div class="tbl-wrap">
        <table class="tbl m-stack">
          <thead><tr><th>시각</th><th>종목</th><th>구분</th><th>목적</th><th class="num">체결 / 주문</th><th class="num">가격</th><th>상태</th></tr></thead>
          <tbody>
            {#each pcOrders as o (o.key)}
              <tr class:off={o.state === 'REJECTED' || o.state === 'CANCELLED'} use:tip={orderTip(o)}>
                <td class="tnum">{stampOf(o.at)}</td>
                <td class="m-lead">{o.name}</td>
                <td class="side-{o.side}"><Term domain="side" code={o.side} /></td>
                <td>{purpose(o)}</td>
                <td class="num tnum" data-l="체결 / 주문">{filledText(o)}</td>
                <td class="num tnum" data-l="가격">{o.limit ? price(o.limit) : o.kind === 'MARKET' ? '시장가' : '—'}</td>
                <td data-l="상태"><Term domain="orderState" code={o.state} /></td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if orderGroups.length > ORDER_FIRST}
        <button type="button" class="more" aria-expanded={orderAll} onclick={() => (orderAll = !orderAll)}>
          {orderAll ? '앞 주문만 보기' : `주문 ${(orders.length - pcOrders.length).toLocaleString('ko-KR')}건 더 보기`}
        </button>
      {/if}
    {/if}
  {/if}
  {#if viewport.narrow}
    <Sheet open={selOpen && sheet !== null} onclose={() => (selOpen = false)} label="{sheet?.title ?? '기록'} 자세히">
      {#snippet head()}
        {#if sheet}
          <div class="sh-head">
            <span class="sh-t">{sheet.title}</span>
            <span class="sh-v tnum">{sheet.value}</span>
          </div>
        {/if}
      {/snippet}
      {#if sheet}
        <div class="psheet">
          <FactList label="{sheet.title} 자세히" facts={sheet.facts} />
        </div>
      {/if}
    </Sheet>
  {/if}
</div>

<style>
  .book {
    display: grid;
    min-width: 0;
  }

  h3 {
    margin: 20px 0 8px;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
  }

  h3:first-child {
    margin-top: 0;
  }

  .cnt {
    margin-left: 6px;
    font-weight: 400;
    color: var(--ink3);
  }

  .blank {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .idle {
    margin: 0 0 6px;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .total {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .total.up {
    color: var(--up);
  }

  .total.down {
    color: var(--down);
  }

  /* 날짜 머리(폰) — 왼쪽 날짜, 오른쪽 그날 실현손익(10-29). */
  .dhead {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 0 2px;
  }

  .dh-t {
    font-size: 13px;
    font-weight: 600;
    color: var(--ink2);
  }

  .dh-v {
    font-size: var(--fs-14, 14px);
    font-weight: 600;
  }

  .dh-v.up {
    color: var(--up);
  }

  .dh-v.down {
    color: var(--down);
  }

  .tbl-wrap {
    overflow-x: auto;
  }

  /* PC 표 아래 [더 보기] — 상자 없는 글자 단추(전략 탭의 옛 판 단추와 같은 모양). */
  .more {
    justify-self: start;
    padding: 8px 0;
    border: 0;
    background: none;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink3);
    cursor: pointer;
  }

  .more:hover {
    color: var(--ink);
  }

  .tbl {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-14);
  }

  .tbl th {
    padding: 0 8px 8px 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
    white-space: nowrap;
  }

  .tbl td {
    padding: 8px 8px 8px 0;
    border-top: 1px solid var(--line);
    vertical-align: top;
    overflow-wrap: anywhere;
  }

  .tbl .num {
    text-align: right;
    white-space: nowrap;
  }

  .tbl tr.off td {
    color: var(--ink3);
  }

  .side-BUY {
    color: var(--up);
  }

  .side-SELL {
    color: var(--down);
  }

  .dim,
  .sub {
    color: var(--ink3);
  }

  /* 실현손익 — 한국 관례(이익 빨강 · 손실 파랑). */
  .tbl td.up {
    color: var(--up);
  }

  .tbl td.down {
    color: var(--down);
  }

  .fix {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* 매도 결과(11-03) — 큰 말 익절 빨강 · 본절 무채색 · 손절 파랑, 옆 작은 회색 = 목적(어떻게 팔았는지). */
  .oc {
    font-weight: 600;
    color: var(--ink);
  }

  .oc.up {
    color: var(--up);
  }

  .oc.down {
    color: var(--down);
  }

  .mech {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* 폰(10-27 폰 시안) — 날짜 머리 + 이어지는 같은 체결 · 주문을 한 줄(PhoneRow) + [더 보기] + 시트. */
  @media (max-width: 760px) {
    .pnote {
      margin: 0 0 2px;
      font-size: 12px;
      color: var(--ink3);
    }

    .plist {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      min-width: 0;
      margin: 0;
      padding: 0;
      list-style: none;
    }

    .sh-head {
      display: flex;
      align-items: baseline;
      gap: 8px;
      width: 100%;
      min-width: 0;
    }

    .sh-t {
      min-width: 0;
      font-size: 19px;
      font-weight: 600;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .sh-v {
      margin-left: auto;
      font-size: 19px;
      font-weight: 600;
      white-space: nowrap;
    }

    .psheet {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 4px;
      padding: 0 16px 20px;
    }
  }
</style>
