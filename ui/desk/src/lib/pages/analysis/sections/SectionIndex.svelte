<script lang="ts">
  /**
   * 절 탭(2026-10-19 정민님 — 한 문서 목차 대신 진짜 탭: 탭마다 그 절만 보인다) — 차트 바로 밑, 머리(상단 바 · 주의 띠) 밑에 붙어
   * 따라오고, 지금 탭에 밑줄(클레이 선, 180ms 이동). 누르면 그 절의 주소로 간다(뒤로 가기 = 앞서 본 탭). 같은 탭을 다시 누르면 그 절
   * 머리로 다시 올린다. 지금 탭 = 페이지가 주소로 정한 `active`.
   * 2026-10-25: 선택 표시 = 데스크 공용 탭(widgets/Tabs — 브리핑 서브탭 · 종목 위 탭과 같은 미끄러지는 밑줄). 링크 이동은 앱 전역
   * 링크 처리가 하고, 이 목차는 같은 탭을 다시 누른 경우만 가로채 그 절 머리로 다시 올린다.
   */
  import { untrack } from 'svelte';
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import Tabs from '../../../widgets/Tabs.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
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

  const items = $derived(defs.map((d) => ({ id: d.id, label: d.label, href: router.href(analysisPath(market, symbol, d.id)) })));

  let wrap = $state<HTMLElement | null>(null);
  // 지금 절 탭이 목차 밖(좁은 화면 가로 스크롤)이면 목차 줄만 가로로 옮겨 보이게(페이지는 세로로 움직이지 않는다). 왼쪽 끝은 늘 탭
  // 하나의 시작에 맞춘다 — 끝 탭(분석 리포트)을 보이려고 옮기면 첫 탭이 "류"처럼 잘려 보이던 것(2026-10-26 폰 점검). 넘치는 쪽은 옅게 흐린다.
  let cutL = $state(false);
  let cutR = $state(false);
  /** 폰: 끝 탭을 보일 때 첫 탭 시작에 맞출 자리가 스크롤 끝보다 멀면 줄 끝에 둘 빈 폭(px). */
  let tail = $state(0);
  function edges(ul: HTMLElement) {
    cutL = ul.scrollLeft > 2;
    cutR = ul.scrollLeft + ul.clientWidth < ul.scrollWidth - 2;
  }
  $effect(() => {
    void active;
    const ul = wrap?.querySelector('ul');
    const a = wrap?.querySelector<HTMLElement>('a[aria-current="page"]');
    if (!ul || !a) return;
    const left = a.offsetLeft - ul.scrollLeft;
    if (left < 0 || left + a.offsetWidth > ul.clientWidth) {
      const need = a.offsetLeft + a.offsetWidth - ul.clientWidth;
      const starts = [...ul.querySelectorAll<HTMLElement>(':scope > li')].map((li) => li.offsetLeft);
      const at = starts.find((s) => s >= need && s <= a.offsetLeft) ?? a.offsetLeft;
      const max = ul.scrollWidth - untrack(() => tail) - ul.clientWidth;
      tail = viewport.narrow ? Math.max(0, Math.ceil(at - max)) : 0;
      requestAnimationFrame(() => ul.scrollTo({ left: at }));
    }
    edges(ul);
    const onScroll = () => edges(ul);
    ul.addEventListener('scroll', onScroll, { passive: true });
    return () => ul.removeEventListener('scroll', onScroll);
  });

  /** 같은 절 탭을 다시 눌렀을 때만 — 주소 이동 대신 그 절 머리로 다시 올린다(다른 탭은 앱 전역 링크 처리가 이동). */
  function again(e: MouseEvent) {
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    const a = e.target instanceof Element ? e.target.closest('a') : null;
    if (!a || a.getAttribute('aria-current') !== 'page') return;
    e.preventDefault();
    onjump(active);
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
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="tl" class:cut-l={cutL} class:cut-r={cutR} style:--idx-tail={tail ? `${tail}px` : null} bind:this={wrap} onclick={again}>
    <Tabs label="종목분석 절 탭" {items} current={active} />
  </div>
</nav>

<style>
  .idx {
    position: sticky;
    /* 종목분석 v2: 위 고정 탭(--analysis-tabs-h) 밑에 이어 붙는다. */
    top: calc(var(--masthead-h) + var(--analysis-tabs-h, 0px) + var(--vv-top));
    z-index: 5;
    background: var(--bg);
    border-bottom: 1px solid var(--line);
    min-width: 0;
    display: flex;
    align-items: baseline;
    gap: var(--sp-16);
  }

  .tl {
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

  /* 폰: 줄 밖으로 넘친 쪽만 옅게(더 있다는 표지 — 잘린 글자가 탭 이름처럼 읽히지 않게). */
  @media (max-width: 760px) {
    .tl :global(ul)::after {
      content: '';
      flex: 0 0 var(--idx-tail, 0px);
    }

    .tl.cut-r {
      mask-image: linear-gradient(to right, #000 calc(100% - 28px), transparent);
    }

    .tl.cut-l {
      mask-image: linear-gradient(to right, transparent, #000 12px);
    }

    .tl.cut-l.cut-r {
      mask-image: linear-gradient(to right, transparent, #000 12px, #000 calc(100% - 28px), transparent);
    }
  }

</style>
