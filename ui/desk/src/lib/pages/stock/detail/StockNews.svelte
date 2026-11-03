<script lang="ts">
  /**
   * 정보 탭의 소식(시안 A): 실적 네 칸(다음 실적 + D-n · 장전/장후 · EPS 예상 · 매출 예상 — 서버 실적 일정, 빈 칸 사유는 묶어서 한 줄) ·
   * 목표가/의견 한 줄 · 공시와 기사를 한 목록으로(최근 먼저, 공시 3 + 기사 5, 나머지는 [더 보기]). 값은 서버 것 그대로.
   */
  import type { NewsBody, OverviewData } from '../../../data/instrument';
  import { now } from '../../../now.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { earningsView, feedView, targetView } from './detailModel';
  import type { Part } from './stockFacts.svelte';

  let {
    market,
    news,
    consensus,
    mark = null,
    onretry,
  }: { market: 'KR' | 'US'; news: Part<NewsBody>; consensus: Part<OverviewData>; mark?: string | null; onretry?: () => void } = $props();

  const cons = $derived(consensus.value);
  const earn = $derived(cons ? earningsView(cons.earnings_events, cons.earnings_events_blank_reason) : null);
  const block = $derived(cons?.content?.section === 'consensus' ? cons.content.body.consensus : null);
  const target = $derived(cons ? targetView(block, market, mark) : null);
  const feed = $derived(feedView(news.value, market, now.minute));
  let more = $state(false);
</script>

<section class="grp" aria-label="소식">
  <h4>소식</h4>
  {#if consensus.pending}
    <SkLines lines={2} />
  {:else if !cons || !earn || !target}
    <p class="note">실적 · 목표가를 받지 못함 — {consensus.error ?? '서버가 답하지 않음'}{#if onretry} <button type="button" class="more" onclick={onretry}>다시</button>{/if}</p>
  {:else}
    <dl class="earn">
      {#each earn.cells as c (c.label)}
        <div use:tip={c.hint ?? null}>
          <dt>{c.label}</dt>
          {#if c.value !== null}<dd class="tnum">{c.value}{#if c.sub}<span class="s">{c.sub}</span>{/if}</dd>{:else}<dd class="why">{c.why ?? '—'}</dd>{/if}
        </div>
      {/each}
    </dl>
    {#if earn.basis}<p class="note">{earn.basis}</p>{/if}
    {#each earn.history as h (h)}<p class="note tline-s">{h}</p>{/each}
    {#if earn.blanks}<p class="note">{earn.blanks}</p>{/if}
    <p class="tline">
      <span class="lbl">{target.label}</span>
      {#if target.main}<span class="tnum">{target.main}</span>{#if target.vs}<span class="vs"> · <span class="dir-{target.vs.tone ?? 'flat'}">{target.vs.text}</span></span>{/if}{:else}<span class="why">{target.why}</span>{/if}
    </p>
    {#if target.sub}<p class="note">{target.sub}</p>{/if}
  {/if}
</section>

<section class="grp" aria-label="공시 · 기사">
  <h4><span>공시 · 기사</span>{#if news.value}<span class="r">공시 {news.value.disclosures.total} · 기사 {news.value.news.total}</span>{/if}</h4>
  {#if news.pending}
    <SkLines lines={3} />
  {:else if !news.value}
    <p class="note">공시 · 기사를 받지 못함 — {news.error ?? '서버가 답하지 않음'}{#if onretry} <button type="button" class="more" onclick={onretry}>다시</button>{/if}</p>
  {:else if !feed.first.length}
    <p class="note">{news.value.disclosures.blank_reason ?? news.value.news.blank_reason ?? '최근 공시 · 기사 없음'}</p>
  {:else}
    <ul class="feed">
      {#each more ? [...feed.first, ...feed.rest].sort((a, b) => (b.at ?? '').localeCompare(a.at ?? '')) : feed.first as f (f.key)}
        <li use:tip={f.hint}>
          {#if f.href}<a class="tt" href={f.href} target="_blank" rel="noopener noreferrer">{f.title}</a>{:else}<span class="tt">{f.title}</span>{/if}
          <span class="mt"><span class="k">{f.kind}</span> · {f.meta}</span>
          <span class="jd dir-{f.tone ?? 'flat'}">{f.judge ?? ''}{#if f.judgeSub}<span class="e">{f.judgeSub}</span>{/if}</span>
        </li>
      {/each}
    </ul>
    {#if feed.rest.length}
      <button type="button" class="more" aria-expanded={more} onclick={() => (more = !more)}>{more ? '접기' : `더 보기 · ${feed.rest.length}건`}</button>
    {/if}
  {/if}
</section>

<style>
  .grp {
    display: grid;
    min-width: 0;
  }

  h4 {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    margin: 0 0 4px;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
  }

  .r {
    font-weight: 400;
  }

  .note {
    margin: 4px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .tline-s {
    color: var(--ink2);
  }

  .earn {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 8px 16px;
    margin: 0;
  }

  .earn dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .earn dd {
    margin: 2px 0 0;
    font: var(--fs-14) var(--f-mono);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .earn dd .s {
    display: block;
    font: var(--fs-12) var(--f-sans);
    color: var(--ink3);
  }

  .earn dd.why {
    font: var(--fs-12) var(--f-sans);
    color: var(--ink3);
  }

  .tline {
    margin: 12px 0 0;
    font-size: var(--fs-14);
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .lbl {
    margin-right: 8px;
    color: var(--ink2);
  }

  .vs {
    color: var(--ink2);
  }

  .why {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .feed {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .feed li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    column-gap: 12px;
    padding: 6px 0;
    border-top: 1px solid var(--line);
  }

  .tt {
    font-size: var(--fs-14);
    line-height: 1.4;
    color: var(--ink);
    text-decoration: none;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    overflow-wrap: anywhere;
  }

  a.tt:hover {
    text-decoration: underline;
    text-decoration-color: var(--line2);
    text-underline-offset: 3px;
  }

  .mt {
    grid-column: 1;
    font: var(--fs-12) var(--f-mono);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .mt .k {
    font-family: var(--f-sans);
    color: var(--ink2);
  }

  .jd {
    grid-column: 2;
    grid-row: 1 / span 2;
    align-self: start;
    padding-top: 2px;
    font-size: var(--fs-12);
    color: var(--ink3);
    text-align: right;
    white-space: nowrap;
  }

  .jd .e {
    display: block;
    color: var(--ink2);
  }

  .jd.dir-up {
    color: var(--up);
  }

  .jd.dir-down {
    color: var(--down);
  }

  .more {
    justify-self: start;
    min-height: 28px;
    margin-top: 4px;
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    font-size: var(--fs-12);
    color: var(--ink2);
    cursor: pointer;
  }

  .more:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  @container stock-detail (max-width: 440px) {
    .earn {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }

    .tt {
      font-size: var(--fs-15);
    }
  }
</style>
