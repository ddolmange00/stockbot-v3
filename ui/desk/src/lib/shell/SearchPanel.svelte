<!-- 출처(캡슐 펼침): RewampUI morph-search-capsule — Made by Palak, https://github.com/palakonweb (palakonweb/Rewamp-UI 45e2460e, MIT CLI·"you own the code"), Svelte 5 로 다시 씀 -->
<script lang="ts">
  /**
   * 검색 캡슐 펼침 — plan/UI.md §4.2 T2 · P-14 형태. 상단 바 검색 캡슐(#desk-search)이 그 자리에서 넓어져
   * 입력 + 바로 아래 결과 패널이 된다(왼쪽 고정, 폭 640px, 테이프 위를 덮음, 폰 = 전폭).
   * - 움직임은 clip-path 하나: 캡슐이 차지하던 영역 → 패널 전체(240ms, ease-out, 튐 없음). 닫힐 때 거꾸로 캡슐로.
   * - 모션 줄이기 = 150ms 크로스페이드. Esc(관리자) · 바깥 누름 = 닫힘. 기능층 흐림(§10).
   * - 명령 팔레트 기능(P-14)은 안의 CommandPalette 가 그대로 가진다.
   */
  import type { Snippet } from 'svelte';
  import type { TransitionConfig } from 'svelte/transition';
  import { isPhone, reducedMotion } from './motion';
  import { overlays, trapFocus, type OverlayEntry } from './overlay.svelte';
  import { capsuleInset, searchPanelBox, type Box } from './rewamp';

  let { entry, children }: { entry: OverlayEntry; children: Snippet } = $props();

  /** 캡슐 자리 — 여는 순간 한 번 잰다(보이지 않으면 상단 바 왼쪽 기본 자리). */
  function measureCapsule(): Box {
    const r = document.getElementById('desk-search')?.getBoundingClientRect();
    if (r && r.width > 0 && r.height > 0) return { left: r.left, top: r.top, width: r.width, height: r.height };
    return { left: 16, top: 10, width: 280, height: 36 };
  }

  const capsule = measureCapsule();
  const place = searchPanelBox(capsule, window.innerWidth, isPhone());

  function scrimDismiss(node: HTMLElement) {
    const onDown = (event: PointerEvent) => {
      if (event.target === node) overlays.close(entry.id);
    };
    node.addEventListener('pointerdown', onDown);
    return { destroy: () => node.removeEventListener('pointerdown', onDown) };
  }

  /** 캡슐 영역 → 패널 전체로 펼침(나갈 때는 Svelte 가 거꾸로 돌려 캡슐로 접는다). */
  function unfold(node: HTMLElement): TransitionConfig {
    if (reducedMotion()) return { duration: 150, css: (t) => `opacity:${t}` };
    const r = node.getBoundingClientRect();
    const [top, right, bottom, left] = capsuleInset({ left: r.left, top: r.top, width: r.width, height: r.height }, capsule);
    return {
      duration: 240,
      easing: (t) => 1 - (1 - t) ** 4,
      css: (t, u) =>
        `clip-path: inset(${(top * u).toFixed(2)}px ${(right * u).toFixed(2)}px ${(bottom * u).toFixed(2)}px ${(left * u).toFixed(2)}px round ${(8 + 4 * t).toFixed(2)}px)`,
    };
  }
</script>

<div class="scrim" use:scrimDismiss aria-hidden="true"></div>
<div
  class="panel"
  role="dialog"
  aria-modal="true"
  aria-label="명령 팔레트 — 종목·페이지 검색"
  tabindex="-1"
  data-overlay
  style:left="{place.left}px"
  style:top="{place.top}px"
  style:width="{place.width}px"
  style:--panel-top="{place.top}px"
  use:trapFocus={'#palette-input'}
  transition:unfold|global
>
  {@render children()}
</div>

<style>
  /* TERDIEN 시안(MotionPalette): 상단 바 아래만 옅게 어두워진다(rgb 0 0 0 / .10, 240ms) — 상단 바는 그대로 읽힌다. */
  .scrim {
    position: fixed;
    inset: var(--vv-top) 0 calc(0px - var(--vv-bottom));
    z-index: var(--z-backdrop);
    background: linear-gradient(transparent var(--topbar-h), rgb(0 0 0 / 0.1) var(--topbar-h));
    animation: scrim-in var(--dur-palette) var(--ease) both;
  }

  @keyframes scrim-in {
    from {
      opacity: 0;
    }
  }

  .panel {
    position: fixed;
    z-index: var(--z-modal);
    display: grid;
    grid-template-rows: minmax(0, 1fr);
    max-height: min(72vh, 640px);
    background: var(--glass-strong);
    backdrop-filter: blur(24px) saturate(140%);
    -webkit-backdrop-filter: blur(24px) saturate(140%);
    border: 1px solid var(--line2);
    border-radius: var(--r-overlay);
    box-shadow: var(--shadow-overlay);
    overflow: hidden;
    outline: none;
  }

  @supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
    .panel {
      background: var(--s1);
    }
  }

  @media (prefers-reduced-transparency: reduce) {
    .panel {
      backdrop-filter: none;
      -webkit-backdrop-filter: none;
      background: var(--s1);
    }
  }

  @media (max-width: 760px) {
    .panel {
      max-height: calc(100dvh - var(--panel-top, 0px) - 8px);
    }
  }
</style>
