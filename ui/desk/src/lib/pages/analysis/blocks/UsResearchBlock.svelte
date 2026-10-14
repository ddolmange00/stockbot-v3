<script lang="ts">
  /**
   * 미국 리서치 구성 · 부문(XBRL 차원 사실)(사업 절 · 2026-10-14 개편 — 옛 컨센서스 탭의 미국 리서치) — 원천별 상태와 건수, 부문 사실은
   * `XbrlDimensionFacts` 그대로. 국장은 이 원천이 없다.
   */
  import type { ConsensusBody } from '../../../data/instrument';
  import { say } from '../../../glossary';
  import XbrlDimensionFacts from '../XbrlDimensionFacts.svelte';

  let { body, market }: { body: ConsensusBody; market: 'KR' | 'US' } = $props();

  type Row = Record<string, unknown>;
  const asObj = (v: unknown): Row | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Row) : null);
  const rowsOf = (v: unknown): Row[] => (Array.isArray(v) ? v.filter((r): r is Row => typeof r === 'object' && r !== null) : []);
  const research = $derived(rowsOf(asObj(body.us_research.value)?.components));
</script>

{#if research.length}
  <ul class="ops">
        {#each research as r, i (String(r.key ?? i))}
          <li>
            <span class="who">{r.label ?? r.key}</span>
            <span class="dim">{say('researchHealth', String(r.health ?? ''), String(r.health ?? '—'))}</span>
            {#if Array.isArray(r.records) && r.records.length}<span class="tnum">{r.records.length}건</span>{/if}
            {#if typeof r.blank_reason === 'string'}<span class="dim why">{r.blank_reason}</span>{/if}
          </li>
        {/each}
      </ul>
      {#each research.filter((row) => row.key === 'segment_facts') as component, i (i)}
        {#if Array.isArray(component.records)}<XbrlDimensionFacts value={component.records} />{/if}
      {/each}
{:else if market === 'US'}
  <p class="dim">미국 리서치 구성 없음{body.us_research.blank_reason ? ` — ${body.us_research.blank_reason}` : ''}</p>
{/if}

<style>
  .ops {
    display: grid;
  }

  .ops li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .why {
    flex-basis: 100%;
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
