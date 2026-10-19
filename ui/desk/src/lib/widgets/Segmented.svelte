<script lang="ts" generics="T extends string">
  /**
   * 세그먼트 선택 — 칸 폭이 같고 선택 표시가 미끄러진다(§9 001 "미끄러지는 선택 표시", transform 만 · 180ms).
   * 하나만 고르는 단추 묶음(aria-pressed). 모션 줄이기면 base.css 가 전환을 0초로 만든다.
   */
  let {
    label,
    options,
    value,
    onchange,
  }: {
    label: string;
    options: readonly { id: T; label: string }[];
    value: T;
    onchange: (id: T) => void;
  } = $props();

  const index = $derived(Math.max(0, options.findIndex((o) => o.id === value)));
</script>

<div class="seg" role="group" aria-label={label} style:--n={options.length} style:--i={index}>
  <span class="thumb" aria-hidden="true"></span>
  {#each options as o (o.id)}
    <button type="button" aria-pressed={o.id === value} onclick={() => onchange(o.id)}>{o.label}</button>
  {/each}
</div>

<style>
  /* TERDIEN 시안 .seg — 테두리 없는 옅은 면(--s2) 위에 고른 칸만 밝은 면(--s1)이 미끄러진다. */
  .seg {
    position: relative;
    display: inline-grid;
    /* 1fr 칸은 가장 긴 이름 폭으로 모두 같아진다(선택 표시 폭 = 100% / n). */
    grid-template-columns: repeat(var(--n), minmax(44px, 1fr));
    gap: 2px;
    padding: 2px;
    border-radius: var(--r-ctl);
    background: var(--s2);
  }

  .thumb {
    position: absolute;
    top: 2px;
    bottom: 2px;
    left: 2px;
    width: calc((100% - 4px - (var(--n) - 1) * 2px) / var(--n));
    border-radius: var(--r-chip);
    background: var(--s1);
    box-shadow: 0 0 0 1px var(--line);
    transform: translateX(calc(var(--i) * (100% + 2px)));
    transition: transform var(--dur-tab) var(--ease);
  }

  button {
    position: relative;
    height: 26px;
    padding: 0 10px;
    border-radius: var(--r-chip);
    font-size: 12.5px;
    color: var(--ink2);
    white-space: nowrap;
    transition: color var(--dur-hover) var(--ease);
  }

  button:hover {
    color: var(--ink);
  }

  /* 선택 = 밝은 면 + 잉크 + 굵기(색에만 기대지 않는다 — §15 검수 반영). */
  button[aria-pressed='true'] {
    color: var(--ink);
    font-weight: 600;
  }
</style>
