<script lang="ts">
  /**
   * 절 목차(2026-10-14 개편 — 탭 줄 대신) — 머리(상단 바 · 주의 띠) 밑에 붙어 따라오고, 지금 읽는 절에 밑줄(클레이 선, 180ms 이동).
   * 누르면 그 절의 주소로 간다(뒤로 가기 = 앞서 읽던 절). 같은 절을 다시 누르면 그 절 머리로 다시 올린다.
   * 지금 절 = 화면 위쪽 띠(머리 아래 ~ 화면 40 %)에 들어온 마지막 절 — 스크롤마다 주소를 바꾸지 않는다(기록은 누를 때만).
   */
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import { sectionDomId, sectionsFor, type SectionId } from './sections';

  let {
    market,
    symbol,
    onjump,
    head = null,
    watch = null,
    fund = false,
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

  let current = $state<SectionId | null>(null);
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

  $effect(() => {
    // 종목이 바뀌면 절이 새로 그려진다(AnalysisPage 의 {#key}) — 새 절 요소를 다시 관측한다.
    void `${market}:${symbol}`;
    if (typeof IntersectionObserver === 'undefined') return;
    const masthead = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--masthead-h')) || 0;
    const seen = new Map<SectionId, boolean>();
    const io = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          const id = (e.target as HTMLElement).dataset.section as SectionId | undefined;
          if (id) seen.set(id, e.isIntersecting);
        }
        // 띠 안에 든 절 중 문서 순서로 마지막 — 짧은 절이 여럿 겹쳐도 아래로 읽어 가는 쪽을 따른다.
        let last: SectionId | null = null;
        for (const d of defs) if (seen.get(d.id)) last = d.id;
        if (last !== null || entries.some((e) => e.isIntersecting)) current = last;
      },
      { rootMargin: `-${Math.round(masthead + 56)}px 0px -60% 0px` },
    );
    for (const d of defs) {
      const el = document.getElementById(sectionDomId(d.id));
      if (el) io.observe(el);
    }
    return () => io.disconnect();
  });

  function go(e: MouseEvent, id: SectionId) {
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    e.preventDefault();
    const path = analysisPath(market, symbol, id);
    if (router.route.kind === 'page' && router.route.page === 'analysis' && router.route.tab === id) onjump(id);
    else router.navigate(path);
  }
</script>

<nav class="idx" aria-label="종목분석 절 목차">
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
        <a href={router.href(analysisPath(market, symbol, d.id))} data-id={d.id} aria-current={current === d.id ? 'location' : undefined} onclick={(e) => go(e, d.id)}>{d.label}</a>
      </li>
    {/each}
    {#if bar}<li class="bar" aria-hidden="true" style:width="{bar.w}px" style:transform="translateX({bar.x}px)"></li>{/if}
  </ul>
</nav>

<style>
  .idx {
    position: sticky;
    top: var(--masthead-h);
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

  a[aria-current='location'] {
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
