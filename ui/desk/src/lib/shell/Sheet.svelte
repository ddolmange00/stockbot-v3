<script lang="ts">
  /**
   * 아래 시트(폰) — 아래에서 시트 곡선(0.32, 0.72, 0, 1)으로 올라온다. 손잡이 · 머리를 잡고 끌면 손가락을 1:1 로 따라오고(위로는 고무줄 저항),
   * 놓을 때 30 % 넘게 내렸거나 아래로 빠르게(0.5px/ms) 튕기면 그 자리 · 그 속도를 이어받아 닫힌다. 아니면 제자리로 돌아간다.
   * 돌아가는 도중 다시 잡으면 지금 자리에서 이어 끈다(중단 가능). Esc · 바깥(어두운 막) 누름 · 부모의 닫기로도 닫힌다.
   * 유리 = 기능층(시트)이라 허용 — 투명도 줄이기면 불투명. 모션 줄이기면 투명도만.
   * Apple Maps 아래 시트 · 60fps 시트 제스처(같은 상황: 지도 · 차트 위에 목록을 끌어 올리고 내림)에서 빌린 움직임.
   */
  import type { Snippet } from 'svelte';
  import { fadeMotion, reducedMotion, sheetMotion } from './motion';

  let {
    open,
    onclose,
    label,
    head,
    children,
  }: {
    open: boolean;
    onclose: () => void;
    label: string;
    /** 손잡이 아래 머리 줄(끌어 닫는 자리에 함께 든다). */
    head?: Snippet;
    children: Snippet;
  } = $props();

  let panel = $state<HTMLDivElement | null>(null);
  /** 닫힘 전환이 시작할 자리(px) · 속도(px/ms) — 끌어 닫을 때만 0 이 아니다. */
  let releaseAt = 0;
  let releaseVelocity = 0;

  let drag: { id: number; startY: number; base: number; lastY: number; lastT: number; v: number } | null = null;

  function currentOffset(el: HTMLElement): number {
    const m = getComputedStyle(el).transform;
    if (!m || m === 'none') return 0;
    return new DOMMatrixReadOnly(m).m42;
  }

  function down(e: PointerEvent) {
    if (!panel || e.button !== 0) return;
    const base = currentOffset(panel);
    panel.style.transition = 'none';
    panel.style.transform = `translate3d(0,${base}px,0)`;
    drag = { id: e.pointerId, startY: e.clientY, base, lastY: e.clientY, lastT: e.timeStamp, v: 0 };
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }

  function move(e: PointerEvent) {
    if (!drag || !panel || e.pointerId !== drag.id) return;
    const raw = drag.base + (e.clientY - drag.startY);
    // 위로 끌면 고무줄(멀수록 덜 따라온다).
    const y = raw >= 0 ? raw : -Math.sqrt(-raw) * 2;
    panel.style.transform = `translate3d(0,${y}px,0)`;
    const dt = e.timeStamp - drag.lastT;
    if (dt > 0) drag.v = 0.8 * ((e.clientY - drag.lastY) / dt) + 0.2 * drag.v;
    drag.lastY = e.clientY;
    drag.lastT = e.timeStamp;
  }

  function up(e: PointerEvent) {
    if (!drag || !panel || e.pointerId !== drag.id) return;
    const y = Math.max(0, currentOffset(panel));
    const v = drag.v;
    drag = null;
    const h = panel.offsetHeight || 1;
    if (y > h * 0.3 || v > 0.5) {
      releaseAt = y;
      releaseVelocity = v;
      onclose();
      return;
    }
    // 제자리로 — CSS 전환(중간에 다시 잡으면 down 이 지금 자리를 읽는다).
    panel.style.transition = reducedMotion() ? 'none' : 'transform var(--dur-sheet) var(--ease-sheet)';
    panel.style.transform = 'translate3d(0,0,0)';
  }

  function onKey(e: KeyboardEvent) {
    if (open && e.key === 'Escape') {
      e.stopPropagation();
      onclose();
    }
  }

  // 다시 열 때는 처음 자리(0)에서.
  $effect(() => {
    if (open) {
      releaseAt = 0;
      releaseVelocity = 0;
    }
  });
</script>

<svelte:window onkeydown={onKey} />

{#if open}
  <button type="button" class="scrim" aria-label="{label} 닫기" tabindex="-1" onclick={onclose} transition:fadeMotion={{ duration: 200 }}></button>
  <div
    bind:this={panel}
    class="sheet glass"
    role="dialog"
    aria-modal="true"
    aria-label={label}
    tabindex="-1"
    transition:sheetMotion={{ from: () => releaseAt, velocity: () => releaseVelocity }}
  >
    <div class="grab" role="presentation" onpointerdown={down} onpointermove={move} onpointerup={up} onpointercancel={up}>
      <span class="handle" aria-hidden="true"></span>
      {#if head}<div class="head">{@render head()}</div>{/if}
    </div>
    <div class="body">{@render children()}</div>
  </div>
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: var(--z-backdrop);
    background: var(--scrim);
    cursor: default;
  }

  .sheet {
    position: fixed;
    left: 0;
    right: 0;
    bottom: 0;
    z-index: var(--z-modal);
    display: flex;
    flex-direction: column;
    max-height: min(78dvh, 640px);
    padding-bottom: env(safe-area-inset-bottom, 0px);
    border-radius: var(--r-overlay) var(--r-overlay) 0 0;
    box-shadow: var(--shadow-overlay);
    outline: none;
    will-change: transform;
  }

  /* 손잡이 줄 = 끄는 자리(세로 끌기를 브라우저 스크롤이 가로채지 않게). */
  .grab {
    flex: none;
    display: grid;
    justify-items: center;
    gap: 4px;
    padding: 8px 16px 4px;
    touch-action: none;
    cursor: grab;
  }

  .handle {
    width: 36px;
    height: 4px;
    border-radius: 999px;
    background: var(--line2);
  }

  .head {
    justify-self: stretch;
    min-height: 36px;
    display: flex;
    align-items: center;
  }

  .body {
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
  }
</style>
