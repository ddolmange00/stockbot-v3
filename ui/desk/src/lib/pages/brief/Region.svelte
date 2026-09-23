<script lang="ts">
  /**
   * 목록·본문 칸 — 계약 전·로딩 = 골격(children). 계약 뒤 비어 있으면 같은 높이 자리에 백엔드 blank_reason 원문과
   * 다음 갱신 예정(§4.6 비어 있음). 높이(내용 상자)를 골격과 같게 두어 골격 → 빈 상태로 바뀌어도 아래가 움직이지 않는다.
   */
  import type { Snippet } from 'svelte';
  import Blank from '../../widgets/state/Blank.svelte';

  let {
    minHeight,
    blank = null,
    children,
  }: {
    /** 골격과 같은 높이(토큰 계산식) — 내용 상자 기준. */
    minHeight: string;
    /** 계약의 빈 상태 — 배선 뒤에 넘긴다. null = 골격(또는 값). */
    blank?: { reason: string | null; next: string | null } | null;
    children: Snippet;
  } = $props();
</script>

<div class="region" style:min-height={minHeight}>
  {#if blank}
    <div class="empty"><Blank reason={blank.reason} next={blank.next} /></div>
  {:else}
    {@render children()}
  {/if}
</div>

<style>
  .region {
    box-sizing: content-box;
    display: grid;
    align-content: start;
    min-width: 0;
    padding: 4px 12px;
    background: var(--s1);
    border: 1px solid var(--line);
    border-radius: var(--r-panel);
  }

  .empty {
    display: grid;
    place-items: center;
    min-height: inherit;
  }
</style>
