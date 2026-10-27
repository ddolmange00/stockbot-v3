<script lang="ts">
  /**
   * 오른쪽 드로어(데스크톱 480–560px) · 폰은 아래 시트 85vh — plan/UI.md §4.5.
   * 데스크톱은 목록과 동시에 보이도록 배경을 막지 않는다(비모달). 포커스는 드로어 안에서 순환하고 닫히면 연 요소로 돌아간다.
   * 폰은 `Sheet` 와 같은 아래 시트 문법: 위 손잡이를 끌어 닫고(`SheetDrag`), 위쪽 남은 화면은 어두운 막(누르면 닫힘), 닫기 단추 44px —
   * 막이 뒤 화면을 가리므로 폰에서는 모달(aria-modal)이다.
   */
  import type { Snippet } from 'svelte';
  import { drawerMotion, fadeMotion, isPhone, sheetMotion } from './motion';
  import { overlays, trapFocus, type OverlayEntry } from './overlay.svelte';
  import { SheetDrag } from './sheetDrag';
  import { viewport } from './viewport.svelte';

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

  const drag = new SheetDrag(() => overlays.close(entry.id));

  /** 폰 = 아래 시트 전환(끌어 닫으면 놓은 자리 · 속도에서 이어 내려감), 데스크톱 = 오른쪽에서. */
  function slide(node: Element) {
    return isPhone() ? sheetMotion(node, { from: () => drag.releaseAt, velocity: () => drag.releaseVelocity }) : drawerMotion(node);
  }
</script>

<!-- 폰에서만 보이는 막(데스크톱은 CSS 로 숨김 — 비모달 유지). -->
<button
  type="button"
  class="dscrim"
  aria-label="{title} 닫기"
  tabindex="-1"
  onclick={() => overlays.close(entry.id)}
  transition:fadeMotion|global={{ duration: 200 }}
></button>
<div
  bind:this={drag.panel}
  class="drawer"
  role="dialog"
  aria-modal={viewport.narrow ? 'true' : 'false'}
  aria-labelledby={titleId}
  tabindex="-1"
  data-overlay
  style:--w="{width}px"
  use:trapFocus
  transition:slide|global
>
  <div
    class="grab"
    role="presentation"
    onpointerdown={(e) => isPhone() && drag.down(e)}
    onpointermove={drag.move}
    onpointerup={drag.up}
    onpointercancel={drag.up}
  >
    <span class="handle" aria-hidden="true"></span>
  </div>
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
    top: calc(var(--masthead-h) + var(--vv-top));
    right: 0;
    bottom: calc(0px - var(--vv-bottom));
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

  .dscrim,
  .grab {
    display: none;
  }

  @media (max-width: 760px) {
    /* 머리 · 아래 탭 위, 드로어 바로 아래. 막 위에서 시작한 손가락 움직임이 뒤 화면을 스크롤하지 않게. */
    .dscrim {
      display: block;
      position: fixed;
      inset: var(--vv-top) 0 calc(0px - var(--vv-bottom));
      z-index: calc(var(--z-drawer) - 1);
      background: var(--scrim);
      touch-action: none;
      cursor: default;
    }

    /* 손잡이 줄 = 끄는 자리(머리 위에 겹쳐 놓아 데스크톱 격자 줄은 그대로). */
    .grab {
      display: grid;
      place-items: center;
      position: absolute;
      top: 0;
      left: 0;
      right: 0;
      z-index: 1;
      height: 24px;
      touch-action: none;
      cursor: grab;
    }

    .handle {
      width: 36px;
      height: 4px;
      border-radius: 999px;
      background: var(--line2);
    }

    .close {
      width: 44px;
      height: 44px;
      margin: -8px -8px -8px 0;
    }

    .drawer {
      top: auto;
      left: 0;
      right: 0;
      bottom: calc(0px - var(--vv-bottom));
      width: 100%;
      max-height: 85vh;
      border-radius: var(--r-overlay) var(--r-overlay) 0 0;
      border-left: 0;
      border-top: 1px solid var(--line2);
      padding-bottom: env(safe-area-inset-bottom, 0px);
    }

    .head {
      padding: 24px 12px 8px;
    }

    .body {
      padding: 12px;
    }

    .foot {
      padding: 8px 12px;
    }
  }
</style>
