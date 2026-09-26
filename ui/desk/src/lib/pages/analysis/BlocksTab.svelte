<script lang="ts">
  /**
   * 생산자 구획 여러 개를 차례로(수급·가격 · 컨센서스 탭) — 구획마다 근거·건강·as-of·값(구조 렌더러) 또는 생산자 사유.
   * 국장·미장이 같은 배치 — 한쪽에 값이 없으면 그 시장 생산자의 사유 원문(예: "consensus provider not configured")이 칸을 채운다.
   */
  import type { Block } from '../../data/instrument';
  import BlockView from './BlockView.svelte';

  let { blocks }: { blocks: readonly { key: string; title: string; block: Block }[] } = $props();
</script>

<div class="stack">
  {#each blocks as b (b.key)}
    <BlockView block={b.block} title={b.title} />
  {/each}
</div>

<style>
  .stack {
    display: grid;
    gap: var(--sp-8);
  }
</style>
