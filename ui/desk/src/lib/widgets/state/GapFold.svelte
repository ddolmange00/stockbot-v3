<script lang="ts">
  /**
   * 계약 공백 묶음 — 2026-10-11 대표님 승인 D1(plan/UI.md §25): "○ 〈항목〉 없음" 줄이 여럿이면 한 줄
   * "아직 없는 〈무엇〉 n"으로 접고, 펼치면 지금 목록 그대로(항목은 하나도 빼지 않는다). 두 줄 이하는 접지 않는다.
   */
  import ContractGap from './ContractGap.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Mark from './Mark.svelte';

  let {
    gaps,
    noun = '항목',
    label = (field: string) => field,
  }: {
    gaps: readonly { field: string; reason: string }[];
    /** 무엇이 없나 — "아직 없는 〈noun〉 n". */
    noun?: string;
    /** 필드 이름 → 화면 말. */
    label?: (field: string) => string;
  } = $props();

  const names = $derived(gaps.map((g) => label(g.field)).join(' · '));
</script>

{#if gaps.length > 2}
  <details class="fold">
    <summary use:tip={names}><Mark tone="muted" passive reason={names} /> 아직 없는 {noun} {gaps.length}</summary>
    <div class="list">
      {#each gaps as g (g.field)}<ContractGap field={label(g.field)} reason={g.reason} compact />{/each}
    </div>
  </details>
{:else}
  {#each gaps as g (g.field)}<ContractGap field={label(g.field)} reason={g.reason} compact />{/each}
{/if}

<style>
  .fold > summary {
    display: flex;
    align-items: center;
    gap: 4px;
    min-height: 22px;
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink3);
    list-style: none;
  }

  .fold > summary::-webkit-details-marker {
    display: none;
  }

  .fold > summary:hover {
    color: var(--ink2);
  }

  .fold[open] > summary {
    margin-bottom: 4px;
  }

  .list {
    display: grid;
    padding-left: 12px;
  }
</style>
