<script lang="ts">
  /**
   * 오버레이 층 — 스택(드로어 → 모달 → 팝오버)과 툴팁 하나를 그린다. 팝오버는 바깥을 누르면 닫힌다.
   */
  import CommandPalette from './CommandPalette.svelte';
  import { overlays } from './overlay.svelte';
  import CautionDrawer from './overlays/CautionDrawer.svelte';
  import IndexPopover from './overlays/IndexPopover.svelte';
  import MoreSheet from './overlays/MoreSheet.svelte';
  import SafetyDrawer from './overlays/SafetyDrawer.svelte';
  import SymbolDrawer from './overlays/SymbolDrawer.svelte';
  import SearchPanel from './SearchPanel.svelte';
  import { TOOLTIP_ID, tooltip } from './tooltip.svelte';

  function onPointerDown(event: PointerEvent) {
    const top = overlays.top;
    if (!top || top.kind !== 'popover') return;
    const target = event.target instanceof Element ? event.target : null;
    if (target?.closest('[data-overlay]')) return;
    overlays.close(top.id, false);
  }

  let tipWidth = $state(0);

  const tipPos = $derived.by(() => {
    const r = tooltip.rect;
    if (!r) return null;
    const vw = window.innerWidth;
    const below = r.bottom + 8;
    const top = below + 60 > window.innerHeight ? r.top - 8 : below;
    const half = tipWidth / 2;
    const left = Math.min(Math.max(8 + half, r.left + r.width / 2), vw - 8 - half);
    return { top, left, above: top < r.top };
  });
</script>

<svelte:window onpointerdown={onPointerDown} />

{#each overlays.stack as entry (entry.id)}
  {#if entry.content.type === 'palette'}
    <SearchPanel {entry}>
      <CommandPalette {entry} />
    </SearchPanel>
  {:else if entry.content.type === 'symbol'}
    <SymbolDrawer {entry} market={entry.content.market} code={entry.content.code} />
  {:else if entry.content.type === 'caution'}
    <CautionDrawer {entry} focus={entry.content.focus} />
  {:else if entry.content.type === 'safety'}
    <SafetyDrawer {entry} />
  {:else if entry.content.type === 'index'}
    <IndexPopover {entry} itemKey={entry.content.key} />
  {:else if entry.content.type === 'more'}
    <MoreSheet {entry} />
  {/if}
{/each}

<div
  id={TOOLTIP_ID}
  class="tooltip"
  class:above={tipPos?.above}
  role="tooltip"
  hidden={!tooltip.text || !tipPos}
  style:top={tipPos ? `${tipPos.top}px` : undefined}
  style:left={tipPos ? `${tipPos.left}px` : undefined}
  bind:offsetWidth={tipWidth}
>
  {tooltip.text ?? ''}
</div>

<style>
  .tooltip {
    position: fixed;
    z-index: var(--z-tooltip);
    max-width: min(360px, calc(100vw - 16px));
    padding: 6px 10px;
    translate: -50% 0;
    background: var(--s3);
    color: var(--ink);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    box-shadow: var(--shadow-overlay);
    font-size: var(--fs-13);
    line-height: 1.45;
    pointer-events: none;
    white-space: normal;
  }

  .tooltip.above {
    translate: -50% -100%;
  }

  .tooltip[hidden] {
    display: none;
  }
</style>
