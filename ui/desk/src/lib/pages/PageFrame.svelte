<script lang="ts">
  /**
   * 페이지 틀 — 제목(굵기 700 한 곳) · 서브탭 줄. 루트에 성능 게이트 훅 data-page · data-subtab.
   * 페이지 질문 같은 표어는 싣지 않는다(2026-09-27 대표님 — 그 자리는 시장 정보에 쓴다).
   * 서브탭은 주소가 있는 화면 이동이므로 탭 위젯이 아니라 링크 목록(aria-current)이다.
   * `above` = 서브탭 줄 위에 늘 보이는 머리(종목분석: 종목 요약 · 차트 · AI 해석 — 2026-10-08 대표님 "자세한 정보 탭은 AI 해석 밑에").
   * `nav` = 서브탭 줄 대신 그 자리에 그릴 페이지 자신의 목차(종목분석 2026-10-14: 탭이 아니라 한 문서의 절 목차). 주어지면 주소의 탭이
   * 바뀔 때 스크롤도 페이지가 맡는다(절로 내려가므로 서브탭 줄 기준 이동을 하지 않는다).
   */
  import { tick, type Snippet } from 'svelte';
  import { pageDef, type PageId } from '../nav';
  import { router } from '../router.svelte';
  import { viewport } from '../shell/viewport.svelte';
  import Tabs from '../widgets/Tabs.svelte';

  let {
    page,
    tab,
    tabHref,
    lead,
    above,
    nav: navOverride,
    children,
  }: {
    page: PageId;
    tab: string;
    /** 서브탭 주소. null 이면 아직 갈 수 없는 탭(예: 종목을 고르지 않은 종목분석). */
    tabHref: (tab: string) => string | null;
    /** 제목 줄 오른쪽/아래에 붙는 페이지별 머리(종목 이름 등). */
    lead?: Snippet;
    /** 서브탭 줄 위에 늘 보이는 구획 — 탭을 바꿔도 그대로다. */
    above?: Snippet;
    /** 서브탭 줄 대신 그릴 목차(있으면 탭 바뀜 스크롤도 페이지가 맡는다). */
    nav?: Snippet;
    children: Snippet;
  } = $props();

  const def = $derived(pageDef(page));

  // 서브탭만 바뀌면(App 은 이때 맨 위로 올리지 않는다) — 머리 아래 서브탭 줄(종목분석)은 서브탭 줄을 머리(상단 바·주의 띠) 바로 밑으로,
  // 그 밖의 페이지는 맨 위로. 처음 그릴 때는 건드리지 않는다.
  let nav = $state<HTMLElement | null>(null);
  let lastTab: string | null = null;
  $effect(() => {
    const t = tab;
    const prev = lastTab;
    lastTab = t;
    if (prev === null || prev === t) return;
    if (navOverride) return;
    tick().then(() => {
      if (!above || !nav) {
        window.scrollTo({ top: 0 });
        return;
      }
      const el = nav;
      // 서브탭 줄이 붙는 자리 = 머리 높이 + iOS 26 어긋남 보정(viewport.drift) — 그 바로 아래로 올린다.
      const masthead = (parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--masthead-h')) || 0) + viewport.drift.top;
      const reduce = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
      window.scrollTo({ top: window.scrollY + el.getBoundingClientRect().top - masthead, behavior: reduce ? 'auto' : 'smooth' });
      // 머리(차트·호가)가 스크롤 도중 늦게 자라면 한 번만 바로잡는다.
      setTimeout(() => {
        const off = el.getBoundingClientRect().top - masthead;
        if (off > 2) window.scrollTo({ top: window.scrollY + off });
      }, reduce ? 50 : 700);
    });
  });
</script>

<section class="page" data-page={page} data-subtab={tab} aria-labelledby="page-title">
  <!-- 한 줄 머리(2026-10-11 대표님 승인 D2): 제목 · 서브탭 · 페이지 머리(브리핑 시장 토글)를 한 줄에. 서브탭 줄이 머리 아래에 있는
       페이지(종목분석)는 제목 · 종목 머리 · 머리 구획 · 서브탭 순서 그대로. -->
  <header class="head" class:line={!above}>
    {#if above}
      <div class="title">
        <h1 id="page-title" tabindex="-1">{def.label}</h1>
      </div>
      {#if lead}{@render lead()}{/if}
      <div class="above">{@render above()}</div>
      {#if navOverride}{@render navOverride()}{:else}{@render tabs()}{/if}
    {:else}
      <div class="row">
        <!-- 제목에는 툴팁을 달지 않는다 — 이동 뒤 앱이 제목에 포커스를 주므로 툴팁이 매번 뜨고, 페이지가 바뀌며 포커스된 제목이 빠질 때
             툴팁 정리가 화면 교체 도중 상태를 바꿔 오류가 난다(2026-10-11 perf-gate). 단축키는 명령 팔레트 목록에 있다. -->
        <h1 id="page-title" tabindex="-1">{def.label}</h1>
        {@render tabs()}
        {#if lead}<div class="lead">{@render lead()}</div>{/if}
      </div>
    {/if}
  </header>
  <div class="body" class:tall={!!above}>
    {@render children()}
  </div>
</section>

{#snippet tabs()}
  <!-- 탭이 하나뿐인 페이지(자료실)는 서브탭 줄을 그리지 않는다. -->
  {#if def.tabs.length > 1}
  {@const items = def.tabs.map((t) => {
    const href = tabHref(t.id);
    return { id: t.id, label: t.label, href: href === null ? null : router.href(href) };
  })}
  <div class="tabs" class:below={!!above} bind:this={nav}>
    <Tabs label="{def.label} 서브탭" {items} current={tab} wrap />
  </div>
  {/if}
{/snippet}

<style>
  /* TERDIEN 시안 페이지 머리(.ph): 제목 19/700 · 서브탭 40px 13.5px · 밑줄 = 탭 전체 폭 2px 잉크 · 머리 아래 12px 뒤 요약 줄. */
  .page {
    display: grid;
    gap: 12px;
    min-width: 0;
  }

  .head {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  .title {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 16px;
  }

  h1 {
    font: 700 var(--fs-h1) / 1.25 var(--f-sans);
    letter-spacing: -0.01em;
    white-space: nowrap;
    color: var(--ink);
    outline: none;
  }

  h1:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 4px;
    border-radius: var(--r-chip);
  }


  .above {
    min-width: 0;
    margin-top: var(--sp-8);
  }

  /* 머리 아래로 내려온 서브탭 줄은 구획 사이 여백을 더 두고, 내려 읽는 동안 머리(상단 바·주의 띠) 밑에 붙어 따라온다 —
     긴 머리(종목분석 차트·호가) 아래에서도 탭을 바로 바꿀 수 있게. */
  .tabs.below {
    margin-top: var(--sp-16);
    position: sticky;
    top: calc(var(--masthead-h) + var(--vv-top));
    z-index: 5;
    background: var(--bg);
  }

  .tabs {
    min-width: 0;
    border-bottom: 1px solid var(--line);
  }

  /* 한 줄 머리(D2) — 아래 가는 선은 줄 전체가 진다(서브탭 밑줄이 그 선 위에 놓인다). 좁으면 서브탭이 다음 줄로. */
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 0 28px;
    min-width: 0;
    border-bottom: 1px solid var(--line);
  }

  .row h1 {
    padding-bottom: 9px;
  }

  .row .tabs {
    flex: 1 1 auto;
    border-bottom: none;
  }

  .lead {
    margin-left: auto;
    padding-bottom: 7px;
  }

  .body {
    min-width: 0;
  }

  /* 머리 아래 서브탭: 탭 내용이 아직 오는 중이거나 짧아도 서브탭 줄을 화면 위까지 올릴 수 있게 본문을 화면 높이만큼 잡는다. */
  .body.tall {
    min-height: calc(100dvh - var(--masthead-h) - 64px);
  }

  @media (max-width: 760px) {
    .page {
      gap: 8px;
    }

    .head {
      gap: 8px;
    }

    h1 {
      font-size: var(--fs-h1);
    }

    .above {
      margin-top: 0;
    }

    .tabs.below {
      margin-top: 8px;
    }

    /* 폰: 한 줄 머리의 제목은 화면에서 숨긴다(하단 탭 바가 페이지를 말한다) — 포커스·스크린리더용으로는 남긴다(D2). */
    .row h1 {
      position: absolute;
      width: 1px;
      height: 1px;
      padding: 0;
      overflow: hidden;
      clip-path: inset(50%);
      white-space: nowrap;
    }

    /* 서브탭이 폭을 넘으면 가로로 밀지 않고 다음 줄로(Tabs wrap — 2026-09-28 폰 점검, 종목분석 9탭의 끝 탭이 화면 밖에서 잘림). */
    .lead {
      padding-bottom: 5px;
    }
  }
</style>
