<script lang="ts">
  /**
   * 생산자 구획 하나(§19 Block) — 제목 + 값(구조 렌더러, 생산자 키는 한국어 이름표) 또는 비어 있는 사유. 리비전·원천 id·기준 시각
   * 같은 메타는 본문에서 빼 "출처"로(2026-09-27 — 원시값 노출 금지), 빈 칸(null·빈 목록)은 그리지 않고, 시각은 KST 로.
   * 생산자 건강이 지연이면 흐림 + 작은 표식.
   */
  import type { Block } from '../../data/instrument';
  import { say } from '../../glossary';
  import Blank from '../../widgets/state/Blank.svelte';
  import ValueView from '../brief/ValueView.svelte';
  import SourceNote from './SourceNote.svelte';
  import { ANALYSIS_KEY_LABELS, EVIDENCE_SECTION_LABEL, kstShort, readable } from './view';

  let { block, title }: { block: Block; title: string } = $props();

  const shaped = $derived(readable(block.value));
  const empty = $derived(shaped.value === null);
</script>

<div class="block">
  <p class="bh">
    <b>{title}</b>
    {#if block.health === 'STALE'}<span class="stale">지연</span>{/if}
    <SourceNote
      lines={[
        `근거 ${EVIDENCE_SECTION_LABEL[block.evidence_section] ?? block.evidence_section}`,
        block.health ? `생산자 상태 ${say('status', block.health, block.health)}` : null,
        block.as_of ? `기준 ${kstShort(block.as_of)}` : null,
        ...shaped.sources,
      ]}
    />
  </p>
  {#if empty}
    <Blank reason={block.blank_reason} compact />
  {:else}
    <div class="val" class:dim={block.health === 'STALE'}><ValueView value={shaped.value} labels={ANALYSIS_KEY_LABELS} /></div>
    {#if block.note}<p class="note">{block.note}</p>{/if}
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

  .stale {
    font-size: var(--fs-12);
    color: var(--warn);
  }

  .val {
    min-width: 0;
    overflow-wrap: anywhere;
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
