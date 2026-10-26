<script lang="ts" module>
  export interface Tile {
    key: string;
    label: string;
    /** 값(화면 말) — 없으면 null(타일은 `note` 를 값 자리에). */
    value: string | null;
    tone?: 'up' | 'down' | null;
    /** 값 아래 등락(▲ +0.60%) — 색은 `tone`. */
    change?: string | null;
    /** 맨 아래 작은 글(마감 · 지연 · 기준). */
    note?: string | null;
    /** 화면 낭독용. */
    aria?: string | null;
    /** 한 줄 전체를 쓰는 타일(맨 끝 — 홀수 칸이 혼자 남지 않게). */
    wide?: boolean;
    onopen?: () => void;
  }
</script>

<script lang="ts">
  /**
   * 폰 지수 · 시세 타일 2열(10-27 폰 시안 문법 ← Nerve 지수 칸 · Finvest 관심 칸): 이름 위 · 큰 값(등락 색) · 등락 · 상태.
   * 한 줄에 하나씩 늘어놓던 지수 행을 두 칸씩 접어 첫 화면을 줄인다. 값 · 등락은 서버 값을 글자로 옮긴 것.
   */
  let { tiles, label }: { tiles: Tile[]; label: string } = $props();
</script>

<div class="ph-tiles" role="group" aria-label={label}>
  {#each tiles as t (t.key)}
    {#if t.onopen}
      <button type="button" class="t press" class:wide={t.wide} aria-label={t.aria ?? t.label} onclick={t.onopen}>{@render body(t)}</button>
    {:else}
      <div class="t" class:wide={t.wide} aria-label={t.aria ?? t.label}>{@render body(t)}</div>
    {/if}
  {/each}
</div>

{#snippet body(t: Tile)}
  <span class="k">{t.label}</span>
  {#if t.value !== null}
    <span class="v tnum" class:up={t.tone === 'up'} class:down={t.tone === 'down'}>{t.value}</span>
  {:else}
    <span class="v none">—</span>
  {/if}
  {#if t.change}<span class="c tnum" class:up={t.tone === 'up'} class:down={t.tone === 'down'}>{t.change}</span>{/if}
  {#if t.note}<span class="n">{t.note}</span>{/if}
{/snippet}

<style>
  .ph-tiles {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    border-top: 1px solid var(--line);
  }

  .t {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    padding: 12px 0 12px 14px;
    border: 0;
    border-bottom: 1px solid var(--line);
    border-left: 1px solid var(--line);
    background: none;
    color: var(--ink);
    font: inherit;
    text-align: left;
  }

  .t:nth-child(2n + 1) {
    padding-left: 0;
    border-left: 0;
  }

  .t.wide {
    grid-column: 1 / -1;
    padding-left: 0;
    border-left: 0;
  }

  button.t {
    cursor: pointer;
  }

  .k {
    font-size: 13px;
    color: var(--ink3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .v {
    font-size: 21px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .v.none {
    color: var(--ink3);
  }

  .c {
    font-size: 13px;
    color: var(--ink2);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .n {
    font-size: 12px;
    color: var(--ink3);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
