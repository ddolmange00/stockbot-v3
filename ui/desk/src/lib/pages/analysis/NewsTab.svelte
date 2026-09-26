<script lang="ts">
  /**
   * 공시·뉴스 탭(§5.4) — 해석 먼저 행(제목 → 원문 기반 한 줄 → 위험도 → 서식), 유형·위험도 거르기(서버 순서 = 최신 먼저 그대로).
   * 원문은 P-06 안 접힌 칸. 뉴스는 기사 본문을 모으지 않아 제목·링크만(서버 사유).
   */
  import type { NewsBody } from '../../data/instrument';
  import { say } from '../../glossary';
  import Blank from '../../widgets/state/Blank.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Section from '../auto/Section.svelte';
  import EventItem from './EventItem.svelte';

  let { body, market, symbol }: { body: NewsBody; market: 'KR' | 'US'; symbol: string } = $props();

  let kind = $state<'ALL' | 'DISCLOSURE' | 'NEWS'>('ALL');
  let risk = $state<string>('ALL');

  const risks = $derived(['ALL', ...new Set(body.disclosures.items.map((e) => e.classification?.risk_level).filter((r): r is string => !!r))]);
  const items = $derived(
    [...(kind === 'NEWS' ? [] : body.disclosures.items), ...(kind === 'DISCLOSURE' ? [] : body.news.items)].filter(
      (e) => risk === 'ALL' || e.classification?.risk_level === risk,
    ),
  );
</script>

<Section id="news" eyebrow="N1" title="공시 · 뉴스" meta={{ tone: 'muted', text: `공시 ${body.disclosures.total}건 · 뉴스 ${body.news.total}건 — 최신 먼저(서버 순서)` }}>
  <div class="filters">
    <Segmented
      label="유형"
      options={[
        { id: 'ALL', label: '전부' },
        { id: 'DISCLOSURE', label: `공시 ${body.disclosures.total}` },
        { id: 'NEWS', label: `뉴스 ${body.news.total}` },
      ]}
      value={kind}
      onchange={(v: string) => (kind = v as typeof kind)}
    />
    {#if risks.length > 1}
      <Segmented label="위험도" options={risks.map((r) => ({ id: r, label: r === 'ALL' ? '전부' : say('risk', r, r) }))} value={risk} onchange={(v: string) => (risk = v)} />
    {/if}
  </div>
  {#each [body.disclosures, body.news] as block, i (i)}
    {#if block.note}<p class="note">{i === 0 ? '공시' : '뉴스'} 생산자 메모 — {block.note}</p>{/if}
    {#if block.total === 0 && (kind === 'ALL' || (i === 0) === (kind === 'DISCLOSURE'))}
      <Blank reason={block.blank_reason ?? `${i === 0 ? '공시' : '뉴스'} 0건`} compact />
    {/if}
  {/each}
  {#each items as ev (ev.id)}
    <EventItem event={ev} {market} {symbol} />
  {:else}
    <p class="note">거른 결과 없음</p>
  {/each}
</Section>

<style>
  .filters {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 16px;
    margin-bottom: 8px;
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }
</style>
