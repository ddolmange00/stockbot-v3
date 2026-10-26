<script lang="ts" generics="T extends string">
  /**
   * 세그먼트 선택 — 칸 폭이 같고, 고른 칸 뒤 밝은 면이 미끄러진다(탭과 같은 SlideIndicator · Spring — 데스크 선택 표시는 하나).
   * 고른 칸 글자 = 잉크 + 600(탭과 같은 말). 하나만 고르는 단추 묶음(aria-pressed). `off` = 고를 수 없는 칸(툴팁 = 까닭).
   */
  import { tip } from '../shell/tooltip.svelte';
  import SlideIndicator from './SlideIndicator.svelte';

  let {
    label,
    options,
    value,
    onchange,
  }: {
    label: string;
    options: readonly { id: T; label: string; off?: string | null }[];
    value: T;
    onchange: (id: T) => void;
  } = $props();

  const refs: Record<string, HTMLButtonElement | null> = $state({});
  const target = $derived(refs[value] ?? null);
</script>

<div class="seg" role="group" aria-label={label} style:--n={options.length}>
  <SlideIndicator {target} variant="pill" />
  {#each options as o (o.id)}
    <button
      type="button"
      class="press"
      aria-pressed={o.id === value}
      disabled={!!o.off}
      use:tip={o.off ?? null}
      bind:this={refs[o.id]}
      onclick={() => onchange(o.id)}>{o.label}</button
    >
  {/each}
</div>

<style>
  /* TERDIEN 시안 .seg — 테두리 없는 옅은 면(--s2) 위에 고른 칸만 밝은 면(--s1). 1fr 칸 = 가장 긴 이름 폭으로 모두 같다. */
  .seg {
    position: relative;
    display: inline-grid;
    grid-template-columns: repeat(var(--n), minmax(44px, 1fr));
    gap: 2px;
    padding: 2px;
    border-radius: var(--r-ctl);
    background: var(--s2);
  }

  button {
    position: relative;
    z-index: 1;
    height: 28px;
    padding: 0 10px;
    border-radius: var(--r-chip);
    font-size: 12.5px;
    color: var(--ink2);
    white-space: nowrap;
    transition:
      color var(--dur-hover) var(--ease-color),
      transform var(--dur-press) var(--ease-out);
  }

  @media (hover: hover) and (pointer: fine) {
    button:hover:not(:disabled) {
      color: var(--ink);
    }
  }

  /* 선택 = 밝은 면 + 잉크 + 굵기(색에만 기대지 않는다 — §15 검수 반영). */
  button[aria-pressed='true'] {
    color: var(--ink);
    font-weight: 600;
  }

  button:disabled {
    color: var(--ink3);
    opacity: 0.6;
  }

  /* 폰: 누르는 자리 44px(단추 자체 — 묶음 여백은 눌리지 않는다). */
  @media (max-width: 760px) {
    button {
      height: 44px;
      font-size: var(--fs-13);
    }
  }
</style>
