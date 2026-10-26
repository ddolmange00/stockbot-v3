<script lang="ts">
  /**
   * 보드 구획 — 머리(이름 · 상태 한 줄 · 이동 링크) + 몸통. 상자 없이: 구획 사이는 띠(TodayBoard)의 가는 선과 여백, 구획 안은 글자 위계.
   * 머리 = 이름(15 · 600, 객체 이름 굵기) 왼쪽, 상태 한 줄(12 · 흐림)은 오른쪽 끝(승인 시안 BriefPC). 상태 색은 앞 작은 점에만.
   * 값이 오기 전 상태 자리 = 받을 조회 모델 이름, 값이 오면 구획 상태 한 줄(§15 state — 상태 색 · as-of · 사유, 원문은 툴팁).
   * `folded`/`ontoggle` = 구획이 정한 접힘(머리 한 줄만).
   * 폰(≤760px) = 요약 + 전체 보기(정민님 10-25 "메인 브리핑에서는 요약하고 세부 정보 팝업으로"): 몸통을 `body(brief)` 로 주는 구획은
   * 폰에서 `body(true)`(승인 시안 Main 의 행 수 — 행은 온전히, 중간에서 자르지 않음)만 보이고, 아래 [전체 보기] 한 줄이
   * 아래 시트(Sheet)로 `body(false)` 를 띄운다. 넓은 화면은 늘 `body(false)`. 짧은 구획은 `children` 그대로(폰도 전부).
   */
  import type { Snippet } from 'svelte';
  import { router } from '../../router.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import type { ZoneId } from './board';
  import type { ZoneLine } from './view';

  let {
    id,
    title,
    meta,
    folded = false,
    ontoggle,
    action,
    lead,
    body,
    children,
  }: {
    id: ZoneId | string;
    title: string;
    /** 값 전 = 받을 조회 모델 이름, 값 뒤 = 구획 상태 한 줄(§15 state — 상태 색 + 문장 + 원문 툴팁). */
    meta: string | ZoneLine;
    folded?: boolean;
    /** 있으면 접기/펼치기 단추를 둔다. */
    ontoggle?: () => void;
    /** 머리 오른쪽 이동 링크(전체 보기 등). 앱 안 주소만. */
    action?: { href: string; label: string };
    /** 이름 바로 옆 한 줄(작은 글씨) — 머리 정보. */
    lead?: Snippet;
    /** 요약이 있는 몸통 — `brief` = 폰 메인(요약), 아니면 전체(넓은 화면 · 폰 시트). 주면 `children` 대신 쓴다. */
    body?: Snippet<[boolean]>;
    children?: Snippet;
  } = $props();

  const line = $derived(typeof meta === 'string' ? null : meta);
  const phone = $derived(viewport.narrow);
  let sheet = $state(false);
</script>

<section class="zone" class:folded aria-labelledby="zone-{id}-t" data-zone={id}>
  <header class="zh">
    <h2 id="zone-{id}-t">{title}</h2>
    {#if lead}<div class="lead">{@render lead()}</div>{/if}
    <!-- 글자 없는 상태 줄은 점도 세우지 않는다(2026-10-26 — 원천 개수 같은 소음을 툴팁으로 옮긴 뒤 빈 점만 남지 않게). -->
    {#if line}
      {#if line.text}<span class="meta tone-{line.tone}" use:tip={line.tip}><span class="dot" aria-hidden="true"></span>{line.text}</span>{/if}
    {:else if meta}
      <span class="meta">{meta}</span>
    {/if}
    {#if action && !folded}<a class="act" href={router.href(action.href)}>{action.label}</a>{/if}
    {#if ontoggle}
      <button type="button" class="fold" aria-expanded={!folded} onclick={ontoggle}>{folded ? '펼치기' : '접기'}</button>
    {/if}
  </header>
  {#if !folded}
    <div class="zb">
      {#if body}{@render body(phone)}{:else}{@render children?.()}{/if}
    </div>
    {#if body && phone}
      <button type="button" class="all press" aria-haspopup="dialog" onclick={() => (sheet = true)}>
        {title} 전체 보기
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
      </button>
    {/if}
  {/if}
</section>

{#if body && phone}
  <Sheet open={sheet} onclose={() => (sheet = false)} label={title}>
    {#snippet head()}
      <div class="sh">
        <h2>{title}</h2>
        {#if line}{#if line.text}<span class="meta tone-{line.tone}"><span class="dot" aria-hidden="true"></span>{line.text}</span>{/if}{:else if meta}<span class="meta">{meta}</span>{/if}
      </div>
    {/snippet}
    <div class="sb">{@render body(false)}</div>
  </Sheet>
{/if}

<style>
  .zone {
    container-type: inline-size;
    display: grid;
    align-content: start;
    min-width: 0;
  }

  .zh {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    column-gap: 8px;
    row-gap: 2px;
    min-width: 0;
    margin-bottom: 8px;
  }

  h2 {
    flex: 0 1 auto;
    min-width: 0;
    font-size: 15px;
    font-weight: 600;
    line-height: 1.4;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .lead {
    flex: 0 1 auto;
    min-width: 0;
  }

  /* 상태 한 줄 = 오른쪽 끝, 말줄임 없이 접힌다. */
  .meta {
    flex: 0 1 auto;
    min-width: 0;
    margin-left: auto;
    font-size: var(--fs-12);
    line-height: 18px;
    color: var(--ink3);
    text-align: right;
    overflow-wrap: anywhere;
  }

  .dot {
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 6px;
    border-radius: 50%;
    vertical-align: 1px;
    background: currentColor;
  }

  .tone-ok .dot {
    color: var(--ok);
  }

  .tone-warn .dot {
    color: var(--warn);
  }

  .tone-crit .dot {
    color: var(--crit);
  }

  .tone-muted .dot {
    color: var(--ink3);
  }

  .act,
  .fold {
    flex: none;
    font-size: var(--fs-12);
    color: var(--ink2);
    white-space: nowrap;
    transition: color var(--dur-hover) var(--ease);
  }

  .act:hover,
  .fold:hover {
    color: var(--pt);
  }

  .zb {
    min-width: 0;
  }

  /* 폰 = 요약 아래 [전체 보기] 한 줄(누름 높이 44px, 네이버 증권 [더보기]처럼 행 아래 한 줄). */
  .all {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    width: 100%;
    min-height: 44px;
    margin-top: 8px;
    font: inherit;
    font-size: var(--fs-14);
    color: var(--ink2);
    background: none;
    border: 0;
    border-top: 1px solid var(--line);
    cursor: pointer;
  }

  .sh {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 8px;
    padding: 0 0 4px;
  }

  .sh .meta {
    margin-left: 0;
    text-align: left;
  }

  .sb {
    padding: 0 16px 24px;
    min-width: 0;
  }

  @media (max-width: 760px) {
    h2 {
      flex: 1 1 0;
      font-size: 16px;
    }

    /* 머리 옆 보조 줄(기준일 · as-of)은 폰에서 뺀다 — 세션 단계 줄이 같은 말을 한다. */
    .lead {
      display: none;
    }

    /*
     * 폰 머리 = 첫 줄 이름 + 이동 링크, 둘째 줄 상태 한 줄(2026-10-26 폰 점검 — 긴 이름 · 상태 · 링크가 한 줄을 다투다 두세 줄로 접히던 것).
     * 링크는 글자 크기를 보조(13)로, 누름 자리는 위아래 여백으로 44px(머리 높이는 그대로).
     */
    .meta {
      order: 3;
      flex: 1 0 100%;
      margin-left: 0;
      font-size: var(--fs-aux);
      text-align: left;
    }

    .act,
    .fold {
      font-size: var(--fs-aux);
      padding: 13px 0 13px 12px;
      margin: -13px 0;
    }

    /* 요약 마지막 행(PhoneRow · TextRow)의 밑줄은 [전체 보기] 윗줄과 겹쳐 두 줄로 보인다 — 하나만. */
    .zb :global(.row:last-child) {
      border-bottom: 0;
    }
  }
</style>
