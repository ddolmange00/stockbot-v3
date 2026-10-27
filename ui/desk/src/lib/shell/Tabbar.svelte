<script lang="ts">
  /**
   * 폰(≤760px) 하단 탭 바 6칸 — 상위 메뉴 다섯(브리핑 · 자동매매 · 종목 · 시스템 · 자료실, 2026-10-21 정보구조 v2) · 더보기.
   * 더보기 = 아래 시트(검색 · 테마 · 모션 줄이기 · 데이터 신선도).
   */
  import { PAGES, defaultTab, pageDef, tabPath, type PageId } from '../nav';
  import { router } from '../router.svelte';
  import { PAGE_ICON } from './icons';
  import { overlays } from './overlay.svelte';

  const SLOTS: readonly PageId[] = PAGES.map((p) => p.id);
  const current = $derived(router.route.kind === 'page' ? router.route.page : null);

  function href(id: PageId): string {
    return tabPath(id, defaultTab(id));
  }

  function go(event: MouseEvent, id: PageId) {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    router.gotoPage(id);
  }
</script>

<nav class="tabbar" aria-label="페이지(폰)">
  {#each SLOTS as id (id)}
    <a href={router.href(href(id))} aria-current={current === id ? 'page' : undefined} onclick={(e) => go(e, id)}>
      <svg viewBox="0 0 24 24" width="22" height="22" aria-hidden="true"><path d={PAGE_ICON[id]} /></svg>
      <span>{pageDef(id).short}</span>
    </a>
  {/each}
  <button
    type="button"
    aria-haspopup="dialog"
    onclick={(e) => overlays.open('drawer', { type: 'more' }, { returnFocus: e.currentTarget as HTMLElement })}
  >
    <svg viewBox="0 0 24 24" width="22" height="22" aria-hidden="true"><path d={PAGE_ICON.more} /></svg>
    <span>더보기</span>
  </button>
</nav>

<style>
  .tabbar {
    display: none;
  }

  @media (max-width: 760px) {
    .tabbar {
      position: fixed;
      left: 0;
      right: 0;
      /* iOS 26 에서 화면 가운데로 뜨는 어긋남은 측정값만큼 내린다(viewport.svelte.ts chromeDrift). */
      bottom: calc(0px - var(--vv-bottom));
      z-index: var(--z-tabbar);
      display: grid;
      grid-template-columns: repeat(6, minmax(0, 1fr));
      height: calc(var(--tabbar-h) + env(safe-area-inset-bottom, 0px));
      padding-bottom: env(safe-area-inset-bottom, 0px);
      background: var(--glass-strong);
      backdrop-filter: blur(16px) saturate(140%);
      -webkit-backdrop-filter: blur(16px) saturate(140%);
      border-top: 1px solid var(--line);
    }
  }

  @media (max-width: 760px) and (prefers-reduced-transparency: reduce) {
    .tabbar {
      backdrop-filter: none;
      -webkit-backdrop-filter: none;
      background: var(--bg);
    }
  }

  a,
  button {
    display: grid;
    justify-items: center;
    align-content: center;
    gap: 2px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  a[aria-current='page'] {
    color: var(--ink);
    font-weight: 600;
  }

  svg {
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
</style>
