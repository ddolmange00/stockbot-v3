<script lang="ts">
  /**
   * 팝오버 — 앵커(요소 또는 누른 마우스 위치) 옆, 기본 320px, 바깥 클릭·Esc 로 닫힘(§4.5). 앵커 아래에 두고 자리가 없으면 위로
   * 뒤집는다.
   */
  import type { Snippet } from 'svelte';
  import { fadeMotion } from './motion';
  import { trapFocus, type OverlayEntry } from './overlay.svelte';

  let {
    entry,
    label,
    width = 320,
    children,
  }: { entry: OverlayEntry; label: string; width?: number; children: Snippet } = $props();

  const GAP = 8;
  let height = $state(0);

  const pos = $derived.by(() => {
    const a = entry.anchor;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const w = Math.min(width, vw - 16);
    if (!a) return { left: (vw - w) / 2, top: 80, w };
    const left = Math.min(Math.max(8, a.left), vw - w - 8);
    const below = a.bottom + GAP;
    const top = height && below + height > vh - 8 && a.top - GAP - height > 8 ? a.top - GAP - height : below;
    return { left, top, w };
  });
</script>

<div
  class="pop"
  role="dialog"
  aria-modal="false"
  aria-label={label}
  tabindex="-1"
  data-overlay
  style:left="{pos.left}px"
  style:top="{pos.top}px"
  style:width="{pos.w}px"
  style:visibility={height ? 'visible' : 'hidden'}
  bind:offsetHeight={height}
  use:trapFocus
  transition:fadeMotion|global={{ duration: 120 }}
>
  {@render children()}
</div>

<style>
  .pop {
    position: fixed;
    z-index: var(--z-popover);
    max-height: min(70vh, 520px);
    overflow-y: auto;
    padding: 12px;
    background: var(--s1);
    border: 1px solid var(--line2);
    border-radius: var(--r-panel);
    box-shadow: var(--shadow-overlay);
    outline: none;
  }
</style>
