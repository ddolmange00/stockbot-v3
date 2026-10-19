<script lang="ts">
  /**
   * 호가(종목분석 머리 오른쪽, 2026-10-07 대표님 "웹소켓 실시간 호가") — 보는 종목의 수집기 값(`/ws/v1` live.quote) 그대로.
   * 국장은 거래소 10단계 사다리(위 = 매도 10→1, 아래 = 매수 1→10)와 거래소가 밝힌 총잔량, 미장·옛 서버는 최우선 1단계만.
   * 잔량 막대 = 보이는 단계 잔량 중 가장 큰 값 = 칸 폭(같은 화면 안 비교용 그림, 판정 아님). 총잔량 막대 = 두 총잔량의 몫을
   * 그대로 나눈 그림. 값이 바뀐 줄은 잠깐 밝아진다(가격 플래시 토큰). 빈 칸은 비워 둔다(0 으로 그리지 않음).
   * 실시간 자리를 못 받으면(데스크 요청은 러너 후보·보유 다음 순위) 수집기가 밝힌 상태를 그대로 쓴다.
   * 사다리가 없을 때(2026-10-14 개편, 명세 문제 17 — 장 전 "호가 대기"는 결함이 아니라 세션): 서버 세션 판정(`ui.market_session.v1`,
   * 상단 바와 같은 원천)으로 "장 닫힘 · 다음 개장 시각"과 마지막 체결가를 보인다. 시계·시간표로 세션을 추정하지 않는다.
   */
  import { NO_REASON } from '../../blank';
  import { desk } from '../../data/client.svelte';
  import type { BookLevel, LiveMessage } from '../../data/live';
  import { sessionRow } from '../../data/marketSession';
  import { kstHm, kstStamp, sessionLabel } from '../../format';
  import { now } from '../../now.svelte';
  import RollText from '../../widgets/RollText.svelte';
  import { priceText } from './view';
  import { orderDraft } from './orderDraft.svelte';
  import { trimDecimal } from './orderPreview';

  let {
    live,
    market,
    depth = 5,
  }: {
    live: LiveMessage | null;
    /** 보는 종목의 시장 — 실시간 값이 아직 없어도 세션 줄을 그린다. */
    market: 'KR' | 'US';
    /** 보일 단계 수(정민님 10-19 — 5단, 펼치면 10단). 서버가 준 단계보다 많으면 준 만큼. */
    depth?: number;
  } = $props();

  /** 서버 세션 판정의 이 시장 줄 — 장이 닫혔으면 다음 전환 시각. 판정 불가면 null(추정하지 않음). */
  const closed = $derived.by(() => {
    const d = desk.marketSession.env?.data ?? null;
    const row = d ? sessionRow(d, market) : null;
    if (!row || row.status !== 'READY' || row.state !== 'CLOSED') return null;
    const holiday = row.day !== null && row.day !== 'TRADING_DAY';
    return {
      label: holiday ? '휴장' : '장 닫힘',
      next: row.next ? `다음 ${sessionLabel(market, row.next.state, false)} ${kstHm(row.next.at, now.ms)}` : null,
    };
  });

  const q = $derived(live?.quote ?? null);
  /** 이 종목의 주문 창이 열려 있으면 호가 가격을 누르면 그 가격이 지정가로(키움 4989, DESK-1018 §1.1) — 창이 닫혀 있으면 글자 그대로. */
  const pick = $derived(live !== null && orderDraft.open && orderDraft.market === market && orderDraft.symbol === live.symbol);
  function choose(price: string | null): void {
    if (live && price) orderDraft.pickPrice(market, live.symbol, trimDecimal(price));
  }
  const w = $derived(live?.watch ?? null);
  const TIER: Record<string, string> = { WS: '실시간 소켓', REST: 'REST 갱신 5초', NONE: '실시간 자리 없음' };
  const qty = new Intl.NumberFormat('ko-KR');
  const sizeText = (v: number | null) => (v === null ? '' : qty.format(v));

  /** 사다리 — 서버가 levels 를 주면 그것, 아니면 최우선 1단계. */
  const ladder = $derived<BookLevel[]>(
    q ? (q.levels.length ? q.levels : [{ bid: q.bid, bid_size: q.bid_size, ask: q.ask, ask_size: q.ask_size }]) : [],
  );
  const view = $derived(ladder.slice(0, Math.max(1, depth)));
  const shown = $derived(view.length);
  const asks = $derived(view.map((l, i) => ({ n: i + 1, price: l.ask, size: l.ask_size })).filter((r) => r.price !== null).reverse());
  const bids = $derived(view.map((l, i) => ({ n: i + 1, price: l.bid, size: l.bid_size })).filter((r) => r.price !== null));
  const max = $derived(Math.max(1, ...view.flatMap((l) => [l.bid_size ?? 0, l.ask_size ?? 0])));
  /** 가격 색 = 서버 전일 종가 대비(증권사 호가창과 같은 읽기) — 전일 종가가 없으면 잉크. */
  const prevClose = $derived(q?.prev_close !== null && q?.prev_close !== undefined ? Number(q.prev_close) : null);
  function tone(price: string | null): string {
    const p = Number(price);
    if (price === null || prevClose === null || !Number.isFinite(p) || !Number.isFinite(prevClose)) return '';
    return p > prevClose ? 'up' : p < prevClose ? 'down' : '';
  }
  /** 지금 체결가와 같은 호가 줄(테두리 표지). */
  const isNow = (price: string | null) => price !== null && q?.price !== null && q?.price !== undefined && Number(price) === Number(q.price);
  const totals = $derived(q && q.total_bid_size !== null && q.total_ask_size !== null ? { bid: q.total_bid_size, ask: q.total_ask_size } : null);

  // 바뀐 줄 플래시 — 이전 값과 다를 때만(첫 값·같은 값은 그대로). 키 = 쪽:단계.
  let flash = $state<Set<string>>(new Set());
  let prev = new Map<string, string>();
  $effect(() => {
    const next = new Map<string, string>();
    ladder.forEach((l, i) => {
      next.set(`a${i}`, `${l.ask}|${l.ask_size}`);
      next.set(`b${i}`, `${l.bid}|${l.bid_size}`);
    });
    const changed = new Set([...next].filter(([k, v]) => prev.has(k) && prev.get(k) !== v).map(([k]) => k));
    prev = next;
    if (!changed.size) return;
    flash = changed;
    const t = setTimeout(() => (flash = new Set()), 600);
    return () => clearTimeout(t);
  });
</script>

<div class="ob">
  {#if q && (asks.length || bids.length)}
    <div class="ladder" role="table" aria-label="호가 {shown}단계">
      {#each asks as r (`a${r.n}`)}
        {@const pct = ((r.size ?? 0) / max) * 100}
        <div class="row ask" class:flash={flash.has(`a${r.n - 1}`)} role="row" aria-label="매도 {r.n}">
          <span class="sz tnum" role="cell" style:--w="{pct}%">{sizeText(r.size)}</span>
          <span class="px tnum {tone(r.price)}" class:cur={isNow(r.price)} role="cell">{@render priceCell(r.price, r.n === 1)}</span>
          <span role="cell"></span>
        </div>
      {/each}
      {#each bids as r (`b${r.n}`)}
        {@const pct = ((r.size ?? 0) / max) * 100}
        <div class="row bid" class:flash={flash.has(`b${r.n - 1}`)} role="row" aria-label="매수 {r.n}">
          <span role="cell"></span>
          <span class="px tnum {tone(r.price)}" class:cur={isNow(r.price)} role="cell">{@render priceCell(r.price, r.n === 1)}</span>
          <span class="sz tnum" role="cell" style:--w="{pct}%">{sizeText(r.size)}</span>
        </div>
      {/each}
      {#if totals}
        <div class="row tot" role="row">
          <span class="tnum down" role="cell">{qty.format(totals.ask)}</span>
          <span class="tl" role="cell">총잔량</span>
          <span class="tnum up" role="cell">{qty.format(totals.bid)}</span>
        </div>
      {/if}
    </div>
    {#if ladder.length === 1}
      <p class="meta">{market === 'US' ? '미장 호가 원천 = 최우선 1단' : '최우선 1단(사다리 미수신)'}</p>
    {/if}
  {:else if closed && w?.state !== 'FAILING'}
    <p class="closed"><b>{closed.label}</b>{#if closed.next}<span> · {closed.next}</span>{/if}</p>
    {#if q?.price}
      <p class="last tnum"><span class="lbl">마지막 체결</span> <b>{priceText(q.price)}</b>{#if q.price_received_at}<span class="meta"> · 수신 {kstStamp(q.price_received_at, now.ms)}</span>{/if}</p>
    {/if}
  {:else}
    <p class="meta">{w?.state === 'FAILING' ? `수집 실패 — ${w.detail ?? NO_REASON}` : (live?.watch_blank_reason ?? (w ? `${TIER[w.tier] ?? w.tier} — 호가 대기` : '실시간 대기'))}</p>
  {/if}
</div>

{#snippet priceCell(price: string | null, roll: boolean)}
  {#if pick}<button type="button" class="pick" aria-label="지정가를 {priceText(price)}로" onclick={() => choose(price)}
      >{#if roll}<RollText text={priceText(price)} />{:else}{priceText(price)}{/if}</button
    >{:else if roll}<RollText text={priceText(price)} />{:else}{priceText(price)}{/if}
{/snippet}

<style>
  .ob {
    display: grid;
    gap: 6px;
  }

  .closed {
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .closed b {
    font-weight: 600;
    color: var(--ink);
  }

  .last {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 8px;
    font-size: var(--fs-14);
  }

  .last b {
    font-size: var(--fs-18);
    font-weight: 600;
    color: var(--ink);
  }

  /* 증권사 호가창(정민님 10-19) — 매도 잔량 | 가격 | 매수 잔량, 잔량 막대는 칸 안 옅은 바탕(보이는 단계의 가장 큰 잔량 = 칸 폭). */
  .ladder {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 84px minmax(0, 1fr);
    font-family: var(--f-mono);
    font-size: var(--fs-13);
  }

  .row {
    display: contents;
  }

  .row > span {
    padding: 3px 0;
    border-bottom: 1px solid var(--line);
    transition: background-color var(--dur-flash) var(--ease);
  }

  .row.flash > span {
    background-color: var(--s2);
    transition: none;
  }

  .sz {
    color: var(--ink2);
  }

  .ask .sz {
    padding-right: 6px;
    text-align: right;
    background: linear-gradient(to left, var(--down-soft) var(--w), transparent var(--w));
  }

  .bid .sz {
    padding-left: 6px;
    background: linear-gradient(to right, var(--up-soft) var(--w), transparent var(--w));
  }

  .px {
    text-align: center;
    color: var(--ink);
  }

  .px.up {
    color: var(--up);
  }

  .px.down {
    color: var(--down);
  }

  .px.cur {
    font-weight: 600;
    box-shadow: inset 0 0 0 1px var(--ink2);
    border-radius: 3px;
  }

  /* 주문 창이 열린 동안 — 가격을 누르면 지정가로(글자 모양 그대로, 밑줄만). */
  .pick {
    font: inherit;
    color: inherit;
    border: 0;
    background: transparent;
    padding: 0;
    cursor: pointer;
  }

  .pick:hover,
  .pick:focus-visible {
    text-decoration: underline;
  }

  .tot > span {
    padding-top: 5px;
    border-bottom: 0;
  }

  .tot > span:first-child {
    padding-right: 6px;
    text-align: right;
  }

  .tot > span:last-child {
    padding-left: 6px;
  }

  .tl {
    text-align: center;
    font-family: var(--f-sans);
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .lbl {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .meta {
    margin: 2px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  @media (prefers-reduced-motion: reduce) {
    .row > span {
      transition: none;
    }
  }
</style>
