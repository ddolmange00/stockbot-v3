<script lang="ts">
  /**
   * 페이지 틀 — 제목(굵기 700 한 곳) · 서브탭 줄. 루트에 성능 게이트 훅 data-page · data-subtab.
   * 페이지 질문 같은 표어는 싣지 않는다(2026-09-27 대표님 — 그 자리는 시장 정보에 쓴다).
   * 서브탭은 주소가 있는 화면 이동이므로 탭 위젯이 아니라 링크 목록(aria-current)이다.
   * `above` = 서브탭 줄 위에 늘 보이는 머리(종목분석: 종목 요약 · 차트 · AI 해석 — 2026-10-08 대표님 "자세한 정보 탭은 AI 해석 밑에").
   */
  import { tick, type Snippet } from 'svelte';
  import { pageDef, type PageId } from '../nav';
  import { router } from '../router.svelte';

  let {
    page,
    tab,
    tabHref,
    lead,
    above,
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
    tick().then(() => {
      if (!above || !nav) {
        window.scrollTo({ top: 0 });
        return;
      }
      const el = nav;
      const masthead = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--masthead-h')) || 0;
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
  <header class="head">
    <div class="title">
      <h1 id="page-title" tabindex="-1">{def.label}</h1>
    </div>
    {#if lead}{@render lead()}{/if}
    {#if above}<div class="above">{@render above()}</div>{/if}
    <nav class="tabs" class:below={!!above} aria-label="{def.label} 서브탭" bind:this={nav}>
      <ul>
        {#each def.tabs as t (t.id)}
          {@const href = tabHref(t.id)}
          <li>
            {#if href !== null}
              <a href={router.href(href)} aria-current={t.id === tab ? 'page' : undefined}>{t.label}{#if t.id === tab}<span class="ul" aria-hidden="true"></span>{/if}</a>
            {:else}
              <span class="off" aria-disabled="true">{t.label}</span>
            {/if}
          </li>
        {/each}
      </ul>
      <p class="hint" aria-hidden="true"><kbd>[</kbd><kbd>]</kbd> 서브탭</p>
    </nav>
  </header>
  <div class="body" class:tall={!!above}>
    {@render children()}
  </div>
</section>

<style>
  .page {
    display: grid;
    gap: var(--sp-24);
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
    font: 700 var(--fs-24) / 1.25 var(--f-sans);
    letter-spacing: -0.01em;
    color: var(--ink);
    outline: none;
  }

  h1:focus-visible {
    outline: 2px solid var(--accent);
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
    top: var(--masthead-h);
    z-index: 5;
    background: var(--bg);
  }

  .tabs {
    display: flex;
    align-items: center;
    gap: var(--sp-16);
    min-width: 0;
    border-bottom: 1px solid var(--line);
  }

  .tabs ul {
    display: flex;
    gap: 4px;
    min-width: 0;
    overflow-x: auto;
    scrollbar-width: none;
    flex: 1 1 auto;
  }

  .tabs ul::-webkit-scrollbar {
    display: none;
  }

  .tabs a,
  .tabs .off {
    position: relative;
    display: block;
    white-space: nowrap;
    padding: 8px 12px 12px;
    font-size: var(--fs-15);
    color: var(--ink2);
    border-radius: var(--r-chip) var(--r-chip) 0 0;
    transition:
      color var(--dur-hover) var(--ease),
      background var(--dur-hover) var(--ease);
  }

  .tabs a:hover {
    color: var(--ink);
    background: var(--s1);
  }

  .tabs a[aria-current='page'] {
    color: var(--ink);
    font-weight: 600;
  }

  /* 밑줄 = 실제 요소(View Transition 이름을 붙여 탭을 바꿀 때 새 탭으로 미끄러진다). */
  .tabs a[aria-current='page'] .ul {
    view-transition-name: subtab-underline;
    position: absolute;
    left: 12px;
    right: 12px;
    bottom: -1px;
    height: 2px;
    border-radius: 2px;
    background: var(--accent);
  }

  .tabs .off {
    color: var(--ink3);
    cursor: not-allowed;
  }

  .hint {
    flex: none;
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
    padding-bottom: 8px;
  }

  .body {
    min-width: 0;
  }

  /* 머리 아래 서브탭: 탭 내용이 아직 오는 중이거나 짧아도 서브탭 줄을 화면 위까지 올릴 수 있게 본문을 화면 높이만큼 잡는다. */
  .body.tall {
    min-height: calc(100dvh - var(--masthead-h) - 64px);
  }

  @media (max-width: 760px) {
    .hint {
      display: none;
    }

    h1 {
      font-size: var(--fs-20);
    }

    /* 서브탭이 폭을 넘으면 가로로 밀지 않고 다음 줄로(2026-09-28 폰 점검 — 종목분석 9탭의 끝 탭이 화면 밖에서 잘림). */
    .tabs ul {
      flex-wrap: wrap;
      overflow-x: visible;
      row-gap: 0;
    }

    .tabs a,
    .tabs .off {
      padding: 8px 10px 10px;
    }

    .tabs a[aria-current='page'] .ul {
      left: 10px;
      right: 10px;
    }
  }
</style>
