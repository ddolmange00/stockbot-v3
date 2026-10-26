<script lang="ts" module>
  export interface Stat {
    label: string;
    /** 이미 화면 말로 만든 숫자 — 값이 없으면 null(그 칸은 `why` 를 작게). */
    value: string | null;
    unit?: string | null;
    tone?: 'up' | 'down' | null;
    /** 값이 없을 때의 짧은 사유. */
    why?: string | null;
    /** 칸을 누르면 볼 원문 · 사유(툴팁). */
    hint?: string | null;
    /** 칸을 누르면 여는 세부(시트) — 없으면 누를 수 없는 칸. */
    onopen?: () => void;
  }
</script>

<script lang="ts">
  /**
   * 폰 숫자 칸 줄 — 같은 무게의 숫자 2–3개를 한 줄에(이름 위 · 숫자 아래, 칸 사이 가는 세로선). 10-27 폰 시안 ← Finvest 잔고 아래 칸.
   * 한 행에 숫자 하나씩 늘어놓던 판독(68px × n)을 한 줄로 접는다. 칸이 4개 이상이면 두 줄로 넘긴다.
   */
  import { tip } from '../shell/tooltip.svelte';

  let { stats, label }: { stats: Stat[]; label: string } = $props();
  const cols = $derived(Math.min(3, Math.max(1, stats.length)));
</script>

<div class="ph-stats" role="group" aria-label={label} style:--cols={cols}>
  {#each stats as s, i (i)}
    {#if s.onopen}
      <button type="button" class="c press" aria-label="{s.label} 자세히" onclick={s.onopen}>{@render cell(s)}</button>
    {:else}
      <div class="c" use:tip={s.value === null ? (s.why ?? s.hint ?? null) : (s.hint ?? null)}>{@render cell(s)}</div>
    {/if}
  {/each}
</div>

{#snippet cell(s: Stat)}
  <span class="k">{s.label}{#if s.onopen}<span class="go" aria-hidden="true"> ›</span>{/if}</span>
  {#if s.value !== null}
    <span class="v tnum" class:up={s.tone === 'up'} class:down={s.tone === 'down'} class:long={s.value.length + (s.unit?.length ?? 0) > 9}>{s.value}{#if s.unit}<small>{s.unit}</small>{/if}</span>
  {:else}
    <span class="why">{s.why ?? '값 없음'}</span>
  {/if}
{/snippet}

<style>
  .ph-stats {
    display: grid;
    grid-template-columns: repeat(var(--cols), minmax(0, 1fr));
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }

  .c {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
    padding: 12px 0 12px 14px;
    border: 0;
    border-left: 1px solid var(--line);
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
  }

  button.c {
    cursor: pointer;
  }

  .go {
    color: var(--ink3);
  }

  /* 줄마다 첫 칸은 왼쪽 선 · 안쪽 여백 없음. */
  .c:nth-child(3n + 1) {
    padding-left: 0;
    border-left: 0;
  }

  .c:nth-child(n + 4) {
    border-top: 1px solid var(--line);
  }

  .k {
    font-size: 12px;
    color: var(--ink3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .v {
    font-size: 18px;
    font-weight: 600;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* 원화 큰 금액(96,954,529원 — 열 자 이상)은 한 단계 작게 — 세 칸 줄에서 잘리지 않게. */
  .v.long {
    font-size: 15px;
  }

  .v small {
    margin-left: 3px;
    font-size: 12px;
    font-weight: 400;
    color: var(--ink3);
  }

  .v.up {
    color: var(--up);
  }

  .v.down {
    color: var(--down);
  }

  /* 빈 칸의 사유는 두 줄까지(긴 서버 문장이 칸을 세 줄로 늘이지 않게 — 전문은 칸의 시트 · 툴팁). */
  .why {
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    font-size: 12px;
    color: var(--ink3);
    line-height: 1.35;
  }
</style>
