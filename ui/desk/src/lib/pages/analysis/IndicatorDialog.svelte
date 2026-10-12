<script lang="ts">
  /**
   * 지표 창(트레이딩뷰 [지표] 와 같은 자리 — 2026-10-07 대표님 A안). 차트 도구줄의 [지표] 가 연다.
   * 검색 + 묶음(전체 · 가격선 · 레벨 · 구조) + 켜고 끄는 스위치. 값이 없는 겹침은 끌 수 없게 두고 서버 사유를 그 자리에 쓴다.
   * 네이티브 <dialog>(포커스 가두기·Esc 닫기·배경 클릭 닫기) — 차트 위 칸이 잘려도 창은 잘리지 않는다.
   */
  import type { IndicatorGroup, IndicatorItem, OverlayKey } from './chartLegend';
  import ObserveMark from '../../widgets/state/ObserveMark.svelte';
  import { OBSERVE_SR, observeOnly } from '../../widgets/state/observe';

  let { open = $bindable(false), items, ontoggle }: { open?: boolean; items: readonly IndicatorItem[]; ontoggle: (key: OverlayKey) => void } = $props();

  const GROUPS: readonly ('전체' | IndicatorGroup)[] = ['전체', '가격선', '레벨', '구조', '아래 칸'];
  let group = $state<'전체' | IndicatorGroup>('전체');
  let query = $state('');
  let dlg: HTMLDialogElement;
  let search: HTMLInputElement;

  const shown = $derived(
    items.filter((it) => (group === '전체' || it.group === group) && (!query.trim() || `${it.label} ${it.desc}`.toLowerCase().includes(query.trim().toLowerCase()))),
  );
  const onCount = $derived(items.filter((it) => it.on && !it.off).length);

  $effect(() => {
    if (!dlg) return;
    if (open && !dlg.open) {
      dlg.showModal();
      queueMicrotask(() => search?.focus());
    } else if (!open && dlg.open) dlg.close();
  });

  function backdrop(e: MouseEvent) {
    if (e.target === dlg) open = false;
  }
</script>

<dialog bind:this={dlg} class="dlg" aria-labelledby="ind-title" onclose={() => (open = false)} onclick={backdrop}>
  <div class="in">
    <header>
      <h2 id="ind-title">지표</h2>
      <span class="count">켜짐 {onCount}</span>
      <button type="button" class="x" aria-label="닫기" onclick={() => (open = false)}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" /></svg>
      </button>
    </header>
    <label class="search">
      <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" aria-hidden="true"><circle cx="11" cy="11" r="6.5" /><path d="m20 20-4-4" /></svg>
      <input bind:this={search} bind:value={query} type="search" placeholder="지표 검색" aria-label="지표 검색" />
    </label>
    <div class="body">
      <div class="cats" role="tablist" aria-label="지표 묶음">
        {#each GROUPS as g (g)}
          <button type="button" role="tab" class="cat" class:on={group === g} aria-selected={group === g} onclick={() => (group = g)}>{g}</button>
        {/each}
      </div>
      <ul class="list" role="list">
        {#each shown as it (it.key)}
          <li>
            <button type="button" class="item" role="switch" aria-checked={it.on && !it.off} disabled={!!it.off} onclick={() => ontoggle(it.key)}
              aria-label={`${it.label} ${it.group} — ${it.off ?? it.desc}${observeOnly(it.observe) ? ` · ${OBSERVE_SR}` : ''}`}>
              <span class="txt">
                <span class="nm">{it.label} <span class="grp">{it.group}</span> <ObserveMark code={it.observe} passive /></span>
                <span class="ds">{it.off ?? it.desc}</span>
              </span>
              <span class="sw" class:on={it.on && !it.off} aria-hidden="true"></span>
            </button>
          </li>
        {:else}
          <li class="none">'{query}' 에 맞는 지표 없음</li>
        {/each}
      </ul>
    </div>
  </div>
</dialog>

<style>
  .dlg {
    width: min(620px, calc(100vw - 32px));
    height: min(520px, calc(100dvh - 64px));
    padding: 0;
    overflow: hidden;
    border: 1px solid var(--line2);
    border-radius: var(--r-overlay);
    background: var(--s1);
    color: var(--ink);
    box-shadow: var(--shadow-overlay);
  }

  .dlg[open] {
    animation: rise var(--dur-modal) var(--ease);
  }

  .dlg::backdrop {
    background: var(--scrim);
  }

  /* 위치만 움직인다 — 애니메이션이 멈춘 탭(숨은 탭·모션 정지)에서도 창은 처음부터 보인다. */
  @keyframes rise {
    from {
      transform: translateY(8px) scale(0.985);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .dlg[open] {
      animation: none;
    }
  }

  :global(:root[data-motion='reduce']) .dlg[open] {
    animation: none;
  }

  .in {
    display: grid;
    grid-template-rows: auto auto minmax(0, 1fr);
    height: 100%;
  }

  header {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 14px 12px 10px 18px;
  }

  h2 {
    margin: 0;
    font-size: var(--fs-16);
    font-weight: 600;
  }

  .count {
    flex: 1;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .x {
    width: 36px;
    height: 36px;
    display: grid;
    place-items: center;
    border-radius: var(--r-chip);
    color: var(--ink2);
  }

  .x:hover {
    background: var(--s2);
    color: var(--ink);
  }

  .search {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 18px 12px;
    height: 40px;
    padding: 0 12px;
    border: 1px solid var(--line2);
    border-radius: 8px;
    color: var(--ink3);
  }

  .search:focus-within {
    border-color: var(--ink3);
  }

  .search input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: transparent;
    font: inherit;
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .body {
    display: grid;
    grid-template-columns: 132px minmax(0, 1fr);
    min-height: 0;
    border-top: 1px solid var(--line);
  }

  .cats {
    display: grid;
    align-content: start;
    gap: 2px;
    padding: 8px;
    border-right: 1px solid var(--line);
  }

  .cat {
    height: 36px;
    padding: 0 12px;
    border-radius: var(--r-panel);
    text-align: left;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .cat:hover {
    background: var(--s2);
  }

  .cat.on {
    background: var(--s2);
    color: var(--ink);
    font-weight: 600;
  }

  .list {
    margin: 0;
    padding: 6px 8px;
    list-style: none;
    overflow-y: auto;
  }

  .item {
    width: 100%;
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: 14px;
    padding: 9px 10px;
    border-radius: var(--r-panel);
    text-align: left;
  }

  .item:hover:not(:disabled) {
    background: var(--s2);
  }

  .item:disabled {
    cursor: not-allowed;
  }

  .item:disabled .nm {
    color: var(--ink3);
  }

  .txt {
    display: grid;
    gap: 2px;
    min-width: 0;
  }

  .nm {
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .grp {
    margin-left: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .ds {
    font-size: var(--fs-12);
    line-height: 1.5;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .sw {
    position: relative;
    width: 32px;
    height: 18px;
    border-radius: 999px;
    background: var(--line2);
    transition: background var(--dur-hover) var(--ease);
  }

  .sw::after {
    content: '';
    position: absolute;
    top: 2px;
    left: 2px;
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background: var(--s1);
    transition: transform var(--dur-hover) var(--ease);
  }

  .sw.on {
    background: var(--ink);
  }

  .sw.on::after {
    transform: translateX(14px);
  }

  .none {
    padding: 16px 10px;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  @media (max-width: 560px) {
    .body {
      grid-template-columns: minmax(0, 1fr);
    }

    .cats {
      grid-auto-flow: column;
      overflow-x: auto;
      border-right: 0;
      border-bottom: 1px solid var(--line);
    }
  }
</style>
