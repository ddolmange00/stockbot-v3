<script lang="ts">
  /**
   * 종목 상세 한 부품(시안 "A+ · 정보 | AI 판단", 정민님 11-03 — "우측패널 정보카드 내에서 탭을 두개 나눠서 하나는 지금처럼 정보들, 하나는
   * AI진입 판단 인사이트"). 보유(포트폴리오) · 후보 · 관심 시트 · 꿀종목 시트가 같은 부품을 쓰고, 자리마다 다른 칸은 자리가 넘긴다:
   * - 머리(이름 · 코드 · 자리 한 줄 · 오른쪽 큰 숫자) → 오늘 줄(자리 사실 + 실적 D-n · 오늘 알림 · 뉴스 판정, 서버 사실을 이음)
   * - [정보] = AI 한 줄(누르면 AI 판단 탭) · 네 칸 · 자리 구획(`top` — 보유: 가격 축 | 위험 다섯 + 두 열 · 보유 기록, 후보: 축 | 후보 사실
   *   + 근거) · 소식(실적 네 칸 · 목표가/의견 · 공시 · 기사 한 목록)
   * - [AI 판단] = 후보로 골랐을 때 AI 가 한 말(항목마다 한 줄 — `AiPane`)
   * - 단추(자리 몫).
   * 고른 탭은 종목마다 이 브라우저에 남긴다(보기 상태만). 값을 만들지 않는다 — 빈 칸은 서버 사유.
   */
  import type { Snippet } from 'svelte';
  import type { AiRow, AiSelectionDetail, AiSetup } from '../../../data/aiSelection';
  import { marketDay } from '../../../format';
  import { now } from '../../../now.svelte';
  import { alertCentre } from '../../../shell/alerts.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import { readString, writeString } from '../../../storage';
  import AiPane from './AiPane.svelte';
  import { aiLink, todayBits, type Bit, type Cell, type Place } from './detailModel';
  import { StockFacts, type Part } from './stockFacts.svelte';
  import StockNews from './StockNews.svelte';

  interface Head {
    name: string;
    href?: string | null;
    nameTip?: string | null;
    code: string | null;
    sub: string;
    subTip?: string | null;
    big: Bit | null;
    small: Bit | null;
  }

  let {
    market,
    symbol,
    place,
    phone = false,
    head,
    note = null,
    lead = [],
    cells = [],
    mark = null,
    entryDay = null,
    session = null,
    aiDetail = null,
    prefer = null,
    ondetailretry,
    facts = new StockFacts(),
    pre,
    top,
    acts,
  }: {
    market: 'KR' | 'US';
    /** 거래소 종목 기호(국장 6자리 · 미장 티커) — 소식 · AI 판단을 묻는 열쇠. */
    symbol: string;
    place: Place;
    phone?: boolean;
    head: Head;
    /** 머리 아래 이유 한 줄(후보 — 서버 문장). */
    note?: string | null;
    /** 오늘 줄 앞에 자리가 놓는 사실. */
    lead?: Bit[];
    cells?: Cell[];
    /** 현재가(서버 10진) — 목표가의 현재가 대비. */
    mark?: string | null;
    /** 보유 로트의 진입일 — AI 판단 탭이 진입 세션과 비교한다. */
    entryDay?: string | null;
    /** 후보 화면의 세션 · 그 상세(이미 읽은 것 — 다시 묻지 않는다). */
    session?: string | null;
    aiDetail?: Part<AiSelectionDetail> | null;
    prefer?: { session: string; setupKey: string; row?: AiRow | null; setup?: AiSetup | null } | null;
    /** 후보 화면의 상세를 다시 묻기(AI 판단 탭의 [다시]). */
    ondetailretry?: () => void;
    facts?: StockFacts;
    pre?: Snippet;
    top?: Snippet;
    acts?: Snippet;
  } = $props();

  $effect(() => {
    facts.follow({ market, symbol, entryDay, session, ownDetail: aiDetail !== null });
  });

  // ── 탭(종목마다 남김) ──
  type Tab = 'info' | 'ai';
  const tabKey = $derived(`stockDetail.tab.${market}:${symbol}`);
  let tab = $state<Tab>('info');
  let tabFor = '';
  $effect.pre(() => {
    if (tabKey !== tabFor) {
      tabFor = tabKey;
      tab = readString(tabKey) === 'ai' ? 'ai' : 'info';
    }
  });
  function choose(t: Tab) {
    tab = t;
    writeString(tabKey, t === 'ai' ? 'ai' : null);
  }
  function onkey(e: KeyboardEvent) {
    if (e.key !== 'ArrowRight' && e.key !== 'ArrowLeft') return;
    e.preventDefault();
    const next: Tab = tab === 'info' ? 'ai' : 'info';
    choose(next);
    (e.currentTarget as HTMLElement).parentElement?.querySelector<HTMLElement>(`[data-tab="${next}"]`)?.focus();
  }

  // ── AI ──
  const pick = $derived(facts.pick(prefer));
  const detail = $derived<Part<AiSelectionDetail>>(aiDetail ?? facts.detail);
  const link = $derived(aiLink(pick, detail.value));

  // ── 오늘 줄 ──
  const groups = $derived(alertCentre.groups.filter((g) => g.market === market && g.symbol === symbol));
  const activity = $derived(facts.news.value?.news_activity ?? null);
  const today = $derived(
    todayBits({
      lead,
      earnings: facts.consensus.value?.earnings_events,
      alerts: groups,
      activity,
      activityWhy: facts.news.value?.news_activity_blank_reason ?? null,
      day: marketDay(market, now.minute),
      dayOf: (iso) => marketDay(market, Date.parse(iso)),
      nowMs: now.minute,
    }),
  );
</script>

<div class="sd" class:phone data-place={place}>
  <header class="head">
    <div class="who">
      <p class="nm" use:tip={head.nameTip ?? null}>
        {#if head.href}<a href={head.href}>{head.name}</a>{:else}{head.name}{/if}{#if head.code}<span class="code tnum">{head.code}</span>{/if}
      </p>
      <p class="sub" use:tip={head.subTip ?? null}>{head.sub}</p>
    </div>
    {#if head.big || head.small}
      <div class="pl">
        {#if head.big}<span class="big tnum dir-{head.big.tone ?? 'flat'}" use:tip={head.big.hint ?? null}>{head.big.text}</span>{/if}
        {#if head.small}<span class="pct dir-{head.small.tone ?? 'flat'}" use:tip={head.small.hint ?? null}>{head.small.text}</span>{/if}
      </div>
    {/if}
  </header>
  {#if note}<p class="why">{note}</p>{/if}
  {#if today.length}
    <p class="today" aria-label="오늘">
      {#each today as b, i (i)}{#if i}<span class="sep" aria-hidden="true">·</span>{/if}<span class="it dir-{b.tone ?? 'flat'}" class:strong={b.strong} use:tip={b.hint ?? null}>{b.text}</span>{/each}
    </p>
  {/if}

  {@render pre?.()}

  <div class="tabs" role="tablist" aria-label="{head.name} 정보 · AI 판단">
    <button type="button" role="tab" data-tab="info" aria-selected={tab === 'info'} tabindex={tab === 'info' ? 0 : -1} onclick={() => choose('info')} onkeydown={onkey}>정보</button>
    <button type="button" role="tab" data-tab="ai" aria-selected={tab === 'ai'} tabindex={tab === 'ai' ? 0 : -1} onclick={() => choose('ai')} onkeydown={onkey}>
      AI 판단{#if link.mark}<span class="mark">{link.mark}</span>{/if}
    </button>
  </div>

  {#if tab === 'info'}
    <div class="pane" role="tabpanel" aria-label="정보">
      <button type="button" class="ailink" onclick={() => choose('ai')} aria-label="AI 판단 열기">
        {#if link.ctx}<span class="ctx">{link.ctx}</span>{/if}
        <span class="v">{link.verdict}</span>
        {#if link.conf}<span class="sep">·</span><span class="c">{link.conf}</span>{/if}
        {#if link.line}<span class="sep">·</span><span class="ol">{link.line}</span>{/if}
        <span class="go" aria-hidden="true">›</span>
      </button>
      {#if cells.length}
        <dl class="cells" class:three={cells.length === 3} class:two={cells.length === 2}>
          {#each cells as c (c.label)}
            <div use:tip={c.hint ?? null}>
              <dt>{c.label}</dt>
              {#if c.value !== null}<dd class="tnum dir-{c.tone ?? 'flat'}">{c.value}{#if c.sub}<span class="s">{c.sub}</span>{/if}</dd>{:else}<dd class="why">{c.why ?? '—'}</dd>{/if}
            </div>
          {/each}
        </dl>
      {/if}
      {@render top?.()}
      <StockNews {market} news={facts.news} consensus={facts.consensus} {mark} onretry={() => facts.reload()} />
    </div>
  {:else}
    <div class="pane" role="tabpanel" aria-label="AI 판단">
      <AiPane
        {pick}
        {detail}
        onretry={() => {
          facts.reload();
          ondetailretry?.();
        }}
      />
    </div>
  {/if}

  {#if acts}<div class="acts">{@render acts()}</div>{/if}
</div>

<style>
  .sd {
    container: stock-detail / inline-size;
    display: grid;
    gap: 12px;
    min-width: 0;
  }

  .pane {
    display: grid;
    gap: 16px;
    min-width: 0;
  }

  .head {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 16px;
  }

  .who {
    min-width: 0;
  }

  .nm {
    margin: 0;
    font-size: var(--fs-18);
    font-weight: 600;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .nm a {
    color: inherit;
    text-decoration: none;
  }

  .nm a:hover {
    text-decoration: underline;
    text-decoration-color: var(--line2);
    text-underline-offset: 3px;
  }

  .code {
    margin-left: 8px;
    font: 400 var(--fs-12) var(--f-mono);
    color: var(--ink3);
  }

  .sub {
    margin: 2px 0 0;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .pl {
    display: grid;
    justify-items: end;
    flex: none;
  }

  .big {
    font: 500 var(--fs-20) / 1.2 var(--f-mono);
    color: var(--ink);
  }

  .pct {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .big.dir-up,
  .pct.dir-up,
  .it.dir-up,
  .cells dd.dir-up {
    color: var(--up);
  }

  .big.dir-down,
  .pct.dir-down,
  .it.dir-down,
  .cells dd.dir-down {
    color: var(--down);
  }

  .why {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .today {
    margin: 0;
    font-size: var(--fs-14);
    line-height: 1.5;
    color: var(--ink2);
  }

  .it {
    white-space: nowrap;
  }

  .it.strong {
    color: var(--ink);
  }

  .sep {
    margin: 0 6px;
    color: var(--line2);
  }

  .tabs {
    display: flex;
    gap: 16px;
    border-bottom: 1px solid var(--line);
  }

  .tabs button {
    position: relative;
    min-height: 36px;
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    font-size: var(--fs-14);
    color: var(--ink3);
    cursor: pointer;
  }

  .tabs button[aria-selected='true'] {
    color: var(--ink);
    box-shadow: inset 0 -2px 0 var(--ink);
  }

  .mark {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .tabs button:focus-visible,
  .ailink:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  /* 정보 탭의 AI 한 줄 — 상자가 아니라 한 줄 단추(누르면 AI 판단 탭). */
  .ailink {
    display: flex;
    align-items: baseline;
    gap: 6px;
    width: 100%;
    min-height: 40px;
    padding: 8px 12px;
    border: 0;
    border-radius: var(--r-ctl);
    background: var(--s2);
    color: var(--ink2);
    font: inherit;
    font-size: var(--fs-14);
    text-align: left;
    cursor: pointer;
  }

  .ailink .v {
    flex: none;
    color: var(--ink);
  }

  .ailink .ctx {
    flex: none;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .ailink .c {
    flex: none;
  }

  .ailink .ol {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ailink .go {
    flex: none;
    margin-left: auto;
    color: var(--ink3);
  }

  .cells {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 8px 16px;
    margin: 0;
    padding: 8px 0;
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }

  .cells.three {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }

  .cells.two {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .cells dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .cells dd {
    margin: 2px 0 0;
    font: var(--fs-14) var(--f-mono);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .cells dd .s {
    display: block;
    font: var(--fs-12) var(--f-sans);
    color: var(--ink3);
  }

  .cells dd.why {
    font: var(--fs-12) var(--f-sans);
    color: var(--ink3);
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  /* 폰 시트(390) — 같은 순서, 칸은 둘씩, 단추는 한 줄을 나눠 44px. */
  @container stock-detail (max-width: 440px) {
    .cells {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }

    .cells.three {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
  }

  .sd.phone .acts :global(.act) {
    flex: 1 1 0;
    min-height: 44px;
    font-size: var(--fs-15);
  }

  @media (prefers-reduced-motion: no-preference) {
    .tabs button {
      transition: color var(--dur-hover, 0.16s) var(--ease, ease);
    }
  }
</style>
