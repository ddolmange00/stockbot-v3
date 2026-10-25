<script lang="ts">
  /**
   * 팝오버 — 앵커(요소 또는 누른 마우스 위치) 옆, 기본 320px, 바깥 클릭·Esc 로 닫힘(§4.5). 앵커 아래에 두고 자리가 없으면 위로
   * 뒤집는다. 앵커 쪽에서 자란다(transform-origin = 앵커, 0.96 + 투명 → 1 — motion.ts popoverMotion).
   */
  import type { Snippet } from 'svelte';
  import { popoverMotion } from './motion';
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
    if (!a) return { left: (vw - w) / 2, top: 80, w, origin: 'center top' };
    const left = Math.min(Math.max(8, a.left), vw - w - 8);
    const below = a.bottom + GAP;
    let top = below;
    if (height && below + height > vh - 8) {
      // 아래에 안 들어가면 위로, 위에도 안 들어가면(폰 — 앵커가 화면 가운데) 화면 안에 들도록 아래 끝에 붙인다(2026-09-28 폰 점검 —
      // 지수 팝오버 아랫줄이 화면 밖으로 잘림).
      const above = a.top - GAP - height;
      top = above > 8 ? above : Math.max(8, vh - 8 - height);
    }
    const ox = Math.min(Math.max(0, a.left + a.width / 2 - left), w);
    return { left, top, w, origin: `${ox}px ${top >= a.bottom ? '0' : '100%'}` };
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
  style:transform-origin={pos.origin}
  style:visibility={height ? 'visible' : 'hidden'}
  bind:offsetHeight={height}
  use:trapFocus
  transition:popoverMotion|global={{ origin: pos.origin }}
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
    border: 1px solid var(--line);
    border-radius: 10px;
    box-shadow: var(--shadow-overlay);
    outline: none;
  }
</style>
