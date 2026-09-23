<script lang="ts">
  /** 문단 골격 — 줄 높이 = --line-row-h. 줄 길이만 조금씩 다르게(문장처럼), 값은 없다. */
  import Skeleton from '../state/Skeleton.svelte';

  let { lines }: { lines: number } = $props();

  const WIDTHS = ['96%', '88%', '92%', '72%', '84%', '64%'];
  const slots = $derived(Array.from({ length: lines }, (_, i) => i));
</script>

<div class="lines" aria-hidden="true">
  {#each slots as i (i)}
    <span class="line"><Skeleton width={WIDTHS[i % WIDTHS.length]} height="12px" /></span>
  {/each}
</div>

<style>
  .lines {
    display: grid;
  }

  .line {
    display: flex;
    align-items: center;
    height: var(--line-row-h);
  }
</style>
