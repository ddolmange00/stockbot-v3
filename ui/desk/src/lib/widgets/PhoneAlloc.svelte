<script lang="ts" module>
  export interface AllocItem {
    key: string;
    label: string;
    /** 0–100. */
    pct: number;
    /** 범례 이름 옆 작은 보조(예: "3종목"). */
    aside?: string | null;
    /** 오른쪽 숫자(이미 화면 말 — 없으면 pct 를 % 로). */
    value?: string | null;
  }
</script>

<script lang="ts">
  /**
   * 폰 비중 — 칸 나눈 막대 하나 + 범례 줄(칸 색 · 이름 · 개수 · 비중). 10-27 폰 시안 ← Portfolio Allocation(Dribbble 26806380).
   * 칸 색은 무채색 계단(잉크 → 바탕, 테마 따라감) — 색은 의미에만 쓴다(§9 077). 비중 · 개수는 생산자 값 그대로.
   */
  let { items, label, onpick }: { items: AllocItem[]; label: string; onpick?: (key: string) => void } = $props();
  /** 무채색 계단 — 잉크 비율(%) — 일곱 칸을 넘으면 마지막 단계를 되풀이. */
  const STEPS = [100, 78, 60, 46, 34, 24, 16];
  const shade = (i: number) => `color-mix(in oklab, var(--ink) ${STEPS[Math.min(i, STEPS.length - 1)]}%, var(--bg))`;
  const pctText = (p: number) => `${p.toFixed(1)}%`;
</script>

<div class="ph-alloc" role="group" aria-label={label}>
  <div class="bar" aria-hidden="true">
    {#each items as it, i (it.key)}
      {#if it.pct > 0}<i style:flex-grow={it.pct} style:background={shade(i)}></i>{/if}
    {/each}
  </div>
  {#each items as it, i (it.key)}
    {#if onpick}
      <button type="button" class="lg press" onclick={() => onpick(it.key)}>
        <i class="sw" style:background={shade(i)}></i><span class="n">{it.label}{#if it.aside}<span class="as">{it.aside}</span>{/if}</span><span class="p tnum">{it.value ?? pctText(it.pct)}</span>
      </button>
    {:else}
      <div class="lg">
        <i class="sw" style:background={shade(i)}></i><span class="n">{it.label}{#if it.aside}<span class="as">{it.aside}</span>{/if}</span><span class="p tnum">{it.value ?? pctText(it.pct)}</span>
      </div>
    {/if}
  {/each}
</div>

<style>
  .bar {
    display: flex;
    gap: 3px;
    height: 14px;
    margin: 4px 0 6px;
  }

  .bar i {
    flex-basis: 0;
    min-width: 4px;
    border-radius: 3px;
  }

  .lg {
    display: grid;
    grid-template-columns: 12px minmax(0, 1fr) auto;
    align-items: center;
    column-gap: 12px;
    width: 100%;
    min-height: 46px;
    padding: 0;
    border: 0;
    border-bottom: 1px solid var(--line);
    background: none;
    color: var(--ink);
    font: inherit;
    text-align: left;
  }

  button.lg {
    cursor: pointer;
  }

  .sw {
    width: 12px;
    height: 12px;
    border-radius: 3px;
  }

  .n {
    min-width: 0;
    font-size: 15px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .as {
    margin-left: 6px;
    font-size: 13px;
    font-weight: 400;
    color: var(--ink3);
  }

  .p {
    font-size: 16px;
    font-weight: 600;
  }
</style>
