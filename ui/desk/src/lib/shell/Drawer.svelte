<script lang="ts">
  /**
   * 오른쪽 드로어(데스크톱 480–560px) · 폰은 아래 시트 85vh — plan/UI.md §4.5.
   * 목록과 동시에 보이도록 배경을 막지 않는다(비모달). 포커스는 드로어 안에서 순환하고 닫히면 연 요소로 돌아간다.
   */
  import type { Snippet } from 'svelte';
  import { drawerMotion } from './motion';
  import { overlays, trapFocus, type OverlayEntry } from './overlay.svelte';

  let {
    entry,
    title,
    subtitle,
    width = 520,
    children,
    footer,
  }: {
    entry: OverlayEntry;
    title: string;
    subtitle?: Snippet;
    width?: number;
    children: Snippet;
    footer?: Snippet;
  } = $props();

  const titleId = $derived(`ov-${entry.id}-title`);
</script>

<div
  class="drawer"
  role="dialog"
  aria-modal="false"
  aria-labelledby={titleId}
  tabindex="-1"
  data-overlay
  style:--w="{width}px"
  use:trapFocus
  transition:drawerMotion|global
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
  /* TERDIEN 시안(MotionOverlay): 서랍은 오른쪽 끝에 붙은 판 — 머리 아래부터 바닥까지, 왼쪽 가는 선 + 그림자, 모서리 없음. */
  .drawer {
    position: fixed;
    top: var(--masthead-h);
    right: 0;
    bottom: 0;
    z-index: var(--z-drawer);
    width: min(var(--w), 100vw);
    display: grid;
    grid-template-rows: auto minmax(0, 1fr) auto;
    background: var(--glass-strong);
    backdrop-filter: blur(20px) saturate(140%);
    -webkit-backdrop-filter: blur(20px) saturate(140%);
    border-left: 1px solid var(--line2);
    box-shadow: -16px 0 40px -18px rgb(0 0 0 / 0.25);
    outline: none;
  }

  @supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
    .drawer {
      background: var(--s1);
    }
  }

  @media (prefers-reduced-transparency: reduce) {
    .drawer {
      backdrop-filter: none;
      -webkit-backdrop-filter: none;
      background: var(--s1);
    }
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
    font-size: var(--fs-16);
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
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  @media (max-width: 760px) {
    .drawer {
      top: auto;
      left: 0;
      right: 0;
      bottom: 0;
      width: 100%;
      max-height: 85vh;
      border-radius: var(--r-overlay) var(--r-overlay) 0 0;
      border-left: 0;
      border-top: 1px solid var(--line2);
      padding-bottom: env(safe-area-inset-bottom, 0px);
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
