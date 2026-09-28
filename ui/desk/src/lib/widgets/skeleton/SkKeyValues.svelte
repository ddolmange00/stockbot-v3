<script lang="ts">
  /**
   * 이름·값 목록 골격 — 이름은 명세의 항목 이름(값 아님), 값 자리는 골격. 이름도 데이터가 주는 목록(리포트 사실 등)은
   * null 로 넘겨 이름 자리까지 골격으로 둔다. 행 높이 = --kv-row-h.
   */
  import LoadingNote from '../state/LoadingNote.svelte';
  import Skeleton from '../state/Skeleton.svelte';

  let { labels, label = null, since = null }: { labels: readonly (string | null)[]; label?: string | null; since?: number | null } = $props();
</script>

<div class="skw">
  <LoadingNote {label} {since} overlay />
<dl class="kv" aria-busy="true">
  {#each labels as label, i (i)}
    <div class="row">
      <dt>{#if label === null}<Skeleton width={i % 2 ? '64px' : '88px'} height="11px" />{:else}{label}{/if}</dt>
      <dd aria-hidden="true"><Skeleton width="72%" height="12px" /></dd>
    </div>
  {/each}
</dl>
</div>

<style>
  .skw {
    position: relative;
    min-width: 0;
  }

  /* 이름 열 폭을 행끼리 맞춘다(행 묶음 div 는 display: contents). */
  .kv {
    display: grid;
    grid-template-columns: max-content minmax(0, 1fr);
    column-gap: 12px;
    margin: 0;
  }

  .row {
    display: contents;
  }

  dt,
  dd {
    display: flex;
    align-items: center;
    height: var(--kv-row-h);
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
    white-space: nowrap;
  }

  dd {
    margin: 0;
    min-width: 0;
  }
</style>
