<script lang="ts">
  /**
   * 지표 창(정민님 10-19 확정 시안 — 대화상자 720): 머리(지표 · 켜짐 수 · 종목 · 봉 단위) · 찾기 + 보기[전체 · 켜진 것] ·
   * 묶음(셋업 · 구조 → 가격대 → 추세 · 밴드 → 보조 지표, 접기) · 줄마다 이름 · 인자 · 스위치 · 바닥(켜짐 · 닫기).
   * 설명 문장은 줄의 툴팁. 값이 없는 겹침은 끌 수 없게 두고 서버 사유를 툴팁에(줄에는 '값 없음').
   * 네이티브 <dialog>(포커스 가두기·Esc 닫기·배경 클릭 닫기) — 차트 위 칸이 잘려도 창은 잘리지 않는다.
   * 2026-10-25(정민님 "지표 버튼 누르면 바로 넘어가야지"): 차트의 [지표]가 이 창을 바로 연다 — 펼침 줄에 있던 표시 칩(지표 묶음 · 장외 ·
   * 앵커 VWAP · 사실 아이콘)은 찾기 줄 아래 `extras` 한 줄로 들어온다.
   */
  import type { Snippet } from 'svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { INDICATOR_GROUPS, type IndicatorGroup, type IndicatorItem, type OverlayKey } from './chartLegend';
  import ObserveMark from '../../widgets/state/ObserveMark.svelte';
  import { OBSERVE_SR, observeOnly } from '../../widgets/state/observe';

  let {
    open = $bindable(false),
    items,
    ontoggle,
    context = null,
    extras,
  }: {
    open?: boolean;
    items: readonly IndicatorItem[];
    ontoggle: (key: OverlayKey) => void;
    /** 머리의 `종목 · 봉 단위` — 주는 부모만. */
    context?: string | null;
    /** 차트 표시 칩 한 줄(부모 차트가 그린다) — 찾기 줄 아래. */
    extras?: Snippet;
  } = $props();

  let view = $state<'all' | 'on'>('all');
  let query = $state('');
  let closed = $state<ReadonlySet<IndicatorGroup>>(new Set());
  let dlg: HTMLDialogElement;
  let search: HTMLInputElement;

  const isOn = (it: IndicatorItem) => it.on && !it.off;
  const q = $derived(query.trim().toLowerCase());
  const hit = (it: IndicatorItem) => (!q || `${it.label} ${it.param} ${it.desc}`.toLowerCase().includes(q)) && (view === 'all' || isOn(it));
  const groups = $derived(
    INDICATOR_GROUPS.map((g) => {
      const all = items.filter((it) => it.group === g.name);
      return { ...g, items: all.filter(hit), on: all.filter(isOn).length, total: all.length, open: !closed.has(g.name) || !!q };
    }).filter((g) => g.items.length > 0),
  );
  const onCount = $derived(items.filter(isOn).length);

  function fold(name: IndicatorGroup) {
    const next = new Set(closed);
    if (next.has(name)) next.delete(name);
    else next.add(name);
    closed = next;
  }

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
      <span class="count">{onCount}</span>
      {#if context}<span class="ctx">{context}</span>{/if}
      <button type="button" class="x" aria-label="닫기 Esc" onclick={() => (open = false)}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" /></svg>
      </button>
    </header>
    <div class="tools">
      <label class="search">
        <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><circle cx="11" cy="11" r="7" /><path d="M20 20l-3.5-3.5" /></svg>
        <input bind:this={search} bind:value={query} type="search" placeholder="지표 찾기 · RSI, 매물대, VWAP" aria-label="지표 찾기" />
      </label>
      <div class="views" role="group" aria-label="보기">
        <button type="button" class="chip" aria-pressed={view === 'all'} onclick={() => (view = 'all')}>전체</button>
        <button type="button" class="chip" aria-pressed={view === 'on'} onclick={() => (view = 'on')}>켜진 것</button>
      </div>
    </div>
    {#if extras}<div class="extras" role="group" aria-label="차트 표시">{@render extras()}</div>{/if}
    <div class="list">
      {#each groups as g (g.name)}
        <section aria-label={g.name}>
          <button type="button" class="gh" aria-expanded={g.open} onclick={() => fold(g.name)}>
            <svg class="chev" class:open={g.open} width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
            <span class="gn">{g.name}</span>
            <span class="gc">{g.on} / {g.total}</span>
            <span class="gw">{g.place}</span>
          </button>
          {#if g.open}
            {#each g.items as it (it.key)}
              <div class="it" class:off={!!it.off} use:tip={it.off ?? it.desc}>
                <span class="nm">{it.label} <ObserveMark code={it.observe} passive /></span>
                <span class="pm">{it.off ? '값 없음' : it.param}</span>
                <button
                  type="button"
                  role="switch"
                  class="sw"
                  aria-checked={isOn(it)}
                  disabled={!!it.off}
                  aria-label={`${it.label} ${isOn(it) ? '끄기' : '켜기'}${it.off ? ` — ${it.off}` : ''}${observeOnly(it.observe) ? ` · ${OBSERVE_SR}` : ''}`}
                  onclick={() => ontoggle(it.key)}><i></i></button
                >
              </div>
            {/each}
          {/if}
        </section>
      {:else}
        <p class="none">맞는 지표 0 · <button type="button" class="link" onclick={() => ((query = ''), (view = 'all'))}>전체 {items.length}</button></p>
      {/each}
    </div>
    <footer>
      <span>켜짐 {onCount} / {items.length}</span>
      <button type="button" class="close" onclick={() => (open = false)}>닫기</button>
    </footer>
  </div>
</dialog>

<style>
  .dlg {
    width: min(720px, calc(100vw - 32px));
    height: min(760px, calc(100dvh - 64px));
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
      transform: translateY(12px) scale(0.98);
    }
  }

  :global(:root[data-motion='reduce']) .dlg[open] {
    animation: none;
  }

  .in {
    display: grid;
    grid-template-rows: auto auto minmax(0, 1fr) auto;
    height: 100%;
  }

  header {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 14px 16px 10px;
  }

  h2 {
    margin: 0;
    font-size: var(--fs-16);
    font-weight: 700;
  }

  .count,
  .ctx {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .count,
  .gc,
  footer {
    font-family: var(--f-mono);
    font-variant-numeric: tabular-nums;
  }

  .x {
    width: 32px;
    height: 32px;
    margin-left: auto;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 6px;
    background: none;
    color: var(--ink2);
    cursor: pointer;
  }

  .x:hover {
    background: var(--s2);
    color: var(--ink);
  }

  .tools {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
    padding: 0 16px 10px;
    border-bottom: 1px solid var(--line);
  }

  .extras {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
    padding: 8px 16px;
    border-bottom: 1px solid var(--line);
  }

  .search {
    flex: 1 1 260px;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 36px;
    padding: 0 12px;
    border-radius: 8px;
    background: var(--s2);
    color: var(--ink3);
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

  .views {
    display: flex;
    gap: 2px;
  }

  .chip {
    height: 30px;
    padding: 0 12px;
    border: 0;
    border-radius: 999px;
    background: none;
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink2);
    cursor: pointer;
  }

  .chip[aria-pressed='true'] {
    background: var(--ink);
    color: var(--bg);
    font-weight: 600;
  }

  .list {
    min-height: 0;
    overflow-y: auto;
    padding: 4px 16px 8px;
  }

  section {
    margin-top: 10px;
  }

  .gh {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 4px 0 6px;
    border: 0;
    border-bottom: 1px solid var(--line2);
    background: none;
    font: inherit;
    color: var(--ink);
    text-align: left;
    cursor: pointer;
  }

  .chev {
    transition: transform var(--dur-drawer) var(--ease);
  }

  .chev.open {
    transform: rotate(90deg);
  }

  .gn {
    font-size: var(--fs-14);
    font-weight: 700;
  }

  .gc,
  .gw {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .gw {
    margin-left: auto;
  }

  .it {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    align-items: center;
    gap: 14px;
    min-height: 40px;
    border-bottom: 1px solid var(--line);
  }

  .nm {
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .it.off .nm {
    color: var(--ink3);
  }

  .pm {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .sw {
    position: relative;
    width: 34px;
    height: 20px;
    padding: 0;
    border: 0;
    border-radius: 999px;
    background: var(--line2);
    cursor: pointer;
    transition: background-color var(--dur-hover) var(--ease);
  }

  .sw i {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: var(--s1);
    transition: transform var(--dur-hover) var(--ease);
  }

  .sw[aria-checked='true'] {
    background: var(--ink);
  }

  .sw[aria-checked='true'] i {
    transform: translateX(14px);
  }

  .sw:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .sw:focus-visible,
  .chip:focus-visible,
  .gh:focus-visible,
  .x:focus-visible,
  .close:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .none {
    padding: 28px 0;
    text-align: center;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .link {
    border: 0;
    background: none;
    font: inherit;
    color: inherit;
    text-decoration: underline;
    cursor: pointer;
  }

  footer {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 16px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .close {
    margin-left: auto;
    height: 34px;
    padding: 0 18px;
    border: 0;
    border-radius: 8px;
    background: var(--ink);
    color: var(--bg);
    font: inherit;
    font-family: var(--f-sans);
    font-size: var(--fs-13);
    font-weight: 600;
    cursor: pointer;
  }

  @media (prefers-reduced-motion: reduce) {
    .dlg[open] {
      animation: fade 150ms linear;
    }

    .chev,
    .sw,
    .sw i {
      transition: none;
    }
  }

  @keyframes fade {
    from {
      opacity: 0;
    }
  }
</style>
