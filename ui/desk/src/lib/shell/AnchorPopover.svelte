<script lang="ts">
  /**
   * 앵커 팝오버 — 누른 것(아이콘 · 칩 · 행) 바로 옆에 붙어 그 자리에서 자란다(transform-origin = 앵커 쪽, 0.96 + 투명 → 1, 160ms).
   * 오른쪽에 자리가 없으면 왼쪽, `side="below"` 면 아래(없으면 위). 한 번에 하나는 부모가 정한다(열린 것 하나만 그린다).
   * 닫힘: Esc · 바깥 누름 · 부모의 닫기. 나갈 때는 같은 길로 줄어든다. 문서 끝(body)으로 옮겨 그려 조상의 transform · overflow 에 갇히지 않는다.
   * 유리 = 기능층(팝오버)이라 허용 — 투명도 줄이기면 불투명.
   */
  import type { Snippet } from 'svelte';
  import { popoverMotion } from './motion';

  let {
    anchor,
    label,
    onclose,
    side = 'auto',
    width = 280,
    children,
  }: {
    /** 앵커 요소(바깥 누름 판정에서 빠진다) — 자리는 이 요소의 화면 사각형. */
    anchor: HTMLElement;
    label: string;
    onclose: () => void;
    side?: 'auto' | 'below';
    width?: number;
    children: Snippet;
  } = $props();

  const GAP = 8;
  let height = $state(0);
  let node = $state<HTMLDivElement | null>(null);
  // 앵커 자리는 열 때 한 번 잰다(차트가 움직이면 부모가 닫거나 다시 연다).
  const rect = $derived(anchor.getBoundingClientRect());

  const pos = $derived.by(() => {
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const w = Math.min(width, vw - 16);
    const h = height || 120;
    const cx = rect.left + rect.width / 2;
    const cy = rect.top + rect.height / 2;
    if (side === 'below' || vw < 520) {
      const left = Math.min(Math.max(8, cx - w / 2), vw - w - 8);
      const below = rect.bottom + GAP;
      const top = below + h <= vh - 8 ? below : Math.max(8, rect.top - GAP - h);
      const fromTop = top >= rect.bottom;
      return { left, top, w, origin: `${cx - left}px ${fromTop ? 0 : h}px` };
    }
    const right = rect.right + GAP;
    const toRight = right + w <= vw - 8;
    const left = toRight ? right : Math.max(8, rect.left - GAP - w);
    const top = Math.min(Math.max(8, cy - 24), vh - h - 8);
    return { left, top, w, origin: `${toRight ? 0 : w}px ${cy - top}px` };
  });

  function portal(el: HTMLElement) {
    document.body.appendChild(el);
    return { destroy: () => el.remove() };
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.stopPropagation();
      onclose();
      anchor.focus({ preventScroll: true });
    }
  }

  function onDown(e: PointerEvent) {
    const t = e.target as Node | null;
    if (!t || node?.contains(t) || anchor.contains(t)) return;
    onclose();
  }
</script>

<svelte:window onkeydown={onKey} onpointerdown={onDown} onresize={onclose} onscroll={onclose} />

<div
  bind:this={node}
  class="apop glass"
  role="dialog"
  aria-modal="false"
  aria-label={label}
  tabindex="-1"
  style:left="{pos.left}px"
  style:top="{pos.top}px"
  style:width="{pos.w}px"
  style:transform-origin={pos.origin}
  bind:offsetHeight={height}
  use:portal
  transition:popoverMotion={{ origin: pos.origin }}
>
  {@render children()}
</div>

<style>
  .apop {
    position: fixed;
    z-index: var(--z-popover);
    max-height: min(70vh, 480px);
    overflow-y: auto;
    padding: 12px 14px;
    border-radius: var(--r-panel);
    background: var(--glass-strong);
    box-shadow: var(--shadow-overlay), 0 0 0 1px var(--line);
    color: var(--ink);
    outline: none;
  }
</style>
