<script lang="ts">
  /**
   * 가운데 모달 720px · 뒤는 흐림 · 폰(760px 이하)은 전체 시트 — plan/UI.md §4.5. "읽고 판단하는 원문"(§6 규칙).
   * 모달 위 모달은 열지 않는다(overlay.svelte: 새 모달이 기존 모달을 대체, 드로어 → 모달은 허용).
   * 포커스는 안에서 순환하고, Esc(앱)·닫기 단추·뒤를 누르면 닫혀 연 요소로 돌아간다. 뒤의 셸은 App 이 inert 로 막는다.
   */
  import type { Snippet } from 'svelte';
  import { fadeMotion, modalMotion } from './motion';
  import { overlays, trapFocus, type OverlayEntry } from './overlay.svelte';

  let {
    entry,
    title,
    subtitle,
    children,
    footer,
  }: {
    entry: OverlayEntry;
    title: string;
    subtitle?: Snippet;
    children: Snippet;
    footer?: Snippet;
  } = $props();

  const titleId = $derived(`ov-${entry.id}-title`);

  function scrimDismiss(node: HTMLElement) {
    const onDown = (event: PointerEvent) => {
      if (event.target === node) overlays.close(entry.id);
    };
    node.addEventListener('pointerdown', onDown);
    return { destroy: () => node.removeEventListener('pointerdown', onDown) };
  }
</script>

<div class="scrim" use:scrimDismiss aria-hidden="true" transition:fadeMotion|global={{ duration: 240 }}></div>
<div
  class="modal"
  role="dialog"
  aria-modal="true"
  aria-labelledby={titleId}
  tabindex="-1"
  data-overlay
  use:trapFocus
  transition:modalMotion|global
>
  <header class="head">
    <div class="titles">
      <h2 id={titleId}>{title}</h2>
      {#if subtitle}<div class="sub">{@render subtitle()}</div>{/if}
    </div>
    <button type="button" class="close" onclick={() => overlays.close(entry.id)} aria-label="닫기 (Esc)">
      <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" /></svg>
    </button>
  </header>
  <div class="body">
    {@render children()}
  </div>
  {#if footer}
    <footer class="foot">{@render footer()}</footer>
  {/if}
</div>

<style>
  .scrim {
    position: fixed;
    inset: var(--vv-top) 0 calc(0px - var(--vv-bottom));
    z-index: var(--z-backdrop);
    background: var(--scrim);
    backdrop-filter: blur(6px);
    -webkit-backdrop-filter: blur(6px);
  }

  @media (prefers-reduced-transparency: reduce) {
    .scrim {
      backdrop-filter: none;
      -webkit-backdrop-filter: none;
    }
  }

  .modal {
    position: fixed;
    z-index: var(--z-modal);
    top: calc(max(48px, 8vh) + var(--vv-top));
    left: 50%;
    translate: -50% 0;
    width: min(720px, calc(100vw - 32px));
    max-height: min(84vh, calc(100dvh - 96px));
    display: grid;
    grid-template-rows: auto minmax(0, 1fr) auto;
    background: var(--s1);
    border: 1px solid var(--line2);
    border-radius: var(--r-overlay);
    box-shadow: var(--shadow-overlay);
    outline: none;
  }

  .head {
    display: flex;
    align-items: flex-start;
    gap: var(--sp-8);
    padding: 16px 16px 12px;
    border-bottom: 1px solid var(--line);
  }

  .titles {
    flex: 1 1 auto;
    min-width: 0;
    display: grid;
    gap: 4px;
  }

  h2 {
    font-size: var(--fs-18);
    font-weight: 600;
    color: var(--ink);
    line-height: 1.35;
  }

  .sub {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .close {
    flex: none;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border-radius: var(--r-chip);
    color: var(--ink2);
    transition: background var(--dur-hover) var(--ease);
  }

  .close:hover {
    background: var(--s2);
    color: var(--ink);
  }

  .body {
    overflow-y: auto;
    overscroll-behavior: contain;
    padding: 16px;
  }

  .foot {
    padding: 12px 16px;
    border-top: 1px solid var(--line);
  }

  @media (max-width: 760px) {
    .modal {
      inset: 0;
      translate: none;
      width: 100%;
      max-height: none;
      border: 0;
      border-radius: 0;
      padding: env(safe-area-inset-top, 0px) 0 env(safe-area-inset-bottom, 0px);
    }

    .head {
      padding: 10px 12px 8px;
    }

    .body {
      padding: 12px;
    }

    .foot {
      padding: 8px 12px;
    }
  }
</style>
