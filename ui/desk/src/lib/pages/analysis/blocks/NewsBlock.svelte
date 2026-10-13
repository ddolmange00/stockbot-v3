<script lang="ts">
  /**
   * 공시·뉴스(공시·뉴스 절 · 2026-10-14 개편 — 옛 공시·뉴스 탭, 첫 화면의 '최근 공시' 4건도 이 절로 모았다) — 공시는 같은 날 같은 제목을 한 줄로 묶고 내용 요지(원문 AI 요약, 없으면 "요지 미생성")를,
   * 원문 추출 문장은 펼치면. 위험도 거르기(서버 값). 뉴스는 제목·출처·시각(본문 해석이 있으면 한 줄). 서버 순서 = 최신 먼저.
   * [차트 구간] 보기(2026-10-11 대표님 — 차트 탭에 따로 있던 "차트 구간 공시"를 이리로): 차트에 핀으로 찍힌 공시(분석 정본
   * `disclosure_marks`) 중 지금 받은 일봉 구간 안의 것, 같은 날 같은 제목은 한 줄. 누르면 이벤트 모달.
   */
  import type { NewsBody, OverviewBody } from '../../../data/instrument';
  import { say } from '../../../glossary';
  import { overlays } from '../../../shell/overlay.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import Segmented from '../../../widgets/Segmented.svelte';
  import DisclosureList from '../DisclosureList.svelte';
  import EventItem from '../EventItem.svelte';

  let {
    body,
    market,
    symbol,
    marks = [],
    chartFrom = null,
  }: {
    body: NewsBody;
    market: 'KR' | 'US';
    symbol: string;
    /** 차트 공시 핀(분석 정본 개요의 disclosure_marks). */
    marks?: OverviewBody['disclosure_marks'];
    /** 지금 받은 일봉의 첫 날짜 — 차트 구간의 시작. */
    chartFrom?: string | null;
  } = $props();

  let risk = $state<string>('ALL');
  let span = $state<'all' | 'chart'>('all');
  const risks = $derived(['ALL', ...new Set(body.disclosures.items.map((e) => e.classification?.risk_level).filter((r): r is string => !!r))]);
  const disclosures = $derived(body.disclosures.items.filter((e) => risk === 'ALL' || e.classification?.risk_level === risk));
  const pinGroups = $derived.by(() => {
    const out: { key: string; date: string; title: string; ids: string[] }[] = [];
    for (const m of marks) {
      if (m.date === null || (chartFrom !== null && m.date < chartFrom)) continue;
      const title = m.title ?? '제목 없음';
      const last = out.at(-1);
      if (last && last.date === m.date && last.title === title) last.ids.push(m.id);
      else out.push({ key: m.id, date: m.date, title, ids: [m.id] });
    }
    return out;
  });

  function openEvent(id: string) {
    overlays.open('modal', { type: 'instrumentEvent', market, symbol, id });
  }
</script>

<div class="stack">
  <div class="part">
    <h3>공시 <span class="cnt tnum">{body.disclosures.total}건</span></h3>
    <div class="filters">
      <Segmented
        label="기간"
        options={[
          { id: 'all', label: '전체' },
          { id: 'chart', label: `차트 구간 ${pinGroups.length}` },
        ]}
        value={span}
        onchange={(v: string) => (span = v === 'chart' ? 'chart' : 'all')}
      />
      {#if span === 'all' && risks.length > 2}
        <Segmented label="위험도" options={risks.map((r) => ({ id: r, label: r === 'ALL' ? '전부' : say('risk', r, r) }))} value={risk} onchange={(v: string) => (risk = v)} />
      {/if}
    </div>
    {#if span === 'chart'}
      <ol class="pins">
        {#each pinGroups as g (g.key)}
          <li>
            <span class="d tnum">{g.date.slice(5, 7)}.{g.date.slice(8, 10)}</span>
            <button type="button" onclick={() => openEvent(g.ids[0])}>{g.title}{#if g.ids.length > 1}<span class="n"> ×{g.ids.length}</span>{/if}</button>
          </li>
        {:else}
          <li class="note">차트 구간 안의 공시 없음</li>
        {/each}
      </ol>
      {#if chartFrom}<p class="note">차트 구간 = {chartFrom} 부터(받은 일봉) · 차트 위 공시 핀과 같은 목록</p>{/if}
    {:else if body.disclosures.total === 0}
      <p class="note" use:tip={body.disclosures.blank_reason}>공시 없음</p>
    {:else}
      <DisclosureList items={disclosures} {market} {symbol} />
    {/if}
  </div>

  <div class="part">
    <h3>뉴스 <span class="cnt tnum">{body.news.total}건</span></h3>
    {#each body.news.items as ev (ev.id)}
      <EventItem event={ev} {market} {symbol} />
    {:else}
      <p class="note" use:tip={body.news.blank_reason}>뉴스 없음</p>
    {/each}
  </div>
</div>

<style>
  .stack {
    display: grid;
    gap: var(--sp-24);
  }

  .part {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  h3 {
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .cnt {
    margin-left: 4px;
    font-size: var(--fs-13);
    font-weight: 400;
    color: var(--ink3);
  }

  .filters {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 16px;
    margin-bottom: 8px;
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .pins {
    display: grid;
  }

  .pins li {
    display: flex;
    gap: 10px;
    align-items: baseline;
    padding: 6px 0;
    border-top: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .d {
    color: var(--ink3);
    font-size: var(--fs-13);
  }

  .n {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .pins button {
    text-align: left;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .pins button:hover {
    text-decoration: underline;
  }

  /* 손가락: 공시 줄 전체 높이를 누름 영역으로(40px 이상). */
  @media (pointer: coarse) {
    .pins li {
      align-items: center;
      padding: 0;
    }

    .pins button {
      flex: 1 1 auto;
      min-height: 40px;
    }
  }
</style>
