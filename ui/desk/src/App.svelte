<script lang="ts">
  /**
   * TERDIEN 데스크 셸 — plan/UI.md §4. 스플래시 · 상단 바 · 주의 띠 · 레일(폰 = 하단 탭 바) · 오버레이 층 · 페이지(코드 분할).
   *
   * 성능 게이트 훅(§14):
   * - `document.documentElement.dataset.deskReady = "1"` — 셸이 실데이터(FIXTURE 모드면 예제)로 첫 렌더를 마치고
   *   스플래시가 걷힌 뒤. 서버에 닿지 못하면 설정하지 않는다.
   * - `data-desk-boot` = loading | ready | error (진단용), 페이지 루트 = data-page · data-subtab (PageFrame).
   */
  import { tick, untrack, type Component } from 'svelte';
  import { desk } from './lib/data/client.svelte';
  import { loadShellFonts } from './lib/fonts';
  import { kstDay } from './lib/format';
  import { registryStatus } from './lib/reasons.svelte';
  import { KEPT_QUERY, PAGES, pageDef, tabPath, type PageId } from './lib/nav';
  import { router, type Route } from './lib/router.svelte';
  import Annunciator from './lib/shell/Annunciator.svelte';
  import { bootLines, type SplashVariant } from './lib/shell/boot';
  import { reducedMotion } from './lib/shell/motion';
  import { contentFromDrawerKey, overlays } from './lib/shell/overlay.svelte';
  import OverlayHost from './lib/shell/OverlayHost.svelte';
  import Rail from './lib/shell/Rail.svelte';
  import Splash from './lib/shell/Splash.svelte';
  import Tabbar from './lib/shell/Tabbar.svelte';
  import TopBar from './lib/shell/TopBar.svelte';
  import { readString, writeString } from './lib/storage';
  import LoadingNote from './lib/widgets/state/LoadingNote.svelte';
  import Skeleton from './lib/widgets/state/Skeleton.svelte';

  type PageProps = { tab: string; market: string | null; symbol: string | null };

  /** 머리(상단 바 + 주의 띠)의 실제 높이 — 주의 띠가 줄을 바꾸면 레일·드로어의 기준 높이(--masthead-h)도 따라간다. */
  let mastheadHeight = $state(0);
  $effect(() => {
    if (mastheadHeight > 0) document.documentElement.style.setProperty('--masthead-h', `${mastheadHeight}px`);
  });
  type PageRoute = Extract<Route, { kind: 'page' }>;

  /** 페이지별 코드 분할(§11 "페이지별 코드 분할"). */
  const LOADERS: Record<PageId, () => Promise<{ default: Component<PageProps> }>> = {
    brief: () => import('./lib/pages/brief/BriefPage.svelte'),
    auto: () => import('./lib/pages/auto/AutoPage.svelte'),
    stock: () => import('./lib/pages/stock/StockPage.svelte'),
    system: () => import('./lib/pages/system/SystemPage.svelte'),
    library: () => import('./lib/pages/library/LibraryPage.svelte'),
  };
  const loaded = new Map<PageId, Component<PageProps>>();

  let Page = $state.raw<Component<PageProps> | null>(null);
  let shown = $state.raw<PageRoute | null>(null);
  let pageSkeleton = $state(false);
  let chunkError = $state<string | null>(null);

  // ─── 스플래시(D5): 콜드 스타트 2.2초 · 같은 날 재실행 0.4초 · 모션 줄이기 = 정적 + 크로스페이드 ───
  const today = kstDay();
  const sameDay = readString('splashDay') === today;
  writeString('splashDay', today);
  const variant: SplashVariant = reducedMotion() ? (sameDay ? 'reduced-short' : 'reduced') : sameDay ? 'short' : 'full';
  let splash = $state(true);
  /** 스플래시가 걷히기 시작하기 전까지 셸은 그리지 않고(visibility) 배치·서체·데이터만 준비한다 — 가려진 셸의 합성 비용 0. */
  let revealed = $state(false);
  const lines = $derived(bootLines(desk.ws, desk.safety, desk.health));

  // ─── 셸은 셸 글자의 서체가 준비된 뒤에 그린다(대체 서체 → 웹 서체 교체로 배치가 움직이지 않게, 상한 700ms) ───
  let fontsReady = $state(false);
  loadShellFonts().then(() => (fontsReady = true));

  // ─── 페이지 청크 적재: 400ms 안에 오면 스켈레톤 없이 교체, 늦으면 골격 표시 ───
  $effect(() => {
    const route = router.route;
    chunkError = null;
    if (route.kind !== 'page') {
      Page = null;
      shown = null;
      return;
    }
    const cached = loaded.get(route.page);
    if (cached) {
      Page = cached;
      shown = route;
      pageSkeleton = false;
      return;
    }
    let live = true;
    const slow = setTimeout(() => {
      if (live) pageSkeleton = true;
    }, 400);
    LOADERS[route.page]()
      .then((mod) => {
        if (!live) return;
        loaded.set(route.page, mod.default);
        Page = mod.default;
        shown = route;
        pageSkeleton = false;
      })
      .catch((e: unknown) => {
        if (!live) return;
        chunkError = e instanceof Error ? e.message : String(e);
        pageSkeleton = false;
      })
      .finally(() => clearTimeout(slow));
    return () => {
      live = false;
      clearTimeout(slow);
    };
  });

  function prefetch(page: PageId) {
    if (!loaded.has(page)) void LOADERS[page]().then((m) => loaded.set(page, m.default), () => undefined);
  }

  // ─── 이동 뒤 포커스: 초기 진입이 아니면 페이지 제목으로(스크린리더·키보드 사용자) ───
  // 같은 페이지·같은 종목에서 서브탭만 바뀌면 맨 위로 올리지 않는다 — 스크롤은 PageFrame 이 정한다(서브탭 줄이 머리 아래에 있는
  // 종목분석은 서브탭 줄을 화면 위로, 2026-10-11 대표님 승인 — 탭을 눌러도 바뀐 내용이 화면 밖에 있던 결함).
  let lastShown: PageRoute | null = null;
  $effect(() => {
    const s = shown;
    const prev = lastShown;
    lastShown = s;
    if (!s || !untrack(() => router.navigated)) return;
    // 같은 화면에서 쿼리만 바뀐 이동(시장 지도 ↔ 관계망 `?focus=` · 그 뒤로 가기)은 화면 안 상태 — 스크롤 · 포커스를 건드리지 않는다.
    if (prev !== null && prev.page === s.page && prev.tab === s.tab && prev.market === s.market && prev.symbol === s.symbol) return;
    const tabOnly = prev !== null && prev.page === s.page && prev.market === s.market && prev.symbol === s.symbol && prev.tab !== s.tab;
    tick().then(() => {
      if (!tabOnly) window.scrollTo({ top: 0 });
      document.getElementById('page-title')?.focus({ preventScroll: true });
    });
  });

  // ─── 성능 게이트 훅 ───
  let ready = false;
  $effect(() => {
    const safetyEnv = desk.safety.env;
    const stripEnv = desk.indexStrip.env;
    const failed =
      (desk.safety.kind === 'error' && safetyEnv === null) || (desk.indexStrip.kind === 'error' && stripEnv === null);
    const root = document.documentElement;
    if (ready) return;
    root.dataset.deskBoot = failed ? 'error' : 'loading';
    // 사유 사전이 오기 전에 걷으면 첫 화면에 원 코드가 잠깐 보인다 — 받거나 실패할 때까지 기다린다(실패는 주의 목록에).
    if (splash || !fontsReady || !safetyEnv || !stripEnv || !shown || registryStatus() === 'loading') return;
    tick().then(() =>
      requestAnimationFrame(() => {
        if (ready) return;
        ready = true;
        root.dataset.deskBoot = 'ready';
        root.dataset.deskReady = '1';
        // 첫 화면 뒤 유휴 시간에 나머지 페이지 청크를 미리 받는다(전환 150ms 예산).
        const idle = (cb: () => void) =>
          'requestIdleCallback' in window ? window.requestIdleCallback(cb, { timeout: 3000 }) : setTimeout(cb, 1500);
        // 첫 화면의 데이터 요청과 겹치지 않게 2초 뒤부터(초기 JS 250KB 예산 — 준비 직후 받은 청크가 부팅 몫으로 잡히지 않게).
        setTimeout(() => idle(() => PAGES.forEach((p) => prefetch(p.id))), 2_000);
      }),
    );
  });

  $effect(() => {
    document.documentElement.dataset.splash = splash ? 'on' : 'off';
  });

  // ─── 모달이 열리면 배경 스크롤 잠금 ───
  $effect(() => {
    document.documentElement.classList.toggle('modal-open', overlays.modal);
  });

  // ─── 주소의 ?d= ↔ 드로어(새로고침·공유 시 복원, 뒤로 가기 시 닫힘) ───
  $effect(() => {
    if (splash) return;
    const key = router.drawer;
    untrack(() => {
      overlays.syncWithUrl(key);
      if (!key || overlays.stack.some((e) => e.urlKey === key)) return;
      const content = contentFromDrawerKey(key);
      if (content) overlays.open('drawer', content, { returnFocus: null });
      else {
        console.warn(`[desk] 알 수 없는 드로어 주소 d=${key} — 무시`);
        router.setDrawer(null);
      }
    });
  });

  // ─── 키보드: 1–5 페이지 · [ ] 서브탭 · / 와 Ctrl K 검색 · Esc 닫기. 어떤 단축키도 쓰기를 실행하지 않는다 ───
  function openPalette() {
    if (overlays.has('palette')) {
      document.getElementById('palette-input')?.focus();
      return;
    }
    overlays.open('modal', { type: 'palette' });
  }

  function stepTab(dir: 1 | -1) {
    const r = router.route;
    if (r.kind !== 'page') return;
    const tabs = pageDef(r.page).tabs;
    // 종목분석의 주소 칸(차트 · 호가·체결 · 종목정보 절)은 서브탭 '종목분석' 하나다 — 그 서브탭 주소 `/analysis` 는 마지막 종목을 연다.
    const current = r.page === 'stock' && r.tab !== 'watch' && r.tab !== 'screener' ? 'analysis' : r.tab;
    const i = tabs.findIndex((t) => t.id === current);
    const next = tabs[(i + dir + tabs.length) % tabs.length];
    if (next.id === current) return;
    router.navigate(tabPath(r.page, next.id));
  }

  function onKeydown(event: KeyboardEvent) {
    if (splash) return;
    const target = event.target instanceof HTMLElement ? event.target : null;
    const editable = !!target && (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName));
    const mod = event.ctrlKey || event.metaKey;
    // 한글 입력 상태에서도 같은 물리 키로 동작하도록 event.code 를 먼저 본다.
    const code = event.code;
    if (mod && !event.altKey && (code === 'KeyK' || event.key.toLowerCase() === 'k')) {
      event.preventDefault();
      openPalette();
      return;
    }
    if (event.key === 'Escape') {
      if (overlays.closeTop()) event.preventDefault();
      return;
    }
    if (editable || mod || event.altKey || event.isComposing || overlays.modal) return;
    const digit = /^(?:Digit|Numpad)([1-5])$/.exec(code)?.[1] ?? (/^[1-5]$/.test(event.key) ? event.key : null);
    if ((code === 'Slash' && !event.shiftKey) || event.key === '/') {
      event.preventDefault();
      openPalette();
    } else if (digit && !event.shiftKey) {
      event.preventDefault();
      router.gotoPage(PAGES[Number(digit) - 1].id);
    } else if (code === 'BracketLeft' || code === 'BracketRight' || event.key === '[' || event.key === ']') {
      event.preventDefault();
      stepTab(code === 'BracketRight' || event.key === ']' ? 1 : -1);
    }
  }

  // ─── 앱 안 링크는 기록(pushState)으로 이동 ───
  function onClick(event: MouseEvent) {
    if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    const anchor = event.target instanceof Element ? event.target.closest('a') : null;
    if (!anchor || anchor.target || anchor.hasAttribute('download') || !anchor.href) return;
    const url = new URL(anchor.href, location.href);
    if (url.origin !== location.origin || /^\/(api|ws|assets)\//.test(url.pathname) || url.hash) return;
    event.preventDefault();
    // 자동매매 · 종목 링크(옛 시장 후보 · 계좌 주소 포함)는 후보 묶음 `?g=` · 시장 `?m=` · 포트폴리오 계좌 `?a=` · 실계좌 탭 `?t=` 를 싣는다
    // (그 밖의 쿼리는 라우터가 다시 만든다).
    const keep = new URLSearchParams();
    if (/^\/(auto|stock|discover|account)\//.test(url.pathname)) for (const k of KEPT_QUERY) if (url.searchParams.has(k)) keep.set(k, url.searchParams.get(k)!);
    const qs = keep.toString();
    router.navigate(qs ? `${url.pathname}?${qs}` : url.pathname);
  }

  function onVisibility() {
    document.documentElement.toggleAttribute('data-doc-hidden', document.hidden);
  }
</script>

<svelte:window onkeydown={onKeydown} />
<svelte:document onclick={onClick} onvisibilitychange={onVisibility} />

{#if fontsReady}
<div class="shell" class:veiled={!revealed} inert={splash || overlays.modal}>
  <a class="skip" href="#main">본문으로 건너뛰기</a>
  <div class="masthead" bind:clientHeight={mastheadHeight}>
    <TopBar />
    <Annunciator />
  </div>
  <div class="frame">
    <Rail onprefetch={prefetch} />
    <main id="main" tabindex="-1">
      {#if router.route.kind === 'notfound'}
        <section class="notfound" aria-labelledby="page-title">
          <h1 id="page-title" tabindex="-1">없는 주소</h1>
          <p><code>{router.route.path}</code> 는 데스크 화면 주소가 아닙니다(plan/UI.md §3 주소 규칙).</p>
          <p><a href={router.href('/brief')}>브리핑으로 이동</a></p>
        </section>
      {:else if chunkError}
        <section class="notfound" role="alert">
          <h1 id="page-title" tabindex="-1">화면 코드를 받지 못했습니다</h1>
          <p class="mono">{chunkError}</p>
          <p><button type="button" class="reload" onclick={() => location.reload()}>새로고침</button></p>
        </section>
      {:else if Page && shown}
        <Page tab={shown.tab} market={shown.market} symbol={shown.symbol} />
      {:else if pageSkeleton}
        <!-- 페이지 코드가 400ms 넘게 늦을 때만 — PageFrame 머리(제목 30px · 서브탭 45px)와 같은 치수의 골격 -->
        <div class="page-skel" aria-busy="true" aria-label="화면 불러오는 중">
          <div class="ps-title"><Skeleton width="96px" height="30px" /><Skeleton width="min(320px, 50%)" height="16px" /></div>
          <div class="ps-tabs">
            {#each [72, 96, 64, 84] as w (w)}<Skeleton width="{w}px" height="16px" />{/each}
          </div>
          <div class="ps-intro"><Skeleton width="min(420px, 70%)" height="22px" /><Skeleton width="min(560px, 90%)" height="16px" /></div>
          <div class="skel-grid">
            <LoadingNote label="화면" overlay />
            <Skeleton height="120px" radius="var(--r-panel)" />
            <Skeleton height="120px" radius="var(--r-panel)" />
            <Skeleton height="120px" radius="var(--r-panel)" />
          </div>
        </div>
      {/if}
    </main>
  </div>
  <Tabbar />
</div>
{/if}

<OverlayHost />

{#if splash}
  <Splash {lines} {variant} onreveal={() => (revealed = true)} ondone={() => (splash = false)} />
{/if}

<style>
  .shell {
    min-height: 100dvh;
  }

  .veiled {
    visibility: hidden;
  }

  .skip {
    position: absolute;
    left: 8px;
    top: -48px;
    z-index: calc(var(--z-masthead) + 1);
    padding: 8px 12px;
    border-radius: var(--r-chip);
    background: var(--s2);
    color: var(--ink);
  }

  .skip:focus {
    top: 8px;
  }

  .masthead {
    position: sticky;
    top: var(--vv-top);
    z-index: var(--z-masthead);
  }

  .frame {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    align-items: start;
  }

  /* TERDIEN 시안 본문 여백(.main: 위 14 · 옆 28 · 아래 40). */
  main {
    min-width: 0;
    padding: 14px 28px 40px;
    outline: none;
  }

  .notfound {
    display: grid;
    gap: var(--sp-16);
    max-width: 72ch;
  }

  .notfound h1 {
    font: 700 var(--fs-24) / 1.25 var(--f-sans);
    outline: none;
  }

  .notfound a {
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .reload {
    padding: 6px 12px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    background: var(--s1);
  }

  .page-skel {
    display: grid;
    gap: var(--sp-16);
  }

  .ps-title {
    display: flex;
    align-items: center;
    gap: 16px;
    height: 30px;
  }

  .ps-tabs {
    display: flex;
    align-items: center;
    gap: 28px;
    height: 45px;
    padding: 0 12px;
    border-bottom: 1px solid var(--line);
  }

  .ps-intro {
    display: grid;
    gap: 8px;
    padding-top: 8px;
  }

  .skel-grid {
    position: relative;
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--gutter);
  }

  @media (max-width: 760px) {
    .frame {
      grid-template-columns: minmax(0, 1fr);
    }

    /* 폰: 페이지 칸이 화면보다 넓어지지 않게 — 넓은 표는 자기 가로 스크롤 상자(.tbl-wrap 등) 안에서만 민다. clip 은 스크롤
       컨테이너를 만들지 않아 안쪽 sticky(서브탭 줄)가 그대로 붙는다. 넓은 내용이 화면 폭을 밀면 고정 탭 바도 따라 넓어지던 결함. */
    main {
      max-width: 100vw;
      overflow-x: clip;
      padding: 10px 12px calc(var(--tabbar-h) + 24px + env(safe-area-inset-bottom, 0px));
    }

    /* 접힌 주문 상자(탭 바 위에 떠 있는 알약, OrderTicket .dock)가 있으면 그 높이만큼 더 내려 마지막 줄이 가려지지 않게. */
    main:has(:global(.dock)) {
      padding-bottom: calc(var(--tabbar-h) + 84px + env(safe-area-inset-bottom, 0px));
    }

    .skel-grid {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
