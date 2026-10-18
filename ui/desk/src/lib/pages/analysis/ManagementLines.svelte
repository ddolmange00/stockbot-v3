<script lang="ts">
  /**
   * 보유 로트의 관리 칸(FLOW-1018 §1-7 '프로필') — 관리 프로필 · 강한 저항대 판단 · 단타 급등 · 장중 과열 봉 · 재매수 대기를 줄마다(말 =
   * `managementLines`, 근거는 툴팁). 서버가 칸을 싣지 않은 옛 응답이면 그 사실을, 기록을 못 읽었으면 서버 사유를 보인다.
   */
  import type { PositionRow } from '../../data/runtime';
  import { tip } from '../../shell/tooltip.svelte';
  import { managementLines } from './management';

  let { lot, label = null }: { lot: Pick<PositionRow, 'management' | 'management_blank_reason'>; label?: string | null } = $props();
  const lines = $derived(lot.management ? managementLines(lot.management) : null);
</script>

<div class="mgmt">
  {#if label}<p class="who">{label}</p>{/if}
  <dl aria-label={label ?? '관리 프로필 · 강한 저항대 판단'}>
  {#if lines}
    {#each lines as l (l.label)}
      <div class="row">
        <dt>{l.label}</dt>
        <dd class:blank={l.blank} class="tnum"><span use:tip={l.tip}>{l.text}</span></dd>
      </div>
    {/each}
  {:else}
    <div class="row">
      <dt>관리 프로필 · 저항대</dt>
      <dd class="blank">{lot.management_blank_reason ?? '서버가 이 칸을 싣지 않음(이전 판 서버)'}</dd>
    </div>
  {/if}
  </dl>
</div>

<style>
  .mgmt,
  dl {
    display: grid;
    gap: 3px;
    margin: 0;
    min-width: 0;
  }

  .who {
    margin: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .row {
    display: grid;
    grid-template-columns: 7.5em minmax(0, 1fr);
    gap: 8px;
    align-items: baseline;
  }

  dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  dd {
    margin: 0;
    font-size: var(--fs-13);
    color: var(--ink);
    min-width: 0;
    overflow-wrap: anywhere;
  }

  dd.blank {
    color: var(--ink3);
  }
</style>
