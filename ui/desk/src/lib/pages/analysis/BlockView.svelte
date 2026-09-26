<script lang="ts">
  /**
   * 생산자 구획 하나(§19 Block) — 머리 한 줄(근거 구획 · 생산자 건강 · as-of) + 값(구조 렌더러, 생산자 키는 이름표) 또는 비어 있는 사유.
   * 값이 있을 때의 생산자 메모(`note` — 예: "FINRA 반월 잔고 …")는 흐린 한 줄로 함께. 건강이 지연이면 호박 칩, 값은 그대로 보인다.
   */
  import type { Block } from '../../data/instrument';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import Term from '../../widgets/Term.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import StaleChip from '../../widgets/state/StaleChip.svelte';
  import ValueView from '../brief/ValueView.svelte';
  import { ANALYSIS_KEY_LABELS, EVIDENCE_SECTION_LABEL } from './view';

  let { block, title }: { block: Block; title: string } = $props();

  const empty = $derived(
    block.value === null || (Array.isArray(block.value) && block.value.length === 0) || (typeof block.value === 'object' && block.value !== null && Object.keys(block.value).length === 0),
  );
</script>

<div class="block">
  <p class="bh">
    <b>{title}</b>
    <span class="src">근거 {EVIDENCE_SECTION_LABEL[block.evidence_section] ?? block.evidence_section}</span>
    {#if block.health}<span class="health"><Term domain="status" code={block.health} /></span>{/if}
    {#if block.health === 'STALE'}
      <StaleChip asOf={block.as_of} />
    {:else if block.as_of}
      <span class="asof tnum">as-of {kstStamp(block.as_of, now.ms)}</span>
    {/if}
  </p>
  {#if empty}
    <Blank reason={block.blank_reason} compact />
  {:else}
    <div class="val" class:dim={block.health === 'STALE'}><ValueView value={block.value} labels={ANALYSIS_KEY_LABELS} /></div>
    {#if block.note}<p class="note">생산자 메모 — {block.note}</p>{/if}
  {/if}
</div>

<style>
  .block {
    display: grid;
    gap: 8px;
    min-width: 0;
    padding: 12px 0;
    border-top: 1px solid var(--line);
  }

  .bh {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  b {
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .health {
    color: var(--ink2);
  }

  .val {
    min-width: 0;
  }

  .dim {
    opacity: 0.72;
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }
</style>
