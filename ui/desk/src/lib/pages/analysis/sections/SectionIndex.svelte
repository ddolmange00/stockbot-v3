<script lang="ts">
  /**
   * 절 탭(2026-10-19 정민님 — 한 문서 목차 대신 진짜 탭: 탭마다 그 절만 보인다) — 차트 바로 밑, 머리(상단 바 · 주의 띠) 밑에 붙어
   * 따라오고, 지금 탭에 밑줄(클레이 선, 180ms 이동). 누르면 그 절의 주소로 간다(뒤로 가기 = 앞서 본 탭). 같은 탭을 다시 누르면 그 절
   * 머리로 다시 올린다. 지금 탭 = 페이지가 주소로 정한 `active`.
   */
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import { sectionsFor, type SectionId } from './sections';

  let {
    market,
    symbol,
    onjump,
    head = null,
    watch = null,
    fund = false,
    active,
  }: {
    market: string;
    symbol: string;
    /** 같은 주소를 다시 눌렀을 때 — 페이지가 그 절로 다시 스크롤한다. */
    onjump: (id: SectionId) => void;
    /** 고정 머리의 한 줄 — 위 머리가 화면 밖으로 나가면 목차 왼쪽에(명세 위젯 "고정 머리 — 스크롤하면 한 줄로"). 값은 머리와 같은 것. */
    head?: { name: string; price: string | null; change: number | null; changeText: string | null } | null;
    /** 지켜볼 위 머리(종목 이름 · 가격 줄). */
    watch?: HTMLElement | null;
    /** 펀드(ETF · ETP) 종목 — 펀드 전용 절(ETF 구성)까지 목차에(§26.3). */
    fund?: boolean;
    /** 지금 보이는 절(주소가 정한 탭 — 페이지가 정한다). */
    active: SectionId;
  } = $props();
  const defs = $derived(sectionsFor(fund));

  /** 위 머리가 상단 바 밑으로 사라졌나. */
  let folded = $state(false);
  $effect(() => {
    const el = watch;
    if (!el) return;
    const masthead = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--masthead-h')) || 0;
    const io = new IntersectionObserver((entries) => (folded = entries.every((e) => !e.isIntersecting && e.boundingClientRect.top < masthead)), {
      rootMargin: `-${masthead}px 0px 0px 0px`,
    });
    io.observe(el);
    return () => io.disconnect();
  });

  const current = $derived<SectionId>(active);
  let list = $state<HTMLElement | null>(null);
  /** 밑줄 한 개 — 지금 절 링크의 자리·폭으로 옮겨 간다(transform · width 180ms, 모션 줄이기면 즉시). */
  let bar = $state<{ x: number; w: number } | null>(null);

  $effect(() => {
    const id = current;
    const ul = list;
    if (!ul || id === null) {
      bar = null;
      return;
    }
    const a = ul.querySelector<HTMLElement>(`a[data-id="${id}"]`);
    if (!a) return;
    bar = { x: a.offsetLeft + 10, w: Math.max(0, a.offsetWidth - 20) };
    // 지금 절 링크가 목차 밖(좁은 화면 가로 스크롤)이면 보이게.
    const left = a.offsetLeft - ul.scrollLeft;
    if (left < 0 || left + a.offsetWidth > ul.clientWidth) ul.scrollTo({ left: a.offsetLeft - 16 });
  });

  function go(e: MouseEvent, id: SectionId) {
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    e.preventDefault();
    const path = analysisPath(market, symbol, id);
    if (router.route.kind === 'page' && router.route.page === 'stock' && router.route.tab === id) onjump(id);
    else router.navigate(path);
  }
</script>

<nav class="idx" aria-label="종목분석 절 탭">
  {#if folded && head}
    <p class="mini" aria-label="선택한 종목">
      <span class="mn">{head.name}</span>
      {#if head.price}<span class="mp tnum">{head.price}</span>{/if}
      {#if head.changeText}<span class="mc tnum" class:up={(head.change ?? 0) > 0} class:down={(head.change ?? 0) < 0}>{head.changeText}</span>{/if}
    </p>
  {/if}
  <ul bind:this={list}>
    {#each defs as d (d.id)}
      <li>
        <a href={router.href(analysisPath(market, symbol, d.id))} data-id={d.id} aria-current={current === d.id ? 'page' : undefined} onclick={(e) => go(e, d.id)}>{d.label}</a>
      </li>
    {/each}
    {#if bar}<li class="bar" aria-hidden="true" style:width="{bar.w}px" style:transform="translateX({bar.x}px)"></li>{/if}
  </ul>
</nav>

<style>
  .idx {
    position: sticky;
    /* 종목분석 v2: 위 고정 탭(--analysis-tabs-h) 밑에 이어 붙는다. */
    top: calc(var(--masthead-h) + var(--analysis-tabs-h, 0px));
    z-index: 5;
    background: var(--bg);
    border-bottom: 1px solid var(--line);
    min-width: 0;
    display: flex;
    align-items: baseline;
    gap: var(--sp-16);
  }

  .idx > ul {
    flex: 1;
    min-width: 0;
  }

  /* 접힌 머리 — 이름 · 가격 · 등락 한 줄, 상자 없이(목차와 같은 줄). */
  .mini {
    display: flex;
    align-items: baseline;
    gap: var(--sp-8);
    margin: 0;
    flex: none;
    font-size: var(--fs-14);
    white-space: nowrap;
  }

  .mn {
    font-weight: 600;
    color: var(--ink);
  }

  .mp {
    color: var(--ink);
  }

  .mc {
    color: var(--ink2);
  }

  .mc.up {
    color: var(--up);
  }

  .mc.down {
    color: var(--down);
  }

  @media (max-width: 640px) {
    .mini {
      display: none;
    }
  }

  ul {
    position: relative;
    display: flex;
    gap: 2px;
    overflow-x: auto;
    scrollbar-width: none;
  }

  ul::-webkit-scrollbar {
    display: none;
  }

  a {
    position: relative;
    display: block;
    white-space: nowrap;
    padding: 10px 10px 12px;
    font-size: var(--fs-14);
    color: var(--ink2);
    transition: color var(--dur-hover) var(--ease);
  }

  a:hover {
    color: var(--ink);
  }

  a[aria-current='page'] {
    color: var(--ink);
    font-weight: 600;
  }

  /* 밑줄 하나 — 지금 절로 옮겨 간다. 색은 선·링 전용 클레이(--pt). */
  .bar {
    position: absolute;
    left: 0;
    bottom: 0;
    height: 2px;
    border-radius: 2px;
    background: var(--pt);
    transition:
      transform var(--dur-drawer) var(--ease),
      width var(--dur-drawer) var(--ease);
  }

  @media (prefers-reduced-motion: reduce) {
    .bar {
      transition: none;
    }
  }

  a:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: -2px;
    border-radius: var(--r-chip);
  }
</style>
