<script lang="ts">
  /**
   * 아래 시트(폰) — 아래에서 시트 곡선(0.32, 0.72, 0, 1)으로 올라온다. 손잡이 · 머리를 잡고 끌어 닫는다(`SheetDrag` — 폰 `Drawer` 와 같은
   * 움직임). Esc · 바깥(어두운 막) 누름 · 부모의 닫기로도 닫힌다.
   * 유리 = 기능층(시트)이라 허용 — 투명도 줄이기면 불투명. 모션 줄이기면 투명도만.
   */
  import type { Snippet } from 'svelte';
  import { fadeMotion, sheetMotion } from './motion';
  import { SheetDrag } from './sheetDrag';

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

  const drag = new SheetDrag(() => onclose());
  /** 시트 판(끌기 대상) — `bind:this` 는 반응형 변수에 받고 끌기 객체에 넘긴다(일반 객체 속성 바인딩은 갱신을 놓친다). */
  let panel = $state<HTMLElement | null>(null);
  $effect(() => {
    drag.panel = panel;
  });

  function onKey(e: KeyboardEvent) {
    if (open && e.key === 'Escape') {
      e.stopPropagation();
      onclose();
    }
  }

  // 다시 열 때는 처음 자리(0)에서.
  $effect(() => {
    if (open) drag.reset();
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
    transition:sheetMotion={{ from: () => drag.releaseAt, velocity: () => drag.releaseVelocity }}
  >
    <div class="grab" role="presentation" onpointerdown={drag.down} onpointermove={drag.move} onpointerup={drag.up} onpointercancel={drag.up}>
      <span class="handle" aria-hidden="true"></span>
      {#if head}<div class="head">{@render head()}</div>{/if}
    </div>
    <div class="body">{@render children()}</div>
  </div>
{/if}

<style>
  .scrim {
    position: fixed;
    inset: var(--vv-top) 0 calc(0px - var(--vv-bottom));
    z-index: var(--z-backdrop);
    background: var(--scrim);
    /* 막 위에서 시작한 손가락 움직임이 뒤 화면을 스크롤하지 않게. */
    touch-action: none;
    cursor: default;
  }

  .sheet {
    position: fixed;
    left: 0;
    right: 0;
    bottom: calc(0px - var(--vv-bottom));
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
