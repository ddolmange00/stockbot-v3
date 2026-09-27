<script lang="ts">
  /**
   * 공시·뉴스 탭(§5.4 · 2026-09-27 재구성) — 공시는 같은 날 같은 제목을 한 줄로 묶고 내용 요지(원문 AI 요약, 없으면 "요지 미생성")를,
   * 원문 추출 문장은 펼치면. 위험도 거르기(서버 값). 뉴스는 제목·출처·시각(본문 해석이 있으면 한 줄). 서버 순서 = 최신 먼저.
   */
  import type { NewsBody } from '../../data/instrument';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Section from '../auto/Section.svelte';
  import DisclosureList from './DisclosureList.svelte';
  import EventItem from './EventItem.svelte';

  let { body, market, symbol }: { body: NewsBody; market: 'KR' | 'US'; symbol: string } = $props();

  let risk = $state<string>('ALL');
  const risks = $derived(['ALL', ...new Set(body.disclosures.items.map((e) => e.classification?.risk_level).filter((r): r is string => !!r))]);
  const disclosures = $derived(body.disclosures.items.filter((e) => risk === 'ALL' || e.classification?.risk_level === risk));
</script>

<div class="stack">
  <Section id="disc" eyebrow="FILINGS" title="공시 {body.disclosures.total}건">
    {#if risks.length > 2}
      <div class="filters">
        <Segmented label="위험도" options={risks.map((r) => ({ id: r, label: r === 'ALL' ? '전부' : say('risk', r, r) }))} value={risk} onchange={(v: string) => (risk = v)} />
      </div>
    {/if}
    {#if body.disclosures.total === 0}
      <p class="note" use:tip={body.disclosures.blank_reason}>공시 없음</p>
    {:else}
      <DisclosureList items={disclosures} {market} {symbol} />
    {/if}
  </Section>

  <Section id="news" eyebrow="NEWS" title="뉴스 {body.news.total}건">
    {#each body.news.items as ev (ev.id)}
      <EventItem event={ev} {market} {symbol} />
    {:else}
      <p class="note" use:tip={body.news.blank_reason}>뉴스 없음</p>
    {/each}
  </Section>
</div>

<style>
  .stack {
    display: grid;
    gap: var(--sp-24);
  }

  .filters {
    margin-bottom: 8px;
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
