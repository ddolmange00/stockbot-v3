<script lang="ts">
  /**
   * 피드 행 골격 — 행 = 시각·유형·출처 줄 · 제목 · 해석 한 줄(4단) · 종목 칩. 행 높이 = --feed-row-h.
   */
  import LoadingNote from '../state/LoadingNote.svelte';
  import Skeleton from '../state/Skeleton.svelte';

  let { rows, label = null, since = null }: { rows: number; label?: string | null; since?: number | null } = $props();

  const slots = $derived(Array.from({ length: rows }, (_, i) => i));
</script>

<div class="skw">
  <LoadingNote {label} {since} overlay />
<ul class="feed" aria-hidden="true">
  {#each slots as i (i)}
    <li class="item">
      <span class="meta"><Skeleton width="44px" height="10px" /><Skeleton width="36px" height="10px" /><Skeleton width="64px" height="10px" /></span>
      <Skeleton width={i % 2 ? '62%' : '74%'} height="14px" />
      <Skeleton width={i % 2 ? '88%' : '80%'} height="11px" />
      <span class="chips"><Skeleton width="56px" height="16px" /><Skeleton width="56px" height="16px" /></span>
    </li>
  {/each}
</ul>
</div>

<style>
  .skw {
    position: relative;
    min-width: 0;
  }

  .feed {
    display: grid;
  }

  .item {
    height: var(--feed-row-h);
    display: grid;
    grid-template-rows: 14px 18px 16px 18px;
    align-content: center;
    gap: 2px;
  }

  .item + .item {
    border-top: 1px solid var(--line);
  }

  .meta,
  .chips {
    display: flex;
    align-items: center;
    gap: 8px;
  }
</style>
