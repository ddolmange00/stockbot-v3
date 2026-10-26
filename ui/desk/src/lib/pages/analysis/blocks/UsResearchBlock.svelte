<script lang="ts">
  /**
   * 미국 리서치 구성 · 부문(XBRL 차원 사실)(사업 절 · 2026-10-14 개편 — 옛 컨센서스 탭의 미국 리서치) — 원천별 상태와 건수, 부문 사실은
   * `XbrlDimensionFacts` 그대로. 국장은 이 원천이 없다.
   * 폰(≤ 760px, 2026-10-26): 구성 하나 = 한 행(`PhoneRow` — 구성 이름 | 상태, 회색 줄 = 사유, 작은 줄 = 건수). 약관 정지 원천은 같은 툴팁.
   */
  import type { ConsensusBody } from '../../../data/instrument';
  import { say } from '../../../glossary';
  import XbrlDimensionFacts from '../XbrlDimensionFacts.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import { onlyStopped, researchReason, stoppedSources } from './usResearch';

  let { body, market }: { body: ConsensusBody; market: 'KR' | 'US' } = $props();

  type Row = Record<string, unknown>;
  const asObj = (v: unknown): Row | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Row) : null);
  const rowsOf = (v: unknown): Row[] => (Array.isArray(v) ? v.filter((r): r is Row => typeof r === 'object' && r !== null) : []);
  // 약관으로 멈춘 원천(서버 stopped_sources[])만 남은 구성은 화면에서 빼고, 섞인 사유에서는 그 부분을 툴팁 근거로만(리드 10-18).
  const research = $derived(
    rowsOf(asObj(body.us_research.value)?.components)
      .map((r) => ({ r, why: researchReason(typeof r.blank_reason === 'string' ? r.blank_reason : null, stoppedSources(r.stopped_sources)) }))
      .filter(({ r, why }) => !onlyStopped(why, r.records)),
  );
  const phone = $derived(viewport.narrow);
</script>

{#if research.length && phone}
  <div class="plist">
    {#each research as { r, why }, i (String(r.key ?? i))}
      <div use:tip={why.stopped.length ? why.stopped.join(' · ') : null}>
        <PhoneRow
          title={String(r.label ?? r.key ?? '—')}
          line={why.shown || null}
          value={say('researchHealth', String(r.health ?? ''), String(r.health ?? '—'))}
          note={Array.isArray(r.records) && r.records.length ? `${r.records.length}건` : null}
        />
      </div>
    {/each}
  </div>
  {#each research.map(({ r }) => r).filter((row) => row.key === 'segment_facts') as component, i (i)}
    {#if Array.isArray(component.records)}<XbrlDimensionFacts value={component.records} />{/if}
  {/each}
{:else if research.length}
  <ul class="ops">
        {#each research as { r, why }, i (String(r.key ?? i))}
          <li use:tip={why.stopped.length ? why.stopped.join(' · ') : null}>
            <span class="who">{r.label ?? r.key}</span>
            <span class="dim">{say('researchHealth', String(r.health ?? ''), String(r.health ?? '—'))}</span>
            {#if Array.isArray(r.records) && r.records.length}<span class="tnum">{r.records.length}건</span>{/if}
            {#if why.shown}<span class="dim why">{why.shown}</span>{/if}
          </li>
        {/each}
      </ul>
      {#each research.map(({ r }) => r).filter((row) => row.key === 'segment_facts') as component, i (i)}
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

  .plist {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    border-top: 1px solid var(--line);
  }

  @media (max-width: 760px) {
    .dim {
      font-size: 13px;
    }
  }
</style>
