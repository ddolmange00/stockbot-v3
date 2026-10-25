<script lang="ts" generics="T extends string">
  /**
   * 탭 — 데스크의 탭 선택 표시는 이것 하나(브리핑 서브탭 · 종목 위 고정 탭 · 차트 봉 단위). 고른 칸 = 잉크 + 600 + 아래 2px 밑줄,
   * 밑줄은 칸 사이를 미끄러진다(SlideIndicator · Spring). 주소가 있는 칸(`href`)은 링크(aria-current), 없는 칸은 단추(aria-pressed).
   * `href === null` 이면 아직 갈 수 없는 칸(흐림, 툴팁 = `off`). `wrap` = 폰에서 칸이 넘치면 다음 줄로(밑줄도 따라간다).
   */
  import { tip } from '../shell/tooltip.svelte';
  import SlideIndicator from './SlideIndicator.svelte';

  type Item = { id: T; label: string; href?: string | null; off?: string | null };

  let {
    label,
    items,
    current,
    onselect,
    wrap = false,
    size = 'md',
  }: {
    label: string;
    items: readonly Item[];
    current: T;
    /** 단추 칸을 눌렀을 때(링크 칸은 주소 이동이라 부르지 않는다). */
    onselect?: (id: T) => void;
    wrap?: boolean;
    /** md = 서브탭 줄(40px) · sm = 도구줄 안(34px). */
    size?: 'md' | 'sm';
  } = $props();

  const refs: Record<string, HTMLElement | null> = $state({});
  const target = $derived(refs[current] ?? null);
</script>

<nav class="tabs {size}" class:wrap aria-label={label}>
  <ul>
    {#each items as t (t.id)}
      {@const on = t.id === current}
      <li>
        {#if t.href}
          <a class="tab press" href={t.href} aria-current={on ? 'page' : undefined} bind:this={refs[t.id]}>{t.label}</a>
        {:else if t.href === null || t.off}
          <span class="tab off" aria-disabled="true" use:tip={t.off ?? null} bind:this={refs[t.id]}>{t.label}</span>
        {:else}
          <button type="button" class="tab press" aria-pressed={on} bind:this={refs[t.id]} onclick={() => onselect?.(t.id)}>{t.label}</button>
        {/if}
      </li>
    {/each}
    <SlideIndicator {target} variant="line" memory={label} />
  </ul>
</nav>

<style>
  .tabs {
    min-width: 0;
  }

  ul {
    position: relative;
    display: flex;
    min-width: 0;
    overflow-x: auto;
    scrollbar-width: none;
  }

  ul::-webkit-scrollbar {
    display: none;
  }

  .tab {
    display: inline-flex;
    align-items: center;
    height: var(--subtab-h);
    padding: 0 14px;
    white-space: nowrap;
    font-size: var(--fs-body);
    color: var(--ink2);
    transition:
      color var(--dur-hover) var(--ease-color),
      transform var(--dur-press) var(--ease-out);
  }

  .sm .tab {
    height: 34px;
    padding: 0 10px;
    font-size: var(--fs-13);
  }

  @media (hover: hover) and (pointer: fine) {
    a.tab:hover,
    button.tab:hover {
      color: var(--ink);
    }
  }

  .tab[aria-current='page'],
  .tab[aria-pressed='true'] {
    color: var(--ink);
    font-weight: 600;
  }

  .off {
    color: var(--ink3);
    cursor: not-allowed;
  }

  @media (max-width: 760px) {
    /* 폰: 넘치면 다음 줄로(가로로 밀어 끝 칸이 잘리지 않게 — 2026-09-28 폰 점검). 누르는 자리는 44px. */
    .wrap ul {
      flex-wrap: wrap;
      overflow-x: visible;
    }

    .tab {
      padding: 0 10px;
      font-size: var(--fs-13);
      min-height: 44px;
    }

    .sm .tab {
      min-height: 44px;
    }
  }
</style>
